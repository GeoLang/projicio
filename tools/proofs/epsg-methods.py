# proof: projicio's from_epsg_method agrees with PROJ for every current EPSG projected crs
# input: proj.db's own conversion parameters and ellipsoids, cs2cs from each crs's base geographic crs (no datum shift)
# pass: every crs whose method from_epsg_method implements is within 1 mm at 5 points inside its area of use
import math
import sqlite3
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor

POINT_FRACTIONS = [(0.5, 0.5), (0.25, 0.25), (0.25, 0.75), (0.75, 0.25), (0.75, 0.75)]
TOLERANCE_METRES = 0.001
SEXAGESIMAL_DMS = "9110"

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
unit_factor = {str(code): factor for code, factor in db.execute("SELECT code, conv_factor FROM unit_of_measure WHERE auth_name = 'EPSG'")}


def si_value(value, unit_code):
    if str(unit_code) == SEXAGESIMAL_DMS:
        # epsg's sexagesimal dms unit writes 46°51'30" as 46.5130
        sign = -1.0 if value < 0 else 1.0
        whole, _, fraction = repr(abs(value)).partition(".")
        fraction = (fraction + "0000")
        degrees = int(whole) + int(fraction[:2]) / 60.0 + float(fraction[2:4] + "." + fraction[4:] + "0") / 3600.0
        return math.radians(sign * degrees)
    return value * unit_factor[str(unit_code)]


def axes(coordinate_system):
    return db.execute(
        "SELECT orientation, uom_code FROM axis WHERE coordinate_system_auth_name = 'EPSG' "
        "AND coordinate_system_code = ? ORDER BY coordinate_system_order",
        (coordinate_system,),
    ).fetchall()


def largest_extent(code):
    rows = db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = 'projected_crs' AND u.object_auth_name = 'EPSG' AND u.object_code = ?",
        (code,),
    ).fetchall()
    extents = [(w, s, e + 360.0 if w > e else e, n) for w, s, e, n in rows]
    return max(extents, key=lambda x: (x[2] - x[0]) * (x[3] - x[1]), default=None)


param_columns = ", ".join(f"c.param{i}_code, c.param{i}_value, c.param{i}_uom_code" for i in range(1, 8))
rows = db.execute(
    f"SELECT p.code, c.method_code, c.method_name, p.coordinate_system_code, g.code, g.coordinate_system_code, "
    f"el.semi_major_axis, el.uom_code, el.inv_flattening, el.semi_minor_axis, {param_columns} "
    "FROM projected_crs p "
    "JOIN conversion c ON c.auth_name = p.conversion_auth_name AND c.code = p.conversion_code "
    "JOIN geodetic_crs g ON g.auth_name = p.geodetic_crs_auth_name AND g.code = p.geodetic_crs_code "
    "JOIN geodetic_datum d ON d.auth_name = g.datum_auth_name AND d.code = g.datum_code "
    "JOIN ellipsoid el ON el.auth_name = d.ellipsoid_auth_name AND el.code = d.ellipsoid_code "
    "WHERE p.auth_name = 'EPSG' AND p.deprecated = 0"
).fetchall()

cases = []
for row in rows:
    code, method, method_name, projected_cs, base, base_cs, a, a_unit, inv_f, b = row[:10]
    extent = largest_extent(code)
    if extent is None:
        continue
    a_metres = a * unit_factor[str(a_unit)]
    if inv_f:
        flattening = 1.0 / inv_f
    else:
        flattening = 1.0 - (b * unit_factor[str(a_unit)]) / a_metres
    parameters = []
    for i in range(7):
        p_code, p_value, p_unit = row[10 + 3 * i : 13 + 3 * i]
        if p_code is not None:
            parameters.append((int(p_code), si_value(p_value, p_unit)))
    west, south, east, north = extent
    points = []
    for fx, fy in POINT_FRACTIONS:
        lon = west + fx * (east - west)
        points.append((lon - 360.0 if lon > 180.0 else lon, south + fy * (north - south)))
    cases.append(dict(code=code, method=int(method), method_name=method_name, base=base,
                      base_axes=axes(base_cs), projected_axes=axes(projected_cs),
                      a=a_metres, f=flattening, parameters=parameters, points=points))

lines = []
for case in cases:
    params = " ".join(f"{c} {v!r}" for c, v in case["parameters"])
    for lon, lat in case["points"]:
        lines.append(f"{case['method']} {case['a']!r} {case['f']!r} {lon!r} {lat!r} {params}\n")
output = iter(subprocess.run([binary], input="".join(lines), capture_output=True, text=True, check=True).stdout.splitlines())
for case in cases:
    case["projicio"] = [next(output) for _ in case["points"]]


