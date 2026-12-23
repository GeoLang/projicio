use projicio_core::Transform;
use projicio_survey::{
    AzimuthNorth, CentringErrors, Datum, DistanceError, Error, GroundHeights, GroundMeasurements,
    Heights, InstrumentErrors, LengthUnit, Measurement, MeasurementSurface, Point, ProjectedGrid,
    StarNetAdjustment, StarNetDimensions, StarNetFile, StarNetProject,
};

const ARC_SECOND: f64 = std::f64::consts::PI / 648_000.0;
const GRS80: &str = "+proj=longlat +ellps=GRS80 +no_defs";
const UTM_15: &str = "+proj=utm +zone=15 +ellps=GRS80";
const WISCONSIN_SOUTH: &str = "EPSG:32154";
const NAD83: &str = "EPSG:4269";

fn point(easting: f64, northing: f64) -> Point {
    Point { easting, northing }
}

fn assert_near(value: f64, expected: f64, tolerance: f64) {
    assert!(
        (value - expected).abs() <= tolerance,
        "{value} is not within {tolerance} of {expected}"
    );
}

fn grid(projected: &str, geographic: &str) -> ProjectedGrid {
    ProjectedGrid::new(Transform::new(projected, geographic).unwrap()).unwrap()
}

fn arc_to_chord_seconds(grid: &ProjectedGrid, from: Point, to: Point) -> f64 {
    grid.arc_to_chord_radians(from, to).unwrap() / ARC_SECOND
}

#[test]
fn the_arc_to_chord_correction_has_the_true_values_of_ngs_table_3_1() {
    // NOAA Manual NOS NGS 5, table 3.1: 20 km lines 5 degrees from the central meridian, parallels 41 and 43
    let grid = grid(
        "+proj=lcc +lat_0=42 +lon_0=-90 +lat_1=41 +lat_2=43 +ellps=GRS80",
        GRS80,
    );
    // the ends of the lines are from GeographicLib 2.7 GeodSolve and PROJ 9.8.1
    let one_degree_north = point(407473.162354, 122972.460708);
    let two_degrees_north = point(400987.620512, 233908.222513);
    for (from, to, expected) in [
        (one_degree_north, point(427439.103019, 124139.162003), 5.67),
        (one_degree_north, point(422416.037383, 109679.770837), 3.83),
        (one_degree_north, point(408640.381976, 103007.066747), 0.00),
        (
            two_degrees_north,
            point(420962.786049, 235074.901528),
            11.44,
        ),
        (two_degrees_north, point(415936.816566, 220609.380130), 7.91),
        (two_degrees_north, point(402155.344879, 213934.194842), 0.00),
    ] {
        assert_near(arc_to_chord_seconds(&grid, from, to), expected, 0.0055);
    }
}

#[test]
fn the_arc_to_chord_correction_of_long_lines_is_that_of_geographiclib() {
    // GeographicLib 2.7 GeodSolve azimuth less PROJ 9.8.1 convergence, taken from the azimuth between PROJ's coordinates
    let utm = grid(UTM_15, GRS80);
    let mga = grid("+proj=utm +zone=55 +south +ellps=GRS80", GRS80);
    let wisconsin = grid(WISCONSIN_SOUTH, NAD83);
    let east_of_meridian = point(736446.026103, 4987329.504579);
    let in_wisconsin = point(682201.579693, 56039.493964);
    for (grid, from, to, expected) in [
        (
            &utm,
            east_of_meridian,
            point(734586.628794, 5037309.032428),
            -29.8901,
        ),
        (
            &utm,
            east_of_meridian,
            point(732712.844094, 5087287.480532),
            -59.6203,
        ),
        (
            &utm,
            east_of_meridian,
            point(773852.607609, 5058081.845330),
            -44.6636,
        ),
        (
            &utm,
            east_of_meridian,
            point(738290.919616, 4937348.896664),
            30.0491,
        ),
        (
            &utm,
            east_of_meridian,
            point(736438.617328, 4987529.424842),
            -0.1199,
        ),
        (
            &utm,
            point(263553.973897, 4987329.504579),
            point(274063.478545, 5036225.693321),
            28.8840,
        ),
        (
            &mga,
            point(766962.120171, 5900919.306662),
            point(768530.863314, 5950918.867019),
            -33.9770,
        ),
        (
            &wisconsin,
            in_wisconsin,
            point(732200.715232, 56642.180010),
            -12.6093,
        ),
        (
            &wisconsin,
            in_wisconsin,
            point(632202.370842, 55442.920998),
            12.6094,
        ),
    ] {
        assert_near(arc_to_chord_seconds(grid, from, to), expected, 0.01);
    }
}

