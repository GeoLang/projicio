use projicio_survey::{
    CoordinateConstraint, Datum, DistanceError, Error, InstrumentErrors, LengthUnit, Measurement,
    MeasurementSurface, Point, StarNetAdjustment, StarNetDimensions, StarNetFile, StarNetProject,
    Weight, inverse,
};

const ARC_SECOND: f64 = std::f64::consts::PI / 648_000.0;

const INSTRUMENT: InstrumentErrors = InstrumentErrors {
    angle_radians: Some(4.0 * ARC_SECOND),
    direction_radians: Some(3.0 * ARC_SECOND),
    azimuth_radians: Some(2.0 * ARC_SECOND),
    zenith_radians: Some(10.0 * ARC_SECOND),
    distance: Some(DistanceError {
        constant: 0.003,
        parts_per_million: 4.0,
    }),
    levelling_per_root_section: Some(0.008),
    centring: projicio_survey::CentringErrors {
        instrument: 0.0,
        target: 0.0,
    },
};

const PLANE: StarNetProject = StarNetProject {
    unit: LengthUnit::Metre,
    dimensions: StarNetDimensions::Two,
    instrument: INSTRUMENT,
};
const SPACE: StarNetProject = StarNetProject {
    dimensions: StarNetDimensions::Three,
    ..PLANE
};

fn parse(text: &str, project: StarNetProject) -> StarNetFile {
    StarNetFile::parse(text, project).unwrap()
}

fn assert_near(value: f64, expected: f64, tolerance: f64) {
    assert!(
        (value - expected).abs() <= tolerance,
        "{value} is not within {tolerance} of {expected}"
    );
}

fn standard_error(file: &StarNetFile, observation: usize) -> f64 {
    match file.network.observations[observation].weight {
        Weight::StandardError(error) => error,
        other => panic!("{other:?}"),
    }
}

fn degrees(measurement: &Measurement) -> f64 {
    measurement.observed().to_degrees()
}

fn dms(degrees: f64, minutes: f64, seconds: f64) -> f64 {
    degrees + minutes / 60.0 + seconds / 3600.0
}

// STAR*NET summary, https://helpdesk.microsurvey.com/article/1120/35, traverse data types
const TRAVERSES: &str = "TB   N45-30-40W                  # Backsight to fixed bearing
T    1   123-40-28   537.52
T    2   217-11-37   719.56
T    3   113-52-15   397.66
T    4   260-19-24   996.23
TE   5                           # End traverse at 5
#
TB   1                           # Backsight to 1
T    2   120-11-12   473.25
T    6  -101-32-30   625.76
T    7   198-13-09   533.66
T    8   172-07-27   753.22
T    9   -84-32-20   661.01
TE   5   -73-02-46     4         # End, turn angle to 4
";

#[test]
fn the_star_net_sample_traverse_has_four_measured_courses() {
    let file = parse(TRAVERSES, PLANE);
    let described: Vec<(String, usize)> = file
        .network
        .observations
        .iter()
        .zip(&file.observation_lines)
        .map(|(observation, line)| {
            (
                file.network.measurement_text(&observation.measurement),
                *line,
            )
        })
        .collect();
    let expected = [
        ("azimuth 1-2", 2),
        ("distance 1-2", 2),
        ("angle 2-1-3", 3),
        ("distance 2-3", 3),
        ("angle 3-2-4", 4),
        ("distance 3-4", 4),
        ("angle 4-3-5", 5),
        ("distance 4-5", 5),
        ("angle 2-1-6", 9),
        ("distance 2-6", 9),
        ("angle 6-2-7", 10),
        ("distance 6-7", 10),
        ("angle 7-6-8", 11),
        ("distance 7-8", 11),
        ("angle 8-7-9", 12),
        ("distance 8-9", 12),
        ("angle 9-8-5", 13),
        ("distance 9-5", 13),
        ("angle 5-9-4", 14),
    ]
    .map(|(text, line)| (text.to_string(), line));
    assert_eq!(described, expected);

    let observations = &file.network.observations;
    // the backsight bearing 314-29-20 and the angle 123-40-28 make the first azimuth
    let first_azimuth = dms(314.0, 29.0, 20.0) + dms(123.0, 40.0, 28.0) - 360.0;
    assert_near(degrees(&observations[0].measurement), first_azimuth, 1e-10);
    let lengths: Vec<f64> = [1, 3, 5, 7]
        .map(|index: usize| observations[index].measurement.observed())
        .to_vec();
    assert_eq!(lengths, [537.52, 719.56, 397.66, 996.23]);
    // a negative angle is turned to the left
    let left_turn = 360.0 - dms(101.0, 32.0, 30.0);
    assert_near(degrees(&observations[10].measurement), left_turn, 1e-10);
}

