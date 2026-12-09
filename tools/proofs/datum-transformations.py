# proof: projicio's transformation_from_epsg_method agrees with PROJ for every current EPSG operation between geodetic crs
# input: proj.db's own helmert and other transformation parameters and ellipsoids, cct running projinfo's pipeline for each operation
# pass: every operation both sides run is within 1 mm at 5 points inside its area of use, and projicio refuses only what proj refuses
import math
import sqlite3
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor

POINT_FRACTIONS = [(0.5, 0.5), (0.25, 0.25), (0.25, 0.75), (0.75, 0.25), (0.75, 0.75)]
TOLERANCE_METRES = 0.001
METRES_PER_DEGREE = 111320.0
COORDINATE_EPOCH = 2020.0

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
unit_factor = {str(code): factor for code, factor in db.execute("SELECT code, conv_factor FROM unit_of_measure WHERE auth_name = 'EPSG'")}
SEXAGESIMAL_DMS = "9110"
# 1143 reads a velocity grid, which is wave 4
GRID_METHODS = {1143}


def si_value(value, unit_code):
    if str(unit_code) == SEXAGESIMAL_DMS:
        # epsg's sexagesimal dms unit writes 46°51'30" as 46.5130
        sign = -1.0 if value < 0 else 1.0
        whole, _, fraction = repr(abs(value)).partition(".")
        fraction = (fraction + "0000")
        degrees = int(whole) + int(fraction[:2]) / 60.0 + float(fraction[2:4] + "." + fraction[4:] + "0") / 3600.0
        return math.radians(sign * degrees)
    return value * unit_factor[str(unit_code)]

HELMERT_COLUMNS = [
    ("tx", 8605, "translation"), ("ty", 8606, "translation"), ("tz", 8607, "translation"),
    ("rx", 8608, "rotation"), ("ry", 8609, "rotation"), ("rz", 8610, "rotation"),
    ("scale_difference", 8611, "scale_difference"),
    ("rate_tx", 1040, "rate_translation"), ("rate_ty", 1041, "rate_translation"), ("rate_tz", 1042, "rate_translation"),
    ("rate_rx", 1043, "rate_rotation"), ("rate_ry", 1044, "rate_rotation"), ("rate_rz", 1045, "rate_rotation"),
    ("rate_scale_difference", 1046, "rate_scale_difference"),
    ("epoch", 1047, "epoch"),
    ("px", 8617, "pivot"), ("py", 8618, "pivot"), ("pz", 8667, "pivot"),
]


def crs(code):
    kind, coordinate_system, a, a_unit, inv_f, b = db.execute(
        "SELECT g.type, g.coordinate_system_code, el.semi_major_axis, el.uom_code, el.inv_flattening, el.semi_minor_axis "
        "FROM geodetic_crs g JOIN geodetic_datum d ON d.auth_name = g.datum_auth_name AND d.code = g.datum_code "
        "JOIN ellipsoid el ON el.auth_name = d.ellipsoid_auth_name AND el.code = d.ellipsoid_code "
        "WHERE g.auth_name = 'EPSG' AND g.code = ?",
        (code,),
    ).fetchone()
    a_metres = a * unit_factor[str(a_unit)]
    flattening = 1.0 / inv_f if inv_f else 1.0 - b * unit_factor[str(a_unit)] / a_metres
    axes = db.execute(
        "SELECT orientation, uom_code FROM axis WHERE coordinate_system_auth_name = 'EPSG' "
        "AND coordinate_system_code = ? ORDER BY coordinate_system_order",
        (coordinate_system,),
    ).fetchall()
    return dict(code=code, kind=kind, a=a_metres, f=flattening, axes=axes)


def largest_extent(table, code):
    rows = db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = ? AND u.object_auth_name = 'EPSG' AND u.object_code = ?",
        (table, code),
    ).fetchall()
    extents = [(w, s, e + 360.0 if w > e else e, n) for w, s, e, n in rows]
    return max(extents, key=lambda x: (x[2] - x[0]) * (x[3] - x[1]), default=None)


def geocentric(lon, lat, height, a, f):
    # cart.cpp's forward, used only to place test points
    e2 = f * (2.0 - f)
    phi, lam = math.radians(lat), math.radians(lon)
    n = a / math.sqrt(1.0 - e2 * math.sin(phi) ** 2)
    return ((n + height) * math.cos(phi) * math.cos(lam), (n + height) * math.cos(phi) * math.sin(lam),
            (n * (1.0 - e2) + height) * math.sin(phi))


