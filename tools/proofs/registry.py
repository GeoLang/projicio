# every record projicio's embedded registry decodes, compared field by field with proj.db through sqlite3
# scope: every EPSG crs of every kind, deprecated ones included, with their datums, coordinate systems and conversions,
#        every current EPSG operation, and the current PROJ-authority operations between EPSG crs except those whose
#        method is a PROJ string, with every step they chain
import json
import sqlite3
import subprocess
import sys
from collections import Counter, defaultdict

binary, database = sys.argv[1], sys.argv[2]
connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
connection.row_factory = sqlite3.Row


def rows(sql, *arguments):
    return connection.execute(sql, arguments).fetchall()


def codes(sql, *arguments):
    return [int(row[0]) for row in rows(sql, *arguments)]


# gen-epsg-registry keeps each proj.db float as the double sqlite stores
def number(value):
    if value is None:
        return None
    return float(value)


def code_or_none(value):
    return None if value is None else int(value)


operation_tables = ["helmert_transformation", "grid_transformation", "other_transformation", "concatenated_operation"]

# what proj.db says each record is
expected = {}

for row in rows("SELECT * FROM unit_of_measure WHERE auth_name = 'EPSG'"):
    expected[("unit", str(row["code"]))] = {
        "name": row["name"],
        "kind": row["type"],
        "to_si_factor": number(row["conv_factor"]),
    }

for row in rows("SELECT * FROM ellipsoid WHERE auth_name = 'EPSG'"):
    expected[("ellipsoid", str(row["code"]))] = {
        "name": row["name"],
        "semi_major_axis": number(row["semi_major_axis"]),
        "unit_code": int(row["uom_code"]),
        "inverse_flattening": number(row["inv_flattening"]),
        "semi_minor_axis": number(row["semi_minor_axis"]),
    }

for row in rows("SELECT * FROM prime_meridian WHERE auth_name = 'EPSG'"):
    expected[("prime_meridian", str(row["code"]))] = {
        "name": row["name"],
        "longitude": number(row["longitude"]),
        "unit_code": int(row["uom_code"]),
    }

ensemble_members = defaultdict(list)
for row in rows(
    "SELECT ensemble_code, member_code FROM geodetic_datum_ensemble_member"
    " WHERE ensemble_auth_name = 'EPSG' ORDER BY ensemble_code, sequence"
):
    ensemble_members[int(row["ensemble_code"])].append(int(row["member_code"]))

for row in rows("SELECT * FROM geodetic_datum WHERE auth_name = 'EPSG'"):
    code = int(row["code"])
    ensemble = None
    if row["ensemble_accuracy"] is not None:
        ensemble = {"accuracy": number(row["ensemble_accuracy"]), "member_codes": ensemble_members[code]}
    expected[("datum", str(code))] = {
        "name": row["name"],
        "ellipsoid_code": int(row["ellipsoid_code"]),
        "prime_meridian_code": int(row["prime_meridian_code"]),
        "publication_date": row["publication_date"],
        "frame_reference_epoch": number(row["frame_reference_epoch"]),
        "ensemble": ensemble,
    }

vertical_ensemble_members = defaultdict(list)
for row in rows(
    "SELECT ensemble_code, member_code FROM vertical_datum_ensemble_member"
    " WHERE ensemble_auth_name = 'EPSG' ORDER BY ensemble_code, sequence"
):
    vertical_ensemble_members[int(row["ensemble_code"])].append(int(row["member_code"]))

for row in rows("SELECT * FROM vertical_datum WHERE auth_name = 'EPSG'"):
    code = int(row["code"])
    ensemble = None
    if row["ensemble_accuracy"] is not None:
        ensemble = {"accuracy": number(row["ensemble_accuracy"]), "member_codes": vertical_ensemble_members[code]}
    expected[("vertical_datum", str(code))] = {
        "name": row["name"],
        "frame_reference_epoch": number(row["frame_reference_epoch"]),
        "anchor_epoch": number(row["anchor_epoch"]),
        "ensemble": ensemble,
    }

for row in rows("SELECT * FROM engineering_datum WHERE auth_name = 'EPSG'"):
    expected[("engineering_datum", str(row["code"]))] = {"name": row["name"]}

