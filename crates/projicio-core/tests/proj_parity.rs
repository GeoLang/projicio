// Parity against C PROJ, so that a change to projicio's math shows up as drift from a
// reference implementation rather than only against the handful of published worked
// examples the other tests carry.
//
// Every test here is ignored by default and runs only when PROJICIO_CS2CS names a cs2cs
// binary:
//   PROJICIO_CS2CS=/usr/bin/cs2cs cargo test -p projicio-core --test proj_parity -- --ignored
//
// No expected coordinate is written down anywhere in this file. cs2cs is run live and its
// output is the expectation, so the corpus is points and tolerances only.

use projicio_core::Transform;
use std::io::Write;
use std::process::{Command, Stdio};

const CS2CS_ENV: &str = "PROJICIO_CS2CS";

const COORDINATE_FORMAT: &str = "%.12f";

// ═══════════════════════════════════════════════════════════════════════════
// Tolerances
// ═══════════════════════════════════════════════════════════════════════════

// projections ported from PROJ, in the CRS's unit, and their inverses in degrees
const PROJECTED_METERS: f64 = 1e-3;
const GEOGRAPHIC_DEGREES: f64 = 1e-8;
// Helmert shifts from +towgs84 run the same arithmetic as PROJ's helmert.cpp
const DATUM_PROJECTED_METERS: f64 = 1e-6;
const DATUM_GEOGRAPHIC_DEGREES: f64 = 1e-9;

// ═══════════════════════════════════════════════════════════════════════════
// Running cs2cs
// ═══════════════════════════════════════════════════════════════════════════

#[derive(Clone, Copy)]
struct Side<'a> {
    crs: &'a str,
    swapped: bool,
}

fn proj_string(crs: &str) -> Side<'_> {
    Side {
        crs,
        swapped: false,
    }
}

fn swap(point: (f64, f64), swapped: bool) -> (f64, f64) {
    if swapped { (point.1, point.0) } else { point }
}

fn cs2cs(from: Side, to: Side, points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let binary = std::env::var(CS2CS_ENV)
        .unwrap_or_else(|_| panic!("set {CS2CS_ENV} to the path of a cs2cs binary"));

    let mut child = Command::new(&binary)
        .arg("-f")
        .arg(COORDINATE_FORMAT)
        .args(from.crs.split_whitespace())
        .arg("+to")
        .args(to.crs.split_whitespace())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("could not run {binary}: {e}"));

    let mut stdin = child.stdin.take().expect("stdin was piped");
    for &point in points {
        let (x, y) = swap(point, from.swapped);
        writeln!(stdin, "{x:.12} {y:.12}").expect("cs2cs took the input");
    }
    drop(stdin);

    let output = child.wait_with_output().expect("cs2cs finished");
    let stdout = String::from_utf8(output.stdout).expect("cs2cs printed text");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "cs2cs failed for {:?} -> {:?}: {stderr}",
        from.crs,
        to.crs
    );

    let results: Vec<(f64, f64)> = stdout
        .lines()
        .map(|line| {
            let mut fields = line.split_whitespace();
            let mut coordinate = || -> f64 {
                fields
                    .next()
                    .and_then(|field| field.parse().ok())
                    .unwrap_or_else(|| panic!("cs2cs could not transform a point: {line:?}"))
            };
            swap((coordinate(), coordinate()), to.swapped)
        })
        .collect();

    assert_eq!(
        results.len(),
        points.len(),
        "cs2cs returned {} lines for {} points",
        results.len(),
        points.len()
    );
    results
}

#[derive(Default)]
struct Mismatches(Vec<String>);

impl Mismatches {
    fn check(
        &mut self,
        label: &str,
        input: (f64, f64),
        got: (f64, f64),
        want: (f64, f64),
        tolerance: f64,
    ) {
        let (dx, dy) = ((got.0 - want.0).abs(), (got.1 - want.1).abs());
        if dx > tolerance || dy > tolerance {
            self.0.push(format!(
                "{label} at ({}, {}): projicio ({}, {}) cs2cs ({}, {}) off by ({dx:.3e}, {dy:.3e}) tolerance {tolerance:.0e}",
                input.0, input.1, got.0, got.1, want.0, want.1
            ));
        }
    }

