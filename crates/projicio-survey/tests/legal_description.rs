use projicio_survey::{
    AdjustmentRule, AngleNotation, ClauseReading, Course, Curve, DescriptionClause, Direction,
    Error, LengthUnit, Point, Traverse, Turn, WrittenCourse, read_legal_description,
    write_legal_description,
};

const DEED_WITH_A_CURVE: &str = include_str!("data/blm_deed_with_a_curve.txt");
const SECOND_DEED: &str = include_str!("data/blm_second_deed.txt");
const STRIP: &str = include_str!("data/blm_strip_description.txt");
const FOOT: LengthUnit = LengthUnit::UsSurveyFoot;

fn direction(text: &str) -> Direction {
    Direction::parse_quadrant_bearing(text, AngleNotation::AsWritten).unwrap()
}

fn line(bearing: &str, distance: f64) -> Course {
    Course::Line {
        direction: direction(bearing),
        distance,
    }
}

fn read(text: &str) -> Vec<DescriptionClause> {
    let clauses = read_legal_description(text, FOOT).unwrap();
    let kept: String = clauses.iter().map(|clause| clause.text.as_str()).collect();
    assert_eq!(kept, text);
    clauses
}

fn courses(clauses: &[DescriptionClause]) -> Vec<Course> {
    clauses
        .iter()
        .filter_map(|clause| match &clause.reading {
            ClauseReading::Course(written) => Some(written.course().unwrap()),
            _ => None,
        })
        .collect()
}

fn reason(clause: &str) -> String {
    let clauses = read(&format!("Beginning at a pipe; {clause}"));
    let [_, clause] = &clauses[..] else {
        panic!("{clauses:?}");
    };
    let ClauseReading::Unread { reason } = &clause.reading else {
        panic!("{clause:?} was read");
    };
    reason.clone()
}

fn blm_courses() -> Vec<Course> {
    let central_angle = 42.0 + 57.0 / 60.0;
    vec![
        line("S 0°16'00\" W", 450.78),
        line("S 89°54'41\" W", 1325.26),
        line("N 0°12'00\" E", 823.02),
        line("S 78°48'00\" E", 462.00),
        Course::TangentCurve {
            curve: Curve::new(419.43, f64::to_radians(central_angle)).unwrap(),
            turn: Turn::Right,
        },
        line("S 35°51'00\" E", 327.16),
        line("N 70°20'02\" E", 447.26),
    ]
}

#[test]
fn the_blm_deed_reads_with_its_monument_and_document_calls() {
    let clauses = read(DEED_WITH_A_CURVE);
    assert_eq!(courses(&clauses), blm_courses());
    let others: Vec<&ClauseReading> = clauses
        .iter()
        .map(|clause| &clause.reading)
        .filter(|reading| !matches!(reading, ClauseReading::Course(_)))
        .collect();
    assert_eq!(
        others,
        [
            &ClauseReading::Introduction,
            &ClauseReading::TieCourse,
            &ClauseReading::ListHeading,
            &ClauseReading::Remark,
        ]
    );
    assert!(clauses[1].text.contains("867.90 feet"));
}

#[test]
fn the_other_blm_descriptions_read() {
    let expected = [
        line("S 25°43' W", 1900.0),
        line("S 57°30' W", 3000.0),
        line("S 32°30' E", 830.0),
        line("N 57°30' E", 4000.0),
        line("N 25°43' E", 1650.0),
        line("N 34°17' W", 550.0),
        line("S 85°38' W", 871.6),
    ];
    let clauses = read(SECOND_DEED);
    assert_eq!(courses(&clauses), expected);
    assert_eq!(clauses[0].reading, ClauseReading::Introduction);
    assert_eq!(clauses.last().unwrap().reading, ClauseReading::Remark);

    let expected = [line("N 40°56' W", 1468.0), line("N 65°06' W", 395.0)];
    assert_eq!(courses(&read(STRIP)), expected);
}

