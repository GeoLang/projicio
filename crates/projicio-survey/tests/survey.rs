use projicio_survey::{
    AdjustmentRule, AngleNotation, AzimuthReference, Course, CourseErrors, Curve, CurveElements,
    DegreeOfCurve, Direction, DirectionNotation, DistanceError, Error, EsriTraverseFile,
    LengthUnit, NoArea, Point, Side, Traverse, Turn, WrittenValue, directions_from_angles, inverse,
    parse_angle,
};

const NORTH_AZIMUTH: DirectionNotation = DirectionNotation {
    azimuth_reference: AzimuthReference::North,
    angle: AngleNotation::AsWritten,
};

fn direction(text: &str) -> Direction {
    Direction::parse(text, NORTH_AZIMUTH).unwrap()
}

fn angle(text: &str) -> WrittenValue {
    parse_angle(text, AngleNotation::AsWritten).unwrap()
}

fn length(text: &str) -> WrittenValue {
    WrittenValue::parse_length(text).unwrap()
}

fn line(direction_text: &str, distance: f64) -> Course {
    Course::Line {
        direction: direction(direction_text),
        distance,
    }
}

fn point(easting: f64, northing: f64) -> Point {
    Point { easting, northing }
}

fn assert_near(value: f64, expected: f64, tolerance: f64) {
    assert!(
        (value - expected).abs() <= tolerance,
        "{value} is not within {tolerance} of {expected}"
    );
}

fn degrees(direction: Direction) -> f64 {
    direction.azimuth_radians().to_degrees()
}

#[test]
fn directions_parse_in_every_notation() {
    for (text, expected) in [
        ("S 25° 43' W", 205.716667),
        ("S. 25° 43' W.", 205.716667),
        ("N45-30-40W", 314.488889),
        ("N 45°30'40'' W", 314.488889),
        ("n 45 30 40 west", 314.488889),
        ("South 89° 54' 41\" West", 269.911389),
        ("South 00° 16' 00” East", 179.733333),
        ("N 50g E", 45.0),
        ("N 45.5 E", 45.5),
        ("100g", 90.0),
        ("137.4160g", 123.6744),
        ("123.6744", 123.6744),
        ("123-40-28", 123.674444),
        ("123°40'28\"", 123.674444),
        ("360", 0.0),
    ] {
        assert_near(degrees(direction(text)), expected, 1e-6);
    }
}

#[test]
fn the_caller_selects_packed_angles_and_south_azimuths() {
    let packed = |text| {
        let notation = DirectionNotation {
            angle: AngleNotation::PackedDegreesMinutesSeconds,
            ..NORTH_AZIMUTH
        };
        Direction::parse(text, notation)
    };
    assert_near(degrees(packed("123.4028").unwrap()), 123.674444, 1e-6);
    assert_near(degrees(packed("123.402850").unwrap()), 123.674583, 1e-6);
    assert_near(degrees(packed("N45.3W").unwrap()), 314.5, 1e-9);
    assert!(packed("123.6028").is_err());
    assert!(packed("123.4060").is_err());

    let from_south = DirectionNotation {
        azimuth_reference: AzimuthReference::South,
        ..NORTH_AZIMUTH
    };
    assert_near(
        degrees(Direction::parse("190", from_south).unwrap()),
        10.0,
        1e-9,
    );
}

#[test]
fn a_direction_that_does_not_parse_raises_with_its_position() {
    for (text, expected_position) in [
        ("N 91° E", 3),
        ("N45-60-00W", 5),
        ("N 45° 30\" W", 9),
        ("N45-30-W", 8),
        ("N 45.5° 30' W", 9),
        ("N 45°", 6),
        ("361", 1),
        ("-10", 1),
        ("45x", 3),
        ("", 1),
    ] {
        let Err(Error::Text { position, .. }) = Direction::parse(text, NORTH_AZIMUTH) else {
            panic!("{text:?} parsed");
        };
        assert_eq!(position, expected_position, "{text:?}");
    }
}

#[test]
fn a_quadrant_bearing_is_written_with_rounded_seconds() {
    assert_eq!(
        direction("314.488888889").quadrant_bearing(),
        "N 45°30'40\" W"
    );
    assert_eq!(direction("179.99999").quadrant_bearing(), "S 0°00'00\" E");
    assert_eq!(direction("59.99999").quadrant_bearing(), "N 60°00'00\" E");
}

