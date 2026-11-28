`proj-gie/` is PROJ's `test/gie/` and `gigs/` is its `test/gigs/` (the IOGP GIGS 5100 and 5200 series), copied unchanged from PROJ master 8cf4fde under the MIT licence in `LICENSES/PROJ-MIT.txt`.

`crs_axes.tsv` is the first axis of each EPSG CRS those files name, from projinfo as its header says. `gie_passing.txt` lists cases that pass today, and `tests/proj_gie.rs` fails when one of them stops passing.

`datum_transformation/` holds one operation per EPSG transformation method for `tests/datum_transformation.rs`. `epsg_<code>.input.txt` are points inside the operation's area, written by hand as `latitude longitude height epoch` in the source CRS's units, or for a geocentric CRS converted to `x y z epoch` with `cct -d 4 +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=<source ellipsoid>`. The other two files are PROJ 9.8.1's output, with `-d 6` in place of `-d 12` for geocentric CRSs:

    pipeline=$(projinfo -k operation EPSG:<code> -o PROJ -q --single-line)
    cct -d 12 $pipeline < epsg_<code>.input.txt | tee epsg_<code>.cct_forward.txt | cct -I -d 12 $pipeline > epsg_<code>.cct_inverse.txt

`candidate_operations/` serves `tests/candidate_operations.rs`, written with `PROJ_DATA` set to a directory holding only proj.db and `PROJ_NETWORK=OFF`, so PROJ 9.8.1 reads no grid. `projinfo/epsg_<a>_to_epsg_<b>.txt` is `projinfo -s EPSG:<a> -t EPSG:<b> --spatial-test intersects --grid-check known_available --summary`. `cs2cs/<pair>.input` are points written by hand in the source CRS's axis order and units, with an epoch as fourth column where the pair needs one, and `<pair>.cs2cs` is `cs2cs -d 12 EPSG:<a> EPSG:<b> < <pair>.input`. `test_operationfactory/<test>.cpp` are tests cut with `sed -n` from PROJ 9.8.1's `test/unit/test_operationfactory.cpp`, under the MIT licence in `LICENSES/PROJ-MIT.txt`.

`candidate_operations/projinfo/epsg_5703_to_epsg_4979_authority_epsg.txt` is `projinfo -s EPSG:5703 -t EPSG:4979 --spatial-test intersects --authority EPSG --summary` with the installed proj-data, and `epsg_<a>_to_epsg_<b>_any_authority.txt` is `projinfo -s EPSG:<a> -t EPSG:<b> --spatial-test intersects --summary` without `--authority`, for 5703 to 4979, 9245 to 20034 and 5628 to 4979.

`non_geodetic_operation_count.txt` is `sqlite3 /usr/share/proj/proj.db < non_geodetic_operation_count.sql`, the count of current EPSG operations and current PROJ operations between EPSG CRSs whose source or target CRS is not in `geodetic_crs`, less those that are steps of an operation between two geodetic CRSs. The PROJ operations exclude those with a PROJ string method and the concatenated operations with such a step.

`vertical_operations/` serves `tests/vertical_operations.rs`. `<name>.input.txt` are points written by hand as `latitude longitude height epoch` in the source CRS's units, or `longitude latitude height epoch` for a vertical source, and the cct files are PROJ 9.8.1's output with proj-data in `/usr/share/proj`, saved with a shell redirect:

    pipeline=$(projinfo -k operation <authority>:<code> -o PROJ -q --single-line)
    cct -d 12 $pipeline <name>.input.txt > <name>.cct_forward.txt
    cct -I -d 12 $pipeline <name>.cct_forward.txt > <name>.cct_inverse.txt

`vertical_shift_grid/projicio-test-offsets.gtx` holds the heights `tests/vertical_shift_grid.rs` writes as `GTX_HEIGHTS`. In that directory, `gtx_vgridshift_forward.txt` and `gtx_vgridshift_inverse.txt` are

    cct -d 9 +proj=vgridshift +grids=$PWD/projicio-test-offsets.gtx +multiplier=1 gtx_input.txt > gtx_vgridshift_forward.txt
    cct -I -d 9 +proj=vgridshift +grids=$PWD/projicio-test-offsets.gtx +multiplier=1 gtx_input.txt > gtx_vgridshift_inverse.txt

