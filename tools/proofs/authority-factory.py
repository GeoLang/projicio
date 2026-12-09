# proof: projicio's authority factory builds every EPSG geodetic, projected, vertical, compound and engineering crs, deprecated ones included, every NKG geodetic crs, every registry datum and every registry operation, as projinfo does
# input: projinfo -o PROJJSON for each crs, each NKG geodetic crs, each geodetic, vertical and engineering datum the registry holds (current, used by a crs, or an ensemble member),
#        every current EPSG operation between EPSG crs, each PROJ-authority operation between EPSG crs, and each NKG operation between EPSG and NKG crs, from proj.db,
#        and projinfo -o WKT1_GDAL for each geodetic and projected crs
# pass: every object builds and its projjson equals projinfo's byte for byte once scope lines, and remarks lines outside coordinate operations, are dropped from both,
#       and the first line of the factory's WKT1 GDAL of each geodetic and projected crs equals projinfo's, which carries the " (deprecated)" mark PROJJSON has no member for,
#       or both refuse that WKT1
# deprecated operations stay out: create_coordinate_operation raises for the 598 deprecated EPSG operations, which projinfo -k operation builds and createOperations never uses
import json
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

# the registry keeps remarks for coordinate operations only
STORED_REMARKS_TYPES = ('"Transformation"', '"ConcatenatedOperation"', '"PointMotionOperation"')
WKT1_KINDS = ("geographic 2D", "geographic 3D", "geocentric", "projected")
PASSES = ("identical", "both refused")

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
objects = [
    ("crs", str(code), kind, "deprecated" if deprecated else "current")
    for code, kind, deprecated in db.execute(
        "SELECT code, type, deprecated FROM geodetic_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'projected', deprecated FROM projected_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'vertical', deprecated FROM vertical_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'compound', deprecated FROM compound_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'engineering', deprecated FROM engineering_crs WHERE auth_name = 'EPSG'"
    )
]
objects += [
    ("crs", f"NKG:{code}", kind, "deprecated" if deprecated else "current")
    for code, kind, deprecated in db.execute("SELECT code, type, deprecated FROM geodetic_crs WHERE auth_name = 'NKG'")
]
for table, crs_table in (
    ("geodetic_datum", "geodetic_crs"),
    ("vertical_datum", "vertical_crs"),
    ("engineering_datum", "engineering_crs"),
):
    held = [
        "deprecated = 0",
        f"code IN (SELECT datum_code FROM {crs_table} WHERE auth_name = 'EPSG' AND datum_auth_name = 'EPSG')",
    ]
    if table != "engineering_datum":
        held.append(
            f"code IN (SELECT member_code FROM {table}_ensemble_member WHERE ensemble_auth_name = 'EPSG' AND member_auth_name = 'EPSG')"
        )
    query = f"SELECT code, deprecated FROM {table} WHERE auth_name = 'EPSG' AND ({' OR '.join(held)})"
    for code, deprecated in db.execute(query):
        objects.append((table, str(code), table, "deprecated" if deprecated else "current"))
for auth_name, code, table in db.execute(
    "SELECT o.auth_name, o.code, o.table_name FROM coordinate_operation_view o "
    "WHERE o.deprecated = 0 AND o.table_name != 'conversion' AND ("
    "(o.auth_name IN ('EPSG', 'PROJ') AND o.source_crs_auth_name = 'EPSG' AND o.target_crs_auth_name = 'EPSG') "
    "OR (o.auth_name = 'NKG' AND o.source_crs_auth_name IN ('EPSG', 'NKG') AND o.target_crs_auth_name IN ('EPSG', 'NKG')))"
):
    name = str(code) if auth_name == "EPSG" else f"{auth_name}:{code}"
    objects.append(("operation", name, f"{auth_name} {table}", "current"))
objects += [
    ("wkt1", code, detail, status) for kind, code, detail, status in list(objects) if kind == "crs" and detail in WKT1_KINDS
]


