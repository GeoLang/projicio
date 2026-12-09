# proof: projicio runs, by code, every current EPSG operation and every registry PROJ-authority operation between EPSG crs whose source or target crs is vertical, compound or engineering, and every concatenated operation between geodetic crs, as PROJ does
# input: per operation, 5 points inside its area of use in the source crs (vertical: longitude latitude in degrees, projected and geocentric: cs2cs from EPSG:4326, engineering: cct inverse of a target point), height 100, run forward, then inverse on cct's forward answer; cct runs the pipeline projinfo -k operation prints, with the proj-data grids; time-dependent operations run at epoch 2020 on both sides
# pass: at every point both answer within 1 mm (horizontal, angles at 111320 m per degree) and 1 mm in height, or both refuse; a point that cannot be built in the source crs is listed and fails the proof; operations both refuse at every point are listed
import math
import os
import sqlite3
import subprocess
import sys

POINT_FRACTIONS = [(0.5, 0.5), (0.25, 0.25), (0.25, 0.75), (0.75, 0.25), (0.75, 0.75)]
LATTICE_FRACTIONS = [(x / 10.0, y / 10.0) for x in range(1, 10) for y in range(1, 10)]
POINTS_PER_OPERATION = len(POINT_FRACTIONS)
COORDINATE_EPOCH = 2020.0
TOLERANCE_METRES = 0.001
METRES_PER_DEGREE = 111320.0
SOURCE_HEIGHT = 100.0
LATITUDE_FIRST_HEAD = "+proj=pipeline +step +proj=axisswap +order=2,1"

binary = sys.argv[1]
PROOF = "operations-by-code"
# projicio's tools/proj-agreement/deliberate_differences.tsv lists the cases where projicio gives the right answer and PROJ 9.9.0 does not
with open(os.environ["PROJICIO_DELIBERATE_DIFFERENCES"]) as table:
    deliberate_differences = {case for proof, case, _ in (line.split("\t") for line in table.read().splitlines()[1:]) if proof == PROOF}
grid_directory = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj"
proj_db = sys.argv[3] if len(sys.argv) > 3 else "/usr/share/proj/proj.db"
# PROJ reads proj.db from the first PROJ_DATA directory, so the given proj.db goes ahead of the grids
environment = dict(os.environ, PROJ_DATA=f"{os.path.dirname(proj_db)}:{grid_directory}", PROJ_NETWORK="OFF")
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)


def crs_kind(code):
    row = db.execute("SELECT type FROM geodetic_crs WHERE auth_name = 'EPSG' AND code = ?", (code,)).fetchone()
    if row:
        return row[0]
    for table in ("projected", "vertical", "compound", "engineering"):
        if db.execute(f"SELECT 1 FROM {table}_crs WHERE auth_name = 'EPSG' AND code = ?", (code,)).fetchone():
            return table
    return "unknown"


def compound_horizontal(code):
    row = db.execute(
        "SELECT horiz_crs_code FROM compound_crs WHERE auth_name = 'EPSG' AND code = ?", (code,)
    ).fetchone()
    return row[0] if row else None


# their method or one of their steps is a proj string, which the registry leaves out
LEFT_OUT = {
    "PROJ:S_JTSK_E_N_TO_S_JTSK05",
    "PROJ:S_JTSK_E_N_TO_S_JTSK05_E_N",
    "PROJ:S_JTSK_TO_S_JTSK05",
    "PROJ:S_JTSK_TO_S_JTSK05_E_N",
    "PROJ:ETRS89_TO_S_JTSK_E_N",
    "PROJ:S_JTSK_GEOG_TO_S_JTSK05_GEOG",
}


def operation_name(auth_name, code):
    return f"PROJ:{code}" if auth_name == "PROJ" else str(code)