axes = defaultdict(list)
for row in rows(
    "SELECT * FROM axis WHERE coordinate_system_auth_name = 'EPSG'"
    " ORDER BY coordinate_system_code, coordinate_system_order"
):
    axes[int(row["coordinate_system_code"])].append(
        {
            "name": row["name"],
            "abbreviation": row["abbrev"],
            "orientation": row["orientation"],
            "unit_code": code_or_none(row["uom_code"]),
        }
    )
for row in rows("SELECT * FROM coordinate_system WHERE auth_name = 'EPSG'"):
    code = int(row["code"])
    expected[("coordinate_system", str(code))] = {"kind": row["type"], "axes": axes[code]}

extents = defaultdict(list)
for row in rows(
    "SELECT object_table_name, object_auth_name, object_code, extent_code FROM usage"
    " WHERE object_auth_name IN ('EPSG', 'PROJ') AND extent_auth_name = 'EPSG'"
):
    extents[(row["object_table_name"], row["object_auth_name"], str(row["object_code"]))].append(int(row["extent_code"]))

# every crs of every kind, deprecated ones included, must decode
required_crs_codes = set()
for row in rows("SELECT * FROM geodetic_crs WHERE auth_name = 'EPSG'"):
    code = int(row["code"])
    if row["type"] not in ("geographic 2D", "geographic 3D", "geocentric"):
        continue
    required_crs_codes.add(code)
    expected[("crs", str(code))] = {
        "kind": {"type": row["type"], "datum_code": int(row["datum_code"])},
        "coordinate_system_code": int(row["coordinate_system_code"]),
        "extent_codes": sorted(extents[("geodetic_crs", "EPSG", str(code))]),
    }
for row in rows("SELECT * FROM projected_crs WHERE auth_name = 'EPSG'"):
    code = int(row["code"])
    required_crs_codes.add(code)
    expected[("crs", str(code))] = {
        "kind": {
            "type": "projected",
            "base_crs_code": int(row["geodetic_crs_code"]),
            "conversion_code": int(row["conversion_code"]),
        },
        "coordinate_system_code": int(row["coordinate_system_code"]),
        "extent_codes": sorted(extents[("projected_crs", "EPSG", str(code))]),
    }
for table, kind in (("vertical_crs", "vertical"), ("engineering_crs", "engineering")):
    for row in rows(f"SELECT * FROM {table} WHERE auth_name = 'EPSG'"):
        code = int(row["code"])
        required_crs_codes.add(code)
        expected[("crs", str(code))] = {
            "kind": {"type": kind, "datum_code": int(row["datum_code"])},
            "coordinate_system_code": int(row["coordinate_system_code"]),
            "extent_codes": sorted(extents[(table, "EPSG", str(code))]),
        }
for row in rows("SELECT * FROM compound_crs WHERE auth_name = 'EPSG'"):
    code = int(row["code"])
    required_crs_codes.add(code)
    expected[("crs", str(code))] = {
        "kind": {
            "type": "compound",
            "horizontal_crs_code": int(row["horiz_crs_code"]),
            "vertical_crs_code": int(row["vertical_crs_code"]),
        },
        "coordinate_system_code": None,
        "extent_codes": sorted(extents[("compound_crs", "EPSG", str(code))]),
    }

# gen-epsg-registry's crs_kind: geographic 2D and 3D are geographic, projected is projected, every other type is other
CRS_KINDS = {"geographic 2D": "geographic", "geographic 3D": "geographic", "projected": "projected"}
deprecated_crs_count = 0
for row in rows("SELECT code, name, type, deprecated FROM crs_view WHERE auth_name = 'EPSG'"):
    deprecated_crs_count += bool(row["deprecated"])
    expected[("metadata", str(row["code"]))] = {
        "name": row["name"],
        "kind": CRS_KINDS.get(row["type"], "other"),
        "deprecated": bool(row["deprecated"]),
    }


def parameters(row):
    values = []
    slot = 1
    while f"param{slot}_code" in row.keys():
        if row[f"param{slot}_code"] is not None:
            values.append(
                {
                    "code": int(row[f"param{slot}_code"]),
                    "name": row[f"param{slot}_name"],
                    "value": number(row[f"param{slot}_value"]),
                    "unit_code": code_or_none(row[f"param{slot}_uom_code"]),
                }
            )
        slot += 1
    return values


