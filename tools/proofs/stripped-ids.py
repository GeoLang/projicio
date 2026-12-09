# proof: projicio runs a projected crs whose PROJJSON has every id removed exactly as it runs the crs by EPSG code, as PROJ matches methods and parameters by name
# input: projinfo -o PROJJSON for every current EPSG projected crs over an EPSG geographic 2D crs, with every "id" and "ids" member removed
#        and the crs, its base_crs and its conversion renamed "unknown", as gdalwarp writes a crs with no EPSG code (a known name matches the registry),
#        and the centre of the crs's largest area of use
# for each crs: projicio transform from the base crs to the projected crs at the centre, and from the projected crs back to the base crs at that result,
#        once with both crs given as EPSG codes and once with both given as the stripped PROJJSON (the base as the projected crs's base_crs)
# pass: every result agrees both ways, within 1e-6 of the projected unit forward and 1e-11 of the base unit inverse (about 1 micrometre),
#       or both refuse, since projinfo writes parameter values to 15 significant digits
import json
import os
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

TOLERANCES = {"forward": 1e-6, "inverse": 1e-11}

binary = os.path.expanduser(sys.argv[1])
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
# projinfo fails with "database or disk is full" when sqlite's temporary files go to a full /home
environment = dict(os.environ, SQLITE_TMPDIR="/tmp")
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)

crs_rows = db.execute(
    "SELECT p.code, p.geodetic_crs_code FROM projected_crs p "
    "JOIN geodetic_crs g ON g.auth_name = p.geodetic_crs_auth_name AND g.code = p.geodetic_crs_code "
    "WHERE p.auth_name = 'EPSG' AND p.deprecated = 0 AND p.geodetic_crs_auth_name = 'EPSG' "
    "AND g.type = 'geographic 2D' ORDER BY p.code"
).fetchall()


def largest_extent_centre(code):
    rows = db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = 'projected_crs' AND u.object_auth_name = 'EPSG' AND u.object_code = ?",
        (code,),
    ).fetchall()
    extents = [(w, s, e + 360.0 if w > e else e, n) for w, s, e, n in rows]
    if not extents:
        return None
    west, south, east, north = max(extents, key=lambda x: (x[2] - x[0]) * (x[3] - x[1]))
    lon = (west + east) / 2.0
    return (lon - 360.0 if lon > 180.0 else lon, (south + north) / 2.0)


def without_ids(value):
    if isinstance(value, dict):
        return {key: without_ids(child) for key, child in value.items() if key not in ("id", "ids")}
    if isinstance(value, list):
        return [without_ids(child) for child in value]
    return value


def transform(source, target, x, y):
    completed = subprocess.run([binary, "transform", "--from", source, "--to", target, "--", repr(x), repr(y)], capture_output=True, text=True)
    return (completed.stdout + completed.stderr).strip()


def run_case(case):
    code, base, centre = case
    if centre is None:
        return code, None
    completed = subprocess.run(["projinfo", "-o", "PROJJSON", "-q", "--single-line", f"EPSG:{code}"], capture_output=True, text=True, env=environment)
    if completed.returncode != 0:
        return code, None
    stripped = without_ids(json.loads(completed.stdout))
    stripped["name"] = stripped["base_crs"]["name"] = stripped["conversion"]["name"] = "unknown"
    stripped_projected = json.dumps(stripped)
    stripped_base = json.dumps(stripped["base_crs"])
    by_code_forward = transform(f"EPSG:{base}", f"EPSG:{code}", *centre)
    stripped_forward = transform(stripped_base, stripped_projected, *centre)
    values = by_code_forward.split()
    if by_code_forward.startswith("Error") or len(values) != 3:
        return code, (by_code_forward, stripped_forward, None, None)
    x, y = float(values[0]), float(values[1])
    by_code_inverse = transform(f"EPSG:{code}", f"EPSG:{base}", x, y)
    stripped_inverse = transform(stripped_projected, stripped_base, x, y)
    return code, (by_code_forward, stripped_forward, by_code_inverse, stripped_inverse)


with ThreadPoolExecutor(16) as pool:
    results = list(pool.map(run_case, [(code, base, largest_extent_centre(code)) for code, base in crs_rows]))

counts = Counter()
examples = {}


def within_tolerance(direction, by_code, stripped):
    if by_code.startswith("Error") or stripped.startswith("Error"):
        return False
    pairs = zip(map(float, by_code.split()), map(float, stripped.split()))
    return all(abs(a - b) <= TOLERANCES[direction] for a, b in pairs)


def compare(direction, code, by_code, stripped):
    if by_code.startswith("Error") and stripped.startswith("Error"):
        verdict = "both refuse"
    elif within_tolerance(direction, by_code, stripped):
        verdict = "agree"
    elif stripped.startswith("Error"):
        verdict = "stripped refuses"
    else:
        verdict = "different"
    counts[(direction, verdict)] += 1
    if verdict not in ("agree", "both refuse"):
        print("fail", direction, f"EPSG:{code}", verdict, sep="\t", file=sys.stderr)
        examples.setdefault((direction, verdict), f"EPSG:{code}\n      by code:  {by_code[:300]}\n      stripped: {stripped[:300]}")


skipped = 0
for code, result in results:
    if result is None:
        skipped += 1
        continue
    by_code_forward, stripped_forward, by_code_inverse, stripped_inverse = result
    compare("forward", code, by_code_forward, stripped_forward)
    if by_code_inverse is not None:
        compare("inverse", code, by_code_inverse, stripped_inverse)

print("direction\tverdict\tcount")
for (direction, verdict), n in sorted(counts.items()):
    print(f"{direction}\t{verdict}\t{n}")
for (direction, verdict), example in sorted(examples.items()):
    print("example", direction, verdict, example, sep="\t")
print(f"crs without an area of use or a projinfo PROJJSON, not compared: {skipped}")

agreeing = {direction: counts[(direction, "agree")] for direction in ("forward", "inverse")}
failures = sum(n for (_, verdict), n in counts.items() if verdict not in ("agree", "both refuse"))
summary = f"{len(crs_rows) - skipped} projected crs, {agreeing['forward']} forward and {agreeing['inverse']} inverse results agree"
if not failures:
    print(f"PROOF PASS: {summary}, the rest refused both ways")
    sys.exit(0)
print(f"PROOF FAIL: {failures} results differ or refuse only stripped, of {summary}")
sys.exit(1)
