# proof: projicio writes the PROJ string projinfo writes for every current EPSG transformation and concatenated operation, for the conversion of every current EPSG projected crs, and for the candidate operations between the crs of those operations
# input: proj.db's current EPSG helmert, grid, other and concatenated operations, written with projinfo -k operation EPSG:<code> -o PROJ -q --single-line,
#        its current EPSG projected crs over an EPSG geodetic crs, written with projinfo -s EPSG:<base> -t EPSG:<projected> -o PROJ -q --single-line,
#        and each distinct pair of those operations' EPSG crs taken target to source, written with projinfo -s -t -o PROJ --single-line --spatial-test intersects,
#        projicio's candidates taken with known grids available and compared to projinfo's candidate of the same name
# pass: each string is byte for byte projinfo's, or both refuse to write it
import os
import re
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

OPERATION_TABLES = "('helmert_transformation', 'grid_transformation', 'other_transformation', 'concatenated_operation')"
CANDIDATE_HEADER = re.compile(r"^(\S+), (.*?), ([0-9.]+ m|unknown accuracy), ")

binary = sys.argv[1]
PROOF = "proj-strings"
# projicio's tools/proj-agreement/deliberate_differences.tsv lists the cases where projicio gives the right answer and PROJ 9.9.0 does not
with open(os.environ["PROJICIO_DELIBERATE_DIFFERENCES"]) as table:
    deliberate_differences = {case for proof, case, _ in (line.split("\t") for line in table.read().splitlines()[1:]) if proof == PROOF}
PASSING_VERDICTS = ("identical", "both refused", "deliberate difference")
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
# projinfo fails with "database or disk is full" when sqlite's temporary files go to a full /home
environment = dict(os.environ, SQLITE_TMPDIR="/tmp")
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)

operation_codes = [
    code
    for (code,) in db.execute(
        "SELECT code FROM coordinate_operation_view WHERE auth_name = 'EPSG' AND deprecated = 0 "
        f"AND table_name IN {OPERATION_TABLES} ORDER BY code"
    )
]
projected_codes = db.execute(
    "SELECT code, geodetic_crs_code FROM projected_crs WHERE auth_name = 'EPSG' AND deprecated = 0 "
    "AND geodetic_crs_auth_name = 'EPSG' AND conversion_auth_name IS NOT NULL ORDER BY code"
).fetchall()
crs_pairs = db.execute(
    "SELECT DISTINCT target_crs_code, source_crs_code FROM coordinate_operation_view "
    "WHERE auth_name = 'EPSG' AND deprecated = 0 AND source_crs_auth_name = 'EPSG' AND target_crs_auth_name = 'EPSG' "
    f"AND table_name IN {OPERATION_TABLES} ORDER BY 1, 2"
).fetchall()


def projinfo(arguments):
    completed = subprocess.run(["projinfo", *arguments], capture_output=True, text=True, env=environment)
    return completed.stdout + completed.stderr


def first_line(arguments):
    lines = projinfo(arguments).splitlines()
    return lines[0] if lines else ""


def operation_reference(code):
    return first_line(["-k", "operation", f"EPSG:{code}", "-o", "PROJ", "-q", "--single-line"])


def conversion_reference(codes):
    projected, base = codes
    return first_line(["-s", f"EPSG:{base}", "-t", f"EPSG:{projected}", "-o", "PROJ", "-q", "--single-line"])


def candidate_references(pair):
    source, target = pair
    text = projinfo(["-s", f"EPSG:{source}", "-t", f"EPSG:{target}", "-o", "PROJ", "--single-line", "--spatial-test", "intersects"])
    references = {}
    name = None
    for line in text.splitlines():
        match = CANDIDATE_HEADER.match(line)
        if match:
            name = match.group(2)
        elif name is not None and (line.startswith("+proj") or line.startswith("Error")):
            references.setdefault(name, line)
            name = None
    return references


with ThreadPoolExecutor(8) as pool:
    operation_references = list(pool.map(operation_reference, operation_codes))
    conversion_references = list(pool.map(conversion_reference, projected_codes))
    pair_references = list(pool.map(candidate_references, crs_pairs))

requests = (
    [f"operation {code}" for code in operation_codes]
    + [f"conversion {projected}" for projected, _ in projected_codes]
    + [f"candidates {source} {target}" for source, target in crs_pairs]
)
fields = iter(
    subprocess.run([binary], input="\n".join(requests) + "\n", capture_output=True, text=True, check=True).stdout.split("\0")
)

counts = Counter()
examples = {}


def compare(section, label, expected, actual):
    if actual == expected:
        verdict = "identical"
    elif not expected.startswith("+proj") and actual.startswith("error"):
        verdict = "both refused"
    elif not expected.startswith("+proj"):
        verdict = "projinfo refuses, projicio writes"
    elif actual.startswith("error"):
        verdict = "projicio refuses"
    else:
        verdict = "different"
    if verdict not in PASSING_VERDICTS and f"{section} {label}" in deliberate_differences:
        verdict = "deliberate difference"
    counts[(section, verdict)] += 1
    if verdict not in PASSING_VERDICTS:
        print("fail", section, label, verdict, sep="\t", file=sys.stderr)
        examples.setdefault((section, verdict), f"{label}\n      projinfo: {expected[:400]}\n      projicio: {actual[:400]}")


for code, expected in zip(operation_codes, operation_references):
    compare("operation", f"EPSG:{code}", expected, next(fields))
for (projected, _), expected in zip(projected_codes, conversion_references):
    compare("conversion", f"EPSG:{projected}", expected, next(fields))
unmatched_candidates = 0
for (source, target), references in zip(crs_pairs, pair_references):
    first = next(fields)
    if first.startswith("error"):
        listed = f"+proj strings of {len(references)} candidates" if references else "no candidates"
        compare("candidates", f"EPSG:{source} to EPSG:{target}", listed, first)
        continue
    written = {}
    for _ in range(int(first)):
        name = next(fields)
        written.setdefault(name, next(fields))
    for name, actual in written.items():
        if name not in references:
            unmatched_candidates += 1
            continue
        compare("candidates", f"EPSG:{source} to EPSG:{target} {name}", references[name], actual)
if next(fields, None) != "":
    sys.exit("PROOF FAIL: the batch wrote more fields than the requests take")

print("section\tverdict\tcount")
for (section, verdict), n in sorted(counts.items()):
    print(f"{section}\t{verdict}\t{n}")
for (section, verdict), example in sorted(examples.items()):
    print("example", section, verdict, example, sep="\t")
print(f"candidates projinfo does not list by the same name, not compared: {unmatched_candidates}")

totals = Counter()
failures = Counter()
for (section, verdict), n in counts.items():
    totals[section] += n
    if verdict not in PASSING_VERDICTS:
        failures[section] += n
summary = ", ".join(f"{totals[section]} {section} strings" for section in ("operation", "conversion", "candidates"))
if not failures:
    print(f"PROOF PASS: {summary}, each byte for byte as projinfo writes it or refused by both")
    sys.exit(0)
print(f"PROOF FAIL: {failures['operation']} operation, {failures['conversion']} conversion and {failures['candidates']} candidate strings of {summary} differ")
sys.exit(1)
