#!/usr/bin/env bash
set -uo pipefail
proofs=$(dirname "$(realpath "$0")")
release=$(realpath "$1")
prefix=$(realpath "$2")
grids=$(realpath "$3")
datumgrid=$(realpath "$4")
log_directory=$(realpath -m "$5")
mkdir -p "$log_directory"
examples=$release/examples
db=$prefix/share/proj/proj.db
# gdal 3.12.4 links libproj.so.25, the soname PROJ 9.9.0 also has, so LD_LIBRARY_PATH makes the gdal proofs run this PROJ
export PATH=$prefix/bin:$PATH LD_LIBRARY_PATH=$prefix/lib64:$prefix/lib PROJ_DATA=$prefix/share/proj:$grids
export PROJICIO_DELIBERATE_DIFFERENCES=$proofs/../proj-agreement/deliberate_differences.tsv
run() {
  local proof=$1
  shift
  (cd /tmp && python3 -I "$proofs/$proof.py" "$@") > "$log_directory/$proof.log" 2>&1
  echo "$proof exit $? $(tail -1 "$log_directory/$proof.log")"
}
run registry "$examples/registry_records" "$db"
run projjson "$examples/projjson_round_trip" "$db"
run wkt "$examples/wkt_round_trip" "$db"
run authority-factory "$examples/authority_factory_report" "$db"
run identify "$examples/identify_batch" "$db"
run epsg-methods "$examples/epsg_method_batch" "$db"
run datum-transformations "$examples/transformation_batch" "$db"
run grid "$examples/grid_operation_batch" "$datumgrid" "$db"
run grid-operations "$examples/grid_operation_batch" "$grids" "$db"
run operations-by-code "$examples/epsg_operation_batch" "$grids" "$db"
run deformation-operations "$examples" "$grids" "$db"
run normalize-visualization "$examples/normalize_visualization_batch" "$db"
run wkt1-with-axes "$examples/authority_factory_report" "$db"
run proj-strings "$examples/proj_string_batch" "$db"
run cf-grid-mapping "$examples/cf_grid_mapping_batch" "$db"
run geokeys "$examples/geokeys_batch" "$db"
run stripped-ids "$release/projicio" "$db"
run auto-identify "$examples/auto_identify_batch" "$db"