`horizontal_shift_grid/` holds the grids and cct output for `tests/horizontal_shift_grid.rs` and `tests/horizontal_shift_grid_proj_data.rs`. `test_hgrid_big_endian.gsb` (NTv2), `nkgrf03vel_realigned_xy_extract.ct2` (CTable2), `ntf_r93.gsb` (NTv2), `conus` (CTable2) and `ntv1_can.dat` (NTv1) are copied unchanged from PROJ 9.8.1's `data/tests`, under the MIT licence in `LICENSES/PROJ-MIT.txt`, which PROJ's `COPYING` extends to its data files. `nonlinear_with_subgrid.gsb` (NTv2 with one subgrid) and `nonlinear_ntv1.dat` are written by `python3 -I write_fixtures.py <directory>`. Each `<name>.input.txt` is hand-written as `latitude longitude height epoch` in degrees, and the cct files are PROJ 9.8.1's output, with no inverse file where the forward output leaves the grid:

    pipeline="+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +grids=$PWD/<grid> +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    cct -d 12 -o <name>.cct_forward.txt $pipeline <name>.input.txt
    cct -I -d 12 -o <name>.cct_inverse.txt $pipeline <name>.cct_forward.txt

The GeoTIFFs `geotiff_*.tif`, `gridshift_*.tif` and `geocentric_translation_varying.tif` are written by the same script, each to exercise one branch of PROJ's GeoTIFF reading: subgrids nested by extent with no `grid_name`, an 8 bit IFD that PROJ stops at (second) or refuses (first), PixelIsArea, the south row stored first under a ModelTransformation, int16 bands with GDAL scale and offset, `positive_value=west`, shifts in degrees and in radians, NaN shifts, GDAL_NODATA and NaN nodes in strips, a NaN node in a 256 by 256 float32 tile, and geocentric translations that vary by tens of metres between nodes. The `geotiff_*` cct files use `geotiff_parent_area.input.txt` and the pipeline above. The `gridshift_*` files put `+proj=gridshift +grids=$PWD/<grid>` in place of the hgridshift step. Where a grid holds NaN or nodata (`geotiff_nan_in_strips`, `gridshift_nodata`, `gridshift_nan_in_256_tile`), cct cannot read its forward output back, so the inverse file is `cct -I` run on `<name>.input.txt`. These cct files are saved with a shell redirect in place of `-o`. `geocentric_translation_<grid_ref>.*` use the EPSG:9327 pipeline with the test grid, run once with `+grid_ref=input_crs +ellps=clrk80ign` and once with `+grid_ref=output_crs +ellps=GRS80` on the xyzgridshift step:

    pipeline="+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=push +v_3 +step +proj=cart +ellps=clrk80ign +step +proj=xyzgridshift +grids=$PWD/geocentric_translation_varying.tif +grid_ref=<grid_ref> +ellps=<ellipsoid> +step +inv +proj=cart +ellps=GRS80 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    cct -d 12 $pipeline geocentric_translation_varying.input.txt > geocentric_translation_<grid_ref>.cct_forward.txt
    cct -I -d 12 $pipeline geocentric_translation_<grid_ref>.cct_forward.txt > geocentric_translation_<grid_ref>.cct_inverse.txt

`epsg_<code>.*` use the pipeline `projinfo -k operation EPSG:<code> -o PROJ -q --single-line` prints, which reads PROJ's GeoTIFF grids from proj-data (PROJ 9.8.1, proj-data in `/usr/share/proj`):

    cct -d 12 -o epsg_<code>.cct_forward.txt $(projinfo -k operation EPSG:<code> -o PROJ -q --single-line) epsg_<code>.input.txt
    cct -I -d 12 -o epsg_<code>.cct_inverse.txt $(projinfo -k operation EPSG:<code> -o PROJ -q --single-line) epsg_<code>.cct_forward.txt

`tests/horizontal_shift_grid_proj_data.rs` reads the grids of EPSG:15958, 1241 and 1312 in their older form (`ntf_r93.gsb`, `conus`, `ntv1_can.dat`), for which cct gives the same output to 1e-10 degrees. `tests/horizontal_shift_grid_proj_data_geotiff.rs` reads the GeoTIFF grids of those three, EPSG:1313, 8555 (NADCON5) and 9327 (IGN) from the directory `PROJICIO_PROJ_DATA_DIR` names, or from `/usr/share/proj` without it.

