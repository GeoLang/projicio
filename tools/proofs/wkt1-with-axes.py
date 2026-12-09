# proof: projicio's to_wkt_with_axes(Wkt1Gdal, SingleLine) writes what gdal's OGRSpatialReference::exportToWkt with FORMAT=WKT1_GDAL writes, the definition gdal's geopackage driver stores
# input: every EPSG geodetic, projected, vertical and compound crs in proj.db, deprecated ones included, through osr.ImportFromEPSG
# pass: every crs gdal writes is written byte for byte the same, and projicio refuses every crs gdal refuses
import sqlite3
import subprocess
import sys
from collections import Counter

from osgeo import gdal, osr

PASSES = ("identical", "both refused")

gdal.UseExceptions()
# gdal replaces a deprecated crs with its successor unless this is NO
gdal.SetConfigOption("OSR_USE_NON_DEPRECATED", "NO")
binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"
db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
crs_rows = list(
    db.execute(
        "SELECT code, type, deprecated FROM geodetic_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'projected', deprecated FROM projected_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'vertical', deprecated FROM vertical_crs WHERE auth_name = 'EPSG' "
        "UNION ALL SELECT code, 'compound', deprecated FROM compound_crs WHERE auth_name = 'EPSG'"
    )
)


def gdal_wkt1(code):
    srs = osr.SpatialReference()
    try:
        srs.ImportFromEPSG(int(code))
        text = srs.ExportToWkt(["FORMAT=WKT1_GDAL"])
    except RuntimeError:
        return None
    return text or None


expected = [gdal_wkt1(code) for code, _, _ in crs_rows]
request = "".join(f"wkt1_with_axes {code}\n" for code, _, _ in crs_rows)
written = subprocess.run([binary], input=request, capture_output=True, text=True, check=True).stdout.split("\0")[: len(crs_rows)]

verdicts = Counter()
by_kind = Counter()
examples = {}
for (code, kind, deprecated), text, result in zip(crs_rows, expected, written):
    status = "deprecated" if deprecated else "current"
    if text is None:
        verdict = "both refused" if result.startswith("error ") else "written where gdal refused"
    elif result.startswith("error "):
        verdict = "refused"
    else:
        verdict = "identical" if result == text else "differs"
    verdicts[(status, verdict)] += 1
    by_kind[(status, kind, verdict)] += 1
    if verdict not in PASSES:
        print(f"{verdict}: {status} {kind} {code}\n  projicio {result!r}\n  gdal     {text!r}")
    if verdict not in PASSES and (status, kind, verdict) not in examples:
        examples[(status, kind, verdict)] = code

print(f"{len(crs_rows)} crs, {sum(text is None for text in expected)} gdal could not write, gdal {gdal.__version__}")
for (status, kind, verdict), n in sorted(by_kind.items()):
    print(f"{status}\t{kind}\t{verdict}\t{n}\t{examples.get((status, kind, verdict), '')}")
for status in ("current", "deprecated"):
    counts = {verdict: n for (each_status, verdict), n in verdicts.items() if each_status == status}
    print(f"{status}: {counts}")
failures = sum(n for (_, verdict), n in verdicts.items() if verdict not in PASSES)
if failures == 0:
    print(f"PROOF PASS: projicio's WKT1 GDAL with axes equals gdal's exportToWkt FORMAT=WKT1_GDAL byte for byte for all {len(crs_rows)} EPSG crs, and projicio refuses every crs gdal refuses")
    sys.exit(0)
print(f"PROOF FAIL: {failures} of {len(crs_rows)} crs differ or are refused")
sys.exit(1)