GEODETIC = "SELECT 1 FROM geodetic_crs g WHERE g.auth_name = 'EPSG' AND g.code = {}"
helmert_columns = ", ".join(f"h.{column}" for column, _, _ in HELMERT_COLUMNS)
unit_columns = ", ".join(f"h.{group}_uom_code" for group in dict.fromkeys(group for _, _, group in HELMERT_COLUMNS))
unit_groups = list(dict.fromkeys(group for _, _, group in HELMERT_COLUMNS))

operations = []
for row in db.execute(
    f"SELECT h.code, h.method_code, h.method_name, h.source_crs_code, h.target_crs_code, {helmert_columns}, {unit_columns} "
    "FROM helmert_transformation h WHERE h.auth_name = 'EPSG' AND h.deprecated = 0 "
    "AND h.source_crs_auth_name = 'EPSG' AND h.target_crs_auth_name = 'EPSG' "
    f"AND EXISTS ({GEODETIC.format('h.source_crs_code')}) AND EXISTS ({GEODETIC.format('h.target_crs_code')})"
).fetchall():
    code, method, method_name, source, target = row[:5]
    values = row[5 : 5 + len(HELMERT_COLUMNS)]
    units = dict(zip(unit_groups, row[5 + len(HELMERT_COLUMNS) :]))
    parameters = [(parameter, value * unit_factor[str(units[group])])
                  for (_, parameter, group), value in zip(HELMERT_COLUMNS, values) if value is not None]
    operations.append(dict(code=code, table="helmert_transformation", method=int(method), method_name=method_name,
                           source=source, target=target, parameters=parameters))

other_columns = ", ".join(f"o.param{i}_code, o.param{i}_value, o.param{i}_uom_code" for i in range(1, 8))
for row in db.execute(
    f"SELECT o.code, o.method_code, o.method_name, o.source_crs_code, o.target_crs_code, {other_columns} "
    "FROM other_transformation o WHERE o.auth_name = 'EPSG' AND o.deprecated = 0 "
    "AND o.source_crs_auth_name = 'EPSG' AND o.target_crs_auth_name = 'EPSG' "
    f"AND EXISTS ({GEODETIC.format('o.source_crs_code')}) AND EXISTS ({GEODETIC.format('o.target_crs_code')})"
).fetchall():
    code, method, method_name, source, target = row[:5]
    if int(method) in GRID_METHODS:
        print(f"left out: EPSG:{code} method {method} {method_name}")
        continue
    parameters = []
    for i in range(7):
        p_code, p_value, p_unit = row[5 + 3 * i : 8 + 3 * i]
        if p_code is not None:
            parameters.append((int(p_code), si_value(p_value, p_unit)))
    operations.append(dict(code=code, table="other_transformation", method=int(method), method_name=method_name,
                           source=source, target=target, parameters=parameters))

cases = []
for operation in operations:
    extent = largest_extent(operation["table"], operation["code"])
    source, target = crs(operation["source"]), crs(operation["target"])
    west, south, east, north = extent
    lonlat = []
    for fx, fy in POINT_FRACTIONS:
        lon = west + fx * (east - west)
        lonlat.append((lon - 360.0 if lon > 180.0 else lon, south + fy * (north - south)))
    time_dependent = any(parameter == 1047 for parameter, _ in operation["parameters"])
    cases.append(dict(operation, source_crs=source, target_crs=target, lonlat=lonlat, time_dependent=time_dependent))


def source_points(case):
    source = case["source_crs"]
    if source["kind"] == "geocentric":
        return [geocentric(lon, lat, 0.0, source["a"], source["f"]) for lon, lat in case["lonlat"]]
    return [(lon, lat, 0.0) for lon, lat in case["lonlat"]]


lines = []
for case in cases:
    source, target = case["source_crs"], case["target_crs"]
    kind = "geocentric" if source["kind"] == "geocentric" else "geographic"
    epoch = repr(COORDINATE_EPOCH) if case["time_dependent"] else "-"
    params = " ".join(f"{c} {v!r}" for c, v in case["parameters"])
    for first, second, third in source_points(case):
        lines.append(f"{kind} {case['method']} {source['a']!r} {source['f']!r} {target['a']!r} {target['f']!r} "
                     f"{first!r} {second!r} {third!r} {epoch} {params}\n")