// Ghilani and Wolf, problem 10.7
fn five_sided_traverse(start: Point) -> Traverse {
    let courses = vec![
        line("122°32'16\"", 2157.34),
        line("35°08'24\"", 1722.58),
        line("282°23'48\"", 1318.15),
        line("319°48'20\"", 1536.06),
        line("197°19'00\"", 1785.58),
    ];
    Traverse::new(start, courses, start).unwrap()
}

#[test]
fn a_closed_traverse_has_its_misclosure_and_ratio() {
    let traverse = five_sided_traverse(point(20000.0, 15000.0));
    let misclosure = traverse.misclosure();
    assert_near(misclosure.easting, -0.054, 0.0005);
    assert_near(misclosure.northing, -0.037, 0.0005);
    assert_near(misclosure.length(), 0.065, 0.0005);
    assert_near(traverse.closure_ratio().unwrap(), 130_000.0, 1000.0);
}

fn course_errors(constant: f64) -> CourseErrors {
    CourseErrors {
        distance: DistanceError {
            constant,
            parts_per_million: 5.0,
        },
        direction_radians: 10.0 * std::f64::consts::PI / 648_000.0,
    }
}

#[test]
fn least_squares_gives_the_coordinates_of_a_separate_solution() {
    // a numpy solution with the closure as constraints, 0.02 ft, 5 ppm and 10 seconds
    let traverse = five_sided_traverse(point(20000.0, 15000.0));
    let adjusted = traverse
        .adjusted(AdjustmentRule::LeastSquares(course_errors(0.02)))
        .unwrap();
    let expected = [
        (21818.73410949, 13839.68756147),
        (22810.21762887, 15248.32053479),
        (21522.80339762, 15531.30731438),
        (20531.46823423, 16704.65054963),
        (20000.0, 15000.0),
    ];
    for (point, (easting, northing)) in adjusted.points()[1..].iter().zip(expected) {
        assert_near(point.easting, easting, 1e-6);
        assert_near(point.northing, northing, 1e-6);
    }

    let foot = 0.3048;
    let in_metres = Traverse::new(
        point(0.0, 0.0),
        traverse
            .courses()
            .iter()
            .map(|course| course.scaled(foot))
            .collect(),
        point(0.0, 0.0),
    )
    .unwrap()
    .adjusted(AdjustmentRule::LeastSquares(course_errors(0.02)).scaled(foot))
    .unwrap();
    assert_near(in_metres.points()[1].easting, 1818.73410949 * foot, 1e-6);
}

#[test]
fn least_squares_closes_an_open_traverse_on_its_end_and_keeps_the_radius() {
    let rule = AdjustmentRule::LeastSquares(course_errors(0.02));
    let end = point(300.05, 99.96);
    let courses = vec![
        line("90°00'00\"", 100.0),
        Course::Curve {
            curve: Curve::new(100.0, std::f64::consts::FRAC_PI_2).unwrap(),
            turn: Turn::Left,
            chord_direction: direction("45°00'00\""),
        },
        line("90°00'00\"", 100.0),
    ];
    let adjusted = Traverse::new(point(0.0, 0.0), courses, end)
        .unwrap()
        .adjusted(rule)
        .unwrap();
    assert!(adjusted.misclosure().length() < 1e-9);
    let Course::Curve { curve, .. } = adjusted.courses()[1] else {
        panic!("{:?}", adjusted.courses());
    };
    assert_eq!(curve.radius(), 100.0);
    let single = Traverse::new(point(0.0, 0.0), vec![line("90°00'00\"", 100.0)], end).unwrap();
    assert!(matches!(
        single.adjusted(rule),
        Err(Error::Course { course: 1, .. })
    ));
}

#[test]
fn the_compass_rule_gives_the_published_coordinates() {
    // problem 10.8
    let adjusted = five_sided_traverse(point(20000.0, 15000.0))
        .adjusted(AdjustmentRule::Compass)
        .unwrap();
    let expected = [
        (20000.0, 15000.0),
        (21818.73, 13839.67),
        (22810.22, 15248.32),
        (21522.81, 15531.30),
        (20531.47, 16704.64),
        (20000.0, 15000.0),
    ];
    assert_eq!(adjusted.points().len(), expected.len());
    for (point, (easting, northing)) in adjusted.points().iter().zip(expected) {
        assert_near(point.easting, easting, 0.01);
        assert_near(point.northing, northing, 0.01);
    }
    assert!(adjusted.misclosure().length() < 1e-8);
    // problem 12.7
    let area = adjusted.area().unwrap();
    assert_near(area, 3_570_400.0, 50.0);
    assert_near(LengthUnit::UsSurveyFoot.acres(area), 81.965, 0.0005);
}