operations = [
    (operation_name(auth_name, code), table, crs_kind(source), crs_kind(target), source, target)
    for auth_name, code, table, source, target in db.execute(
        "SELECT o.auth_name, o.code, o.table_name, o.source_crs_code, o.target_crs_code FROM coordinate_operation_view o "
        "WHERE o.auth_name IN ('EPSG', 'PROJ') AND o.deprecated = 0 AND o.table_name != 'conversion' "
        "AND o.source_crs_auth_name = 'EPSG' AND o.target_crs_auth_name = 'EPSG' "
        "AND (o.table_name = 'concatenated_operation' "
        "OR NOT (EXISTS (SELECT 1 FROM geodetic_crs g WHERE g.auth_name = 'EPSG' AND g.code = o.source_crs_code) "
        "AND EXISTS (SELECT 1 FROM geodetic_crs g WHERE g.auth_name = 'EPSG' AND g.code = o.target_crs_code))) "
        "ORDER BY o.auth_name, CAST(o.code AS INTEGER), o.code"
    )
    if operation_name(auth_name, code) not in LEFT_OUT
]


def time_dependent_operations():
    names = {
        operation_name(auth_name, code)
        for auth_name, code in db.execute(
            "SELECT auth_name, code FROM coordinate_operation_view WHERE auth_name IN ('EPSG', 'PROJ') "
            "AND (method_name LIKE 'Time-%' OR method_name LIKE '%velocit%' "
            "OR method_name LIKE 'Point motion%' OR method_name LIKE '%Deformation Model%') "
            "UNION SELECT auth_name, code FROM helmert_transformation WHERE auth_name IN ('EPSG', 'PROJ') "
            "AND (rate_tx IS NOT NULL OR epoch IS NOT NULL)"
        )
    }
    for auth_name, code, step_auth_name, step_code in db.execute(
        "SELECT operation_auth_name, operation_code, step_auth_name, step_code FROM concatenated_operation_step"
    ):
        if operation_name(step_auth_name, step_code) in names:
            names.add(operation_name(auth_name, code))
    return names


time_dependent = time_dependent_operations()


def authority_and_code(name):
    return ("PROJ", name[len("PROJ:"):]) if name.startswith("PROJ:") else ("EPSG", name)


def area_points(name, table, fractions):
    auth_name, code = authority_and_code(name)
    row = db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = ? AND u.object_auth_name = ? AND u.object_code = ? "
        "ORDER BY u.code LIMIT 1",
        (table, auth_name, code),
    ).fetchone()
    west, south, east, north = row
    if east < west:
        east += 360.0
    result = []
    for fraction_x, fraction_y in fractions:
        longitude = west + (east - west) * fraction_x
        if longitude > 180.0:
            longitude -= 360.0
        result.append((longitude, south + (north - south) * fraction_y))
    return result


def pipeline(name):
    auth_name, code = authority_and_code(name)
    result = subprocess.run(
        ["projinfo", "-k", "operation", f"{auth_name}:{code}", "-o", "PROJ", "-q", "--single-line"],
        capture_output=True, text=True, env=environment,
    )
    return result.stdout.strip() if result.returncode == 0 and result.stdout.strip() else None


def parse_triple(line):
    fields = line.split()
    try:
        values = tuple(float(field) for field in fields[:3])
    except ValueError:
        return None
    if len(values) != 3 or not all(math.isfinite(value) for value in values):
        return None
    return values


def cs2cs_from_wgs84(target_code, longitude, latitude):
    # cs2cs takes EPSG:4326 latitude first and answers in the target crs's own axis order
    result = subprocess.run(
        ["cs2cs", "-d", "9", "EPSG:4326", f"EPSG:{target_code}"],
        input=f"{latitude!r} {longitude!r} 0\n", capture_output=True, text=True, env=environment,
    )
    return parse_triple(result.stdout) if result.returncode == 0 else None


def northing_first(projected_code):
    orientation, = db.execute(
        "SELECT a.orientation FROM projected_crs p JOIN axis a ON a.coordinate_system_auth_name = p.coordinate_system_auth_name "
        "AND a.coordinate_system_code = p.coordinate_system_code WHERE p.auth_name = 'EPSG' AND p.code = ? "
        "AND a.coordinate_system_order = 1",
        (projected_code,),
    ).fetchone()
    return orientation == "north"


