# proof: projicio runs every current velocity grid, point motion and deformation model operation in proj.db as PROJ does
# input: proj.db's operations with methods 1079, 1113, 1114, 1142, 1143, 1144 (forward at 5 area points, inverse at cct's forward answer, cct with the pipeline projinfo -k operation prints and a time column of 2020.0)
#        and the point motion operations (1086, 1120, 1139, 1141), each between its CRS at 2010 and at 2020, at the same points against cs2cs "EPSG:c@2010" "EPSG:c@2020"
#        and CoordinateMetadata pairs outside a point motion chain: EPSG:9000@2025 to EPSG:8999@2025 (a time-dependent Helmert run at the source epoch),
#        EPSG:8254@2010 to EPSG:7912@2020 (a point motion epoch change inside a datum pivot) and EPSG:7907@2020 to EPSG:4959@2020 (a static CRS cs2cs refuses)
# pass: every case agrees within 1 mm (angles at 111320 m per degree, heights in metres) or both refuse, and every point has a source input
import math
import os
from collections import namedtuple
import sqlite3
import subprocess
import sys

POINT_FRACTIONS = [(0.5, 0.5), (0.25, 0.25), (0.25, 0.75), (0.75, 0.25), (0.75, 0.75)]
TOLERANCE_METRES = 0.001
METRES_PER_DEGREE = 111320.0
SOURCE_HEIGHT = 100.0
COORDINATE_EPOCH = 2020.0
POINT_MOTION_EPOCHS = (2010.0, 2020.0)
TRANSFORMATION_METHODS = ("1079", "1113", "1114", "1142", "1143", "1144")
POINT_MOTION_METHODS = ("1086", "1120", "1139", "1141")
# source and target as cs2cs reads them, and a point in the source CRS's own axis order
CoordinateMetadataPair = namedtuple("CoordinateMetadataPair", "source target point")
COORDINATE_METADATA_PAIRS = [
    CoordinateMetadataPair("EPSG:9000@2025", "EPSG:8999@2025", (50.0, 10.0, 0.0)),
    CoordinateMetadataPair("EPSG:8254@2010", "EPSG:7912@2020", (60.0, -100.0, 100.0)),
    CoordinateMetadataPair("EPSG:7907@2020", "EPSG:4959@2020", (-41.3, 174.8, 100.0)),
]
Case = namedtuple("Case", "operation label angular reference answer")
LATITUDE_FIRST_HEAD = "+proj=pipeline +step +proj=axisswap +order=2,1"

examples = sys.argv[1]
grid_directory = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj"
proj_db = sys.argv[3] if len(sys.argv) > 3 else "/usr/share/proj/proj.db"
# PROJ reads proj.db from the first PROJ_DATA directory, so the given proj.db goes ahead of the grids
environment = dict(os.environ, PROJ_DATA=f"{os.path.dirname(proj_db)}:{grid_directory}", PROJ_NETWORK="OFF")
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)


def crs_kind(code):
    row = db.execute("SELECT type FROM geodetic_crs WHERE auth_name = 'EPSG' AND code = ?", (code,)).fetchone()
    if row:
        return row[0]
    if db.execute("SELECT 1 FROM vertical_crs WHERE auth_name = 'EPSG' AND code = ?", (code,)).fetchone():
        return "vertical"
    return "unknown"


def operations_with(methods):
    placeholders = ",".join("?" for _ in methods)
    return db.execute(
        "SELECT auth_name, code, table_name, source_crs_code, target_crs_code FROM coordinate_operation_view "
        f"WHERE auth_name IN ('EPSG', 'PROJ') AND deprecated = 0 AND method_code IN ({placeholders}) "
        "ORDER BY auth_name, CAST(code AS INTEGER), code",
        methods,
    ).fetchall()


def operation_name(auth_name, code):
    return f"PROJ:{code}" if auth_name == "PROJ" else str(code)


def area_points(auth_name, code, table):
    west, south, east, north = db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = ? AND u.object_auth_name = ? AND u.object_code = ? "
        "ORDER BY u.code LIMIT 1",
        (table, auth_name, code),
    ).fetchone()
    if east < west:
        east += 360.0
    points = []
    for fraction_x, fraction_y in POINT_FRACTIONS:
        longitude = west + (east - west) * fraction_x
        if longitude > 180.0:
            longitude -= 360.0
        points.append((longitude, south + (north - south) * fraction_y))
    return points