#[test]
fn the_transit_rule_corrects_each_axis_by_the_size_of_the_course_along_it() {
    let traverse = five_sided_traverse(point(0.0, 0.0));
    let adjusted = traverse.adjusted(AdjustmentRule::Transit).unwrap();
    assert!(adjusted.misclosure().length() < 1e-8);
    let latitudes = |traverse: &Traverse| -> Vec<f64> {
        traverse
            .points()
            .windows(2)
            .map(|side| side[1].northing - side[0].northing)
            .collect()
    };
    let measured = latitudes(&traverse);
    let corrections: Vec<f64> = latitudes(&adjusted)
        .iter()
        .zip(&measured)
        .map(|(adjusted, measured)| adjusted - measured)
        .collect();
    for (correction, latitude) in corrections.iter().zip(&measured) {
        assert_near(
            correction / latitude.abs(),
            corrections[0] / measured[0].abs(),
            1e-9,
        );
    }

    let square = Traverse::new(
        point(0.0, 0.0),
        vec![
            line("90", 100.0),
            line("180", 100.2),
            line("270", 100.0),
            line("0", 100.0),
        ],
        point(0.0, 0.0),
    )
    .unwrap()
    .adjusted(AdjustmentRule::Transit)
    .unwrap();
    assert_near(square.points()[1].northing, 0.0, 1e-9);
    assert_near(square.points()[2].northing, -100.1, 1e-3);
}

#[test]
fn a_transit_rule_with_nothing_to_correct_raises() {
    let straight =
        Traverse::new(point(0.0, 0.0), vec![line("0", 100.0)], point(1.0, 100.0)).unwrap();
    assert_eq!(
        straight.adjusted(AdjustmentRule::Transit),
        Err(Error::NothingToCorrect {
            axis: "easting",
            misclosure: -1.0
        })
    );
}

#[test]
fn a_traverse_between_known_points_matches_the_ngs_example() {
    // NOAA Manual NOS NGS 5, section 4.4
    let clockwise_angles: Vec<f64> = [
        "90°44'17.2\"",
        "265°15'54.0\"",
        "82°48'25.6\"",
        "105°03'07.3\"",
        "304°33'45.3\"",
        "245°17'38.7\"",
    ]
    .iter()
    .map(|text| angle(text).value)
    .collect();
    let angles = directions_from_angles(
        direction("0°20'31.2\""),
        &clockwise_angles,
        direction("194°03'28.5\""),
    )
    .unwrap();
    assert_near(
        angles.angular_misclosure_radians.to_degrees() * 3600.0,
        10.8,
        0.01,
    );
    let distances = [4805.508, 3963.727, 4966.125, 3501.252, 4466.973];
    assert_eq!(angles.directions.len(), distances.len());
    let courses = angles
        .directions
        .iter()
        .zip(distances)
        .map(|(direction, distance)| Course::Line {
            direction: *direction,
            distance,
        })
        .collect();
    let traverse = Traverse::new(
        point(660318.626, 61367.006),
        courses,
        point(673994.015, 58949.532),
    )
    .unwrap();
    assert_near(traverse.misclosure().northing, 1.007, 0.002);
    assert_near(traverse.misclosure().easting, -1.046, 0.002);
    assert_eq!(traverse.area(), Err(NoArea::EndIsNotStart));
    let adjusted = traverse.adjusted(AdjustmentRule::Compass).unwrap();
    let expected = [
        (61276.239, 665123.513),
        (57320.394, 665376.447),
        (58254.918, 670254.045),
        (61746.595, 670510.777),
    ];
    for (point, (northing, easting)) in adjusted.points()[1..5].iter().zip(expected) {
        assert_near(point.northing, northing, 0.002);
        assert_near(point.easting, easting, 0.002);
    }
}

