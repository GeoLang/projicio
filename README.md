# Projicio

[![CI](https://github.com/GeoLang/projicio/actions/workflows/ci.yml/badge.svg)](https://github.com/GeoLang/projicio/actions)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/License-AGPL--3.0--or--later-blue.svg)](LICENSE)

A Rust port of PROJ 9.9.1 with built-in EPSG, ESRI, IGNF and IAU registries.
Operations that use datum or deformation grids need the matching files
[registered at runtime](docs/guide.md#datum-shift-grids).

The [`proj`](https://github.com/georust/proj) crate binds the C++ library. projicio
reimplements it, so it needs no C++ toolchain or libproj and builds for
`wasm32-unknown-unknown`.

[Site](https://geolang.github.io/projicio/) · [Guide](docs/guide.md) · [API](https://geolang.github.io/projicio/api/) · [crates.io](https://crates.io/crates/projicio-core)

## Install

```bash
cargo add projicio-core
cargo install projicio-cli
```

## Example

```rust
use projicio_core::{Coord3d, Transform};

fn main() -> Result<(), projicio_core::Error> {
    let transform = Transform::new("EPSG:4326", "EPSG:3857")?;
    let point = transform.convert(Coord3d::new(-74.006, 40.7128, 0.0))?;
    // -8238310.24 4970071.58
    println!("{:.2} {:.2}", point.x, point.y);
    Ok(())
}
```

```console
$ projicio transform --from "WGS 84" --to EPSG:27700 -- -0.1275 51.50722
530050.0776323065 180360.61022860848 0

$ projicio transform --from EPSG:4979 --to EPSG:7415 -- 5.387 52.155 50
154986.07315130948 462980.82937194686 50

$ printf '%s\n' '-0.1275 51.50722' '-3.1883 55.9533 10' | projicio transform --from "WGS 84" --to EPSG:27700
530050.0776323065 180360.61022860848 0
325897.2179829373 674001.2016146986 10

$ projicio --grid us_noaa_conus.tif=/usr/share/proj/us_noaa_conus.tif \
    transform --from EPSG:4267 --to EPSG:4269 -- -100 35
-100.00038407166934 35.00005278555619 0
```

## Speed

[`tools/proj-bench`](tools/proj-bench) converts the same 250,000 points with projicio and
PROJ 9.9.1 in one process, on an AMD Ryzen 9 6900HX. Times are in ns per point, the median of
three runs on one core. The batch is projicio's `convert_in_place` against PROJ's
`proj_trans_generic`. The threaded column is `convert_in_place_on_threads` on 16 cores. The last
two columns time a second build of the same transform.

| Pair | projicio | PROJ 9.9.1 | projicio, 16 threads | `Transform::new` | `proj_create_crs_to_crs` |
|---|---|---|---|---|---|
| WGS 84 to UTM zone 18N, EPSG:4326 to 32618 | 26.9 | 115.7 | 3.8 | 46 µs | 95 µs |
| RGF93 to Lambert-93, EPSG:4171 to 2154 | 24.2 | 87.4 | 3.5 | 42 µs | 97 µs |
| WGS 84 to World Mercator, EPSG:4326 to 3395 | 18.8 | 74.5 | 3.7 | 50 µs | 104 µs |
| ESRI WKT of NAD83 / UTM zone 18N to EPSG:4269 | 36.7 | 134.8 | 5.4 | 61 µs | 10.8 ms |
| NAD27 to NAD83 by grid, EPSG:4267 to 4269 | 153.2 | 149.1 | 21.8 | 0.23 ms | 8.0 ms |
| Amersfoort to WGS 84 by Helmert, EPSG:4289 to 4326 | 156.0 | 180.6 | 16.2 | 0.33 ms | 0.42 ms |

The four projection batches run four points at a time with SIMD and land within 10 nm of PROJ.
`CrsToCrsOptions { simd_batches: false, .. }` gives PROJ's result bit for bit for UTM and World
Mercator, and within 2 nm for the other two. The grid and Helmert pairs run one point at a time. projicio builds a transform from its embedded registry, with no SQLite.

## A port of PROJ

The CRS model, the readers and writers, CRS identification, the operation search and the
projections, datum transformations and grid readers follow PROJ's C++ code. The proofs in
[`tools/proofs`](tools/proofs) compare projicio with PROJ 9.9.1 over the whole registry.
The proof suite passed at the 0.2.1 baseline shown below. A case where both
refuse counts as a pass.

| Proof | Reference | Result |
|---|---|---|
| `projjson` | `projinfo` | 7,095 CRSs byte for byte |
| `wkt` | `projinfo` | 8,004 CRSs in WKT1 GDAL, WKT1 ESRI, WKT2 2015 and 2019, byte for byte |
| `authority-factory` | `projinfo` | 19,285 registry objects byte for byte |
| `identify` | `projinfo --identify` | 24,414 inputs from 8,004 CRSs |
| `normalize-visualization` | `projinfo --normalize-axis-order` | 11,494 CRSs byte for byte |
| `proj-strings` | `projinfo -o PROJ` | 10,816 operation, conversion and candidate strings byte for byte |
| `epsg-methods` | `cs2cs` | 5,396 projected CRSs within 1 mm |
| `datum-transformations` | `cct` | 1,494 operations within 1 mm |
| `grid-operations` | `cct` | 339 grid operations within 1 mm |
| `grid` | `cct` with proj-datumgrid-1.8 | 36 NADCON, NTv1 and NTv2 operations within 1 mm |
| `operations-by-code` | `cct` | 1,129 vertical, compound and concatenated operations within 1 mm |
| `deformation-operations` | `cct` | 458 velocity grid, point motion and deformation model cases within 1 mm |
| `stripped-ids` | projicio by code | 5,416 projected CRSs with their ids removed run as by code |
| `registry` | `proj.db` | 8,004 CRSs and 3,120 operations |
| `wkt1-with-axes` | GDAL | 7,988 CRSs byte for byte |
| `cf-grid-mapping` | GDAL netCDF driver | 5,907 CRSs and 26 grid mappings |
| `geokeys` | GDAL GeoTIFF driver | At 0.2.1, 12,637 CRSs read and 12,556 written. See [later results](CHANGELOG.md) for updates. |
| `auto-identify` | GDAL `AutoIdentifyEPSG` | 12,108 inputs |

[`tools/proj-agreement`](tools/proj-agreement) compares with `cs2cs` from WGS 84 to every
current EPSG CRS and over every current EPSG operation. At the 0.2.1 baseline, all 10,397
scored cases with grids and 10,411 without grids either agreed within 1 cm or were refused
by both engines.

The agreement reports track intentional differences and known divergences separately. The
reasons are recorded in
[`deliberate_differences.tsv`](tools/proj-agreement/deliberate_differences.tsv) and
[`known_divergences.tsv`](tools/proj-agreement/known_divergences.tsv). The proofs count them
as passing and the agreement counts leave them out. The guide
lists the [differences from PROJ](docs/guide.md#differences-from-proj).

The tests also run PROJ's `gie` files, the IOGP GIGS 5100 and 5200 series and the IOGP
Guidance Note 7-2 examples, and CI compares with `cs2cs` every week.

## Features

- Reads a CRS as PROJ's `createFromUserInput` does: an authority code, a CRS name, an OGC URN, WKT1, WKT2, PROJJSON or a PROJ string
- Writes PROJJSON, WKT1 GDAL, WKT1 ESRI, WKT2 2015 and WKT2 2019 as `projinfo` writes them
- Picks the operation as `proj_create_crs_to_crs` does, per point as `proj_trans` does
- Converts slices in place, on several threads, and four points at a time with SIMD for Transverse Mercator, Lambert Conic Conformal and Mercator
- Converts between geographic, geocentric, projected, vertical, compound and engineering CRSs, heights included
- Runs time-dependent Helmerts, point motion, velocity grids and deformation models at a coordinate epoch
- Has 38 projection methods and PROJ's datum transformations
- Reads NTv2, NTv1, CTable2, GTX and PROJ GeoTIFF grids and PROJ's TIN files, registered at runtime from a path or from bytes
- Identifies a CRS against the registry as `projinfo --identify` does
- Includes EPSG v13.108 metadata: names, datums, areas of use and deprecation
- Checks that a deed or traverse closes, with curves, compass rule, transit rule and least squares adjustment and area, from Esri traverse files
- Adjusts a small survey network by least squares, from grid or ground measurements, with error ellipses and blunder tests, from STAR\*NET files
- Has a CLI and WebAssembly bindings

The [guide](docs/guide.md) covers each of these in detail.

## Credits

- [PROJ](https://github.com/OSGeo/PROJ), MIT ([LICENSES/PROJ-MIT.txt](LICENSES/PROJ-MIT.txt)): the CRS model, the readers and writers, identification, the operation search, the projections, datum transformations, grid readers and TIN interpolation, and the OGC, PROJ and IAU_2015 registry data
- [GDAL](https://github.com/OSGeo/gdal), MIT ([LICENSES/GDAL-MIT.txt](LICENSES/GDAL-MIT.txt)): the CF grid mapping reader and writer from `ogr_srs_cf1.cpp`, and the GeoTIFF geokey reader and writer from `gt_wkt_srs.cpp`, `gt_citation.cpp` and its bundled libgeotiff
- Bojan Savric, © 2014, Apache-2.0 ([LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt)): the Patterson projection, from PROJ's `patterson.cpp`
- [A5](https://github.com/felixpalmer/a5) contributors, Apache-2.0: the tsea, isea, ivea and dsea projections, from PROJ's `polyhedral.cpp`, `snyder.h` and `sphere.h`
- DGGAL, © 2014-2025 Ecere Corporation, BSD-3-Clause ([LICENSES/DGGAL-BSD-3-Clause.txt](LICENSES/DGGAL-BSD-3-Clause.txt)): PROJ's `snyder.h`
- gl-matrix, © 2015-2021 Brandon Jones and Colin MacKenzie IV, MIT ([LICENSES/gl-matrix-MIT.txt](LICENSES/gl-matrix-MIT.txt)): PROJ's `vec3.h`
- libm's port of CORE-MATH's hypot, © 2022 Alexei Sibidanov, MIT ([LICENSES/libm-MIT.txt](LICENSES/libm-MIT.txt)): the wasm32 hypot
- EPSG Dataset v13.108, © IOGP, under the [EPSG terms of use](https://epsg.org/terms-of-use.html): the EPSG CRSs, objects and operations in `data/epsg.bin`, through PROJ's proj.db
- Esri's [projection-engine-db-doc](https://github.com/Esri/projection-engine-db-doc), © 2010-2018 Environmental Systems Research Institute, Inc., Apache-2.0: the ESRI CRSs, objects and operations in `data/epsg.bin` and the names in `data/esri_names.tsv`, through PROJ's proj.db
- IGN France's IGN-F register, IGNF.xml 3.1.0, under Etalab's [Licence Ouverte / Open Licence](https://www.etalab.gouv.fr/licence-ouverte-open-licence), source IGN, last updated 2019-05-24: the IGNF CRSs, objects and operations in `data/epsg.bin`, through PROJ's proj.db
- Archinal et al. 2018, "Report of the IAU Working Group on Cartographic Coordinates and Rotational Elements: 2015", Celestial Mechanics and Dynamical Astronomy, <https://doi.org/10.1007/s10569-017-9805-5>: the source of PROJ's `iau.sql`

## License

AGPL-3.0-or-later, see [LICENSE](LICENSE). projicio-core is `AGPL-3.0-or-later AND Apache-2.0 AND BSD-3-Clause AND MIT`, for the code under Credits.

Copyright (C) 2026 Grok Image Compression Inc.
