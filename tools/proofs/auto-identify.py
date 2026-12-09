# proof: projicio's auto_identify_epsg labels a crs without ids as GDAL 3.12.4's AutoIdentifyEPSG does
# input: projinfo -o PROJJSON for every current EPSG geographic 2D and projected crs, with every "id" and "ids" member removed,
#        once with its names and once with the crs and its base crs renamed "unknown", so the name lookup and GDAL's WGS and NAD rules both run
# pass: for every input the GEOGCS and PROJCS codes osr's AutoIdentifyEPSG sets equal the ones projicio sets, both empty included,
#       and projicio parses every input GDAL parses
import json
import os
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

from osgeo import osr

osr.UseExceptions()
binary = os.path.expanduser(sys.argv[1])
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
# projinfo fails with "database or disk is full" when sqlite's temporary files go to a full /home
environment = dict(os.environ, SQLITE_TMPDIR="/tmp")
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
codes = [code for (code,) in db.execute(
    "SELECT code FROM geodetic_crs WHERE auth_name = 'EPSG' AND deprecated = 0 AND type = 'geographic 2D' "
    "UNION ALL SELECT code FROM projected_crs WHERE auth_name = 'EPSG' AND deprecated = 0 ORDER BY 1"
)]


def without_ids(value):
    if isinstance(value, dict):
        return {key: without_ids(child) for key, child in value.items() if key not in ("id", "ids")}
    if isinstance(value, list):
        return [without_ids(child) for child in value]
    return value


def inputs(code):
    completed = subprocess.run(["projinfo", "-o", "PROJJSON", "-q", "--single-line", f"EPSG:{code}"], capture_output=True, text=True, env=environment)
    if completed.returncode != 0:
        return []
    named = without_ids(json.loads(completed.stdout))
    renamed = json.loads(json.dumps(named))
    renamed["name"] = "unknown"
    if "base_crs" in renamed:
        renamed["base_crs"]["name"] = "unknown"
    return [(f"EPSG:{code} named", json.dumps(named)), (f"EPSG:{code} renamed", json.dumps(renamed))]


def gdal_codes(text):
    srs = osr.SpatialReference()
    try:
        srs.SetFromUserInput(text)
    except RuntimeError as error:
        return f"error {error}"
    try:
        srs.AutoIdentifyEPSG()
    except RuntimeError:
        # AutoIdentifyEPSG returns OGRERR_UNSUPPORTED_SRS when it sets no code, which osr raises
        pass
    return f"{srs.GetAuthorityCode('GEOGCS') or '-'} {srs.GetAuthorityCode('PROJCS') if srs.IsProjected() and srs.GetAuthorityCode('PROJCS') else '-'}"


with ThreadPoolExecutor(8) as pool:
    cases = [case for listed in pool.map(inputs, codes) for case in listed]
references = [gdal_codes(text) for _, text in cases]
answers = subprocess.run([binary], input="".join(text + "\n" for _, text in cases), capture_output=True, text=True, check=True).stdout.splitlines()
if len(answers) != len(cases):
    sys.exit(f"PROOF FAIL: the batch wrote {len(answers)} lines for {len(cases)} inputs")

counts = Counter()
examples = {}
for (label, _), expected, actual in zip(cases, references, answers):
    if expected == actual:
        verdict = "both refuse" if expected.startswith("error") else "same"
    elif expected.startswith("error"):
        verdict = "gdal refuses, projicio labels"
    elif actual.startswith("error"):
        verdict = "projicio refuses"
    else:
        verdict = "different"
    counts[verdict] += 1
    if verdict not in ("same", "both refuse"):
        print("fail", label, verdict, expected, actual, sep="\t", file=sys.stderr)
        examples.setdefault(verdict, f"{label}: gdal {expected[:200]} projicio {actual[:200]}")

print("verdict\tcount")
for verdict, n in sorted(counts.items()):
    print(f"{verdict}\t{n}")
for verdict, example in sorted(examples.items()):
    print("example", verdict, example, sep="\t")
labelled = sum(1 for expected in references if not expected.startswith("error") and expected != "- -")
failures = sum(n for verdict, n in counts.items() if verdict not in ("same", "both refuse"))
summary = f"{len(cases)} inputs from {len(codes)} crs, {labelled} of them labelled by GDAL"
if not failures:
    print(f"PROOF PASS: {summary}, every one labelled as GDAL labels it")
    sys.exit(0)
print(f"PROOF FAIL: {failures} of {summary} differ")
sys.exit(1)
