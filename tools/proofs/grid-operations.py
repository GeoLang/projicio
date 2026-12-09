# proof: projicio agrees with PROJ for every current EPSG horizontal grid operation (NTv2, NADCON, NADCON5 2D and 3D, IGN geocentric grids, NTv1, the TIN methods 1138 and 1145)
# input: proj.db's grid operations, the grids in the proj-data directory, cct running the pipeline projinfo prints for each operation
# pass: at 5 points inside each operation's area of use, forward and inverse, both sides agree within 1 mm or both refuse, and no operation is skipped
# the NADCON5 3D and TIN operations run through the epsg_operation_batch example beside the grid_operation_batch binary,
# forward at the area points in the source crs's own axis order, inverse at cct's forward answer
import math
import os
from collections import namedtuple
import sqlite3
import subprocess
import sys

POINT_FRACTIONS = [(0.5, 0.5), (0.25, 0.25), (0.25, 0.75), (0.75, 0.25), (0.75, 0.75)]
TOLERANCE_METRES = 0.001
METRES_PER_DEGREE = 111320.0
METHODS = ("9615", "9613", "1074", "1087", "9614")
FACTORY_METHODS = ("1075", "1138", "1145")
# projinfo wraps a grid step between geographic CRSs in degrees, with an axisswap when the CRSs are latitude first
LATITUDE_FIRST_HEAD = ["+proj=pipeline", "+step", "+proj=axisswap", "+order=2,1", "+step", "+proj=unitconvert", "+xy_in=deg", "+xy_out=rad"]
LATITUDE_FIRST_TAIL = ["+step", "+proj=unitconvert", "+xy_in=rad", "+xy_out=deg", "+step", "+proj=axisswap", "+order=2,1"]
LONGITUDE_FIRST_HEAD = ["+proj=pipeline", "+step", "+proj=unitconvert", "+xy_in=deg", "+xy_out=rad"]
LONGITUDE_FIRST_TAIL = ["+step", "+proj=unitconvert", "+xy_in=rad", "+xy_out=deg"]

binary = sys.argv[1]
factory_binary = os.path.join(os.path.dirname(os.path.abspath(binary)), "epsg_operation_batch")
grid_directory = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj"
proj_db = sys.argv[3] if len(sys.argv) > 3 else "/usr/share/proj/proj.db"
# PROJ reads proj.db from the first PROJ_DATA directory, so the given proj.db goes ahead of the grids
environment = dict(os.environ, PROJ_DATA=f"{os.path.dirname(proj_db)}:{grid_directory}", PROJ_NETWORK="OFF")
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)

placeholders = ",".join("?" for _ in METHODS)
operations = db.execute(
    f"SELECT code, method_code FROM grid_transformation WHERE auth_name = 'EPSG' AND deprecated = 0 "
    f"AND method_code IN ({placeholders}) ORDER BY CAST(code AS INTEGER)",
    METHODS,
).fetchall()


def area_of_use(code):
    return db.execute(
        "SELECT e.west_lon, e.south_lat, e.east_lon, e.north_lat FROM usage u "
        "JOIN extent e ON e.auth_name = u.extent_auth_name AND e.code = u.extent_code "
        "WHERE u.object_table_name = 'grid_transformation' AND u.object_auth_name = 'EPSG' AND u.object_code = ? "
        "ORDER BY u.code LIMIT 1",
        (code,),
    ).fetchone()


def points(code):
    west, south, east, north = area_of_use(code)
    if east < west:
        east += 360.0
    result = []
    for fraction_x, fraction_y in POINT_FRACTIONS:
        longitude = west + (east - west) * fraction_x
        if longitude > 180.0:
            longitude -= 360.0
        result.append((longitude, south + (north - south) * fraction_y))
    return result


def pipeline(code):
    result = subprocess.run(
        ["projinfo", "-k", "operation", f"EPSG:{code}", "-o", "PROJ", "-q"],
        capture_output=True, text=True, env=environment,
    )
    if result.returncode != 0:
        return None
    return result.stdout.split()


def parse_point(line):
    fields = line.split()
    try:
        values = (float(fields[0]), float(fields[1]))
    except (IndexError, ValueError):
        return None
    return values if all(math.isfinite(value) for value in values) else None


def pipeline_axis_order(arguments):
    def wrapped(head, tail):
        return arguments[: len(head)] == head and arguments[-len(tail):] == tail and len(arguments) > len(head) + len(tail)

    if wrapped(LATITUDE_FIRST_HEAD, LATITUDE_FIRST_TAIL):
        return "latitude first"
    if wrapped(LONGITUDE_FIRST_HEAD, LONGITUDE_FIRST_TAIL) and "+proj=axisswap" not in arguments:
        return "longitude first"
    return None