#[test]
fn a_written_description_reads_back_as_the_same_courses() {
    let text = write_legal_description(&blm_courses(), FOOT).unwrap();
    assert!(
        text.contains("THENCE South 00°16'00\" West, a distance of 450.78 feet;"),
        "{text}"
    );
    assert!(text.contains("an arc distance of 314.41 feet"), "{text}");
    assert!(text.contains("containing 17.64 acres"), "{text}");
    assert!(text.contains("within one part in 1,143,525."), "{text}");
    let clauses = read(&text);
    assert_eq!(courses(&clauses), blm_courses());
    assert_eq!(clauses.last().unwrap().reading, ClauseReading::Remark);
}

#[test]
fn a_written_description_states_the_closure_of_its_rounded_courses() {
    let start = Point {
        easting: 0.0,
        northing: 0.0,
    };
    let adjusted = Traverse::new(start, blm_courses(), start)
        .unwrap()
        .adjusted(AdjustmentRule::Compass)
        .unwrap();
    assert!(adjusted.misclosure().length() < 1e-9);
    let text = write_legal_description(adjusted.courses(), FOOT).unwrap();
    let written = Traverse::new(start, courses(&read(&text)), start).unwrap();
    assert!(written.misclosure().length() > 1e-4);
    let ratio: String = text
        .split_once("one part in ")
        .unwrap()
        .1
        .chars()
        .take_while(|character| character.is_ascii_digit() || *character == ',')
        .filter(char::is_ascii_digit)
        .collect();
    let ratio: f64 = ratio.parse().unwrap();
    assert!((ratio - written.closure_ratio().unwrap()).abs() <= 0.5);
    // the adjusted curve is not tangent to the course before it
    assert!(text.contains("the chord of which bears South"), "{text}");
}

#[test]
fn an_open_description_states_its_gap() {
    let text = write_legal_description(&blm_courses()[..3], FOOT).unwrap();
    assert!(text.contains("These courses do not close."), "{text}");
    assert!(!text.contains("to the POINT OF BEGINNING"), "{text}");
    assert_eq!(courses(&read(&text)), blm_courses()[..3]);
}

#[test]
fn courses_read_in_the_wordings_deeds_use() {
    for (clause, expected) in [
        (
            "thence North 45 degrees 30 minutes 15 seconds West, 1,325.26 feet to a pipe",
            line("N 45°30'15\" W", 1325.26),
        ),
        (
            "thence N45-30-15W 100.5' to a pipe",
            line("N 45°30'15\" W", 100.5),
        ),
        ("thence due east 200 ft", line("N 90° E", 200.0)),
        (
            "thence South along the west line of Lot 4, 200.00 feet, more or less",
            line("S 0° W", 200.0),
        ),
        (
            "thence N 10° E along the 66 foot wide road, a distance of 50 U.S. survey feet",
            line("N 10° E", 50.0),
        ),
        (
            "thence N 10° E, 50 feet to the beginning of a curve concave westerly having a radius of 20 feet",
            line("N 10° E", 50.0),
        ),
    ] {
        assert_eq!(courses(&read(clause)), [expected], "{clause}");
    }
}

#[test]
fn a_curve_takes_its_turn_and_radius_from_the_clause_before_it() {
    let clauses = read(
        "Thence N 10° E, 100.00 feet to the beginning of a curve to the left having a radius of 50.00 feet; \
         thence along said curve through a central angle of 90°00'00\", an arc distance of 78.54 feet",
    );
    let [_, Course::TangentCurve { curve, turn }] = courses(&clauses)[..] else {
        panic!("{clauses:?}");
    };
    assert_eq!((curve.radius(), turn), (50.0, Turn::Left));

    let clauses = read(
        "Thence along a 50.00 foot radius curve to the right, the chord of which bears S 45° E, 70.71 feet, \
         an arc length of 78.54 feet along the right-of-way",
    );
    let [
        Course::Curve {
            curve,
            turn,
            chord_direction,
        },
    ] = courses(&clauses)[..]
    else {
        panic!("{clauses:?}");
    };
    assert_eq!((curve.radius(), turn), (50.0, Turn::Right));
    assert_eq!(chord_direction, direction("S 45° E"));
}