#[test]
fn a_line_on_the_central_meridian_has_no_arc_to_chord_correction() {
    let on_meridian = point(500000.0, 4982950.400107);
    let north = point(500000.0, 5032930.400107);
    let seconds = arc_to_chord_seconds(&grid(UTM_15, GRS80), on_meridian, north);
    assert_near(seconds, 0.0, 1e-3);
}

#[test]
fn the_grid_scale_turns_a_geodesic_length_into_the_grid_length() {
    // 80 km of GeographicLib's geodesic is 80032.156 m between PROJ's coordinates
    let factors = grid(UTM_15, GRS80)
        .line_factors(
            point(736446.026103, 4987329.504579),
            point(773852.607609, 5058081.845330),
            Heights {
                above_geoid_metres: 0.0,
                geoid_metres: 0.0,
            },
        )
        .unwrap();
    assert_near(80000.0 * factors.combined(), 80032.156422, 0.002);
}

fn project(dimensions: StarNetDimensions) -> StarNetProject {
    StarNetProject {
        unit: LengthUnit::Metre,
        dimensions,
        instrument: InstrumentErrors {
            angle_radians: Some(ARC_SECOND),
            azimuth_radians: Some(ARC_SECOND),
            direction_radians: Some(ARC_SECOND),
            distance: Some(DistanceError {
                constant: 0.005,
                parts_per_million: 1.0,
            }),
            levelling_per_root_section: Some(0.001),
            centring: CentringErrors::default(),
            ..InstrumentErrors::default()
        },
    }
}

fn ground(grid: ProjectedGrid, heights: GroundHeights) -> GroundMeasurements {
    GroundMeasurements {
        grid,
        heights,
        geoid_metres: -30.0,
        azimuths_from: Some(AzimuthNorth::Geodetic),
    }
}

const PROJECT_HEIGHT: GroundHeights = GroundHeights::Project {
    above_geoid_metres: 1000.0,
};

fn adjusted(
    text: &str,
    dimensions: StarNetDimensions,
    ground: GroundMeasurements,
) -> Result<StarNetAdjustment, Error> {
    StarNetFile::parse(text, project(dimensions))?.adjusted(
        Datum::FromStations,
        &MeasurementSurface::Ground(Box::new(ground)),
    )
}

fn plane(text: &str, ground: GroundMeasurements) -> Result<StarNetAdjustment, Error> {
    adjusted(text, StarNetDimensions::Two, ground)
}

fn position(adjustment: &StarNetAdjustment, name: &str) -> Point {
    let station = adjustment
        .network
        .stations
        .iter()
        .find(|station| station.name == name)
        .unwrap();
    let position = station.position.unwrap();
    point(position.easting.value, position.northing.value)
}

fn assert_position(value: Point, easting: f64, northing: f64, tolerance: f64) {
    assert_near(value.easting, easting, tolerance);
    assert_near(value.northing, northing, tolerance);
}

const LONG_TRIANGLE_STATIONS: &str = "C A 4987329.504579 736446.026103 ! !
C B 5037349 734546
C C 5008569 770374
";

// GeographicLib 2.7 azimuths and lengths, the lengths times 1 + 970 / R for a height of 1000 m and a geoid of -30 m
const LONG_TRIANGLE: &str = "B A-B 0-00-00
A A-B-C 60-00-00
A B-C-A 49-06-25.66106
A C-A-B 70-53-38.72983
D A-B 50007.60394
D A-C 40006.08325
D B-C 45832.45776
SS C-A-D 219-41-16.34745 12001.82496
";

fn long_triangle() -> String {
    format!("{LONG_TRIANGLE_STATIONS}{LONG_TRIANGLE}")
}