`wkt/` is projinfo 9.8.1 output (EPSG v12.029) saved with a shell redirect: `projinfo EPSG:<code> -o <dialect> -q > wkt/<dialect>/epsg_<code>.wkt`, PROJJSON in `wkt/projjson`. The non-EPSG files name the projinfo input in a comment beside the test that reads them.

Files ending `_reread` are projinfo given that fixture back (or, for WKT1 ESRI, the PROJJSON fixture), where its output differs from the one it writes from proj.db: `projinfo "$(cat wkt/<dialect>/epsg_<code>.wkt)" -o <dialect> -q`.

`wkt/projjson/epsg_<code>_from_<dialect>.json` is projinfo reading that dialect's fixture to PROJJSON: `projinfo -o PROJJSON -q "$(cat wkt/<dialect>/epsg_<code>.wkt)"`.

`identify/` serves `tests/identify.rs`, all from projinfo 9.8.1 (EPSG v12.029) saved with a shell redirect. Each `<name>.json` is `projinfo -q -o PROJJSON --single-line EPSG:<code> | jq -c '<edit>'`: `etrs89_without_id` is EPSG:4258 with `del(.id)`, `etrs89_renamed` adds `.name = "ETRS89 renamed"`, `lambert_93_without_id` is EPSG:2154 with `del(.id)`, `lambert_93_shifted_false_easting` adds `.name = "Lambert-93 shifted" | .conversion.parameters[4].value = 750000`, `etrs89_named_euref89` is EPSG:4258 with `del(.id) | .name = "EUREF89"`, `british_national_grid_by_alias` is EPSG:27700 with `del(.id) | .name = "British National Grid"`, and `gauss_kruger_zone_3_by_alias` is EPSG:31467 with `del(.id) | .name = "DHDN / Gauss-Kruger zone 3"`. `<name>.projinfo.txt` is `projinfo -q -o PROJJSON --single-line --identify --authority EPSG "$(cat <name>.json)"`. `sweref99_tm_esri.wkt` is `projinfo EPSG:3006 -o WKT1_ESRI -q --single-line`, and its `.projinfo.txt` is `projinfo -q -o WKT1_ESRI --single-line --identify --authority EPSG "$(cat <file>)"`. `utm_31n_plus_wgs84_compd_cs.wkt` is `printf 'COMPD_CS["WGS 84 / UTM zone 31N + WGS 84",%s,%s]\n'` of `projinfo EPSG:32631 -o WKT1_GDAL -q --single-line` and the same for EPSG:4326, and its `.projinfo.wkt` is `projinfo -q -o WKT1_GDAL "$(cat <file>)"`. `tm_plus_renamed_wgs84_compd_cs.wkt` is hand-written, a COMPD_CS whose second GEOGCS is named `WGS84`, and its `.projinfo.txt` is the same command with `2>&1`, which fails. `egm2008_height_bound_crs.wkt` is a hand-written BOUNDCRS from EGM2008 height to WGS 84 with the EPSG method 1025 and an `EPSG code for Interpolation CRS` parameter, `egm2008_height_bound_crs.projinfo.wkt` is `projinfo -q -o WKT2_2019` of it, `egm2008_height_bound_crs.json` is `projinfo -q -o PROJJSON --single-line` of it piped through `jq -c '.transformation.method = {"name":"Geographic3D to GravityRelatedHeight (EGM2008)","id":{"authority":"EPSG","code":1025}}'`, `egm2008_height_bound_crs_from_json.projinfo.json` is `projinfo -q -o PROJJSON` of that, `egm2008_height_bound_crs_explicit_source.json` is `egm2008_height_bound_crs.json` piped through `jq -c '.transformation.source_crs = .source_crs | .transformation.parameters += [{"name":"EPSG code for Interpolation CRS","value":4979,"unit":"unity","id":{"authority":"EPSG","code":1048}}]'`, and `egm2008_height_bound_crs_explicit_source.projinfo.json` is `projinfo -q -o PROJJSON` of that.

`proj_string/` serves `tests/proj_string.rs`. `strings.tsv` holds one name and PROJ string per line, and each `<name>.json` is projinfo 9.8.1 (EPSG v12.029) saved with a shell redirect:

    while IFS=$'\t' read -r name string; do projinfo -o PROJJSON -q "$string" > "$name.json"; done < strings.tsv
