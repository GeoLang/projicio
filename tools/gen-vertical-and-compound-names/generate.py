# writes every vertical CRS, vertical datum and compound CRS name in proj.db, of every authority, deprecated rows and aliases included, which PROJ's createObjectsFromNameEx searches
# usage: uv run tools/gen-vertical-and-compound-names/generate.py <proj.db>
import sqlite3
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TSV_OUT = REPO / "crates/projicio-core/data/vertical_and_compound_names.tsv"
TABLES = ["vertical_crs", "vertical_datum", "compound_crs"]


def rows(db, table):
    official = db.execute(f"SELECT auth_name, code, name, deprecated, 0 FROM {table}")
    # createObjectsFromNameEx leaves out the aliases EPSG_OLD gives
    aliases = db.execute(
        f"SELECT ov.auth_name, ov.code, a.alt_name, ov.deprecated, 1 FROM {table} ov "
        "JOIN alias_name a ON ov.auth_name = a.auth_name AND ov.code = a.code "
        "WHERE a.source != 'EPSG_OLD' AND a.table_name = ?",
        (table,),
    )
    for auth_name, code, name, deprecated, is_alias in [*official, *aliases]:
        assert "\t" not in name and "\n" not in name, name
        yield (table, auth_name, str(code), name, str(deprecated), str(is_alias))


def main():
    db = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
    lines = sorted({row for table in TABLES for row in rows(db, table)})
    TSV_OUT.write_text("".join("\t".join(row) + "\n" for row in lines))
    print(f"{TSV_OUT}: {len(lines)} rows")


main()
