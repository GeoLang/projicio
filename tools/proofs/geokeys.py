# proof: projicio reads a GeoTIFF's geokeys into the CRS GDAL 3.12 reads, and writes geokeys that GDAL reads back as the CRS it reads from its own keys
# input: every current EPSG geographic 2D, geographic 3D and projected CRS in proj.db, each written by gdal.Translate(outputSRS=...) to a 1x1 GeoTIFF
#        twice: with the code "EPSG:<code>", and with the CRS's PROJJSON with every id removed, so GDAL writes user-defined keys
#        (not WKT2: its BASEGEOGCRS drops a base CRS unit other than the degree, so GDAL writes ATF (Paris) in degrees)
# read pass: projicio's Crs::from_geokeys of the file's keys is_equivalent_to (Criterion::Equivalent) the CRS GDAL reads from the file
# write pass: GDAL reads a GeoTIFF holding projicio's Crs::to_geokeys keys as a CRS equivalent to the one it reads from a file it wrote from the same PROJJSON
#             (from "EPSG:<code>" GDAL also knows the ellipsoid code PROJJSON leaves out under a datum id, and writes VerticalGeoKey 5019 for EPSG:11046 from it)
# no geokeys: projicio's Crs::to_geokeys gives none, a pass where GDAL writes no geokeys either and keeps the CRS in a .aux.xml
# refusal: projicio raises an error; a write refusal is expected where GDAL itself writes no plain keys (an ESRI PE string or no geokeys)
import json
import os
import re
import sqlite3
import struct
import subprocess
import sys
import tempfile
from collections import Counter

from osgeo import gdal, osr

gdal.UseExceptions()
gdal.PushErrorHandler("CPLQuietErrorHandler")
# gdal writes a CRS without a geokey form to a .aux.xml side file, which would hide it from this proof
gdal.SetConfigOption("GDAL_PAM_ENABLED", "NO")

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
crs_rows = [
    (code, kind)
    for code, kind in db.execute(
        "SELECT code, type FROM geodetic_crs WHERE auth_name = 'EPSG' AND deprecated = 0 "
        "AND type IN ('geographic 2D', 'geographic 3D') "
        "UNION ALL SELECT code, 'projected' FROM projected_crs WHERE auth_name = 'EPSG' AND deprecated = 0"
    )
]

work = tempfile.mkdtemp(prefix="projicio-geokeys-")
source = gdal.GetDriverByName("MEM").Create("", 1, 1, 1, gdal.GDT_Byte)
source.SetGeoTransform([0.0, 1.0, 0.0, 0.0, 0.0, -1.0])


def without_ids(value):
    if isinstance(value, dict):
        return {key: without_ids(item) for key, item in value.items() if key not in ("id", "ids")}
    if isinstance(value, list):
        return [without_ids(item) for item in value]
    return value


def one_line(projjson):
    return json.dumps(json.loads(projjson), separators=(",", ":"))


def gdal_read(path):
    srs = gdal.Open(path).GetSpatialRef()
    return None if srs is None else one_line(srs.ExportToPROJJSON())