#[test]
fn a_traverse_that_closes_on_a_bearing_has_the_azimuth_back() {
    let text = "TB 1\nT 2 90-00-00 100\nTE 3 125-13-26 N45-10-36E 5\n";
    let file = parse(text, PLANE);
    let closing = &file.network.observations[2];
    assert_eq!(
        file.network.measurement_text(&closing.measurement),
        "azimuth 3-2"
    );
    let expected = dms(45.0, 10.0, 36.0) - dms(125.0, 13.0, 26.0) + 360.0;
    assert_near(degrees(&closing.measurement), expected, 1e-10);
    assert_near(standard_error(&file, 2), 5.0 * ARC_SECOND, 1e-18);
}

#[test]
fn an_unread_line_raises_with_its_number() {
    let raised = |text: &str, project: StarNetProject| match StarNetFile::parse(text, project) {
        Err(Error::StarNetFile { line, reason }) => (line, reason),
        other => panic!("{other:?}"),
    };
    let without_angle_error = StarNetProject {
        instrument: InstrumentErrors::default(),
        ..PLANE
    };
    for (text, project, line, part) in [
        ("\n# comment\nG1 1-2 1 2 3", PLANE, 3, "G1 is not"),
        (
            "D 1-2 5\nA 1-2-3 90-00-00",
            without_angle_error,
            1,
            "no default",
        ),
        ("D 1-2-3 5", PLANE, 1, "not 2 station names"),
        ("D 1-2 5 0", PLANE, 1, "not a standard error"),
        ("D 1-2 -5", PLANE, 1, "the distance is -5"),
        ("M 1-2-3 90-00-00 100 5", PLANE, 1, "1 standard errors"),
        ("A 1-2-3 90-61-00", PLANE, 1, "minutes must be below 60"),
        ("A 1-2-3 370", PLANE, 1, "more than a full turn"),
        ("C 1 5 5\nC 1 5 6", PLANE, 2, "a second C line"),
        ("C 1 5 5 & &", PLANE, 1, "no default standard error"),
        ("TB 1\nT 2 90 100", PLANE, 1, "no TE line"),
        ("TB 1\nTE 2", PLANE, 2, "no T line"),
        ("T 2 90 100", PLANE, 1, "outside a traverse"),
        ("DN 2 90", PLANE, 1, "outside a direction set"),
        ("DB 1\nDN 2 0", PLANE, 1, "no DE line"),
        ("DB 1\nD 1-2 5", PLANE, 2, "inside a direction set"),
        ("L 1-2 0.5 100", PLANE, 1, "the project is 2D"),
        ("D 1-2 5", SPACE, 1, "no zenith angle"),
        ("M 1-2-3 90 100 90 5 ! 5", SPACE, 1, "both be fixed"),
        (".UNITS FURLONGS", PLANE, 1, "FURLONGS"),
        (".MAPMODE ON", PLANE, 1, ".MAPMODE is not"),
        ("D 1-2 5\nSS 1-3-2 90 5", PLANE, 2, "also a network station"),
    ] {
        let (raised_line, reason) = raised(text, project);
        assert!(
            raised_line == line && reason.contains(part),
            "{text:?}: line {raised_line}, {reason}"
        );
    }
}

#[test]
fn weight_codes_and_default_errors_are_read() {
    let text = "C 1 10 20 !! 'corner
C 2 30 40 0.01 *
C 3 50 60
M 1-2-3 90-00-00 1000 & 0.02
M 1-2-3 90-00-00 1000 *!
B 1-2 45.3030 7
B 1-2 N55.01234E
";
    let file = parse(text, PLANE);
    let constraints: Vec<_> = file
        .network
        .stations
        .iter()
        .map(|station| {
            let position = station.position.unwrap();
            assert!(position.northing.value < position.easting.value);
            (position.northing.constraint, position.easting.constraint)
        })
        .collect();
    let weighted = CoordinateConstraint::Weighted {
        standard_error: 0.01,
    };
    let (fixed, free) = (CoordinateConstraint::Fixed, CoordinateConstraint::Free);
    assert_eq!(
        constraints,
        [(fixed, fixed), (weighted, free), (free, free)]
    );
    assert_near(standard_error(&file, 0), 4.0 * ARC_SECOND, 1e-18);
    assert_near(standard_error(&file, 1), 0.02, 1e-15);
    assert_eq!(file.network.observations[2].weight, Weight::Unweighted);
    assert_eq!(file.network.observations[3].weight, Weight::Fixed);
    assert_near(standard_error(&file, 4), 7.0 * ARC_SECOND, 1e-18);
    let packed = [dms(45.0, 30.0, 30.0), dms(55.0, 1.0, 23.4)];
    for (observation, expected) in file.network.observations[4..].iter().zip(packed) {
        assert_near(degrees(&observation.measurement), expected, 1e-10);
    }
    // the root of 3 mm squared and 4 ppm of 1000 m squared
    let distance = parse("D 1-2 1000", PLANE);
    assert_near(standard_error(&distance, 0), 0.005, 1e-15);
}