    fn assert_empty(self, category: &str) {
        assert!(
            self.0.is_empty(),
            "{} {category} mismatches:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}

fn compare_both_ways(
    mismatches: &mut Mismatches,
    label: &str,
    geographic: Side,
    other: Side,
    points: &[(f64, f64)],
    forward_tolerance: f64,
) {
    let forward = Transform::new(geographic.crs, other.crs)
        .unwrap_or_else(|e| panic!("{label} forward transform: {e}"));
    let inverse = Transform::new(other.crs, geographic.crs)
        .unwrap_or_else(|e| panic!("{label} inverse transform: {e}"));
    let expected = cs2cs(geographic, other, points);
    for (&point, &want) in points.iter().zip(&expected) {
        // cs2cs answers outside every operation's area of use and through a ballpark operation
        let got = forward
            .convert_allowing_ballpark(point.0, point.1)
            .unwrap_or_else(|e| panic!("{label} forward: {e}"));
        mismatches.check(
            &format!("{label} forward"),
            point,
            got,
            want,
            forward_tolerance,
        );
    }
    let recovered = cs2cs(other, geographic, &expected);
    for (&point, &want) in expected.iter().zip(&recovered) {
        let got = inverse
            .convert_allowing_ballpark(point.0, point.1)
            .unwrap_or_else(|e| panic!("{label} inverse: {e}"));
        mismatches.check(
            &format!("{label} inverse"),
            point,
            got,
            want,
            GEOGRAPHIC_DEGREES,
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The corpus
// ═══════════════════════════════════════════════════════════════════════════
//
// Three categories:
//   a) PROJ strings for each projection family, read as legacy input on both sides with
//      no datum in play, which tests the PROJ string reader and the ported projections
//   b) PROJ strings carrying +towgs84 against WGS 84, which tests the BoundCRS they read
//      as and the Helmert shift it runs
//   c) EPSG codes from EPSG:4326, which tests the registry and PROJ's choice of operation
//
// Grid shifts are out of scope: CI's PROJ has no grids, so cs2cs would answer from the
// next operation down where projicio has no grid either.

struct ProjectionCase {
    name: &'static str,
    projected: &'static str,
    geographic: &'static str,
    points: &'static [(f64, f64)],
}

const WGS84_GEOGRAPHIC: &str = "+proj=longlat +ellps=WGS84 +no_defs";
const GRS80_GEOGRAPHIC: &str = "+proj=longlat +ellps=GRS80 +no_defs";
const WGS84_DATUM_GEOGRAPHIC: &str = "+proj=longlat +datum=WGS84 +no_defs";

fn projection_cases() -> Vec<ProjectionCase> {
    vec![
        ProjectionCase {
            name: "web mercator",
            // the sphere the projection is defined on is not the WGS84 ellipsoid the
            // latitudes come from, and @null is how a proj4 string says to leave the
            // coordinates alone rather than treat that as a datum change
            projected: "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 \
                        +k=1 +units=m +nadgrids=@null +wktext +no_defs",
            geographic: "+proj=longlat +datum=WGS84 +no_defs",
            points: &[
                (0.0, 0.0),
                (-74.006, 40.7128),
                (139.6917, 35.6895),
                (179.999, 84.9),
                (-179.999, -84.9),
                (0.000_000_001, 60.0),
                (18.0686, -33.9249),
            ],
        },
        ProjectionCase {
            name: "utm zone 18 north",
            projected: "+proj=utm +zone=18 +ellps=WGS84 +units=m +no_defs",
            geographic: WGS84_GEOGRAPHIC,
            points: &[
                (-75.0, 0.0),
                (-75.0, 84.0),
                (-73.993322, 40.736553),
                (-77.5, 20.0),
                (-72.5, 60.0),
                (-75.000001, 45.0),
            ],
        },
        ProjectionCase {
            name: "utm zone 33 south",
            projected: "+proj=utm +zone=33 +south +ellps=WGS84 +units=m +no_defs",
            geographic: WGS84_GEOGRAPHIC,
            points: &[
                (15.0, -0.0001),
                (15.0, -80.0),
                (13.4, -34.0),
                (17.5, -60.0),
                (15.000001, -20.0),
            ],
        },
        ProjectionCase {
            name: "mercator",
            projected: "+proj=merc +lon_0=0 +k=1 +x_0=0 +y_0=0 +ellps=WGS84 +units=m +no_defs",
            geographic: WGS84_GEOGRAPHIC,
            points: &[
                (0.0, 0.0),
                (10.0, 50.0),
                (-120.0, -40.0),
                (0.000_000_001, 80.0),
                (100.0, 84.0),
                (-179.9, -84.0),
            ],
        },
        ProjectionCase {
            name: "lambert conformal conic 2sp, california",
            projected: "+proj=lcc +lat_1=34.03333333333333 +lat_2=35.46666666666667 \
                        +lat_0=33.5 +lon_0=-118 +x_0=2000000 +y_0=500000 +ellps=GRS80 \
                        +units=m +no_defs",
            geographic: GRS80_GEOGRAPHIC,
            points: &[
                (-118.0, 33.5),
                (-118.2437, 34.0522),
                (-120.5, 36.5),
                (-116.0, 32.6),
                (-118.000001, 35.0),
                (-121.0, 38.0),
            ],
        },
        ProjectionCase {
            name: "lambert conformal conic 2sp, europe",
            projected: "+proj=lcc +lat_1=35 +lat_2=65 +lat_0=52 +lon_0=10 +x_0=4000000 \
                        +y_0=2800000 +ellps=GRS80 +units=m +no_defs",
            geographic: GRS80_GEOGRAPHIC,
            points: &[
                (10.0, 52.0),
                (10.0, 71.0),
                (-9.0, 40.0),
                (30.0, 65.0),
                (10.000001, 60.0),
                (25.0, 35.0),
            ],
        },
        ProjectionCase {
            name: "lambert azimuthal equal area, europe",
            projected: "+proj=laea +lat_0=52 +lon_0=10 +x_0=4321000 +y_0=3210000 \
                        +ellps=GRS80 +units=m +no_defs",
            geographic: GRS80_GEOGRAPHIC,
            points: &[
                (10.0, 52.0),
                (5.0, 50.0),
                (-9.0, 40.0),
                (30.0, 65.0),
                (10.000001, 60.0),
                (25.0, 71.0),
            ],
        },
        ProjectionCase {
            name: "albers equal area, conus",
            projected: "+proj=aea +lat_1=29.5 +lat_2=45.5 +lat_0=23 +lon_0=-96 +x_0=0 \
                        +y_0=0 +ellps=GRS80 +units=m +no_defs",
            geographic: GRS80_GEOGRAPHIC,
            points: &[
                (-96.0, 23.0),
                (-96.0, 60.0),
                (-120.0, 35.0),
                (-70.0, 45.0),
                (-96.000001, 49.0),
                (-100.0, 30.0),
            ],
        },
        ProjectionCase {
            name: "polar stereographic, north",
            projected: "+proj=stere +lat_0=90 +lon_0=0 +k_0=0.994 +x_0=0 +y_0=0 \
                        +ellps=WGS84 +units=m +no_defs",
            geographic: WGS84_GEOGRAPHIC,
            points: &[
                (0.0, 89.999999),
                (0.0, 60.0),
                (44.0, 73.0),
                (-123.0, 66.0),
                (180.0, 75.0),
                (-45.0, 85.0),
            ],
        },
        ProjectionCase {
            name: "polar stereographic, south",
            projected: "+proj=stere +lat_0=-90 +lon_0=0 +k_0=0.994 +x_0=0 +y_0=0 \
                        +ellps=WGS84 +units=m +no_defs",
            geographic: WGS84_GEOGRAPHIC,
            points: &[
                (0.0, -89.999999),
                (0.0, -60.0),
                (44.0, -73.0),
                (-123.0, -66.0),
                (180.0, -75.0),
                (-45.0, -85.0),
            ],
        },
    ]
}

struct DatumCase {
    name: &'static str,
    crs: &'static str,
    points: &'static [(f64, f64)],
}

const DATUM_CASES: &[DatumCase] = &[
    DatumCase {
        name: "OSGB 1936 geographic, seven parameters on Airy",
        crs: "+proj=longlat +ellps=airy \
              +towgs84=446.448,-125.157,542.060,0.1502,0.2470,0.8421,-20.4894 +no_defs",
        points: &[
            (-0.1275, 51.5072),
            (-3.2, 55.95),
            (-5.0, 58.0),
            (-2.0, 49.0),
        ],
    },
    DatumCase {
        name: "British National Grid, the same shift under a projection",
        crs: "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 \
              +ellps=airy +towgs84=446.448,-125.157,542.060,0.1502,0.2470,0.8421,-20.4894 \
              +units=m +no_defs",
        points: &[
            (-0.1275, 51.5072),
            (-3.2, 55.95),
            (-5.0, 58.0),
            (-2.0, 49.0),
        ],
    },
    DatumCase {
        name: "DHDN, seven parameters on Bessel",
        crs: "+proj=longlat +ellps=bessel \
              +towgs84=598.1,73.7,418.2,0.202,0.045,-2.455,6.7 +no_defs",
        points: &[(13.4, 52.52), (11.5, 50.5), (9.0, 51.0), (12.0, 54.0)],
    },
    DatumCase {
        name: "Soldner Berlin, Cassini on Bessel with a shift",
        crs: "+proj=cass +lat_0=52.41864827777778 +lon_0=13.62720366666667 +x_0=40000 \
              +y_0=10000 +ellps=bessel +towgs84=598.1,73.7,418.2,0.202,0.045,-2.455,6.7 \
              +units=m +no_defs",
        points: &[
            (13.6272, 52.4186),
            (13.4, 52.52),
            (13.2, 52.6),
            (13.75, 52.35),
        ],
    },
    DatumCase {
        name: "Michigan oblique mercator with a null shift",
        crs: "+proj=omerc +lat_0=45.30916666666666 +lonc=-86 +alpha=337.25556 +k=0.9996 \
              +x_0=2546731.496 +y_0=-4354009.816 +no_uoff +gamma=337.25556 +ellps=GRS80 \
              +towgs84=0,0,0,0,0,0,0 +units=m +no_defs",
        points: &[
            (-86.0, 45.3092),
            (-83.0458, 42.3314),
            (-87.3954, 46.5436),
            (-85.6, 44.8),
        ],
    },
    DatumCase {
        name: "UTM on GRS80 with a null three parameter shift",
        crs: "+proj=utm +zone=33 +ellps=GRS80 +towgs84=0,0,0 +units=m +no_defs",
        points: &[(15.0, 52.0), (13.4, 52.52), (18.0, 60.0), (10.0, 48.0)],
    },
    DatumCase {
        name: "ED50, three geocentric translations",
        crs: "+proj=longlat +ellps=intl +towgs84=-87,-98,-121 +no_defs",
        points: &[(2.3522, 48.8566), (12.4964, 41.9028), (10.0, 60.0)],
    },
];

struct CodeCase {
    code: u32,
    northing_first: bool,
    tolerance: f64,
    points: &'static [(f64, f64)],
}

const fn code(code: u32, northing_first: bool, points: &'static [(f64, f64)]) -> CodeCase {
    CodeCase {
        code,
        northing_first,
        tolerance: PROJECTED_METERS,
        points,
    }
}

const fn geographic(code: u32, points: &'static [(f64, f64)]) -> CodeCase {
    CodeCase {
        code,
        northing_first: true,
        tolerance: GEOGRAPHIC_DEGREES,
        points,
    }
}

// codes proj-agreement found within a millimetre of cs2cs 9.8.1 from EPSG:4326 through an
// operation that needs no grid, spread over projection methods and Helmert shifts
const CODE_CASES: &[CodeCase] = &[
    code(
        3035,
        true,
        &[(10.0, 52.0), (-9.0, 40.0), (30.0, 65.0), (25.0, 71.0)],
    ),
    code(
        2154,
        false,
        &[(3.0, 46.5), (2.3522, 48.8566), (-4.5, 48.4), (7.75, 43.7)],
    ),
    code(
        3395,
        false,
        &[(0.0, 0.0), (100.0, 50.0), (-70.0, -40.0), (12.0, 80.0)],
    ),
    code(
        32661,
        true,
        &[(0.0, 89.0), (30.0, 70.0), (-120.0, 75.0), (180.0, 65.0)],
    ),
    code(
        3031,
        false,
        &[(0.0, -80.0), (100.0, -70.0), (-60.0, -75.0), (0.0, -89.0)],
    ),
    code(
        2193,
        true,
        &[
            (173.0, -41.0),
            (174.7762, -41.2865),
            (170.5, -45.87),
            (176.5, -38.0),
        ],
    ),
    code(
        25832,
        false,
        &[(9.0, 0.0), (9.99, 53.55), (11.58, 48.14), (7.0, 60.0)],
    ),
    code(
        28992,
        false,
        &[
            (5.3876, 52.1562),
            (4.8952, 52.3702),
            (6.5, 53.2),
            (5.7, 50.85),
        ],
    ),
    code(
        3005,
        false,
        &[
            (-126.0, 45.0),
            (-123.12, 49.28),
            (-120.0, 54.0),
            (-131.0, 54.0),
        ],
    ),
    code(
        21781,
        false,
        &[
            (7.4396, 46.9524),
            (8.5417, 47.3769),
            (6.14, 46.2),
            (9.5, 46.5),
        ],
    ),
    code(
        3006,
        true,
        &[(15.0, 0.0), (18.07, 59.33), (13.0, 55.6), (20.0, 67.0)],
    ),
    code(
        2039,
        false,
        &[
            (35.2045, 31.7344),
            (34.78, 32.08),
            (35.2, 31.77),
            (34.9, 29.55),
        ],
    ),
    code(
        31370,
        false,
        &[(4.3675, 50.85), (3.72, 51.05), (5.57, 50.63), (4.4, 51.2)],
    ),
    code(
        4087,
        false,
        &[(0.0, 0.0), (100.0, 50.0), (-70.0, -40.0), (10.0, 80.0)],
    ),
    code(
        3416,
        true,
        &[(13.3333, 47.5), (16.37, 48.21), (11.5, 47.3), (15.0, 46.8)],
    ),
    code(
        30200,
        false,
        &[
            (-61.3333, 10.4417),
            (-61.5189, 10.6518),
            (-61.0, 10.3),
            (-60.95, 10.6),
        ],
    ),
    code(
        24500,
        false,
        &[
            (103.853, 1.2876),
            (103.8198, 1.3521),
            (103.95, 1.32),
            (103.7, 1.25),
        ],
    ),
    code(
        3140,
        true,
        &[
            (178.4419, -18.1416),
            (177.4529, -17.61),
            (177.4356, -17.7765),
            (178.0, -17.8),
        ],
    ),
    code(
        3377,
        false,
        &[
            (103.4279, 2.1217),
            (103.7618, 1.4927),
            (102.9, 2.3),
            (103.2, 1.9),
        ],
    ),
    code(
        29873,
        false,
        &[
            (115.0, 4.0),
            (116.0724, 5.9804),
            (110.3592, 1.5533),
            (117.89, 4.25),
        ],
    ),
    code(
        3376,
        false,
        &[
            (115.0, 4.0),
            (116.0724, 5.9804),
            (110.3592, 1.5533),
            (117.89, 4.25),
        ],
    ),
    code(
        3375,
        false,
        &[
            (102.25, 4.0),
            (101.6869, 3.139),
            (100.3327, 5.4141),
            (103.3333, 3.8077),
        ],
    ),
    code(
        3167,
        false,
        &[
            (102.25, 4.0),
            (101.6869, 3.139),
            (100.3327, 5.4141),
            (103.3333, 3.8077),
        ],
    ),
    code(
        3468,
        false,
        &[
            (-133.6667, 57.0),
            (-134.4197, 58.3019),
            (-131.6461, 55.3422),
            (-135.3139, 59.4583),
        ],
    ),
    code(
        2057,
        false,
        &[
            (52.6035, 27.5188),
            (52.75, 27.4),
            (52.5, 27.65),
            (52.6, 27.6),
        ],
    ),
    code(
        8065,
        false,
        &[
            (-111.4, 32.25),
            (-110.9747, 32.2226),
            (-111.8, 31.9),
            (-111.0, 32.6),
        ],
    ),
    code(
        5880,
        false,
        &[
            (-54.0, 0.0),
            (-47.8825, -15.7942),
            (-38.5014, -12.9777),
            (-60.0217, -3.1019),
        ],
    ),
    code(
        8857,
        false,
        &[
            (0.0, 0.0),
            (12.4964, 41.9028),
            (-58.3816, -34.6037),
            (100.0, 60.0),
        ],
    ),
    code(
        8858,
        false,
        &[
            (-90.0, 0.0),
            (-74.006, 40.7128),
            (-58.3816, -34.6037),
            (-122.4194, 37.7749),
        ],
    ),
    code(
        8859,
        false,
        &[
            (150.0, 0.0),
            (139.6917, 35.6895),
            (174.7762, -41.2865),
            (120.0, 30.0),
        ],
    ),
    code(
        8441,
        true,
        &[
            (46.4372, -18.9),
            (47.5162, -18.8792),
            (49.4023, -18.1492),
            (44.2833, -20.2833),
        ],
    ),
    geographic(
        4141,
        &[(35.2, 31.77), (34.78, 32.08), (34.9, 29.55), (35.5, 33.0)],
    ),
    geographic(
        4149,
        &[(7.44, 46.95), (8.54, 47.38), (6.14, 46.2), (9.5, 46.5)],
    ),
    geographic(
        4289,
        &[(4.895, 52.37), (5.4, 51.9), (6.5, 53.2), (5.7, 50.85)],
    ),
    geographic(
        4313,
        &[(4.3675, 50.85), (3.72, 51.05), (5.57, 50.63), (4.4, 51.2)],
    ),
];

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
#[ignore = "needs a cs2cs binary, set PROJICIO_CS2CS"]
fn test_cs2cs_invocation_agrees_on_a_known_point() {
    let utm = "+proj=utm +zone=18 +ellps=WGS84 +units=m +no_defs";
    let [(lon, lat)] = cs2cs(
        proj_string(utm),
        proj_string(WGS84_GEOGRAPHIC),
        &[(585_000.0, 4_510_000.0)],
    )[..] else {
        panic!("expected one point back");
    };
    assert!((lon - (-73.9933)).abs() < 1e-3, "longitude {lon}");
    assert!((lat - 40.7366).abs() < 1e-3, "latitude {lat}");
}

#[test]
#[ignore = "needs a cs2cs binary, set PROJICIO_CS2CS"]
fn test_proj_string_projections_match_cs2cs() {
    let mut mismatches = Mismatches::default();
    for case in projection_cases() {
        compare_both_ways(
            &mut mismatches,
            case.name,
            proj_string(case.geographic),
            proj_string(case.projected),
            case.points,
            PROJECTED_METERS,
        );
    }
    mismatches.assert_empty("PROJ string projection");
}

#[test]
#[ignore = "needs a cs2cs binary, set PROJICIO_CS2CS"]
fn test_proj_string_datum_shifts_match_cs2cs() {
    let mut mismatches = Mismatches::default();
    for case in DATUM_CASES {
        let tolerance = if case.crs.contains("+proj=longlat") {
            DATUM_GEOGRAPHIC_DEGREES
        } else {
            DATUM_PROJECTED_METERS
        };
        compare_both_ways(
            &mut mismatches,
            case.name,
            proj_string(WGS84_DATUM_GEOGRAPHIC),
            proj_string(case.crs),
            case.points,
            tolerance,
        );
    }
    mismatches.assert_empty("PROJ string datum shift");
}

#[test]
#[ignore = "needs a cs2cs binary, set PROJICIO_CS2CS"]
fn test_epsg_codes_match_cs2cs() {
    let mut mismatches = Mismatches::default();
    for case in CODE_CASES {
        let target = format!("EPSG:{}", case.code);
        compare_both_ways(
            &mut mismatches,
            &target,
            Side {
                crs: "EPSG:4326",
                swapped: true,
            },
            Side {
                crs: &target,
                swapped: case.northing_first,
            },
            case.points,
            case.tolerance,
        );
    }
    mismatches.assert_empty("EPSG code");
}