const CURVE_TO_THE_LEFT: &str =
    "Thence along a curve to the left with a radius of 50.00 feet and an arc of 20.00 feet; ";

#[test]
fn a_new_curve_takes_no_turn_or_radius_from_the_curve_before_it() {
    let no_turn = "the curve turns neither to the left nor to the right";
    let no_radius = "a curve needs two of its elements, 1 given";
    for (clause, expected) in [
        (
            "thence along a curve with a radius of 60 feet and an arc of 30 feet",
            no_turn,
        ),
        (
            "thence along a 60 foot radius curve, an arc distance of 30 feet",
            no_turn,
        ),
        (
            "thence along a curve to the right, an arc distance of 30 feet",
            no_radius,
        ),
        (
            "thence leaving said curve along a curve to the right, an arc distance of 30 feet",
            no_radius,
        ),
        (
            "thence along the curve of Mill Road to the right, an arc distance of 30 feet",
            no_radius,
        ),
        (
            "thence along a curve to the right, the chord of which bears N 45° E, 30 feet",
            no_radius,
        ),
        (
            "thence N 10° E, 100 feet to the beginning of a curve; thence along said curve with a radius of 60 feet and an arc of 30 feet",
            no_turn,
        ),
        (
            "thence along a curve with a radius of 60 feet and an arc of 30 feet; thence along said curve, an arc distance of 10 feet",
            no_turn,
        ),
    ] {
        let clauses = read(&format!("{CURVE_TO_THE_LEFT}{clause}"));
        let ClauseReading::Unread { reason } = &clauses.last().unwrap().reading else {
            panic!("{clause:?} was read");
        };
        assert!(reason.starts_with(expected), "{clause:?}: {reason}");
    }
}

#[test]
fn a_curve_continues_in_the_next_clause() {
    for clause in [
        "thence continuing along said curve, an arc distance of 30.00 feet",
        "thence along the arc of said curve 30.00 feet",
        "thence continuing along the curve, an arc distance of 30.00 feet",
        "thence continuing along the arc, 30.00 feet",
        "thence along the same curve, an arc distance of 30.00 feet to the beginning of a curve to be described",
    ] {
        let clauses = read(&format!("{CURVE_TO_THE_LEFT}{clause}"));
        let [_, Course::TangentCurve { curve, turn }] = courses(&clauses)[..] else {
            panic!("{clauses:?}");
        };
        assert_eq!((curve.radius(), turn), (50.0, Turn::Left), "{clause}");
        assert!((curve.arc_length() - 30.0).abs() < 1e-9, "{clause}");
    }
}

#[test]
fn a_curve_announced_by_a_line_has_the_turn_and_radius_given_there() {
    let clauses = read(
        "Thence N 10° E, 100.00 feet to the beginning of a curve to the left having a radius of 50.00 feet; \
         thence along a curve, an arc distance of 30.00 feet",
    );
    let [_, Course::TangentCurve { curve, turn }] = courses(&clauses)[..] else {
        panic!("{clauses:?}");
    };
    assert_eq!((curve.radius(), turn), (50.0, Turn::Left));
}

#[test]
fn courses_separated_by_semicolons_read_without_a_thence_each() {
    let clauses = read("Thence N 10° E, 100 feet; S 20° E, 200 feet; and N 5° W 30 feet.");
    assert_eq!(
        courses(&clauses),
        [
            line("N 10° E", 100.0),
            line("S 20° E", 200.0),
            line("N 5° W", 30.0)
        ]
    );
}

