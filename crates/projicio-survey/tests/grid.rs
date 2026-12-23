use projicio_core::Transform;
use projicio_survey::{
    AngleNotation, Course, Curve, Direction, Error, Heights, LineFactors, Locus, Point,
    ProjectedGrid, Traverse, Turn, courses_between, courses_from_esri_cogo_fields,
    elevation_factor, intersect, parse_angle,
};

fn point(easting: f64, northing: f64) -> Point {
    Point { easting, northing }
}

fn radians(text: &str) -> f64 {
    parse_angle(text, AngleNotation::AsWritten).unwrap().value
}

fn azimuth(text: &str) -> Direction {
    Direction::from_azimuth_radians(radians(text))
}

fn assert_near(value: f64, expected: f64, tolerance: f64) {
    assert!(
        (value - expected).abs() <= tolerance,
        "{value} is not within {tolerance} of {expected}"
    );
}

const WISCONSIN_SOUTH: &str = "EPSG:32154";
const NAD83: &str = "EPSG:4269";

fn grid(crs: &str) -> ProjectedGrid {
    ProjectedGrid::new(Transform::new(crs, NAD83).unwrap()).unwrap()
}

fn grid_point(crs: &str, longitude: f64, latitude: f64) -> Point {
    let converted = Transform::new(NAD83, crs)
        .unwrap()
        .convert(projicio_core::Coord3d::new(longitude, latitude, 0.0))
        .unwrap();
    point(converted.x, converted.y)
}

#[test]
fn grid_scale_and_convergence_match_the_ngs_example() {
    // NOAA Manual NOS NGS 5, section 4
    let grid = grid(WISCONSIN_SOUTH);
    for (latitude, longitude, scale, convergence) in [
        (
            "42°33'00.01150\"",
            "89°15'56.24590\"",
            1.0000420,
            "0°30'16.5\"",
        ),
        (
            "42°31'37.32888\"",
            "89°05'58.04271\"",
            1.0000480,
            "0°37'07.5\"",
        ),
    ] {
        let factors = grid
            .factors_at(grid_point(
                WISCONSIN_SOUTH,
                -radians(longitude).to_degrees(),
                radians(latitude).to_degrees(),
            ))
            .unwrap();
        assert_near(factors.grid_scale, scale, 6e-8);
        let seconds = |radians: f64| radians.to_degrees() * 3600.0;
        assert_near(
            seconds(factors.convergence_radians),
            seconds(radians(convergence)),
            0.06,
        );
    }
}

#[test]
fn the_elevation_and_combined_factors_match_the_ngs_example() {
    let elevation = elevation_factor(20_906_000.0, 865.0, -100.0);
    assert_near(elevation, 0.9999634, 5e-8);
    let factors = LineFactors {
        grid_scale: 1.0000450,
        elevation,
        convergence_radians: 0.0,
    };
    assert_near(factors.combined(), 1.0000084, 5e-8);
    assert_near(4805.468 * factors.combined(), 4805.508, 5e-4);
}

#[test]
fn a_grid_in_feet_has_the_scale_of_the_same_grid_in_metres() {
    // Minnesota Central in metres and in US survey feet
    let factors = |crs: &str| grid(crs).factors_at(grid_point(crs, -94.25, 45.9)).unwrap();
    let (metres, feet) = (factors("EPSG:26992"), factors("EPSG:26850"));
    assert_near(metres.grid_scale, feet.grid_scale, 1e-9);
    assert_near(metres.convergence_radians, feet.convergence_radians, 1e-9);
}

#[test]
fn a_long_line_has_the_scale_at_its_middle_too() {
    // UTM's scale is 0.9996 at the central meridian and grows on both sides of it
    let grid = grid("EPSG:26915");
    let heights = Heights {
        above_geoid_metres: 0.0,
        geoid_metres: 0.0,
    };
    let scale = |half_length: f64| {
        let (from, to) = (
            point(500_000.0 - half_length, 5_000_000.0),
            point(500_000.0 + half_length, 5_000_000.0),
        );
        grid.line_factors(from, to, heights).unwrap().grid_scale
    };
    let end = |half_length: f64| {
        grid.factors_at(point(500_000.0 + half_length, 5_000_000.0))
            .unwrap()
            .grid_scale
    };
    assert_near(scale(2_400.0), end(2_400.0), 1e-10);
    assert_near(scale(50_000.0), (end(50_000.0) + 2.0 * 0.9996) / 3.0, 1e-9);
}