conversion_codes = set()
for row in rows("SELECT * FROM conversion WHERE auth_name = 'EPSG'"):
    conversion_codes.add(int(row["code"]))
    expected[("conversion", str(row["code"]))] = {
        "name": row["name"],
        "method_code": int(row["method_code"]),
        "method_name": row["method_name"],
        "parameters": parameters(row),
    }


def measured_vector(row, names, unit):
    if row[names[0]] is None:
        return None
    return {"values": [number(row[name]) for name in names], "unit_code": int(row[unit])}


def measure(row, name, unit):
    if row[name] is None:
        return None
    return {"value": number(row[name]), "unit_code": int(row[unit])}


def operation_key(auth_name, code):
    return str(code) if auth_name == "EPSG" else f"{auth_name}:{code}"


operation_rows = {}
for table in operation_tables:
    for row in rows(
        f"SELECT * FROM {table} WHERE auth_name IN ('EPSG', 'PROJ')"
        " AND source_crs_auth_name = 'EPSG' AND target_crs_auth_name = 'EPSG'"
    ):
        operation_rows[operation_key(row["auth_name"], row["code"])] = (table, row)

steps = defaultdict(list)
for row in rows(
    "SELECT operation_auth_name, operation_code, step_auth_name, step_code, step_direction FROM concatenated_operation_step"
    " WHERE operation_auth_name IN ('EPSG', 'PROJ') ORDER BY operation_auth_name, operation_code, step_number"
):
    steps[operation_key(row["operation_auth_name"], row["operation_code"])].append(row)


def step_reference(step):
    if step["step_auth_name"] == "EPSG" and int(step["step_code"]) in conversion_codes:
        reference = ["conversion", int(step["step_code"])]
    elif step["step_auth_name"] == "EPSG":
        reference = ["operation", int(step["step_code"])]
    else:
        reference = ["operation", operation_key(step["step_auth_name"], step["step_code"])]
    # proj.db gives the steps of EPSG operations no direction
    if step["step_direction"] is not None:
        reference.append(step["step_direction"])
    return reference

# PROJ-authority operations whose method is a PROJ string, and the concatenated operations with one as a step
proj_string_operations = {code for code, (table, row) in operation_rows.items() if table != "concatenated_operation" and row["method_auth_name"] == "PROJ"}
left_out_operations = proj_string_operations | {
    code for code in operation_rows if any(step_reference(step)[1] in proj_string_operations for step in steps[code])
}

for code, (table, row) in operation_rows.items():
    if code in left_out_operations:
        continue
    if table == "helmert_transformation":
        kind = {
            "kind": "helmert",
            "method_code": int(row["method_code"]),
            "method_name": row["method_name"],
            "translation": measured_vector(row, ["tx", "ty", "tz"], "translation_uom_code"),
            "rotation": measured_vector(row, ["rx", "ry", "rz"], "rotation_uom_code"),
            "scale_difference": measure(row, "scale_difference", "scale_difference_uom_code"),
            "rate_translation": measured_vector(row, ["rate_tx", "rate_ty", "rate_tz"], "rate_translation_uom_code"),
            "rate_rotation": measured_vector(row, ["rate_rx", "rate_ry", "rate_rz"], "rate_rotation_uom_code"),
            "rate_scale_difference": measure(row, "rate_scale_difference", "rate_scale_difference_uom_code"),
            "epoch": measure(row, "epoch", "epoch_uom_code"),
            "pivot": measured_vector(row, ["px", "py", "pz"], "pivot_uom_code"),
        }
    elif table == "concatenated_operation":
        kind = {"kind": "concatenated", "steps": [step_reference(step) for step in steps[code]]}
    else:
        grids = [
            {
                "parameter_code": int(row["grid_param_code"]),
                "parameter_name": row["grid_param_name"],
                "file_name": row["grid_name"],
            }
        ] if row["grid_param_code"] is not None else []
        if "grid2_param_code" in row.keys() and row["grid2_param_code"] is not None:
            grids.append(
                {
                    "parameter_code": int(row["grid2_param_code"]),
                    "parameter_name": row["grid2_param_name"],
                    "file_name": row["grid2_name"],
                }
            )
        kind = {
            "kind": "grid" if table == "grid_transformation" else "other",
            "method_code": int(row["method_code"]),
            "method_name": row["method_name"],
            "parameters": parameters(row),
            "grids": grids,
            "interpolation_crs_code": code_or_none(row["interpolation_crs_code"]) if "interpolation_crs_code" in row.keys() else None,
        }
    expected[("operation", str(code))] = {
        "name": row["name"],
        "source_crs_code": int(row["source_crs_code"]),
        "target_crs_code": int(row["target_crs_code"]),
        "accuracy": number(row["accuracy"]),
        "extent_codes": sorted(extents[(table, row["auth_name"], str(row["code"]))]),
        "kind": kind,
    }

