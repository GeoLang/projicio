# Survey computation and GNSS

A checked box is built and tested, an unchecked one is not. The plan covers coordinate geometry (COGO), survey network adjustment
and GNSS processing, in that order of value:

| Area | Verdict |
|---|---|
| COGO | Build it. Parcels, deeds and ArcGIS parcel data all need it, and the math is small. |
| Network adjustment | Build a small 2D and levelling one, once a user has files for it. Leave large geodetic networks to DynAdjust. |
| GNSS processing | Dropped. Free services give better positions than the open Rust solver does today. |

ViewTopia's `DESIGN_TODO.md` lists survey and GNSS as "No request behind it".
Phases 1 and 2 are cheap enough to build without one. The others wait.

## Where the code goes

A crate, `crates/projicio-survey`, in the projicio workspace. Its line factors
need `projicio-core` with `default-features = false`.

- **Not projicio-core.** That crate is a port of PROJ, and its proofs compare
  it with PROJ's output. PROJ has no traverse, deed or adjustment, so none of
  this code has a reference there.
- **Not topoi.** topoi has no CRS. Grid scale, convergence and geoid height
  come from projicio, so topoi would need projicio as a dependency for them.
- **Not a new repo.** It would need CI, releases, docs and a second wasm
  module. ViewTopia already loads `projicio_wasm_bg.wasm`, 10.8 MB with the
  EPSG registry. Survey bindings in `projicio-wasm` use that module and
  registry. A second wasm module would contain a second registry.

The cost is that a survey fix needs a projicio release, since every crate in
the workspace has one version.

### Licence