#[test]
fn units_and_orders_change_the_lines_after_them() {
    let text = "D 1-2 100 0.1
.UNITS FeetUS
D 1-2 100 0.1
.units gons
A 1-2-3 100.5 2
.UNITS CSECONDS
A 1-2-3 100.5 2
.UNITS
A 1-2-3 90-27-00 2
.ORDER EN FROMATTO
A 1-2-3 90-00-00
C 1 10 20
";
    let file = parse(text, PLANE);
    let observations = &file.network.observations;
    let foot = 1200.0 / 3937.0;
    assert_near(observations[1].measurement.observed(), 100.0 * foot, 1e-12);
    assert_near(standard_error(&file, 1), 0.1 * foot, 1e-15);
    for angle in &observations[2..5] {
        assert_near(degrees(&angle.measurement), 90.45, 1e-10);
    }
    let gon = std::f64::consts::PI / 200.0;
    assert_near(standard_error(&file, 2), 0.002 * gon, 1e-18);
    assert_near(standard_error(&file, 3), 0.0002 * gon, 1e-18);
    assert_near(standard_error(&file, 4), 2.0 * ARC_SECOND, 1e-18);
    let text = file.network.measurement_text(&observations[5].measurement);
    assert_eq!(text, "angle 2-1-3");
    let position = file.network.stations[0].position.unwrap();
    assert_eq!(
        (position.easting.value, position.northing.value),
        (10.0, 20.0)
    );
}

#[test]
fn level_lines_are_weighted_as_the_star_net_manual_computes() {
    // STAR*NET V10 manual, inline option .LWEIGHT
    let text = ".LWEIGHT 0.038
L BM75-125 15.920 31200
.LWEIGHT 0.012 Turns
L 130-126 24.065 46
.LWEIGHT
L 127-128 9.234 5280
L 127-128 9.234 5280 0.14
";
    let project = StarNetProject {
        unit: LengthUnit::UsSurveyFoot,
        ..SPACE
    };
    let file = parse(text, project);
    assert_near(standard_error(&file, 0), 0.0924, 5e-5);
    assert_near(standard_error(&file, 1), 0.0814, 5e-5);
    assert_near(standard_error(&file, 2), 0.008, 1e-12);
    assert_near(standard_error(&file, 3), 0.14, 1e-15);
    let metric = parse("L 1-2 0.5 4000", SPACE);
    assert_near(standard_error(&metric, 0), 0.016, 1e-12);
}

fn adjusted(text: &str, project: StarNetProject) -> StarNetAdjustment {
    parse(text, project)
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap()
}

#[test]
fn a_level_file_is_adjusted_from_its_benchmark() {
    // Mikhail 1976 example 7.4, as in GNU Gama 2.31's mikhail-7.4
    let text = "E A 800 !
L A-B 25.42 18100
L B-C 10.34 9400
L C-A -35.20 14200
L B-D -15.54 17600
L D-E 21.32 13500
L E-C 4.82 9900
L E-A -31.02 13800
L C-D -26.11 14000
.2D
C A 11.0 12.0
C B 0.2 11.8
";
    let adjustment = adjusted(text, SPACE);
    let heights = [800.0, 825.2206, 835.5354, 809.5339, 830.8460];
    for (station, expected) in adjustment.network.stations.iter().zip(heights) {
        assert_near(station.height.unwrap().value, expected, 6e-5);
    }
    // coordinates for a plot have no measurement
    let drawn = adjustment.network.stations[1].position.unwrap();
    assert_eq!(drawn.easting.standard_error, None);
    assert_eq!(drawn.easting.value, 11.8);
}

fn point(easting: f64, northing: f64) -> Point {
    Point { easting, northing }
}

