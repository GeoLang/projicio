# proof: projicio's grid operations agree with PROJ for every current EPSG NADCON, NTv1 and NTv2 operation whose grid is in proj-datumgrid-1.8, read from those original files
# input: proj.db's grid operations and grid alternatives, the NTv2, NTv1 and CTable2 files of proj-datumgrid-1.8, cct running hgridshift on the same file
# pass: at 5 points inside each operation's area of use, forward and inverse, both sides agree within 1 mm or both refuse
import math
import sqlite3
import subprocess
import sys
from pathlib import Path

POINT_FRACTIONS = [(0.5, 0.5), (0.25, 0.25), (0.25, 0.75), (0.75, 0.25), (0.75, 0.75)]
TOLERANCE_METRES = 0.001
METRES_PER_DEGREE = 111320.0

binary = sys.argv[1]
grid_directory = Path(sys.argv[2])
proj_db = sys.argv[3] if len(sys.argv) > 3 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
available = {path.name for path in grid_directory.iterdir()}

operations = db.execute(
    "SELECT g.code, g.method_code, g.grid_param_code, g.grid_name, g.grid2_param_code, g.grid2_name, "
    "ga.old_proj_grid_name, ga.inverse_direction "
    "FROM grid_transformation g JOIN grid_alternatives ga ON ga.original_grid_name = g.grid_name "
    "WHERE g.auth_name = 'EPSG' AND g.deprecated = 0 AND g.method_code IN ('9613', '9614', '9615') "
    "ORDER BY CAST(g.code AS INTEGER)"
).fetchall()
operations = [operation for operation in operations if operation[6] in available]
if not operations:
    sys.exit(f"PROOF FAIL: no operation's grid is in {grid_directory}")


def area_of_use(code):
    return db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = 'grid_transformation' AND u.object_auth_name = 'EPSG' AND u.object_code = ? "
        "ORDER BY u.code LIMIT 1",
        (code,),
    ).fetchone()


def cct(grid_path, inverse_direction, inverse, longitude, latitude):
    hgridshift = f"+step {'+inv ' if inverse_direction else ''}+proj=hgridshift +grids={grid_path}"
    pipeline = f"+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad {hgridshift} +step +proj=unitconvert +xy_in=rad +xy_out=deg"
    command = ["cct", "-d", "12"] + (["-I"] if inverse else []) + pipeline.split()
    result = subprocess.run(command, input=f"{longitude} {latitude} 0 0\n", capture_output=True, text=True)
    fields = result.stdout.split()
    # cct prints inf or an error record for a point outside every grid
    if result.returncode != 0 or len(fields) < 2:
        return None
    try:
        values = (float(fields[0]), float(fields[1]))
    except ValueError:
        return None
    if not all(math.isfinite(value) for value in values):
        return None
    return values


cases = []
for code, method, parameter, grid_name, parameter2, grid2_name, old_name, inverse_direction in operations:
    west, south, east, north = area_of_use(code)
    if east < west:
        east += 360.0
    grid_files = f"{parameter} {grid_name}" + (f" {parameter2} {grid2_name}" if grid2_name else "")
    for fraction_x, fraction_y in POINT_FRACTIONS:
        longitude = west + (east - west) * fraction_x
        if longitude > 180.0:
            longitude -= 360.0
        latitude = south + (north - south) * fraction_y
        for direction in ("forward", "inverse"):
            cases.append((code, method, old_name, inverse_direction, direction, longitude, latitude, grid_files))

batch_input = "".join(
    f"{direction} {code} {grid_directory} {longitude!r} {latitude!r}\n"
    for code, method, old_name, inverse_direction, direction, longitude, latitude, grid_files in cases
)
batch = subprocess.run([binary], input=batch_input, capture_output=True, text=True, check=True)
projicio_lines = batch.stdout.splitlines()
assert len(projicio_lines) == len(cases), (len(projicio_lines), len(cases))

failures = []
counts = {"agree": 0, "both refuse": 0}
worst = (0.0, None)
for case, projicio_line in zip(cases, projicio_lines):
    code, method, old_name, inverse_direction, direction, longitude, latitude, grid_files = case
    reference = cct(grid_directory / old_name, inverse_direction == 1, direction == "inverse", longitude, latitude)
    answered = not projicio_line.startswith("error")
    if reference is None and not answered:
        counts["both refuse"] += 1
        continue
    if reference is None or not answered:
        failures.append(f"EPSG:{code} {direction} {old_name} at {longitude:.6f} {latitude:.6f}: cct {reference}, projicio {projicio_line}")
        continue
    x, y = (float(value) for value in projicio_line.split())
    distance = METRES_PER_DEGREE * math.hypot((x - reference[0]) * math.cos(math.radians(latitude)), y - reference[1])
    if distance > worst[0]:
        worst = (distance, f"EPSG:{code} {direction} {old_name}")
    if distance > TOLERANCE_METRES:
        failures.append(f"EPSG:{code} {direction} {old_name} at {longitude:.6f} {latitude:.6f}: off {distance:.6f} m")
        continue
    counts["agree"] += 1

grids = sorted({operation[6] for operation in operations})
print(f"{len(operations)} operations, {len(cases)} cases, grids: {' '.join(grids)}")
print(f"agree within 1 mm: {counts['agree']}, both refuse: {counts['both refuse']}, failures: {len(failures)}")
print(f"worst agreement: {worst[0]:.9f} m ({worst[1]})")
for failure in failures:
    print(failure)
print("PROOF PASS" if not failures else f"PROOF FAIL: {len(failures)} cases")
sys.exit(1 if failures else 0)
