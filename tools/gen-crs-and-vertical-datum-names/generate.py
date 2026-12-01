# writes every geodetic, projected, vertical and compound CRS name and every vertical datum name in proj.db, of every authority, deprecated rows and aliases included, which PROJ's createObjectsFromNameEx searches
# usage: uv run tools/gen-crs-and-vertical-datum-names/generate.py <proj.db>
import sqlite3
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TSV_OUT = REPO / "crates/projicio-core/data/crs_and_vertical_datum_names.tsv"
# createObjectsFromNameEx searches geodetic_crs rows of one type for GEOGRAPHIC_2D_CRS and GEOGRAPHIC_3D_CRS, and of every type for GEODETIC_CRS
SOURCES = [
    ("vertical_crs", "vertical_crs", None),
    ("vertical_datum", "vertical_datum", None),
    ("compound_crs", "compound_crs", None),
    ("geographic_2D_crs", "geodetic_crs", "geographic 2D"),
    ("geographic_3D_crs", "geodetic_crs", "geographic 3D"),
    ("geocentric_crs", "geodetic_crs", "geocentric"),
    ("other_geodetic_crs", "geodetic_crs", "other"),
    ("projected_crs", "projected_crs", None),
]


def rows(db, label, table, crs_type):
    type_condition, type_parameters = ("AND ov.type = ?", (crs_type,)) if crs_type else ("", ())
    official = db.execute(
        f"SELECT ov.auth_name, ov.code, ov.name, ov.deprecated, 0 FROM {table} ov WHERE 1 = 1 {type_condition}",
        type_parameters,
    )
    # createObjectsFromNameEx leaves out the aliases EPSG_OLD gives
    aliases = db.execute(
        f"SELECT ov.auth_name, ov.code, a.alt_name, ov.deprecated, 1 FROM {table} ov "
        "JOIN alias_name a ON ov.auth_name = a.auth_name AND ov.code = a.code "
        f"WHERE a.source != 'EPSG_OLD' AND a.table_name = ? {type_condition}",
        (table, *type_parameters),
    )
    for auth_name, code, name, deprecated, is_alias in [*official, *aliases]:
        assert "\t" not in name and "\n" not in name, name
        yield (label, auth_name, str(code), name, str(deprecated), str(is_alias))


def main():
    db = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
    lines = sorted({row for source in SOURCES for row in rows(db, *source)})
    TSV_OUT.write_text("".join("\t".join(row) + "\n" for row in lines))
    print(f"{TSV_OUT}: {len(lines)} rows")


main()
