# proof: projicio reads and writes PROJ's WKT1 GDAL, WKT1 ESRI, WKT2 2015 and WKT2 2019 for every EPSG geodetic, projected, vertical, compound and engineering crs, deprecated ones included
# input: per crs, projinfo's PROJJSON and each WKT dialect from proj.db, projinfo writing each dialect from that PROJJSON, projinfo reading each WKT back to PROJJSON,
#        and projinfo writing WKT1 GDAL from its WKT1 GDAL of EPSG:<code>
# pass: projicio writes each dialect byte for byte as projinfo does from the same input (WKT1 from the registry against projinfo EPSG:<code>, WKT2 from the PROJJSON against projinfo given that PROJJSON), or both refuse,
#       projicio reads each WKT to the object projinfo reads it to,
#       and projicio writes WKT1 GDAL from the object it reads from projinfo's WKT1 GDAL as projinfo does, so a deprecated crs keeps its " (deprecated)" mark
import sqlite3
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

DIALECTS = ["WKT2:2019", "WKT2:2015", "WKT1:GDAL", "WKT1:ESRI"]
REREAD = "WKT1_GDAL_REREAD"
LINES_PER_CRS = len(DIALECTS) + 1
WRITE_PASSES = ("identical", "both refused")
READ_PASSES = ("equal", "no input")

binary = sys.argv[1]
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


def run_projinfo(output_format, crs_input):
    if not crs_input:
        return ""
    completed = subprocess.run(["projinfo", "-o", output_format, "-q", crs_input], capture_output=True, text=True)
    return completed.stdout if completed.returncode == 0 else ""


def references(code):
    projjson = run_projinfo("PROJJSON", f"EPSG:{code}")
    texts = [projjson]
    wkt1_gdal = ""
    for dialect in DIALECTS:
        epsg_wkt = run_projinfo(dialect, f"EPSG:{code}")
        if dialect == "WKT1:GDAL":
            wkt1_gdal = epsg_wkt
        texts += [epsg_wkt, run_projinfo(dialect, projjson), run_projinfo("PROJJSON", epsg_wkt)]
    texts.append(run_projinfo("WKT1:GDAL", wkt1_gdal))
    return texts


with ThreadPoolExecutor(8) as pool:
    outputs = list(pool.map(references, [code for code, _, _ in codes]))

records = "".join(code + "\0" + "".join(text + "\0" for text in texts) for (code, _, _), texts in zip(codes, outputs))
lines = subprocess.run([binary], input=records, capture_output=True, text=True, check=True).stdout.splitlines()
if len(lines) != LINES_PER_CRS * len(codes):
    sys.exit(f"PROOF FAIL: expected {LINES_PER_CRS * len(codes)} verdict lines, got {len(lines)}")

write_counts = Counter()
read_counts = Counter()
examples = {}
for index, line in enumerate(lines):
    code, kind, status = codes[index // LINES_PER_CRS]
    dialect, write, read = line.split("\t", 2)
    write_kind = write.split(":")[0].split(" (")[0]
    write_counts[(status, dialect, kind, write_kind)] += 1
    checks = [("write", write_kind, WRITE_PASSES, write)]
    if dialect != REREAD:
        read_kind = read.split(":")[0]
        read_counts[(status, dialect, kind, read_kind)] += 1
        checks.append(("read", read_kind, READ_PASSES, read))
    for stage, verdict, passes, text in checks:
        key = (status, stage, dialect, kind, verdict)
        if verdict not in passes:
            print("fail", status, stage, dialect, kind, f"EPSG:{code}", verdict, sep="\t", file=sys.stderr)
        if verdict not in passes and key not in examples:
            examples[key] = f"EPSG:{code} {text[:220]}"

print("status\tstage\tdialect\tkind\tverdict\tcount")
for (status, dialect, kind, verdict), n in sorted(write_counts.items()):
    print(f"{status}\twrite\t{dialect}\t{kind}\t{verdict}\t{n}")
for (status, dialect, kind, verdict), n in sorted(read_counts.items()):
    print(f"{status}\tread\t{dialect}\t{kind}\t{verdict}\t{n}")
for key, example in sorted(examples.items()):
    print("example", *key, example, sep="\t")

crs_counts = Counter(status for _, _, status in codes)
failures = Counter()
for (status, _, _, verdict), n in write_counts.items():
    if verdict not in WRITE_PASSES:
        failures[(status, "write")] += n
for (status, _, _, verdict), n in read_counts.items():
    if verdict not in READ_PASSES:
        failures[(status, "read")] += n
for status in ("current", "deprecated"):
    print(f"{status}: {crs_counts[status]} crs, {failures[(status, 'write')]} writes and {failures[(status, 'read')]} reads fail")
if not failures:
    print(f"PROOF PASS: all {crs_counts['current']} current and {crs_counts['deprecated']} deprecated crs, every dialect written byte for byte as projinfo writes it from the same input, read to the object projinfo reads, and WKT1 GDAL written back from its own read as projinfo writes it")
    sys.exit(0)
print(f"PROOF FAIL: {sum(n for (_, stage), n in failures.items() if stage == 'write')} writes and {sum(n for (_, stage), n in failures.items() if stage == 'read')} reads fail")
sys.exit(1)
