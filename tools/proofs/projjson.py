# proof: projicio reads and writes PROJ's projjson for every EPSG geodetic and projected crs, deprecated ones included
# input: projinfo -o PROJJSON for each crs from proj.db
# pass: every crs parses, and projicio's output equals projinfo's byte for byte
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
codes = [
    (str(code), kind)
    for code, kind in db.execute(
        "SELECT code, type FROM geodetic_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'projected' FROM projected_crs WHERE auth_name = 'EPSG'"
    )
]


def projinfo(code):
    completed = subprocess.run(["projinfo", "-o", "PROJJSON", "-q", f"EPSG:{code}"], capture_output=True, text=True)
    return completed.stdout if completed.returncode == 0 else None


with ThreadPoolExecutor(8) as pool:
    expected = list(pool.map(projinfo, [code for code, _ in codes]))

inputs = [(code, kind, text) for (code, kind), text in zip(codes, expected) if text is not None]
output = subprocess.run([binary], input="\0".join(t for _, _, t in inputs) + "\0", capture_output=True, text=True, check=True).stdout
written = output.split("\0")[: len(inputs)]

verdicts = Counter()
by_kind = Counter()
examples = {}
for (code, kind, text), result in zip(inputs, written):
    if result.startswith("error "):
        verdict = "refused"
    elif result.rstrip("\n") == text.rstrip("\n"):
        verdict = "identical"
    else:
        verdict = "differs"
    verdicts[verdict] += 1
    by_kind[(kind, verdict)] += 1
    if verdict != "identical" and (kind, verdict) not in examples:
        examples[(kind, verdict)] = f"EPSG:{code} {result[:160]!r}"

print(f"{len(codes)} crs, {len(codes) - len(inputs)} projinfo could not write")
for (kind, verdict), n in sorted(by_kind.items()):
    print(f"{kind}\t{verdict}\t{n}\t{examples.get((kind, verdict), '')}")
print("totals:", dict(verdicts))
if verdicts["identical"] == len(inputs):
    print(f"PROOF PASS: projicio round-trips projinfo's projjson byte for byte for all {len(inputs)} crs")
    sys.exit(0)
print(f"PROOF FAIL: {verdicts['differs']} differ, {verdicts['refused']} refused")
sys.exit(1)