#[test]
fn a_clause_that_does_not_parse_keeps_its_text_and_a_reason() {
    for (clause, expected) in [
        ("thence along the river to a pipe", "it has no direction"),
        ("thence northerly 100 feet to a pipe", "it has no direction"),
        ("thence N 45° E to a pipe", "it has no distance"),
        (
            "thence N 45° E to a point 50 feet from a pipe",
            "it has no distance",
        ),
        (
            "thence N 45° E along the 66 foot wide road",
            "it has no distance",
        ),
        (
            "thence N 91° E, 100 feet",
            "\"N 91° E\": a bearing is at most 90 degrees",
        ),
        (
            "thence N 45° E 100 feet, then S 5° E 20 feet",
            "it has 2 directions",
        ),
        (
            "thence N 45° E, 100 feet, a distance of 200 feet",
            "it has 2 distances",
        ),
        (
            "thence N 45° E, 100 feet to a pipe, then 50 feet to a stone",
            "it has 2 distances",
        ),
        (
            "thence N 45° E, 10 1/2 feet",
            "\"10 1/2 feet\" has a fraction, and distances are read as decimals",
        ),
        (
            "thence N 45° E, 10 feet 6 inches",
            "\"10 feet 6 inches\" has two units",
        ),
        (
            "thence N 45° E, 10 chains",
            "\"10 chains\" is not in the unit of the deed",
        ),
        (
            "thence N 45° E 100 feet to and along a curve with an arc of 20 feet",
            "it has a line and a curve",
        ),
        (
            "thence along a curve to the left with a radius of 50 feet",
            "a curve needs two of its elements, 1 given",
        ),
        (
            "thence along a curve with a radius of 50 feet and an arc of 20 feet",
            "the curve turns neither to the left nor to the right",
        ),
        (
            "thence along a non-tangent curve to the left with a radius of 50 feet and an arc of 20 feet",
            "a curve that is not tangent needs the direction of its chord",
        ),
        (
            "thence along a curve to the left, a radial line to which bears N 5° E, with a radius of 50 feet and an arc of 20 feet",
            "it is a curve, and its direction is not a chord's",
        ),
        (
            "thence along a curve to the left with a radius of 275.0 feet, a central angle of 48°09'07\" and an arc of 235.91 feet",
            "the arc is 235.91 and the other elements give 231.1",
        ),
    ] {
        let reason = reason(clause);
        assert!(reason.starts_with(expected), "{clause:?}: {reason}");
    }
    assert_eq!(
        read_legal_description("Lot 4, Block 2", FOOT),
        Err(Error::NoThence)
    );
}

#[test]
fn a_list_with_a_missing_course_is_marked() {
    let clauses = read(
        "Thence the following three courses: 1. N 5° E, 10 feet to lot 2. South of a road, 2. S 5° E, 10 feet",
    );
    let expected = ClauseReading::Unread {
        reason: "3 courses are announced and 2 are numbered".to_string(),
    };
    assert_eq!(clauses[0].reading, expected);
    assert_eq!(
        courses(&clauses),
        [line("N 5° E", 10.0), line("S 5° E", 10.0)]
    );
}

#[test]
fn a_course_in_a_later_paragraph_is_not_taken_for_a_remark() {
    let clauses = read("Thence N 10° E, 100 feet.\n\nThen S 20° E, 200 feet.\n");
    assert_eq!(courses(&clauses), [line("N 10° E", 100.0)]);
    assert!(matches!(clauses[1].reading, ClauseReading::Unread { .. }));
}

#[test]
fn a_curve_keeps_the_elements_the_text_gives() {
    let clauses = read(DEED_WITH_A_CURVE);
    let elements = clauses
        .iter()
        .find_map(|clause| match &clause.reading {
            ClauseReading::Course(WrittenCourse::TangentCurve { elements, .. }) => Some(elements),
            _ => None,
        })
        .unwrap();
    let arc = elements.arc_length.unwrap();
    assert_eq!((arc.value, arc.to_text().as_str()), (314.42, "314.42"));
}