#[test]
fn a_ground_network_far_from_the_central_meridian_has_the_coordinates_of_geographiclib_and_proj() {
    let adjustment = plane(
        &long_triangle(),
        ground(grid(UTM_15, GRS80), PROJECT_HEIGHT),
    )
    .unwrap();
    assert_position(
        position(&adjustment, "B"),
        734586.628794,
        5037309.032428,
        0.002,
    );
    assert_position(
        position(&adjustment, "C"),
        770334.484546,
        5008609.142167,
        0.002,
    );
    let sideshot = &adjustment.sideshots[0];
    assert_position(sideshot.point, 782236.633391, 5007029.876559, 0.002);
    let largest_residual = adjustment
        .network
        .observations
        .iter()
        .filter_map(|observation| observation.standardized_residual())
        .fold(0.0, f64::max);
    assert!(largest_residual < 0.1, "{largest_residual}");
    let azimuth = &adjustment.network.observations[0];
    // less the convergence PROJ has at A, 2.12229972 degrees, and the t - T of A-B
    assert_near(
        azimuth.grid_correction.unwrap() / ARC_SECOND,
        -2.12229972 * 3600.0 - 29.8901,
        0.01,
    );
}

#[test]
fn a_direction_set_is_corrected_like_the_angle_between_its_directions() {
    let with_directions = long_triangle().replace(
        "A A-B-C 60-00-00\n",
        "DB A\nDN B 10-00-00\nDN C 70-00-00\nDE\n",
    );
    let surface = ground(grid(UTM_15, GRS80), PROJECT_HEIGHT);
    let adjustment = plane(&with_directions, surface).unwrap();
    assert_position(
        position(&adjustment, "C"),
        770334.484546,
        5008609.142167,
        0.002,
    );
    let correction = adjustment.network.observations[1].grid_correction.unwrap();
    assert_near(correction / ARC_SECOND, -29.8901, 0.01);
}

#[test]
fn grid_azimuths_are_not_corrected() {
    // the grid azimuth between PROJ's coordinates of A and B
    let with_grid_azimuth = long_triangle().replace("B A-B 0-00-00", "B A-B 357-52-09.83094");
    let surface = GroundMeasurements {
        azimuths_from: Some(AzimuthNorth::Grid),
        ..ground(grid(UTM_15, GRS80), PROJECT_HEIGHT)
    };
    let adjustment = plane(&with_grid_azimuth, surface).unwrap();
    assert_position(
        position(&adjustment, "B"),
        734586.628794,
        5037309.032428,
        0.002,
    );
    assert_eq!(adjustment.network.observations[0].grid_correction, None);
}

// NOAA Manual NOS NGS 5, section 4.4, with the spire 2.3 miles along the starting azimuth
const NGS_TRAVERSE: &str = "C Spire 65068.440 660340.719 ! !
C 1 61367.006 660318.626 ! !
C 6 58949.532 673994.015 ! !
C Mark 58464.485 673872.558 ! !
C 2 61276 665124
C 3 57320 665376
C 4 58255 670254
C 5 61747 670511
A 1-Spire-2 90-44-18.3 5
A 2-1-3 265-15-55.2 5
A 3-2-4 82-48-26.9 5
A 4-3-5 105-03-08.6 5
A 5-4-6 304-33-46.2 5
A 6-5-Mark 245-17-39.5 5
D 1-2 4805.468 0.05
D 2-3 3963.694 0.05
D 3-4 4966.083 0.05
D 4-5 3501.223 0.05
D 5-6 4466.935 0.05
";

#[test]
fn the_ngs_traverse_has_the_published_grid_angles_and_lengths() {
    let foot = 1200.0 / 3937.0;
    let surface = GroundMeasurements {
        geoid_metres: -100.0 * foot,
        ..ground(
            grid(WISCONSIN_SOUTH, NAD83),
            GroundHeights::Project {
                above_geoid_metres: 865.0 * foot,
            },
        )
    };
    let adjustment = plane(NGS_TRAVERSE, surface).unwrap();
    let corrections: Vec<f64> = adjustment
        .network
        .observations
        .iter()
        .map(|observation| observation.grid_correction.unwrap())
        .collect();
    // the manual rounds each t - T to 0.1 seconds and uses an approximate formula
    for (correction, seconds) in corrections.iter().zip([-1.1, -1.2, -1.3, -1.3, -0.9, -0.8]) {
        assert_near(correction / ARC_SECOND, seconds, 0.1);
    }
    let reduced: Vec<f64> = adjustment.network.observations[6..]
        .iter()
        .map(|observation| observation.observed + observation.grid_correction.unwrap())
        .collect();
    // point 2 is 90 m south of point 1, where the manual has a grid scale of 1.0000420
    assert_near(reduced[0], 4805.468 * 1.0000420 * 0.9999634, 0.002);
    // the manual has one factor for all lines, and the scale differs from it by up to 6 ppm
    let grid_lengths = [4805.508, 3963.727, 4966.125, 3501.252, 4466.973];
    for (reduced, grid_length) in reduced.iter().zip(grid_lengths) {
        assert_near(*reduced, grid_length, 6e-6 * grid_length);
    }
}