CARDINAL = ("east", "west", "north", "south")


def polar_natural(case, first, second):
    # polar crs axes read "North along 90°E", so the output order comes from the axisswap step after proj's projection step
    pipeline = subprocess.run(
        ["projinfo", "-s", f"EPSG:{case['base']}", "-t", f"EPSG:{case['code']}", "-o", "PROJ", "-q", "--single-line"],
        capture_output=True, text=True, check=True,
    ).stdout
    steps = pipeline.split("+step ")[1:]
    projection_index = max(i for i, step in enumerate(steps) if not step.startswith(("+proj=axisswap", "+proj=unitconvert")))
    values = [first, second]
    natural = [first, second]
    for step in steps[projection_index + 1 :]:
        if step.startswith("+proj=axisswap"):
            order = [int(v) for v in step.split("+order=")[1].split()[0].split(",")]
            for position, source in enumerate(order):
                natural[abs(source) - 1] = values[position] * (1 if source > 0 else -1)
            values = natural[:]
    unit = unit_factor[str(case["projected_axes"][0][1])]
    return natural[0] * unit, natural[1] * unit


def proj_natural(case):
    # cs2cs reads the base crs in its own axis order and angular unit and prints the projected crs in its axis order and unit
    base_unit = unit_factor[str(case["base_axes"][0][1])]
    lat_first = case["base_axes"][0][0] == "north"
    text = ""
    for lon, lat in case["points"]:
        a, b = math.radians(lat) / base_unit, math.radians(lon) / base_unit
        text += f"{a!r} {b!r}\n" if lat_first else f"{b!r} {a!r}\n"
    completed = subprocess.run(["cs2cs", "-d", "12", f"EPSG:{case['base']}", f"EPSG:{case['code']}"],
                               input=text, capture_output=True, text=True)
    if completed.returncode != 0:
        return None
    results = []
    for line in completed.stdout.splitlines():
        values = line.split()[:2]
        if any("*" in v or "inf" in v for v in values):
            results.append(None)
            continue
        east = north = None
        if not all(orientation in CARDINAL for orientation, _ in case["projected_axes"]):
            first, second = map(float, values)
            results.append(polar_natural(case, first, second))
            continue
        for index, ((orientation, unit), value) in enumerate(zip(case["projected_axes"], map(float, values))):
            metres = value * unit_factor[str(unit)]
            if orientation == "east":
                east = metres
            elif orientation == "west":
                east = -metres
            elif orientation == "north":
                north = metres
            elif orientation == "south":
                north = -metres
            elif index == 0:
                east = metres
            else:
                north = metres
        results.append((east, north))
    return results


def judge(case):
    proj = proj_natural(case)
    if any(line.startswith("error ") for line in case["projicio"]):
        return case, "projicio refuses", None, case["projicio"][0]
    if proj is None or any(p is None for p in proj):
        return case, "proj fails", None, ""
    worst = max(math.hypot(p[0] - float(l.split()[0]), p[1] - float(l.split()[1])) for p, l in zip(proj, case["projicio"]))
    return case, "agrees" if worst <= TOLERANCE_METRES else "differs", worst, ""


with ThreadPoolExecutor(8) as pool:
    results = list(pool.map(judge, cases))

by_method = defaultdict(lambda: defaultdict(int))
worst_by_method = defaultdict(float)
examples = defaultdict(str)
for case, verdict, worst, message in results:
    key = (case["method"], case["method_name"])
    by_method[key][verdict] += 1
    if worst is not None and worst > worst_by_method[key]:
        worst_by_method[key] = worst
    if verdict in ("differs", "projicio refuses") and not examples[key]:
        examples[key] = f"EPSG:{case['code']} {message[:100]}"

print("method\tagrees\tdiffers\tprojicio_refuses\tproj_fails\tworst_m\texample")
for key in sorted(by_method, key=lambda k: -sum(by_method[k].values())):
    v = by_method[key]
    print(f"{key[0]} {key[1]}\t{v['agrees']}\t{v['differs']}\t{v['projicio refuses']}\t{v['proj fails']}\t{worst_by_method[key]:.3g}\t{examples[key]}")
total = defaultdict(int)
for _, verdict, _, _ in results:
    total[verdict] += 1
print("totals:", dict(total))
differs = total["differs"]
if differs == 0:
    print(f"PROOF PASS: every crs projicio projects is within {TOLERANCE_METRES * 1000:g} mm of cs2cs, {total['agrees']} crs")
else:
    print(f"PROOF FAIL: {differs} crs differ by more than {TOLERANCE_METRES * 1000:g} mm")
sys.exit(0 if differs == 0 else 1)