def projected_interpolation_crs(name):
    auth_name, code = authority_and_code(name)
    row = db.execute(
        "SELECT t.interpolation_crs_code FROM grid_transformation t JOIN projected_crs p "
        "ON p.auth_name = t.interpolation_crs_auth_name AND p.code = t.interpolation_crs_code "
        "WHERE t.auth_name = ? AND t.code = ?",
        (auth_name, code),
    ).fetchone()
    return row[0] if row else None


def source_point(name, kind, source_code, target_kind, target_code, arguments, longitude, latitude):
    if kind == "engineering" and arguments is not None and target_kind in ("projected", "geographic 2D", "geographic 3D"):
        # engineering crs have no link to EPSG:4326
        target_point = cs2cs_from_wgs84(target_code, longitude, latitude)
        return None if target_point is None else cct(arguments, True, (target_point[0], target_point[1], SOURCE_HEIGHT))
    horizontal_kind, horizontal_code = kind, source_code
    if kind == "compound":
        horizontal_code = compound_horizontal(source_code)
        horizontal_kind = crs_kind(horizontal_code)
    if kind == "vertical":
        interpolation_code = projected_interpolation_crs(name)
        if interpolation_code is not None:
            converted = cs2cs_from_wgs84(interpolation_code, longitude, latitude)
            if converted is None:
                return None
            # proj's tinshift reads easting first whatever the interpolation crs's axis order
            first, second = (converted[1], converted[0]) if northing_first(interpolation_code) else converted[:2]
            return (first, second, SOURCE_HEIGHT)
        if arguments is not None and arguments.startswith(LATITUDE_FIRST_HEAD):
            return (latitude, longitude, SOURCE_HEIGHT)
        return (longitude, latitude, SOURCE_HEIGHT)
    if horizontal_kind in ("geographic 2D", "geographic 3D"):
        if arguments is not None and arguments.startswith(LATITUDE_FIRST_HEAD):
            return (latitude, longitude, SOURCE_HEIGHT)
        return (longitude, latitude, SOURCE_HEIGHT)
    if horizontal_kind in ("projected", "geocentric"):
        converted = cs2cs_from_wgs84(horizontal_code, longitude, latitude)
        if converted is None:
            return None
        height = converted[2] if horizontal_kind == "geocentric" else SOURCE_HEIGHT
        return (converted[0], converted[1], height)
    return None


def cct(arguments, inverse, point, epoch=0.0):
    command = ["cct", "-d", "12"] + (["-I"] if inverse else []) + arguments.split()
    result = subprocess.run(
        command, input=f"{point[0]!r} {point[1]!r} {point[2]!r} {epoch!r}\n", capture_output=True, text=True, env=environment
    )
    return parse_triple(result.stdout) if result.returncode == 0 else None


def angular(kind):
    return kind in ("geographic 2D", "geographic 3D", "vertical")


cases = []
no_input = []
lattice_operations = []
for code, table, source_kind, target_kind, source_code, target_code in operations:
    arguments = pipeline(code)
    epoch = COORDINATE_EPOCH if code in time_dependent else None
    cct_epoch = 0.0 if epoch is None else epoch
    operation_cases = []
    for longitude, latitude in area_points(code, table, POINT_FRACTIONS):
        point = source_point(code, source_kind, source_code, target_kind, target_code, arguments, longitude, latitude)
        if point is None:
            no_input.append(f"{':'.join(authority_and_code(code))} ({source_kind} EPSG:{source_code}) at {longitude:.6f} {latitude:.6f}")
            continue
        forward = cct(arguments, False, point, cct_epoch) if arguments else None
        operation_cases.append((point, forward))
    if arguments and all(forward is None for _, forward in operation_cases):
        # grids that cover only part of an area of use, such as offshore chart datum grids, have no data at the five fixed points
        lattice_cases = []
        for longitude, latitude in area_points(code, table, LATTICE_FRACTIONS):
            point = source_point(code, source_kind, source_code, target_kind, target_code, arguments, longitude, latitude)
            forward = None if point is None else cct(arguments, False, point, cct_epoch)
            if forward is not None:
                lattice_cases.append((point, forward))
            if len(lattice_cases) == POINTS_PER_OPERATION:
                break
        if lattice_cases:
            lattice_operations.append(code)
            operation_cases = lattice_cases
    for point, forward in operation_cases:
        cases.append((code, epoch, "forward", point, forward))
        if forward is not None:
            cases.append((code, epoch, "inverse", forward, cct(arguments, True, forward, cct_epoch)))