projicio is AGPL-3.0-or-later today, not MPL-2.0. Commit `8a58cf1`
(2026-11-28) changed it to MPL-2.0 and `f0e9944` (2026-12-09) changed it back.
Releases 0.2.0 and 0.2.1 are MPL-2.0 and 0.3.0 onward are AGPL
([crates.io](https://crates.io/crates/projicio-core/versions)).
`geolang-geotiff-reader`, which projicio-core depends on, is AGPL too.

This plan fits both licences. `projicio-survey` takes no AGPL or GPL
dependency beyond projicio-core. topoi is AGPL and is not used. `gnss-rtk` and
`nyx-space` are AGPL, and GNU Gama and PRIDE PPP-AR are GPL-3.0, so none of
them is linked.

### What projicio already has

| Need | In projicio-core | Gap |
|---|---|---|
| Ellipsoid | `Ellipsoid`, and `ellipsoid()` in `iso19111/datum.rs` | none |
| Grid scale and convergence | `Transform::jacobian`, the derivatives of easting and northing | `projicio-survey` divides by the ellipsoid's radii of curvature |
| Geoid height | vertical grids through `Transform` from a compound CRS to a geographic 3D CRS | the grid file must be registered |
| Geodesic distance and azimuth | `Geodesic` in `projection/epsg_method/geodesic.rs` | `pub(crate)`. No phase here needs it public |
| Geocentric | `GeocentricConversion`, public | none |
| Topocentric | `+proj=topocentric`, as a CRS or pipeline step | none |
| Epochs and plate motion | `Transform::at_epoch`, `between_epochs`, `EPSG:a@epoch`, point motion and deformation models | none |
| Units | `UnitOfMeasure` | deed units, rods and varas among them, are a table in `projicio-survey` |

A position from a GNSS service in ITRF2020 at the survey date can already be
converted to a national datum with these calls.

### What each repo calls

- **ptolemy** gets no survey code. It stores parcels and boundary lines as
  features. A commit takes `native_geometry_wkb_hex` with `native_srid`, so
  the grid coordinates are kept exactly. Arcs are stored as densified lines
  with their radius in the properties, because `geoconvert.rs` has no kind for
  circular strings.
- **viewtopia** gets a "Survey" plugin that calls `projicio-wasm`. The Parcel
  Edit panel is unchanged.
- **collecta** publishes each point's height and accuracy. In phase 5 those
  accuracies are weights, except 0, which ODK Collect sends for a point placed
  by hand.
- **verne** reports parcel fabrics by name and carries nothing of them. In
  phase 3 it carries the COGO fields of the parcel lines.

## 1. COGO

### Directions and distances

Internally a direction is an azimuth in radians, clockwise from grid north.
Lengths have no fixed unit: every length of a traverse is in one unit, and the
caller converts. `compute_traverse` computes in the deed's unit and converts the
points to the CRS's. The parser takes these notations:

| Written | Notation |
|---|---|
| `N 45°30'40" W`, `N45-30-40W`, `South 00° 16' 00" West`, `S. 25° 43' W.` | quadrant bearing |
| `123-40-28`, `123°40'28"` | north azimuth, degrees minutes seconds |
| `123.6744` | north azimuth, decimal degrees |
| `137.4160g` | gons |
| `123.4028` | packed `DDD.MMSS`, only when the caller selects it |

Packed and decimal degrees look the same, so the parser never guesses. A south
azimuth is also selected by the caller. A bearing above 90 degrees, or minutes
or seconds of 60 or more, raises with the text and the position.

Every deed has one distance unit: metre, international foot, US survey foot,
chain, rod or vara. The chain and rod are 66 and 16.5 US survey feet. There is no default. The US survey foot was retired on
2022-12-31
([NIST](https://www.nist.gov/pml/us-surveyfoot)), but older deeds and state
plane coordinates still use it. The two feet differ by 2 parts per million,
which is 1.2 m on a 600 km easting. A vara needs its length in metres, since
it differs by state.

### Courses and curves

```rust
pub struct Direction { azimuth_radians: f64 }
pub enum Turn { Left, Right }

pub enum Course {
    Line { direction: Direction, distance: f64 },
    TangentCurve { curve: Curve, turn: Turn },
    Curve { curve: Curve, turn: Turn, chord_direction: Direction },
}

pub struct Curve { radius: f64, central_angle_radians: f64 }
impl Curve {
    pub fn from_elements(elements: CurveElements) -> Result<Curve, Error>;
    pub fn arc_length(&self) -> f64;
    pub fn chord_length(&self) -> f64;
    pub fn tangent_length(&self) -> Option<f64>;
    pub fn external_distance(&self) -> Option<f64>;
    pub fn middle_ordinate(&self) -> f64;
}
```

`CurveElements` has the optional radius, central angle, arc, chord, tangent and
degree of curve, the last with an arc or chord definition. Two elements fix a
curve. When a deed gives more, the extra ones are checked against the computed
values. A difference above the last written digit, plus what rounding the two
elements can change, raises with both numbers.
That finds copying errors, such as the one in a BLM study guide used as a test
below. A curve over 180 degrees needs its central angle or arc, since a
radius and chord alone fit two curves, and they give the smaller one. A degree of
curve is measured over 100 feet, so it needs a deed in feet.

Spirals are left out. A parcel boundary rarely has one, and ArcGIS Pro itself
stores a spiral as short straight segments
([introduction to COGO](https://doc.esri.com/en/arcgis-pro/latest/help/editing/introduction-to-cogo.html)).

### Traverse, closure and adjustment

`Traverse::new(start, courses, end)` takes a known end point, or the start for
a loop. The result has every point, the misclosure in x and y, its length and
direction, the perimeter, and the closure ratio, the perimeter divided by the
misclosure.

- **Angles**: when a traverse is given as angles with a closing azimuth, the
  angular misclosure is split equally over the angles first, as NGS does in
  the example below.
- **Compass rule**: each course gets the misclosure times its length over the
  perimeter.
- **Transit rule**: each latitude gets the latitude misclosure times its size
  over the sum of latitude sizes, and the same for departures. It is right
  only when the lines run parallel to the grid
  ([Esri dictionary](https://support.esri.com/en-us/gis-dictionary/transit-rule)).
- **Least squares**: phase 5, through the network solver.

A curve is adjusted by its chord. Its radius is kept and its arc is recomputed.
Adjusting never changes the entered courses: the result has both.

Area is the coordinate area of the points plus or minus each circular segment,
`R² (θ - sin θ) / 2`. The drawn, densified line is never used for area.

A boundary that crosses or overlaps itself has no area, and the result names the
first two sides that do. Lines and arcs are compared exactly. The closing gap is
the last side when it is over one part in 5000 of the perimeter. A smaller gap is
left out and the last course is taken to end at the start, since a deed that
closes that well can still pass its start by a hundredth of a foot.

### Inverse and intersections

`inverse(from, to)` gives direction and distance. `intersect` takes two of a
line by direction or a circle by distance, and returns no, one or two points.
The caller picks one. Two parallel directions raise.

### Grid and ground

Deed distances are on the ground and map distances are on the grid:

    grid distance = ground distance * grid scale * elevation factor
    elevation factor = R / (R + h),  h = H + N

H is the height above the geoid and N the geoid height. R is
the Gaussian mean radius at the point. NGS used a fixed 20,906,000 ft
([NOAA Manual NOS NGS 5](https://geodesy.noaa.gov/library/pdfs/NOAA_Manual_NOS_NGS_0005.pdf),
section 4), so its example is run with R as an input.

```rust
pub struct LineFactors { pub grid_scale: f64, pub elevation: f64, pub convergence_radians: f64 }
```

The grid scale is the mean of the two ends, and for a line over 5 km the
Simpson mean with the midpoint. A CRS that is not conformal raises, since its
scale depends on the direction. The user enters H and N. The user can enter one project factor in place
of the computed ones. A deed's bearings can also be rotated by one angle, for a
basis of bearings that is not grid north.

### Legal descriptions

Writing one is a template over the courses: "Thence South 00°16'00" West, a
distance of 450.78 feet". Rounded courses are closed again before the text is
returned, so the closure ratio printed is that of the text.

Reading one is limited to a grammar. Each "thence" clause must have a direction
and a distance, or a curve with two elements. Calls to monuments, documents and
neighbours are kept as the clause's text and not interpreted. A clause that
does not parse is returned with its text for the user to fill in, and the deed
does not plot until every clause has a course. Text that is not a course, such
as the way from a point of commencement to the point of beginning, is returned
too. There is no LLM in this crate.
Sibyl could rewrite a scan into clauses, and this parser would then check them.

### File formats

- **Esri traverse file**, the text format of ArcGIS Pro and ArcMap, with `DT`,
  `DU`, `SP`, `EP`, `DD`, `AD`, `TC` and `NC` lines
  ([format](https://pro.arcgis.com/en/pro-app/3.5/help/editing/traverse-file-format.htm)).
  It is also the CLI input. Esri's page does not say whether an `AD` angle is
  turned from the backsight or from the line ahead, so `AD` raises until one
  file is compared in ArcGIS Pro.
- **Esri COGO fields**: `Direction`, `Distance`, `Radius`, `ArcLength` and
  `Radius2`. Direction is a north azimuth in decimal degrees and is the chord
  for a curve. A positive radius curves right. Lengths are in the CRS's unit.
- **LandXML 1.2**, dated 2008, whose 2.0 draft was never finished
  ([Wikipedia](https://en.wikipedia.org/wiki/LandXML)). `CgPoints` and
  `Parcels` are worth reading once a user has a file. No phase includes it.

## 2. Network adjustment

A network has more measurements than it needs, and least squares finds the
coordinates that fit them best, with an error for each. One closed traverse is
the smallest useful case.

### Who does this already

| Tool | Licence | Last release | Use here |
|---|---|---|---|
| [DynAdjust](https://github.com/GeoscienceAustralia/DynAdjust), Geoscience Australia | Apache-2.0 | 1.4.1, 2026-10-19 | reference for 3D results, and the tool for large networks |
| [GNU Gama](https://www.gnu.org/software/gama/) | GPL-3.0 | [2.33, 2025-01-31](https://ftp.gnu.org/gnu/gama/) | reference for 2D and levelling results |
| STAR\*NET, MicroSurvey | commercial | not checked | its input files |

ArcGIS Pro runs DynAdjust for parcel fabrics
([Esri](https://doc.esri.com/en/arcgis-pro/3.7/help/data/parcel-editing/thedynadjustengine.html)).
DynAdjust is C++ and reads its DNA and DynaML formats and SINEX. Wrapping it
would put a C++ build in a pure Rust workspace and could not run in the
browser. A 2D solver is a few hundred lines. For 3D and national networks,
phase 6 writes DynAdjust's input and reads its output.

### Model

- **Observations**: horizontal distance, angle, direction set, azimuth, height
  difference and coordinate. A direction set has one unknown orientation.
- **Weights**: 1 / σ². A distance has σ = √(a² + (b · length)²) from the
  instrument's millimetres and ppm. An angle has its σ in seconds plus
  centring errors at the three stations. Levelling has σ per √km.
- **Datum**: a station is fixed, free, or weighted by the σ of its
  coordinates. A free network, with nothing fixed, is solved with inner
  constraints. A network whose datum is incomplete raises and names what is
  missing: position, orientation, scale or height.
- **Solution**: Gauss-Newton from approximate coordinates, until the largest
  shift is below 0.01 mm. No convergence in 20 iterations raises. Approximate
  coordinates come from the input. They are not computed from observations.
- **Reduction**: distances become grid distances with the COGO line factors,
  and angles over long lines get the arc-to-chord correction (t-T).

### Tests of the result

- **Global**: the variance factor against a two-sided 95% chi-squared
  interval. Outside it, the weights are wrong or there is a blunder.
- **Per observation**: the residual over its standard deviation. Above 3.29,
  Baarda's 0.1% level, it is flagged. Observations are never removed for the
  user.
- **Reliability**: the redundancy number of each observation. One with none is
  marked unchecked, since no test can find an error in it.
- **Error ellipses**: semi-major, semi-minor and azimuth per station, at one
  sigma and at 95%. The output says which variance factor scaled them: sigma
  zero when it is above its interval, and otherwise 1.

### Size of the solve

A 2D network has two unknowns per station. A dense Cholesky factor of 3,000
unknowns, 1,500 stations, is 72 MB and about 9 billion operations, which
is fine natively and in the browser. The solver is dense, written in the crate,
and raises above 3,000 unknowns. DynAdjust's sample networks have 129 and 440.

If a real network is larger, the next step is
[faer](https://crates.io/crates/faer) 0.24, MIT, which has a sparse Cholesky.
Its wasm build is unchecked. nalgebra-sparse 0.12 is Apache-2.0 and the
alternative.

### Input formats

- **STAR\*NET `.dat`** first, as field software exports it. The subset is `C`,
  `E`, `A`, `D`, `B`, `M`, `BM`, `L`, `DB`/`DN`/`DE`, `TB`/`T`/`TE`, `SS`,
  the `!`, `*` and `&` weight codes, and the `.UNITS`, `.ORDER`, `.2D`, `.3D` and
  `.LWEIGHT` options
  ([summary](https://helpdesk.microsurvey.com/article/1120/35)). Any other
  line raises with its number. The 3D forms with slope distance and zenith
  angle are reduced to horizontal distance and height difference.
- **Esri** parcel fabric lines arrive through verne as features. They already
  have direction and distance accuracies, 30 seconds and 0.15 m by default
  ([schema](https://pro.arcgis.com/en/pro-app/3.0/help/data/parcel-editing/aboutparcelfabricschema.htm)).
- **LandXML** observations are left out until a user has a file.

## 3. GNSS

GNSS processing is dropped. That covers RINEX processing, single point, differential,
RTK and PPP, and also wrapping an existing engine.

- **Free services do it better.** AUSPOS takes RINEX 2, 3 and 4 and mails a
  report in GDA2020 and ITRF
  ([AUSPOS](https://www.ga.gov.au/scientific-topics/positioning-navigation/geodesy/auspos)).
  OPUS takes RINEX 2 and 3 and gives most positions "within a few centimeters"
  ([OPUS](https://geodesy.noaa.gov/OPUS/about.jsp)). CSRS-PPP resolves GPS and
  Galileo ambiguities
  ([CSRS-PPP](https://webapp.csrs-scrs.nrcan-rncan.gc.ca/geod/tools-outils/ppp-info.php?locale=en)).
- **RTK is done in the receiver.** The field app gets a finished position and
  its accuracy. Phase 1 keeps both.
- **The engine is large.** Centimetre PPP needs orbits, clocks, antenna
  calibration, tides and integer ambiguities, plus precise product downloads.
  Final orbits come out 12 to 19 days later
  ([IGS](https://www.igs.org/products)).

### What exists, if that changes

| Project | Licence | Last release | State |
|---|---|---|---|
| [rinex](https://github.com/nav-solutions/rinex) | MPL-2.0 | 0.25.0-alpha, 2026-11-18 | reads RINEX 2 to 4 and CLK. README: navigation "not feasible with Glonass, SBAS and IRNSS" |
| [sp3](https://github.com/nav-solutions/sp3) | MPL-2.0 | 1.5.1, 2026-11-25 | reads SP3 |
| [gnss-rtk](https://github.com/nav-solutions/gnss-rtk) | AGPL-3.0 | 1.0.0, 2026-12-03 | SPP, PPP and RTK, float ambiguities only |
| [ANISE](https://github.com/nyx-space/anise), [hifitime](https://github.com/nyx-space/hifitime) | MPL-2.0 | 1.0.0-rc and 4.3.3, 2026-12 | reference frames and time scales |
| [nyx-space](https://github.com/nyx-space/nyx) | AGPL-3.0 | 2.6.0, 2026-09-12 | spacecraft navigation, not surveying |
| [RTKLIB](https://github.com/tomojitakasu/RTKLIB) | BSD-2-Clause with notes | 2.4.3 b34, 2021-01 | the original, last commit 2024-05 |
| [RTKLIB-EX](https://github.com/rtklibexplorer/RTKLIB) | BSD-2-Clause | 2.5.1, 2026-06-22 | the maintained fork, C |
| [Ginan](https://github.com/GeoscienceAustralia/ginan) | Apache-2.0 | 4.1.4, 2026-09-16 | PPP for network operators, C++ |
| [PRIDE PPP-AR](https://github.com/PrideLab/PRIDE-PPPAR) | GPL-3.0 | release page 2023-11, commits 2026-12 | research PPP |

The rtk-rs GitHub organisation is now nav-solutions. Nearly all commits there
are by one person. The gnss-rtk README promises 0.10 m horizontal and 0.20 m
vertical for PPP after an hour. On real data it measures 0.09 m for PPP
and 0.24 m or more for RTK on a 65 km baseline. Antenna offsets and earth tides
are not modelled yet. That is too coarse for a boundary survey.

If a user must process privately, run RTKLIB-EX's `rnx2rtkp` as a separate
program on the server and read its `.pos` file. That is one process call and
one parser, with no link to C code. Revisit `gnss-rtk` when it fixes
ambiguities. Formats are at [IGS](https://igs.org/formats-and-standards/):
RINEX 4.02, SP3-d and RINEX clock 3.04.

## Phases

Small is one repo and one module. Medium is one new module with its bindings
and a panel. Large is several modules and a new file format.

### Phase 1: field points keep their height and accuracy (small)

A user can style or filter field points by GPS accuracy on the map.

- [x] In collecta's `publish.rs`, a point published from a `geopoint` field adds
      `<field>_altitude` and `<field>_accuracy` in metres to the feature's
      properties and to the dataset's attribute schema. A point published from
      `device_location` adds `device_altitude` and `device_accuracy`. Missing
      values are left out. A form field with the same name replaces the
      measurement.
- [x] The property names in `collecta/docs/reference.md` and the CHANGELOG.

### Phase 2: plot a deed and check that it closes (medium)

A user types a deed's courses, reads the misclosure and area, and gets the
parcel on the map. A surveyor can run the same check in a terminal.

- [x] `crates/projicio-survey` with `direction.rs`, `curve.rs`, `traverse.rs`
      and `area.rs`: parser, curves, closure, compass rule, transit rule, area
      and inverse.
- [x] `esri_traverse_file.rs`, reading and writing.
- [x] `projicio traverse <file> --unit <unit> [--adjust compass|transit]` in
      `projicio-cli`, printing points, misclosure, ratio and area.
- [x] `compute_traverse(json)` in `projicio-wasm`, with one JSON object in and
      one out.
- [x] A `survey` plugin in `viewtopia/src/plugins/`: a table of courses, a unit
      picker with no default, a projected CRS, and a start point typed or
      clicked. The parcel redraws on each edit through `coordinatesToLonLat`,
      with the closing gap in red. "Add to map" puts it in the draw store.
      It has the adjustment rules, south azimuths and packed angles too.
      Distances are taken as grid distances, and the panel says so.
- [x] The rebuilt wasm in `viewtopia/src/overlay/wasm/`.

### Phase 3: ground distances, and parcels saved with their measurements (medium)

A user enters ground distances, saves a parcel, and the deed's numbers come
back in ViewTopia and ArcGIS.

- [x] `line_factors.rs`: grid scale, convergence, elevation factor, project
      factor and bearing rotation.
- [x] A "Ground distances" switch with a height or a project factor in the
      plugin.
- [x] Save to ptolemy: a polygon in one dataset and one line per course in
      another. Lines have Esri's five COGO fields plus `is_ground`, `scale`
      and `rotation`. `commitFeatureInserts` gets an optional native geometry
      and `native_srid`.
- [x] "Open deed" rebuilds the course table from a parcel's saved lines.
- [ ] verne: a fixture geodatabase with a parcel fabric's line class. Check
      first whether its COGO fields and curved lines load today as an ordinary
      class. geoplumb's `filegdb` source refuses curved segments, so arcs may
      need densifying there. The report then lists what a fabric lost.

### Phase 4: legal descriptions and intersections (medium)

A user pastes a legal description and gets a plot, or draws a parcel and gets
the text.

- [x] `legal_description.rs`: writer and clause parser.
- [x] `intersection.rs`: line and line, line and circle, circle and circle.
- [x] A "Paste description" box that fills the table and marks unread clauses.
- [x] A "Copy description" button and an "Intersect" row in the plugin.

### Phase 5: adjust a small network (large)

A user uploads a STAR\*NET file and gets adjusted points, suspect
measurements and error ellipses on the map. It also gives a traverse its least
squares option.

- [x] `network/observation.rs`, `network/solve.rs` and
      `network/statistics.rs`.
- [x] `star_net_file.rs`.
- [x] `projicio adjust <file>` with a text report and JSON output.
- [x] `adjustNetwork(json)` in `projicio-wasm`.
- [ ] A results layer in the plugin with ellipses drawn at a scale the user
      sets.
- [x] The reduction of distances to the grid and the t-T of angles, when the user
      says the measurements are on the ground.
- [x] A least squares option for `Traverse`.
- [ ] Accuracies from collecta points as coordinate weights.

### Phase 6: exchange with DynAdjust (medium)

Built only for a user with GNSS vectors or more than 1,500 stations.

- [ ] Write DynAdjust station and measurement files, STAR\*NET `G0` to `G3`
      vectors included, and read its adjusted coordinates.

## Tests

Expected values come from the cited sources. "Recomputed" means they were
checked with a separate Python script while writing this plan. Textbook values
are from Ghilani and Wolf, *Elementary Surveying*, by problem number, in the
instructor's solutions for
[chapter 10](https://my.civil.utah.edu/~bartlett/CVEEN%202410/homework/0133759040_Ch10_ISM-205259.pdf),
[11](https://my.civil.utah.edu/~bartlett/CVEEN%202410/homework/0133759040_Ch11_ISM-205260.pdf),
[12](https://my.civil.utah.edu/~bartlett/CVEEN%202410/homework/0133759040_Ch12_ISM-205261.pdf)
and
[24](https://my.civil.utah.edu/~bartlett/CVEEN%202410/homework/0133759040_Ch24_ISM-205273.pdf).
Those files are copyrighted, so tests hold the numbers and the problem number
and never the pages. Gama's `.gkf` files are GPL-3.0, so the observations are
written out in Rust.

Phase 1:

- [x] Publishing the geopoint `51.5 -0.12 35.2 0.014` gives a feature with
      `location_altitude` 35.2 and `location_accuracy` 0.014. One with no
      accuracy has no such key.

Phase 2:

- [x] Directions: `S 25° 43' W` is 205.716667 degrees, `N45-30-40W` is
      314.488889, `South 89° 54' 41" West` is 269.911389, and `100g` is 90.
      `N 91° E` and `N45-60-00W` raise.
- [x] Closed traverse, problem 10.7, recomputed. Azimuths 122°32'16",
      35°08'24", 282°23'48", 319°48'20", 197°19'00" and lengths 2157.34,
      1722.58, 1318.15, 1536.06, 1785.58 ft. Departures sum to -0.054 and
      latitudes to -0.037, misclosure 0.065 ft, ratio 1:130,000.
- [x] Compass rule, problem 10.8, recomputed. From A (20000.00, 15000.00):
      B (21818.73, 13839.67), C (22810.22, 15248.32), D (21522.81, 15531.30),
      E (20531.47, 16704.64), each within 0.01 ft.
- [x] Area, problem 12.7, recomputed: that traverse has 3,570,400 sq ft and
      81.965 acres.
- [x] Traverse between two known points, from
      [NOAA Manual NOS NGS 5](https://geodesy.noaa.gov/library/pdfs/NOAA_Manual_NOS_NGS_0005.pdf),
      section 4.4, recomputed. Start N 61367.006, E 660318.626, end
      N 58949.532, E 673994.015, starting azimuth 0°20'31.2", closing azimuth
      194°03'28.5". Grid angles 90°44'17.2", 265°15'54.0", 82°48'25.6",
      105°03'07.3", 304°33'45.3", 245°17'38.7". Grid lengths 4805.508,
      3963.727, 4966.125, 3501.252, 4466.973 m. The angular misclosure is
      10.8" and the correction -1.8" per angle. The coordinate corrections at
      the end are N -1.007 and E +1.046, within 0.002 m. Adjusted points,
      within 0.002 m:

      | Point | Northing | Easting |
      |---|---|---|
      | 2 | 61276.239 | 665123.513 |
      | 3 | 57320.394 | 665376.447 |
      | 4 | 58254.918 | 670254.045 |
      | 5 | 61746.595 | 670510.777 |

- [x] A deed with a curve, from the BLM's
      [Specifications for Descriptions of Land](https://www.az.blm.gov/surveys/Library/2017%20Specs%20for%20Desc%20of%20Land.pdf),
      chapter III, recomputed. S 0°16'00" W 450.78, S 89°54'41" W 1325.26,
      N 0°12'00" E 823.02, S 78°48'00" E 462.00, a tangent curve right with
      radius 419.43 and central angle 42°57'00", S 35°51'00" E 327.16,
      N 70°20'02" E 447.26 ft. The arc is 314.41 ft, where the deed says
      314.42. It closes within 0.004 ft and has 17.64 acres. Without the
      curve's segment the area is 17.50 acres.
- [x] The second BLM deed, seven straight courses and 12,801.6 ft around, has a
      misclosure of 1.997 ft, ratio 1:6,411. These two are our values, since
      BLM prints only the area, 121.66 acres. Ours is 121.68, and 121.59 after the
      compass rule closes the 2 ft gap.
- [x] Curves, recomputed. Problem 24.9: radius 650 m and 10°00' give arc
      113.446, tangent 56.868, chord 113.302, middle ordinate 2.473 and
      external 2.483. Problem 24.7: a 3°30' arc-definition curve with 15°30'
      gives radius 1637.02, arc 442.86, tangent 222.79, chord 441.51 ft.
      Problem 24.8: a 3°00' chord-definition curve gives radius 1910.08 ft.
- [x] The curve in BLM's
      [module 4 guide](https://www.ntc.blm.gov/krc/uploads/940/BLM_Module4_Studyguide.pdf),
      radius 275.0 ft, central angle 48°09'07" and arc 235.91 ft, raises: the
      first two give an arc of 231.11 ft.
- [x] A bearing typed N 32°30' E for S 32°30' E in the second BLM deed makes
      courses 1 and 4 cross, and the deed has no area. So does a curve across a
      line that its chord misses, and a closing gap across a course.
- [x] Transit rule: on problem 10.7 the corrections sum to the misclosure, and
      a course due east gets no latitude correction. No published transit rule
      example was found that could be checked.
- [x] Esri's sample traverse file without its `AD` line parses, and its
      `NC C 45 D 100-0-0 C N45-0-0E R` line has radius 29.372 and arc 51.263.
      With the `AD` line it raises.
- [x] Playwright: the BLM deed typed in the panel shows 17.64 acres and adds a
      polygon to the draw source.

Two published examples were rejected. In
[NPTEL's example 29.1](https://archive.nptel.ac.in/content/storage2/courses/105107122/modules/module9/html/29-4.htm)
the departure and latitude printed for line BC do not match its azimuth of
94°42'. In problem 10.10 the latitude printed for line DE, 228.6087, does not
match its azimuth and length, which give 228.579.

Phase 3:

- [x] Point 1 of the NGS example, 42°33'00.01150" N, 89°15'56.24590" W, in
      EPSG:32154: grid scale 1.0000420 and convergence 0°30'16.5". Point 6,
      42°31'37.32888" N, 89°05'58.04271" W: 1.0000480 and 0°37'07.5". PROJ's
      `proj -VS` gives the same.
- [x] With R 20,906,000 ft, H 865 ft and N -100 ft the elevation factor is
      0.9999634, and with a mean scale of 1.0000450 the combined factor is
      1.0000084. Ground 4805.468 m becomes grid 4805.508 m.
- [ ] A saved parcel read back from ptolemy has native coordinates equal bit
      for bit, and a left curve has a negative `Radius`.

Phase 4:

- [x] The full text of the BLM deed, monument and document calls included,
      parses to the courses above. Writing them and parsing the result gives
      the same courses.
- [x] Two directions, problem 11.12, recomputed: from A (2084.274, 5579.124)
      and B (3012.870, 3589.315) with angle BAP 310°20'25" and ABP 44°21'58",
      P is (3568.763, 5172.375).
- [x] Direction and distance, problem 11.13, recomputed: azimuth 98°25'00" from
      (1248.16, 3133.35) and 2657.45 ft from (1509.15, 1101.89) give
      (3560.56, 2791.19) within 0.01, and a second point.
- [x] Two distances, problem 11.15, recomputed: 798.25 ft from
      (3548.53, 2836.49) and 1253.64 ft from (4184.62, 1753.52) give
      (4330.13, 2998.69) and (3026.23, 2232.83).

Phase 5, with values from the results stored in GNU Gama 2.31's
`tests/gama-local/input`. All three networks were recomputed.

- [x] Levelling, Mikhail 1976 example 7.4, `mikhail-7.4`: A fixed at 800 and
      eight height differences weighted by distance give B 825.2206,
      C 835.5354, D 809.5339, E 830.8460, with 4 degrees of freedom.
- [x] Traverse, Ghilani 2010 example 16.1, `Ghilani16_1_Traverse`: U is
      (1173.0886, 1099.9872), variance factor σ 1.8187, 3 degrees of freedom.
      The 95% interval for σ is 0.268 to 1.765, so the global test fails. The
      standard deviations are 41.9 and 52.6 mm. The ellipse, computed from
      Gama's covariance, is 65.7 by 14.5 mm at azimuth 37.9 degrees.
- [x] Network, Ghilani 2010 example 16.2,
      `Ghilani16_2_DistanceAngleAzimuth_fix`: six distances, eleven angles and
      an azimuth give R (1003.0572, 2640.0051), S (2323.0626, 2638.4742) and
      T (2661.7386, 1096.0867), σ 0.3526, 12 degrees of freedom, interval
      0.606 to 1.395.
- [x] That network with one distance made 0.5 m longer flags that distance
      with the largest standardized residual.
- [x] That network with no fixed station and no azimuth raises unless a free
      adjustment is asked for.
- [x] Direction sets, Benning 2011 example 8-3, `Benning83_DistanceDirection_fix`:
      point 3 is (-0.0101, -0.0231) and point 4 (999.9904, 0.0163), σ 0.4575
      over the a priori one, 5 degrees of freedom.
- [x] Inner constraints, `Hoepke_Distance_free`: eight free stations and 27
      distances give σ 4.9544, 14 degrees of freedom and Gama's coordinates.
- [x] The t-T of 20 km lines 1° and 2° from the central parallel is that of table
      3.1 in NOAA Manual NOS NGS 5: 5.67", 3.83", 11.44", 7.91", and 0 along a
      meridian. UTM, MGA and Wisconsin South lines of up to 100 km, 3° from the
      central meridian, are within 0.01" of GeographicLib's `GeodSolve` azimuths
      less PROJ's convergence. The largest is 59.62".
- [x] A triangle with sides of 40 to 50 km, with GeographicLib's angles and its
      lengths raised to 970 m, has PROJ's coordinates within 2 mm.
- [x] The observed angles of the NGS traverse get the manual's corrections within
      0.1", and its first length is that of the manual's factors at point 1.
- [x] Least squares on problem 10.7 gives the coordinates of a separate numpy
      solution.
- [x] The STAR\*NET traverse sample in the MicroSurvey summary parses to its
      four measured courses. An unknown code raises with its line number.

Phase 6:

- [ ] DynAdjust's `gnss-network` sample, written by projicio and run through
      `dnaadjust`, has 129 unknowns, 417 measurements, 288 degrees of freedom,
      chi squared 336.64 and sigma zero 1.169, as in its
      [expected output](https://github.com/GeoscienceAustralia/DynAdjust/blob/master/sampleData/gnss.simult.adj.expected).

## Decisions

1. projicio stays AGPL-3.0-or-later.
2. Phases 1 and 2 are built, then work stops. Phase 3 starts when someone saves
   parcels, and phase 5 when a surveyor sends real STAR\*NET files.
3. GNSS processing is dropped. The RTKLIB-EX note above stays.
4. United States deeds come first. Metric azimuth deeds work from phase 2 too,
   and phase 4's parser is English only.