#[test]
fn a_projection_that_is_not_conformal_raises() {
    // NAD83 / Conus Albers, an equal area projection
    let place = grid_point("EPSG:5070", -94.25, 40.0);
    let factors = grid("EPSG:5070").factors_at(place);
    assert!(
        matches!(factors, Err(Error::NotConformal { .. })),
        "{factors:?}"
    );
}

#[test]
fn two_directions_cross_where_the_textbook_has_them() {
    // Ghilani and Wolf, problem 11.12
    let (a, b) = (point(2084.274, 5579.124), point(3012.870, 3589.315));
    let (from_a_to_b, _) = projicio_survey::inverse(a, b).unwrap();
    let (from_b_to_a, _) = projicio_survey::inverse(b, a).unwrap();
    let line = |through, direction: Direction, angle: &str| Locus::Line {
        through,
        direction: direction.turned_right(radians(angle)),
    };
    let points = intersect(
        line(a, from_a_to_b, "310°20'25\""),
        line(b, from_b_to_a, "44°21'58\""),
    )
    .unwrap();
    assert_eq!(points.len(), 1);
    assert_near(points[0].easting, 3568.763, 0.001);
    assert_near(points[0].northing, 5172.375, 0.001);
}

fn assert_two_points(points: &[Point], expected: [(f64, f64); 2]) {
    assert_eq!(points.len(), 2, "{points:?}");
    for (easting, northing) in expected {
        assert!(
            points
                .iter()
                .any(|point| { (point.easting - easting).hypot(point.northing - northing) < 0.01 }),
            "{points:?} has no {easting}, {northing}"
        );
    }
}

#[test]
fn a_direction_and_a_distance_cross_where_the_textbook_has_them() {
    // problem 11.13
    let line = Locus::Line {
        through: point(1248.16, 3133.35),
        direction: azimuth("98°25'00\""),
    };
    let circle = Locus::Circle {
        center: point(1509.15, 1101.89),
        radius: 2657.45,
    };
    let expected = [(3560.56, 2791.19), (34.85, 3312.88)];
    assert_two_points(&intersect(line, circle).unwrap(), expected);
    assert_two_points(&intersect(circle, line).unwrap(), expected);
}

#[test]
fn two_distances_cross_where_the_textbook_has_them() {
    // problem 11.15
    let circle = |easting, northing, radius| Locus::Circle {
        center: point(easting, northing),
        radius,
    };
    let points = intersect(
        circle(3548.53, 2836.49, 798.25),
        circle(4184.62, 1753.52, 1253.64),
    )
    .unwrap();
    assert_two_points(&points, [(4330.13, 2998.69), (3026.23, 2232.83)]);
}

#[test]
fn loci_that_touch_have_one_point_and_loci_that_miss_have_none() {
    let circle = |easting, radius| Locus::Circle {
        center: point(easting, 0.0),
        radius,
    };
    let north_through = |easting| Locus::Line {
        through: point(easting, 7.0),
        direction: azimuth("0"),
    };
    let touching = intersect(circle(0.0, 10.0), north_through(10.0)).unwrap();
    assert_eq!(touching.len(), 1);
    assert_near(touching[0].northing, 0.0, 1e-9);
    assert_eq!(
        intersect(circle(0.0, 10.0), circle(15.0, 5.0)).unwrap(),
        [point(10.0, 0.0)]
    );
    for (first, second) in [
        (circle(0.0, 10.0), north_through(11.0)),
        (circle(0.0, 10.0), circle(30.0, 5.0)),
        (circle(0.0, 10.0), circle(1.0, 5.0)),
        (circle(0.0, 10.0), circle(0.0, 5.0)),
    ] {
        assert_eq!(intersect(first, second).unwrap(), []);
    }
    let parallel = Locus::Line {
        through: point(5.0, 0.0),
        direction: azimuth("180"),
    };
    assert_eq!(
        intersect(north_through(0.0), parallel),
        Err(Error::ParallelDirections)
    );
    assert_eq!(
        intersect(circle(0.0, 10.0), circle(0.0, 10.0)),
        Err(Error::SameCircle)
    );
    assert_eq!(
        intersect(circle(0.0, 0.0), north_through(0.0)),
        Err(Error::NoRadius(0.0))
    );
}