def write_tiff(path, keys, version_minor):
    # a 1x1 byte GeoTIFF whose GeoKeyDirectory, GeoDoubleParams and GeoAsciiParams hold exactly the given keys
    directory = [1, 1, version_minor, len(keys)]
    doubles = []
    ascii_text = ""
    for key_id, kind, value in sorted(keys, key=lambda key: key[0]):
        if kind == "short":
            directory += [key_id, 0, 1, value]
        elif kind == "doubles":
            directory += [key_id, 34736, len(value), len(doubles)]
            doubles += value
        else:
            text = value + "|"
            directory += [key_id, 34737, len(text), len(ascii_text)]
            ascii_text += text
    ascii_bytes = ascii_text.encode("latin-1") + b"\0"
    entries = [
        (256, 3, 1, 1),
        (257, 3, 1, 1),
        (258, 3, 1, 8),
        (259, 3, 1, 1),
        (262, 3, 1, 1),
        (273, 4, 1, None),
        (277, 3, 1, 1),
        (278, 3, 1, 1),
        (279, 4, 1, 1),
        (33550, 12, 3, struct.pack("<3d", 1.0, 1.0, 0.0)),
        (33922, 12, 6, struct.pack("<6d", 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)),
        (34735, 3, len(directory), struct.pack(f"<{len(directory)}H", *directory)),
    ]
    if doubles:
        entries.append((34736, 12, len(doubles), struct.pack(f"<{len(doubles)}d", *doubles)))
    if ascii_text:
        entries.append((34737, 2, len(ascii_bytes), ascii_bytes))
    ifd_size = 2 + 12 * len(entries) + 4
    data_offset = 8 + ifd_size
    blobs = b""
    packed = []
    for tag, field_type, count, value in entries:
        if isinstance(value, bytes) and len(value) > 4:
            packed.append(struct.pack("<HHII", tag, field_type, count, data_offset + len(blobs)))
            blobs += value
            if len(blobs) % 2:
                blobs += b"\0"
        elif isinstance(value, bytes):
            packed.append(struct.pack("<HHI", tag, field_type, count) + value.ljust(4, b"\0"))
        elif value is None:
            packed.append(None)
        elif field_type == 3:
            packed.append(struct.pack("<HHIHH", tag, field_type, count, value, 0))
        else:
            packed.append(struct.pack("<HHII", tag, field_type, count, value))
    pixel_offset = data_offset + len(blobs)
    packed = [entry if entry is not None else struct.pack("<HHII", 273, 4, 1, pixel_offset) for entry in packed]
    with open(path, "wb") as file:
        file.write(b"II" + struct.pack("<HI", 42, 8))
        file.write(struct.pack("<H", len(entries)) + b"".join(packed) + struct.pack("<I", 0))
        file.write(blobs)
        file.write(b"\0")


cases = []
skipped = Counter()
for code, kind in crs_rows:
    srs = osr.SpatialReference()
    try:
        srs.ImportFromEPSG(code)
        epsg_projjson = one_line(srs.ExportToPROJJSON())
        codeless = osr.SpatialReference()
        codeless.SetFromUserInput(json.dumps(without_ids(json.loads(epsg_projjson))))
        codeless_projjson = one_line(codeless.ExportToPROJJSON())
    except RuntimeError:
        skipped[kind] += 1
        continue
    for variant, output_srs, definition in (
        ("epsg", f"EPSG:{code}", epsg_projjson),
        ("codeless", codeless_projjson, codeless_projjson),
    ):
        path = os.path.join(work, f"{code}-{variant}.tif")
        try:
            gdal.Translate(path, source, format="GTiff", outputSRS=output_srs)
        except RuntimeError as error:
            skipped[f"{kind} {variant} gdal.Translate refused"] += 1
            continue
        reference_path = path
        if output_srs != definition:
            reference_path = os.path.join(work, f"{code}-{variant}-from-projjson.tif")
            gdal.Translate(reference_path, source, format="GTiff", outputSRS=definition)
        cases.append({"code": code, "kind": kind, "variant": variant, "path": path, "definition": definition, "gdal": gdal_read(path),
                      "reference_path": reference_path, "gdal_reference": gdal_read(reference_path)})


def run_batch(requests):
    result = subprocess.run([binary], input="".join(request + "\n" for request in requests), capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"PROOF FAIL: {binary} exited {result.returncode}: {result.stderr[-2000:]}")
    answers = result.stdout.splitlines()
    if len(answers) != len(requests):
        sys.exit(f"PROOF FAIL: {len(requests)} requests, {len(answers)} answers")
    return answers


read_answers = run_batch(
    [f"read\t{case['path']}\t{case['gdal'] or 'null'}" for case in cases]
)
gdal_key_answers = run_batch([f"keys\t{case['reference_path']}" for case in cases])
write_answers = run_batch([f"write\t{case['definition']}" for case in cases])

compare_requests = []
compare_cases = []
identical_keys = Counter()
for case, gdal_keys, written in zip(cases, gdal_key_answers, write_answers):
    case["gdal_keys"] = json.loads(gdal_keys.split("\t", 1)[1]) if gdal_keys.startswith("keys\t") else None
    case["write"] = written
    if not written.startswith("keys\t"):
        continue
    keys = json.loads(written.split("\t", 1)[1])
    if case["gdal_keys"] is not None:
        # projicio leaves GTRasterTypeGeoKey, a raster property rather than a CRS one, to the caller
        gdal_crs_keys = [key for key in case["gdal_keys"] if key[0] != 1025]
        identical_keys[case["kind"], case["variant"], gdal_crs_keys == keys] += 1
    vertical = any(key[0] in (4096, 4097, 4098, 4099) for key in keys)
    path = case["path"].replace(".tif", "-projicio.tif")
    write_tiff(path, keys, 1 if vertical else 0)
    case["projicio_file_gdal"] = gdal_read(path)
    if case["gdal_reference"] is None or case["projicio_file_gdal"] is None:
        continue
    compare_requests.append(f"compare\t{case['projicio_file_gdal']}\t{case['gdal_reference']}")
    compare_cases.append(case)