batch_input = "".join(
    f"{direction} {code} {grid_directory} {point[0]!r} {point[1]!r} {point[2]!r}"
    + ("" if epoch is None else f" {epoch!r}")
    + "\n"
    for code, epoch, direction, point, reference in cases
)
batch = subprocess.run([binary], input=batch_input, capture_output=True, text=True)
if batch.returncode != 0:
    sys.exit(f"PROOF FAIL: {binary} exited {batch.returncode}: {batch.stderr[-2000:]}")
answers = batch.stdout.splitlines()
if len(answers) != len(cases):
    sys.exit(f"PROOF FAIL: {len(cases)} inputs, {len(answers)} answers")

kind_of_target = {code: target_kind for code, _, _, target_kind, _, _ in operations}
kind_of_source = {code: source_kind for code, _, source_kind, _, _, _ in operations}
counts = {"agree": 0, "both refuse": 0, "deliberate difference": 0}
failures = []
worst = (0.0, None)
answered_operations = set()
for (code, _, direction, point, reference), answer in zip(cases, answers):
    output_kind = kind_of_target[code] if direction == "forward" else kind_of_source[code]
    got = None if answer.startswith("error") else parse_triple(answer)
    label = f"{':'.join(authority_and_code(code))} {direction} at {point[0]!r} {point[1]!r} {point[2]!r}"
    if reference is None and got is None:
        counts["both refuse"] += 1
        continue
    answered_operations.add(code)
    if ':'.join(authority_and_code(code)) in deliberate_differences:
        counts["deliberate difference"] += 1
        continue
    if reference is None or got is None:
        failures.append(f"{label}: cct {reference}, projicio {answer}")
        continue
    scale = METRES_PER_DEGREE if angular(output_kind) else 1.0
    horizontal = scale * math.hypot(got[0] - reference[0], got[1] - reference[1])
    distance = max(horizontal, abs(got[2] - reference[2]))
    if distance > worst[0]:
        worst = (distance, label)
    if distance > TOLERANCE_METRES:
        failures.append(f"{label}: off {distance:.6f} m, cct {reference}, projicio {got}")
        continue
    counts["agree"] += 1

print(f"{len(operations)} operations, {len(cases)} cases, {len(no_input)} points with no source input")
print(f"agree within 1 mm: {counts['agree']}, both refuse: {counts['both refuse']}, deliberate differences: {counts['deliberate difference']}, failures: {len(failures)}")
print(f"worst agreement: {worst[0]:.9f} m ({worst[1]})")
refused_everywhere = [code for code, *_ in operations if code not in answered_operations]
print(f"operations PROJ refuses at the five fixed points, run at lattice points PROJ answers: {len(lattice_operations)}")
for code in lattice_operations:
    print(f"lattice points: {':'.join(authority_and_code(code))}")
print(f"operations both refuse at every point: {len(refused_everywhere)}")
for code in refused_everywhere:
    print(f"refused everywhere: {':'.join(authority_and_code(code))}")
for line in failures[:80] + no_input[:40]:
    print(line)
problems = len(failures) + len(no_input)
print("PROOF PASS" if problems == 0 else f"PROOF FAIL: {len(failures)} failures, {len(no_input)} points with no source input")
sys.exit(1 if problems else 0)