#[test]
fn distances_are_reduced_with_the_levelled_heights_of_their_stations() {
    let text = "C A 4987329.504579 736446.026103 100 ! ! !
.2D
C B 4988329 736446
.3D
L A-B 1800 1
.2D
B A-B 0-00-00
D A-B 1000
";
    let surface = ground(grid(UTM_15, GRS80), GroundHeights::Stations);
    let adjustment = adjusted(text, StarNetDimensions::Three, surface).unwrap();
    let distance = adjustment.network.observations[2];
    // PROJ's scale at A is 1.0002875, and the mean height is 1000 - 30 over a radius of 6378 km
    let expected = 1000.0 * (1.0002875 * (1.0 - 970.0 / 6_378_000.0) - 1.0);
    assert_near(distance.grid_correction.unwrap(), expected, 2e-4);

    let without_height = text.replace("L A-B 1800 1\n", "");
    let surface = ground(grid(UTM_15, GRS80), GroundHeights::Stations);
    let error = adjusted(&without_height, StarNetDimensions::Three, surface).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("distance A-B: it is measured on the ground and station B has no height"),
        "{error}"
    );
}

#[test]
fn free_heights_do_not_reduce_distances() {
    let text = "C A 4987329 736446\nC B 4988329 736446\nD A-B 1000\n.3D\nL A-B 5 1\n";
    let file =
        StarNetFile::parse(&format!(".2D\n{text}"), project(StarNetDimensions::Three)).unwrap();
    let surface = ground(grid(UTM_15, GRS80), GroundHeights::Stations);
    let error = file
        .adjusted(
            Datum::InnerConstraints,
            &MeasurementSurface::Ground(Box::new(surface)),
        )
        .unwrap_err();
    assert_eq!(error, Error::FreeHeights);
}

#[test]
fn ground_input_without_what_it_needs_raises() {
    let error_of =
        |surface: GroundMeasurements| plane(&long_triangle(), surface).unwrap_err().to_string();
    let no_heights = error_of(ground(grid(UTM_15, GRS80), GroundHeights::Stations));
    assert!(
        no_heights.contains("station A has no height"),
        "{no_heights}"
    );
    let no_north = error_of(GroundMeasurements {
        azimuths_from: None,
        ..ground(grid(UTM_15, GRS80), PROJECT_HEIGHT)
    });
    assert!(no_north.contains("azimuth A-B: "), "{no_north}");
    assert!(no_north.contains("grid or geodetic"), "{no_north}");
    // Minnesota Central in US survey feet
    let in_feet = error_of(ground(grid("EPSG:26850", NAD83), PROJECT_HEIGHT));
    assert!(in_feet.contains("in units of 0.3048006"), "{in_feet}");
    let not_a_height = error_of(GroundMeasurements {
        geoid_metres: f64::NAN,
        ..ground(grid(UTM_15, GRS80), PROJECT_HEIGHT)
    });
    assert!(not_a_height.contains("not a height"), "{not_a_height}");
    let geographic = ProjectedGrid::new(Transform::new(NAD83, WISCONSIN_SOUTH).unwrap());
    assert!(matches!(geographic, Err(Error::NotProjected(_))));
}

#[test]
fn an_unweighted_level_line_does_not_give_a_station_a_height() {
    let file = StarNetFile::parse(
        "E A 100 !\nL A-B 5 1\nL B-C 5 1 *\n",
        project(StarNetDimensions::Three),
    )
    .unwrap();
    assert!(matches!(
        file.network.observations[1].measurement,
        Measurement::HeightDifference { .. }
    ));
    let height_of = |name: &str| {
        let station = file.network.station_index(name).unwrap();
        file.network.stations[station].height
    };
    assert!(height_of("B").is_some());
    assert_eq!(height_of("C"), None);
}