def cct(arguments, latitude_first, inverse, longitude_latitudes):
    command = ["cct", "-d", "12"] + (["-I"] if inverse else []) + arguments
    stdin = "".join(
        f"{latitude!r} {longitude!r} 0 0\n" if latitude_first else f"{longitude!r} {latitude!r} 0 0\n"
        for longitude, latitude in longitude_latitudes
    )
    result = subprocess.run(command, input=stdin, capture_output=True, text=True, env=environment)
    lines = [line for line in result.stdout.splitlines() if line.strip()]
    if len(lines) != len(longitude_latitudes):
        if len(longitude_latitudes) == 1:
            return [None]
        return [cct(arguments, latitude_first, inverse, [point])[0] for point in longitude_latitudes]
    points = [parse_point(line) for line in lines]
    if not latitude_first:
        return points
    return [None if point is None else (point[1], point[0]) for point in points]


cases = []
references = []
skipped = []
for code, method_number in operations:
    method = str(method_number)
    arguments = pipeline(code)
    if arguments is None:
        skipped.append(f"EPSG:{code} method {method}: projinfo prints no pipeline")
        continue
    axis_order = pipeline_axis_order(arguments)
    if axis_order is None:
        skipped.append(f"EPSG:{code} method {method}: pipeline is not a degrees step wrapper: {' '.join(arguments)}")
        continue
    operation_points = points(code)
    for direction in ("forward", "inverse"):
        reference = cct(arguments, axis_order == "latitude first", direction == "inverse", operation_points)
        for (longitude, latitude), expected in zip(operation_points, reference):
            cases.append((code, method, direction, longitude, latitude))
            references.append(expected)

CrsAxes = namedtuple("CrsAxes", ["kind", "north_first"])
FactoryCase = namedtuple("FactoryCase", ["code", "method", "direction", "point", "reference", "answer_crs"])


def crs_axes(code):
    for table, kind in (("geodetic_crs", "geographic"), ("projected_crs", "projected")):
        row = db.execute(
            f"SELECT a.orientation FROM {table} c JOIN axis a ON a.coordinate_system_auth_name = c.coordinate_system_auth_name "
            "AND a.coordinate_system_code = c.coordinate_system_code "
            "WHERE c.auth_name = 'EPSG' AND c.code = ? AND a.coordinate_system_order = 1",
            (code,),
        ).fetchone()
        if row:
            return CrsAxes(kind=kind, north_first=row[0] == "north")
    raise ValueError(f"EPSG:{code} is neither a geodetic nor a projected crs in proj.db")


def native_points(code, longitude_latitudes):
    axes = crs_axes(code)
    if axes.kind == "geographic":
        return [(latitude, longitude) if axes.north_first else (longitude, latitude) for longitude, latitude in longitude_latitudes]
    # cs2cs takes EPSG:4326 latitude first and prints the projected crs's own axis order
    stdin = "".join(f"{latitude!r} {longitude!r}\n" for longitude, latitude in longitude_latitudes)
    result = subprocess.run(
        ["cs2cs", "-d", "12", "EPSG:4326", f"EPSG:{code}"],
        input=stdin, capture_output=True, text=True, env=environment, check=True,
    )
    return [parse_point(line) for line in result.stdout.splitlines()]


def native_distance(code, reference, answer):
    axes = crs_axes(code)
    if axes.kind == "projected":
        return math.hypot(answer[0] - reference[0], answer[1] - reference[1])
    latitude_index, longitude_index = (0, 1) if axes.north_first else (1, 0)
    return METRES_PER_DEGREE * math.hypot(
        (answer[longitude_index] - reference[longitude_index]) * math.cos(math.radians(reference[latitude_index])),
        answer[latitude_index] - reference[latitude_index],
    )


factory_operations = db.execute(
    "SELECT code, method_code, source_crs_code, target_crs_code FROM grid_transformation WHERE auth_name = 'EPSG' "
    f"AND deprecated = 0 AND method_code IN ({','.join('?' for _ in FACTORY_METHODS)}) ORDER BY CAST(code AS INTEGER)",
    FACTORY_METHODS,
).fetchall()
factory_cases = []
for code, method_number, source_code, target_code in factory_operations:
    method = str(method_number)
    arguments = pipeline(code)
    if arguments is None:
        skipped.append(f"EPSG:{code} method {method}: projinfo prints no pipeline")
        continue
    inputs = native_points(source_code, points(code))
    if any(point is None for point in inputs):
        skipped.append(f"EPSG:{code} method {method}: cs2cs puts an area point outside EPSG:{source_code}")
        continue
    forward = cct(arguments, False, False, inputs)
    answered = [reference for reference in forward if reference is not None]
    inverse = cct(arguments, False, True, answered) if answered else []
    factory_cases += [
        FactoryCase(code=code, method=method, direction="forward", point=point, reference=reference, answer_crs=target_code)
        for point, reference in zip(inputs, forward)
    ]
    factory_cases += [
        FactoryCase(code=code, method=method, direction="inverse", point=point, reference=reference, answer_crs=source_code)
        for point, reference in zip(answered, inverse)
    ]

