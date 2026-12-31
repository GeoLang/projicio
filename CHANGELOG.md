# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

- 2026-12-31: `projicio-wasm` exports `metres_per_projected_unit`, the unit of a projected CRS.
- 2026-12-23: `projicio adjust` and `adjustNetwork` take grid or ground measurements, and the choice
  is required. Ground distances are reduced by the grid scale and elevation factor of their line, and
  angles, directions and geodetic azimuths by the arc-to-chord correction.
- 2026-12-23: `ProjectedGrid::arc_to_chord_radians` returns the t - T correction of a line on any
  conformal projection.
- 2026-12-23: `projicio traverse --adjust least-squares`, `compute_traverse` and
  `AdjustmentRule::LeastSquares` adjust a traverse by least squares from standard errors for distances
  and directions.
- 2026-12-23: `projicio adjust` adjusts a survey network by least squares from a STAR\*NET data file,
  with the chi-squared test, error ellipses, redundancy numbers and a flag on suspect measurements.
  projicio-wasm exports `adjustNetwork`, and `projicio-survey` has `Network` and `StarNetFile`.
- 2026-12-23: `Transform::from_saved` raises for a compound CRS with fewer than two components or
  components that cannot be combined, and for a coordinate system with a wrong number of axes. Some
  of these panicked.
- 2026-12-23: `+proj=unitconvert +t_in=yyyymmdd` converts dates far in the future at once, and raises
  for dates past 2^53 and for a point without a time, where it did not return.

## [0.10.0] - 2026-12-23

- 2026-12-23: `Transform::from_saved` raises where the text with its shared objects written out is
  longer than 1000 times the text or than 1 GB, or where objects nest more than 64 deep. A few KB
  of text could use all memory or overflow the stack.
- 2026-12-23: `+proj=interrupted` raises for a single `+gores` above 360, which allocated that many
  gores.
- 2026-12-23: `horizontal_shift_grid::proj_directories` is public and returns the folders searched
  for PROJ grids.
- 2026-12-23: `cargo bench -p projicio-core --bench approximation_grid` times the approximation grid
  against `convert` and `convert_in_place`.
- 2026-12-22: `read_legal_description` no longer gives a new curve the turn or radius of the curve
  before it, and returns the clause as `Unread`. "Along said curve" and "continuing along the
  curve" still take them.
- 2026-12-22: `projicio-survey`, a new crate, computes traverses from bearings, distances and
  curves: misclosure, closure ratio, compass and transit rule adjustment, and area with curved
  sides, or the two sides that cross when the boundary crosses itself. It reads and writes Esri traverse files. `projicio traverse` checks one in a terminal, and
  projicio-wasm's `compute_traverse` plots a deed in a projected CRS.
- 2026-12-22: `projicio-survey` has the grid scale, convergence and elevation factor of a line, reads
  and writes legal descriptions, finds the crossings of directions and distances, and converts
  courses to and from ArcGIS's COGO fields. projicio-wasm takes ground distances and a bearing
  rotation, and exports `read_description`, `write_description`, `intersect_loci`,
  `courses_from_cogo_fields` and `courses_between_points`.
- 2026-12-22: A BoundCRS of a geographic or projected CRS with a geocentric hub runs its
  transformation, which was ignored, as PROJ ignores it. A Helmert between a geographic 2D CRS
  and a geocentric one no longer replaces the geocentric Z, or the height, with the third input
  coordinate.
- 2026-12-22: A saved transform writes each repeated object once and is version 2, so
  EPSG:4326 to EPSG:32618 is 8.9 KB instead of 81 KB. Version 1 raises.
- 2026-12-22: The build without the `registry` feature no longer embeds `esri_names.tsv`, so
  `projicio_wasm.wasm` is 3.7 MB there instead of 5.0 MB.
- 2026-12-22: `CoordinateMetadata::from_user_input` reads a CRS with a coordinate epoch, such as
  `EPSG:7912@2010`.
- `Transform::to_saved` and `Transform::from_saved` write and load a transform that converts bit
  for bit as the original, and the `registry` feature, on by default, can be turned off to build
  projicio-core and projicio-wasm without the embedded EPSG registry. `projicio save-transform`
  and `projicio transform --saved` write and run one.

## [0.9.0] - 2026-12-19

- 2026-12-19: Ported from PROJ 9.9.1, with the EPSG Dataset v13.108 from its proj.db.
- 2026-12-19: Breaking. Between a geographic 3D CRS and a vertical CRS, x and y are in the
  geographic CRS's normalized order at both ends, so EPSG:4979 to EPSG:5773 takes and returns
  longitude first, where it took and returned latitude first. An engineering CRS whose first axis
  points north, such as EPSG:5801, has its first two axes swapped as a geographic CRS's are.
- 2026-12-19: A BoundCRS or PROJJSON holding an inverse Helmert, such as EPSG:6990
  `--boundcrs-to-wgs84`, writes the negated Helmert, where it wrote the forward parameters.
- 2026-12-19: Krovak's inverse is right when the false easting and northing differ, and the
  ellipsoidal Orthographic inverse is right with an azimuth or scale factor. The spherical
  Transverse Mercator keeps its precision near the equator. Engineering CRSs with a registered
  transformation to another CRS chain through it, as EPSG:11378 to EPSG:4277 does through
  EPSG:11388 and EPSG:27700. WKT1 ESRI writes the spherical Lambert Azimuthal Equal Area methods
  with ESRI's names.
- 2026-12-19: `Transform::convert_in_place` converts a slice in place, and
  `Transform::convert_in_place_on_threads` splits it over threads. The threaded one is not
  compiled for `wasm32-unknown-unknown`.
- 2026-12-19: The batch methods convert four points at a time with SIMD where the operation is a
  single exact Transverse Mercator, Lambert Conic Conformal or Mercator conversion, in either
  direction. The result is within 10 nm of `convert`'s. `CrsToCrsOptions::simd_batches`, on by
  default, turns this off.
- 2026-12-19: `UnitOfMeasure::year`, `metre_per_year`, `arc_second_per_year` and
  `parts_per_million_per_year` give the EPSG units of those names.
- 2026-12-19: A projected CRS with East and West axes, or North and South axes, is refused, as
  PROJ's axisswap refuses it. Its conversions gave a wrong answer.
- 2026-12-19: `Transform::new` and `Transform::with_options` read a CRS with a coordinate epoch,
  such as `EPSG:7912@2010`, as `cs2cs` does. With an epoch on one CRS the operations run at that
  epoch, and with epochs on both they run as `Transform::between_epochs`.
- 2026-12-19: `+proj=tmerc +algo=auto` runs Poder/Engsager at every longitude. The
  `+proj=wintri` inverse raises for a point that has not converged, and the `+proj=imw_p`
  inverse returns a point that converges on its thousandth step. The guide lists how PROJ
  differs.

## [0.8.0] - 2026-12-17

- 2026-12-17: geolang-geotiff-reader is at 0.3. `GeoKey`, `GeoKeyDirectory` and `GeoKeyValue`,
  which projicio-core re-exports, are that version's types, so a crate that passes them to
  projicio needs geolang-geotiff-reader 0.3 too.

## [0.7.0] - 2026-12-17

- 2026-12-17: Security. After `search_proj_directories()`, a grid name with a directory in it,
  such as `+nadgrids=/etc/passwd` or `+nadgrids=../a.gsb`, is not opened. A server that takes a
  PROJ string from its callers could be made to read any file. `register_file` and
  `register_from_directory` take any path as before.
- 2026-12-16: `Crs::from_proj_string` reads `+proj=topocentric` as a projected CRS with
  topocentric East, North and Up axes on a geocentric CRS, and `+proj=merc +R_C` as Mercator
  (Spherical), where it refused both. A topocentric CRS in feet, or with its origin as `+lon_0`,
  `+lat_0` and `+h_0`, converts correctly where PROJ does not.
- 2026-12-16: `Crs::from_proj_string` reads `+geoidgrids`, with `+geoid_crs` and `+vunits`, as a
  compound CRS whose vertical CRS is bound to EPSG:4979 or the horizontal CRS by the geoid grid,
  where it refused it.
- 2026-12-16: `+proj=horner` runs in both directions, real and complex polynomials alike, so every
  operation of PROJ's `pj_list.h` now runs. `+proj=molobadekas +exact` rotates by the exact matrix,
  where it raised, and `+exact=F` on it and on `+proj=helmert` counts as no `+exact`.
- 2026-12-16: A pipeline takes a quoted value with spaces, such as `+grids="a b.gsb"`, where it
  raised. A value with a tab or `;` is written with quotes, so it reads back as one value.
- 2026-12-16: Operations between a CRS that keeps its PROJ string, such as `+proj=longlat
  +lon_0=10`, and a compound CRS, a rotated pole CRS or web mercator in a unit other than the metre
  run, where they raised. Web mercator in such a unit writes its `EXTENSION["PROJ4",...]` in WKT1
  GDAL, which it left out.
- 2026-12-16: `+init=epsg:<code>` of a compound CRS reads with other parameters and runs as a
  pipeline step, where it raised. That of a vertical CRS raises `InvalidOpMissingArg`, as `cct` does.
- 2026-12-16: A seven-value TOWGS84 in WKT1 or `+towgs84` whose values are those of an EPSG Coordinate
  Frame transformation has its rotation signs reversed, as PROJ does with its database. The values
  were used as given, which is 15 m off for EPSG:1024's at 13E 47N.
- 2026-12-16: A geographic 3D CRS converts to one with another height unit on the same ellipsoid,
  where it raised. PROJ changes the height alone when the angular unit differs too, and projicio
  converts both.
- 2026-12-16: A compound CRS whose horizontal and vertical components are both BoundCRSs, as
  `+towgs84` with `+geoidgrids` makes, converts to a geographic CRS of another datum, and to
  another such compound CRS through their hub, where it raised.
- 2026-12-16: A WKT geoid model without an identifier is found by name, such as `GEOID18`, or by grid,
  such as `PROJ us_noaa_g2018u0.tif`, and a vertical datum without an identifier may have the name of
  a datum ensemble, such as DVR90's. Both raised.
- 2026-12-16: Between two coordinate epochs, a geocentric and a geographic CRS of one datum with point
  motion operations list PROJ's ballpark operation after the velocity grid one, as EPSG:8253 to
  EPSG:8254 does, where the search raised.
- 2026-12-16: WKT reads a datum ensemble without members, taking them from the registry by name, and
  WKT and PROJJSON read a conversion whose name and method both start with "Inverse of " as the
  inverse conversion. WKT raised for both, and PROJJSON kept the inverse's name and method as given.
- 2026-12-16: `Crs::identify_in` compares every kind of operation, where it raised for a BoundCRS with a
  PROJ string or point motion operation among its candidate's. `proj_string_text` of an operation
  PROJ writes no string for raises `Error::UnsupportedProjString` with the reason, such as the
  missing grid file, where it raised `Error::UnsupportedCrs` saying it was not ported.
- 2026-12-17: `registry::geoid_model_operation_codes` gives the operations of a geoid model by name,
  from proj.db's geoid_model table. Registry format version 15, with the new section
  `SECTION_GEOID_MODEL`.
- 2026-12-17: WKT reads a vertical CRS whose datum has an `EXTENSION["PROJ4_GRIDS",...]`, alone or in
  a compound CRS, as a BoundCRS by that geoid grid to the horizontal CRS in 3D or EPSG:4979, and
  WKT1 GDAL writes such a BoundCRS, also one from PROJJSON or `+geoidgrids`, with that extension.
  WKT1 ESRI writes it without the grid when its hub is WGS 84. All of these raised.
- 2026-12-17: A geoid model with an identifier of any authority, such as IGNF, is looked up as an
  operation of that authority, where all but EPSG raised, and one with a conversion's code gives no
  operation, where it raised. EPSG, ESRI and PROJ are read in any case in a URN, as
  `urn:ogc:def:crs:epsg::4326`, where it raised.
- 2026-12-17: `ProjPipeline` reads `+title=` as PROJ does, where it raised: a title at the start may
  have several words without quotes, and one after `+proj=pipeline` or in a step is a parameter of it.
- 2026-12-17: A compound CRS on a projected CRS that keeps its PROJ string converts when several
  operations are found, such as to EPSG:4267, and a conversion step to such a CRS in a concatenated
  operation is written as projinfo writes it. Both raised.
- 2026-12-17: The registry has proj.db's two NRCAN operations, NAD83(CSRS)v7 to CGVD28 height, so
  `NRCAN:HT2_1997_NAD83CSRSV7` builds and runs, where it raised. Registry format version 16, with
  the authority of an authority code in three bits.
- 2026-12-17: A vertical CRS or vertical datum without an identifier whose name finds only a
  deprecated one, such as `Yellow Sea` (EPSG:5704) or `D_Bermuda_2000`, lists its operations as PROJ
  does, where the search raised `Error::UnsupportedCrs`.
- 2026-12-17: EPSG's deprecated coordinate operations build and run from their code, such as
  EPSG:1087, where they raised. The operation search never lists them, as in PROJ. Registry format
  version 17, with the new section `SECTION_DEPRECATED_OPERATION`.
- 2026-12-17: Temporal, parametric, derived engineering, derived temporal and derived parametric CRSs
  read from and write to WKT2 and PROJJSON, alone and in a compound CRS, where they raised. `Crs`
  has a variant for each, and a derived engineering CRS converts to and from its base CRS.
- 2026-12-17: WKT reads an operation's VERSION, kept as `Transformation::operation_version` and
  written back in an ABRIDGEDTRANSFORMATION, and a quoted parameter value, as
  `ParameterValue::Text`. Both raised.
- 2026-12-17: WKT writes a TIMEEXTENT date without quotes when it starts with a digit and has no
  space, as PROJ does, where `2013-W02` was quoted. Engineering datums named `unknown` and
  `unnamed` are equivalent.
- 2026-12-17: A BoundCRS on a geographic 2D CRS converts heights to and from a geocentric CRS through its
  Helmert transformation, as PROJ does, where the height was kept as it was, 35 m off at 40N 100W
  for a translation from Clarke 1866. A Molodensky-Badekas transformation keeps the height only when
  its method is of the geographic 2D domain. From a BoundCRS to its hub CRS in 3D the search gives
  the BoundCRS's transformation alone, as projinfo does.
- 2026-12-17: WKT2 and PROJJSON read and write an affine coordinate system, where they raised.
- 2026-12-17: `OGC:AnsiDate`, `OGC:JulianDate` and `OGC:UnixTime` build their temporal CRSs, and
  `OGC:84` builds `OGC:CRS84`. All four raised.
- 2026-12-17: The operation search compares CRSs without proj.db's datum aliases where PROJ does, so a
  CRS without an identifier named `IGb20` or `GCS_WGS_1966` is no longer replaced by EPSG:10178 or
  EPSG:4760. EPSG:11005 and EPSG:11398, whose steps meet only through an alias, raise as in PROJ.
- 2026-12-17: Candidate operations with the same PROJ string and area are listed once, as PROJ does,
  where NAD83(CSRS)v2 to WGS 84 and others listed both. The PROJ string of an axis order reversal has
  no height unit, and its inverse keeps the name `axis order change`.
- 2026-12-17: A datum ensemble named as its datum, such as World Geodetic System 1984, counts as that
  datum. A superseded operation stays listed when one of its replacements is not found, and the pivot
  search from an OGC or IAU_2015 CRS leaves out ESRI operations, all as in PROJ.
- 2026-12-17: The operation search compares datum publication dates as PROJ does, so ETRS89-SVN [D96] to
  ETRS89-HRV [HTRS96] no longer lists operations through MGI 1901, nor RGF93 v2 in longitude, latitude
  order to ETRS89 those through NTF (1895). `DatumRecord` and `NkgDatum` have proj.db's
  `publication_date`, in registry format version 18.
- 2026-12-16: The guide lists every case where projicio differs from PROJ 9.9.0, under "Differences
  from PROJ".

## [0.6.2] - 2026-12-14

- 2026-12-14: `horizontal_shift_grid::search_proj_directories` makes grids in PROJ's search
  directories available without registering them: the user writable directory, then
  `PROJ_DATA` or `PROJ_LIB`, else `/usr/share/proj` and `/usr/local/share/proj`. A grid found
  there counts as available when candidates are picked, as `pj_open_lib` finds it, and is read
  when an operation first uses it.
- 2026-12-14: A UTM conversion from an EPSG code, such as that of EPSG:32633, takes its central
  meridian from the zone as `+proj=utm` does in tmerc.cpp, `(zone + 0.5) * PI / 30 - PI`, since
  conversion.cpp writes a UTM conversion as `+proj=utm +zone`. It took the origin longitude in
  degrees, 5 ulps away for zone 33, so eastings differed from PROJ's by about 1.3e-9 m and
  northings by 1 ulp. EPSG:4326 to EPSG:32633 now equals `cs2cs` and GDAL's osr bit for bit.

## [0.6.1] - 2026-12-13

- 2026-12-13: `iso19111::datum::datum_name_from_wkt1` is public. It names a WKT1 datum as
  PROJ's `proj_create_geographic_crs` does, which GDAL's `SetGeogCS` reaches. It searched EPSG
  datums only, where PROJ searches every authority in canonical name order, so
  `Pico_De_Las_Nieves` kept its name where PROJ gives `Pico de las Nieves 1984`. GeoTIFF
  geokeys read through it.

## [0.6.0] - 2026-12-13

- 2026-12-13: the registry carries proj.db's `deprecation` rows for geodetic, projected,
  vertical and compound CRSs, 1467 of them, and `registry::non_deprecated_crs` returns the
  replacements of a deprecated CRS as PROJ's `DatabaseContext::getNonDeprecated` gives them,
  the rows PROJ is the source of first. GDAL's `importFromEPSGA` takes a deprecated CRS's
  replacement where there is exactly one. Registry format version 14, with the new section
  tag 33. The blob grows from 2.75 MB to 2.76 MB.

## [0.5.0] - 2026-12-12

- 2026-12-12: the registry carries proj.db's scope for every area of use and the remarks of
  EPSG CRSs, so WKT2 and PROJJSON of an EPSG object write PROJ's `SCOPE` and `REMARK` where
  they wrote `SCOPE["unknown"]` and no remarks. Registry records replace `extent_codes` with
  `usages`, each a `Usage` of an `ExtentCode` and a scope, and `CrsDefinitionRecord` has
  `remarks`. Registry format version 13. The authority factory's PROJJSON equals projinfo
  9.9.0's byte for byte for all 19,285 objects of the authority-factory proof, scope and
  remarks included. The blob grows from 2.61 MB to 2.75 MB.

## [0.4.0] - 2026-12-11

- 2026-12-11: `Crs::to_geokeys` returns `Option<GeoKeyDirectory>`, `None` where GDAL writes no
  geokeys and keeps the CRS in the `.aux.xml`: a codeless projected 3D CRS, and a codeless
  projected CRS with no WKT1 form such as Equal Earth, which it refused. A projection with no
  GeoTIFF projection code, such as Mollweide or Krovak, is written as GDAL writes it, an
  `ESRI PE String = ` citation under a user-defined model type, where it was refused. Against
  GDAL 3.13.3 on PROJ 9.9.0, the geokeys proof writes 12,637 of 12,638 files, where it wrote
  12,556 and refused 82: GDAL reads the 30 ESRI PE strings as the CRS it reads from its own
  file, and writes no geokeys for the 51 CRSs projicio gives none.

## [0.3.0] - 2026-12-10

- 2026-12-10: projicio-core is on geolang-geotiff-reader 0.2, so the `GeoKey`, `GeoKeyDirectory` and
  `GeoKeyValue` it re-exports are 0.2's.