for case, answer in zip(compare_cases, run_batch(compare_requests)):
    case["compare"] = answer


def gdal_crs_keys(case):
    return [key for key in case["gdal_keys"] or [] if key[0] != 1025]


def gdal_wrote_plain_keys(case):
    pe_string = any(key[0] == 3073 and str(key[2]).startswith("ESRI PE String = ") for key in gdal_crs_keys(case))
    return bool(gdal_crs_keys(case)) and not pe_string


tally = Counter()
failure_lines = []
refusal_reasons = Counter()
for case, read_answer in zip(cases, read_answers):
    label = f"EPSG:{case['code']}\t{case['kind']}\t{case['variant']}"
    group = (case["kind"], case["variant"])
    if read_answer == "equivalent":
        tally["read", *group, "pass"] += 1
    elif read_answer.startswith("refused\t") and case["gdal"] is None:
        tally["read", *group, "pass, both refuse"] += 1
    elif read_answer.startswith("refused\t"):
        tally["read", *group, "refusal"] += 1
        refusal_reasons["read", read_answer.split("\t", 1)[1][:160]] += 1
    else:
        tally["read", *group, "fail"] += 1
        failure_lines.append(f"read\t{label}\t{read_answer[:400]}")

    written = case["write"]
    if written.startswith("refused\t"):
        reason = written.split("\t", 1)[1][:160]
        if gdal_wrote_plain_keys(case):
            tally["write", *group, "fail"] += 1
            failure_lines.append(f"write\t{label}\trefused where GDAL writes plain keys: {reason}")
        else:
            tally["write", *group, "refusal"] += 1
            refusal_reasons["write", reason] += 1
    elif written == "no geokeys" and not gdal_crs_keys(case):
        tally["write", *group, "pass, both without geokeys"] += 1
    elif written == "no geokeys":
        tally["write", *group, "fail"] += 1
        failure_lines.append(f"write\t{label}\tno geokeys where GDAL writes them")
    elif not written.startswith("keys\t"):
        tally["write", *group, "fail"] += 1
        failure_lines.append(f"write\t{label}\t{written[:400]}")
    elif case["gdal_reference"] is None and case["projicio_file_gdal"] is None:
        tally["write", *group, "pass, both without CRS"] += 1
    elif case.get("compare") == "equivalent":
        tally["write", *group, "pass"] += 1
    else:
        tally["write", *group, "fail"] += 1
        detail = case.get("compare") or f"GDAL reads {case['projicio_file_gdal'] is not None} from projicio's keys and {case['gdal_reference'] is not None} from its own"
        failure_lines.append(f"write\t{label}\t{detail[:400]}")

for key, count in sorted(skipped.items()):
    print(f"skipped\t{key}\t{count}")
for (direction, kind, variant, outcome), count in sorted(tally.items()):
    print(f"{direction}\t{kind}\t{variant}\t{outcome}\t{count}")
for (kind, variant, same), count in sorted(identical_keys.items()):
    print(f"keys identical to GDAL's\t{kind}\t{variant}\t{same}\t{count}")
for (direction, reason), count in refusal_reasons.most_common():
    print(f"refusal\t{direction}\t{count}\t{reason}")
for line in failure_lines:
    print(line)

if not cases:
    sys.exit("PROOF FAIL: no inputs")
outcomes = Counter()
for (direction, _, _, outcome), count in tally.items():
    outcomes[direction, outcome.split(",")[0]] += count
summary = ", ".join(
    f"{direction} {outcomes[direction, 'pass']} pass {outcomes[direction, 'refusal']} refused {outcomes[direction, 'fail']} fail"
    for direction in ("read", "write")
)
print(f"{len(crs_rows)} CRSs, {len(cases)} files: {summary}")
if failure_lines:
    sys.exit(f"PROOF FAIL: {len(failure_lines)} failures; {summary}")
print(f"PROOF PASS: {summary}")