// BLM, Specifications for Descriptions of Land, chapter III
fn deed_with_a_curve() -> Traverse {
    let curve = Curve::from_elements(CurveElements {
        radius: Some(length("419.43")),
        central_angle_radians: Some(angle("42° 57' 00\"")),
        arc_length: Some(length("314.42")),
        ..CurveElements::default()
    })
    .unwrap();
    assert_near(curve.arc_length(), 314.41, 0.005);
    let courses = vec![
        line("South 00° 16' 00\" West", 450.78),
        line("South 89° 54' 41\" West", 1325.26),
        line("North 00° 12' 00\" East", 823.02),
        line("South 78° 48' 00\" East", 462.00),
        Course::TangentCurve {
            curve,
            turn: Turn::Right,
        },
        line("South 35° 51' 00\" East", 327.16),
        line("North 70° 20' 02\" East", 447.26),
    ];
    Traverse::new(point(0.0, 0.0), courses, point(0.0, 0.0)).unwrap()
}

#[test]
fn a_deed_with_a_curve_closes_and_has_its_printed_area() {
    let deed = deed_with_a_curve();
    assert!(deed.misclosure().length() < 0.004);
    let acres = LengthUnit::UsSurveyFoot.acres(deed.area().unwrap());
    assert_near(acres, 17.64, 0.005);
}

fn second_deed() -> Traverse {
    Traverse::new(
        point(0.0, 0.0),
        vec![
            line("S. 25° 43' W.", 1900.0),
            line("S. 57° 30' W.", 3000.0),
            line("S. 32° 30' E.", 830.0),
            line("N. 57° 30' E.", 4000.0),
            line("N. 25° 43' E.", 1650.0),
            line("N. 34° 17' W.", 550.0),
            line("S. 85° 38' W.", 871.6),
        ],
        point(0.0, 0.0),
    )
    .unwrap()
}

#[test]
fn a_second_deed_has_its_printed_area_and_does_not_close() {
    let deed = second_deed();
    assert_near(deed.perimeter(), 12801.6, 1e-9);
    assert_near(deed.misclosure().length(), 1.997, 0.0005);
    assert_near(deed.closure_ratio().unwrap(), 6411.0, 1.0);
    let acres = LengthUnit::UsSurveyFoot.acres(deed.area().unwrap());
    // BLM prints 121.66 acres
    assert_near(acres, 121.66, 0.05);
}

fn loop_from_origin(courses: Vec<Course>) -> Traverse {
    Traverse::new(point(0.0, 0.0), courses, point(0.0, 0.0)).unwrap()
}

fn curve(turn: Turn, radius: f64, degrees: f64, chord_direction: &str) -> Course {
    Course::Curve {
        curve: Curve::new(radius, degrees.to_radians()).unwrap(),
        turn,
        chord_direction: direction(chord_direction),
    }
}

fn courses_cross(first: usize, second: usize) -> Result<f64, NoArea> {
    Err(NoArea::SidesCross {
        first: Side::Course(first),
        second: Side::Course(second),
    })
}

#[test]
fn a_mistyped_bearing_that_crosses_another_course_has_no_area() {
    let mut courses = second_deed().courses().to_vec();
    courses[2] = line("N. 32° 30' E.", 830.0);
    let deed = loop_from_origin(courses);
    assert_eq!(deed.area(), courses_cross(1, 4));
    assert!(deed.misclosure().length() > 1000.0);
}

#[test]
fn a_curve_that_crosses_a_line_its_chord_misses_has_no_area() {
    let with_side = |fifth: Course| {
        loop_from_origin(vec![
            line("90", 100.0),
            line("0", 100.0),
            line("270", 100.0),
            fifth,
        ])
        .area()
    };
    assert_near(with_side(line("180", 100.0)).unwrap(), 10_000.0, 1e-6);
    // a half circle of radius 50 inside the square stops short of the east side, 270 degrees do not
    let half_circle = with_side(curve(Turn::Left, 50.0, 180.0, "180"));
    assert_near(
        half_circle.unwrap(),
        10_000.0 + std::f64::consts::PI * 1250.0,
        1e-6,
    );
    let inward = with_side(curve(Turn::Right, 50.0, 180.0, "180"));
    assert_near(
        inward.unwrap(),
        10_000.0 - std::f64::consts::PI * 1250.0,
        1e-6,
    );
    let chord = 100.0;
    let radius = chord / (2.0 * 120.0_f64.to_radians().sin());
    assert_eq!(
        with_side(curve(Turn::Right, radius, 240.0, "180")),
        courses_cross(1, 4)
    );
}