- 2026-12-09: projicio is licensed under AGPL-3.0-or-later, was MPL-2.0, and projicio-core under
  `AGPL-3.0-or-later AND Apache-2.0 AND BSD-3-Clause AND MIT`. `deny.toml` allows AGPL dependencies again.

## [0.2.1] - 2026-12-08

### Added

- 2026-12-08: `tools/proofs` holds the 18 proofs that compare projicio with PROJ 9.9.0, and
  with GDAL where GDAL is the reference, over the whole registry, and `tools/proofs/run.sh`
  runs them against a PROJ install. The README says projicio is a port of PROJ 9.9.0 and lists
  each proof's result, and the guide and the site give the current agreement scores.

### Fixed

- 2026-12-08: The published crates hold LICENSE and the README, and projicio-core the license
  texts under LICENSES of the code it ports, which the 0.2.0 crates left out. The crates have
  keywords and categories, and the README names the EPSG Dataset terms of use.

## [0.2.0] - 2026-12-08

### Added

- 2026-12-08: A DerivedGeographicCRS or DerivedGeodeticCRS on a DerivedGeographicCRS or
  DerivedGeodeticCRS base reads from PROJJSON, where it raised, and writes PROJJSON, WKT2:2019
  and WKT2:2015 as projinfo does, the WKT writing the base as a plain BASEGEOGCRS or
  BASEGEODCRS. Operations go through the base as createOperations does. proj writes a pole
  rotated base CRS ahead of the conversion as the inverse of its deriving conversion, which
  cancels the deriving conversion before it, so a GRIB pole rotation on a netCDF pole rotation
  of WGS 84 runs `+inv +proj=ob_tran` on the WGS 84 degrees as projinfo and cs2cs do.
  Geographic/geocentric conversions to or from a DerivedGeodeticCRS, or a DerivedGeographicCRS
  other than a pole rotation, raise "cannot be exported to PROJ string" as crs.cpp does.
- 2026-12-08: `Crs::from_proj_string` reads `+proj=<projection> +geoc` as a projected CRS on
  the spherical planetocentric CRS of `+geoc`, as io.cpp buildProjectedCRS does, where it
  raised. `+proj=ob_tran +o_proj=longlat +geoc` reads as such a projected CRS, not a
  DerivedGeographicCRS. Its operations write and run the PROJ string projinfo writes, so
  `+proj=tmerc ... +geoc` to EPSG:4326 runs `+inv +proj=utm` with no `+proj=geoc` step.
