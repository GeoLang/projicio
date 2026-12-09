# Projicio

[![CI](https://github.com/GeoLang/projicio/actions/workflows/ci.yml/badge.svg)](https://github.com/GeoLang/projicio/actions)
[![License: MPL-2.0](https://img.shields.io/badge/License-MPL--2.0-blue.svg)](LICENSE)

Pure-Rust coordinate reference system and map projection engine, ported from PROJ 9.9.0.

Transforms coordinates and heights using an embedded registry of 8,004 EPSG
CRSs, including deprecated entries. The registry comes from PROJ 9.9.0.
Transform execution runs in pure Rust.

[Documentation](https://geolang.github.io/projicio/) · [GitHub](https://github.com/GeoLang/projicio) · [crates.io](https://crates.io/crates/projicio-core)

## A port of PROJ

projicio is a Rust port of PROJ 9.9.0: the ISO 19111 CRS model, the WKT, PROJJSON and PROJ
string readers and writers, CRS identification, the operation search of
`proj_create_crs_to_crs` and the projections, datum transformations and grid readers follow
PROJ's C++ code. The proofs in [`tools/proofs`](tools/proofs) compare it with PROJ 9.9.0
over the whole registry, and every one passes at 0.2.1:

| Proof | Compared with | Result |
|---|---|---|
| `projjson` | `projinfo -o PROJJSON` | 7,095 CRSs read and written byte for byte |
| `wkt` | `projinfo` in WKT1 GDAL, WKT1 ESRI, WKT2 2015 and 2019 | 8,004 CRSs, every dialect byte for byte |
| `authority-factory` | `projinfo` on each registry object | 19,285 objects byte for byte |
| `identify` | `projinfo --identify` | 24,414 inputs from 8,004 CRSs, 4,203 bound to WGS 84 |
| `normalize-visualization` | `projinfo --normalize-axis-order` | 11,494 CRSs byte for byte |
| `proj-strings` | `projinfo -o PROJ` | 2,946 operations, 5,417 conversions and 2,453 candidate operations byte for byte |
| `epsg-methods` | `cs2cs` | 5,396 projected CRSs within 1 mm |
| `datum-transformations` | `cct` | 1,494 operations within 1 mm |
| `grid-operations` | `cct` | 339 grid operations, 2,514 points within 1 mm |
| `grid` | `cct` on proj-datumgrid-1.8 | 36 NADCON, NTv1 and NTv2 operations, 360 points within 1 mm |
| `operations-by-code` | `cct` | 1,129 vertical, compound and concatenated operations, 9,604 points within 1 mm |
| `deformation-operations` | `cct` | 458 velocity grid, point motion and deformation model cases, 402 points within 1 mm |
| `stripped-ids` | projicio by EPSG code | 5,416 projected CRSs with every id removed run as by code |
| `registry` | `proj.db` | 8,004 CRSs and 3,120 operations decoded from the embedded registry |
| `wkt1-with-axes` | GDAL `exportToWkt` | 7,988 CRSs byte for byte |
| `cf-grid-mapping` | GDAL's netCDF driver | 5,907 CRSs and 26 grid mappings, outside the refusals it lists |
| `geokeys` | GDAL's GeoTIFF driver | 12,637 CRSs read, 12,556 written |
| `auto-identify` | GDAL `AutoIdentifyEPSG` | 12,108 inputs labelled as GDAL labels them |

Cases where both refuse count as passing. [`tools/proj-agreement`](tools/proj-agreement)
runs `cs2cs` from WGS 84 to every current EPSG CRS and over every current EPSG operation, and
10,397 of 10,397 cases agree within 1 cm or are refused by both, and 10,411 of 10,411 with no
grids installed, outside the cases listed in `known_divergences.tsv`.

Where PROJ 9.9.0 refuses an operation it could run, or runs one wrongly, projicio gives the
right answer, checked against operations PROJ runs correctly. Each case is listed with its
reason in [`deliberate_differences.tsv`](tools/proj-agreement/deliberate_differences.tsv) and
[`known_divergences.tsv`](tools/proj-agreement/known_divergences.tsv).

## Features

- **Authority codes, CRS names, OGC URNs, WKT, PROJJSON and PROJ strings**: `Transform::new("EPSG:4326", "EPSG:3857")`
  reads either side as PROJ's `createFromUserInput` does: an authority code, a CRS name such as
  `"WGS 84"`, an OGC URN or CRS URL, WKT1 or WKT2 (a `.prj` file's content), PROJJSON, or a
  PROJ string, which is legacy input read into the same model and never produced
- **ISO 19111 model ported from PROJ**: geodetic, projected, vertical, compound and
  engineering CRSs with PROJJSON, WKT1 and WKT2 read and write, an authority factory, and
  identification of a geodetic, projected, vertical or compound CRS against the registry as
  `projinfo --identify` does it
- **Operation selection as `proj_create_crs_to_crs` does it**: registry operations, pivots
  and PROJ's sort order between geodetic, projected, vertical and compound CRSs, picked per
  point as `proj_trans` picks them. `convert` answers where `cs2cs` with PROJ's shipped
  proj.ini answers, ballpark answers included, and `with_options` takes `CrsToCrsOptions` for
  PROJ's `ALLOW_BALLPARK=NO` and `ONLY_BEST=YES`
- **Coordinate epochs**: `Transform::at_epoch(from, to, 2025.0)` runs the time-dependent
  Helmert operations between dynamic CRSs such as ITRF2014 and ITRF2008 at that epoch, as
  `cs2cs` does with an epoch column, and `Transform::between_epochs` and
  `CandidateOperations::between_epochs` run point motion between two epochs of one CRS, as
  `cs2cs "EPSG:8254@2010" "EPSG:8254@2020"` does, and other time-dependent operations at the
  source epoch
- **Velocity grids and deformation models**: PROJ's GeoTIFF velocity grids and the New
  Zealand Deformation Model's JSON master files, for every velocity grid, point motion and
  deformation model method PROJ 9.9.0 writes a pipeline for
- **Projections, datum shifts and grids by EPSG method**: 38 projection methods, Helmert
  and other datum transformations, and NTv2, NTv1, CTable2, GTX and PROJ GeoTIFF horizontal,
  geoid and vertical offset grids and PROJ's JSON triangulations (TIN) you register at runtime
- **EPSG metadata**: names, deprecation, datums and areas of use from the
  PROJ 9.9.0 database (EPSG v13.102), embedded in native and WebAssembly builds
- **CLI and WebAssembly bindings**, grid registration included
- **Pure Rust**: no C dependencies and no data files to install

`Transform` converts three coordinates as `proj_trans` does: geographic 2D and 3D, geocentric,
projected, vertical, compound and engineering CRSs. A 2D CRS passes the height through, as
`cs2cs` does with a third input column. The exception is a vertical target, where a 2D
source's z is an ellipsoidal height, as in `cs2cs EPSG:4326 EPSG:5773`.

## Quick Start

Install the CLI from crates.io. The first transform takes a New York
longitude and latitude and prints Web Mercator easting, northing and height.

```bash
cargo install projicio-cli
projicio transform --from EPSG:4326 --to EPSG:3857 -- -74.006 40.7128

# Transform a coordinate, which prints easting, northing and the height
projicio transform --from EPSG:4326 --to EPSG:27700 -- -0.1275 51.50722

# A height in WGS 84 3D to RD New + NAP height, the Dutch compound CRS
projicio transform --from EPSG:4979 --to EPSG:7415 -- 5.387 52.155 50

# Supply a datum shift grid, as NAME=PATH, which prints -100.000384072 35.000052786 0
# to nine decimals, as cs2cs does with only that grid
projicio --grid us_noaa_conus.tif=/usr/share/proj/us_noaa_conus.tif transform --from EPSG:4267 --to EPSG:4269 -- -100 35

# +init=epsg: and +init=IGNF: CRSs read when PROJ_USE_PROJ4_INIT_RULES is unset or YES,
# and raise when it is NO, as with cs2cs
projicio transform --from "+init=epsg:4326" --to "+init=epsg:32632" -- 10 50

# Library usage
cargo add projicio-core
```

```rust
use projicio_core::{Coord3d, Transform};

let t = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
let point = t.convert(Coord3d::new(-74.006, 40.7128, 0.0)).unwrap();
println!("NYC in Web Mercator: {}, {}", point.x, point.y);
```

## Accuracy

Projections follow the published formulas and are tested against IOGP Guidance Note 7-2,
NOAA NGS datasheets and IGN's Lambert-93 constants. The tests run PROJ's own `gie` files and
the IOGP GIGS 5100 and 5200 series, and a parity suite compares transforms with PROJ 9.9.0's
`cs2cs` weekly in CI. The proofs and the agreement scores are under
[A port of PROJ](#a-port-of-proj).

## Documentation

[docs/guide.md](docs/guide.md) covers each part in detail:

- [CRS coverage](docs/guide.md#crs-coverage): which codes and CRS texts `Transform` reads
- [EPSG metadata](docs/guide.md#epsg-metadata): the embedded registry and authority factory
- [Datum shift grids](docs/guide.md#datum-shift-grids): registering grids, in the browser
  too, and OSTN15
- [Accuracy](docs/guide.md#accuracy): parity tests, proj-agreement and PROJ's gie tests
- [Architecture](docs/guide.md#architecture) and [supported CRSs](docs/guide.md#supported-crs)
- [WKT in the ISO 19111 model](docs/guide.md#wkt-in-the-iso-19111-model) and
  [identifying a CRS](docs/guide.md#identifying-a-crs)
- [Datum transforms](docs/guide.md#datum-transforms) and
  [choosing an operation between two CRSs](docs/guide.md#choosing-an-operation-between-two-crss)

The API reference is at [geolang.github.io/projicio/api](https://geolang.github.io/projicio/api/).

## Credits

The CRS model, the WKT, PROJJSON and PROJ string readers, CRS identification, the
projections behind `from_epsg_method`, the datum transformations behind
`transformation_from_epsg_method`, the operation search behind `CandidateOperations` and the
horizontal and vertical grid readers and the TIN interpolation behind `horizontal_shift_grid` are
ported from [PROJ](https://github.com/OSGeo/PROJ),
used under its MIT license, kept in [LICENSES/PROJ-MIT.txt](LICENSES/PROJ-MIT.txt). The CF
grid mapping reader and writer are ported from [GDAL](https://github.com/OSGeo/gdal)'s
`ogr_srs_cf1.cpp`, and the GeoTIFF geokey reader and writer from its `gt_wkt_srs.cpp`,
`gt_citation.cpp` and bundled libgeotiff, used under its MIT license, kept in
[LICENSES/GDAL-MIT.txt](LICENSES/GDAL-MIT.txt). The Patterson projection is ported from PROJ's
`patterson.cpp`, copyright 2014 Bojan Savric, used under the Apache License 2.0, kept in
[LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt). The tsea, isea, ivea and dsea
projections are ported from PROJ's `polyhedral.cpp`, `snyder.h` and `sphere.h`, derived from
[A5](https://github.com/felixpalmer/a5), copyright A5 contributors, used under the Apache
License 2.0. `snyder.h` is also derived from DGGAL, copyright 2014-2025 Ecere Corporation, used
under the BSD 3-Clause License, kept in
[LICENSES/DGGAL-BSD-3-Clause.txt](LICENSES/DGGAL-BSD-3-Clause.txt), and PROJ's `vec3.h` from
gl-matrix, copyright 2015-2021 Brandon Jones and Colin MacKenzie IV, used under its MIT
license, kept in [LICENSES/gl-matrix-MIT.txt](LICENSES/gl-matrix-MIT.txt).
The wasm32 hypot is adapted from libm's port of CORE-MATH's hypot, copyright 2022 Alexei
Sibidanov, used under its MIT license, kept in [LICENSES/libm-MIT.txt](LICENSES/libm-MIT.txt).

The EPSG CRSs, the objects they reference and the EPSG operations in `data/epsg.bin` contain
data from the EPSG Dataset v13.102, © IOGP, through PROJ 9.9.0's proj.db, used under the
[EPSG terms of use](https://epsg.org/terms-of-use.html).

The ESRI names in `data/esri_names.tsv`, and the ESRI CRSs, the objects they reference and the
ESRI operations in `data/epsg.bin`, come from Esri's
[projection-engine-db-doc](https://github.com/Esri/projection-engine-db-doc) through PROJ's
proj.db, copyright 2010-2018 Environmental Systems Research Institute, Inc., used under the
Apache License 2.0, kept in [LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt).

The IGNF CRSs, the objects they reference and the IGNF operations in `data/epsg.bin` come
from IGN France's IGN-F register, IGNF.xml version 3.1.0 of 2019-05-24, through PROJ's
proj.db. Source: IGN, last updated 2019-05-24, used under the
[Licence Ouverte / Open Licence](https://www.etalab.gouv.fr/licence-ouverte-open-licence) of
Etalab.

The IAU_2015 CRSs and the objects they reference in `data/epsg.bin` come from PROJ's
`iau.sql`, used under PROJ's MIT license, kept in [LICENSES/PROJ-MIT.txt](LICENSES/PROJ-MIT.txt),
which is built from Archinal et al. 2018, "Report of the IAU Working Group on Cartographic
Coordinates and Rotational Elements: 2015", Celestial Mechanics and Dynamical Astronomy
(2018), <https://doi.org/10.1007/s10569-017-9805-5>. The OGC CRSs and PROJ's own CRSs,
coordinate systems and operations in `data/epsg.bin` come from PROJ's SQL files under the same
MIT license.

## License

MPL-2.0, see [LICENSE](LICENSE). projicio-core is `MPL-2.0 AND Apache-2.0 AND BSD-3-Clause AND MIT`, since it includes the Apache-2.0, BSD-3-Clause and MIT code named under Credits.

Copyright (C) 2026 Grok Image Compression Inc.