#[test]
fn two_curves_that_cross_or_run_along_each_other_have_no_area() {
    let lens = |second_radius: f64, second_turn: Turn, second_degrees: f64| {
        loop_from_origin(vec![
            curve(Turn::Right, 50.0, 180.0, "0"),
            curve(second_turn, second_radius, second_degrees, "180"),
        ])
        .area()
    };
    assert_near(
        lens(50.0, Turn::Right, 180.0).unwrap(),
        std::f64::consts::PI * 2500.0,
        1e-6,
    );
    assert_eq!(lens(50.0, Turn::Left, 180.0), courses_cross(1, 2));

    // two facing half circles of radius 50 on sides 80 apart
    let facing = loop_from_origin(vec![
        curve(Turn::Left, 50.0, 180.0, "0"),
        line("270", 80.0),
        curve(Turn::Left, 50.0, 180.0, "180"),
        line("90", 80.0),
    ]);
    assert_near(
        facing.area().unwrap(),
        8000.0 + std::f64::consts::PI * 2500.0,
        1e-6,
    );
}

#[test]
fn a_closing_gap_that_crosses_a_course_has_no_area() {
    let gap_across = loop_from_origin(vec![
        line("90", 100.0),
        line("0", 100.0),
        line("270", 50.0),
        line("180", 80.0),
        line("39.8056", 39.0512),
    ]);
    assert_eq!(
        gap_across.area(),
        Err(NoArea::SidesCross {
            first: Side::Course(4),
            second: Side::ClosingGap,
        })
    );
}

#[test]
fn a_boundary_that_runs_back_along_itself_has_no_area() {
    let out_and_back = loop_from_origin(vec![line("0", 100.0), line("180", 100.0)]);
    assert_eq!(out_and_back.area(), courses_cross(1, 2));
    let spike = loop_from_origin(vec![
        line("90", 100.0),
        line("0", 150.0),
        line("180", 50.0),
        line("270", 100.0),
        line("180", 100.0),
    ]);
    assert_eq!(spike.area(), courses_cross(2, 3));
}

#[test]
fn an_overshoot_within_the_closing_tolerance_still_has_an_area() {
    // course 4 passes course 1 by 0.05 in 400, one part in 8000
    let square = |last: f64| {
        loop_from_origin(vec![
            line("90", 100.0),
            line("0", 100.0),
            line("270", 99.99),
            line("180", last),
        ])
    };
    let closed = square(100.05);
    assert!(closed.closes());
    assert_near(closed.area().unwrap(), 10_000.0, 5.0);
    // at one part in 80 it crosses
    let open = square(105.0);
    assert!(!open.closes());
    assert_eq!(open.area(), courses_cross(1, 4));
    assert!(
        open.adjusted(AdjustmentRule::Compass)
            .unwrap()
            .area()
            .is_ok()
    );
}

#[test]
fn courses_that_pass_close_to_each_other_keep_their_area() {
    // the last two corners of the slot are 0.01 apart
    let slot = |width: f64| {
        loop_from_origin(vec![
            line("90", 100.0),
            line("0", 100.0),
            line("270", 50.0),
            line("180", 90.0),
            line("270", width),
            line("0", 90.0),
            line("270", 50.0 - width),
            line("180", 100.0),
        ])
        .area()
    };
    assert_near(slot(0.01).unwrap(), 10_000.0 - 0.9, 1e-6);
}

#[test]
fn a_drawn_curve_stays_on_its_circle_and_ends_on_the_traverse_points() {
    let quarter = Curve::new(100.0, 90.0_f64.to_radians()).unwrap();
    let traverse = Traverse::new(
        point(0.0, 0.0),
        vec![
            line("0", 50.0),
            Course::TangentCurve {
                curve: quarter,
                turn: Turn::Right,
            },
        ],
        point(0.0, 0.0),
    )
    .unwrap();
    assert_near(traverse.points()[2].easting, 100.0, 1e-9);
    assert_near(traverse.points()[2].northing, 150.0, 1e-9);
    let drawn_line = traverse.drawn_line(5.0_f64.to_radians());
    assert_eq!(drawn_line.course_ends, [1, 19]);
    let drawn = drawn_line.points;
    assert_eq!(drawn.len(), 2 + 18);
    assert_eq!(drawn[drawn.len() - 1], traverse.points()[2]);
    for point in &drawn[1..] {
        let radius = (point.easting - 100.0).hypot(point.northing - 50.0);
        assert_near(radius, 100.0, 1e-9);
        assert!(point.easting <= 100.0 + 1e-9 && point.northing >= 50.0 - 1e-9);
    }
}