def parse_triple(line):
    try:
        values = tuple(float(field) for field in line.split()[:3])
    except ValueError:
        return None
    if len(values) != 3 or not all(math.isfinite(value) for value in values):
        return None
    return values


def pipeline(auth_name, code):
    result = subprocess.run(
        ["projinfo", "-k", "operation", f"{auth_name}:{code}", "-o", "PROJ", "-q", "--single-line"],
        capture_output=True, text=True, env=environment,
    )
    return result.stdout.strip() if result.returncode == 0 and result.stdout.strip() else None


def cct(arguments, inverse, point):
    command = ["cct", "-d", "12"] + (["-I"] if inverse else []) + arguments.split()
    result = subprocess.run(
        command, input=f"{point[0]!r} {point[1]!r} {point[2]!r} {COORDINATE_EPOCH!r}\n",
        capture_output=True, text=True, env=environment,
    )
    return parse_triple(result.stdout) if result.returncode == 0 else None


def crs_and_epoch_options(crs, option):
    code, _, epoch = crs.partition("@")
    return ([option, epoch] if epoch else []), code


def cs2cs(source, target, point):
    # cs2cs 9.9.0 crashes on "EPSG:c@epoch", its proj_crs_is_dynamic call logs through a null context, and --s_epoch builds the same coordinate metadata
    source_options, source_crs = crs_and_epoch_options(source, "--s_epoch")
    target_options, target_crs = crs_and_epoch_options(target, "--t_epoch")
    result = subprocess.run(
        ["cs2cs", "-d", "12"] + source_options + target_options + [source_crs, target_crs],
        input=f"{point[0]!r} {point[1]!r} {point[2]!r}\n", capture_output=True, text=True, env=environment,
    )
    return parse_triple(result.stdout) if result.returncode == 0 else None


def geocentric_point(code, longitude, latitude):
    return cs2cs("EPSG:4326", f"EPSG:{code}", (latitude, longitude, SOURCE_HEIGHT))


def transformation_source_point(kind, code, arguments, longitude, latitude):
    if kind == "vertical":
        return (longitude, latitude, SOURCE_HEIGHT)
    if kind in ("geographic 2D", "geographic 3D"):
        if arguments is not None and arguments.startswith(LATITUDE_FIRST_HEAD):
            return (latitude, longitude, SOURCE_HEIGHT)
        return (longitude, latitude, SOURCE_HEIGHT)
    if kind == "geocentric":
        return geocentric_point(code, longitude, latitude)
    return None


def run_batch(binary, arguments, lines):
    result = subprocess.run([os.path.join(examples, binary)] + arguments, input="".join(lines), capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"PROOF FAIL: {binary} exited {result.returncode}: {result.stderr[-2000:]}")
    answers = result.stdout.splitlines()
    if len(answers) != len(lines):
        sys.exit(f"PROOF FAIL: {binary} answered {len(answers)} of {len(lines)} lines")
    return answers


no_input = []
cases = []

transformation_cases = []
for auth_name, code, table, source_code, target_code in operations_with(TRANSFORMATION_METHODS):
    name = operation_name(auth_name, code)
    source_kind, target_kind = crs_kind(source_code), crs_kind(target_code)
    arguments = pipeline(auth_name, code)
    for longitude, latitude in area_points(auth_name, code, table):
        point = transformation_source_point(source_kind, source_code, arguments, longitude, latitude)
        if point is None:
            no_input.append(f"{auth_name}:{code} ({source_kind} EPSG:{source_code}) at {longitude:.6f} {latitude:.6f}")
            continue
        forward = cct(arguments, False, point) if arguments else None
        transformation_cases.append((name, "forward", target_kind, point, forward))
        if forward is not None:
            transformation_cases.append((name, "inverse", source_kind, forward, cct(arguments, True, forward)))
answers = run_batch(
    "epsg_operation_batch", [],
    [f"{direction} {name} {grid_directory} {point[0]!r} {point[1]!r} {point[2]!r} {COORDINATE_EPOCH!r}\n"
     for name, direction, _, point, _ in transformation_cases],
)
for (name, direction, output_kind, point, reference), answer in zip(transformation_cases, answers):
    label = f"{name} {direction} at {point[0]!r} {point[1]!r} {point[2]!r}"
    cases.append(Case(name, label, output_kind != "geocentric", reference, answer))