- 2026-12-08: Operations from and to the IAU_2015 ographic CRSs, whose longitude points west,
  write and run their PROJ string, `+proj=axisswap +order=2,-1` and its inverse, with
  io.cpp's rules that merge two axis swaps, so IAU_2015:49901 to 49900 is `+proj=axisswap
  +order=1,-2` as projinfo writes it, and the Mercator (Spherical) CRSs on them run `+proj=merc
  +R_C`. `Crs::extract_geographic_crs` returns an `ExtractedGeographicCrs`, a geographic CRS or a
  DerivedGeographicCRS, as proj's extractGeographicCRS does, so a compound CRS on a GRIB rotated
  pole with EGM96 height finds the 2 operations to EPSG:4979 and the 1 to EPSG:4326+5773 projinfo
  finds, where it found none. A DerivedGeographicCRS promotes to 3D and demotes to 2D, and the
  bound CRS search uses its geographic base CRS, as crs.cpp and createOperationsBoundToGeog do.
- 2026-12-08: `Crs::from_proj_string` reads `+proj=longlat +geoc` as a spherical planetocentric
  CRS, and operations from a BoundCRS on such a CRS go through the geographic CRS on its datum,
  as createOperationsFromBoundOfSphericalPlanetocentric builds them. A DerivedGeodeticCRS holds
  a spherical coordinate system, as io.cpp reads it, and a projected CRS reads on a geocentric
  base CRS and runs, where both raised.
- 2026-12-08: `Crs::from_cf_grid_mapping` reads a `rotated_latitude_longitude` grid mapping as
  the DerivedGeographicCRS GDAL builds, where it raised.
- 2026-12-08: The per point operation selection places the areas of use of a DerivedGeodeticCRS
  on geocentric axes in longitude and latitude, as crs_to_crs.cpp does, where it raised.
- 2026-12-08: `missing_grids_at(spec, points)` lists the missing grids of the operations from
  the CRS to WGS 84 whose area of use holds one of the points, given in the order
  `Transform::convert` takes them, in the order `missing_grids` lists them. NAD27(76)
  (EPSG:4608) lists `ca_nrc_MAY76V20.tif` and `MAY76V20.gsb` at Toronto and nothing at
  Vancouver, as `projinfo --bbox --grid-check known_available` shows. A lone operation is
  listed wherever the points are, as it runs without an area check.
  `operation_factory::operations_with_known_grids_available_at` lists those operations.
- 2026-12-08: projicio-wasm exports `transform_coordinates_without_ballpark`, which converts
  as `cs2cs --no-ballpark` does, and `missing_grids_at`, which takes the points as a flat
  list of x,y pairs.
- 2026-12-08: `create_coordinate_operation_from_urn` returns `OperationOrConversion`, and a URN
  naming a conversion, `urn:ogc:def:coordinateOperation:EPSG::16031` or a combined URN with
  that one part, builds `OperationOrConversion::Conversion`, a conversion with no source or
  target CRS, as io.cpp's `createFromUserInput` does, where it raised.
  `Conversion::to_projjson` writes it as projinfo does, and `Conversion::to_proj_string`
  writes the PROJ string of Conversion::_exportToPROJString without CRSs, `+proj=utm
  +zone=31` with no ellipsoid, raising where projinfo raises. `ProjPipeline::new` runs that
  string for such a URN. The registry holds every EPSG conversion, the 204 that no CRS or
  operation uses included.
- 2026-12-08: `CoordinateSystem::Spherical` holds PROJ 9.9.0's SphericalCS, and a
  `GeodeticCrs` has a `GeodeticCs`, Cartesian or spherical. The registry holds IAU_2015's 12
  spherical planetocentric CRSs and the 119 projected CRSs on them, which it left out, and
  the authority factory builds them as projinfo writes them in WKT and PROJJSON.
  `Crs::from_wkt` and `Crs::from_projjson` read `CS[spherical]` and a spherical base CRS, and
  a BASEGEODCRS without CS takes the coordinate system of the CRS its identifier names, as
  io.cpp does. Operations from and to a spherical planetocentric CRS go through the
  geographic CRS on its datum with the `Geographic latitude / Geocentric latitude`
  conversion, as `createOperationsFromSphericalPlanetocentric` builds them, and run with
  PROJ's geoc step. `Crs::identify_in` finds IAU_2015 CRSs on a spherical coordinate system
  and the projected CRSs on them, as `projinfo --identify` does. The registry grows by 9526
  bytes.
- 2026-12-08: Operations to and from a DerivedGeographicCRS or DerivedGeodeticCRS write their
  PROJ string and run, as conversion.cpp writes the deriving conversion. A map projection
  step follows the base CRS's unit conversion and axis swap and takes the ellipsoid of the
  derived CRS, and for a DerivedGeographicCRS the radian to degree unitconvert and axisswap
  follow it. A Helmert method is written as for a transformation, with the ellipsoid appended
  to its last step and a missing parameter read as 0. The GRIB and netCDF CF pole rotations
  and `PROJ ob_tran o_proj=longlat` are written as ob_tran. Where pipeline.cpp refuses the
  units of the PROJ string, as for the UTM CRS
  `urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::6422,coordinateOperation:EPSG::16031`, `convert`
  raises `Pipeline: Mismatched units between step 3 and 4`, as cs2cs does.
- 2026-12-08: A 3D Affine parametric conversion from a geographic CRS writes the geographic
  unit conversion and axis swap before the affine step and `+ellps` on it, and runs to a CRS
  on a geodetic CRS, where it raised unless the target was a DerivedProjectedCRS.
- 2026-12-08: A conversion by Vertical Offset or Vertical Offset and Slope, as a
  DerivedVerticalCRS derives from its base, writes and runs `vertoffset` or `geogoffset`.
  `Conversion::interpolation_crs` holds the geographic CRS of an `EPSG code for Interpolation
  CRS` or `EPSG code for Horizontal CRS` parameter, as io.cpp `buildConversion` reads it from
  WKT and PROJJSON, which write it back as that parameter, and operations from a compound CRS
  with such a derived vertical CRS go through it, as projinfo does.
- 2026-12-08: The operation search treats a DerivedVerticalCRS as a vertical CRS, so the
  `NAVD88 height (ft)` URN to EPSG:6360 finds the 4 operations projinfo finds, where it found
  1, and getResolvedCRS looks a DerivedGeographicCRS up by name as a geographic CRS.
- 2026-12-08: `Crs::from_proj_string` reads `+proj=ob_tran` with a geographic `+o_proj`, and
  `Crs::from_wkt` a PROJCS with that string as `EXTENSION["PROJ4",...]`, as the
  DerivedGeographicCRS io.cpp builds, where they raised.
- 2026-12-08: `Crs::from_projjson` gives a datum ensemble member without an id, or with a code
  proj.db does not hold, the registry datum of its name, as projinfo does.
- 2026-12-08: `Ellipsoid::celestial_body` holds the name of the body an ellipsoid is on:
  proj.db's celestial body for a registry ellipsoid, and for one read from WKT, PROJJSON, a
  PROJ string or GeoTIFF keys the body PROJ 9.9.0's `Ellipsoid::guessBodyName` gives it from
  its name and semi-major axis, `Non-Earth body` where none fits. WKT reads a non-Earth
  ellipsoid, where it raised, and a WKT CRS or PROJ string on one with no prime meridian
  takes `Reference meridian`, as projinfo reads it. Operations between CRSs on two bodies
  raise as `createOperationsGeodToGeod` raises, `IAU_2015:49900` to `EPSG:4326` among them,
  where ballpark operations were built.
- 2026-12-08: `Crs::identify_in` searches proj.db's ESRI text definitions, as the second
  query of PROJ 9.9.0's `createProjectedCRSFromExisting` does, so a projected CRS named
  `unknown` finds the ESRI CRS defined by an ESRI WKT string, ESRI:102005 at 90, as
  `projinfo --identify` finds it. The registry keeps the base CRS of those 173 CRSs.
- 2026-12-08: `Crs::DerivedGeographic`, `Crs::DerivedGeodetic` and `Crs::DerivedVertical` hold
  PROJ 9.9.0's DerivedGeographicCRS, DerivedGeodeticCRS and DerivedVerticalCRS. `Crs::from_wkt`
  reads them from WKT2 2015 and 2019, where it raised, and `Crs::from_projjson` from
  PROJJSON. `Crs::to_wkt` writes them in WKT2 and refuses WKT1, except a DerivedVerticalCRS by
  a vertical unit change or a height and depth reversal, which WKT1 writes as a VERT_CS, as
  projinfo does. A GEODCRS derived by a geocentric Helmert method from a BASEGEODCRS with no
  CS has a geocentric base CRS, as in io.cpp. Operations run from and to them through their
  base CRS, as `createOperationsDerivedTo` builds them.
- 2026-12-08: `create_coordinate_reference_system_from_urn` reads the OGC 07-092r2 7.5.4 URN of
  a derived geographic, geodetic or vertical CRS as io.cpp's `createFromUserInput` builds it,
  where it raised. A derived vertical CRS is named by its unit or by height and depth, so
  `urn:ogc:def:crs,crs:EPSG::5714,cs:EPSG::6498,coordinateOperation:EPSG::7812` is `MSL depth`.
- 2026-12-08: `EllipsoidalCs`, `CartesianCs`, `VerticalCs` and `OrdinalCs` have identifiers. A
  coordinate system from the registry keeps its code, and PROJJSON writes it under a CRS
  with no identifier, as projinfo does for
  `urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::4400,coordinateOperation:EPSG::16031`.
- 2026-12-08: The registry holds every PROJ and ESRI coordinate system in proj.db, PROJ:ENh
  among them, which no CRS uses.
- 2026-12-08: `Crs::from_user_input` and `Crs::from_user_input_with_proj4_init_rules` read a
  CRS from the text PROJ 9.9.0's io.cpp `createFromUserInput` reads, and `Transform` and
  `missing_grids` read their CRSs through them: PROJJSON, WKT, PROJ strings, OGC URNs, OGC CRS
  URLs with the `crs-compound` form, `AUTO:42001,-117,33`, `AUTH:CODE` with the authority in
  any case, `EPSG:102100` as `ESRI:102100` and `IAU:` as `IAU_2015:`, the compounds
  `EPSG:4326+3855` and `ESRI:103668+EPSG:5703`, and CRS names, exact or approximate, with
  `WGS 84 + EGM96 height` read as two names. A URN with a space reads as a name, as in PROJ.
  The name of an ellipsoid, datum, datum ensemble or operation raises as not a CRS, and a `@`
  coordinate epoch raises, a CRS at an epoch being a CoordinateMetadata. A bare code, `4326`,
  raises as in PROJ, where `Transform::new` read it as an EPSG code.
- 2026-12-08: `Crs::from_wkt` reads `EXTENSION["PROJ4",...]` on GEOGCS, GEOCCS and PROJCS as
  PROJ 9.9.0's io.cpp does, where it raised. The CRS keeps the PROJ string in its remarks,
  and a PROJCS takes its conversion from the projected CRS the string defines, so a WKT1
  export reads back and runs as the PROJ string does.
- 2026-12-08: `Crs::from_proj_string_with_proj4_init_rules` and `CrsToCrsOptions {
  proj4_init_rules: true }` read `+init=epsg:` and `+init=IGNF:` CRSs as PROJ 9.9.0's io.cpp
  does under the PROJ.4 init rules: the registry CRS under the title, in longitude, latitude
  or easting, northing order, or the string it exports followed by the other parameters.
  `Crs::from_proj_string` expands `+init=` from PROJ's init files, `+init=nad27:3501`. The
  library never reads `PROJ_USE_PROJ4_INIT_RULES`. projicio-cli reads it, and turns the rules
  on when it is unset, as cs2cs does.
- 2026-12-08: `Crs::from_proj_string` reads every projection name PROJ 9.9.0 runs, picking the
  method from PROJ's parammappings table, or naming it `PROJ <name>` where the table has none,
  and keeps the parameters the projection reads. Operations through a method with no EPSG
  projection, Robinson, Mollweide or Bonne among them, run the PROJ string the conversion
  writes, as PROJ does.
- 2026-12-08: Operations through a CRS with a PROJ string extension run the extension, as
  PROJ's `createOperationsFromProj4Ext` builds it. Geographic and geocentric PROJ strings
  keep the parameters the model cannot hold, and a geographic `+lon_0`, as that extension,
  which WKT1 writes as `EXTENSION["PROJ4",...]` on GEOGCS and GEOCCS.
- 2026-12-08: `+proj=tmerc +approx` reads as PROJ's approximate Transverse Mercator and runs
  the Evenden-Snyder series, and WKT1 writes it as `EXTENSION["PROJ4",...]`. `+proj=utm
  +approx` keeps `+approx` in the PROJ string extension, as PROJ does.
- 2026-12-03: The PROJ string deformation and xyzgridshift steps take a `+grids` list, as
  PROJ 9.9.0's deformation.cpp and xyzgridshift.cpp do: each point uses the first grid that
  covers it, `@` marks a grid that may be missing and `null` gives no shift.
- 2026-12-03: `Transform::new` and `create_coordinate_reference_system_from_urn` read a CRS
  OGC URN, `urn:ogc:def:crs:EPSG::4326`, and the combined one of a compound CRS,
  `urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::5773`, and `ProjPipeline::new` and
  `create_coordinate_operation_from_urn` the combined one of a concatenated operation,
  `urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::3895,coordinateOperation:EPSG::1618`,
  as PROJ 9.9.0's `createFromUserInput` builds them, with its refusals. The combined URN of a
  derived CRS raises.
- 2026-12-03: Operations run from and to a DerivedProjectedCRS, as PROJ 9.9.0's
  `createOperationsDerivedTo` builds them: the inverse of its deriving conversion, then the
  operations from its base projected CRS. `CandidateOperations` places a DerivedProjectedCRS's
  candidates by area through its base CRS and deriving conversion. A 3D Affine parametric
  conversion converts the units and axes of a projected source CRS and a derived projected
  target CRS around its affine step, as conversion.cpp writes them, where it raised.
- 2026-12-03: `Crs::from_proj_string` reads `+proj=stere` off a pole, two-point `+proj=omerc`
  and `+proj=ortho +f=0` into PROJ 9.9.0's methods with no EPSG code, and `+proj=omerc
  +no_rot` into a method named after the PROJ string, as io.cpp does, where it raised.
- 2026-12-03: a projected CRS read from a PROJ string keeps the parameters PROJ reads and its
  conversion leaves out, `+algo` included, as PROJ's PROJ string extension in its remarks, which
  WKT1 writes as `EXTENSION["PROJ4",...]`, where reading raised.
- 2026-12-03: `ProjPipeline` runs `+over` on the EPSG method projections and `+geoc` on every
  projection, as fwd.cpp and inv.cpp do, where they raised.
- 2026-12-03: The registry holds proj.db's ESRI, IGNF, IAU_2015 and OGC geodetic, projected,
  vertical and compound CRSs with the objects they reference, the ESRI and IGNF operations,
  PROJ's operations to IGNF and OGC CRSs and the `authority_to_authority_preference` table,
  in registry format 10. `create_coordinate_reference_system_of(CrsCode::Authority(..))`
  builds them, and the operation search resolves, searches and pivots through them as PROJ
  9.9.0 does, so ESRI:37241 to EPSG:4326 lists its 14 ESRI transformations. A CRS without
  identifiers whose name finds one of the 131 IAU_2015 CRSs on a spherical coordinate system,
  which the registry leaves out, raises naming it.
- 2026-12-03: The candidate search takes the authorities `authority_to_authority_preference`
  gives for any pair of CRS authorities, lists the CRSs of a datum in every authority unless
  the CRS has a single identifier of the datum's authority, and makes a single datum pivot
  pass between two IGNF CRSs, as PROJ 9.9.0's `getCandidateAuthorities`,
  `findCandidateGeodCRSForDatum` and `createOperationsWithDatumPivot` do.
- 2026-12-03: An axis order reversal, change of vertical unit or height depth reversal that
  proj.db files as an other transformation builds as a conversion, as PROJ 9.9.0's factory
  does, where it raised.
- 2026-12-03: Under PROJ.4 init rules, `+init=IGNF:<code>` expands to the PROJ string of the
  registry's IGNF CRS, as PROJ 9.9.0's init.cpp `get_init` does for `epsg:`, where it raised.
- 2026-12-03: the `gridshift` step runs in radians on a geographic grid and in projected units
  on a projected one, as PROJ 9.9.0 does, and takes `+interpolation`, `+no_z_transform`,
  `+coord_type`, a list of grids with `@` optional grids, and the height only grid types
  `VERTICAL_OFFSET_GEOGRAPHIC_TO_VERTICAL` and `VERTICAL_OFFSET_VERTICAL_TO_VERTICAL`.
  `vgridshift` and `+geoidgrids` take a list of grids with `@` and `null`. `xyzgridshift`
  takes `+grid_ref`, `+multiplier` and any ellipsoid.
- 2026-12-03: The PROJ string deformation step reads `+xy_grids` and `+z_grids`, CTable2,
  NTv1, NTv2 or GeoTIFF east and north velocities with GTX or GeoTIFF up velocities, as PROJ
  9.9.0's deformation.cpp does. hgridshift and vgridshift take `+t_epoch` and `+t_final`,
  `+t_final=now` included, and defmodel runs models whose definition CRS is projected.
- 2026-12-03: `ProjPipeline` runs PROJ 9.9.0's molodensky, geoc, vertoffset and topocentric
  steps, nzmg on any ellipsoid with the origin nzmg.cpp forces, and `+init=` from PROJ's own
  init files (nad27, nad83, world, other.extra, CH, GL27 and the ITRF files), bundled in
  `data/proj-init`. merc, webmerc, cea, eqearth and tmerczoned ignore `+lat_0` as their PROJ
  setups do. ob_tran rotates utm, omerc, krovak, mod_krovak and nzmg, and steps that are not
  projections through their 2D fwd and inv, failing each point where PROJ leaves them unset.
  A point with a NaN gives NaN in every coordinate, as `proj_trans` does.
- 2026-12-03: `ProjPipeline::new` and `create_coordinate_operation_from_urn` build the
  registry operation an OGC URN names, as PROJ 9.9.0's `proj_create` does, and the gie
  harness runs nkg.gie's 33 URN cases with the NKG grids of the system proj-data.
  DerivedProjectedCRS reads from WKT2 and PROJJSON and writes to WKT2:2019 and PROJJSON,
  and operations through it raise. Ordinal coordinate systems read and write in WKT and
  PROJJSON. The 3D Affine parametric transformation runs and writes its 12-term
  `+proj=affine` step.
- 2026-12-03: EPSG:32600 and EPSG:32700 transform and write `+proj=tmerczoned` as PROJ 9.9.0
  does, and the PROJ string reader reads `+proj=tmerczoned`. The seismic bin grid methods
  9666 and 1049 run and write their affine step, with the map grid's unit conversion and
  axis swap. The method tables come from PROJ 9.9.0's parammappings.cpp.
- 2026-12-03: `ProjPipeline` runs PROJ 9.9.0's polyhedral.cpp projections tsea, dsea, isea and
  ivea, with `+net`, `+dual`, `+orient`, `+orient_lat`, `+orient_lon`, `+azi`, `+lat_0` and
  `+lon_0`, scaled to the authalic radius on an ellipsoid. isea replaces the 9.8.1 port, so
  `+mode`, `+resolution` and `+aperture` are ignored as PROJ 9.9.0 ignores them, and its inverse
  runs for every option.
- 2026-12-03: `ProjPipeline` runs PROJ 9.9.0's new projections hourglass and interrupted,
  where they raised. interrupted takes `+base=` cass, poly, sinu or tmerc and refuses any
  other base, as PROJ does.
- 2026-12-03: `horizontal_shift_grid` registers PROJ 9.9.0's GeoPackage triangulations, a
  name ending in `.gpkg` or `.GPKG`, for the tinshift step, read by a new read-only SQLite
  file reader with PROJ's checks and messages. A file in WAL mode, with UTF-16 text or with
  a WITHOUT ROWID or generated-column table it needs raises naming the reason.
- 2026-12-02: `ProjPipeline` runs the PROJ projections boggs, collg, crast, denoy, fahey,
  fouc_s, hatano, larr, lask, mbt_fps, mbtfpp, mbtfpq, nell, nell_h, nicol and urm5, where
  they raised. boggs, denoy, larr, lask, nicol and urm5 have no inverse, as in PROJ.
- 2026-12-02: `projection/by_proj_name` runs aitoff, apian, august, bacon, fouc, gins8, kav5,
  mbt_s, ortel, patterson, putp2, putp3, putp3p, putp4p, putp5, putp5p, putp6, putp6p,
  qua_aut, times, vandg, vandg2, vandg3, vandg4, weren and wintri, ported from PROJ 9.8.1,
  where they raised. august, apian, bacon, gins8, ortel, vandg2, vandg3 and vandg4 have no
  inverse in PROJ and raise on one.
- 2026-12-02: `projection/by_proj_name` runs PROJ 9.8.1's conic projections bipc, bonne,
  ccon, eqdc, euler, imw_p, lcca, leac, murd1, murd2, murd3, pconic, rpoly, tissot and vitk1,
  where they raised. leac runs the Albers forward and inverse that the EPSG method path uses.
- 2026-12-02: `ProjPipeline` runs airy, cc, chamb, comill, geos, gnom, gstmerc, lagrng, nsper,
  ocea, rouss, tcc, tobmerc, tpeqd, tpers and ups from `projection/by_proj_name`, where they
  raised. Ellipsoidal gnom runs on the `geodesic.c` port, which now gives the reduced length
  and geodesic scale and a geodesic line, and ups runs the polar stereographic of the EPSG
  path.
- 2026-12-02: `ProjPipeline` runs the PROJ projections healpix, rhealpix, isea, qsc, som,
  misrsom and lsat, where they raised. isea runs its inverse only in plane mode with the
  default aperture, resolution and azimuth and the isea or pole orientation, as PROJ 9.8.1
  does. Integer parameters such as `+path` and `+north_square` are refused when they hold any
  character but a digit, as PROJ refuses them.
- 2026-12-02: `ProjPipeline` runs the PROJ projections airocean, bertin1953, calcofi, goode,
  igh, igh_o, imoll, imoll_o, s2 and sch, where they raised. calcofi's `over`, s2's
  `from_greenwich` and unscaled output, and sch's height are carried as PROJ's setup sets them.
- 2026-12-02: `ProjPipeline` runs adams.cpp's guyou, peirce_q, adams_hemi, adams_ws1 and
  adams_ws2, spilhaus, and ob_tran, where they raised. ob_tran rotates an `+o_proj=` with an EPSG
  method, one in `projection/by_proj_name` or latlong, and raises `OperationNotExecutable` for
  utm, omerc, krovak, mod_krovak and nzmg, whose PROJ setups set their own origin.
- 2026-12-01: `ProjPipeline` runs projection steps whose `+proj=` name maps to no EPSG method
  through PROJ's own setup, forward and inverse, ported into `projection/by_proj_name`: alsk,
  eck1 to eck6, gall, gn_sinu, gs48, gs50, hammer, kav7, lee_os, loxim, mbtfps, mil_os, mill,
  moll, natearth, natearth2, oea, putp1, robin, sinu, tcea, urmfps, wag1 to wag7, wink1 and
  wink2, where they raised. Other names still raise `OperationNotExecutable` naming them.
  docs/guide.md says how to add one.
- 2026-12-01: `ProjPipeline` reads the ellipsoid of every PROJ string step as `ell_set.cpp`
  does, `+R_A`, `+R_V`, `+R_a`, `+R_g`, `+R_h`, `+R_lat_a`, `+R_lat_g` and `+R_C` included, and
  the `+ellps=` of each `+datum` in `datums.cpp`. `+f`, `+e` and `+es` given with `+ellps` now
  change its shape, where the CRS reader kept the named ellipsoid's flattening, 147 m off at
  ellipsoid.gie line 167, and an invalid ellipsoid raises `Error::Factory`.
- 2026-12-01: `ProjPipeline` runs `+over` and `+geoc` as `fwd.cpp` and `inv.cpp` do, where
  they raised. Both still raise `OperationNotExecutable` on a projection with an EPSG method,
  and `+geoc` on any projection.
- 2026-12-01: the gie runner registers the 77 files of PROJ 9.8.1's `data/tests` that the
  `proj-gie` suites name, through `+datum=NAD27`, `+datum=potsdam`, `require_grid` and the
  deformation models' components included, copied to `tests/data/proj-gie/tests`. Each is
  registered as `tests/<file>`, and the files `data/CMakeLists.txt` copies to the top of PROJ's
  test data directory also as `alaska`, `BETA2007.gsb`, `conus`, `egm96_15.gtx`, `ntf_r93.gsb`,
  `ntv1_can.dat` and `ntv2_0.gsb`. Cases on those files reach their operator where they raised
  "not registered" or were skipped by `require_grid`. `gie_report` lists the files projicio
  cannot read with the reason, among them the big-endian TIFFs `test_vgrid_bigendian.tif` and
  `test_vgrid_bigendian_bigtiff.tif`, and `test_vgrid_unsupported_byte.tif`, which PROJ refuses
  too. The `tinshift_*.gpkg` files are not in PROJ 9.8.1, and `tinshift_gpkg.gie` and
  `tinshift_gpkg_network.gie` still raise.
- 2026-12-01: `ProjPipeline::new` runs a pipeline step `+init=epsg:<code>` as PROJ 9.8.1
  does with no `epsg` init file installed. `PROJStringFormatter::toString` keeps the step
  whole, so `step init=epsg:A inv step init=epsg:A` cancels, and the step then takes the
  parameters of the registry CRS's PROJ.4 string, `+proj=longlat`, `+proj=geocent` or the
  projection, `+datum=WGS84`, `NAD27` or `NAD83` or the ellipsoid and `+pm`, `+units`,
  `+no_defs` and `+type=crs`, with no `+towgs84`, after its own and the pipeline's
  parameters, which take precedence. EPSG:3857 expands to PROJ's `+proj=merc` string with
  `+nadgrids=@null`. Another init file, such as `IGNF:` or `nad27:`, an `+init=` outside a
  pipeline, and a step with both `+init=` and `+proj=` raise `OperationNotExecutable` naming
  them.
- 2026-12-01: `ProjPipeline` runs `+datum`, `+towgs84`, `+nadgrids` and `+geoidgrids` on any
  step as PROJ 9.8.1's `cs2cs_emulation_setup` does. `+datum` appends the ellipsoid and the
  `towgs84` or `nadgrids` of datums.cpp's table. On angular input the step first shifts from
  WGS 84 to its datum, through the `+nadgrids` grids, or through geocentric coordinates with an
  exact position_vector Helmert of `+towgs84`, then applies the `+geoidgrids` grid, and the
  inverse undoes them in reverse order. A null `+towgs84` on an ellipsoid other than WGS 84
  still changes the ellipsoid. `helmert` reads `+towgs84`, runs `+exact` with position_vector
  and with rates, and runs the two-dimensional four parameter form for `+theta`. A list of
  `+geoidgrids` and `+towgs84` on `geocent` raise `Error::OperationNotExecutable`.
- 2026-12-01: `from_epsg_method` runs Orthographic (EPSG method 9840) with ortho.cpp's
  spherical or ellipsoidal formulas, and `Crs::from_proj_string` reads `+proj=ortho` as it
  without raising.
- 2026-12-01: the PROJ string executor runs `+proj=krovak` and `+proj=mod_krovak` with
  `+czech`, which keeps krovak.cpp's westing and southing instead of raising.
- 2026-12-01: the PROJ string executor runs `+proj=affine` as affine.cpp does: the 3 by 3
  matrix `s11` to `s33`, `xoff`, `yoff`, `zoff`, `toff` and `tscale`. A matrix with a zero
  determinant or a zero `tscale` runs forward and raises in reverse.
- 2026-12-01: the PROJ string executor runs `+proj=unitconvert` with `+t_in` and `+t_out`
  in `mjd`, `decimalyear`, `gps_week` and `yyyymmdd`, as unitconvert.cpp does. An unknown
  time unit is refused. An infinite time converted to a decimal year raises, where PROJ
  never returns.
- 2026-12-01: the PROJ string executor runs `+proj=tmerc` and `+proj=utm` with `+approx` or
  `+algo` (`evenden_snyder`, `poder_engsager` or `auto`), with tmerc.cpp's Evenden/Snyder
  series and its switch between the two algorithms. `+proj=stere` with `+lat_0` off a pole
  runs stere.cpp's oblique and equatorial aspects. `+proj=omerc` without `+alpha` runs
  omerc.cpp's setup from `+gamma` or from `+lat_1`, `+lon_1`, `+lat_2` and `+lon_2`, and
  `+no_rot` runs unrotated. These read the step's parameters as init.cpp does, since the EPSG
  conversion io.cpp reads has no place for them. `Crs::from_proj_string` reads these options
  as before.
- 2026-12-01: `CoordinateOperation::to_projjson` writes a PROJ-based operation built between
  a compound CRS and a geographic CRS, where it raised. As `PROJBasedOperation::_exportToJSON`
  does, it is a `Transformation` with its name, source and target CRS and a method named
  "PROJ-based operation method (approximate): " followed by the PROJ string
  `proj_string_text` writes for it, and no parameters, accuracy, usage or identifier. Its
  error is the one `proj_string_text` raises. `tests/candidate_operations.rs` compares the
  three operations from EPSG:5628 to EPSG:4979 and their three inverses with the PROJJSON
  projinfo writes, and reads each back.
- 2026-12-01: the gie runner runs every `operation` written as a PROJ string, forward and
  inverse, through `operation_factory::ProjPipeline`, which compiles a PROJ string as
  `proj_create` builds it: io.cpp's syntax parser and `PROJStringFormatter::toString`, the
  parameters before the first `+step` given to every step, pipeline.cpp's unit checks, and
  fwd.cpp's and inv.cpp's `+lon_0`, `+pm`, `+units`, `+to_meter`, `+vunits`, `+vto_meter`,
  `+z_0`, `+lon_wrap` and `+axis` around each step. Its steps run projicio's operators: the
  projections `from_epsg_method` implements, read through the PROJ string CRS reader, `krovak`,
  `mod_krovak`, `axisswap`, `unitconvert` without time units, `push`, `pop`, `set`, `noop`,
  `latlong`, `cart`, `geocent`, `helmert` with rates, `molobadekas`, `geogoffset`, `gridshift`,
  `hgridshift`, `vgridshift`, `deformation`, `xyzgridshift`, `defmodel` and `tinshift`. Any
  other operator, an `+init=` step, `+towgs84`, `+nadgrids`, `+geoidgrids`, `+over`, `+geoc`, a
  `+datum` other than WGS84, and `+exact` with position_vector or rates raise
  `Error::OperationNotExecutable` naming them, and the case fails. A definition PROJ refuses,
  such as steps with mismatched units, raises `Error::Factory` and passes `expect failure`.
  Operations given by URN are skipped. proj.db's PROJ string operations run as before, with
  fwd.cpp's and inv.cpp's coordinate checks now around each step.
- 2026-12-01: `tools/proj-bench/wasm` times the same four pairs through projicio-wasm's
  `transform_coordinates` in headless Chromium, and writes a `.cpuprofile` per pair.
- 2026-11-30: `Crs::auto_identify_epsg` returns the CRS with the EPSG identifiers GDAL 3.12.4's
  `OGRSpatialReference::AutoIdentifyEPSG` adds, which GDAL's GeoPackage writer calls on every
  CRS without an authority: the code of a geographic CRS or of a projected CRS's base CRS from
  `GetEPSGGeogCS`, and the code of a WGS 84, WGS 72, NAD27 or NAD83 UTM zone or of WGS 84
  polar stereographic EPSG:3995 or EPSG:3031. A bound CRS is labelled through its source CRS
  and a compound CRS through its first component. `examples/auto_identify_batch.rs` prints the
  geographic and projected codes for one PROJJSON per stdin line.
- 2026-11-30: `Crs::from_geokeys` reads a GeoTIFF GeoKeyDirectory into the CRS GDAL 3.12.4's
  `GTIFGetOGISDefnAsOSR` builds from it, coded and user-defined keys and an `ESRI PE String`
  citation, and `Crs::to_geokeys` writes the keys GDAL's `GTIFSetFromOGISDefnEx` writes with
  its defaults. A CRS with no WKT1 form, a geographic 3D CRS or a coded projection such as
  Colombia Urban or Equal Earth, is written from its WKT2 nodes as GDAL does. `GeoKey`,
  `GeoKeyDirectory` and `GeoKeyValue` are geotiff-reader's, re-exported from `iso19111`.
  `examples/geokeys_batch.rs` compares both directions with GDAL: over 611 geographic 2D, 241
  geographic 3D and 5346 projected current EPSG CRSs, each written by `gdal_translate` with its
  code and without ids, projicio reads 12395 of the 12396 files as GDAL does and refuses one,
  a codeless Equidistant Cylindrical with no latitude of natural origin, and GDAL reads
  projicio's keys as the CRS it reads from its own file for 12315. `to_geokeys` refuses the
  other 81 where GDAL writes no plain keys either, naming the method.
- 2026-11-30: the PROJ string `Crs::identify` compares operations by writes every step PROJ
  9.8.1 writes, where it raised for gridshift, vgridshift, projection, affine, geogoffset,
  vertoffset, deformation, defmodel, set, xyzgridshift and the other steps the step counts
  never cancel. The steps go through io.cpp `PROJStringFormatter::toString` as written in
  `proj_pipeline`, grids take the proj.db names `substitutePROJAlternativeGridNames` gives
  the operations createOperations returns, a projection is written from parammappings.cpp's
  PROJ names, which `tools/gen-wkt-tables` now generates, and an ellipsoid defined by its
  semi-minor axis is written with `+b`. A molobadekas step writes the translation EPSG gives,
  where it wrote it after adding and subtracting the evaluation point. Deprecated EPSG:8449
  bound to WGS 84 with every id removed identifies as BoundCRS of EPSG:4957 at 70 and of
  EPSG:8542 and EPSG:8860 at 25, as projinfo does. The step counts follow: a NADCON5 (3D)
  operation counts its gridshift pipeline, a longlat step whose ellipsoid PROJ writes by its
  parameters counts, and a pipeline with an xyzgridshift step counts as none, as
  `FilterResults::sort` does. `operation_factory::proj_string_text` is public, and
  `examples/proj_string_batch.rs` writes the PROJ string of an operation code, of a projected
  CRS's conversion, or of each candidate between two CRSs.
- 2026-11-30: `Crs::from_cf_grid_mapping(attributes, projection_coordinate_units)` reads the
  attributes of a NetCDF or Zarr CF grid mapping variable as GDAL 3.12.4's
  `OGRSpatialReference::importFromCF1` does: `spatial_ref` or `crs_wkt` through the WKT reader,
  else `transverse_mercator`, `albers_conical_equal_area`, `lambert_cylindrical_equal_area`,
  `lambert_azimuthal_equal_area`, `azimuthal_equidistant`, `lambert_conformal_conic`,
  `mercator`, `orthographic`, `polar_stereographic`, `stereographic`, `geostationary` and
  `latitude_longitude`, with the ellipsoid, prime meridian, datum and CRS name attributes and the
  `m`, `km` and `US_survey_foot` coordinate units. `Crs::to_cf_grid_mapping` writes the
  attributes, `crs_wkt` and x/y units GDAL's `exportToCF1` writes. A rotated pole raises, as the
  model has no DerivedGeographicCRS, and so do the cases GDAL reads with a warning into a wrong
  CRS. `examples/cf_grid_mapping_batch.rs` compares both directions with GDAL: 611 current EPSG
  geographic 2D CRSs, 5200 current EPSG projected CRSs of CF's methods and 26 hand-written grid
  mappings read as GDAL reads them from a NetCDF file without `crs_wkt`, and the EPSG CRSs write
  the attributes `gdal_translate -of netCDF` writes. GDAL's MIT licence is in
  `LICENSES/GDAL-MIT.txt`.
- 2026-11-30: `Crs::to_wkt_with_axes` writes an AXIS for every coordinate system axis, as
  `proj_as_wkt` does with `OUTPUT_AXIS=YES`. Its WKT1 GDAL is what GDAL 3.12.4's
  `exportToWkt` with `FORMAT=WKT1_GDAL` writes, the definition GDAL's geopackage driver
  stores, byte for byte for all 7709 EPSG geodetic, projected, vertical and compound CRSs,
  deprecated ones included, and both refuse the same 325.
- 2026-11-30: `Crs::normalized_for_visualization` as PROJ's `CRS::normalizeForVisualization`
  does, for a geographic, projected, compound and bound CRS, where a projected or compound CRS
  whose axis order PROJ switches raised. The normalized CRS has its first two axes swapped,
  the name suffix " (with axis order normalized for visualization)", no identifier, and the
  remark "Axis order reversed compared to EPSG:<code>" before the CRS's own remarks. A
  compound CRS is named after its normalized components, and a BoundCRS keeps its hub and
  transformation and takes the name of its normalized base. For the 7199 current EPSG CRSs and
  the 3813 BoundCRSs to WGS 84 projinfo builds for them, 3672 of them with axes switched, the
  normalized PROJJSON equals what `projinfo --normalize-axis-order` writes for the same
  PROJJSON byte for byte. `examples/normalize_visualization_batch.rs` normalizes one PROJJSON
  per nul-separated record.
- 2026-11-30: `tools/proj-bench` times `Transform::new` and `convert_batch` against
  `proj_create_crs_to_crs` and `proj_trans_generic` of the system PROJ, over 250,000 points
  for a Helmert, a grid, a projected and a WKT pair, and reports the largest output
  difference.
- 2026-11-29: Vertical Offset by TIN Interpolation (JSON) (1137) runs as PROJ's bare
  `tinshift` between two vertical CRSs, where it raised "grid is not readable". EPSG:10704 N43
  height to N60 height (1) and EPSG:10705 N60 height to N2000 height (1) run forward and
  inverse as cct does, and YKJ + N43 height to YKJ + N60 height runs the TIN on YKJ easting and
  northing as cs2cs does. CI fetches `fi_nls_n43_n60.json` and `fi_nls_n60_n2000.json`.
- 2026-11-29: `Crs::identify` for a BoundCRS to WGS 84 of a geodetic or projected CRS, which
  raised, as `BoundCRS::_identify` does. The operations from each base CRS candidate to
  WGS 84 are compared with the BoundCRS's transformation by PROJ string and by definition,
  both with their axes in visualization order. A match binds the candidate with the
  registered transformation at the candidate's confidence, a zero TOWGS84 matches a null or
  ballpark operation, and without a match each candidate keeps the BoundCRS's transformation
  at 70 at most. The PROJ string is written from the steps the step counts use, for
  axisswap, unitconvert, longlat, push, pop, cart, helmert, molobadekas, hgridshift and
  tinshift steps, and any other step raises. DHDN with the TOWGS84 of EPSG:1777 is bound by
  EPSG:1777 at 100, NTF (Paris) takes EPSG:1193 after the longitude rotation of EPSG:8094,
  and an OSGB36 COMPD_CS named unknown finds EPSG:7405 at 25 through its BoundCRS of
  EPSG:27700, as projinfo does. A BoundCRS whose transformation has no TOWGS84 form, such as
  one from `+nadgrids`, raises the message projinfo prints. `examples/identify_batch.rs`
  names a BoundCRS and an unidentified compound CRS as projinfo does.
- 2026-11-29: the datum pivot (`createOperationsWithDatumPivot`) and the intermediate search
  from a CRS without registry codes list the candidate CRSs of an NKG datum, as
  createGeodeticCRSFromDatum does, through every identifier of the datum. NKG:ETRF14 and
  NKG:ETRF00 to EPSG:4619 list the NKG chain to SWEREF99 geocentric and the ballpark only,
  EPSG:4619 to NKG:ETRF14 lists its inverse, and NKG:ETRF14 to EPSG:4258 lists the 27
  candidates projinfo does.
- 2026-11-29: the gie runner registers `us_nga_egm08_25.tif`, `be_ign_hBG18.tif` and
  `fr_ign_RAF20.tif` from `PROJICIO_PROJ_DATA_DIR`, or `/usr/share/proj` without it, and runs
  the four height cases of `epsg_grid.gie` it skipped. Lines 18, 59 and 84 are listed in
  `gie_passing.txt`. Line 50 is listed in `gie_known_failures.txt`, as EPSG:11214 and 11512
  are newer than PROJ 9.8.1's proj.db. The cases are skipped when the grids are absent and
  the variable is unset. CI fetches the three grids and runs `proj_gie` in the grid job.
- 2026-11-29: the lookup by name `buildCRSIds` does for a CRS reached inside the search with
  no identifier the registry holds, such as the base CRS of a projected CRS without
  identifiers. A geographic, projected or vertical CRS whose name finds a single registry CRS
  equivalent to it gets that CRS's code in the direct, intermediate and to-a-CRS registry
  searches, and the outcome is kept by table and name for the rest of the search, as PROJ's
  `cacheNameToCRS` keeps it. A projected CRS without identifiers under a name proj.db does not
  hold, on a base CRS named Cadastre 1997, lists "Inverse of UTM zone 38S + Cadastre 1997 to
  WGS 84 (1)" to EPSG:4326 as projinfo does, where it listed the ballpark operation alone.
  A CRS with an ESRI, IGNF, IAU_2015 or OGC identifier, and a name that finds a CRS of those
  authorities, still gives no code, where PROJ searches that CRS's operations.
- 2026-11-29: the gie runner runs cases with a height, a time or a geocentric CRS, which it
  skipped. The accepted height goes through `Transform`, four accepted values build it with
  `Transform::at_epoch` at the accepted time, and the height and time are compared as gie
  compares them, the time to 1e-4 years. Roundtrips compare the height too. The 85 cases
  this adds, GIGS 5201's geocentric conversions and four in `epsg_no_grid.gie`, are listed
  in `gie_passing.txt`.
  `gie_known_failures.txt` lists cases with a height or time that fail, and `proj_gie` fails
  when one of them stops failing. It is empty.
- 2026-11-29: the registry searches through an intermediate CRS take PROJ and NKG CRSs at an
  end and in the middle, with the authorities proj.db's `authority_to_authority_preference`
  gives for the two ends, as findsOpsInRegistryWithIntermediate does. The registry's endpoint
  index, built when `epsg.bin` is read, now holds operations with a PROJ or NKG CRS end, so
  `registry::operations_between` and `operations_from` take a `CrsCode` and
  `operations_between_crs_codes` is gone. The registry format is unchanged. EPSG:7789 to 7922,
  8401 to 7922 and 7789 to 7920 list the chains through NKG:ETRF14, EPSG:9000 and 7789 to 4258
  list the "(Helmert)" chain that joins NKG:ITRF2014_TO_NKG_ETRF14 and NKG:ETRF14_TO_NO on the
  NKG_ETRF14 datum, PROJ:S_JTSK_BALTIC_HEIGHT to EPSG:8360 lists the two chains through ETRS89
  3D, and NKG:ETRF14 to EPSG:7922 lists its two NKG operations, as projinfo does.
- 2026-11-29: `CRS::getResolvedCRS`'s identifier branch and its geographic and projected name
  branches. Before the search, a geographic, projected or compound CRS with an EPSG
  identifier, and a geographic or projected CRS without one whose name finds a single
  registry CRS, is replaced by the registry CRS when equivalent, and a CRS without usage
  takes the match's extent either way. A compound CRS without usage takes the intersection
  of its components' extents, as `getExtentPossiblySynthetized` gives it, and of its resolved
  components' extents when its name finds no equivalent CRS. NAD27 without identifiers, ED50
  / UTM zone 30N without identifiers, its WKT1 GDAL, which has no extent, and
  EPSG:23030+5782 list the candidates to EPSG:4326 that projinfo lists. A name or identifier
  that finds an ESRI, IGNF, IAU_2015 or OGC CRS leaves the CRS as given, where PROJ uses that
  CRS. `data/vertical_and_compound_names.tsv` became `data/crs_and_vertical_datum_names.tsv`
  and gained proj.db's geographic 2D, geographic 3D and projected CRS names of every
  authority, written by `tools/gen-crs-and-vertical-datum-names`, which takes it from 219 KB
  to 1.74 MB, 219 KB after gzip.
- 2026-11-29: `Crs::identify` for engineering CRSs, which finds nothing as PROJ's
  `CRS::_identify` does, and for BoundCRSs whose hub is not WGS 84 or whose base CRS
  identifies as no geodetic or projected CRS, which find nothing as in `BoundCRS::_identify`.
  A compound CRS with such a component is identified through its other component, so Site
  grid + ODN height lists the 33 compound CRSs on ODN height at 25 as projinfo does. A BoundCRS
  to WGS 84 of a geodetic or projected CRS still raises, naming the comparison of operations
  to WGS 84 that is not ported.
- 2026-11-29: point motion between two epochs of one compound CRS runs in its geographic 3D
  CRS, as createOperationsCompoundToCompound does, so EPSG:8255+9245 from 2010 to 2020 lists
  the one candidate projinfo lists and converts as cs2cs does. NAD83(CSRS)v7 with a
  CGVD2013a(1997) or CGVD2013a(2002) height at that epoch goes to NAD83(CSRS)v7 3D through
  NAD83(CSRS)v3 or v4, as createOperationsCompoundToGeog does. CI downloads
  `ca_nrc_CGG2013an83.tif` for the new tests.
- 2026-11-29: `Transform::between_epochs`, which runs `CandidateOperations::between_epochs`
  with the axis order and units the other `Transform` constructors take, as
  `cs2cs "EPSG:9000@2020" "EPSG:8999@2025"` does. A static CRS is refused.
- 2026-11-29: proj.db's two NKG geodetic CRSs (NKG:ETRF00 and NKG:ETRF14) with their datums,
  the two NKG areas of use, and the 51 NKG operations that run through them: 3 PROJ string
  operations, 14 Helmerts and 34 concatenated operations. Registry format v9 types operation
  extents and CRS codes as EPSG or NKG and adds a section for each, and `epsg.bin` grows to
  1.73 MB (505 KB after gzip). The factory writes their PROJJSON as projinfo does, the PROJ
  string executor runs `xyzgridshift` as xyzgridshift.cpp does, and ITRF2014 to ETRS89 at an
  epoch runs through NKG:ETRF14 as cs2cs does. A search toward an NKG CRS takes every
  authority, and one from an NKG CRS to an EPSG one takes NKG, PROJ and EPSG, as proj.db's
  `authority_to_authority_preference` gives them.
- 2026-11-29: `Crs::identify` for vertical and compound CRSs, as VerticalCRS::identify and
  CompoundCRS::identify do, through their components and a compound built from them when no
  registered one holds both. A compound CRS with no identifier resolves by name before the
  search, as `CRS::getResolvedCRS` does, and the direct search takes PROJ compound identifiers,
  so EPSG:4937 to the four S-JTSK + Baltic 1957 height compound CRSs lists their PROJ string
  operations as projinfo does. `data/vertical_names.tsv` became
  `data/vertical_and_compound_names.tsv` and gained proj.db's compound CRS names, written by
  `tools/gen-vertical-and-compound-names`.
- 2026-11-29: the inverse of a PROJ string operation is written through
  `PROJStringFormatter::toString`'s rules for adjacent unitconvert, axisswap, cart, helmert,
  krovak, set, push, pop and grid steps. The 16 NKG inverses match projinfo, which none of the
  rules changes, as each is one deformation step.
- 2026-11-29: registry operations carry proj.db's remarks, so their PROJJSON and WKT write
  `remarks` and `REMARK` as projinfo does. Registry format v8 stores them as an optional
  string on each operation record, 366 KB of text that takes `epsg.bin` from 1.39 MB to
  1.72 MB (503 KB after gzip). The authority-factory test and proof now compare operation
  remarks byte for byte and drop only the remarks of CRSs, datums and conversions.
- 2026-11-29: `Transform::source_crs` and `visualization_order_swaps_axes`, which tells
  whether `Transform` takes a CRS's first two axes swapped, as PROJ's
  `normalizeForVisualization` does. `transform_batch` uses them to convert the batch's
  degrees and axis order to what `Transform` takes, so grad, polar and Krovak CRSs score
  as in `candidate_operations_batch`.
- 2026-11-29: proj.db's operations whose method is PROJ:PROJString run as PROJ 9.8.1 runs
  them, where the registry left them out. Registry format v7 keeps the 8 PROJ-authority ones
  (S-JTSK to S-JTSK/05 between the four Krovak CRSs, and ETRS89 3D to the four S-JTSK +
  Baltic 1957 height compound CRSs) and the 16 NKG ones between EPSG CRSs with their pipeline
  text, accuracy and usages, the four PROJ-authority compound CRSs those reach, and the grid
  alternatives their strings name, so PROJ:S_JTSK_GEOG_TO_S_JTSK05_GEOG and
  PROJ:ETRS89_TO_S_JTSK_E_N load too. EPSG:4156 to 5228 now answers with
  S_JTSK_GEOG_TO_S_JTSK05_GEOG, ranked first as projinfo ranks it, where EPSG:5241's noop was
  36 cm off, and EPSG:4979 to 7923 at an epoch runs the NKG velocity chain cs2cs picks in
  Norway, where it was 2 cm off. A PROJ string operation is built as factory.cpp builds a
  PROJBasedOperation, with its inverse written as `PROJBasedOperation::inverse` writes it,
  and writes the PROJJSON projinfo writes. Its pipeline runs axisswap, unitconvert, push,
  pop, set, krovak, mod_krovak, cart, helmert, gridshift, vgridshift and deformation steps
  with +inv, +omit_fwd and +omit_inv, on projicio's own projection, Helmert and grid code,
  and any other step raises. `gridshift` reads grids in projected coordinates with a
  constant offset, as the Czech table grid is, where the GeoTIFF reader refused them, and
  `FilterResults::sort` counts these pipelines' steps as PROJ does. The 3 NKG PROJ string
  operations to or from an NKG CRS, NKG's Helmert transformations and its concatenated
  operations stay out, as the registry holds no NKG CRS. `tests/proj_string_operations.rs`
  compares the 8 PROJ-authority pipelines and NKG:NO_2020_INTRAPLATE with `cct`, both ways,
  and the two CRS pairs with `cs2cs`, and the proj-data-grids CI job fetches
  `cz_cuzk_table_-y-x_3_v1710.tif`, `cz_cuzk_CR-2005.tif` and
  `eur_nkg_nkgrf03vel_realigned.tif`. Caller-visible: `CoordinateOperation` has a new
  variant `ProjString(ProjStringOperation)`, `OperationCode` a new variant `Nkg`, and
  `OperationRecord`'s source and target CRS codes are the new `registry::CrsCode`, which
  breaks exhaustive matches and code reading them as `u32`.
- 2026-11-28: the velocity grid, point motion and deformation model methods run as PROJ
  9.8.1 runs them, where they raised before: 1114 and 1113 on NTv2_Vel GeoTIFF grids, 1143,
  1144 and 1142 between geocentric CRSs, the New Zealand Deformation Model (1079) on its JSON
  master files, and point motion (1141, 1139) through the new
  `CandidateOperations::between_epochs(source, source_epoch, target, target_epoch)`, which
  searches as `cs2cs` does between `"EPSG:a@epoch"` CRSs: point motion chains when the epochs
  differ, and every candidate, time-dependent ones included, run at the rounded source epoch
  as PROJ's `set +v_4` runs them. It raises for a static CRS without point motion operations,
  as `CoordinateMetadata::create` does, and where PROJ changes the epoch by a point motion
  operation inside a datum pivot, which is not ported. The grid store reads a JSON file as a
  triangulation or a deformation model master file by its `file_type`, and
  `register_from_directory` registers a master file's component grids. A model whose
  `definition_crs` is projected raises. INADEFORM (1086) and BGN (1120) point motion raise as
  PROJ writes no pipeline for them, and so does a point motion operation without epochs, now
  as having no PROJ string, which sorts it after the exportable candidates, where it raised as
  unported. Duplicate removal merges adjacent steps that leave the coordinates unchanged, as
  PROJ's string does, so the ballpark operation from EPSG:4749 to 10310 goes as a duplicate of
  the WGS 84 chain, as in PROJ, now that those point motion chains sort last. The sort counts
  the steps of these operations' PROJ strings whether or not their grids are registered, 1142
  as none for its xyzgridshift step. `tests/deformation_operations.rs`
  compares each method with `cct` and `cs2cs` on the proj-data grids, which the
  proj-data-grids CI job now fetches, and `defmodel.rs` tests PROJ's `simple_model_*.json`
  fixtures against `defmodel.gie`. Caller-visible: `PointMotionOperation` and
  `OperationContext` have a new public field `coordinate_epochs`, which breaks struct literals
  without `..`, `iso19111::CoordinateEpochs` is a new public type,
  `crs_to_crs_operations` takes the coordinate epochs after the epoch, and
  `candidate_operations_batch` reads `EPSG:a@epoch` on one or both CRSs.
- 2026-11-28: coordinate epochs reach the proj-agreement examples. `candidate_operations_batch`
  and `transform_batch` build a line with an epoch through `CandidateOperations::at_epoch` and
  `Transform::at_epoch`, where they answered `error` before, and `transform_batch` prints `NaN`
  as the height of such a line. `CandidateOperation::at_epoch` gives one operation a
  coordinate epoch, `CandidateOperations::at_epoch` passes its epoch to each candidate, and
  `epsg_operation_batch` reads an optional epoch after z. `compare.py` fails a case where
  projicio answers NaN in a compared value. Operations that move points by a velocity grid or
  a deformation model, point motion operations included, raise naming the grid, in place of
  calling it unreadable. Tests compare the time-dependent Helmert methods in the geographic 2D
  and 3D domains (1054, 1055, 1057, 1058) with `cct`, alone and through `CandidateOperation`,
  EPSG:8366 at 2025.0 with `cct`, and ITRF2014 to ITRF2008 and to GDA2020, and WGS 72 to
  WGS 84, at epoch 2025.0 with `cs2cs`.
- 2026-11-28: the TIN methods Cartesian Grid Offsets by TIN Interpolation (JSON) (1138) and
  Geographic2D Offsets by TIN Interpolation (JSON) (1145) run through the operation factory as
  PROJ's `tinshift`, ported with its quadtree from `tinshift_impl.hpp` and `quadtree.hpp`.
  `horizontal_shift_grid` registers PROJ's JSON triangulation files, so EPSG:10703 on
  `fi_nls_ykj_etrs35fin.json`, EPSG:10854 on `no_kv_ETRS89NO_NGO48_TIN.json` and the KKJ and
  NGO 1948 operations built on them run where they raised "could not read grid". NADCON5
  files holding a HORIZONTAL_OFFSET grid beside an ELLIPSOIDAL_HEIGHT_OFFSET grid (EPSG:8551,
  8552, 8661, 8866, 8867 and 9181) run `gridshift`'s second pass for the height, where they
  were refused and the ballpark operation answered up to 0.32 m off. A HORIZONTAL_OFFSET
  grid with its own ellipsoidal height band now applies that band, as `gridshift.cpp`
  `grid_interpolate` does, where only GEOGRAPHIC_3D_OFFSET grids applied one. The proj-data-grids CI
  job fetches the eight files and runs `tests/tin_and_nadcon5_operations.rs`.
- 2026-11-28: operation selection looks a vertical CRS or vertical datum without an
  identifier up by name, as `createOperationsVertToGeog` and `findCandidateVertCRSForDatum`
  do through `createObjectsFromNameEx`, where it raised. `data/vertical_names.tsv` (2237 rows,
  110 KB), written by `tools/gen-vertical-names/generate.py`, holds proj.db's vertical CRS and
  vertical datum names of every authority, deprecated rows and aliases other than EPSG_OLD
  included, and `registry::vertical_names` reads it. A name that finds nothing falls through to
  the database results and the ballpark operation, as in PROJ, and one whose single match is a
  deprecated or non-EPSG object raises naming it, as the registry does not hold it.
- 2026-11-28: `operation_factory::crs_to_crs_operations` lists the operations
  `CandidateOperations` starts from, with its options and without the operations that need an
  epoch when none is given.
- 2026-11-28: `tools/proj-agreement/known_divergences.tsv` lists cases where PROJ 9.8.1 refuses
  through a defect and projicio answers. `compare.py` leaves such a case out of each share,
  lists it on its own line of `summary.txt` with its reason and marks it `known divergence` in
  `crs.tsv` and `operations.tsv`, while it fails the way the defect makes it fail. The four
  listed are EPSG:4979 to Kumul 34, Kiunga, POM96 and POM08 height, where PROJ's pipeline check
  stops on the Vertical Offset it writes after the steps back to degrees.
- 2026-11-28: a BoundCRS of a vertical CRS with a geographic hub converts to a geographic CRS
  through `createOperationsBoundToGeog`'s branches, including the change of vertical unit it
  adds while `createOperationsCompoundToGeog` looks for vertical transforms, where it raised.
  Its GravityRelatedHeight to Geographic3D transformation runs as a forward `vgridshift`,
  where the plan reported its grid missing.
- 2026-11-28: a compound CRS with a BoundCRS horizontal component converts to a geographic
  CRS: a BoundCRS of a projected CRS goes through its geographic base, and one whose base is
  the target's and hub the interpolation CRS comes back through the inverse of the same
  operations, as `createOperationsCompoundToGeog` does. Between two compound CRSs, BoundCRS
  components go through `createOperationsCompoundToCompound`'s branches for them, where they
  raised: through the shared horizontal hub in 3D, through the other horizontal component in
  3D when it is the hub, and with the hub as interpolation CRS. NAD83(CSRS) / UTM zone 14N
  with a TOWGS84 + CGVD28 height with a geoid grid now reaches EPSG:4955 as `cs2cs` does, its
  inverse UTM step running on the base of the BoundCRS horizontal component as
  `conversion.cpp` does, where execution raised that it was not a projected CRS. A
  BoundCRS horizontal and vertical pair to a geographic CRS of another datum still raises,
  also as the step to the hub between two compound CRSs.
- 2026-11-28: a `gridshift` grid file mixing GEOGRAPHIC_3D_OFFSET and HORIZONTAL_OFFSET grids
  runs as `gridshift.cpp` does, where it was refused: after the first point outside every
  GEOGRAPHIC_3D_OFFSET grid, every later point uses the HORIZONTAL_OFFSET grids. Of the points
  of such a file, only the one that falls back gets the ELLIPSOIDAL_HEIGHT_OFFSET second pass,
  as `gridshift.cpp`'s `bFoundGeog3DOffset` decides.
- 2026-11-28: the registry holds proj.db's 24 PROJ-authority grid operations between EPSG
  CRSs (methods 1113, 1126, 9665, 1060 and 1025) and its 17 PROJ-authority Vertical Offsets
  (9616), in the non-geodetic operation section, which grows from 797 to 838 records, and
  every current EPSG geodetic datum, so `create_geodetic_datum(6747)` (Greenland 1996, which
  no CRS uses) builds as projinfo does. The generator leaves out the 4 S-JTSK to S-JTSK/05
  operations whose method is a PROJ string, and the 2 concatenated operations taking one of
  them as a step (`PROJ:ETRS89_TO_S_JTSK_E_N`, `PROJ:S_JTSK_GEOG_TO_S_JTSK05_GEOG`), and
  prints why. Operation selection with the default authority finds them as PROJ does, so
  EPSG:5703 to EPSG:4979 lists `PROJ:EPSG_6364_TO_EPSG_5703` as projinfo's 15th of 16
  candidates. `CandidateOperation::from_registry` builds a registry operation by EPSG or
  PROJ code and replaces `CandidateOperation::from_epsg`, `OperationCode::parse` reads
  `PROJ:<code>` or an EPSG number, and `examples/epsg_operation_batch.rs` accepts
  `PROJ:<code>`. The proj-data-grids CI job fetches `mx_inegi_ggm10.tif` and runs
  `tests/vertical_operations.rs`. The format version stays 3.
- 2026-11-28: `Crs::identify` for geographic, geocentric and projected CRSs, ported from
  `GeodeticCRS::identify` and `ProjectedCRS::identify` with an EPSG authority factory and the
  `factory.cpp` searches they call, answers registry CRSs with PROJ's confidence in PROJ's
  order. `examples/identify_batch.rs` prints the matches of one PROJJSON per line. A WKT1
  PROJCS without AXIS reads with PROJ's implicit coordinate system flag, and geodetic
  datum names match through proj.db's datum aliases.
  `Criterion::Strict` ports PROJ's STRICT criterion to `is_equivalent_to`, except for the
  datum publication date and conventional RS, the vertical frame realization method, the
  coordinate system name and the PROJ4 extension string, which the model does not hold, and
  the operation factory's dedupe of equal candidates, which still compares under
  `Equivalent`. A COMPD_CS whose second geographic CRS differs from the horizontal CRS's in
  name is now refused, and the WKT1 COMPD_CS of a horizontal CRS and its geographic CRS writes the
  registry CRS identify matches at 100%, so UTM 31N + WGS 84 keeps its AUTHORITY. A WKT or
  PROJJSON BoundCRS from a vertical CRS turns a Geographic3D to GravityRelatedHeight method
  into GravityRelatedHeight to Geographic3D, and a WKT one turns its EPSG code for
  Interpolation CRS parameter into the interpolation CRS. `data/esri_names.tsv` adds the
  non-EPSG_OLD aliases of EPSG geodetic CRSs (1907) and projected CRSs (11458), and every
  geodetic datum alias (1236), 1.30 to 2.18 MB.
- 2026-11-28: the operation search covers vertical, compound and engineering CRSs, ported from
  `coordinateoperationfactory.cpp`: geoid models, vertical to vertical and vertical to
  geographic operations, compound to geographic and compound to compound through PROJ's
  interpolation CRS and its PROJ-based operations (`CoordinateOperation::ProjBased`), and the
  promotion of geographic 2D CRSs to 3D. `create_coordinate_operation` builds all 797 registry
  operations touching a non-geodetic CRS. `horizontal_shift_grid` reads GTX and PROJ's
  GeoTIFF geoid and vertical offset grids, and `vertical_grid_transformation_from_epsg_method`
  runs the geoid and vertical offset grid methods. `CandidateOperation::from_epsg(code)` and
  `convert` run one registry operation, `register_from_directory` registers an operation's
  grid from a directory, and `examples/epsg_operation_batch.rs` runs `forward|inverse <code>
  <grid directory> <x> <y> <z>` lines. A pair `cs2cs` refuses, such as EPSG:4979 to the
  vertical EPSG:5703, raises, and so do the branches not ported: a BoundCRS of a vertical CRS
  to a geographic CRS, a compound CRS with a BoundCRS component, and a vertical CRS or datum
  with no identifier that PROJ looks up by name. A PROJ-based operation raises from
  `CoordinateOperation::to_projjson`, which now returns a `Result`, as PROJ writes it with its
  PROJ string. `Conversion::inverse` returns a `Result` and raises on a zero vertical unit
  factor. Method 1149, Coordinate Frame rotation (geog3D to compound), runs. The method and
  parameter codes shared across modules are in `iso19111::method_and_parameter_codes`. The datum pivot runs its Helmert step between the candidates
  promoted to 3D when both CRSs are 3D, as PROJ does, so the height is no longer kept through
  it. Candidates are ordered with a port of libstdc++'s `std::sort`, since PROJ's
  `SortFunction` is not a strict weak order and Rust's sort panicked on it. A concatenated
  operation takes its CRSs from its first and last steps, as PROJ's does. PROJ's
  `GENERAL_SHIFT_GTIFF` method, which the factory gives NADCON5 operations with a GeoTIFF
  grid, runs as a `gridshift` step through `general_shift_grid_transformation`, applying the
  grid's ellipsoidal height band unless the source CRS is 2D and the file is the ellipsoidal
  height difference file, as `singleoperation.cpp` writes `no_z_transform`.
- 2026-11-28: the ISO 19111 model holds vertical CRSs (vertical reference frames, dynamic
  frames, vertical datum ensembles and geoid models), compound CRSs and engineering CRSs, as
  `Crs::Vertical`, `Crs::Compound` and `Crs::Engineering` with `is_equivalent_to` ported from
  `crs.cpp` and `datum.cpp`. PROJJSON and WKT1 GDAL, WKT1 ESRI, WKT2 2015 and WKT2 2019 read
  and write them as projinfo 9.8.1 does, the ESRI vertical CRS and datum names coming from
  `data/esri_names.tsv` (1.2 to 1.3 MB). The authority factory builds all 298 current EPSG
  vertical, 460 compound and 15 engineering CRSs and their datums by code. Registry format 3
  adds the 264 current vertical datums, 14 engineering datums, the vertical coordinate
  systems, and the 797 current EPSG operations whose source or target CRS is not geodetic
  in a section of their own with their grid alternatives, which
  `registry::non_geodetic_operation` looks up and `operations_between` leaves out. The
  factory raises for those operations. The blob grows from 1,047,886 to 1,163,794 bytes.
- 2026-11-28: `horizontal_shift_grid` reads PROJ's GeoTIFF grids through geotiff-reader,
  each IFD a subgrid, with band roles, units and sign from GDAL_METADATA as `grids.cpp`
  reads them. `grid_transformation_from_epsg_method` now takes both ellipsoids and the
  interpolation CRS, and adds NADCON5 2D (1074), ported from `gridshift.cpp` with its
  biquadratic interpolation and single-step inverse, and the IGN geocentric translations
  by grid (1087), ported from `xyzgridshift.cpp`. `epsg_grid_operation(code)` reads an
  EPSG grid operation's inputs from the registry. `examples/grid_operation_batch.rs` runs
  an EPSG operation by code on a directory of grids and replaces
  `grid_transformation_batch`. `Transform` does not use the store yet. The workspace
  needs Rust 1.87, the minimum geotiff-reader declares.
- 2026-11-28: GeoTIFF registration reads headers and metadata only, and pixels are read a
  block at a time when a point needs them, with the 12 block cache of `grids.cpp`, so a
  small file declaring a huge raster no longer allocates it. Reading stops at the first IFD
  after IFD 0 that PROJ cannot read and keeps the grids before it. A NaN node in a 256 by
  256 float32 tile with no nodata gives NaN in `gridshift` as in PROJ, and the inverse
  iterations of `hgridshift` and `gridshift` stop on a NaN difference as PROJ's do. CI
  fetches the six proj-data grids of `horizontal_shift_grid_proj_data_geotiff` from
  cdn.proj.org, and those tests fail on a missing grid when `PROJICIO_PROJ_DATA_DIR` is set.
- 2026-11-27: `operation_factory::CandidateOperations` lists the operations PROJ 9.8.1's
  `proj_create_crs_to_crs` considers between two ISO 19111 CRSs and converts a point with the
  one `proj_trans` picks there, ported from `coordinateoperationfactory.cpp`, `crs_to_crs.cpp`
  and `trans.cpp`. `convert` raises where only a ballpark answer exists,
  `convert_allowing_ballpark` returns it, and `at_epoch` makes time-dependent operations
  candidates. `examples/candidate_operations_batch.rs` runs it under `compare.py`.
  `Transform` does not use it yet.
- 2026-11-27: `tools/proj-agreement` measures the full scope: from EPSG:4326, or
  EPSG:4979 for targets with a height, to all 7199 current EPSG CRSs of every kind, and
  all 2782 current EPSG operations, with heights, geocentric coordinates and the
  coordinate epoch 2025.0 for dynamic CRSs and time-dependent operations. A case passes
  within 1 cm of cs2cs or when both refuse. The two earlier scores stay as sub-scores.
  The `transform_batch` example reads `from to c1 c2 [c3 [epoch]]` and answers `error`
  for lines with a height or an epoch. `candidate_operations_batch` converts with
  `convert_allowing_ballpark`, since cs2cs answers with a ballpark operation where no other
  exists.
- 2026-11-27: `horizontal_shift_grid`, projicio's own store of horizontal datum shift
  grids, reads NTv2, NTv1 and CTable2 files with their subgrids, ported from PROJ's
  `grids.cpp`. `grid_transformation_from_epsg_method` runs the NTv2 (9615), NTv1 (9614) and
  NADCON (9613) methods on a registered grid under any name PROJ accepts for it, in reverse
  where proj.db says so for EPSG's file name and forward for PROJ's. GeoTIFF grids raise, so NADCON5 (1074) and the IGN geocentric
  translations (1087) do too. `examples/grid_transformation_batch.rs` runs one case per
  stdin line. `Transform` and the wasm bindings still use `grids`.
- 2026-11-27: `iso19111::authority_factory` builds CRSs, datums, ensembles, ellipsoids,
  prime meridians, coordinate systems, units, conversions and coordinate operations from
  the registry, following PROJ's `AuthorityFactory`. `iso19111::CoordinateOperation` covers
  transformations, point motion operations and concatenated operations, with PROJJSON read
  and write, and `Transformation` carries its accuracy, areas of use and interpolation CRS.
  The registry adds proj.db's 84 PROJ-authority operations between EPSG geodetic CRSs and
  datum anchor epochs, and looks operations up by `OperationCode`. Registry format 2, the
  blob grows from 1,038,742 to 1,047,879 bytes.

### Changed

- 2026-12-08: A parsed "Inverse of" affine, similarity, seismic bin grid, 3D affine, Change of
  Vertical Unit, Height Depth Reversal or VERTCON transformation runs inverted, as `cct -I`
  runs the forward operation, where PROJ 9.9.0 refuses it with "Unimplemented" because
  singleoperation.cpp matches these methods by EPSG code or exact name. This is a deliberate
  difference from PROJ, and a test of each method holds it.
- 2026-12-08: A parsed "Inverse of" Helmert matched by name runs and writes inverted, `+inv
  +proj=helmert`, as PROJ 9.9.0 runs and writes EPSG's own inverse, where projicio ran and
  wrote it forward as `exportToPROJStringGeneric` does. The bound PROJJSON of EPSG:6989 at 32
  35 gives `cs2cs EPSG:6989 EPSG:4326`'s 32.000369294 35.000699500, where it was about 155 m
  off.
- 2026-12-08: The time-specific Helmert methods EPSG:1065 and 1066 run and write as the seven
  parameter Position Vector and Coordinate Frame Helmerts at their transformation reference
  epoch, parameter EPSG:1049, or without a coordinate epoch, as IOGP guidance note 7-2 section
  4.2.6 applies them to coordinates at that epoch, where they raised as PROJ 9.9.0's
  "Unimplemented" does. The epochs compare exactly. At another coordinate epoch they refuse
  each point, and the operation search counts them as PROJ cannot export them, so EPSG:9027,
  9079, 9091 and 9225 at 2025 fall through to the operation cs2cs runs, and EPSG:4922 to 7677
  keeps the ballpark operation. Without an epoch or at 2002.0, EPSG:7702 runs as
  `+proj=helmert` with its seven parameters, ahead of the ballpark operation cs2cs falls back
  to. `OperationContext` has a `coordinate_epoch` field, which `CandidateOperations` sets from
  its epoch.
- 2026-12-08: Geographic3D to Depth (txt) and (gtx), EPSG:1116 and 1121, run as a geoid model
  with the height reversed for the depth CRS, as the other Geographic3D to Depth methods do,
  where they raised as PROJ 9.9.0's "Unimplemented" does. EPSG:12217 at 53 4 10 gives the
  depth 31.181, the negated height of `cct -I +proj=vgridshift +grids=nl_nsgi_nllat2018.tif`.
- 2026-12-08: A grid step between two vertical CRSs in a concatenated operation reads its grid
  at the latitude and longitude of the geographic CRS of a step before it, and the PROJ string
  converts them to radians around the vgridshift, where it read them as longitude and latitude
  in degrees, and PROJ 9.9.0 stops with "Mismatched units between step 4 and 5". EPSG:11505,
  ETRS89-AUT [2002] to GHA height (2), runs as cct runs PROJ's pipeline with the second
  vgridshift moved before the steps back to degrees. EPSG:11505 reads its second grid at the
  ETRS89 position, where BEV reads it at the MGI one, 0.2 mm apart at the median and 5.7 mm at
  most on a 0.25 degree lattice over Austria.
- 2026-12-08: `tools/proj-agreement/known_divergences.tsv` has a failure column, and
  `compare.py` sets a listed case apart while it fails as that column says, so a case where
  cs2cs runs another operation can be listed too. It lists the 13 cases where projicio runs
  EPSG:11505, a Geographic3D to Depth (gtx) operation or a time-specific Helmert that PROJ
  9.9.0 cannot run and that failed in the agreement run with proj-data: 10 CRS cases from
  EPSG:4326 or 4979 and the operation cases EPSG:11505, 12217 and 12219.
- 2026-12-08: `DerivedGeographicCrs::base_crs` and `DerivedGeodeticCrs::base_crs` are a
  `DerivedGeodeticBaseCrs`, a geographic, geodetic, derived geographic or derived geodetic CRS
  as PROJ's `DerivedGeographicCRS::baseCRS` is. `ProjectedCrs::base_crs` stays a
  `GeodeticBaseCrs`, as io.cpp reads no projected CRS on a derived base.
- 2026-12-08: On wasm32-unknown-unknown, projections, geodesics and the deformation step
  compute hypot with Dekker's exact products in place of the three fma calls of libm's
  correctly rounded hypot, as wasm32 has no fused multiply-add instruction and
  compiler_builtins runs fma in software. Results are libm's bit for bit, checked over 80
  million argument pairs. In the wasm bench, EPSG:4326 to 32618 went from about 185 to 150
  ns per point and an ESRI WKT of UTM 18N to EPSG:4269 from about 260 to 190. Other targets
  keep the platform hypot.
- 2026-12-08: The operation search raises where building a registry CRS it matched fails,
  where it skipped the CRS as PROJ's catch does. Every registry CRS builds, and a test holds
  that.
- 2026-12-08: `ProjectedCrs::base_crs` is a `GeodeticBaseCrs`, a geographic CRS or a geodetic
  CRS as PROJ's `ProjectedCRS::baseCRS` is, and `Crs::extract_geographic_crs` gives `None`
  for a projected CRS on a spherical planetocentric base.
- 2026-12-08: WKT and PROJJSON write an IAU_2015 identifier as authority IAU with version
  2015, `ID["IAU",49900,2015]`, and read that identifier back as IAU_2015, through proj.db's
  `versioned_auth_name_mapping` as `Identifier::_exportToWKT` and io.cpp's `buildId` do. WKT1
  writes `AUTHORITY["IAU","49900"]`.
- 2026-12-08: A WKT base CRS whose identifier names a geographic CRS of any authority takes
  that CRS's coordinate system, as io.cpp's `buildGeodeticCRS` does, where only EPSG ones did.
- 2026-12-08: `Crs::extract_vertical_crs` returns an `ExtractedVerticalCrs`, a vertical CRS or
  a DerivedVerticalCRS, as proj's extractVerticalCRS gives a DerivedVerticalCRS itself, so an
  operation from a compound CRS with a derived vertical CRS converts its height, where it left
  the height unchanged.
- 2026-12-08: PROJ strings write a negative zero as 0, as sqlite3_snprintf does in proj's
  internal::toString.
- 2026-12-08: `Crs::identify()` is `Crs::identify_in(authority)`. `OperationAuthority::Any`
  searches the geodetic, projected, vertical and compound CRSs of every proj.db authority,
  as `projinfo --identify` does, so `+proj=longlat +ellps=GRS80` finds projinfo's 287 EPSG,
  ESRI, IGNF and OGC CRSs in its order. `OperationAuthority::Epsg` searches EPSG CRSs only,
  as before. The search through ESRI's text definitions is not ported.
- 2026-12-08: PROJ string pipelines follow PROJ 9.9.0 in more cases. A deformation `+grids`
  step outside every grid shifts by HUGE_VAL as deformation.cpp does, and xyzgridshift fails
  the point. An optional `@` grid of the wrong format is left out of a grid list. A pipeline
  refuses a step its simplified string drops, as `createFromPROJString` builds the string as
  given first. A pipeline reads its ellipsoid from every parameter and then from those before
  the first `+step`, as init.cpp and pipeline.cpp do, falling back to WGS 84 and GRS80 where
  each read fails. An affine step beside its inverse has the `+proj=noop` operation key.
- 2026-12-08: unitconvert raises for a modified Julian date past year 2147483647 to
  decimalyear, where PROJ's year count wraps or never returns.
- 2026-12-08: `Crs::from_proj_string` raises `Error::Proj` with PROJ's error code where the
  projection's setup refuses the string, an unknown `+proj=` included, as pj_init does.
- 2026-12-03: A PROJ string step reads `+pm=paris` as 2d20'14.025"E from PROJ 9.9.0's
  datums.cpp table, as init.cpp does, where it read EPSG's 2.5969213 grads, 3.3e-9 degrees
  east of it.
- 2026-12-03: An hgridshift step or `+nadgrids` whose grids are all `@` and unregistered passes
  every point through, as PROJ 9.9.0's hgridshift.cpp does, where it raised at creation.
- 2026-12-03: `+t_final=now` reads the date in local time, as PROJ 9.9.0's `pj_parse_t_final`
  does through `localtime_r`, where it read the UTC date. projicio-core depends on `jiff`
  outside wasm32-unknown-unknown for the system time zone.
- 2026-12-03: gridshift and xyzgridshift steps fail each point in a grid whose bands or units
  they cannot read, as PROJ 9.9.0's gridshift.cpp and xyzgridshift.cpp do, where they raised
  at creation. gridshift fails it as outside the grid.
- 2026-12-03: A Helmert method matched by name runs and writes forward as PROJ 9.9.0's
  `exportToPROJStringGeneric` does, with its "CF" and "PV" names and the 15 parameter
  time-dependent form, where a parsed "Inverse of" one of these ran inverted.
- 2026-12-03: The duplicate-removal key writes a geoid model's and a VERTCON's step as the same
  vgridshift PROJ writes, keys an affine step by the PROJ string, whatever its method, and
  gives no key to a parsed "Inverse of" Change of Vertical Unit, Height Depth Reversal or
  affine method, whose PROJ string PROJ cannot write.
- 2026-12-03: The EPSG affine and 3D affine steps run through the PROJ string executor's
  affine.cpp port, where each had its own copy of the matrix arithmetic.
- 2026-12-03: `ProjPipeline` runs the `+towgs84` and `+nadgrids` shift of a step inside
  fwd.cpp's `fwd_prepare` and inv.cpp's `inv_finalize`, as PROJ 9.9.0 does, so `+geoc`
  converts the latitude on the WGS 84 side of the shift and `+over` keeps the longitude
  unwrapped through it. A forward shift leaves a missing time unset, as 9.9.0's
  `fwd_prepare` does, where it gave the point the time 0.
- 2026-12-03: a `+nadgrids` list of `@` grids none of which is registered passes points
  through unchanged, as hgridshift.cpp does with no grid found, where `ProjPipeline::new`
  raised.
- 2026-12-03: `+towgs84` on `geocent` runs its helmert on the angles, as PROJ 9.9.0 does
  without a WGS 84 cart step, where it raised `OperationNotExecutable`. molobadekas refuses
  `+towgs84` with `convention=coordinate_frame`, as helmert.cpp does, where it ran.
- 2026-12-03: the ellipsoid `ProjPipeline::ellipsoid` gives a pipeline is that of its
  parameters before the first `+step`, then of the first ellipsoid parameter of its steps,
  and WGS 84 without one, as pipeline.cpp `set_ellipsoid` reads it, where a `+datum` before
  the first `+step` gave that datum's ellipsoid and no ellipsoid parameter gave GRS80. A
  pipeline with parameters before its first `+step` stays a pipeline, as PROJ's
  `PROJStringFormatter::toString` keeps it.
- 2026-12-03: `ProjPipeline::new` refuses `+init=epsg:` and `+init=IGNF:` with
  `InvalidOpWrongSyntax`, as `proj_create` does by default, and the new
  `ProjPipeline::new_with_proj4_init_rules` expands `+init=epsg:` from the registry as
  `ProjPipeline::new` did. The gie runner follows `use_proj4_init_rules`, so the nine GIGS
  `.failing` files without it fail every case, as in PROJ, and their 280 cases leave
  `gie_passing.txt`.
- 2026-12-03: `ProjPipeline` runs an `+init=` outside a pipeline as io.cpp
  `createFromPROJString` does: the init file's section followed by the step's own words,
  or under PROJ.4 init rules the `+init=epsg:` CRS, whose every point fails with
  `InvalidOpIllegalArgValue`. An `+init=` beside a `+proj=` or before the first `+step`
  expands into the step after the step's own parameters. These raised
  `OperationNotExecutable`. `+init=IGNF:` under PROJ.4 init rules still does, the registry
  holding no IGNF objects.
- 2026-12-03: `ProjPipeline` refuses an inverted pipeline step whose PROJ setup leaves no
  inverse, such as urm5, a singular affine or an ob_tran of one, with `OtherNoInverseOp`,
  and a forward step without a forward, an ob_tran of a step without a 2D fwd, with
  `InvalidOpWrongSyntax`, as pipeline.cpp does at creation, where the first point raised.
  `ClassicProjection` has `has_inverse` and `has_forward`, false for a projection without
  that direction.
- 2026-12-03: ob_tran with `+o_proj=pipeline` is refused with `InvalidOpIllegalArgValue`,
  as ob_tran.cpp refuses the pipeline without steps it builds, where it raised
  `OperationNotExecutable`.
- 2026-12-03: `Transform::new` keeps time-dependent operations as candidates when no epoch is
  given, as `proj_create_crs_to_crs` does, and a time-dependent Helmert without an epoch runs
  at its reference epoch, as helmert.cpp does, where it raised. EPSG:4979 to EPSG:4938 runs
  the inverse of GDA94 to WGS 84 (G1762) (1) at 2020, as cs2cs 9.9.0 does, where it ran a 3 m
  candidate 1.8 m away.
- 2026-12-03: projicio-core's license is `MPL-2.0 AND Apache-2.0 AND BSD-3-Clause AND MIT`,
  since the polyhedral port includes DGGAL (BSD-3-Clause) and gl-matrix (MIT) code.
- 2026-12-03: the gie runner runs every case after an `operation` on one `ProjPipeline`, as gie
  runs them on one PJ, so gridshift.gie line 189 passes.
- 2026-12-03: `data/crs_and_vertical_datum_names.tsv` is regenerated from PROJ 9.9.0's
  proj.db, so identify finds the CRSs EPSG v13.102 added or renamed by their name, as
  `ETRS89-SWE [SWEREF 99]` for EPSG:4619, and no longer by the aliases v13.102 dropped. It
  was still the 9.8.1 table, so these CRSs identified at 70 where projinfo gives 100.
- 2026-12-03: Errors PROJ reports with an error code raise `Error::Proj` carrying it as
  `ProjErrorCode`, named after proj.h's `PROJ_ERR_` constants: invalid and out-of-domain
  coordinates, points outside a grid, missing times, steps without an inverse, and the
  setup refusals of `ProjPipeline`, a grid it cannot open included. `Error::InvalidCoordinate`
  is gone. The gie runner checks `expect failure errno` against the code where it skipped it.
- 2026-12-03: Tests name EPSG v13.102 records where v13.102 renamed, deprecated or dropped
  the old ones: EPSG:12217, 12218, 12091, 11523, 11057, PROJ:WGS_84_G1762_TO_EGM2008 and the
  vertical pair 4440 to 7839, with fixtures regenerated by PROJ 9.9.0.
- 2026-12-03: giving a concatenated candidate operation new source and target CRSs also gives
  them to its first step's source and its last step's target, as PROJ's setCRSsUpdateInverse
  does, so its steps run and are written between those CRSs. The duplicate check keys a Helmert
  step between geographic CRSs as the axis and unit conversions of both CRSs around the Helmert
  step, which merge with the steps beside it as in PROJ's PROJ string. EPSG:4937 to
  PROJ:S_JTSK_BALTIC_HEIGHT keeps the two ballpark vertical candidates through ETRS89-SVK
  [SKTRF09] that PROJ 9.9.0 lists.
- 2026-12-03: CRS reading follows PROJ 9.9.0. WKT1 and PROJ string conversions are named
  "unknown", where they were "unnamed", and the ESRI Gauss Kruger one "unknown (Gauss
  Kruger)". WKT axes named Easting and Northing without an abbreviation get E and N. A
  projected CRS promoted to 3D has its ellipsoidal height in the unit of its first axis, and
  a WKT1 COMPD_CS whose ellipsoidal VERT_CS unit differs from the projected CRS unit raises.
  Two adjacent translation-only helmert steps sum when either is inverted, and two inverted
  helmerts with opposite values are dropped.
- 2026-12-03: `create_operations` follows PROJ 9.9.0's operation search. Between a CRS on a
  datum ensemble and one on another datum it adds the operations through the ensemble's
  members, so EPSG:3906 to EPSG:4258 also lists the MGI 1901 operations to ETRS89-SVN,
  ETRS89-SRB and ETRS89-XKX. Compound to compound searches also go through the 3D form of a
  vertical transformation's interpolation CRS, operations with an xyzgridshift step sort
  ahead once accuracy and area tie, and the NTF (Paris) tie-break uses the ETRS89-FRA
  [RGF93 v1] names.
- 2026-12-03: spherical aeqd, aitoff and wintri forwards take the angular distance from atan2
  as PROJ 9.9.0 does, which keeps accuracy near the centre and the antipode. aitoff inverts in
  closed form on the whole ellipse, where it iterated, so `+over` gives longitudes past 180.
  The inverse of a transformation named "Inverse of X" is named "X".
- 2026-12-03: the projinfo, cs2cs and cct fixtures under `tests/data` and the tool output the
  tests quote are PROJ 9.9.0's with EPSG v13.102, where they were PROJ 9.8.1's, and the
  `test_operationfactory` excerpts are cut from 9.9.0. `crs_axes.tsv` adds the eight EPSG CRSs
  the 9.9.0 gie suites name. EPSG:11005 and PROJ:EPSG_6364_TO_EPSG_5703 keep their 9.8.1
  fixtures, as 9.9.0 builds neither.
- 2026-12-02: the gie and GIGS suites under `tests/data` are PROJ 9.8.1's, where they were
  PROJ master 8cf4fde's. builtins.gie and epsg_grid.gie lose master's cases, hourglass.gie,
  interrupted.gie and the two tinshift_gpkg files go, and GIGS 5110 is `5110.gie.failing`.
  test/gie passes 5444 of 6753. projicio-core's licence is `MPL-2.0 AND Apache-2.0`, for
  `by_proj_name/patterson.rs`.
- 2026-12-02: the gie runner runs `step init=epsg:A inv step init=epsg:B` pipelines through
  `ProjPipeline`, where it ran them through `Transform` between the two EPSG CRSs. GIGS passes
  1483 of 1866, up from 1432, and 5208 passes all 42 cases, as PROJ does. `crs_axes.tsv` drops
  its CRS type column and the codes only those pipelines named.
- 2026-12-01: one port of PROJ's `createObjectsFromNameEx`, `identify::objects_named`, serves
  `identify`, the GeoTIFF keys and the operation search, with the authority, the approximate
  match and the result limit as arguments. It reads every table from
  `data/crs_and_vertical_datum_names.tsv` and the geodetic datum rows of
  `data/esri_names.tsv`, finds exact names through an index by name length, and canonicalizes
  names for approximate matches once per table. The name table now holds geocentric and other
  geodetic CRS names, and `data/esri_names.tsv` drops its EPSG CRS aliases, which only the
  identify search read. The vertical datum search in the operation search now keeps every
  match when one of two matches is a dynamic datum, as PROJ's type comparison does, and no
  proj.db 9.8.1 name reaches that case.
- 2026-11-30: a CRS built from a registry code is built once per process and shared as an
  `Arc<Crs>`, as PROJ's `DatabaseContext` caches it in `getCRSFromCache`. The source,
  target and interpolation CRSs of registry operations, the CRS of an EPSG code given to
  `Transform` and the registered CRS a source or target resolves to come from that cache.
  `filter_results` and `filter_and_sort` move the operations they keep where they copied
  them, `filter_and_sort` twice. `GeodeticDatum::is_equivalent_to` compares an ensemble
  through its first member in place where it built a reference frame. Looking up a CRS by
  name compares the names of one table and length only, and finds an official name by
  binary search, where both scanned all 28,906 names. EPSG:4326 to 32618 makes 442
  allocations per `Transform::new` where it made 1786, and Amersfoort to WGS 84 makes 1001
  where it made 2701. A repeat `Transform::new` went from 137 to 72 µs for Amersfoort to
  WGS 84, 181 to 118 for NAD27 to NAD83, 77 to 22 for EPSG:4326 to 32618 and 228 to 46 for
  an ESRI WKT.
- 2026-11-30: a GeoTIFF grid keeps every block it decodes for the life of the grid, one
  slot per block read without a lock, where it kept the last 12 behind a lock as PROJ does.
  Memory grows to the decoded size of the blocks points touch, 150 MB for all of
  `us_nga_egm08_25.tif`. NAD27 to NAD83 over CONUS went from 253 to 223 ns per point,
  PROJ 9.8.1 takes 213.
- 2026-11-30: operations, `BoundCrs` and `GeoidModel` hold their CRSs as `Arc<Crs>`, and
  `GeodeticDatum` holds its reference frame or ensemble in an `Arc`, as PROJ shares them
  through `std::shared_ptr`. Building candidate operations shares these where it copied
  them. EPSG:4326 to 32618 makes 1786 allocations per `Transform::new` where it made 6495.
  A repeat `Transform::new` went from 250 to 78 µs for EPSG:4326 to 32618, 270 to 139 for
  Amersfoort to WGS 84, 280 to 183 for NAD27 to NAD83 and 280 to 227 for an ESRI WKT.
- 2026-11-30: picking among several candidate operations no longer runs four `fmod` calls
  per point, which the compiler had hoisted out of the branch for longitudes past 540
  degrees, and the `gridshift` biquadratic interpolation runs as loops in place of closures
  that were not inlined. In ns per point, NAD27 to NAD83 over CONUS went from 306 to 253
  and Amersfoort to WGS 84 from 224 to 198, where PROJ 9.8.1 takes 213 and 245.
- 2026-11-30: GeoTIFF grid interpolation reads the nodes of one point through a
  `BlockReader`, which locks the block cache once per block where every node locked it and
  divided to find its block. `gridshift` keeps its window on the stack. NAD27 to NAD83 over
  CONUS (NADCON5 and NADCON) went from 460 to 306 ns per point, PROJ 9.8.1 takes 213.
- 2026-11-29: one `proj_to_string`, PROJ's `internal::toString(double, precision)`, writes
  the accuracy and epochs of synthesized operations, the summed accuracy of proj.db's
  concatenated operations, merged Helmert translations, WKT numbers and the Web Mercator
  PROJ4 extension. Accuracies and epochs now fall back to 14 digits when 15 show ten nines
  in a row, and below 1e-4 or from 1e15 they are written with an exponent, `1e-05` in place
  of `0.00001`, as PROJ writes them.
- 2026-11-29: the inverse of a PROJ-based operation keeps the steps of the operation it
  inverts and sets the new `ProjBasedOperation::inverse`, as `PROJBasedOperation::inverse`
  keeps the forward exportable and flips `inverse_`, where it held each step inverted. A step
  that was itself an inverse keeps its name, so EPSG:4979 to WGS 84 + NAVD88 height runs
  "Inverse of NAD83(2011) to NAVD88 height (3)" where `steps` named it "Inverse of Inverse of
  NAD83(2011) to NAVD88 height (3)". Running the operation, its step count and the key
  `removeDuplicateOps` compares invert the steps as before. Caller-visible: code building a
  `ProjBasedOperation` sets `inverse`.
- 2026-11-29: `epsg::Extent` has its bounds in `bounds: Option<ExtentBounds>`, `None` for the
  15 extents proj.db records with no bounding box that the registry now holds. Registry
  format version 5 writes their four bounds as NaN. `applies_at` gives `None` for a CRS whose
  extent has no bounds.
- 2026-11-29: an epoch change inside a datum pivot runs as in PROJ 9.8.1, where it raised.
  The point motion operation of the source pivot CRS, or else of the target pivot CRS, runs
  between the two epochs next to the pivot transformation, and the steps after it run at the
  target epoch, as PROJ's `set +v_4` after the deformation step makes them. `EPSG:8254@2010`
  to `EPSG:7912@2020` matches `cs2cs`. The inverse of a geographic/geocentric conversion
  (9602) keeps method 9602, as PROJ's `Conversion::inverse` builds it, so a conversion
  followed by its inverse cancels when a pivot is concatenated.
- 2026-11-28: `CandidateOperations::operations()` and `Transform` leave out operations whose
  grid is not registered, as cs2cs with PROJ's shipped proj.ini does. Find the grids to
  register with `missing_grids` or `operations_with_known_grids_available`.
- 2026-11-28: `Transform` converts three coordinates for every CRS kind `CandidateOperations`
  takes, geocentric, geographic 3D, vertical, compound and engineering included, where
  `Transform::new` raised `Error::UnsupportedCrs`. That includes the deprecated CRSs of those
  kinds and EPSG:8449, the deprecated geographic 2D CRS with three axes, which a test
  compares with `cs2cs`. `convert` takes and returns a `Coord3d { x,
  y, z }` and `convert_batch` a slice of them, in place of `(f64, f64)`. A 2D CRS passes the
  height through as `cs2cs` does with a third input column, except to a vertical target, where
  a 2D source's z is an ellipsoidal height. A vertical CRS keeps the horizontal axis order of
  the operation that runs, so EPSG:5773 to EPSG:4979 takes latitude first and EPSG:4979 to
  EPSG:5773 returns latitude first. The CLI reads an optional z after y and prints three
  values. `transform_batch` converts lines with c3 in place of refusing them. The wasm
  `transform_coordinates` keeps its flat x,y pairs and sends height 0, and raises for a
  geocentric or vertical target, whose height it cannot return. Tests compare EPSG:4979 to
  EPSG:7415 (RD New + NAP height) and back with the Dutch grids, EPSG:4979 to a UTM zone, to
  EPSG:4978 and to EPSG:5773 (EGM96 height) and back, a geocentric PROJ string to EPSG:4979,
  a vertical offset between two vertical CRSs, and a 2D to 2D Helmert keeping the height, with
  `cs2cs`, and EPSG:5800 (an engineering CRS) to EPSG:4326 raises as `cs2cs` fails.
- 2026-11-28: `convert` on `Transform` and `CandidateOperations` answers as `proj_trans` and
  `cs2cs` do, ballpark answers and points outside every area of use included, where it used
  to raise `Error::NoOperation`. `convert_allowing_ballpark` and the CLI's `--allow-ballpark`
  are removed. `with_options` on both types takes `CrsToCrsOptions { allow_ballpark,
  only_best }`, PROJ's `ALLOW_BALLPARK=NO` and `ONLY_BEST=YES`, and the CLI takes
  `--no-ballpark` and `--only-best` as `cs2cs` does.
- 2026-11-28: the operation sort counts the steps of each candidate's PROJ string, as
  `FilterResults::sort` does, so EPSG:4326 to GDA94 and GDA2020 CRSs runs the null
  transformations EPSG:1150 and EPSG:8450 as cs2cs does, where it ran the 1.8 m Helmert
  EPSG:9688 or EPSG:9690. The count follows `PROJStringFormatter::toString` for axisswap,
  the xy, z and xyz unitconvert rules, push and pop, cart, longlat with a prime meridian,
  a helmert, grid shift or longlat beside its inverse and adjacent 3-parameter helmerts
  summed. Grid operations count whether or not their grid is registered, NADCON5 2D
  included. An operation with a vertical, PROJ-based, affine, Cartesian grid offset or
  xyzgridshift step counts as none. Execution is unchanged.
- 2026-11-28: an area of use is proj.db's extent description, not the extent name, so
  per-point selection prefers an onshore operation over an offshore one as
  `pj_get_suggested_operation` does: Batavia to WGS 84 in the western Bali Sea runs
  EPSG:8452 as cs2cs does, not the offshore EPSG:1814. 94 extents disagree between name and
  description on "- offshore". Registry PROJJSON and WKT write projinfo's area text. The
  registry's extent records hold the description in place of the name,
  `registry::Extent::name` is replaced by `description`, and the format version goes from 3
  to 4.
- 2026-11-28: an operation through method 9824 (Transverse Mercator Zoned Grid System, the
  UTM grid systems EPSG:32600 and EPSG:32700) raises `OperationNotExecutable`, as PROJ 9.8.1
  writes no PROJ string for it. `from_epsg_method` still builds the projection.
- 2026-11-28: the registry holds the 525 deprecated EPSG CRSs (151 geodetic, 362 projected,
  11 compound, 1 vertical) and the deprecated datums, ellipsoids and conversions they use, so
  `create_coordinate_reference_system` builds them as PROJ 9.8.1 does and `Transform`
  converts 433 of the 440 deprecated geographic 2D and projected 2D ones, EPSG:900913 and
  EPSG:4140 included, which raised `NoSuchAuthorityCode` before. It raises for the 6 PROJ cannot write
  as a PROJ string either (EPSG:2297, 2298, 2300, 2302, 3752 and 7082) and for EPSG:8449,
  whose coordinate system has three axes. A conversion whose EPSG method has no mapping runs
  the method PROJ finds by name, with a missing scale factor taken as 1 and any other missing
  parameter as 0, and one named Popular Visualisation Mercator runs as web Mercator on
  WGS 84, as `Conversion::_exportToPROJString` does, which converts EPSG:3785, 3786, 32662
  and 32663. `from_epsg_method` runs method 1029 as 1028. `GeographicCrs`, `GeodeticCrs` and
  `ProjectedCrs` have a new public field `deprecated`, which breaks struct literals of them
  outside projicio. The authority factory and a WKT name ending in ` (deprecated)` set it, and
  WKT1 GDAL writes that suffix after the name of a deprecated CRS, as projinfo does.
  PROJJSON, WKT2 and WKT1 ESRI write no mark. `registry::is_current_crs` answers whether EPSG
  still lists a CRS. The searches PROJ runs with `deprecated = 0` (CRSs of a datum or an
  ellipsoid, the datum pivot lists, the vertical CRSs of a datum) leave deprecated CRSs out,
  and `promoteTo3D` and `demoteTo2D` find their same-named CRS through the name search of
  `createObjectsFromName`, keeping its first result only when `is2DPartOf3D` passes, as PROJ
  does. Operations stay current only, as PROJ never uses a deprecated one, so the 598
  deprecated EPSG operations raise in `create_coordinate_operation`. The blob grows from
  1,355,966 to 1,370,860 bytes and the format version stays 4.
- 2026-11-28: `Transform` runs on the ISO 19111 model and `CandidateOperations`, so it picks
  the operation PROJ 9.8.1's `proj_create_crs_to_crs` picks and NAD83 is no longer WGS 84.
  Each side is an EPSG code, WKT, PROJJSON, or a PROJ string read by a port of io.cpp's
  `PROJStringParser` (geographic, geocentric and projected CRSs for every method
  `from_epsg_method` implements, `+datum`, `+ellps`, `+towgs84` and `+nadgrids` as BoundCRSs,
  `+pm`, `+units`, `+axis`), legacy input only, which drops the parameters PROJ never reads and
  raises for the ones PROJ keeps in a PROJ4 extension. `Transform::new` raises
  `Error::UnsupportedCrs` naming the CRS for geocentric, 3D, vertical, compound and
  engineering CRSs. `convert` swaps a CRS whose first axis points north to longitude or
  easting first, as `proj_normalize_for_visualization` does, and raises `Error::NoOperation`
  naming the pair where PROJ's answer is a ballpark one, `convert_allowing_ballpark` returns
  it, and `Transform::at_epoch` takes a coordinate epoch. Grids register into
  `horizontal_shift_grid` before `Transform::new`, EPSG grid operations and `+nadgrids` lists
  run on them, and operation selection counts a registered grid as available.
  `transform_batch` and `candidate_operations_batch` take a grid directory as their first
  argument, which `compare.py --proj-data` passes, and `candidate_operations_batch` converts
  lines with a height.
  `missing_grids(spec)` lists the grids the candidate operations to WGS 84 need, and raises
  for a spec it cannot read. The wasm build embeds the registry and keeps
  `transform_coordinates`, `register_grid`, `registered_grids` and `missing_grids`, which
  now throws for an unreadable spec. The CLI loses `projicio info` and gains
  `--allow-ballpark`. The gie runner and `proj_parity` run on the new `Transform`.
- 2026-11-28: a WKT GEOGCRS with an authority code and axes equivalent to the registry's
  takes the registry's axes, as PROJ's `buildGeodeticCRS` does (`latitude` reads as
  `Geodetic latitude`), and WKT1 GDAL writes an unidentified datum whose name matches one
  EPSG datum with underscores (`WGS_1984`).
- 2026-11-28: projicio is licensed under MPL-2.0, was AGPL-3.0-or-later. `deny.toml` no
  longer allows AGPL dependencies. The README keeps the overview and quick start, and the
  detailed sections moved to `docs/guide.md`.
- 2026-11-28: the registry keeps every float as the double proj.db stores, which is the
  value PROJ's `AuthorityFactory` reads, where it kept 15 significant digits. WKT1
  written from the registry now has projinfo's Paris meridian in grads (2.33722917) and
  Everest 1830 inverse flattening in Indian feet (300.801725543355). The format version
  stays 2.
- 2026-11-27: the 23 Lambert Azimuthal Equal Area and Equidistant Cylindrical EPSG
  codes, EPSG:3035 and EPSG:4087 among them, take projicio's own path through
  `from_epsg_method` instead of proj4rs. proj4rs has PROJ's formulas from before 9.7's
  exact inverse authalic latitude and 9.8's ellipsoidal Equidistant Cylindrical, so
  EPSG:4087 was 25 km off cs2cs 9.8.1 in northing and the EPSG:3035 inverse 7e-9 degrees.
  `epsg::support` reports them as native. `NativeCrs::from_definition` is removed.
- 2026-11-05: `Transform::new` and `missing_grids` refuse a WKT past 64 KiB or
  nested past 32 levels before parsing it, because proj4wkt recurses once per
  `[` with no limit and a stack overflow aborts the process.
- 2026-11-04: CI and the release workflow call the reusable workflows in
  `GeoLang/.github`. The `projicio-<target>.tar.gz` archives are unchanged.
- 2026-09-16: docs match the code. The README breaks the 12 unresolvable codes
  into their four causes with a count each, where it read as one empty
  definition and there are two. The landing page quotes the accuracy the parity
  suite observes against PROJ 9.6 rather than the tolerance it allows, carries
  the CI badge instead of a hardcoded green one, and drops "fast, accurate"
  from the tagline.
- 2026-08-21: landing page no longer lists Cassini-Soldner, Hotine,
  American Polyconic, Equal Earth and Laborde as implemented. The fallback
  engine has no implementation for them.
- 2026-08-15: docs list 11 native projections. Accuracy is native vs PROJ
  to 1 mm, TM 5 mm at a UTM zone edge, not "sub-millimeter".

### Added

- 2026-11-27: `transformation_from_epsg_method` builds a datum transformation between
  geographic CRSs from an EPSG method code, its parameters in SI units and both
  ellipsoids, and `geocentric_transformation_from_epsg_method` the Helmert behind it for
  geocentric CRSs. It covers geocentric translations, position vector, coordinate frame,
  full matrix coordinate frame, their time-dependent forms, Molodensky-Badekas, longitude
  rotation and geographic 2D offsets, ported from PROJ's `helmert.cpp`, `cart.cpp`,
  `affine.cpp` and `singleoperation.cpp`. Time-dependent methods raise without a
  coordinate epoch. `examples/transformation_batch.rs` runs one case per stdin line.
  `Transform` does not use it yet.
- 2026-11-27: `iso19111::Crs::from_wkt` reads WKT1 (GDAL and ESRI) and WKT2 (2015 and
  2019) into the ISO 19111 model, and `Crs::to_wkt` writes all four as PROJ 9.8.1 does,
  ported from its io.cpp. WKT1 TOWGS84 reads as a BoundCRS to WGS 84. An ESRI projected
  3D CRS such as EPSG:9895 writes as `PROJCS[...],VERTCS[...]`, and an ESRI `VERTCS`
  holding a geodetic `DATUM` after a `GEOGCS` or `PROJCS` reads as the 3D CRS PROJ makes
  of it. Vertical, compound, engineering, temporal, parametric and derived CRSs raise
  `UnsupportedCrs` naming the kind. `is_equivalent_to` matches LCC 1SP with 2SP and Mercator A with B through
  `Conversion::convert_to_other_method`, and ignores the base axis order of a projected
  CRS whose base came without axes. ESRI names come from `data/esri_names.tsv`, generated
  from proj.db by `tools/gen-wkt-tables`. Coordinate systems, datum names and projected
  CRSs the reader takes from the registry come from `authority_factory`, so a WKT2 2019
  base CRS has PROJ's "degree" unit, an ESRI ETRS89 projected CRS that EPSG moved to a
  national realization such as ETRS89-NOR takes that base, and a WKT1 datum name that
  matches nothing takes the name of its AUTHORITY datum. `examples/wkt_round_trip.rs`
  checks one CRS per record against projinfo, writing WKT1 from the registry and WKT2
  from the PROJJSON, and comparing each WKT read with projinfo's PROJJSON of the same WKT.
- 2026-11-27: PROJ's gie tests and the IOGP GIGS datasets run against `Transform`, with
  `examples/gie_report.rs` printing passes, failures and skip reasons per file, and
  `tests/proj_gie.rs` failing when a case listed in `tests/data/gie_passing.txt` stops
  passing. The list starts empty.
- 2026-11-27: `from_epsg_method` builds a projection from an EPSG conversion method code,
  its parameters in SI units and an ellipsoid, with no PROJ string in between. It covers
  38 of the 43 methods current EPSG projected CRSs use, ported from PROJ's
  `src/projections` (MIT, notice in `LICENSES/PROJ-MIT.txt`), including the exact
  Poder/Engsager Transverse Mercator. `Transform` does not use it yet.
- 2026-11-27: `iso19111`, the CRS model of ISO 19111 as PROJ 6+ has it: datums and datum
  ensembles, ellipsoids, prime meridians, axes, geographic, geocentric, projected and bound
  CRSs, conversions and Helmert transformations. `Crs::from_projjson` and
  `Crs::to_projjson` read and write PROJJSON as PROJ 9.8.1 writes it, and
  `Crs::is_equivalent_to` compares datum, axes and conversion as PROJ's `isEquivalentTo`
  does, so EPSG:4269 (NAD83) is not EPSG:4326 (WGS 84). `Transform` does not use it yet.
- 2026-11-27: the EPSG registry carries the definitions behind every current geodetic
  and projected CRS (units, ellipsoids, prime meridians, datums and ensembles,
  coordinate systems, conversions) and every current EPSG operation between geodetic
  CRSs (Helmert with rates and epochs, grid with PROJ's CDN file names, other,
  concatenated, supersession), looked up through `projicio_core::registry`. It is
  generated from PROJ 9.8.1 (EPSG v12.029), which CI builds proj.db from and the
  parity job compares against, in place of 9.6.2.
- `LambertAzimuthalEqualArea` (EPSG method 9820), the ellipsoidal Lambert Azimuthal
  Equal Area used by ETRS-LAEA (EPSG:3035).
- Native path built from an EPSG code's own proj4 definition, for the 64 codes proj4rs has
  no projection method for. `epsg::support` reports `Support::Native` for them and
  `Transform` projects them with projicio's own math. Cassini-Soldner, Hotine Oblique
  Mercator, American Polyconic, Equal Earth and Laborde are ported from
  [proj-rust](https://github.com/roteiro-gis/proj-rust) under its MIT OR Apache-2.0 license and
  exposed as `CassiniSoldner`, `HotineObliqueMercator`, `AmericanPolyconic`, `EqualEarth`
  and `Laborde`.
- `projstring::parse` reads a proj4 definition into projection parameters, rejecting any
  definition that carries a parameter it does not fully implement. A rejected definition
  leaves its EPSG code with the classification it already had, so nothing that already
  worked changes engine.

- `Transform::new` accepts a WKT CRS definition (the content of a `.prj` sidecar) on
  either side, WKT1 or WKT2. A WKT naming its EPSG code resolves through that code; a
  codeless one (typical for ESRI `.prj`) is converted to a projstring by `proj4wkt` and
  runs on the fallback engine.

- Fallback transform engine covering 5869 EPSG codes, up from 122. Definitions come from
  the `crs-definitions` crate and are transformed by `proj4rs`, both pure Rust with their
  data embedded at compile time. National grids, State Plane zones and UTM on non-WGS84
  datums now work through the existing `Transform::new` API.
- `epsg::support` and `epsg::is_native` report whether an EPSG code is supported and
  which engine handles it, as `Support::Native`, `Support::Fallback` or
  `Support::Unsupported`.
- `epsg::proj4_definition` returns the embedded proj4 string for a code.
- `Transform::path` reports which engine a transform resolved to.
- `Debug` for `Transform`.
- `projicio info EPSG:<code>` prints support, name and proj4 definition for a code.
- `grids::register_file` and `grids::register_bytes` register an NTv2 datum shift grid at
  runtime, so definitions naming a grid transform accurately once the user supplies the
  `.gsb`. Registering `conus` alone resolves 204 NAD27 codes, including most 1927 State
  Plane zones. No grid data is embedded. Parsing and interpolation are proj4rs's, so a
  registered grid runs through the same code as the rest of the fallback engine.
- `grids::is_registered` and `grids::registered` report what has been registered.
- `Support::NeedsGrid` distinguishes a code whose definition names a datum shift grid
  that has not been registered from one projicio cannot do at all.
- `Error::GridError` for grid registration and missing grid failures.
- `Transform::new` accepts a proj4 projstring on either side, which is how a caller names
  a grid the embedded definition does not mention, as OSTN15 needs for EPSG:27700.
- `projicio --grid NAME=PATH` registers a grid from the CLI, repeatable.
- `projicio-wasm`: WebAssembly bindings exposing `transform_coordinates(from, to, [x0,
  y0, ...])`, built with `wasm-pack --target web`. The new default-on `aeqd` feature of
  `projicio-core` is off in the wasm build because `proj4rs-geodesic` does not compile
  on wasm32.
- Grid registration works on wasm32. `proj4rs` is pinned to a patched fork
  (GeoLang/proj4rs, branch `geolang-0.1.10-wasm-grids`) that compiles its NTv2 parser
  there; the pin retires when upstream releases 0.2.0. `projicio-wasm` exports
  `register_grid(name, bytes)`, `registered_grids()` and `missing_grids(spec)`.
- `grids::missing_grids` reports the datum shift grids a CRS definition still needs,
  none meaning registration is not what blocks it. The names are alternatives: any one
  of them satisfies the definition.
- Parity suite against C PROJ: `tests/proj_parity.rs` runs a corpus of native, fallback,
  datum shift and definition-built cases through a `cs2cs` binary named by
  `PROJICIO_CS2CS` and compares live, with no expected coordinates checked in. A weekly
  CI workflow runs it against a pinned PROJ built from source.
- Binary EPSG metadata registry behind the default-on `registry` feature:
  `epsg::metadata`, `epsg::applies_at`, `epsg::datum_aliases` and
  `epsg::provenance_json` serve names, deprecation flags, areas of use and datum
  aliases for 7627 CRS, generated from PROJ's `proj.db` by `tools/gen-epsg-registry`
  with a provenance manifest, and reproduced byte for byte in CI. Excluded from the
  wasm build. Contains data from the EPSG Dataset, © IOGP, via PROJ.

### Fixed

- 2026-12-08: A conversion by a method PROJ does not know raises `Unsupported conversion
  method: <name>` on its PROJ string, as conversion.cpp does, where it raised as not ported.
- 2026-12-08: A PROJCS whose `+proj=ob_tran` EXTENSION PROJ cannot parse reads as the projected
  CRS, and a PROJ4 EXTENSION that raises any parse error leaves the PROJECTION node to build the
  conversion, as io.cpp does, where they raised.
- 2026-12-08: `Crs::from_projjson` looks a datum ensemble member up by name in every datum table
  and raises `ensemble should have consistent datum types` for a member of another kind, and an
  ensemble without members takes the members of the registry ensemble of its name, as io.cpp's
  buildDatumEnsemble does.
- 2026-12-08: A registry ellipsoid with an inverse flattening of 0 is a sphere, as
  `Ellipsoid::createFlattenedSphere` builds it, so ESRI:104900 read from WKT identifies at 100 %,
  as projinfo does, where it identified at 25 %.
- 2026-12-03: `ProjPipeline` reads the angles of tmerc, utm, stere, omerc and krovak options
  with dmstor, so `+lat_0=45d30'N` is 45.5 degrees, as pj_param does, where it raised.
- 2026-12-03: `ProjPipeline` and `Crs::from_proj_string` refuse `|lat_0|` over 90 degrees and a
  scale factor that is not positive with PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE on every step and
  CRS, krovak, nzmg, webmerc and steps that are not projections included, as init.cpp does.
- 2026-12-03: a `+proj=` naming no operation of PROJ's pj_list.h fails with
  PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE, as init.cpp refuses it, where it raised
  `OperationNotExecutable`.
- 2026-12-03: the inverse of a projection PROJ gives no inverse fails with
  PROJ_ERR_OTHER_NO_INVERSE_OP, as pj_inv4d does, where it raised `ProjectionError`.
- 2026-12-03: krovak and mod_krovak in a PROJ string with an ellipsoid other than Bessel
  divide the inverse's input by that ellipsoid's semi-major axis, as PROJ does, where they
  divided by Bessel's. builtins.gie 3333 to 3339 pass.
- 2026-12-01: the key that removes duplicate candidates writes the axis swaps and unit
  conversions of adjacent unchanged steps as io.cpp `PROJStringFormatter::toString` leaves
  them, where it kept the first source and last target of the run with their height units. A
  zero Geographic3D offsets transformation from a 3D CRS to a 2D one now has the key of a
  zero 2D one, and projinfo writes `+proj=noop` for both.
- 2026-12-01: a Change of Vertical Unit by a factor of one adds nothing to the duplicate
  removal key, as `exportToPROJStringChangeVerticalUnit` writes no step for it. Other factors
  add the unitconvert or affine step PROJ writes, which merges with the unit conversions
  beside it, where the key held the method and factor.
- 2026-12-01: a VERTCON or other vertical offset grid transformation is keyed as the
  vgridshift PROJ writes, from its grid, direction and multiplier, whatever its method and
  CRSs. EPSG:7970 and the same transformation under the gtx method now share a key, as both
  write `+proj=vgridshift +grids=us_noaa_vertconc.tif +multiplier=1`.
- 2026-12-01: an affine step beside its inverse is removed from the steps that run, as
  io.cpp `PROJStringFormatter::toString` removes it, where both ran and only the step count
  dropped them. Their parameters are compared as PROJ prints them, to 15 significant digits,
  in the run and in the step count, so an inverse with an xoff of 82357.45700000004 cancels
  an xoff of 82357.457, as projinfo gives.
- 2026-12-01: a geodetic datum without an identifier is looked up by name as PROJ's
  `createGeodeticCRSFromDatum` does, over proj.db's geodetic datum names and aliases of every
  authority, where it gave no candidate CRS. A single match equivalent to the datum gives the
  candidate CRSs of the datum pivot, of `findsOpsInRegistryWithIntermediate` and of
  `getPointMotionOperationsFor`. A geographic CRS without identifiers named NAD27 renamed now
  lists the 78 NAD27 to WGS 84 transformations to EPSG:4326, and a renamed NAD83(CSRS)v7
  without identifiers at 2010 to EPSG:8254 at 2020 runs "Canada velocity grid v7", as
  projinfo does. A match of the ESRI, IGNF, IAU_2015 or OGC authority gives no candidate.
- 2026-12-01: the step to a candidate CRS of the source datum in
  `findsOpsInRegistryWithIntermediate` is searched without epochs, as PROJ searches it. A
  renamed NAD83(CSRS)v7 with a datum id at 2010 to EPSG:4979 at 2020 now lists the chain
  through NAD83(2011) with a null geographic offset first, where the first step ran the
  "Canada velocity grid v7" point motion.
- 2026-12-01: an error building the registry CRS an identifier or a name finds in
  `getResolvedCRS`, `buildCRSIds` and the projected CRS check of
  `createFromCoordinateReferenceSystemCodes` leaves that CRS out, as PROJ's `catch` does,
  where the name lookup of `buildCRSIds` and the projected CRS check raised and
  `getResolvedCRS` caught a missing code only.
- 2026-11-30: a transformation inverted without a closed form is marked as an inverse, as
  PROJ builds it as an `InverseTransformation`, and is equivalent only to another inverse with
  an equivalent name and forward, as `InverseCoordinateOperation::_isEquivalentTo` gives. A
  parsed transformation whose method is "Inverse of" a 7 parameter Helmert or of geocentric
  translations, which PROJ reads as a plain `Transformation`, runs and writes its PROJ string
  forward, as `exportToPROJStringGeneric` and cs2cs do. A PROJJSON BoundCRS of EPSG:6989, 6990
  or 6991 with its top id or every id removed now identifies at 70 as projinfo does, where it
  gave 100 or raised. From that BoundCRS of EPSG:6989 to EPSG:4326, 32 35 gives 31.999630698
  34.999300502 as cs2cs does, about 155 m from what EPSG:6989 gives.
- 2026-11-30: an operation method or parameter without an identifier takes the EPSG code of
  its name, as `OperationMethod::getEPSGCode` and `OperationParameter::getEPSGCode` give it,
  where running or writing the PROJ string of such an operation raised "method has no EPSG
  code". A PROJJSON BoundCRS to WGS 84 with every id removed, such as DHDN with "DHDN to WGS
  84 (2)", now identifies as projinfo does. 3495 of the 3499 such EPSG inputs that raised
  now match projinfo.
- 2026-11-29: the key that removes duplicate candidates follows the PROJ string PROJ exports
  in two more places. A geoid model transformation is keyed as the vgridshift of its grid
  between the axis swaps and unit conversions of its geographic CRS, whatever its method and
  target CRS, as `Transformation::_exportToPROJString` writes it. A PROJ-based operation is
  keyed as the steps its PROJ string has, so its axis swaps and unit conversions join those
  beside it, where its interpolation CRS and steps were keyed as one unit. EPSG:4979 to 9707
  and back now drop EPSG:9708 beside "WGS 84 to EGM96 height (1)", as projinfo does, and so do
  the other Geog3D to Geog2D+GravityRelatedHeight transformations whose grid the compound's
  vertical CRS is reached with, such as EPSG:9584 for EPSG:4937 to 9428 and EPSG:9595 and 9596
  for EPSG:6319 to 6349.
- 2026-11-29: a chain through an intermediate CRS between two compound CRSs, or to a
  geocentric CRS, searches its first half at the source epoch alone and its second half at
  the target epoch alone, as createOperationsCompoundToCompound and createOperationsToGeod
  do, where both halves ran between the two epochs. The chains through the other compound
  CRS's geographic 3D CRS, the horizontal steps around a vertical transform and the horizontal
  fallback between two compound CRSs run without epochs, as in PROJ. `EPSG:8255+20035@1997`
  to WGS 84 + EGM96 height at 2010 now goes to NAD83(CSRS)v7 3D through NAD83(CSRS)v3 at
  1997, and to a compound CRS of EPSG:4326 and 5773 under a name proj.db does not hold it
  lists the two candidates projinfo lists and converts as cs2cs does.
- 2026-11-29: an affine step beside its inverse with the same parameters counts as no step
  when `FilterResults::sort` breaks a tie, as `PROJStringFormatter::toString` removes a step
  next to its inverse, where both counted. No candidate projinfo lists between two of the 33
  CRSs of proj.db's affine and similarity transformations, their base CRSs and their compound
  CRSs names an affine operation and its inverse, so no known candidate order changes.
  EPSG:4979 to EPSG:9351 counts 3 steps for RGNC15 to NGNC08 height (1), whose registered
  source RGNC15 (lon-lat) needs no axis swap, and 5 for RGNC91-93 to NGNC08 height (1), as
  projinfo writes them.
- 2026-11-29: a GeoTIFF grid keeps the grids before the first IFD geotiff-reader refuses, such
  as an IFD with no georeferencing or a next IFD offset past the end of the file, where the
  whole file failed to read. PROJ stops at those IFDs too and logs the reason. A refused first
  IFD, or a later IFD that PROJ reads and geotiff-reader cannot decode, still fails the file.
  geotiff-reader is now at 34b82a5 for `GeoTiffDirectories::open_before_refusal`.
- 2026-11-29: the synthesized longitude rotation between two geographic CRSs on one ellipsoid
  stores an accuracy of 0, as PROJ's `Transformation::createLongitudeRotation` does, where it
  had none. A chain through it now stores the sum of its steps' accuracies, so EPSG:2065 to
  EPSG:4312 reports "Inverse of Krovak + Transformation from S-JTSK (Ferro) to MGI" at 0 m and
  writes `"accuracy": "0"` in PROJJSON, as projinfo does, and `CandidateOperations::convert`
  picks that chain over the three 2.5 m Helmert chains, as cs2cs does.
- 2026-11-29: `tools/gen-epsg-registry` stops on an area of use the registry cannot hold,
  where it dropped every one outside EPSG and NKG. proj.db 9.8.1 has six, the IGNF extents of
  the PROJ Helmerts from IGNF:RGF93, RGF93G, RGF93GDD, RRAF, RRAFG and RRAFGDD to WGS 84, and
  the registry holds none of those operations, as it holds no IGNF CRS. `epsg.bin` is
  unchanged.
- 2026-11-29: Vertical Offset using NEU velocity grid (NTv2_Vel), geographic TIN (method
  1145), Cartesian grid offsets, affine and vertical steps outside a PROJ-based operation
  count their PROJ pipeline steps when `FilterResults::sort` breaks a tie, where they counted
  none, so EPSG:9715 to EPSG:20037 ranks its four candidates through NAD83(CSRS)v7 as
  projinfo does. A geoid model outside a PROJ-based operation counts the unit conversions and
  axis swaps of its geographic CRS, and the `axisswap +order=1,2,-3` of a depth target, as
  in EPSG:4937 to EPSG:10547. A non-metre projected CRS's unitconvert cancels beside its
  inverse, so EPSG:10516 to EPSG:8162's Cartesian grid offsets of zero count one step, the
  `+proj=noop` projinfo writes.
- 2026-11-29: the inverse of a PROJ string operation keeps its last noop step as
  `PROJStringFormatter::toString` does, so two inverted noops write
  `+proj=pipeline +step +inv +proj=noop` where projicio wrote `+proj=noop`.
- 2026-11-29: EPSG:7789 to EPSG:4258 leaves out the candidates starting "Conversion from
  ITRF2014 to ITRF2014 (geographic) + axis order change", as projinfo does. The key
  `removeDuplicateOps` compares drops an inverse cart step and a later cart step on the same
  ellipsoid when only axis swaps and unit conversions lie between them, as
  `PROJStringFormatter::toString` does, and an axis order reversal counts as an axis swap.
- 2026-11-29: `FilterResults::sort` puts candidates holding a ballpark vertical transformation
  after the other ballpark ones, as PROJ's `SortFunction` does, so EPSG:7406 to EPSG:5498
  lists the three "+ Ballpark geographic offset from NAD27 to NAD83" candidates before the six
  ballpark vertical ones, as projinfo does.
- 2026-11-29: EPSG:4979 to EPSG:9464 names "GDA2020 to AHD height (1) using GDA94 to GDA2020
  (1)" as projinfo does. Comparing two transformations under EQUIVALENT takes their methods
  and parameter values and no CRS, as `SingleOperation::_isEquivalentTo` does, so WGS 84 to
  GDA2020 (3) and the inverse of GDA94 to GDA2020 (1) cancel.
- 2026-11-29: candidates through a projected interpolation CRS, and vertical grid, vertical
  offset, change of vertical unit and TIN steps, count their PROJ pipeline steps when
  `FilterResults::sort` breaks a tie, where they counted none, so EPSG:3902 to EPSG:3903
  ranks its five candidates of unknown accuracy as projinfo does.
- 2026-11-29: a synthesized transformation whose name holds "ballpark" counts as a ballpark
  one, as `Transformation::create` sets it, so EPSG:7789 to EPSG:4936 lists the geocentric
  ballpark projinfo lists.
- 2026-11-29: RT90 to ETRS89 (EPSG:1437) and NAD83(CSRS)v2 and v3 to v4 (EPSG:10521,
  10522, 10527, 10528, 10708, 10712) match cs2cs, where they were 5 to 16 cm off. When every
  direct operation found has "Replaced by" in its remarks, the search also goes through an
  intermediate CRS, as PROJ's `useOnlyReplacedOperations` does, so RT90 to SWEREF99 (1) +
  SWEREF99 to ETRS89 (1) ranks first. Both agreement scores reach 9977 of 9977 with the full
  grids, and 9981 of 9981 with only proj.db and proj.ini on both sides.
- 2026-11-29: `compare.py` converts degrees for cs2cs with proj.db's degree factor, so a
  degree CRS gets the same input as projicio, where `math.radians(1.0)` shifted it in the
  last digits. Points on the edge of an operation's area of use made cs2cs pick another
  operation, so 10 cases failed: the Illinois West and North Carolina state planes,
  NAD83 to WGS 84 (55) and four NAD83(HARN) operations.
- 2026-11-29: EPSG:4979 to EPSG:9462, 9463 and 9464 (GDA2020 + AVWS height, GDA2020 and
  GDA94 + AHD height) match cs2cs, where they were 1.8 m off. A candidate through an
  interpolation CRS, and one with a geoid model step, counts the steps of its PROJ pipeline
  when `FilterResults::sort` breaks a tie, where it counted none, so the null
  "GDA2020 to WGS 84 (2)" candidate ranks ahead of the Helmert.
- 2026-11-29: EPSG:4326 to EPSG:4801, CH1903 (Bern), matches cs2cs, where it was 1.1 m off.
  The inverse of a Longitude rotation has accuracy 0, as PROJ's `createLongitudeRotation`
  gives it, where it had none, so the Helmert candidate ranks ahead of the CHENyx06 grid.
- 2026-11-29: EPSG:4979 to EPSG:9501, 10660 and 7410 match cs2cs, where they were 85 to
  90 m off outside the country grids and up to 29 m in height inside Hungary. A candidate
  holding a PROJ-based compound step counts the steps of its PROJ pipeline when
  `FilterResults::sort` breaks a tie, where it counted none, so the ballpark offset ranks
  first. The inverse of an inverted step is its forward operation, as PROJ's
  `InverseTransformation::inverse` gives it, so the vertical search builds the
  "HD72 to ETRF2000 (2)" round trip that PROJ ranks first.
- 2026-11-29: geodetic, vertical and engineering datums built from an EPSG code carry their
  proj.db usages, as PROJ's `createPropertiesSearchUsages` gives them, where they had none.
  A datum's PROJJSON matches `projinfo -k datum -o PROJJSON` except for the scope text.
  `GeodeticReferenceFrame`, `VerticalReferenceFrame` and `EngineeringDatum` get `to_projjson`.
  Registry format version 6 adds extent codes to the three datum records.
- 2026-11-29: the 15 deprecated CRSs whose extent proj.db records without a bounding box,
  such as EPSG:4296, keep that usage with its description and no box, as PROJ's
  `createExtent` builds it, where the usage was left out. A bounding box `GeographicBoundingBox`
  refuses now raises, as in PROJ, where the usage was skipped.
- 2026-11-29: WKT of a projected CRS named "ETRS89 / ..." on an ETRS89 base takes the national
  base through any alias of the CRS name other than an EPSG_OLD one, as PROJ's WKT parser
  searches with `createObjectsFromNameEx`, where only ESRI aliases were searched. The WKT2 of the
  deprecated ETRS89 / NTM zones, EPSG:4855 to 4880, reads as ETRS89-NOR [EUREF89] / NTM zone N.
- 2026-11-29: comparing two conversions or transformations under EQUIVALENT takes a method
  without an EPSG identifier at the EPSG code of its name, as `OperationMethod::getEPSGCode`
  does, where it took 0. EPSG:32663 written as PROJJSON with every id removed identifies as
  EPSG:4087 at 100 as `projinfo --identify` does, where it gave 25: its method named
  Equidistant Cylindrical now has code 1028, the code of the EPSG:4087 method, though its
  parameters differ in name and are all zero.
- 2026-11-28: operation selection drops a candidate equal to the one before it only under
  PROJ's STRICT comparison, which `filterAndSort`'s `removeUninterestingOps` uses: same names,
  methods and parameter values in order, and for a PROJ-based operation its name and the key
  `removeDuplicateOps` stands in for its PROJ string with. EPSG:4301 to EPSG:4326 keeps Tokyo to WGS 84 (2)
  after Tokyo to WGS 84 (1), whose parameters are the same, and lists projinfo's 5
  candidates, where it listed 4.
- 2026-11-28: `examples/candidate_operations_batch.rs` and `examples/transform_batch.rs`
  register the grids of every operation `crs_to_crs_operations` lists for the line with known
  grids counted as available, before building, where they first built `CandidateOperations`
  with no grid registered. The list leaves out the operations that need an epoch, as
  `CandidateOperations` does, so EPSG:4326 to EPSG:8996 to 9000 register no New Zealand
  deformation model file, which the grid store cannot read. That first build raised for a pair with a vertical CRS alone and a single
  operation, the 73 EPSG:4979 to vertical CRS cases and 20 operation cases of the full
  agreement run at d4e15f9 refused for want of an area of use, and dropped the grid
  candidates when every candidate was a ballpark one, the 20 EPSG:4979 to NAD83(CSRS) +
  CGVD2013 cases off by up to 47 m in height.
- 2026-11-28: operation selection drops a candidate whose steps differ from an earlier
  candidate's only where PROJ writes the same PROJ string: a zero geographic offset or a
  zero geocentric translation between GRS80 and WGS84 (or one ellipsoid), and a change of
  vertical unit with the same factor to a different geographic CRS. EPSG:5628 to
  EPSG:4979 lists projinfo's 3 candidates, where it listed 6.
- 2026-11-28: an operation's Helmert steps between geographic CRSs run as PROJ's cart,
  helmert, inverse cart and push and pop of the height, and the execution plan removes steps
  as io.cpp's `PROJStringFormatter::toString` does: zero helmert steps first, then from the
  left a cart beside its inverse, a cart pair between WGS84 and GRS80, a pop beside a push
  and a geographic CRS's unit and axis steps beside their inverse. Geocentric coordinates
  now pass from one Helmert to the next in a concatenated operation, with the height popped
  at the end. A zero translation to WGS 84 from ETRS89, NAD83 and similar datums, as the
  first step, and `+towgs84=0,0,0` on GRS80, were about 1e-4 m off cs2cs, as was ETRS89 to
  OSGB 1936 through WGS 84.
- 2026-11-28: `Crs::from_wkt` reads WKT1 as projinfo 9.8.1 does in four more ways. A
  WKT1 UTM conversion is named "UTM zone 15N" with its EPSG code, as `Conversion::identify`
  names it, where it was "unnamed". A WKT1 datum name is looked up among the datums and
  aliases of every authority in proj.db, in PROJ's order, so `Cadastre_1997` reads as
  IGNF's "CADASTRE 1997" and an ESRI `D_` name with no ESRI alias finds its EPSG datum
  without an AUTHORITY node. An ESRI ETRS89 projected CRS moved to a national realization
  takes the remarks of its new base CRS. "ETRF2000-PL / CS92" takes the base CRS of
  EPSG:2180. `data/esri_names.tsv` adds the datum search rows and the base CRS remarks
  and grows from 0.9 to 1.2 MB.
- Landing page Quick Start called `Transform::forward`, which does not exist, and printed
  Web Mercator coordinates 199 m and 265 m from the crate's own values.
- `epsg::parse_wkt_epsg` on nested WKT returned the first `AUTHORITY`/`ID` code it saw,
  which is the datum's or spheroid's, not the CRS's. It now takes the last one.
- `LambertConformalConic::inverse` recovered every longitude offset by a constant, from
  swapped `atan2` arguments. Found by the parity suite; no roundtrip test existed.
- `PolarStereographic` scale was out by 0.17 percent (a fourth root where the formula
  needs a square root), and the south aspect mirrored the easting sign.

### Removed

- 2026-12-08: projicio-wasm's `missing_grids` export, which listed grids wherever the
  points are. `missing_grids_at` replaces it. projicio-core's `missing_grids` stays.
- 2026-11-28: crs-definitions, proj4rs and proj4wkt, and with them the fallback engine,
  `projstring`, the hand-written projections (`WebMercator`, `TransverseMercator`,
  `Mercator`, `LambertConformalConic`, `AlbersEqualArea`, `PolarStereographic`,
  `CassiniSoldner`, `HotineObliqueMercator`, `AmericanPolyconic`, `EqualEarth`, `Laborde`,
  `LambertAzimuthalEqualArea`), `HelmertTransform`, `transform_datum`,
  `geodetic_to_geocentric` and `geocentric_to_geodetic` (use `GeocentricConversion`), the
  `grids` module, `Transform::path`, `Support`, `epsg::support`, `epsg::is_native`,
  `epsg::lookup` and `epsg::proj4_definition`, and the `registry` and `aeqd` features.
- The standalone `NTv2Grid` and `SubGrid` reader. Nothing used it, and grid shifts now
  run through the registration path, which parses with proj4rs.

### Changed

- `Transform::new` uses the native path when both codes are native, otherwise hands the
  whole transform to the fallback so the datum shift is applied once. Native results are
  unchanged.
- A pair where one side is built from its definition meets at WGS84 geographic, so each
  side reaches the hub on its own and the datum shift still happens once. Where the
  definition names no datum, neither side is shifted, matching what proj does for such a
  pair.
- `HelmertTransform::inverse` undoes `forward` exactly, transposing the rotation and
  dividing out the scale instead of negating the parameters. The old form left a
  centimetre-level residue at the rotations national grids use.

## [0.1.0] - 2026-05-30

### Added

- Initial release.