output = iter(subprocess.run([binary], input="".join(lines), capture_output=True, text=True, check=True).stdout.splitlines())
for case in cases:
    case["projicio"] = [next(output) for _ in case["lonlat"]]


def to_crs_order(crs_info, lon, lat, height):
    unit = unit_factor[str(crs_info["axes"][0][1])]
    a, b = math.radians(lat) / unit, math.radians(lon) / unit
    first, second = (a, b) if crs_info["axes"][0][0] == "north" else (b, a)
    return first, second, height


def from_crs_order(crs_info, first, second, height):
    unit = unit_factor[str(crs_info["axes"][0][1])]
    a, b = math.degrees(first * unit), math.degrees(second * unit)
    lat, lon = (a, b) if crs_info["axes"][0][0] == "north" else (b, a)
    return lon, lat, height


def proj_results(case):
    pipeline = subprocess.run(
        ["projinfo", "-k", "operation", f"EPSG:{case['code']}", "-o", "PROJ", "-q", "--single-line"],
        capture_output=True, text=True,
    )
    if pipeline.returncode != 0 or not pipeline.stdout.strip():
        return None
    source, target = case["source_crs"], case["target_crs"]
    text = ""
    for point in source_points(case):
        if source["kind"] == "geocentric":
            coordinates = point
        else:
            coordinates = to_crs_order(source, *point)
        text += " ".join(repr(v) for v in coordinates) + f" {COORDINATE_EPOCH!r}\n"
    completed = subprocess.run(["cct", "-d", "12", *pipeline.stdout.split()], input=text, capture_output=True, text=True)
    if completed.returncode != 0:
        return None
    results = []
    for line in completed.stdout.splitlines():
        values = line.split()[:3]
        if len(values) < 3 or any("inf" in v or "*" in v for v in values):
            results.append(None)
            continue
        numbers = [float(v) for v in values]
        results.append(tuple(numbers) if target["kind"] == "geocentric" else from_crs_order(target, *numbers))
    return results


def distance(case, proj, projicio):
    values = [float(v) for v in projicio.split()]
    if case["target_crs"]["kind"] == "geocentric":
        return math.dist(proj, values)
    lon_difference = (values[0] - proj[0] + 180.0) % 360.0 - 180.0
    horizontal = math.hypot(lon_difference * math.cos(math.radians(proj[1])), values[1] - proj[1]) * METRES_PER_DEGREE
    both_3d = case["source_crs"]["kind"] == case["target_crs"]["kind"] == "geographic 3D"
    return math.hypot(horizontal, values[2] - proj[2]) if both_3d else horizontal


def judge(case):
    proj = proj_results(case)
    projicio_refuses = any(line.startswith("error ") for line in case["projicio"])
    proj_fails = proj is None or any(p is None for p in proj)
    if projicio_refuses and proj_fails:
        return case, "both refuse", None, case["projicio"][0]
    if projicio_refuses:
        return case, "projicio refuses", None, case["projicio"][0]
    if proj_fails:
        return case, "proj fails", None, ""
    worst = max(distance(case, p, l) for p, l in zip(proj, case["projicio"]))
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
    if verdict in ("differs", "projicio refuses", "proj fails") and not examples[key]:
        examples[key] = f"EPSG:{case['code']} {verdict} {message[:100]}"

print("method\tagrees\tdiffers\tprojicio_refuses\tproj_fails\tboth_refuse\tworst_m\texample")
for key in sorted(by_method, key=lambda k: -sum(by_method[k].values())):
    v = by_method[key]
    print(f"{key[0]} {key[1]}\t{v['agrees']}\t{v['differs']}\t{v['projicio refuses']}\t{v['proj fails']}\t{v['both refuse']}\t{worst_by_method[key]:.3g}\t{examples[key]}")
total = defaultdict(int)
for _, verdict, _, _ in results:
    total[verdict] += 1
print("operations:", len(cases), "totals:", dict(total))
failures = total["differs"] + total["projicio refuses"]
if failures == 0:
    print(f"PROOF PASS: every operation proj runs is within {TOLERANCE_METRES * 1000:g} mm of cct, {total['agrees']} operations")
else:
    print(f"PROOF FAIL: {total['differs']} differ by more than {TOLERANCE_METRES * 1000:g} mm, {total['projicio refuses']} refused by projicio only")
sys.exit(0 if failures == 0 else 1)