point_motion_cases = []
source_epoch, target_epoch = POINT_MOTION_EPOCHS
for auth_name, code, table, crs_code, _ in operations_with(POINT_MOTION_METHODS):
    kind = crs_kind(crs_code)
    for longitude, latitude in area_points(auth_name, code, table):
        if kind == "geocentric":
            point = geocentric_point(crs_code, longitude, latitude)
            batch_point = point
        else:
            # cs2cs takes EPSG geographic CRSs latitude first, candidate_operations_batch longitude first
            point = (latitude, longitude, SOURCE_HEIGHT)
            batch_point = (longitude, latitude, SOURCE_HEIGHT)
        if point is None:
            no_input.append(f"{auth_name}:{code} ({kind} EPSG:{crs_code}) at {longitude:.6f} {latitude:.6f}")
            continue
        reference = cs2cs(f"EPSG:{crs_code}@{source_epoch!r}", f"EPSG:{crs_code}@{target_epoch!r}", point)
        if reference is not None and kind != "geocentric":
            reference = (reference[1], reference[0], reference[2])
        point_motion_cases.append((f"{auth_name}:{code}", kind, crs_code, batch_point, reference))
answers = run_batch(
    "candidate_operations_batch", [grid_directory],
    [f"EPSG:{crs_code}@{source_epoch!r} EPSG:{crs_code}@{target_epoch!r} {point[0]!r} {point[1]!r} {point[2]!r}\n"
     for _, _, crs_code, point, _ in point_motion_cases],
)
for (name, kind, crs_code, point, reference), answer in zip(point_motion_cases, answers):
    label = f"{name} EPSG:{crs_code} {source_epoch} to {target_epoch} at {point[0]!r} {point[1]!r} {point[2]!r}"
    cases.append(Case(name, label, kind != "geocentric", reference, answer))

# every pair is between geographic CRSs, latitude first in cs2cs and longitude first in candidate_operations_batch
metadata_references = []
for pair in COORDINATE_METADATA_PAIRS:
    reference = cs2cs(pair.source, pair.target, pair.point)
    metadata_references.append(None if reference is None else (reference[1], reference[0], reference[2]))
answers = run_batch(
    "candidate_operations_batch", [grid_directory],
    [f"{pair.source} {pair.target} {pair.point[1]!r} {pair.point[0]!r} {pair.point[2]!r}\n" for pair in COORDINATE_METADATA_PAIRS],
)
for pair, reference, answer in zip(COORDINATE_METADATA_PAIRS, metadata_references, answers):
    cases.append(Case(None, f"{pair.source} to {pair.target} at {pair.point!r}", True, reference, answer))

counts = {"agree": 0, "both refuse": 0}
failures = []
worst = (0.0, None)
answered_operations = set()
for case in cases:
    got = None if case.answer.startswith("error") else parse_triple(case.answer)
    if case.reference is None and got is None:
        counts["both refuse"] += 1
        continue
    answered_operations.add(case.operation)
    if case.reference is None or got is None:
        failures.append(f"{case.label}: PROJ {case.reference}, projicio {case.answer}")
        continue
    scale = METRES_PER_DEGREE if case.angular else 1.0
    horizontal = scale * math.hypot(got[0] - case.reference[0], got[1] - case.reference[1])
    distance = max(horizontal, abs(got[2] - case.reference[2]))
    if distance > worst[0]:
        worst = (distance, case.label)
    if distance > TOLERANCE_METRES:
        failures.append(f"{case.label}: off {distance:.6f} m, PROJ {case.reference}, projicio {got}")
        continue
    counts["agree"] += 1

print(f"{len(transformation_cases)} transformation cases, {len(point_motion_cases)} point motion cases, {len(COORDINATE_METADATA_PAIRS)} CoordinateMetadata pairs, {len(no_input)} points with no source input")
print(f"agree within 1 mm: {counts['agree']}, both refuse: {counts['both refuse']}, failures: {len(failures)}")
print(f"worst agreement: {worst[0]:.9f} m ({worst[1]})")
operations_in_cases = list(dict.fromkeys(case.operation for case in cases if case.operation is not None))
refused_everywhere = [name for name in operations_in_cases if name not in answered_operations]
print(f"operations both refuse at every point: {len(refused_everywhere)}")
for name in refused_everywhere:
    print(f"refused everywhere: {name}")
for line in failures[:80] + no_input[:40]:
    print(line)
problems = len(failures) + len(no_input)
print("PROOF PASS" if problems == 0 else f"PROOF FAIL: {len(failures)} failures, {len(no_input)} points with no source input")
sys.exit(1 if problems else 0)