#[test]
fn an_adjusted_curve_keeps_its_radius_and_its_larger_arc() {
    let curve = Curve::new(100.0, 270.0_f64.to_radians()).unwrap();
    let traverse = Traverse::new(
        point(0.0, 0.0),
        vec![
            line("90", 100.0),
            line("0", 100.3),
            Course::Curve {
                curve,
                turn: Turn::Left,
                chord_direction: direction("225"),
            },
        ],
        point(0.0, 0.0),
    )
    .unwrap();
    let entered = traverse.courses().to_vec();
    let adjusted = traverse.adjusted(AdjustmentRule::Compass).unwrap();
    assert_eq!(traverse.courses(), entered);
    assert!(adjusted.misclosure().length() < 1e-9);
    let Course::Curve { curve, .. } = adjusted.courses()[2] else {
        panic!("the curve became another course");
    };
    assert_eq!(curve.radius(), 100.0);
    assert_near(curve.central_angle_radians().to_degrees(), 270.0, 0.5);
    let three_quarters_of_a_circle = 0.75 * std::f64::consts::PI * 100.0 * 100.0;
    assert_near(
        adjusted.area().unwrap(),
        three_quarters_of_a_circle + 2.0 * 5000.0,
        50.0,
    );
}

#[test]
fn curves_match_the_textbook() {
    let curve = Curve::from_elements(CurveElements {
        radius: Some(length("650.000")),
        central_angle_radians: Some(angle("10°00'00\"")),
        ..CurveElements::default()
    })
    .unwrap();
    // problem 24.9
    assert_near(curve.arc_length(), 113.446, 0.0005);
    assert_near(curve.tangent_length().unwrap(), 56.868, 0.0005);
    assert_near(curve.chord_length(), 113.302, 0.0005);
    assert_near(curve.middle_ordinate(), 2.473, 0.0005);
    assert_near(curve.external_distance().unwrap(), 2.483, 0.0005);

    // problem 24.7
    let curve = Curve::from_elements(CurveElements {
        degree_of_curve: Some(DegreeOfCurve::HundredUnitArc(angle("3°30'"))),
        central_angle_radians: Some(angle("15°30'")),
        ..CurveElements::default()
    })
    .unwrap();
    assert_near(curve.radius(), 1637.02, 0.005);
    assert_near(curve.arc_length(), 442.86, 0.005);
    assert_near(curve.tangent_length().unwrap(), 222.79, 0.005);
    assert_near(curve.chord_length(), 441.51, 0.005);

    // problem 24.8
    let curve = Curve::from_elements(CurveElements {
        degree_of_curve: Some(DegreeOfCurve::HundredUnitChord(angle("3°00'"))),
        central_angle_radians: Some(angle("15°30'")),
        ..CurveElements::default()
    })
    .unwrap();
    assert_near(curve.radius(), 1910.08, 0.005);
}

#[test]
fn any_two_elements_give_the_same_curve() {
    let expected = Curve::new(650.0, 40.0_f64.to_radians()).unwrap();
    let written = |value: f64| {
        Some(WrittenValue {
            value,
            last_digit: 1e-9,
        })
    };
    let all = CurveElements {
        radius: written(expected.radius()),
        degree_of_curve: None,
        central_angle_radians: written(expected.central_angle_radians()),
        arc_length: written(expected.arc_length()),
        chord_length: written(expected.chord_length()),
        tangent_length: written(expected.tangent_length().unwrap()),
    };
    let only = |first: usize, second: usize| {
        let mut elements = all;
        for (index, element) in [
            &mut elements.radius,
            &mut elements.central_angle_radians,
            &mut elements.arc_length,
            &mut elements.chord_length,
            &mut elements.tangent_length,
        ]
        .into_iter()
        .enumerate()
        {
            if index != first && index != second {
                *element = None;
            }
        }
        elements
    };
    for first in 0..5 {
        for second in first + 1..5 {
            let curve = Curve::from_elements(only(first, second)).unwrap();
            assert_near(curve.radius(), 650.0, 1e-6);
            assert_near(curve.central_angle_radians().to_degrees(), 40.0, 1e-7);
        }
        assert_eq!(
            Curve::from_elements(only(first, first)),
            Err(Error::TooFewCurveElements { given: 1 })
        );
    }
}

#[test]
fn an_arc_and_a_chord_give_a_curve_over_half_a_circle() {
    let expected = Curve::new(100.0, 250.0_f64.to_radians()).unwrap();
    let curve = Curve::from_elements(CurveElements {
        arc_length: Some(length("436.3323")),
        chord_length: Some(length("163.8304")),
        ..CurveElements::default()
    })
    .unwrap();
    assert_near(curve.radius(), expected.radius(), 1e-3);
    assert_near(curve.central_angle_radians().to_degrees(), 250.0, 1e-3);
    assert_eq!(curve.tangent_length(), None);
}

