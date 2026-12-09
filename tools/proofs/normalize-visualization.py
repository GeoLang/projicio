# proof: projicio normalizes the axis order of every current EPSG crs for visualization as PROJ 9.8.1 does, and of each BoundCRS projinfo builds to WGS 84 for one
# input: projinfo -o PROJJSON for each current EPSG geodetic, projected, vertical, compound and engineering crs from proj.db,
#        and projinfo --boundcrs-to-wgs84 -o PROJJSON for each of them where that writes a BoundCRS
# pass: projicio reads each projjson, normalizes it and writes projjson equal byte for byte to what projinfo --normalize-axis-order writes for the same projjson, or both refuse
# projinfo 9.8.1 has no --normalize-for-visualization, --normalize-axis-order is the undocumented flag that calls CRS::normalizeForVisualization
# projinfo normalizes the projjson text and not EPSG:<code>, since projjson leaves out the ids of objects inside an identified crs and normalizing drops the crs id
import subprocess
import sqlite3
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

PASSES = ("identical", "both refused")

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
codes = [
    (str(code), kind)
    for code, kind in db.execute(
        "SELECT code, type FROM geodetic_crs WHERE auth_name = 'EPSG' AND deprecated = 0 "
        "UNION ALL SELECT code, 'projected' FROM projected_crs WHERE auth_name = 'EPSG' AND deprecated = 0 "
        "UNION ALL SELECT code, 'vertical' FROM vertical_crs WHERE auth_name = 'EPSG' AND deprecated = 0 "
        "UNION ALL SELECT code, 'compound' FROM compound_crs WHERE auth_name = 'EPSG' AND deprecated = 0 "
        "UNION ALL SELECT code, 'engineering' FROM engineering_crs WHERE auth_name = 'EPSG' AND deprecated = 0"
    )
]


def projinfo(options, crs):
    completed = subprocess.run(["projinfo", *options, "-o", "PROJJSON", "-q", crs], capture_output=True, text=True)
    return completed.stdout if completed.returncode == 0 and completed.stdout else None


def projinfo_pair(item):
    section, code = item
    bound_options = ["--boundcrs-to-wgs84"] if section == "bound" else []
    source = projinfo(bound_options, f"EPSG:{code}")
    if source is None:
        return None, None
    return source, projinfo(["--normalize-axis-order"], source)


items = [("crs", code, kind) for code, kind in codes] + [("bound", code, kind) for code, kind in codes]
with ThreadPoolExecutor(8) as pool:
    pairs = list(pool.map(projinfo_pair, [(section, code) for section, code, _ in items]))

# the bound section keeps only the crs projinfo binds to WGS 84
cases = [
    (item, source, expected)
    for item, (source, expected) in zip(items, pairs)
    if item[0] == "crs" or (source is not None and '"type": "BoundCRS"' in source)
]
inputs = [case for case in cases if case[1] is not None]
request = "".join(source + "\0" for _, source, _ in inputs)
written = subprocess.run([binary], input=request, capture_output=True, text=True, check=True).stdout.split("\0")[: len(inputs)]


def first_difference(result, expected):
    for line_number, (result_line, expected_line) in enumerate(zip(result.split("\n"), expected.split("\n")), 1):
        if result_line != expected_line:
            return f"line {line_number}: {result_line.strip()!r} where projinfo has {expected_line.strip()!r}"
    return "lengths differ"


verdicts = Counter()
by_kind = Counter()
switched = Counter()
for ((section, code, kind), source, expected), result in zip(inputs, written):
    refused = result.startswith("error ")
    if expected is None:
        verdict = "both refused" if refused else "written where projinfo refused"
    elif refused:
        verdict = "refused"
    elif result.rstrip("\n") == expected.rstrip("\n"):
        verdict = "identical"
    else:
        verdict = "differs"
    verdicts[verdict] += 1
    by_kind[(section, kind, verdict)] += 1
    if expected is not None and "(with axis order normalized for visualization)" in expected:
        switched[(section, kind)] += 1
    if verdict == "refused" or verdict == "written where projinfo refused":
        print(f"{verdict}: {section} {kind} EPSG:{code} {result[:160]!r}")
    elif verdict == "differs":
        print(f"{verdict}: {section} {kind} EPSG:{code} {first_difference(result.rstrip(chr(10)), expected.rstrip(chr(10)))}")

unwritten = len(cases) - len(inputs)
print(f"{len(codes)} current crs, {len(cases) - len(codes)} bound to WGS 84, {unwritten} projinfo could not write")
for (section, kind, verdict), n in sorted(by_kind.items()):
    print(f"{section}\t{kind}\t{verdict}\t{n}\t{switched[(section, kind)]} with axes switched")
print("totals:", dict(verdicts))
failures = sum(n for verdict, n in verdicts.items() if verdict not in PASSES)
if failures == 0:
    print(
        f"PROOF PASS: projicio's normalized projjson equals projinfo --normalize-axis-order's byte for byte for {verdicts['identical']} crs, "
        f"{sum(switched.values())} of them with axes switched, both refuse {verdicts['both refused']}, projinfo could not write {unwritten}"
    )
    sys.exit(0)
print(f"PROOF FAIL: {failures} of {len(inputs)} crs differ or are refused, {unwritten} projinfo could not write")
sys.exit(1)