# the operations the registry must hold: current ones between two EPSG crs, plus every step they chain
selected_operations = set()
pending = [
    code
    for code, (table, row) in operation_rows.items()
    if not row["deprecated"]
    and row["source_crs_auth_name"] == "EPSG"
    and row["target_crs_auth_name"] == "EPSG"
    and code not in left_out_operations
]
while pending:
    code = pending.pop()
    if code in selected_operations:
        continue
    selected_operations.add(code)
    for step in steps[code]:
        kind, step_code = step_reference(step)[:2]
        if kind == "operation":
            pending.append(str(step_code))

supersessions = defaultdict(list)
# proj.db repeats some supersession rows word for word
for row in rows(
    "SELECT DISTINCT superseded_code, replacement_code, same_source_target_crs FROM supersession"
    " WHERE superseded_auth_name = 'EPSG' AND replacement_auth_name = 'EPSG'"
    " AND superseded_table_name IN ('helmert_transformation', 'grid_transformation',"
    " 'other_transformation', 'concatenated_operation')"
):
    supersessions[int(row["superseded_code"])].append(
        {"replacement_code": int(row["replacement_code"]), "same_source_target_crs": bool(row["same_source_target_crs"])}
    )
for code in selected_operations:
    if code.isdigit():
        expected[("supersession", code)] = sorted(supersessions[int(code)], key=lambda value: value["replacement_code"])

for row in rows("SELECT * FROM grid_alternatives"):
    expected[("grid", row["original_grid_name"])] = {
        "proj_grid_name": row["proj_grid_name"] or None,
        "old_proj_grid_name": row["old_proj_grid_name"],
        "format": row["proj_grid_format"],
        "proj_method": row["proj_method"],
        "inverse_direction": bool(row["inverse_direction"]),
        "url": row["url"],
        "open_license": bool(row["open_license"]),
        "direct_download": bool(row["direct_download"]),
    }

requests = sorted(expected)
process = subprocess.run(
    [binary],
    input="".join(f"{kind} {key}\n" for kind, key in requests),
    capture_output=True,
    text=True,
    check=True,
)
decoded = dict(zip(requests, (json.loads(line) for line in process.stdout.splitlines())))
assert len(decoded) == len(requests), "one output line per request"


def normalised(kind, value):
    if value is None:
        return None
    if kind in ("crs", "operation"):
        value = dict(value, extent_codes=sorted(value["extent_codes"]))
    if kind == "supersession":
        return sorted(value, key=lambda item: item["replacement_code"])
    return value


present = Counter()
mismatches = defaultdict(list)
for request in requests:
    kind = request[0]
    value = decoded[request]
    if value is None or value == []:
        continue
    present[kind] += 1
    if normalised(kind, value) != normalised(kind, expected[request]):
        mismatches[kind].append(request)

missing = defaultdict(list)
for code in sorted(required_crs_codes):
    if decoded[("crs", str(code))] is None:
        missing["crs"].append(code)
for kind, key in requests:
    if kind == "metadata" and decoded[(kind, key)] is None:
        missing["metadata"].append(int(key))
for code in sorted(selected_operations):
    if decoded[("operation", code)] is None:
        missing["operation"].append(code)
unexpected_operations = sorted(
    key for kind, key in requests if kind == "operation" and decoded[(kind, key)] is not None and key not in selected_operations
)