#[test]
fn a_curve_element_that_contradicts_the_others_raises_with_both_numbers() {
    // BLM module 4 study guide
    let copied_wrong = Curve::from_elements(CurveElements {
        radius: Some(length("275.0")),
        central_angle_radians: Some(angle("48°09'07\"")),
        arc_length: Some(length("235.91")),
        ..CurveElements::default()
    });
    let Err(Error::ContradictoryCurveElement {
        element,
        written,
        computed,
    }) = copied_wrong
    else {
        panic!("{copied_wrong:?}");
    };
    assert_eq!(element, "arc");
    assert_eq!(written, 235.91);
    assert_near(computed, 231.11, 0.005);
}

#[test]
fn an_arc_within_the_rounding_of_a_whole_second_is_no_contradiction() {
    // half a second moves this arc by 0.024
    let curve = Curve::from_elements(CurveElements {
        radius: Some(length("10000.00")),
        central_angle_radians: Some(angle("5°00'00\"")),
        arc_length: Some(length("872.69")),
        ..CurveElements::default()
    });
    assert!(curve.is_ok(), "{curve:?}");
}

#[test]
fn impossible_curves_raise() {
    for elements in [
        CurveElements {
            radius: Some(length("10")),
            chord_length: Some(length("21")),
            ..CurveElements::default()
        },
        CurveElements {
            arc_length: Some(length("10")),
            chord_length: Some(length("10")),
            ..CurveElements::default()
        },
        CurveElements {
            radius: Some(length("10")),
            arc_length: Some(length("63")),
            ..CurveElements::default()
        },
        CurveElements {
            radius: Some(length("10")),
            central_angle_radians: Some(angle("200")),
            tangent_length: Some(length("10")),
            ..CurveElements::default()
        },
    ] {
        let curve = Curve::from_elements(elements);
        assert!(
            matches!(curve, Err(Error::ImpossibleCurve { .. })),
            "{curve:?}"
        );
    }
}

#[test]
fn a_tangent_curve_cannot_come_first() {
    let curve = Curve::new(10.0, 1.0).unwrap();
    let turn = Turn::Left;
    let traverse = Traverse::new(
        point(0.0, 0.0),
        vec![Course::TangentCurve { curve, turn }],
        point(0.0, 0.0),
    );
    assert!(matches!(traverse, Err(Error::Course { course: 1, .. })));
}

#[test]
fn an_inverse_gives_the_direction_and_distance() {
    let (direction, distance) = inverse(point(100.0, 100.0), point(97.0, 104.0)).unwrap();
    assert_near(distance, 5.0, 1e-12);
    assert_near(degrees(direction), 360.0 - 36.869898, 1e-6);
    assert_eq!(
        inverse(point(1.0, 1.0), point(1.0, 1.0)),
        Err(Error::SamePoint)
    );
}

const ESRI_SAMPLE: &str = "DT QB
DU DMS
SP 454868.9 298986.09
EP 454868.9 298986.09
DD N90-0-0E 105
AD 45-0-0 100
TC C 45 D 100-0-0 L
NC C 45 D 100-0-0 C N45-0-0E R
";

#[test]
fn the_esri_sample_file_parses_without_its_angle_course() {
    let Err(Error::TraverseFile { line, .. }) = EsriTraverseFile::parse(ESRI_SAMPLE) else {
        panic!("the AD line parsed");
    };
    assert_eq!(line, 6);

    let file = EsriTraverseFile::parse(&ESRI_SAMPLE.replace("AD 45-0-0 100\n", "")).unwrap();
    assert_eq!(file.start, point(454868.9, 298986.09));
    assert_eq!(file.end, Some(file.start));
    let [
        Course::Line {
            distance: 105.0, ..
        },
        Course::TangentCurve {
            turn: Turn::Left, ..
        },
        Course::Curve {
            curve,
            turn: Turn::Right,
            chord_direction,
        },
    ] = file.courses[..]
    else {
        panic!("{:?}", file.courses);
    };
    assert_near(curve.radius(), 29.372, 0.0005);
    assert_near(curve.arc_length(), 51.263, 0.0005);
    assert_near(degrees(chord_direction), 45.0, 1e-9);
}

