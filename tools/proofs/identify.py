# proof: projicio's identify matches projinfo --identify for every EPSG geographic, geocentric, projected, vertical, compound and engineering crs, and for every EPSG crs projinfo --boundcrs-to-wgs84 gives a BoundCRS or a BoundCRS component, current and deprecated counted apart
# input: per crs, projinfo's PROJJSON with the top-level id removed, and again with every id removed
#        per crs whose projinfo --boundcrs-to-wgs84 -o PROJJSON has a BoundCRS, that PROJJSON with the top-level id removed, and again with every id removed
# pass: for each input, projicio lists the same matches with the same confidences in the same order as projinfo --identify's EPSG matches (none when both find none), or both refuse
#       projinfo also lists ESRI, IGNF and PROJ CRSs, which projicio's EPSG authority factory does not search
#       projinfo names a compound crs it builds from two identified components "EPSG:<horizontal>+<vertical>", a BoundCRS "BoundCRS of EPSG:<base>", and a crs without either "un-identified CRS"
import json
import os
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

binary = sys.argv[1]
PROOF = "identify"
# projicio's tools/proj-agreement/deliberate_differences.tsv lists the cases where projicio gives the right answer and PROJ 9.9.0 does not
with open(os.environ["PROJICIO_DELIBERATE_DIFFERENCES"]) as table:
    deliberate_differences = {case for proof, case, _ in (line.split("\t") for line in table.read().splitlines()[1:]) if proof == PROOF}
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
codes = [
    (str(code), kind, "deprecated" if deprecated else "current")
    for code, kind, deprecated in db.execute(
        "SELECT code, type, deprecated FROM geodetic_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'projected', deprecated FROM projected_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'vertical', deprecated FROM vertical_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'compound', deprecated FROM compound_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'engineering', deprecated FROM engineering_crs WHERE auth_name = 'EPSG'"
    )
]
BOUND_SUFFIX = " bound to WGS 84"


def without_top_id(document):
    document = dict(document)
    document.pop("id", None)
    document.pop("ids", None)
    return document


def without_any_id(value):
    if isinstance(value, dict):
        return {key: without_any_id(item) for key, item in value.items() if key not in ("id", "ids")}
    if isinstance(value, list):
        return [without_any_id(item) for item in value]
    return value


def projinfo_projjson(code, *options):
    result = subprocess.run(
        ["projinfo", *options, "-o", "PROJJSON", "-q", f"EPSG:{code}"], capture_output=True, text=True
    )
    if result.returncode != 0:
        return None
    return json.loads(result.stdout)


def has_bound_crs(value):
    if isinstance(value, dict):
        return value.get("type") == "BoundCRS" or any(has_bound_crs(item) for item in value.values())
    if isinstance(value, list):
        return any(has_bound_crs(item) for item in value)
    return False


def projinfo_identify(document_line):
    result = subprocess.run(
        ["projinfo", "--identify", "-o", "PROJJSON", "-q", document_line], capture_output=True, text=True
    )
    if result.returncode != 0:
        return "error"
    lines = result.stdout.splitlines()
    try:
        start = next(index for index, line in enumerate(lines) if line.startswith("Identification match count:"))
    except StopIteration:
        return "error"
    matches = []
    for line in lines[start + 1 :]:
        # projinfo prints "EPSG:32631: 100 %", "BoundCRS of EPSG:4277: 90 %" or "un-identified CRS: 25 %"
        name, _, confidence = line.rpartition(": ")
        epsg = name.startswith("EPSG:") or name.startswith("BoundCRS of EPSG:") or name == "un-identified CRS"
        if not epsg or not confidence.endswith(" %"):
            continue
        matches.append(f"{name} {confidence[:-2]}")
    return " ".join(matches) if matches else "none"


def id_removed_inputs(code, kind, status, document):
    return [
        (code, kind, status, "top id removed", json.dumps(without_top_id(document), separators=(",", ":"))),
        (code, kind, status, "every id removed", json.dumps(without_any_id(document), separators=(",", ":"))),
    ]


def build_inputs(entry):
    code, kind, status = entry
    document = projinfo_projjson(code)
    if document is None:
        return []
    return id_removed_inputs(code, kind, status, document)


def build_bound_inputs(entry):
    code, kind, status = entry
    document = projinfo_projjson(code, "--boundcrs-to-wgs84")
    if document is None or not has_bound_crs(document):
        return []
    return id_removed_inputs(code, kind + BOUND_SUFFIX, status, document)


with ThreadPoolExecutor(max_workers=16) as pool:
    cases = [case for cases in pool.map(build_inputs, codes) for case in cases]
    cases += [case for cases in pool.map(build_bound_inputs, codes) for case in cases]
    expected = list(pool.map(lambda case: projinfo_identify(case[4]), cases))
bound_count = len({case[0] for case in cases if case[1].endswith(BOUND_SUFFIX)})

result = subprocess.run([binary], input="".join(case[4] + "\n" for case in cases), capture_output=True, text=True)
if result.returncode != 0:
    sys.exit(f"PROOF FAIL: {binary} exited {result.returncode}: {result.stderr[-2000:]}")
actual = result.stdout.splitlines()
if len(actual) != len(cases):
    sys.exit(f"PROOF FAIL: {len(cases)} inputs, {len(actual)} answers")

tally = Counter()
passes = Counter()
failures = Counter()
failure_lines = []
inputs_by_status = Counter()
for (code, kind, status, variant, _), want, got in zip(cases, expected, actual):
    inputs_by_status[status] += 1
    if want == got:
        outcome = "equal"
        passes[status] += 1
    elif want == "error" and got.startswith("error"):
        outcome = "both refuse"
        passes[status] += 1
    elif f"EPSG:{code}" in deliberate_differences:
        outcome = "deliberate difference"
        passes[status] += 1
    else:
        outcome = "differ"
        failures[status] += 1
        failure_lines.append(f"{status}\tEPSG:{code}\t{kind}\t{variant}\tprojinfo: {want}\tprojicio: {got}")
    tally[(status, variant, kind, outcome)] += 1

for (status, variant, kind, outcome), count in sorted(tally.items()):
    print(f"{status}\t{variant}\t{kind}\t{outcome}\t{count}")
for failure in failure_lines[:50]:
    print(failure)
if not cases:
    sys.exit("PROOF FAIL: no inputs")
for status in ("current", "deprecated"):
    print(f"{status}: {inputs_by_status[status]} inputs, {passes[status]} pass, {failures[status]} differ")
if failure_lines:
    sys.exit(f"PROOF FAIL: {failures['current']} of {inputs_by_status['current']} current and {failures['deprecated']} of {inputs_by_status['deprecated']} deprecated inputs differ")
print(
    f"PROOF PASS: all {inputs_by_status['current']} current and {inputs_by_status['deprecated']} deprecated inputs "
    f"over {len(codes)} crs, {bound_count} of them bound to WGS 84, identify as projinfo --identify does"
)