# every code a decoded record points at must decode too
dangling = defaultdict(set)


def require(kind, code):
    if code is not None and decoded.get((kind, str(code))) is None:
        dangling[kind].add(code)


for (kind, key), value in decoded.items():
    if value is None or kind in ("supersession", "unit", "grid", "metadata", "engineering_datum"):
        continue
    if kind in ("ellipsoid", "prime_meridian"):
        require("unit", value["unit_code"])
    elif kind == "datum":
        require("ellipsoid", value["ellipsoid_code"])
        require("prime_meridian", value["prime_meridian_code"])
        for member in (value["ensemble"] or {}).get("member_codes", []):
            require("datum", member)
    elif kind == "coordinate_system":
        for axis in value["axes"]:
            require("unit", axis["unit_code"])
    elif kind == "vertical_datum":
        for member in (value["ensemble"] or {}).get("member_codes", []):
            require("vertical_datum", member)
    elif kind == "crs":
        require("coordinate_system", value["coordinate_system_code"])
        crs_type = value["kind"]["type"]
        if crs_type == "projected":
            require("crs", value["kind"]["base_crs_code"])
            require("conversion", value["kind"]["conversion_code"])
        elif crs_type == "compound":
            require("crs", value["kind"]["horizontal_crs_code"])
            require("crs", value["kind"]["vertical_crs_code"])
        elif crs_type == "vertical":
            require("vertical_datum", value["kind"]["datum_code"])
        elif crs_type == "engineering":
            require("engineering_datum", value["kind"]["datum_code"])
        else:
            require("datum", value["kind"]["datum_code"])
    elif kind == "conversion":
        for parameter in value["parameters"]:
            require("unit", parameter["unit_code"])
    elif kind == "operation":
        require("crs", value["source_crs_code"])
        require("crs", value["target_crs_code"])
        body = value["kind"]
        if body["kind"] == "concatenated":
            for step_kind, step_code, *_ in body["steps"]:
                require(step_kind, step_code)
        elif body["kind"] == "helmert":
            for field in ("translation", "rotation", "scale_difference", "rate_translation", "rate_rotation", "rate_scale_difference", "epoch", "pivot"):
                if body[field] is not None:
                    require("unit", body[field]["unit_code"])
        else:
            require("crs", body["interpolation_crs_code"])
            for parameter in body["parameters"]:
                require("unit", parameter["unit_code"])
            for grid in body["grids"]:
                if ("grid", grid["file_name"]) in expected and decoded[("grid", grid["file_name"])] is None:
                    dangling["grid"].add(grid["file_name"])

current_epsg_operations = [code for code, (table, row) in operation_rows.items() if code.isdigit() and not row["deprecated"]]
print(f"proj.db {database}")
print("decoded records: " + ", ".join(f"{kind} {count}" for kind, count in sorted(present.items())))
print(f"current EPSG operations {len(current_epsg_operations)}, PROJ-authority operations left out {len(left_out_operations)}")
print(f"operations required {len(selected_operations)}, decoded {present['operation']}")
print(f"CRSs required {len(required_crs_codes)}, CRS metadata records {sum(1 for kind, _ in requests if kind == 'metadata')} of which {deprecated_crs_count} deprecated")

failed = False
for kind, requests_with_difference in sorted(mismatches.items()):
    failed = True
    print(f"MISMATCH {kind}: {len(requests_with_difference)}")
    for request in requests_with_difference[:20]:
        print(f"  {request}\n    registry {json.dumps(decoded[request], sort_keys=True)}\n    proj.db  {json.dumps(expected[request], sort_keys=True)}")
for kind, values in sorted(missing.items()):
    failed = True
    print(f"MISSING {kind}: {len(values)}, first {values[:10]}")
if unexpected_operations:
    failed = True
    print(f"UNEXPECTED operations: {len(unexpected_operations)}, first {unexpected_operations[:10]}")
for kind, values in sorted(dangling.items()):
    failed = True
    print(f"DANGLING {kind}: {len(values)}, first {sorted(values, key=str)[:10]}")
print("PROOF FAIL" if failed else "PROOF PASS")
sys.exit(1 if failed else 0)