fn with_both_kinds_of_curve() -> Vec<Course> {
    let curve = |radius, central_angle: &str| Curve::new(radius, radians(central_angle)).unwrap();
    vec![
        Course::Line {
            direction: azimuth("100°15'20\""),
            distance: 105.25,
        },
        Course::TangentCurve {
            curve: curve(45.5, "100°00'01\""),
            turn: Turn::Left,
        },
        Course::TangentCurve {
            curve: curve(20.0, "200°00'00\""),
            turn: Turn::Right,
        },
        Course::Curve {
            curve: curve(60.0, "30°00'00\""),
            turn: Turn::Right,
            chord_direction: azimuth("45°07'30\""),
        },
    ]
}

#[test]
fn esri_cogo_fields_have_the_chord_and_a_negative_radius_to_the_left() {
    let traverse =
        Traverse::new(point(0.0, 0.0), with_both_kinds_of_curve(), point(0.0, 0.0)).unwrap();
    let fields = traverse.esri_cogo_fields();
    assert_eq!(fields[0].distance, Some(105.25));
    assert_eq!((fields[0].radius, fields[0].arc_length), (None, None));
    assert_eq!((fields[1].radius, fields[1].distance), (Some(-45.5), None));
    assert_near(
        fields[1].direction_degrees,
        100.0 + 920.0 / 3600.0 - 50.0 - 0.5 / 3600.0,
        1e-9,
    );
    assert_near(
        fields[1].arc_length.unwrap(),
        45.5 * radians("100°00'01\""),
        1e-9,
    );
    assert_eq!(fields[2].radius, Some(20.0));
}

#[test]
fn courses_come_back_from_their_esri_cogo_fields() {
    let start = point(500_000.125, 4_000_000.5);
    let original = Traverse::new(start, with_both_kinds_of_curve(), start).unwrap();
    let metres_per_foot = 1200.0 / 3937.0;
    let fields: Vec<_> = original
        .esri_cogo_fields()
        .into_iter()
        .map(|fields| fields.scaled(metres_per_foot).scaled(1.0 / metres_per_foot))
        .collect();
    let courses: Vec<Course> = courses_from_esri_cogo_fields(&fields)
        .unwrap()
        .iter()
        .map(|written| written.course().unwrap())
        .collect();
    assert!(matches!(courses[1], Course::TangentCurve { .. }));
    assert!(matches!(courses[2], Course::TangentCurve { .. }));
    assert!(matches!(courses[3], Course::Curve { .. }));
    let reopened = Traverse::new(start, courses, start).unwrap();
    for (point, expected) in reopened.points().iter().zip(original.points()) {
        assert_near(point.easting, expected.easting, 1e-8);
        assert_near(point.northing, expected.northing, 1e-8);
    }

    let mut spiral = fields.clone();
    spiral[1].radius2 = Some(0.0);
    assert!(matches!(
        courses_from_esri_cogo_fields(&spiral),
        Err(Error::Course { course: 2, .. })
    ));
    let mut without_a_distance = fields;
    without_a_distance[0].distance = None;
    assert!(matches!(
        courses_from_esri_cogo_fields(&without_a_distance),
        Err(Error::Course { course: 1, .. })
    ));
}

#[test]
fn courses_between_points_have_whole_seconds_and_hundredths() {
    let corners = [point(10.0, 10.0), point(43.33, 54.44), point(10.0, 10.0)];
    let courses: Vec<Course> = courses_between(&corners)
        .unwrap()
        .iter()
        .map(|written| written.course().unwrap())
        .collect();
    let Course::Line {
        direction,
        distance,
    } = courses[0]
    else {
        panic!("{courses:?}");
    };
    assert_eq!(distance, 55.55);
    assert_eq!(direction, azimuth("36°52'12\""));
    assert_eq!(courses.len(), 2);
}
