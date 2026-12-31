# Projicio in detail

How projicio resolves CRSs, what it embeds, how datum shifts and grids work, how it is measured against PROJ, and the ISO 19111 model ported from PROJ. The [README](../README.md) has the overview and quick start.

## CRS Coverage

`Transform::new(from, to)` reads each side into the ISO 19111 model and builds the
candidate operations using the port of PROJ 9.9.1's `proj_create_crs_to_crs`, see
[choosing an operation](#choosing-an-operation-between-two-crss). Each side is read by
`Crs::from_user_input`, the port of PROJ's `createFromUserInput`, and is one of:

- an authority code, `"EPSG:27700"`, `"ESRI:102100"` or `"IGNF:LAMB93"`, built from the
  embedded registry, which holds 8,004 EPSG CRSs, including deprecated entries. Two codes,
  `"EPSG:4326+3855"` or `"ESRI:103668+EPSG:5703"`, make a compound CRS. A bare `"27700"`
  raises, as in PROJ
- WKT1 (GDAL or ESRI) or WKT2, such as the content of a `.prj` file
- PROJJSON
- a PROJ string, legacy input read as PROJ's `PROJStringParser` reads it
- an OGC URN, `"urn:ogc:def:crs:EPSG::4326"`, the combined URN of a compound CRS,
  `"urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::5773"`, or that of a derived CRS, with `cs:` and
  `coordinateOperation:` parts
- an OGC CRS URL, `"http://www.opengis.net/def/crs/EPSG/0/4326"`, or a `crs-compound` one
- a WMS AUTO code, `"AUTO:42001,-117,33"`
- a CRS name from the registry, `"WGS 84"` or `"NAD83 / UTM zone 15N"`, matched
  approximately as PROJ matches it, or two names joined by `" + "` for a compound CRS. A
  name that matches several CRSs, or names an ellipsoid, datum or operation, raises

`convert(Coord3d { x, y, z })` converts three coordinates as `proj_trans` does.
`convert_batch` converts a slice into a new vector and `convert_in_place` converts a slice in
place. `convert_in_place_on_threads` splits the slice into one part per thread. It is not
compiled for `wasm32-unknown-unknown`, which has no threads. Each stops at the first point that fails, where
`proj_trans_generic` writes `HUGE_VAL` and goes on, and the threaded one returns the error of
the earliest part that fails.

`convert_columns(x, y, z)` converts separate x, y and optional z slices in place, as Arrow and
GeoArrow buffers hold them. Its results match `convert_in_place` bit for bit. Without a z slice
the height is 0, as `cs2cs` reads a line of two values. Slices of different lengths raise
`Error::ColumnLengthMismatch`. The wasm build exports it as `transform_columns(from, to, x, y)`,
which converts two `Float64Array`s in place.

The batch methods convert four points at a time with SIMD instructions where the operation is a
single exact Transverse Mercator, Lambert Conic Conformal or Mercator conversion, in either
direction, such as WGS 84 to a UTM zone. The CPU's best
instruction set, AVX2 on most x86-64 machines, is picked at run time. The result is within 10 nm
of `convert`'s, and a point the SIMD path cannot convert goes through `convert`, which raises its
error. Other operations run one point at a time. `CrsToCrsOptions { simd_batches: false, .. }`
turns the SIMD path off, so that every batch matches `convert` bit for bit.

Each method swaps the first two axes of a CRS whose first axis points
north, such as EPSG:4326, EPSG:4979 or the engineering CRS EPSG:5801, to longitude before
latitude or easting before northing, as PROJ's `proj_normalize_for_visualization` does, and never moves the height.
Other axis orders are kept, so Krovak (EPSG:5513) stays southing and westing and a
south-oriented Transverse Mercator stays westing and southing. Coordinates are in the CRS's
own units. A 2D CRS's z is a height that passes through a datum shift, as `cs2cs` passes its
third input column. To a vertical target, a 2D source's z is an ellipsoidal height, as in
`cs2cs EPSG:4326 EPSG:5773`. A geocentric CRS takes and returns X, Y and Z.

x and y of a vertical source or target, or of a compound CRS whose first component is
vertical, are in the order of the CRS at the other end, as PROJ's `normalizeForVisualization`
swaps them, so EPSG:4979 to EPSG:5773 takes and returns longitude first. A grid between two
vertical CRSs takes longitude and latitude in degrees.

`convert` answers where `cs2cs` answers, ballpark answers included, and
`Transform::at_epoch(from, to, epoch)` runs time-dependent operations at that epoch, and
`Transform::between_epochs(from, source_epoch, to, target_epoch)` runs between two coordinate
epochs as `cs2cs "EPSG:a@epoch" "EPSG:b@epoch"` does. `Transform::new` and `with_options` read
`EPSG:a@epoch` as `cs2cs` does. With an epoch on one CRS, time-dependent operations run at that
epoch, as with `at_epoch`, and with epochs on both they run as `between_epochs`. A static CRS
with an epoch raises, and so does `at_epoch` given a CRS with an epoch. `Crs::from_user_input`
raises for `EPSG:a@epoch`, since a `Crs` has no epoch, and `CoordinateMetadata::from_user_input`
returns the CRS with its epoch.
`Transform::with_options(from, to, options)` takes the `CrsToCrsOptions` described under
operation selection.

```rust
use projicio_core::{Coord3d, Transform};

let t = Transform::new("EPSG:4277", "EPSG:27700").unwrap();
let point = t.convert(Coord3d::new(0.5, 50.5, 0.0)).unwrap();
```

### Jacobian of a transform

`jacobian(point)` returns a `Jacobian` of the nine derivatives of the output x, y and z by the
input x, y and z, where `x_per_y` is the derivative of the output x by the input y. They cover
the whole operation, datum shifts, grid shifts and unit and axis changes included, and are in
the units and axis order `convert` takes and returns, so EPSG:4326 to EPSG:3857 gives metres per
degree. PROJ's `proj_factors` covers a projection step alone.

Each derivative is a central difference of two `convert` results, both through the operation
chosen for the point itself, so a stencil that crosses into another operation's area of use
stays on that operation. The step is 1e-5 radian on an angular axis, the step of `proj_factors`,
and 63.78 m, that angle on the WGS 84 equator, on a linear axis, both converted to the axis's
unit. The z of a 2D CRS steps 63.78 m. A stencil point that does not convert, such as one past a
pole, raises `Error::JacobianStencilPointFailed` with that point, where `proj_factors` moves a
point near a pole away from it. Where the output wraps at the antimeridian, a stencil across it
includes the jump, and a stencil across the edge of a grid cell mixes the slopes of the two cells.

`projicio transform --jacobian` prints the three rows after each converted point, and the wasm
build exports `transform_jacobians(from, to, coordinates)`, which returns nine values per x,y
pair, row by row.

The wasm build exports `metres_per_projected_unit(crs)` for coordinates in another unit than the
CRS. It returns `undefined` for a CRS that is not projected.

### Approximation grid for raster warping

`approximation_grid(bounds, maximum_error)` builds an `ApproximationGrid` over a `Bounds` box in
the source CRS, in the axis order `convert` takes. The grid stores the target x and y at the
corners of its cells and interpolates between them bilinearly. Its `convert(point)` and
`convert_columns(x, y)` raise `Error::PointOutsideApproximationGrid` for a point outside the box.
The grid is 2D: it is built at height 0 and passes z through unchanged. Building raises
`Error::ApproximationGridHeightChanged` where `convert` changes a height of 0 by more than
`maximum_error`.

The box starts as 8 by 8 cells. A cell is split in half, along x or y, where one of these
checks fails:

- `convert` at the centre and the four edge midpoints is within `maximum_error` of the
  interpolated value
- the curvature estimate along each axis is within half of `maximum_error`. Linear
  interpolation over a width w errs by up to w² / 8 times the second derivative, and the change
  of the `jacobian` columns between two corners, divided by w, estimates that derivative
- the nine points convert, to finite values, through the same operation
- the `jacobian` at each corner has no stencil point that fails

A cell is split at most 16 times along each axis. A cell at that size that still fails raises
`Error::ApproximationGridCellFailed` with the cell and the failed checks, so a box that crosses
a pole, the antimeridian wrap of a geographic target or the edge of an operation's area of use
raises instead of interpolating across it.

The error is checked at sample points and estimated from the Jacobians. It is not a bound: a
feature narrower than a cell, such as a strip of another operation's area of use that falls
between the sample points, is not seen. GDAL's approximate transformer checks the midpoint of
each scanline span against its end points. Over EPSG:4326 to EPSG:3857 from 5°E 45°N to 10°E
50°N, a maximum error of 0.01 m gives 16384 cells. Over EPSG:32632 from 400000
5000000 to 500000 5100000, 1e-7° gives 13224 cells.

`cargo bench -p projicio-core --bench approximation_grid` times the grid against `convert` and
`convert_in_place`. In ns per point, for 1,000,000 points in raster order on one Cortex-X925 core:

| Transform | Maximum error | Cells | Build | Grid `convert` | `convert` | `convert_in_place` |
|---|---|---|---|---|---|---|
| EPSG:4326 to 3857 | 0.01 m | 16384 | 48 ms | 34.3 | 65.5 | 15.4 |
| EPSG:4326 to 3857 | 1 m | 2048 | 5.0 ms | 24.1 | 65.5 | 15.4 |
| EPSG:4326 to 32632 | 0.01 m | 228688 | 863 ms | 52.0 | 95.1 | 26.5 |
| EPSG:4326 to 32632 | 1 m | 3072 | 9.8 ms | 24.9 | 95.1 | 26.5 |
| EPSG:3857 to 32632 | 0.01 m | 262144 | 1.15 s | 56.0 | 140.8 | 134.8 |
| EPSG:3857 to 32632 | 1 m | 4096 | 13.8 ms | 26.7 | 140.8 | 134.8 |
| EPSG:32632 to 4326 | 1e-7° | 13224 | 43 ms | 31.8 | 95.8 | 33.2 |
| EPSG:32632 to 4326 | 1e-5° | 256 | 0.68 ms | 16.7 | 95.8 | 33.2 |
| EPSG:4289 to 4326 | 1e-7° | 64 | 0.15 ms | 11.9 | 124.9 | 125.2 |
| EPSG:4289 to 4326 | 1e-5° | 64 | 0.15 ms | 12.4 | 124.9 | 125.2 |
| EPSG:4267 to 4269 | 1e-7° | 956 | 1.9 ms | 20.0 | 121.6 | 66.3 |
| EPSG:4267 to 4269 | 1e-5° | 64 | 0.09 ms | 12.1 | 121.6 | 66.3 |

`projicio approximate --from A --to B --min-x .. --min-y .. --max-x .. --max-y ..
--maximum-error E` reads points from stdin as `transform` does, prints the interpolated points
and prints the number of cells to stderr. The wasm build exports the class `ApproximationGrid`,
built with `new ApproximationGrid(from, to, min_x, min_y, max_x, max_y, maximum_error)`, whose
`convert_coordinates(coordinates)` converts a `Float64Array` of x,y pairs.

### Transforming a box

`transform_bounds(Bounds { min_x, min_y, max_x, max_y }, densify_points)` returns the box in
the target CRS that holds every converted point of the source box, as PROJ's
`proj_trans_bounds` does. Both boxes are in the axis order `convert` takes. Each edge is
sampled at `densify_points` points between its corners, and `RECOMMENDED_DENSIFY_POINTS` is
the 21 PROJ recommends. Points that fail to convert are skipped. Where three neighbouring
samples on an edge bracket a maximum or minimum of an output coordinate, a golden-section
search along the edge finds it, and the box grows to hold it. So the box is never smaller than
PROJ's for the same count. From EPSG:4326 to a Lambert azimuthal equal-area projection
centred on 100 W, the box from 120 W to 80 W and 40 N to 64 N reaches -555797.97 m south at any
count. PROJ gives -350356.81 m with no added points and -555777.79 m with 100.

To a geographic target the count must be at least 2. A box holding a pole gives longitudes
from -180 to 180 and a latitude limit of 90 or -90. Where the converted longitudes cross the
antimeridian, `min_x` is greater than `max_x` and the box runs east from `min_x` to `max_x`. A
geographic source box may cross it the same way. A no-op operation returns the box unchanged,
and a box with no point on its edges that converts raises.

`transform_bounds_3d(Bounds3d { .. }, densify_points)` is `proj_trans_bounds_3D`. It samples
the edges at the lowest and highest height, and from a geocentric source the four vertical
edges as well.

`projicio bounds --from EPSG:4326 --to EPSG:32661 -180 60 180 90` prints min x, min y, max x
and max y, and `--densify` sets the count.

### Saved transforms

`Transform::to_saved()` writes a transform as JSON text, and `Transform::from_saved(text)` builds
a transform that converts as the original does, bit for bit, in `convert` and `convert_in_place`,
SIMD batches included, and whose `convert_columns` and `jacobian` run the same compiled
operations. The text holds the source and target
CRS, every candidate operation, the `CrsToCrsOptions`, whether an operation is chosen per point
by area of use, the SIMD setting, and the proj.db `grid_alternatives` rows of the grids the
operations read. Each object is written with all its fields, and each number as Rust's shortest
form that reads back to the same bits. Loading compiles the operations and computes their areas
of use again, and searches for nothing. The JSON has PROJJSON's type names and nesting, but it is
not PROJJSON: it holds fields PROJJSON has no place for, and `Crs::from_projjson` does not read
it. It has `"version": 2`, and loading raises for any other version and for any missing field.

A CRS, datum or other object that repeats is written once, in the `shared` array, and
`{"shared": n}` stands for entry n wherever it is used, inside later entries too. EPSG:4326 to
EPSG:32618 is 8.9 KB, 1.8 KB after gzip -9, and EPSG:4267 to EPSG:4269 with the conus grid
registered is 8.4 KB, 2.6 KB after gzip.

Grids are not in the text, and are registered at run time as for any transform. Which grid
operations a saved transform holds depends on the grids registered when it was saved. Loading
raises `Error::OperationNotExecutable`, naming the operation, where a grid that was registered
then is missing now. A grid can be registered under any name its `grid_alternatives` row gives.
Loading raises where a saved `grid_alternatives` row differs from the registry's row of the same
name, or, without the registry, from the row an earlier saved transform loaded.

`projicio save-transform --from A --to B` prints the text, with `--grid` registering grids first,
and `projicio transform --saved FILE` runs it on the points given or read from stdin.

Loading raises `Error::InvalidSavedTransform` where the text with every `{"shared": n}` written out
is longer than 1000 times the text or longer than 1 GB, or where objects are nested more than 64
deep. Of 64,761 transforms between EPSG CRSs, saved with every grid they name registered, the
largest is EPSG:6649 to EPSG:5498: 1.8 MB of text, 371 MB written out, 204 times as long. Loading
it takes 4.8 GB of memory. The deepest nests 19 deep.

### Builds without the registry

The `registry` feature of projicio-core, on by default, embeds the EPSG registry, `data/epsg.bin`
and the two name tables beside it, and compiles the code that reads it. With `--no-default-features`
projicio-core offers `Transform::from_saved`, conversion with the loaded transform (`convert`,
`convert_in_place`, `convert_in_place_on_threads`, `convert_columns`, `jacobian` and
`approximation_grid`), grid registration and `ProjPipeline::new`. It has no constructor of a
transform from two CRSs, no `authority_factory`, `epsg` or `registry` module, no identification,
no operation search, no `explain`, no `transform_bounds`, no `missing_grids` and no
`epsg_grid_operation`.

WKT, PROJJSON and PROJ string reading and writing stay, since `ProjPipeline` reads PROJ strings
through code they share. Their registry lookups find nothing, as PROJ's do without proj.db:
`+init=epsg:` and operation URNs raise `Error::NoSuchAuthorityCode`, datums compare by name
without aliases, a radius far from the Earth's gets the body "Non-Earth body", and a deformation
model counts a CRS it names by code as geographic.

projicio-wasm passes its own `registry` feature, also on by default, to projicio-core. Built
without it, the module exports `register_grid`, `registered_grids` and the class
`SavedTransform`, whose `convert_coordinates(xy)` converts a `Float64Array` of x,y pairs and
`convert_columns(x, y)` converts two columns in place. Built for `wasm32-unknown-unknown` in
release, `projicio_wasm.wasm` is 12.3 MB, 3.0 MB after gzip -9, and 3.7 MB, 1.1 MB after gzip,
without the registry.

```js
import init, { register_grid, SavedTransform } from "projicio-wasm";

await init();
const saved = await fetch("/transforms/epsg_4326_to_32618.json").then((r) => r.text());
const transform = new SavedTransform(saved);
transform.convert_coordinates(new Float64Array([-74.006, 40.7128]));
```

### PROJ strings

A PROJ string reads into the same model and is never produced. `+proj=longlat` makes a
geographic CRS, `+proj=geocent` a geocentric one, `+proj=ob_tran +o_proj=longlat` a
DerivedGeographicCRS, `+proj=topocentric` a projected CRS on a geocentric one, and any projection
of PROJ a projected CRS, with `+proj=utm`, `etmerc` and `somerc` as PROJ reads them. With `+geoc`,
`+proj=longlat` makes a spherical planetocentric CRS and a projection a projected CRS on one. A
projection with no EPSG method takes the method name `projinfo` writes, such as "Robinson" for
`robin`, "PROJ airy" for `airy`, "Stereographic" for `+proj=stere` with `+lat_0` off a pole,
"Hotine Oblique Mercator Two Point Natural Origin" for `+proj=omerc` with `+lat_1`, `+lon_1`,
`+lat_2` and `+lon_2`, "Orthographic (Spherical)" for `+proj=ortho +f=0` and "PROJ omerc no_rot"
for `+proj=omerc +no_rot`, and operations through it run PROJ's projection. `+datum=WGS84`, `NAD83` and `NAD27` are the EPSG
datums, the other `+datum` names those of PROJ's table, `+ellps` PROJ's ellipsoids, and
`+a`, `+b`, `+rf`, `+f`, `+e`, `+es` and `+R` an ellipsoid of those values. `+towgs84` makes a
BoundCRS to WGS 84 with three geocentric translations or a seven parameter position vector
Helmert, and `+nadgrids` a BoundCRS with an NTv2 transformation over the listed grids, a
leading `@` marking a grid that may be missing and `null` a zero shift. `+geoidgrids` makes a
compound CRS with a vertical CRS bound by the grid to EPSG:4979, or to the horizontal CRS in 3D with
`+geoid_crs=horizontal_crs`, and `+vunits` is the unit of its heights. `+pm`, `+units`,
`+to_meter`, `+axis` and `+vunits` read as PROJ reads them.

A geographic, geocentric or projected CRS keeps a parameter PROJ reads but the CRS does not
consume, such as `+lon_0` on `longlat`, `+algo` on `tmerc`, `+over` or `+k` on `utm`, as PROJ's PROJ
string extension: the remarks hold "PROJ CRS string: " and the string, which WKT2 and PROJJSON
write as remarks and WKT1 as `EXTENSION["PROJ4",...]`. Operations through
such a CRS run the string in place of the conversion, as PROJ does. A parameter PROJ never reads,
such as `+lat_ts` on `utm`, is dropped as PROJ drops it.

Refused, naming what is refused: pipelines, `+inv`, `+geoidgrids` with a
geocentric, topocentric or spherical planetocentric CRS, a `+proj=` name PROJ has no
projection for, `+proj=topocentric` without one whole origin, and `+proj=merc +R_C` on an ellipsoid
with a `+lat_ts` other than 0 or a `+k` other than 1. `+init=<file>:<section>` reads the section of
PROJ's init file of that name, such as `nad27:3101`. `+init=epsg:<code>` and `+init=IGNF:<code>` are
refused as `proj_create` refuses them, unless `CrsToCrsOptions::proj4_init_rules` is true, which the
CLI sets unless `PROJ_USE_PROJ4_INIT_RULES` is off, as `cs2cs` does.
`|lat_0|` over 90 degrees and a `+k` that is not positive are refused with
`PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE`, as `init.cpp` refuses them when `projinfo` builds the
PJ. `+type=crs` is not required. A radius or semi-major axis more than 0.7 % from the Earth's
mean radius takes the celestial body proj.db gives that radius, and the prime meridian
`Reference meridian` where `+pm` is absent, as `projinfo` reads it. A seven-value `+towgs84` that equals an
EPSG Coordinate Frame transformation has its rotation signs reversed, as in `projinfo`.

## Traverses

`projicio traverse` reads an
[Esri traverse file](https://pro.arcgis.com/en/pro-app/3.5/help/editing/traverse-file-format.htm)
and checks that it closes on its EP point. This is the deed on page 21 of the BLM's
[Specifications for Descriptions of Land](https://www.az.blm.gov/surveys/Library/2017%20Specs%20for%20Desc%20of%20Land.pdf),
which prints 17.64 acres:

```console
$ cat deed.txt
DT QB
DU DMS
SP 1000 2000
EP 1000 2000
DD S0-16-0W 450.78
DD S89-54-41W 1325.26
DD N0-12-0E 823.02
DD S78-48-0E 462.00
TC R 419.43 D 42-57-0 R
DD S35-51-0E 327.16
DD N70-20-2E 447.26

$ projicio traverse deed.txt --unit us-survey-foot
point 1 1000.0000 2000.0000
...
misclosure -0.0023 -0.0028, length 0.0036, direction S 38°43'57" W
closure ratio 1:1143525
perimeter 4149.8927
area 768480.42 square units, 17.6419 acres, 71394.45 square metres
```

`--unit` is required, since the file does not name one: `metre`, `foot`, `us-survey-foot`,
`chain`, `rod` or `vara=<metres>`. `--adjust compass` or `--adjust transit` spreads the
misclosure over the courses. `--adjust least-squares` weights each course by
`--distance-error`, with `--distance-ppm`, in the unit of the file, and `--direction-error` in
seconds. A curve is adjusted by its chord and keeps its radius. A file with an `AD` line raises,
because Esri does not document which line its angle is turned from.

A boundary that crosses itself or runs back along itself has no area. The area line names the
first two sides that do, such as `area none, course 2 and course 6 cross or overlap`. Curves are
compared as arcs, and the closing gap is the last side. A gap of at most one part in 5000 of the
perimeter is not a side: the last course is taken to end at the start.

A curve with more than two elements is checked: a radius, central angle and arc that disagree by
more than their last written digits raise with the written and the computed value. A radius with
only a chord gives the curve under 180 degrees.

### In the browser

projicio-wasm's `compute_traverse` takes and returns JSON. Directions, distances and curve elements
are strings, as the deed has them. `start` is an easting and northing in the CRS, which must be
projected, and the traverse closes on it.

```js
const settings = {
  crs: "EPSG:26850",
  unit: "us-survey-foot",
  azimuthsFrom: "north", // or "south"
  packedAngles: false, // true reads 45.3040 as 45 degrees 30 minutes 40 seconds
  rotation: "0°30'16\"", // turns every bearing to the right, left out for none
  // left out when the distances are grid distances
  groundDistances: { type: "heights", aboveGeoid: 865, geoid: -100, unit: "us-survey-foot" },
  // or { type: "projectFactor", factor: 0.99995 }
};
const input = {
  settings,
  start: [2624666, 656166],
  adjustment: "compass", // or "transit", left out for none
  // or { leastSquares: { distance: { constant: 0.02, partsPerMillion: 5 }, directionSeconds: 10 } }
  courses: [
    { type: "line", direction: "S 0°16'00\" W", distance: "450.78" },
    { type: "tangentCurve", turn: "right", elements: { radius: "419.43", centralAngle: "42-57-00" } },
    { type: "curve", turn: "left", chordDirection: "N 45 E", elements: { arc: "51.26", chord: "45" } },
  ],
};
const { points, drawnLine, courses, misclosure, closureRatio, perimeter, closes, area } =
  JSON.parse(compute_traverse(JSON.stringify(input)));
```

`elements` has two or more of `radius`, `centralAngle`, `arc`, `chord`, `tangent` and
`degreeOfCurve`, such as `{ definition: "arc", angle: "3°30'" }`, which needs a unit of feet.

`points` and `drawnLine`, where a curve has a point every half degree, are on the grid in the CRS's
units. The misclosure, perimeter and area are the deed's, in `unit`, so ground distances leave them
as they are. `area` is `{ squareUnits, acres, squareMetres }`, or `{ noAreaBecause }` when the
boundary crosses itself. `closes` is whether the gap is at most one part in 5000.

Each of `courses` has ArcGIS's COGO fields: `direction` in degrees, the chord's for a curve, then
`distance`, or `radius` and `arcLength`, in the CRS's units. A negative radius curves left. `scale`
is the factor from ground to grid, and `drawnEnd` is the index in `drawnLine` where the course ends.

`courses_from_cogo_fields({ crs, unit, lines })` returns the courses of such lines, and
`courses_between_points({ crs, unit, points })` those of a drawn parcel, in whole seconds and
hundredths. `intersect_loci({ settings, first, second })` returns no, one or two points, each of
`first` and `second` being `{ type: "line", through, direction }` or
`{ type: "circle", center, radius }`. All three take and return JSON.

### Ground distances

`ProjectedGrid::new(transform)` takes the transform from a projected CRS to its geographic CRS.
`line_factors(from, to, heights)` returns the grid scale, the elevation factor and the convergence.
The grid scale is the mean of both ends, with the middle in Simpson's rule on a line over 5 km. The
elevation factor is R / (R + H + N), R being the Gaussian mean radius, H the height above the geoid
and N the geoid height. The caller supplies N. A CRS that is not conformal raises.

`arc_to_chord_radians(from, to)` returns the arc-to-chord correction t - T at `from`, with the sign
of [NOAA Manual NOS NGS 5](https://geodesy.noaa.gov/library/pdfs/NOAA_Manual_NOS_NGS_0005.pdf):

    grid azimuth = geodetic azimuth - convergence + (t - T)

It is 0 along the central meridian of a transverse Mercator grid and -30 seconds on a line 50 km
north from 45° N, 3° east of it.

### Legal descriptions

`write_legal_description(courses, unit)` rounds the courses to whole seconds and hundredths, and the
closure it states is that of the rounded courses. `write_description` is the same in projicio-wasm,
for the input of `compute_traverse`.

`read_legal_description(text, unit)` splits an English description at each "thence", at a semicolon
with a bearing after it, and at the numbers of a list of "following courses". Every part of the text
comes back in order, with how it was read:

| Reading | Part |
|---|---|
| `Introduction` | before the first "thence" |
| `TieCourse` | from a point of commencement to the point of beginning, not on the boundary |
| `ListHeading` | before the numbered courses |
| `Course` | one bearing and one distance, or a curve with two elements |
| `Unread` | anything else after a "thence", with the reason |
| `Remark` | a paragraph after the last course |

A clause with two bearings, two distances, a fraction, another unit than the deed's or a bearing
that is not a chord's in a curve is `Unread`. A curve takes the turn and the radius it does not
state from the line before it, as in "to the beginning of a curve to the left". It takes them from
a curve before it only when it continues that curve, as in "along said curve" or "continuing along
the curve". A new curve without them is `Unread`. A curve is tangent unless it has a chord bearing.
`read_description({ text, unit })` in projicio-wasm returns the same as JSON.

## Survey networks

`projicio adjust` adjusts a network by least squares from a
[STAR\*NET data file](https://helpdesk.microsurvey.com/article/1120/35). This is example 16.1 of
Ghilani's *Adjustment Computations*, where the measurements disagree by more than their standard
errors allow, with the values GNU Gama stores for it:

```console
$ cat traverse.dat
C Q  800   1000   ! !
C R 1000   1000   ! !
C S 1186.5 1223   ! !
C T 1186.5 1400   ! !
C U 1100   1173.2
D R-U   200 0.05
D U-S   100 0.08
A R-Q-U 240-00-00
A U-R-S 150-00-00
A S-U-T 240-01-00

$ projicio adjust traverse.dat --unit metre --dimensions 2 --measurements grid --angle-error 30
degrees of freedom 3, iterations 3
sigma zero 1.8187, above the 95% interval 0.268 to 1.765
coordinate errors are scaled by sigma zero, 1.8187
station Q 1000.0000 800.0000, standard errors fixed fixed
...
station U 1173.0886 1099.9872, standard errors 0.0419 0.0526, ellipse 0.0657 by 0.0145 at 37.9°, 95% 0.2873 by 0.0634
line 6 distance R-U 200.0000, residual -0.1072, standard error 0.0500, redundancy 0.548, standardized 2.90
line 7 distance U-S 100.0000, residual -0.1221, standard error 0.0800, redundancy 0.800, standardized 1.71
line 8 angle R-Q-U 240°00'00", residual -48.67", standard error 30.00", redundancy 0.717, standardized 1.92
line 9 angle U-R-S 150°00'00", residual -17.16", standard error 30.00", redundancy 0.348, standardized 0.97
line 10 angle S-U-T 240°01'00", residual 5.83", standard error 30.00", redundancy 0.588, standardized 0.25
```

`--unit` is the length unit of the project and `--dimensions` is 2 or 3. Neither is in the file, nor
are STAR\*NET's default standard errors, which `--angle-error`, `--direction-error`,
`--azimuth-error`, `--zenith-error`, `--distance-error` with `--distance-ppm`, `--levelling-error`,
`--instrument-centring` and `--target-centring` set. A line that needs a default one raises when it
is not set. `--json` prints JSON.

**What is read.** `C`, `E`, `A`, `D`, `B`, `M`, `BM`, `L`, `DB`, `DN`, `DE`, `TB`, `T`, `TE` and `SS`
lines, the weight codes `!`, `*` and `&`, and the options `.UNITS`, `.ORDER`, `.2D`, `.3D` and
`.LWEIGHT`. Any other line raises with its number. Angles are in degrees, minutes and seconds or
packed as `DDD.MMSS`, unless `.UNITS GONS` is given. Coordinates are northing then easting, unless
`.ORDER EN` is given. In a 3D line the slope distance and zenith angle become a horizontal distance
at the mean height of its ends and a height difference, corrected for the curvature of the earth and
refraction.

**Approximate coordinates.** Each station with an angle, distance or azimuth needs a `C` line with
approximate coordinates. They are not computed from the measurements. Heights need none.

**Grid or ground.** `--measurements grid` takes distances and angles that are on the grid already.
`--measurements ground` takes them as measured and reduces them at each iteration:

```console
$ projicio adjust network.dat --unit metre --dimensions 2 --angle-error 1 --measurements ground \
    --crs EPSG:26915 --height 1000 --geoid-height -30 --azimuths-from geodetic
```

- A horizontal distance is multiplied by the grid scale and the elevation factor of its line, as in
  [Ground distances](#ground-distances). A direction gets its arc-to-chord correction, and an angle
  the difference between those of its two sights.
- `--crs` is the projected CRS of the coordinates, which must be in `--unit`.
- `--height` is one height above the geoid for all lines. Without it, each line has the mean of its
  stations' heights, from the file or the levelling. A line with no height raises with its station.
- `--geoid-height` is the height of the geoid above the ellipsoid. It is 0 when the other heights
  are above the ellipsoid. Both heights are in `--unit`.
- `--azimuths-from` is `grid` or `geodetic`, and a file with a bearing or azimuth raises without it.
  A geodetic azimuth is reduced by the convergence and the arc-to-chord correction, and a grid one is
  not changed. An angle a traverse turns from a grid bearing gets no correction, since the bearing
  has no station at its far end.

The report has the grid correction of each measurement. Sideshots are reduced too. The deflection
of the vertical is not corrected.

**The datum.** A network where nothing fixes the position, orientation, scale or height raises and
names what is missing and for which stations. `--free` adjusts it with inner constraints, which keep
the centre and orientation of the approximate coordinates, when its stations are one connected
network. A station with too few measurements raises with its name. A network over 3000 unknowns
raises too.

**The tests.** Sigma zero is compared with its two-sided 95% chi-squared interval. A measurement
whose residual is over 3.29 of the residual's standard deviations is marked `SUSPECT`. One blunder
often makes several measurements suspect, so the report ends with the largest. A measurement with no
redundancy is `unchecked`, since no test can find an error in it.

**The errors.** Standard errors and ellipses are from the standard errors given, and are scaled by
sigma zero when it is above its interval. The report says which. The 95% ellipse is from the
chi-squared distribution in the first case and from the F distribution in the second.

`adjustNetwork` in projicio-wasm takes and returns JSON:

```js
const input = {
  starNetFile: text,
  unit: "metre",
  dimensions: 2, // or 3
  free: false,
  measurements: { type: "grid" },
  // or, with height left out to use the heights of the stations and azimuthsFrom when there are none
  // { type: "ground", crs: "EPSG:26915", height: 1000, geoidHeight: -30, azimuthsFrom: "geodetic" }
  // each is left out when the file has its own standard errors
  defaultErrors: {
    angleSeconds: 5,
    directionSeconds: 5,
    azimuthSeconds: 5,
    zenithSeconds: 10,
    distance: { constant: 0.003, partsPerMillion: 2 },
    levelling: 0.002, // per root kilometre, or per root mile when the unit is a foot
    centring: { instrument: 0.0015, target: 0.0015 },
  },
};
const { globalTest, errorScale, stations, observations, sideshots } =
  JSON.parse(adjustNetwork(JSON.stringify(input)));
```

Each of `stations` has `easting`, `northing` and `height` with an `eastingStandardError` and so on,
which is 0 for a fixed coordinate and null for one no measurement reaches, and `ellipse` and
`ellipse95` with `semiMajor`, `semiMinor` and `majorAzimuth` in degrees. Each of `observations` has
its `line` in the file, `observed`, `gridCorrection`, `adjusted`, `residual`, `standardError`, `redundancy`,
`standardizedResidual` and a `status` of `accepted`, `suspect`, `unchecked`, `unweighted` or
`fixed`. When `isAngle` is true the values are in degrees, and the grid correction, residual and
standard error in seconds. `observed` is the value in the file. `adjusted` is on the grid, and is
`observed` plus `gridCorrection` plus `residual`. `gridCorrection` is null for a value that is not
reduced.

In Rust, `Network` takes the stations and measurements without a file, and
`Network::adjusted(datum, &surface)` returns the same results. `MeasurementSurface` is `Grid` or
`Ground`, with a `ProjectedGrid`.

## EPSG metadata

Separately from what it can transform, projicio embeds what the EPSG dataset says about
every EPSG CRS: its name, whether it is geographic or projected, whether EPSG has
deprecated it, the geodetic datum it is referenced to, and the area it is meant to be
used in.

```rust
use projicio_core::epsg;

let zone = epsg::metadata(32618).unwrap();
assert_eq!(zone.name, "WGS 84 / UTM zone 18N");
assert!(!zone.deprecated);

// New York is inside zone 18N, Paris is not
assert_eq!(epsg::applies_at(32618, -74.0, 40.7), Some(true));
assert_eq!(epsg::applies_at(32618, 2.35, 48.85), Some(false));
```

A coordinate outside a CRS's area of use still transforms. `applies_at` reports what EPSG
intends the code for, not what projicio will do with it, and answers `None` when EPSG
records no area of use.

`epsg::datum_aliases(datum_code)` lists every name EPSG records for a datum.

The `projicio_core::registry` module also looks up, by EPSG code, the definitions behind
every geodetic, projected, vertical, compound and engineering CRS, deprecated ones included,
and every current EPSG coordinate operation: units of measure, ellipsoids, prime meridians,
every current geodetic, vertical and engineering datum and datum ensemble, whether a CRS
uses it or not, and the deprecated ones a CRS uses (`registry::geodetic_datum`,
`registry::vertical_datum`, `registry::engineering_datum`), coordinate systems with their axes,
CRS definitions, every EPSG conversion with its method and parameters, Helmert, grid, other and
concatenated operations with their accuracy and areas of use, which operation supersedes
which, and PROJ's CDN file for each grid an operation names, geoid grids included. It
also holds proj.db's own operations between EPSG CRSs (22 Helmert, 62 concatenated, 24
geoid and vertical grid, 17 Vertical Offset), coded `PROJ:<code>`, and proj.db's 67 NKG
operations (14 Helmert, 34 concatenated, 19 PROJ string), coded `NKG:<code>`, with the 2 NKG
geodetic CRSs (`registry::nkg_geodetic_crs`) and 2 NKG areas of use they reach. An operation is looked up by `OperationCode::Epsg(code)`,
`OperationCode::Proj(code)` or `OperationCode::Nkg(code)`. `registry::coordinate_operation` answers operations between
two geodetic CRSs and the steps they chain, and `registry::operations_between(source,
target)` lists those between two CRSs in either direction. The 838 operations whose source
or target CRS is not geodetic (797 EPSG and 41 PROJ: geoid models, vertical offsets, compound
to geographic 3D, transformations between projected CRSs) are looked up by `registry::non_geodetic_operation`,
listed by `registry::non_geodetic_operations()`, and indexed by
`registry::non_geodetic_operations_between(source, target)` and
`non_geodetic_operations_from(crs)`. proj.db's operations whose method is a PROJ string are
held with their pipeline text, 8 PROJ-authority ones and 16 NKG ones between EPSG CRSs, and
so are the 2 concatenated operations that take one of them as a step.

```rust
use projicio_core::registry::{self, OperationCode};

let nad83_to_wgs84 = registry::coordinate_operation(OperationCode::Epsg(1188)).unwrap();
assert_eq!(nad83_to_wgs84.accuracy, Some(4.0));
```

`iso19111::authority_factory` turns these records into the ISO 19111 model, following
PROJ's `factory.cpp`: names, identifiers, units, accuracies, areas of use, ensemble
members, dynamic frame epochs, PROJ's grid file names in place of EPSG's, and the
direction of each step of a concatenated operation. It builds every CRS kind above, with
`create_vertical_datum`, `create_vertical_datum_ensemble` and `create_engineering_datum`
for their datums. `create_coordinate_operation` builds the 838 operations touching a
non-geodetic CRS too, with PROJ's geoid and vertical offset grid names and the vertical and
compound steps of concatenated operations. A deprecated EPSG CRS builds with `deprecated`
set on its `GeographicCrs`, `GeodeticCrs` or `ProjectedCrs`, which only WKT1 GDAL shows, as
projinfo does, by writing ` (deprecated)` after its name. Reading that WKT sets the flag
again, and PROJJSON carries none. Unknown codes raise
`Error::NoSuchAuthorityCode` naming the kind and code. A deprecated EPSG operation builds from its
code, and the operation search never lists it, as in PROJ. `create_coordinate_reference_system_of(CrsCode::Nkg(code))` builds an NKG geodetic CRS.

The registry also holds proj.db's ESRI, IGNF, IAU_2015 and OGC geodetic, projected,
vertical and compound CRSs, deprecated ones included, with every datum of those
authorities, every conversion of those authorities, and the units, ellipsoids, prime meridians
and coordinate systems they reference, the ESRI, IGNF and NRCAN operations and proj.db's
`authority_to_authority_preference` table, all looked up by authority and code:
`registry::authority_crs(AuthorityCode { authority: Authority::Ignf, code: "LAMB93" })`
and `create_coordinate_reference_system_of(CrsCode::Authority(..))` build IGNF:LAMB93. An
ESRI conversion, which proj.db names unnamed, takes the CRS's name as projinfo writes it,
and the 173 ESRI projected CRSs that proj.db defines by an ESRI WKT string are read from
that WKT. The 12 IAU_2015 planetocentric CRSs of type "other" are geodetic CRSs on a spherical
coordinate system, and their 119 projected CRSs have them as base CRS. An
ellipsoid carries the name of its proj.db celestial body in `Ellipsoid::celestial_body`, and
an ellipsoid read from WKT, PROJJSON or a PROJ string takes the body PROJ's
`Ellipsoid::guessBodyName` gives it, `Non-Earth body` where no body of proj.db fits. WKT and
PROJJSON write no body, as projinfo writes none. Operations between CRSs of two bodies
raise as `createOperationsGeodToGeod` raises, without its `PROJ_IGNORE_CELESTIAL_BODY`
override. PROJ:CRS84_TO_EPSG_4326 and the two other
axis order reversals proj.db files as transformations build as conversions, as in PROJ,
without their area of use, which projicio's `Conversion` has no field for.

The registry carries each object's scopes and areas of use, and the remarks of CRSs and
coordinate operations. An area of use is proj.db's extent description, as projinfo writes it.

```rust
use projicio_core::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system,
};
use projicio_core::registry::OperationCode;

let lambert_93 = create_coordinate_reference_system(2154).unwrap();
let nad27_to_nad83 = create_coordinate_operation(OperationCode::Epsg(1313)).unwrap();
println!("{}\n{}", lambert_93.to_projjson(), nad27_to_nad83.to_projjson().unwrap());
```

`examples/authority_factory_report.rs` reads lines of `crs <EPSG code>`, `crs NKG:<code>`,
`crs <ESRI, IGNF, IAU_2015 or OGC>:<code>`, `operation <EPSG code>`, `operation PROJ:<code>`,
`operation NKG:<code>` or `operation <ESRI, IGNF or NRCAN>:<code>` on stdin and prints the factory's
PROJJSON for each, or `error <message>`, each record ending in a nul byte. Its output
equals `projinfo [-k operation] <authority>:<code> -o PROJJSON -q` byte for byte.

The data is a binary blob generated from PROJ 9.9.1's proj.db (EPSG v13.108) by
`tools/gen-epsg-registry`, a package outside the workspace so that building or testing
projicio never builds SQLite. The generator refuses a proj.db from any other PROJ
release:

```bash
cargo run --manifest-path tools/gen-epsg-registry/Cargo.toml -- --proj-db /usr/share/proj/proj.db
```

It prints each section's size and the blob's size after gzip.
`crates/projicio-core/data/epsg.provenance.json` records the EPSG and PROJ versions it
came from, its checksum and its record counts. To verify that the blob
regenerates byte for byte, build `proj.db` from the PROJ 9.9.1 release
tarball and add `--check` to the generator command.

The WKT method and parameter tables (`src/iso19111/wkt/mappings.rs`) and the ESRI name
table (`data/esri_names.tsv`, 1.4 MB, embedded) come from a
PROJ 9.9.1 source checkout and its proj.db:

```bash
uv run tools/gen-wkt-tables/generate.py <PROJ 9.9.1 source> <PROJ 9.9.1 proj.db>
rustfmt --edition 2024 crates/projicio-core/src/iso19111/wkt/mappings.rs
```

The CRS and vertical datum name table (`data/crs_and_vertical_datum_names.tsv`, 1.8 MB,
embedded), every geodetic, projected, vertical and compound CRS name and
vertical datum name proj.db holds with its authority, code, deprecated flag and whether it
is an alias, comes from PROJ 9.9.1's proj.db alone, the one `epsg.bin` is built from:

```bash
uv run tools/gen-crs-and-vertical-datum-names/generate.py <PROJ 9.9.1 proj.db>
```

The blob and the ESRI table are embedded in every build, the wasm bindings included. CI's
`registry` job runs all three generators on the release tarball and fails when a committed
file differs.

Contains data from the EPSG Dataset, © IOGP, at the version recorded in the provenance
file, obtained through PROJ's proj.db. Terms of use are at
[epsg.org](https://epsg.org/terms-of-use.html). The ESRI table and the ESRI CRSs, objects
and operations of `epsg.bin` contain data from Esri's
[projection-engine-db-doc](https://github.com/Esri/projection-engine-db-doc), copyright
2010-2018 Environmental Systems Research Institute, Inc., under the Apache License 2.0. The
IGNF CRSs, objects and operations of `epsg.bin` contain data from IGN France's IGN-F
register (IGNF.xml 3.1.0, last updated by IGN on 2019-05-24), under the
[Licence Ouverte / Open Licence](https://www.etalab.gouv.fr/licence-ouverte-open-licence) of
Etalab. The IAU_2015 CRSs and objects come from PROJ's `iau.sql` under PROJ's MIT license,
built from Archinal et al. 2018, "Report of the IAU Working Group on Cartographic
Coordinates and Rotational Elements: 2015", Celestial Mechanics and Dynamical Astronomy
(2018), <https://doi.org/10.1007/s10569-017-9805-5>, and the OGC CRSs from PROJ's own SQL
under the same license.

## Datum shift grids

projicio embeds no grid data. An operation that needs a grid runs only once you register
the grid, which you download yourself, from [cdn.proj.org](https://cdn.proj.org) or the
publisher:

```rust
use projicio_core::{Transform, horizontal_shift_grid};

horizontal_shift_grid::register_file("us_noaa_conus.tif", "/data/us_noaa_conus.tif").unwrap();
let t = Transform::new("EPSG:4267", "EPSG:4269").unwrap();
```

`register_bytes` takes the file contents instead. NTv2, NTv1, CTable2, GTX, PROJ's GeoTIFF
grids, PROJ's JSON and GeoPackage triangulation (TIN) files and its JSON deformation model master files read. A grid registers under any name PROJ accepts for it: the proj-data file name
(`us_noaa_conus.tif`), its old PROJ name (`conus`), or EPSG's file name (`conus.las`), see
[horizontal grid transformations by EPSG method](#horizontal-grid-transformations-by-epsg-method).
Registration is process wide, and a name can be registered once. `Transform::new` reads the
grids of its candidate operations, so register every grid before `Transform::new`. An
operation whose grid was not registered then is left out of the candidates, as `cs2cs` with
PROJ's shipped proj.ini leaves out an operation whose grid is missing, and the next one PROJ
would try runs.

`horizontal_shift_grid::search_proj_directories()` makes projicio also find grids where
PROJ 9.9.1 looks for them: the user writable directory (`PROJ_USER_WRITABLE_DIRECTORY`, else
`$XDG_DATA_HOME/proj`, else `~/.local/share/proj`, unless
`PROJ_SKIP_READ_USER_WRITABLE_DIRECTORY` is set), then each directory of `PROJ_DATA`, or of
`PROJ_LIB` without it. Without either, `/usr/share/proj` and then `/usr/local/share/proj`
stand in for the data directory libproj was built with. A grid found there counts as
available when `Transform::new` picks candidates, and is read when an operation first uses
it. A grid name with a directory in it, such as `+nadgrids=/data/a.gsb`, is never searched
for, where PROJ opens it: register that file with `register_file`. Not on wasm.

`missing_grids(spec)` lists, for the operations PROJ finds from that CRS to WGS 84 when the
grids proj.db knows on the CDN count as available, every name that satisfies a grid they need
and that is not registered, in the order of the operations. Any one name of a grid satisfies
it. `operation_factory::operations_with_known_grids_available(source, target, epoch)` returns
those operations for any pair of CRSs. It raises `Error::NoOperation` when the pair has none,
or when none of their areas of use converts to both CRSs.

### In the browser

The wasm build registers grids too, from bytes rather than a path, since there is no file
system to read them from. A grid stays registered for the life of the wasm instance, so
fetch it once per session and every later transform sees it.

```js
import init, { register_grid, missing_grids, transform_coordinates } from "projicio-wasm";

await init();
const spec = "+proj=longlat +ellps=clrk66 +nadgrids=@conus,@alaska";
missing_grids(spec); // every name that serves conus, then every one that serves alaska

const grid = await fetch("/grids/conus").then((r) => r.arrayBuffer());
register_grid("conus", new Uint8Array(grid));

missing_grids(spec); // []
transform_coordinates(spec, "EPSG:4326", new Float64Array([-100, 35]));
```

`registered_grids()` lists what this instance holds. `transform_coordinates` takes and
returns flat x,y pairs with height 0, and raises for a geocentric or vertical target.
`transform_bounds(from, to, bounds)` takes and returns min x, min y, max x and max y, with 21
points added along each edge.

### OSTN15 for the British National Grid

PROJ's best operation from ETRS89 to EPSG:27700 is OSGB36 to ETRS89 (2), OSTN15 as a grid.
Without the grid the next operation, a seven parameter Helmert good to a few metres, runs.
Register the OS grid under the name proj.db gives it, or name it in a PROJ string:

```rust
use projicio_core::{Transform, horizontal_shift_grid};

horizontal_shift_grid::register_file("OSTN15_NTv2_OSGBtoETRS.gsb", "/data/OSTN15_NTv2_OSGBtoETRS.gsb").unwrap();

let bng = "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 \
           +ellps=airy +nadgrids=OSTN15_NTv2_OSGBtoETRS.gsb +units=m +no_defs";
let t = Transform::new("EPSG:4258", bng).unwrap();
```

The file is `OSTN15_NTv2_OSGBtoETRS.gsb`, from the "NTv2 format files" zip on the
[OS coordinate transformations resources page](https://www.ordnancesurvey.co.uk/geodesy-positioning/coordinate-transformations/resources).
Pick the OSTN15 links, not the superseded OSTN02 ones still listed there. OS distributes
the grid free of charge, and publishes it under the Open Government Licence 3.0 in their
own [os-transform repository](https://github.com/OrdnanceSurvey/os-transform). Download it
from OS rather than relying on a redistributed copy. OSTN15 covers the horizontal
transformation, which is all that 2D easting and northing work needs. The separate OSGM15
geoid model is for heights.

No OS data ships with this crate, so projicio's own tests drive the same code path with a
synthetic grid of the same shape. To check the real file, point the ignored OSTN15 test at
your download:

```bash
PROJICIO_OSTN15_GSB=/data/OSTN15_NTv2_OSGBtoETRS.gsb \
  cargo test -p projicio-core --test grids -- --ignored ostn15_real
```

That asserts the OS published test point TP01, ETRS89 49.92226393730 N 6.29977752014 W
giving easting 91492.146 and northing 11318.804. The full set of TP01 to TP40 points is in
the OS developer pack as `OSTN15_OSGM15_TestInput_ETRStoOSGB.txt` and the matching output
file.

## Accuracy

Projections are ported from PROJ 9.9.1. The test suite checks them against IOGP Guidance
Note 7-2 worked examples, NOAA NGS datasheets and IGN's published Lambert-93 constants.

The parity suite compares transforms against C PROJ's `cs2cs`. CI runs it weekly against
PROJ 9.9.1 (`.github/workflows/parity.yml`). To run against a local build:

```bash
PROJICIO_CS2CS=/path/to/proj-9.9.1/bin/cs2cs cargo test -p projicio-core --test proj_parity -- --ignored
```

`tools/proj-agreement` measures agreement with `cs2cs` over every current EPSG CRS and
operation, see [its README](../tools/proj-agreement/README.md). At 0.2.1, 10,397 of 10,397
cases land within 1 cm of `cs2cs` or are refused by both, and 10,411 of 10,411 with no grids
installed, outside the cases listed in `known_divergences.tsv`. The proofs in
[`tools/proofs`](../tools/proofs/README.md) compare the CRS model, the writers, identification
and every registry operation with PROJ 9.9.1 byte for byte or within 1 mm. The README lists
their results.

Between two different datums the accuracy is the accuracy of the operation PROJ picks,
which is often a grid. Where its grid is not registered, the next operation runs, as in
`cs2cs` with the grid missing.

A Helmert step between geographic CRSs runs as the cart, helmert and inverse cart steps of
the pipeline `projinfo` prints, and the steps PROJ's pipeline optimizer removes are removed
across the whole operation: zero helmert steps, a cart beside its inverse, a cart pair
between WGS84 and GRS80, and the height push and pop and unit and axis steps between two
operations. So `+towgs84=0,0,0` on GRS80 and the zero ETRS89 to WGS 84 (1) leave
coordinates unchanged unless a Helmert step comes right before them, where the round trip through
geocentric coordinates moves latitude by up to 1e-9 degrees between WGS84 and GRS80.

### Differences from PROJ

projicio follows PROJ 9.9.1 except in the cases below. Cases that the proofs and the agreement run compare are also in
[`deliberate_differences.tsv`](../tools/proj-agreement/deliberate_differences.tsv) and
[`known_divergences.tsv`](../tools/proj-agreement/known_divergences.tsv), one row each with
the reason.

| Case | PROJ 9.9.1 | projicio |
|---|---|---|
| Vertical offset or vertical grid after the steps back to degrees, EPSG:4979 to EPSG:7651 | raises "Mismatched units" | converts |
| Geographic3D to Depth (gtx), EPSG:12217 and EPSG:12219 | raises, or runs the ballpark operation | runs the depth grid, so it is listed before operations PROJ puts ahead of it |
| Time-specific Helmert, EPSG methods 1065 and 1066 | raises "Unimplemented" | runs with no coordinate epoch or at the reference epoch, so it is listed before operations PROJ puts ahead of it, and the ballpark operation PROJ lists for EPSG:10284 to EPSG:4326 is left out |
| Geographic 3D CRSs whose height unit and angular unit both differ, such as degrees and metres to grads and feet | converts the height only, so 50 degrees becomes 50 grads | converts both |
| `+proj=horner` inverse with no inverse coefficients | compares `+range` with the whole coordinate, which refuses UTM northings at the default range | compares `+range` with the offset from `+fwd_origin` |
| `+proj=horner` inverse of a degree 0 complex polynomial | returns a point | raises, a constant has no inverse |
| `+proj=horner` number with text after it, in the last coefficient, `+range` or `+inv_tolerance` | reads the number before the text | raises |
| Unnamed ellipsoid in the PROJ string of an identified CRS | writes `+b` in some cases | always writes `+rf` |
| Parameter value with a tab or `;` in a PROJ string that is written out | writes it without quotes, so it splits when read again | quotes it |
| Unquoted `+title=` of several words with a parameter name among them, such as `+title=UTM zone 31 +proj=utm +zone=32` | reads the words as parameters too, so it raises "Invalid value for zone" | reads one title and runs |
| Unquoted `+title=` of several words followed by a `proj=` without its `+`, such as `+title=a b proj=utm +zone=32` | reads the `proj=` as part of the title and runs `+proj=noop` | raises |
| PROJ string parameter that neither the step's setup nor `init.cpp` reads, such as `+proj=merc +lat_tss=10 +ellps=WGS84` | ignores it, and `projinfo` drops it from the CRS, as for `+proj=utm +zone=32 +lat_ts=5`, `+proj=lcc +approx`, `+proj=longlat +lat_ts=5` and `+proj=lsat +lat_ts=3` | raises `Error::UnreadProjStringParameters` with the projection and the parameters, for a CRS string and an operation alike. `+type`, `+title` and `+wktext` pass unread. The gie cases on `+proj=collg`, `healpix`, `lcca`, `leac` and `loxim` with a `+lat_1` or `+lat_2` they never read, and GIGS 5101.1's etmerc with the typo `+no_def`, are in `gie_known_failures.txt` |
| Seven-value `+towgs84` whose rotations are copied from an EPSG Coordinate Frame transformation, such as EPSG:1024 | `projinfo` reverses the rotation signs, `cs2cs` uses the signs given | always reverses them |
| `+proj=geocent` with `+towgs84`, such as `+proj=geocent +ellps=GRS80 +towgs84=100,-50,30,1,-2,0.5,3 +type=crs` to EPSG:4978, EPSG:4326 or another CRS with `+towgs84` | `cs2cs` prints `* * inf`, `projinfo` raises "Invalid nature of source and/or target CRS for Geographic/Geocentric conversion" | runs the `+towgs84` Helmert on the geocentric coordinates |
| BoundCRS of a geographic or projected CRS whose hub is geocentric, such as one with TARGETCRS EPSG:4978 and the method Geocentric translations (geocentric domain) | ignores the transformation and runs a ballpark operation, so `cs2cs` returns the input latitude and longitude | runs the transformation |
| `+proj=topocentric` in a unit other than the metre | converts the geocentric coordinates to that unit before the topocentric step, so the result is wrong | converts the topocentric result |
| `+proj=topocentric` with its origin as `+lon_0`, `+lat_0` and `+h_0` | writes a geocentric origin of 0, 0, 0, and operations fail with "Mismatched units" | computes the geocentric origin |
| `+proj=topocentric` with a parameter the CRS does not use, such as `+over` | keeps the string in the remarks, and operations from EPSG:4979 fail with "Mismatched units" | drops the parameter and converts |
| Compound CRS on a geographic CRS, such as EPSG:4269+6360, to a CRS that keeps its PROJ string | takes the degrees as radians, so the point fails with "Invalid latitude" | converts the degrees to radians first |
| Compound CRS with northing before easting, such as EPSG:2393+6360, to a CRS that keeps its PROJ string | writes `+vunits` on the axisswap step, which ignores it, so a height of 100 feet stays 100 | writes `+vunits` on the projection step, so the height is 30.48 m |
| Web mercator in a unit PROJ has no name for, to a CRS that keeps its PROJ string | raises "Cannot export Popular Visualisation Pseudo Mercator" | writes the unit as `+to_meter` and converts |
| `+init=epsg:<code>` of a vertical CRS with another parameter, such as `+init=epsg:5773 +vunits=us-ft` | returns a vertical CRS with an unknown datum | raises |
| CRS whose extent in proj.db has no bounding box, EPSG:21817, 23853, 23886 and 31461 | sorts its operations by accuracy, without the area they cover | sorts them by area first, then accuracy |
| Operations from IGNF:RGWF96UTM1S.FUTUNA1997 and IGNF:RGWF96UTM1S.WALLIS96 | raises "components of the compound CRS do not belong to one of the allowed combinations" | lists them |
| Derived engineering, temporal or parametric CRS to another CRS derived from the same base, with the base's coordinate system | takes the target for the base, so the point gets the first CRS's inverse conversion alone, even to itself | runs the inverse conversion, then the target's |
| `+proj=wintri` inverse of a point whose solution check stays above 1e-12 after the last round | returns the last estimate as a result, and fails only when both counts stop exactly at their limit | raises |
| `+proj=imw_p` inverse of a point that converges on the thousandth step | raises, since an off-by-one stops the loop before that step is checked | returns the point |
| `+proj=tmerc +algo=auto` | runs Evenden/Snyder within three degrees of the central meridian and Poder/Engsager beyond | runs Poder/Engsager everywhere, which is more exact and runs four points at a time with SIMD |
| Batch of points through a single exact Transverse Mercator, Lambert Conic Conformal or Mercator conversion, such as `proj_trans_generic` from EPSG:4326 to EPSG:32618 | runs libm's functions one point at a time | runs them four points at a time with SIMD, within 10 nm of PROJ, unless `simd_batches` is off |
| Box transform, with the extreme of an output coordinate between two samples on an edge | takes the extremes of the samples, so the box can be too small, by 20 m in `proj_trans_bounds_densify_100` | searches between the samples and widens the box |
| Box transform where no point on the edges converts, at either height in 3D | returns success with `HUGE_VAL` limits | raises |
| `proj_trans_bounds_3D` to a geographic CRS whose first axis is latitude | compares latitudes with longitudes from the second height on | keeps them apart |
| Box transform, picking the longitude axis of a geographic CRS | takes the axis whose abbreviation is `lon` or `Lon` | takes the axis that points east or west |

### PROJ's gie tests

`crates/projicio-core/tests/data` has PROJ's declarative tests: `test/gie` and the IOGP
GIGS 5100 and 5200 series, whose expected values are IOGP's. Parsing matches PROJ's
`gie.cpp`, quirks included, and each case goes through `Transform::new` and `convert`, or
`Transform::at_epoch` at the accepted time when `accept` gives four values.
Cases between two EPSG CRSs run: `crs_src` with `crs_dst`, given in the CRSs' EPSG axis
order and swapped into longitude, latitude order for `Transform`, and an `operation` of the
form `proj=pipeline step init=epsg:A inv step init=epsg:B`, in longitude, latitude order.
The accepted height goes into the conversion. As in gie, the height is compared when
`expect` gives three or four values, and the time when it gives four. The output time is the
accepted time, since `Coord3d` has no time, and must be within 1e-4 years of the expected time.
Any other `operation` runs through `operation_factory::ProjPipeline`, forward or inverse as
`direction` says, with angles in radians where the operation takes or gives them, as gie converts
them. After `use_proj4_init_rules true` the operation runs through
`ProjPipeline::new_with_proj4_init_rules`, where a step `+init=epsg:<code>` or
`+init=IGNF:<code>` takes the parameters of the registry CRS's PROJ.4 string after its own, as
PROJ 9.9.1 expands it.
Otherwise it runs through `ProjPipeline::new`, which refuses `+init=epsg:` and `+init=IGNF:`
with `InvalidOpWrongSyntax`, as `proj_create` does by default, so the nine GIGS `.failing`
files without that command fail every case, as in PROJ. A step `+init=<file>:<section>`
takes the section of PROJ 9.9.1's init file of that name, such as `nad27`, bundled in
`crates/projicio-core/data/proj-init`, inside a pipeline or outside one. Every
operation of PROJ 9.9.1's `pj_list.h` runs, and any other `+proj=` name is refused as `init.cpp`
refuses it. An `operation` given by
an OGC URN, such as `urn:ogc:def:coordinateOperation:NKG::ITRF2014_TO_NO`, builds that registry
operation and runs the PROJ string `proj_string_text` writes for it, as `ProjPipeline::new` does
for any URN, following PROJ's `proj_create`. A URN naming a conversion,
`urn:ogc:def:coordinateOperation:EPSG::16031`, builds an `OperationOrConversion::Conversion`
with no source or target CRS, as `createFromUserInput` does, and runs the PROJ string
`Conversion::to_proj_string` writes for it, `+proj=utm +zone=31`. A combined URN,
`urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::3895,coordinateOperation:EPSG::1618`,
concatenates its operations as PROJ's `createComputeMetadata` does. `gie_report` and the manifest tests first register the grids, deformation models and
triangulations from PROJ's `data/tests` that the suites name, kept in `tests/data/proj-gie/tests`,
under the names the suites give them, `tests/<file>` and the bare names of PROJ's test data
directory such as `egm96_15.gtx`. A file projicio cannot read stays unregistered, its cases
fail, and `gie_report` lists it with the reason. They also register five grids of the system
proj-data, `/usr/share/proj` or `PROJICIO_PROJ_DATA_DIR`: the two `epsg_grid.gie` requires and the
three the NKG operations of `nkg.gie` read. `expect failure errno <name>` passes only when
projicio raises `Error::Proj` with the `ProjErrorCode` of that name in `gie.cpp`'s table,
and a name projicio has no code for fails the parse. These cases are skipped with a reason:

- an `operation` given by URN whose registry operation reads a grid that is not registered,
  since PROJ runs `nkg.gie` only as a network test
- a `require_grid` that is not registered with `horizontal_shift_grid`

```bash
cargo run --release -p projicio-core --example gie_report -- crates/projicio-core/tests/data
```

prints, per file and for each suite, the cases passed, failed and skipped, the largest
error with its tolerance, and the skip reasons. Errors and tolerances are metres for
geographic output, as the chord between the two points on GRS80, or on the ellipsoid of a PROJ
string operation, and the CRS's unit
otherwise, combined with the height difference as the hypotenuse, as in `proj_lpz_dist` and
`proj_xyz_dist`. `--manifest` prints the passing cases instead, as `gie_passing.txt` lists them, and
`cargo test -p projicio-core --test proj_gie` fails when a listed case stops passing, or
when a case listed in `gie_known_failures.txt` stops failing. The
transformation files from 5203 to 5207 state their tolerance as 2.78e-7 m where they mean
that many degrees, so their cases fail here unless the error is under 0.28 micrometres.

## Architecture

```
projicio-core:         ISO 19111 CRS model, WKT, PROJJSON and PROJ string readers, EPSG registry, operation selection, projections, datum transforms and grids
projicio-epsg-format:  binary layout of the embedded EPSG registry, with typed record decoding
projicio-survey:       bearings, curves, traverses, closure, area, grid factors, network adjustment and legal descriptions
projicio-cli:          command-line interface
projicio-wasm:         WebAssembly bindings, built with wasm-pack build --target web
```

## Supported CRS

Every EPSG CRS, deprecated ones included, builds from the registry.
A projected CRS transforms when `from_epsg_method` implements its conversion method, see
below. A
conversion whose EPSG method code PROJ has no mapping for runs the method PROJ
finds by name, with a missing scale factor taken as 1 and any other missing parameter as 0,
and a conversion named Popular Visualisation Mercator runs as web Mercator on WGS 84, as
`Conversion::_exportToPROJString` does. That covers the deprecated EPSG:3785, 3786, 32662
and 32663. The deprecated projected CRSs that still raise are those PROJ cannot write as a
PROJ string either: EPSG:2297, 2298, 2300 and 2302 (Lambert Conic Conformal West
Orientated), 7082 (Polar Stereographic variant C) and 3752 (Mercator variant A with a
latitude of origin of -41). EPSG:8449 is a geographic 2D CRS with three axes, which
`Transform` converts as 3D, as `cs2cs` does.

### Projections by EPSG method

`from_epsg_method(method_code, parameters, ellipsoid)` builds a projection from an EPSG
conversion method code and its parameters as `(EPSG parameter code, value)` pairs in
radians, metres and unity. It returns easting and northing in metres before any axis
swap or unit change, with longitudes relative to the base CRS's prime meridian.

The math is ported from PROJ 9.9's `src/projections` and follows the method mapping in
PROJ's `conversion.cpp`. It covers 38 of the 43 methods that current EPSG projected CRSs
use: Transverse Mercator (exact Poder/Engsager, also 3D, South Orientated and the
zoned grid system), Lambert Conic Conformal (1SP, 1SP variant B, 2SP, 2SP Belgium,
2SP Michigan), Albers, Cassini-Soldner and its hyperbolic form, Polar Stereographic
A and B, Oblique Stereographic, Hotine Oblique Mercator A and B, Lambert Azimuthal
Equal Area and its spherical form, Mercator A and B, Pseudo Mercator, Krovak and its
north-orientated and modified forms, American Polyconic, Laborde, New Zealand Map Grid,
Lambert Cylindrical Equal Area and its spherical form, Equidistant Cylindrical, Equal
Earth, Azimuthal Equidistant and its modified form, Guam, Local Orthographic and
Colombia Urban.

The other five have no PROJ implementation and return an error: Tunisia Mining Grid
(9816), Lambert Conic Near-Conformal (9817), Lambert Conic Conformal West Orientated
(9826), Bonne South Orientated (9828) and Polar Stereographic variant C (9830). The
`epsg_method` tests compare every implemented method against PROJ 9.9.1's `cs2cs` to
1 mm forward and 1e-9 degrees inverse. Orthographic (9840), which no current EPSG CRS uses,
also runs, and PROJ's gie cases for `+proj=ortho` check it instead.

### Projections by PROJ name

A projection step of a PROJ string operation whose `+proj=` name maps to no EPSG method runs
PROJ's own setup, forward and inverse from `projection/by_proj_name`, one file for each file
of PROJ's `src/projections`. `PROJ_NAMED_PROJECTIONS` holds the 133 projection names of PROJ
9.9.1's `pj_list.h` that map to no EPSG method. Whether a name has an EPSG method is
`proj_name_has_epsg_method`, decided from the name alone.

Every PROJ string step reads its ellipsoid as `ell_set.cpp` does, after `init.cpp`'s default
`+ellps=GRS80` and the `+ellps=` of a `+datum`: `+R`, `+a`, `+ellps`, then one of `+rf`, `+f`,
`+es`, `+e` and `+b`, then one of `+R_A`, `+R_V`, `+R_a`, `+R_g`, `+R_h`, `+R_lat_a`,
`+R_lat_g` and `+R_C`. The EPSG method projections run on that ellipsoid too.

To add a projection from `src/projections/<file>.cpp`:

1. Write `projection/by_proj_name/<file>.rs` with a struct implementing `ClassicProjection`,
   whose `forward` and `inverse` are PROJ's `fwd` and `inv`: longitude from the central
   meridian and latitude in radians, x and y in units of the semi-major axis. Add a
   `pub(super) fn <name>(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError>`
   for each `PJ_PROJECTION(<name>)` in the file.
2. In `by_proj_name.rs`, add `mod <file>;` and the row `("<name>", <file>::<name>)` to
   `PROJ_NAMED_PROJECTIONS`, in alphabetical order.

`setup.parameters` reads parameters as `pj_param` does: `has` for `t`, `number` for `d`,
`radians` for `r`, `flag` for `b`, `integer` for `i` and `value` for `s`, with 0, false or
`None` for an absent key. `integer` refuses a value with any character but a digit, a minus
sign included, as `init.cpp` refuses the error `pj_param` sets for it. `setup.ellipsoid` has `a`, `es`, `e`, `one_es`, `rone_es` and `n`, and
`setup.lam0`, `phi0`, `k0`, `x0`, `y0` and `over` are `init.cpp`'s, with `lat_0` and `k_0`
already checked. `setup.projection(p)` keeps `init.cpp`'s `a`, `lam0`, `x0`, `y0` and `over`,
and `init.cpp`'s `+pm`. A setup that changes them, as `mod_ster.cpp` and `calcofi.cpp` do, sets
them on the `ProjNamedProjection` it returns, and one that sets `P->from_greenwich`, as
`s2.cpp` does, sets `from_greenwich`. A projection whose `P->right` is
`PJ_IO_UNITS_PROJECTED`, so x and y are not scaled by the semi-major axis, passes
`ForwardAndInverse::Projected(p)` to `setup.with_forward_and_inverse`, and one with PROJ's
`fwd3d` and `inv3d`, which map the height too, implements `ThreeDimensionalProjection` and passes
`ForwardAndInverse::ThreeDimensional(p)`. Return `SetupError::Refused` where PROJ's setup fails and `SetupError::Unported` for an option
not ported. In `forward` and `inverse`, return `outside_domain()` where PROJ sets
`PROJ_ERR_COORD_TRANSFM_OUTSIDE_PROJECTION_DOMAIN` or leaves an iteration unconverged. For a
projection PROJ gives no inverse, return `no_inverse_operation(name)` from `inverse` and
`false` from `has_inverse`, which `ProjPipeline` reads to refuse the projection as an
inverted pipeline step, as `pipeline.cpp` does. A setup that sets `P->es` to zero adds its
name to `SETUPS_SETTING_ES_TO_ZERO`, which leaves `+geoc` without effect on it.

The executor does what `init.cpp`, `fwd.cpp` and `inv.cpp` do around every step: the
`|lat_0| <= 90` and `k > 0` checks, input range checks, `+lon_0` and `+pm` with `adjlon` unless
`+over`, the semi-major axis, `+x_0`, `+y_0`, `+units` and `+to_meter`, `+geoc` with the
squared eccentricity the step's setup leaves, and a HUGE_VAL x or longitude as an error.
Angles read with `dmstor`, so `+lat_0=45d30'N` is 45.5 degrees. A `+proj=` that names no
operation of PROJ's `pj_list.h` is refused with `PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE`.

PROJ's shared helpers are in `projection/epsg_method/math.rs`: `MeridianDistance` for
`pj_enfn`, `pj_mlfn` and `pj_inv_mlfn`, `msfn`, `tsfn`, `phi2`, `authalic_q` and
`AuthalicLatitude` for `pj_qsfn`, `pj_authset` and `pj_authlat` (9.9.1's
`pj_authalic_lat_q`, `pj_authalic_lat` and `pj_authalic_lat_inverse`), `aasin`, `aacos`,
`asqrt`, `aatan2`, `zpoly1`, `zpolyd1`, `adjlon` and `generic_inverse_2d`.

## Datum Transforms

### Datum transformations by EPSG method

`transformation_from_epsg_method(method_code, parameters, source_ellipsoid,
target_ellipsoid)` builds a transformation between two geographic CRSs from an EPSG
transformation method code and its `(EPSG parameter code, value)` pairs in SI units:
metres, radians, unity for scale differences, metres, radians and unity per second for
rates, and seconds for the reference epoch (EPSG's year is 31556925.445 s). `forward` and
`inverse` take a `GeodeticCoord` (longitude and latitude in radians, ellipsoidal height in
metres) and a coordinate epoch in decimal years. A time-dependent method without an epoch
runs at its reference epoch, as helmert.cpp does, and the others ignore it. Between geographic 2D CRSs PROJ keeps the input height
and uses the computed one only for 3D CRSs, so a caller transforming 2D coordinates keeps
its own height.

`geocentric_transformation_from_epsg_method(method_code, parameters)` returns the
`Helmert` behind the Helmert and Molodensky-Badekas methods, with `forward` and `inverse`
on geocentric coordinates, for operations between geocentric CRSs.
`GeocentricConversion` converts geodetic to geocentric coordinates and back.

The math is ported from PROJ 9.9.1's `helmert.cpp`, `cart.cpp`, `affine.cpp` and
`latlong.cpp`, and the method mapping from `singleoperation.cpp`. It covers geocentric
translations (1031, 9603, 1035), position vector (1033, 9606, 1037), coordinate frame
(1032, 9607, 1038), coordinate frame full matrix (1132, 1133, 1140), their time-dependent
forms (1053 to 1058), Molodensky-Badekas (1061, 1062, 1063, 1034, 1039, 9636), longitude
rotation (9601), geographic 2D offsets (9619) and the time-specific Helmert methods
(1065, 1066), which PROJ 9.9.1 cannot run. These are all the non-grid methods of
current EPSG operations between geodetic CRSs. A longitude
rotation uses PROJ's value of a named prime meridian when the offset is within 1e-10
radians of it, as `cs2cs` does. A method with no EPSG code is a Helmert when its name holds
"Coordinate Frame" or "CF", "Position Vector" or "PV", with 7 parameters, or 15 and "Time
dependent", or "Geocentric translations" with 3, as `exportToPROJStringGeneric` matches it,
and such a Helmert runs forward even when its name starts with "Inverse of". The `datum_transformation` tests compare one operation per
method against `cct` running the pipeline `projinfo` prints, to 1 mm and 1e-9 degrees in
both directions.

### Horizontal grid transformations by EPSG method

`horizontal_shift_grid` is projicio's grid store, which `Transform` and the wasm bindings
register into. `horizontal_shift_grid::register_file(name, path)` and
`register_bytes(name, bytes)` read an NTv2, NTv1 or CTable2 grid or one of PROJ's GeoTIFF
grids, subgrids included. An NTv2, NTv1 or CTable2 file is read whole, and any error in it
raises at registration. GeoTIFF grids are read through
[geotiff-reader](https://github.com/GeoLang/geotiff-reader), every IFD a subgrid, and must
be in geographic coordinates. Registration reads only their headers and metadata, and
raises on a first IFD geotiff-reader cannot parse or PROJ cannot read, a later IFD PROJ
reads and geotiff-reader cannot parse, or a grid in projected coordinates. Reading stops at
the first later IFD PROJ cannot read and keeps the grids before it, as PROJ does. Pixels are read a block at a time when a point first needs them,
and each decoded block is kept for the life of the grid, where PROJ keeps the last 12. A
block that fails to decode raises from `forward` or `inverse`. Band roles and units are checked when a method builds its
transformation, except by the gridshift, deformation and xyzgridshift steps, which fail each
point that falls in a grid whose bands they cannot read, as PROJ does. A name registers once and stays for the life of the process.

`grid_transformation_from_epsg_method(method_code, grid_files, source_ellipsoid,
target_ellipsoid, interpolation_crs)` takes an EPSG method code, the operation's
`(EPSG parameter code, file name)` pairs as the registry holds them, the ellipsoids of its
source and target CRSs and whether its interpolation CRS is the source or the target, and
returns a transformation with the same `forward` and `inverse` as above. It covers NTv2
(9615), NTv1 (9614) and NADCON (9613) on either the original file or the GeoTIFF, NADCON5 2D
(1074), with the biquadratic interpolation and single-step inverse of PROJ's `gridshift`,
including a file that mixes GEOGRAPHIC_3D_OFFSET and HORIZONTAL_OFFSET grids, where the first
point outside every GEOGRAPHIC_3D_OFFSET grid switches the transformation to the
HORIZONTAL_OFFSET grids for every later point, as `gridshift` does,
and the IGN geocentric translations (1087), which alone read the ellipsoids and the
interpolation CRS. `epsg_grid_operation(code)` gathers these from the registry for an EPSG
operation, and its `grid_file()` names the file to register. A grid counts as present when it is registered
under any name `accepted_names(file_name)` lists: for an EPSG file name, PROJ's CDN name,
PROJ's older name and EPSG's own, so `conus` serves EPSG's `conus.las`, and for a PROJ file
name, PROJ's two names. A file proj.db marks as running in reverse, such as `ntf_r93.gsb`
for EPSG's `rgf93_ntf.gsb`, runs in reverse when the operation names EPSG's file, and
forward when it names PROJ's, as PROJ's factory does. A grid nobody
registered raises naming every accepted name, and a point outside every grid raises naming
the grid.

Reading, subgrid selection, bilinear interpolation and the iterative inverse are ported
from PROJ 9.9.1's `grids.cpp`, NADCON5 from `gridshift.cpp` and the IGN grids from
`xyzgridshift.cpp`. The `horizontal_shift_grid` tests compare small NTv2, NTv1, CTable2 and
GeoTIFF grids against `cct` in both directions, and check GeoTIFF grids the test writes
from known values. `horizontal_shift_grid_proj_data` compares EPSG:15958, 1241 and 1312 on
copies of their grids in NTv2, CTable2 and NTv1 form from PROJ's `data/tests`, and
`horizontal_shift_grid_proj_data_geotiff` compares EPSG:1313, 15958, 1241, 1312, 8555
(NADCON5) and 9327 (IGN) on proj-data's GeoTIFF grids. It reads them from the directory
`PROJICIO_PROJ_DATA_DIR` names and fails on a missing one, or without the variable reads
`/usr/share/proj` and skips each grid that is absent. `vertical_operations` reads
`us_nga_egm08_25.tif` for `PROJ:WGS_84_G1762_TO_EGM2008` and `mx_inegi_ggm10.tif` for a
`+geoidgrids` CRS the same way. CI fetches these eight grids from cdn.proj.org with pinned SHA-256 sums and sets the variable. `examples/grid_operation_batch.rs`
runs an EPSG operation by code on the grids in a directory, one case per stdin line.

The TIN methods, Cartesian Grid Offsets by TIN Interpolation (JSON) (1138), Geographic2D
Offsets by TIN Interpolation (JSON) (1145) and Vertical Offset by TIN Interpolation (JSON)
(1137), run through the operation factory as PROJ's `tinshift` step on a JSON triangulation
file such as `fi_nls_ykj_etrs35fin.json` (EPSG:10703, KKJ / Finland Uniform to TM35FIN),
`no_kv_ETRS89NO_NGO48_TIN.json` (EPSG:10854, ETRS89 to NGO 1948) or `fi_nls_n43_n60.json`
(EPSG:10704, N43 height to N60 height). A file whose first non-blank byte is `{` registers as a triangulation when its
`file_type` is `triangulation_file`, and as a deformation model master file when it is
`deformation_model_master_file`. It is parsed whole with PROJ's checks, so a malformed one
raises at registration with PROJ's message.
As `singleoperation.cpp` writes them, the tinshift step receives metres, easting first, for
1138, after each projected CRS's unit conversion and axis swap, and degrees, longitude
first, for 1145, which needs two geographic CRSs in degrees. For 1137, between two vertical
CRSs, it receives the coordinates unchanged, which are YKJ easting and northing when the
search runs it in its interpolation CRS, EPSG:2393. A point
outside every triangle raises naming the file, unless the file's `fallback_strategy`
picks the nearest side or centroid. The parser, the barycentric interpolation, the
fallback search and the quadtree that finds the triangle are ported from PROJ 9.9.1's
`tinshift_json_impl.hpp` and `quadtree.hpp`.

A file whose name ends in `.gpkg` or `.GPKG` registers as a GeoPackage triangulation, as
PROJ 9.9.1's `tinshift.cpp` opens it, with the checks and messages of `tinshift_gpkg.cpp`:
the `https://proj.org` entry of `gpkg_metadata`, the `vertices` bounding box in
`gpkg_contents`, and the `vertices` and `triangles_def` tables, all read at registration.
projicio reads the SQLite file with its own read-only reader (`src/sqlite_file`, written
from the SQLite file format document): the header, table b-tree pages, records, overflow
pages, `sqlite_schema` and the column names of each `CREATE TABLE`. It refuses a file in WAL
mode, since the `-wal` file is not among the registered bytes, UTF-16 text, and WITHOUT
ROWID tables and generated columns. Where PROJ narrows the triangles through the R-tree
`rtree_triangles_geom`, projicio searches a quadtree of the same source bounding boxes and
takes the matches by ascending fid, the order SQLite returns them in. A zero-length `.gpkg`
raises `Cannot get metadata: no such table: gpkg_metadata`, as PROJ does. Files on
cdn.proj.org named by URL are not fetched, so register them by that URL. `tests/tin_and_nadcon5_operations.rs` compares
the four files, EPSG:10778, YKJ + N43 height to YKJ + N60 height and the NADCON5 files
below against `cct` and `cs2cs`, reading them as
`horizontal_shift_grid_proj_data_geotiff` does, and CI fetches them too.

### Geoid and vertical offset grids by EPSG method

The same store reads GTX files and PROJ's GeoTIFF geoid and vertical offset grids, ported
from `grids.cpp`. A GeoTIFF serves horizontal or vertical methods depending on which method
asks for it. `vertical_grid_transformation_from_epsg_method(method_code, method_name,
grid_files)` returns a `VerticalGridShift` whose `forward(longitude, latitude, height)` and `inverse`
take radians and height-up metres and run PROJ's `vgridshift` in the direction
`singleoperation.cpp` writes for the method: the geoid models PROJ's
`isGeographic3DToGravityRelatedHeight` takes by code or name (forward runs PROJ's inverse), VERTCON (9658,
millimetres in a GTX), and the vertical offset grids of `isRegularVerticalGridMethod`, NRCan
ones with the sign reversed. Geographic3D to Depth (txt, 1116, and gtx, 1121) raise, as PROJ
9.9.1 writes no pipeline for them.
`register_from_directory(directory, file_name)` registers the first accepted name
the directory holds, unless one is registered already. `tests/vertical_shift_grid.rs`
compares EGM96, VERTCON, an NRCan grid and a GTX file the test writes with `cct`.
`general_shift_grid_transformation(file_name, height_offset)` runs PROJ's `GENERAL_SHIFT_GTIFF`
method, which the factory gives NADCON5 operations, as `gridshift` does, with the grid's
ellipsoidal height band applied or skipped (`no_z_transform`). A file holding a
HORIZONTAL_OFFSET grid and a separate ELLIPSOIDAL_HEIGHT_OFFSET grid, as the NADCON5 3D files
for Alaska, Hawaii, Guam and Puerto Rico do, runs `gridshift`'s second pass: the height grid
is read at the point the horizontal pass returns, and a point outside it raises even when
the height is skipped. In a file that also holds GEOGRAPHIC_3D_OFFSET grids, only the point
that falls back to the HORIZONTAL_OFFSET grids gets the second pass.

## WKT in the ISO 19111 model

`iso19111::Crs::from_wkt` reads WKT1 GDAL, WKT1 ESRI, WKT2 2015 and WKT2 2019, and
`Crs::to_wkt(dialect, layout)` writes them as projinfo 9.9.1 does. projinfo prints WKT1
ESRI on one line, which is `WktLayout::SingleLine`. A WKT1 TOWGS84 reads as a BoundCRS to
WGS 84. An ESRI projected 3D CRS writes as `PROJCS[...],VERTCS[...]` and reads back as a
projected 3D CRS. Vertical CRSs (frames, dynamic frames, ensembles and WKT2 2019 geoid
models), compound and engineering CRSs read and write in all four dialects, and in
PROJJSON through `Crs::from_projjson` and `Crs::to_projjson`. An ESRI compound CRS writes as
its two components one after the other, as projinfo writes it. A COMPD_CS whose VERT_CS has
the ellipsoidal datum type 2002, or whose second component is the geographic CRS of the
first under PROJ's STRICT criterion, reads as the 3D CRS PROJ makes of it and writes back as
a COMPD_CS in WKT1 GDAL. Its horizontal CRS writes as the registry CRS `identify` matches at
100%, so UTM 31N + WGS 84 keeps its AUTHORITY. A BOUNDCRS or PROJJSON BoundCRS from a
vertical CRS reads, and a Geographic3D to GravityRelatedHeight method in it becomes
GravityRelatedHeight to Geographic3D as PROJ makes it. A BOUNDCRS's `EPSG code for
Interpolation CRS` parameter becomes its interpolation CRS and writes back as that
parameter. A DerivedProjectedCRS reads from WKT2 and PROJJSON and writes to WKT2:2019 and
PROJJSON. Operations from it run the inverse of its deriving conversion, then the operations
from its base projected CRS, as PROJ's `createOperationsDerivedTo` builds them, and
operations to it run those inverted. A 3D Affine parametric deriving conversion converts the
units and axes of the base and derived CRSs around its affine step, as PROJ 9.9.1 does. An engineering CRS reads and writes an ordinal
coordinate system, whose axes have no unit, and an affine one. A vertical CRS whose datum has a PROJ4_GRIDS
extension reads as a BoundCRS by that geoid grid, to the geographic CRS of its COMPD_CS in 3D, or
to EPSG:4979 when there is none or it is not in degrees from Greenwich. It writes back
as that extension in WKT1 GDAL. WKT1 ESRI leaves the grid out, and raises for a hub not named
WGS 84, as PROJ does. Temporal and parametric CRSs, and derived engineering, temporal and
parametric CRSs, read from WKT2 and PROJJSON and write to both. WKT1 refuses them, and WKT2:2015
refuses a derived engineering CRS, as PROJ does. A temporal or parametric CRS is the second
component of a compound CRS, or a later one, never the first. A compound CRS converts as its other
components do, and the rest of these CRSs convert only to and from the CRSs they share a base
with, by a deriving conversion that runs. The VERSION of an ABRIDGEDTRANSFORMATION writes back to
WKT2:2019, that of a conversion is dropped, and a quoted parameter value writes back to WKT2 and
has no value in PROJJSON. EPSG identifiers give a WKT1 geographic CRS its EPSG axes, ESRI
names map to and from EPSG names, and a WKT1 datum name takes the name of the first datum
of any authority in proj.db that PROJ's name search finds.

`Crs::is_equivalent_to(other, criterion)` takes PROJ's three criteria. `Criterion::Strict`
also compares names without case, abbreviations, anchors, unit names and exact values, and
never equates a datum with a datum ensemble. The other two criteria also match geodetic datum names through proj.db's datum aliases, EPSG_OLD ones
included, as PROJ does with a database.

## CF grid mappings

`Crs::from_cf_grid_mapping(attributes, projection_coordinate_units)` reads the attributes of a
NetCDF or Zarr CF grid mapping variable, ported from GDAL 3.12.4's `importFromCF1`. The
attributes are a `BTreeMap<String, CfAttributeValue>`, each value `Text` or `Numbers`, matched
by name without case. `projection_coordinate_units` is the `units` attribute of the x and y
coordinate variables when the two agree.

A `spatial_ref` or `crs_wkt` attribute is read as WKT and the rest ignored. Otherwise
`grid_mapping_name` picks the projection: `transverse_mercator`, `albers_conical_equal_area`,
`lambert_cylindrical_equal_area` (or `cylindrical_equal_area`), `lambert_azimuthal_equal_area`,
`azimuthal_equidistant`, `lambert_conformal_conic`, `mercator`, `orthographic`,
`polar_stereographic`, `stereographic`, `geostationary` or `latitude_longitude`. The ellipsoid
comes from `earth_radius`, `semi_major_axis` or `spherical_earth_radius_meters`, with
`inverse_flattening` or `semi_minor_axis`, and is WGS 84 without them. `longitude_of_prime_meridian`,
`horizontal_datum_name`, `reference_ellipsoid_name`, `prime_meridian_name`,
`geographic_crs_name` and `projected_crs_name` are read as GDAL reads them, so a datum without a
name is `unnamed`. The units `m`, `km` and `US_survey_foot` relabel the linear parameters
without converting them, since CF gives false easting and northing in the coordinate units.

Raised where GDAL warns and builds a wrong CRS, or builds none: a rotated pole, which needs a
DerivedGeographicCRS, any other `grid_mapping_name`, other coordinate units, an ellipsoid not
of the Earth, `lambert_cylindrical_equal_area` without `standard_parallel`,
`polar_stereographic` without `standard_parallel` and away from the poles,
`lambert_conformal_conic` with one standard parallel other than
`latitude_of_projection_origin` and no scale factor, and `mercator` with both a latitude of
origin and a scale factor.

`Crs::to_cf_grid_mapping()` returns a `CfGridMapping` with the variable name, the attributes
and the x/y units GDAL's `exportToCF1` writes, `crs_wkt` included, for a geographic CRS or a
projected CRS of one of those projections, looking through a BoundCRS and at the first
component of a compound CRS. It raises for a projection CF has no grid mapping for, and for a
linear unit other than metre, kilometre and US survey foot, which GDAL writes with no units.

```rust
use std::collections::BTreeMap;
use projicio_core::iso19111::{CfAttributeValue, Crs};

let attributes = BTreeMap::from([
    ("grid_mapping_name".to_string(), CfAttributeValue::Text("lambert_conformal_conic".to_string())),
    ("standard_parallel".to_string(), CfAttributeValue::Numbers(vec![25.0, 60.0])),
    ("latitude_of_projection_origin".to_string(), CfAttributeValue::Numbers(vec![42.5])),
    ("longitude_of_central_meridian".to_string(), CfAttributeValue::Numbers(vec![-100.0])),
]);
let crs = Crs::from_cf_grid_mapping(&attributes, Some("m")).unwrap();
let written = crs.to_cf_grid_mapping().unwrap();
```

`examples/cf_grid_mapping_batch.rs` reads one JSON record per stdin line and prints how the
read and the write compare with GDAL's.

## GeoTIFF geokeys

`Crs::from_geokeys(&keys)` builds the CRS GDAL 3.12.4 reads from a GeoTIFF's
`GeoKeyDirectory`, ported from GDAL's `GTIFGetOGISDefnAsOSR` and its bundled libgeotiff's
`GTIFGetDefn`. `GeoKeyDirectory`, `GeoKey` and `GeoKeyValue` are geotiff-reader's types,
re-exported from `projicio_core::iso19111`. Coded keys come from the EPSG registry, and
user-defined keys build the ellipsoid, datum, prime meridian, units and projection from their
values. Under a user-defined model type an `ESRI PE String = ` citation is read as WKT. A datum
or ellipsoid code is applied through a WKT1 round trip, as GDAL applies it, so a Paris prime
meridian under a grad unit reads as GDAL gives it.

`Crs::to_geokeys()` writes the keys GDAL's `GTIFSetFromOGISDefnEx` writes with its defaults:
the code where the CRS has an EPSG one, else user-defined keys and citations. A CRS with no
WKT1 form is written from its WKT2 nodes, as GDAL does. A projection with no GeoTIFF
projection code, such as Mollweide or Krovak, is written as GDAL writes it: an
`ESRI PE String = ` citation under a user-defined model type. It gives `None` where GDAL's
`IsSRSCompatibleOfGeoTIFF` is false and GDAL writes no geokeys, keeping the CRS in the
`.aux.xml`: a codeless projected 3D CRS, and a codeless projected CRS with no WKT1 form, such
as Equal Earth. It raises for a projected 3D CRS with an EPSG code, which GDAL writes with an
ESRI PE string beside the code.

```rust
use projicio_core::iso19111::Crs;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;

let crs = create_coordinate_reference_system(2154).unwrap();
let keys = crs.to_geokeys().unwrap().unwrap();
let read = Crs::from_geokeys(&keys).unwrap();
```

`examples/geokeys_batch.rs` answers one tab-separated request per stdin line, `read`, `keys`,
`write` or `compare`, which the GDAL comparison drives.

## Identifying a CRS

`Crs::identify_in(authority)` finds the registry CRSs a geographic,
geocentric, projected, vertical or compound CRS matches, each an `IdentifiedCrs` with PROJ's confidence: 100 for
an equivalent CRS of the same name, 90 for an equivalent CRS of an equivalent name, 70 for an
equivalent CRS, 60 when the ellipsoid, prime meridian and axes match or a projected CRS's datum
name differs, 50 for a projected CRS whose ellipsoid and conversion match but not its axes,
and 25 for a CRS found by name or parameters that matches none of these. A projected CRS
read from a WKT1 PROJCS without AXIS compares the unit of its first axis in place of its
axes. A compound CRS that no name finds is matched through the CRSs its two components
identify as, and when each component identifies as a single CRS at 70 or more and no
registered compound CRS holds both, the match is an unregistered compound CRS of the two.
It is ported from `GeodeticCRS::identify`, `ProjectedCRS::identify`, `VerticalCRS::identify`
and `CompoundCRS::identify`. `OperationAuthority::Any` searches the CRSs of every authority
in proj.db, EPSG, ESRI, IGNF, IAU_2015, OGC, NKG and PROJ, as `projinfo --identify` does, and
`OperationAuthority::Epsg` searches EPSG CRSs only, as `projinfo --identify --authority EPSG`
does. Run with `OperationAuthority::Epsg` on 14368 PROJJSON inputs built from 7184 current
registry CRSs, it returns the codes, order and confidences projinfo prints for each. It
returns no match for an engineering CRS, as PROJ's `CRS::_identify` returns none, nor for a
BoundCRS whose hub is not WGS 84 or whose base CRS identifies as no geodetic or projected
CRS, as in `BoundCRS::_identify`, so a compound CRS with such a component is matched through
its other component. A BoundCRS to WGS 84 of a geodetic or projected CRS is identified as
`BoundCRS::_identify` does it. Each base CRS candidate's operations to WGS 84 are compared
with the BoundCRS's transformation by PROJ string and by definition. A matching
transformation binds the candidate at its confidence, and without one the candidate keeps
the BoundCRS's transformation at 70 at most. An operation PROJ writes
no PROJ string for is compared by definition alone. A BoundCRS whose transformation has no TOWGS84 form, such as one from `+nadgrids`, raises as
projinfo does. An ellipsoid PROJ has no name for is written with `+rf` even where PROJ
writes `+b`.
A projected CRS that matches no registry CRS by name is searched for through
proj.db's ESRI text definitions, as `createProjectedCRSFromExisting` searches them, which
finds the 146 current ESRI CRSs defined by an ESRI WKT string.

```rust
use projicio_core::iso19111::Crs;
use projicio_core::operation_factory::OperationAuthority;

let crs = Crs::from_wkt(r#"GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AXIS["Latitude",NORTH],AXIS["Longitude",EAST]]"#).unwrap();
let best = &crs.identify_in(OperationAuthority::Any).unwrap()[0];
println!("{:?} {}", best.crs.identifiers(), best.confidence);
```

`examples/identify_batch.rs` reads one PROJJSON per stdin line and prints its matches as
`<authority>:<code> <confidence>` separated by spaces, an unregistered compound CRS as
`<authority>:<horizontal code>+<vertical code> <confidence>`, a BoundCRS as
`BoundCRS of <authority>:<base code> <confidence>` and any other CRS without an identifier as
`un-identified CRS <confidence>`, as projinfo does, `none`, or `error <message>`. It
identifies with `OperationAuthority::Epsg`.

Deprecated CRSs take part as in PROJ: a name search lists them after the current CRSs and
stops at the first one when a current CRS matched, so a CRS named only by deprecated EPSG
CRSs, such as Cote d'Ivoire (EPSG:4226), is identified at 100, and the searches by datum
and ellipsoid skip them.

## Labelling a CRS with EPSG codes as GDAL does

`Crs::auto_identify_epsg()` returns a copy of the CRS with the EPSG identifiers GDAL 3.12.4's
`OGRSpatialReference::AutoIdentifyEPSG` sets, and the definition unchanged. A geographic CRS,
or the base CRS of a projected CRS, that has no identifier and whose first axis points north
gets the code of the first proj.db geographic 2D CRS of its WKT1 name when that CRS is an EPSG
one, else 4326, 4322, 4269 or 4267 when its name or datum name mentions WGS 84, WGS 72, NAD83
or NAD27, else its EPSG datum code minus 2000 on a Greenwich prime meridian. A projected CRS
without an identifier then gets the code of a UTM zone on EPSG:4326, 4322, 4267 or 4269, or
EPSG:3995 or 3031 for polar stereographic at 71° on EPSG:4326. The names and parameters are
read from the CRS's WKT1 GDAL nodes, as GDAL reads them. A CRS where nothing matches comes
back unchanged.

`examples/auto_identify_batch.rs` reads one PROJJSON per stdin line and prints
`<geographic code> <projected code>`, `-` for a missing one, or `error <message>`.

## Choosing an operation between two CRSs

`operation_factory::CandidateOperations::new(source, target)` takes two `iso19111::Crs` and
`from_epsg(source_code, target_code)` two EPSG codes. It lists the candidate operations
PROJ 9.9.1's `proj_create_crs_to_crs` builds with no options, ported from
`coordinateoperationfactory.cpp`: registry operations in both directions, PROJ's own
operations between EPSG CRSs, concatenated operations, pivots through other CRSs, the
geographic offset PROJ falls back on, ordered as `filterAndSort` orders them. Vertical,
compound and engineering CRSs follow `createOperationsVertToVert`, `createOperationsVertToGeog`,
`createOperationsCompoundToGeog` and `createOperationsCompoundToCompound`: geoid model
operations, a vertical CRS through another one of its datum, geographic 2D CRSs promoted to
3D, and between compound CRSs the vertical operation run at the longitude and latitude of its
interpolation CRS, which PROJ builds as a PROJ-based operation and projicio holds as
`CoordinateOperation::ProjBased`. Its inverse keeps the `steps` of the operation as built and
sets `inverse`, which runs them backwards, as `PROJBasedOperation::inverse` does. An operation
from proj.db whose grid is not registered is left out of the list, as `cs2cs` with PROJ's
shipped proj.ini leaves out an operation whose grid is missing. `Transform` is built on it.

`convert([x, y, z])` takes and returns coordinates in each CRS's own axis order and units
(EPSG:4326 is latitude first, EPSG:4807 is in grads). It picks the operation `proj_trans`
picks at that point: the most accurate one whose area of use holds the point, the next one
when it fails, and the first operation that needs no grid when none applies, wherever its
area of use is. That answer can come from a ballpark operation, which for the geographic
offset keeps latitude and longitude, as `cs2cs` answers. A 2D CRS's third coordinate is a
height that a datum shift keeps, as PROJ's push and pop of the height does.

`Transform::explain(point)` returns an `OperationChoice` for one point: `chosen`, the operation
`convert` runs there, with its name, authority code, the authority codes of its steps,
accuracy in metres and whether it is a ballpark operation, and `skipped`, the operations more accurate than it whose area of use holds
the point and which are left out because a grid they need is not registered, most accurate
first. A concatenated operation such as EPSG:27700 to EPSG:4326 has no code of its own, and its
step codes, `INVERSE(EPSG):19916` and `EPSG:1314`, name the transformation it runs. Each
skipped operation lists its missing grids under their CDN name, with the CDN URL
where proj.db has one. At London, EPSG:4277 to EPSG:4326 runs EPSG:1314, OSGB36 to WGS 84 (6),
2 m, and skips OSGB36 to WGS 84 (9), 1 m, which needs `uk_os_OSTN15_NTv2_OSGBtoETRS.tif`. It
raises where `convert` raises. PROJ has no call for this. The CLI prints the same report to
stderr with `transform --explain`, and the wasm bindings return it from `explain_operation`.

`with_options(source, target, options)` takes a `CrsToCrsOptions`, the two options of
`proj_create_crs_to_crs_from_pj` that change which answer comes back.
`CrsToCrsOptions::default()` is PROJ with no option given and PROJ's shipped proj.ini, which
sets `only_best_default = off`. `allow_ballpark: false` is `ALLOW_BALLPARK=NO`,
`cs2cs --no-ballpark`: every operation that is or contains a ballpark transformation is left
out of the candidates, so a pair with only ballpark operations, or only operations whose grid
is missing, raises `Error::NoOperation` when it is built. `only_best: true` is
`ONLY_BEST=YES`, `cs2cs --only-best`: grids proj.db knows on the CDN count as available while
the list is built, so an operation whose grid is not registered stays a candidate. When every
candidate that can run is a ballpark operation, the list is built again leaving out operations
whose grid is missing. If an area of use in that list converts to both CRSs, the ballpark
candidates are dropped and the whole list is appended, its own ballpark operation included. A
pair with one candidate raises when it is built if that operation cannot run, and `convert`
raises with the best operation's error when that operation fails at the point, a missing grid
included, with no retry and no fallback. The fallback on an operation that needs no grid still
runs when no area of use holds the point.

Time-dependent operations are candidates with or without an epoch, as in PROJ.
`at_epoch(source, target, epoch)` takes the epoch in decimal years and the default options.
Without an epoch a time-dependent Helmert runs at its reference epoch, and the operations
that need a coordinate time raise at each point, so `convert` tries the next candidate as
`proj_trans` does. With an epoch, the candidates are the ones `cs2cs` builds for the two CRSs,
since an epoch in its fourth input column changes the coordinate and not the search. The epoch
reaches every step of the operation `convert` runs, as `proj_trans` passes the coordinate's
time to each pipeline step: the time-dependent Helmert methods (1053 to 1058) evaluate their
rates at it, and the other steps ignore it. The time-specific Helmert methods (1065, 1066)
run with no coordinate epoch or at their reference epoch and raise at any other, where PROJ 9.9.1
writes no pipeline for them. PROJ sorts an operation it
cannot write as a PROJ string after every one it can, so another candidate, often the ballpark
one, converts the point.

The velocity grid and deformation model methods run as `singleoperation.cpp` writes them,
ported from `deformation.cpp` and `defmodel.cpp`, on PROJ's GeoTIFF velocity grids
(`east_velocity`, `north_velocity` and `up_velocity` in millimetres per year) and JSON
deformation model master files from the grid store. Geographic3D Offset using NEU velocity
grid (1114) and Vertical Offset using NEU velocity grid (1113) apply the velocities over the
years between the anchor epochs of the two datums. Position Vector and Geocentric translations
with NEU velocities (1143), Geocentric translations using NEU velocity grid (1144) and
Geocentric translations by grid with NEU velocities (1142) run between geocentric CRSs, and
1144, like 1143 without a source epoch, counts years from the coordinate epoch and raises
without one. The New Zealand Deformation Model (1079) runs `defmodel` inverted at the
coordinate epoch and raises without one, so without an epoch `convert` falls back as
`proj_trans` does. A deformation model master file registers under its name like a grid, and
`register_from_directory` also registers its component grids from the same directory. A
`+proj=defmodel` step on a model whose `definition_crs` is a projected CRS runs in that CRS's
units and adds the offsets to the easting and northing. The New Zealand Deformation Model
method raises on such a model, as PROJ's pipeline.cpp raises for its radian unitconvert step
beside a defmodel step in projected units. A PROJ string deformation step also reads `+xy_grids` and
`+z_grids`, the horizontal velocities from a CTable2, NTv1, NTv2 or GeoTIFF horizontal shift
grid and the vertical ones from a GTX or GeoTIFF vertical grid. Its `+grids`, like an
xyzgridshift step's, is a list read as `grids.cpp` reads it: each point takes the first grid
that covers it, a leading `@` skips a grid that is not registered, and `null` gives no shift.
A deformation step whose list registers no grid fails every point as outside the grid, and an
hgridshift step whose list registers no grid passes every point through, as PROJ does.

Point motion operations (1141 NTv2_Vel, 1139 Gravsoft) run between two coordinate epochs:
`CandidateOperations::between_epochs(source, source_epoch, target, target_epoch)` searches as
`proj_create_crs_to_crs` does between two CoordinateMetadata, which `cs2cs` builds for
`"EPSG:8254@2010" "EPSG:8254@2020"` or `--s_epoch` and `--t_epoch`. A CRS that is neither
dynamic nor of a datum with point motion operations raises, as `CoordinateMetadata::create`
refuses it. When the epochs differ and both datums have the same point motion operations,
the candidates are each one renamed `... from epoch 2010 to epoch 2020`, chained to the
source and target CRSs, and the ballpark operation. PROJ writes `set +v_4` with the rounded
source epoch before the steps, so time-dependent operations run at the source epoch:
`EPSG:9000@2025` to `EPSG:8999@2025` runs the time-dependent Helmert at 2025.0. A point
motion operation without epochs, and the INADEFORM (1086) and BGN (1120) methods, raise, as
PROJ writes no pipeline for them. A chain through an intermediate CRS between two compound
CRSs, or to a geocentric CRS, searches its first half at the source epoch and its second at
the target epoch, as PROJ does, so `EPSG:8255+20035@1997` to `EPSG:4326+5773@2010` goes from
the compound CRS to NAD83(CSRS)v7 3D through NAD83(CSRS)v3 at 1997. The horizontal steps
around a vertical transform between two compound CRSs, and the chains through the other
compound CRS's geographic 3D CRS, are searched without epochs, as in PROJ.

`create_operations(source, target, &context)` returns the sorted list for an
`OperationContext`, the subset of PROJ's `CoordinateOperationContext` its tests use.
`examples/candidate_operations_batch.rs` reads `from to x y [z [epoch]]` lines as
`examples/transform_batch.rs` does, builds with `at_epoch` for a line with an epoch or with
`EPSG:a@epoch` on one CRS, and with `between_epochs` for `EPSG:a@epoch` on both CRSs, as
`cs2cs` reads them, and
converts with `convert`, so `tools/proj-agreement/compare.py --projicio-bin` scores it. Both
examples take an optional grid directory as their first argument and, before building,
register the grids found there of every operation `crs_to_crs_operations` lists for the line
with known grids counted as available, the list `CandidateOperations` starts from, which
`compare.py --proj-data` passes. `CandidateOperations` reads the grids of its candidates when it
is built, so one built before its grids are registered refuses a pair with a vertical CRS alone,
and drops the candidates that need a grid when every candidate is a ballpark one. The
examples answer as `cs2cs` does only when the directory holds every grid proj.db knows: with
no runnable non-ballpark candidate PROJ lists again discarding missing grids, and that list
can reach operations through pivots the first one stops short of, whose grids nobody
registers.

A pair with a vertical CRS alone, such as EPSG:4979 to EPSG:5703, raises unless exactly one
operation exists and runs on the registered grids, as `proj_create_crs_to_crs` finds no
geodetic CRS to place the others.
`CandidateOperation::from_registry(OperationCode)` builds one registry operation, whose
`convert(point)` runs it on the registered grids, `at_epoch(epoch)` gives it the coordinate
epoch a time-dependent operation needs, and `OperationCode::parse` reads
`PROJ:<code>` or an EPSG number. `examples/epsg_operation_batch.rs` reads `forward|inverse <EPSG operation code or
PROJ:<code>> <grid directory> <x> <y> <z> [epoch]` lines in the source
CRS's own axis order and units (longitude and latitude in degrees for a vertical source),
registering the operation's grids from the directory, and prints `x y z` or `error`.

`CoordinateOperation::to_projjson` writes a PROJ-based operation as PROJ does, a
`Transformation` whose method is named "PROJ-based operation method (approximate): " and
the PROJ string `proj_string_text` gives, with no parameters, accuracy, usage or identifier.
It raises where `proj_string_text` raises.

A vertical CRS or datum without an identifier is looked up by name as
`createOperationsVertToGeog` and `findCandidateVertCRSForDatum` do, through
`createObjectsFromNameEx`'s search of proj.db's vertical CRS and vertical datum names of every
authority, deprecated rows and aliases included (`data/crs_and_vertical_datum_names.tsv`, embedded),
where a deprecated row after a current one ends the search. A single match equivalent to it,
deprecated or not, goes on as in PROJ, so a vertical CRS named Yellow Sea on the datum Yellow
Sea 1956 resolves to the deprecated EPSG:5704. Without one, the search falls through to the
database results and the ballpark operation. A BoundCRS of
a vertical CRS to a geographic CRS runs through its hub as `createOperationsBoundToGeog` does,
and its GravityRelatedHeight to Geographic3D transformation runs as a forward `vgridshift`.
A compound CRS whose horizontal component is a BoundCRS of a projected CRS goes through its
geographic base, and a BoundCRS horizontal component whose base is the target's and hub the
interpolation CRS goes back to the target through the inverse of the same operations. Between
two compound CRSs, BoundCRS components follow `createOperationsCompoundToCompound`: two pairs
of BoundCRS components with the same horizontal hub and other vertical components go through
that hub in 3D, a BoundCRS horizontal component whose hub is the other horizontal component
goes through that component in 3D, and the hub of BoundCRS horizontal components is the
interpolation CRS of a vertical transform that has none, as is the target's geographic CRS
when only the source horizontal component is a BoundCRS and its hub is that CRS.

A geographic, projected or compound CRS is resolved as `CRS::getResolvedCRS` does before the
search: through its first identifier, or by name in the same table when it has none. A match
equivalent to it replaces it in the search, so a WKT or PROJJSON CRS without identifiers
named NAD27 lists the operations of EPSG:4267, and `EPSG:5513+8357` resolves to
`PROJ:S_JTSK_BALTIC_HEIGHT` and finds its PROJ string operation from ETRS89 3D, as a
compound CRS carrying the PROJ identifier does. A CRS without usage takes the extent of the
match, equivalent or not, and a compound CRS without usage takes the intersection of its
components' extents, so a WKT1 PROJCS with an EPSG identifier and no extent filters the
candidates by the registered extent. A CRS whose name or identifier finds an ESRI, IGNF,
IAU_2015 or OGC CRS resolves to it as to an EPSG one, so a PROJJSON CRS without identifiers
named GCS_Graciosa_Base_SW_1948 lists the ESRI operations of ESRI:37241, as projinfo does.
The search compares CRSs without proj.db's datum aliases, as PROJ does where it passes no
database, so a CRS without identifiers named IGb20 stays on its datum though proj.db gives
that name to EPSG:10178 too. The lookup of a datum's CRSs and the test for one datum on both
sides use the aliases.

Inside the search, a geographic, projected or vertical CRS left without an identifier the
registry holds is looked up by name as `buildCRSIds` does, and a single match equivalent to it
gives the registry code the database searches use. So a projected CRS without identifiers
under a name proj.db does not hold, on a base CRS named Cadastre 1997, lists EPSG:4290 to WGS
84 from EPSG:4475, as projinfo does. A geographic CRS whose datum is named unknown is not looked
up, and the outcome is kept by table and name for the rest of the search. Identifiers of every
authority the registry holds give codes, in the order the CRS lists them.

The registry searches (`findOpsInRegistryDirect` and `findsOpsInRegistryWithIntermediate`)
take the EPSG, PROJ, NKG, ESRI, IGNF, IAU_2015 and OGC CRSs, with the authorities proj.db's
`authority_to_authority_preference` gives for the two ends, which the registry embeds, and
every authority where it gives none. So ESRI:37241 to EPSG:4326 lists the ESRI Helmert
transformations, IGNF:TAHAAG to IGNF:RGPFG the IGNF one, OGC:CRS84 to EPSG:4326 the PROJ axis
order reversal, EPSG:7789 to 7922 goes through NKG:ETRF14, EPSG:7789 to 4258 joins
NKG:ITRF2014_TO_NKG_ETRF14 and NKG:ETRF14_TO_NO on the NKG_ETRF14 datum, and
PROJ:S_JTSK_BALTIC_HEIGHT to EPSG:8360 goes through ETRS89 3D, as projinfo does. The datum
pivot (`createOperationsWithDatumPivot`) lists the candidate CRSs of a datum in every
authority, unless the CRS has a single identifier of the datum's authority, which restricts
them to it as `findCandidateGeodCRSForDatum` does, and makes a single pass between two IGNF
CRSs. The lists of CRSs sharing a datum (`GetListCRSWithSameDatum`) take every authority. The
step to a candidate CRS of the source datum in `findsOpsInRegistryWithIntermediate` is
searched without epochs, as in PROJ.

A geodetic datum without an identifier is looked up by name as `createGeodeticCRSFromDatum`
does, through proj.db's geodetic datum names and aliases of every authority. A single
match equivalent to the datum gives the candidate CRSs of the datum pivot, of the searches
through an intermediate CRS and of the point motion search. So a geographic CRS without
identifiers named NAD27 renamed, on a datum named North American Datum 1927, lists the 78
NAD27 to WGS 84 transformations to EPSG:4326, as projinfo does, and one renamed from
ESRI:37241 lists the ESRI operations through the ESRI datum D_Graciosa_Base_SW_1948.

An error building the registry CRS an identifier or a name finds, in `getResolvedCRS`,
`buildCRSIds` and the projected CRS check of `createFromCoordinateReferenceSystemCodes`,
leaves that CRS out and the search goes on, as PROJ's `catch` does.

Left out: a compound CRS as a target of a BoundCRS finds no operation.
The sort counts the steps of an operation's PROJ string as PROJ does, velocity grid, point
motion and deformation model steps included whether or not their grids are registered, and
an affine step beside its inverse counts as none. An operation with an xyzgridshift step
counts as none in both, so its ties fall back to the name order.