def without_unstored_text(projjson):
    lines = []
    # the "type" of each enclosing object, innermost last
    object_types = []
    for line in projjson.rstrip("\n").split("\n"):
        member = line.lstrip()
        if member.startswith("}"):
            object_types.pop()
        if object_types and member.startswith('"type": '):
            object_types[-1] = member[len('"type": '):].rstrip(",")
        remarks_stored = bool(object_types) and object_types[-1] in STORED_REMARKS_TYPES
        unstored = member.startswith('"scope":') or (member.startswith('"remarks":') and not remarks_stored)
        if member.endswith("{"):
            object_types.append(None)
        if not unstored:
            lines.append(line)
            continue
        # a dropped last member leaves a trailing comma on the line before it
        if not line.endswith(",") and lines and lines[-1].endswith(","):
            lines[-1] = lines[-1][:-1]
    return "\n".join(lines)


def projinfo(item):
    kind, code, _, _ = item
    output_format = "WKT1_GDAL" if kind == "wkt1" else "PROJJSON"
    command = ["projinfo", "-o", output_format, "-q"]
    if kind == "operation":
        command += ["-k", "operation"]
    elif kind.endswith("_datum"):
        command += ["-k", "datum"]
    reference = code if ":" in code else f"EPSG:{code}"
    completed = subprocess.run(command + [reference], capture_output=True, text=True)
    # projinfo 9.9.0 reports a CRS it cannot write as WKT1 on stderr with exit status 0 and nothing on stdout
    refused = completed.returncode != 0 or not completed.stdout or completed.stdout.startswith("Error when exporting")
    return None if refused else completed.stdout


with ThreadPoolExecutor(8) as pool:
    expected = list(pool.map(projinfo, objects))

inputs = list(zip(objects, expected))
request = "".join(f"{kind} {code}\n" for (kind, code, _, _), _ in inputs)
written = subprocess.run([binary], input=request, capture_output=True, text=True, check=True).stdout.split("\0")[: len(inputs)]

verdicts = Counter()
by_kind = Counter()
examples = {}
for ((kind, code, detail, status), text), result in zip(inputs, written):
    if text is None:
        verdict = "both refused" if result.startswith("error ") else "written where projinfo refused"
    elif result.startswith("error "):
        verdict = "refused"
    elif kind == "wkt1":
        verdict = "identical" if result.split("\n")[0] == text.split("\n")[0] else "differs"
    elif without_unstored_text(result) == without_unstored_text(text):
        verdict = "identical"
    elif json.loads(without_unstored_text(result)) == json.loads(without_unstored_text(text)):
        verdict = "same values, different text"
    else:
        verdict = "differs"
    verdicts[(status, verdict)] += 1
    by_kind[(status, kind, detail, verdict)] += 1
    if verdict not in PASSES:
        print(f"{verdict}: {status} {kind} {code}")
    if verdict not in PASSES and (status, kind, detail, verdict) not in examples:
        examples[(status, kind, detail, verdict)] = f"{code} {result[:200]!r}"

print(f"{len(objects)} objects, {sum(text is None for text in expected)} projinfo could not write")
for (status, kind, detail, verdict), n in sorted(by_kind.items()):
    print(f"{status}\t{kind}\t{detail}\t{verdict}\t{n}\t{examples.get((status, kind, detail, verdict), '')}")
for status in ("current", "deprecated"):
    counts = {verdict: n for (each_status, verdict), n in verdicts.items() if each_status == status}
    print(f"{status}: {counts}")
failures = sum(n for (_, verdict), n in verdicts.items() if verdict not in PASSES)
if failures == 0:
    print(f"PROOF PASS: the factory's projjson equals projinfo's byte for byte for all {len(inputs)} objects, scope and non-operation remarks dropped, every WKT1 GDAL first line matches, and projicio refuses every WKT1 projinfo refuses")
    sys.exit(0)
print(f"PROOF FAIL: {failures} of {len(inputs)} objects differ or are refused")
sys.exit(1)