#[test]
fn a_nontangent_curve_starts_from_its_chord_tangent_or_radial_direction() {
    let chord_direction = |line: &str| {
        let text = format!("DT NA\nDU DD\nSP 0 0\n{line}\n");
        let file = EsriTraverseFile::parse(&text).unwrap();
        let Course::Curve {
            chord_direction, ..
        } = file.courses[0]
        else {
            panic!("{:?}", file.courses);
        };
        degrees(chord_direction)
    };
    // leaving due north, a right curve has its centre due east and a left one due west
    assert_near(chord_direction("NC R 10 D 90 T 0 R"), 45.0, 1e-9);
    assert_near(chord_direction("NC R 10 D 90 R 90 R"), 45.0, 1e-9);
    assert_near(chord_direction("NC R 10 D 90 T 0 L"), 315.0, 1e-9);
    assert_near(chord_direction("NC R 10 D 90 R 270 L"), 315.0, 1e-9);
}

#[test]
fn a_traverse_file_reads_back_as_written_in_every_direction_notation() {
    let courses = [
        "DD 211.5 105.25",
        "TC R 45 D 100.25 L",
        "NC R 45.5 D 100.25 C 45.125 R",
    ]
    .join("\n");
    let original =
        EsriTraverseFile::parse(&format!("DT NA\nDU DD\nSP 10.5 -20\nEP 1 2\n{courses}\n"))
            .unwrap();
    let original_points = Traverse::new(original.start, original.courses.clone(), original.start)
        .unwrap()
        .points()
        .to_vec();
    for direction_type in ["QB", "NA", "SA", "P"] {
        for direction_units in ["DD", "DMS", "R", "G"] {
            let header = format!("DT {direction_type}\nDU {direction_units}\nSP 0 0\n");
            let notation = EsriTraverseFile::parse(&header).unwrap();
            let written = EsriTraverseFile {
                direction_type: notation.direction_type,
                direction_units: notation.direction_units,
                ..original.clone()
            }
            .to_text();
            let read = EsriTraverseFile::parse(&written).unwrap();
            assert_eq!(read.direction_type, notation.direction_type);
            assert_eq!(read.direction_units, notation.direction_units);
            assert_eq!(read.end, original.end);
            let traverse = Traverse::new(read.start, read.courses, read.start).unwrap();
            for (point, expected) in traverse.points().iter().zip(&original_points) {
                assert_near(point.easting, expected.easting, 1e-6);
                assert_near(point.northing, expected.northing, 1e-6);
            }
        }
    }
}

#[test]
fn a_traverse_file_with_a_fault_raises_with_its_line() {
    for (faulty, expected_line) in [
        ("DD N45-0-0E\n", 4),
        ("DD 45-0-0 100\n", 4),
        ("DD N45.5E 100\n", 4),
        ("\nTC R 10 R 20 L\n", 5),
        ("TC R 10 D 20-0-0 X\n", 4),
        ("XX 1 2\n", 4),
        ("SP 1 2\n", 4),
        ("EP 1 two\n", 4),
    ] {
        let read = EsriTraverseFile::parse(&format!("DT QB\nDU DMS\nSP 0 0\n{faulty}"));
        assert!(
            matches!(&read, Err(Error::TraverseFile { line, .. }) if *line == expected_line),
            "{faulty:?}: {read:?}"
        );
    }
    assert_eq!(
        EsriTraverseFile::parse("DU DMS\nSP 0 0\nDD N45-0-0E 1\n"),
        Err(Error::MissingTraverseFileLine { code: "DT" })
    );
}

#[test]
fn length_units_have_their_defined_lengths() {
    for (text, metres) in [
        ("metre", 1.0),
        ("foot", 0.3048),
        ("us-survey-foot", 0.304800609601),
        ("chain", 20.116840234),
        ("rod", 5.029210058),
        ("vara=0.8466667", 0.8466667),
    ] {
        let unit: LengthUnit = text.parse().unwrap();
        assert_near(unit.metres(), metres, 1e-9);
    }
    assert!("vara".parse::<LengthUnit>().is_err());
    assert!("vara=0".parse::<LengthUnit>().is_err());
    assert!("feet".parse::<LengthUnit>().is_err());
    // ten square chains are one acre
    assert_near(LengthUnit::UsSurveyChain.acres(10.0), 1.0, 1e-12);
    assert_near(LengthUnit::Metre.acres(4046.8564224), 1.0, 1e-12);
}