batch_input = "".join(
    f"{direction} {code} {grid_directory} {longitude!r} {latitude!r}\n"
    for code, method, direction, longitude, latitude in cases
)
batch = subprocess.run([binary], input=batch_input, capture_output=True, text=True, check=True)
projicio_lines = batch.stdout.splitlines()
assert len(projicio_lines) == len(cases), (len(projicio_lines), len(cases))

failures = []
counts = {"agree": 0, "both refuse": 0}
by_method = {method: [0, 0] for method in METHODS}
worst = (0.0, None)
answered_operations = set()
for case, reference, projicio_line in zip(cases, references, projicio_lines):
    code, method, direction, longitude, latitude = case
    answered = not projicio_line.startswith("error")
    label = f"EPSG:{code} method {method} {direction} at {longitude:.6f} {latitude:.6f}"
    if reference is None and not answered:
        counts["both refuse"] += 1
        by_method[method][1] += 1
        continue
    answered_operations.add(str(code))
    if reference is None or not answered:
        failures.append(f"{label}: cct {reference}, projicio {projicio_line}")
        continue
    x, y = (float(value) for value in projicio_line.split())
    distance = METRES_PER_DEGREE * math.hypot((x - reference[0]) * math.cos(math.radians(latitude)), y - reference[1])
    if distance > worst[0]:
        worst = (distance, label)
    if distance > TOLERANCE_METRES:
        failures.append(f"{label}: off {distance:.6f} m")
        continue
    counts["agree"] += 1
    by_method[method][0] += 1

factory_input = "".join(
    f"{case.direction} {case.code} {grid_directory} {case.point[0]!r} {case.point[1]!r} 0\n" for case in factory_cases
)
factory_batch = subprocess.run([factory_binary], input=factory_input, capture_output=True, text=True, check=True)
factory_lines = factory_batch.stdout.splitlines()
assert len(factory_lines) == len(factory_cases), (len(factory_lines), len(factory_cases))
by_method.update({method: [0, 0] for method in FACTORY_METHODS})
for case, projicio_line in zip(factory_cases, factory_lines):
    answered = not projicio_line.startswith("error")
    label = f"EPSG:{case.code} method {case.method} {case.direction} at {case.point[0]:.6f} {case.point[1]:.6f}"
    if case.reference is None and not answered:
        counts["both refuse"] += 1
        by_method[case.method][1] += 1
        continue
    answered_operations.add(str(case.code))
    if case.reference is None or not answered:
        failures.append(f"{label}: cct {case.reference}, projicio {projicio_line}")
        continue
    x, y, _ = (float(value) for value in projicio_line.split())
    distance = native_distance(case.answer_crs, case.reference, (x, y))
    if distance > worst[0]:
        worst = (distance, label)
    if distance > TOLERANCE_METRES:
        failures.append(f"{label}: off {distance:.6f} m")
        continue
    counts["agree"] += 1
    by_method[case.method][0] += 1

print(
    f"{len(operations) + len(factory_operations)} operations, {len(cases) + len(factory_cases)} cases, "
    f"{len(skipped)} skipped"
)
for method, (agree, refuse) in by_method.items():
    print(f"method {method}: agree {agree}, both refuse {refuse}")
print(f"agree within 1 mm: {counts['agree']}, both refuse: {counts['both refuse']}, failures: {len(failures)}")
print(f"worst agreement: {worst[0]:.9f} m ({worst[1]})")
refused_everywhere = [str(row[0]) for row in [*operations, *factory_operations] if str(row[0]) not in answered_operations]
print(f"operations both refuse at every point: {len(refused_everywhere)}")
for code in refused_everywhere:
    print(f"refused everywhere: EPSG:{code}")
for line in skipped + failures:
    print(line)
problems = len(failures) + len(skipped)
print("PROOF PASS" if problems == 0 else f"PROOF FAIL: {len(failures)} failures, {len(skipped)} skipped")
sys.exit(1 if problems else 0)