#[test]
fn a_direction_set_is_the_angles_between_its_directions() {
    // directions from P to four corners of a square, read from an arbitrary zero
    let corners = [
        ("A", point(0.0, 0.0)),
        ("B", point(0.0, 100.0)),
        ("C", point(100.0, 100.0)),
        ("D", point(100.0, 0.0)),
    ];
    let station = point(30.0, 45.0);
    let mut text = String::new();
    for (name, corner) in corners {
        text.push_str(&format!(
            "C {name} {} {} ! !\n",
            corner.northing, corner.easting
        ));
    }
    text.push_str("C P 44.5 31\nDB P 'square\n");
    for (name, corner) in corners {
        let (direction, _) = inverse(station, corner).unwrap();
        let reading = direction.turned_right(1.0).azimuth_radians().to_degrees();
        let minutes = (reading * 60.0) % 60.0;
        text.push_str(&format!(
            "DN {name} {}-{}-{:.9}\n",
            reading.trunc(),
            minutes.trunc(),
            (minutes * 60.0) % 60.0
        ));
    }
    text.push_str("DE\n");
    let adjustment = adjusted(&text, PLANE);
    assert_eq!(adjustment.network.degrees_of_freedom, 1);
    let position = adjustment.network.stations[4].position.unwrap();
    assert_near(position.easting.value, 30.0, 1e-8);
    assert_near(position.northing.value, 45.0, 1e-8);
}

#[test]
fn a_sideshot_is_computed_from_the_adjusted_stations() {
    let text = "C 1 100 100 !!
C 2 200 100 !!
C 3 101 199
M 1-2-3 90-00-00 100
SS 3-1-4 90-00-00 10
SS 1-2-5 -90-00-00 10
";
    let adjustment = adjusted(text, PLANE);
    let station = adjustment.network.stations[2].position.unwrap();
    assert_near(station.easting.value, 200.0, 1e-9);
    assert_near(station.northing.value, 100.0, 1e-9);
    // at 3 the backsight is west, so 90 degrees to the right of it is north
    let [first, second] = &adjustment.sideshots[..] else {
        panic!("{:?}", adjustment.sideshots);
    };
    assert_near(first.point.easting, 200.0, 1e-9);
    assert_near(first.point.northing, 110.0, 1e-9);
    assert_near(second.point.easting, 90.0, 1e-9);
    assert_near(second.point.northing, 100.0, 1e-9);
}

#[test]
fn a_slope_distance_and_zenith_angle_are_reduced() {
    let text = "C 1 0 0 50 !!!
C 2 100 0 50 !!!
C 3 0 95 80
M 1-2-3 90-00-00 100 70-00-00 5.0 0.01 20 1.6/1.5
SS 1-2-4 90-00-00 100 290-00-00 1.6/1.5
";
    let adjustment = adjusted(text, SPACE);
    let sine = 70.0_f64.to_radians().sin();
    let cosine = 70.0_f64.to_radians().cos();
    let station = &adjustment.network.stations[2];
    // the curvature of the earth is under 1 mm over 100 m
    assert_near(station.position.unwrap().easting.value, 100.0 * sine, 1e-3);
    assert_near(station.height.unwrap().value, 50.1 + 100.0 * cosine, 1e-3);
    let zenith_error = 100.0 * 20.0 * ARC_SECOND;
    assert_near(
        station.height.unwrap().standard_error.unwrap(),
        (0.01 * cosine).hypot(zenith_error * sine),
        1e-9,
    );
    assert_near(
        station.position.unwrap().easting.standard_error.unwrap(),
        (0.01 * sine).hypot(zenith_error * cosine),
        1e-6,
    );
    // 290 degrees is 70 in the inverted position
    let sideshot = &adjustment.sideshots[0];
    assert_near(
        sideshot.height.unwrap(),
        station.height.unwrap().value,
        1e-9,
    );

    // a 2D project takes 3D lines and leaves out their heights
    let text = text.replace("C 1", ".3D\nC 1");
    let plane = adjusted(&text, PLANE);
    let flat = &plane.network.stations[2];
    assert_eq!(flat.height, None);
    assert_near(
        flat.position.unwrap().easting.value,
        station.position.unwrap().easting.value,
        1e-9,
    );
}

#[test]
fn a_measured_station_without_coordinates_is_named() {
    let error = parse(TRAVERSES, PLANE)
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap_err();
    assert_eq!(
        error,
        Error::NoApproximateCoordinates {
            station: "1".to_string()
        }
    );
}
