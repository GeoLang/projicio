use projicio_survey::{
    AdjustedNetwork, AdjustedPosition, CentringErrors, CoordinateConstraint, Datum, DatumPart,
    Direction, Error, GlobalTestResult, Measurement, MeasurementSurface, Network, Observation,
    ObservationCheck, ObservedQuantity, Station, StationCoordinate, StationPosition, Weight,
    chi_squared_quantile, parse_angle,
};

const FIXED: CoordinateConstraint = CoordinateConstraint::Fixed;
const FREE: CoordinateConstraint = CoordinateConstraint::Free;
const ARC_SECOND: f64 = std::f64::consts::PI / 648_000.0;
const CENTESIMAL_SECOND: f64 = std::f64::consts::PI / 2_000_000.0;

struct Builder {
    network: Network,
}

impl Builder {
    fn new() -> Self {
        Self {
            network: Network {
                metres_per_unit: 1.0,
                stations: Vec::new(),
                direction_set_stations: Vec::new(),
                observations: Vec::new(),
            },
        }
    }

    fn point(&mut self, name: &str, easting: f64, northing: f64, constraint: CoordinateConstraint) {
        let coordinate = |value| StationCoordinate { value, constraint };
        self.network.stations.push(Station {
            name: name.to_string(),
            position: Some(StationPosition {
                easting: coordinate(easting),
                northing: coordinate(northing),
            }),
            height: None,
        });
    }

    fn benchmark(&mut self, name: &str, value: f64, constraint: CoordinateConstraint) {
        self.network.stations.push(Station {
            name: name.to_string(),
            position: None,
            height: Some(StationCoordinate { value, constraint }),
        });
    }

    fn index(&self, name: &str) -> usize {
        self.network.station_index(name).unwrap()
    }

    fn observe(&mut self, measurement: Measurement, weight: Weight) {
        self.network.observations.push(Observation {
            measurement,
            weight,
            centring: CentringErrors::default(),
        });
    }

    fn distance(&mut self, from: &str, to: &str, length: f64, millimetres: f64) {
        let measurement = Measurement::Distance {
            from: self.index(from),
            to: self.index(to),
            length,
        };
        self.observe(measurement, Weight::StandardError(millimetres / 1000.0));
    }

    fn angle(&mut self, at: &str, backsight: &str, foresight: &str, text: &str, seconds: f64) {
        let measurement = Measurement::Angle {
            at: self.index(at),
            backsight: self.index(backsight),
            foresight: self.index(foresight),
            clockwise_radians: degrees_minutes_seconds(text),
        };
        self.observe(measurement, Weight::StandardError(seconds * ARC_SECOND));
    }

    fn azimuth(&mut self, from: &str, to: &str, text: &str, weight: Weight) {
        let measurement = Measurement::Azimuth {
            from: self.index(from),
            to: self.index(to),
            azimuth: Direction::from_azimuth_radians(degrees_minutes_seconds(text)),
        };
        self.observe(measurement, weight);
    }

    fn rise(&mut self, from: &str, to: &str, rise: f64, standard_error: f64) {
        let measurement = Measurement::HeightDifference {
            from: self.index(from),
            to: self.index(to),
            rise,
        };
        self.observe(measurement, Weight::StandardError(standard_error));
    }

    fn directions(&mut self, at: &str, readings: &[(&str, f64)], centesimal_seconds: f64) {
        let set = self.network.direction_set_stations.len();
        let station = self.index(at);
        self.network.direction_set_stations.push(station);
        for (to, gons) in readings {
            let measurement = Measurement::Direction {
                set,
                to: self.index(to),
                reading_radians: (gons * 0.9).to_radians(),
            };
            self.observe(
                measurement,
                Weight::StandardError(centesimal_seconds * CENTESIMAL_SECOND),
            );
        }
    }
}

fn degrees_minutes_seconds(text: &str) -> f64 {
    parse_angle(text, projicio_survey::AngleNotation::DegreesMinutesSeconds)
        .unwrap()
        .value
}

fn assert_near(value: f64, expected: f64, tolerance: f64) {
    assert!(
        (value - expected).abs() <= tolerance,
        "{value} is not within {tolerance} of {expected}"
    );
}

fn position(adjusted: &AdjustedNetwork, name: &str) -> AdjustedPosition {
    adjusted
        .stations
        .iter()
        .find(|station| station.name == name)
        .unwrap()
        .position
        .unwrap()
}

fn assert_position(adjusted: &AdjustedNetwork, name: &str, easting: f64, northing: f64) {
    let position = position(adjusted, name);
    assert_near(position.easting.value, easting, 6e-5);
    assert_near(position.northing.value, northing, 6e-5);
}

// gama 2.31, tests/gama-local/input/mikhail-7.4, from Mikhail 1976 example 7.4
const LEVEL_LINES: [(&str, &str, f64, f64); 8] = [
    ("A", "B", 25.42, 18.1),
    ("B", "C", 10.34, 9.4),
    ("C", "A", -35.20, 14.2),
    ("B", "D", -15.54, 17.6),
    ("D", "E", 21.32, 13.5),
    ("E", "C", 4.82, 9.9),
    ("E", "A", -31.02, 13.8),
    ("C", "D", -26.11, 14.0),
];
const LEVEL_HEIGHTS: [(&str, f64); 4] = [
    ("B", 825.2206),
    ("C", 835.5354),
    ("D", 809.5339),
    ("E", 830.8460),
];

fn level_net(constraint_of_a: CoordinateConstraint) -> Network {
    let mut builder = Builder::new();
    builder.benchmark("A", 800.0, constraint_of_a);
    for (name, _) in LEVEL_HEIGHTS {
        builder.benchmark(name, 0.0, FREE);
    }
    for (from, to, rise, kilometres) in LEVEL_LINES {
        // gama gives a height difference 10 mm per root kilometre
        builder.rise(from, to, rise, 0.01 * f64::sqrt(kilometres));
    }
    builder.network
}

#[test]
fn a_level_net_has_the_heights_gama_gives_mikhails_example_7_4() {
    let adjusted = level_net(FIXED)
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    for (station, (name, expected)) in adjusted.stations[1..].iter().zip(LEVEL_HEIGHTS) {
        assert_eq!(station.name, name);
        assert_near(station.height.unwrap().value, expected, 6e-5);
    }
    assert_eq!(adjusted.degrees_of_freedom, 4);
    let test = adjusted.global_test.unwrap();
    assert_near(test.sigma_zero, 6.358, 5e-4);
    assert_near(test.lower_bound, 0.348, 5e-4);
    assert_near(test.upper_bound, 1.669, 5e-4);
    // the variances of B and E, in square millimetres
    for (station, expected) in [(1, 3.2585452e4), (4, 2.9265941e4)] {
        let error = adjusted.stations[station]
            .height
            .unwrap()
            .standard_error
            .unwrap();
        assert_near((error * 1000.0).powi(2), expected, 0.01);
    }
}

fn traverse() -> Builder {
    // gama 2.31, tests/gama-local/input/krumm/2D/Ghilani16_1_Traverse, from Ghilani 2010 example 16.1
    let mut builder = Builder::new();
    builder.point("Q", 1000.0, 800.0, FIXED);
    builder.point("R", 1000.0, 1000.0, FIXED);
    builder.point("S", 1223.0, 1186.5, FIXED);
    builder.point("T", 1400.0, 1186.5, FIXED);
    builder.point("U", 1173.2, 1100.0, FREE);
    builder.distance("R", "U", 200.0, 50.0);
    builder.distance("U", "S", 100.0, 80.0);
    builder.angle("R", "Q", "U", "240-0-0", 30.0);
    builder.angle("U", "R", "S", "150-0-0", 30.0);
    builder.angle("S", "U", "T", "240-1-0", 30.0);
    builder
}

#[test]
fn a_traverse_fails_the_global_test_as_ghilanis_example_16_1_does() {
    let adjusted = traverse()
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    assert_position(&adjusted, "U", 1173.0886, 1099.9872);
    assert_eq!(adjusted.degrees_of_freedom, 3);
    let test = adjusted.global_test.unwrap();
    assert_near(test.sigma_zero, 1.8187, 5e-5);
    assert_near(test.lower_bound, 0.268, 5e-4);
    assert_near(test.upper_bound, 1.765, 5e-4);
    assert_eq!(test.result(), GlobalTestResult::AboveUpperBound);
    assert_eq!(adjusted.error_scale, test.sigma_zero);

    let station = position(&adjusted, "U");
    assert_near(station.easting.standard_error.unwrap(), 0.0419, 5e-5);
    assert_near(station.northing.standard_error.unwrap(), 0.0526, 5e-5);
    let ellipse = station.ellipse.unwrap();
    assert_near(ellipse.semi_major, 0.0657, 5e-5);
    assert_near(ellipse.semi_minor, 0.0145, 5e-5);
    let azimuth = ellipse.major_azimuth.azimuth_radians().to_degrees();
    assert_near(azimuth, 37.9, 0.05);
    // the 95% point of F with 2 and 3 degrees of freedom is 9.552
    let confidence = station.confidence_ellipse.unwrap();
    assert_near(
        confidence.semi_major / ellipse.semi_major,
        f64::sqrt(2.0 * 9.552),
        1e-3,
    );

    // gama's standardized residuals and standard deviations are over its own sigma, 1.8187
    let expected_in_gama = [1.593, 0.938, 1.054, 0.533, 0.139];
    for (observation, in_gama) in adjusted.observations.iter().zip(expected_in_gama) {
        let expected = in_gama * test.sigma_zero;
        assert_near(observation.standardized_residual().unwrap(), expected, 2e-3);
    }
    let distance = adjusted.observations[0];
    assert_near(distance.adjusted(), 199.8927796583, 1e-6);
    let adjusted_error = distance.standard_error.unwrap()
        * test.sigma_zero
        * f64::sqrt(1.0 - distance.redundancy.unwrap());
    assert_near(adjusted_error, 0.0611296, 1e-6);
}

const QUADRILATERAL_ORIENTATION: &str = "0-6-24.5";

fn quadrilateral(constraint_of_q: CoordinateConstraint) -> Builder {
    // gama 2.31, tests/gama-local/input/krumm/2D/Ghilani16_2_DistanceAngleAzimuth_fix, from Ghilani 2010 example 16.2
    let mut builder = Builder::new();
    builder.point("Q", 1000.0, 1000.0, constraint_of_q);
    builder.point("R", 1003.06, 2640.01, FREE);
    builder.point("S", 2323.07, 2638.47, FREE);
    builder.point("T", 2661.75, 1096.07, FREE);
    for (from, to, length, millimetres) in [
        ("Q", "R", 1640.016, 26.0),
        ("R", "S", 1320.001, 24.0),
        ("S", "T", 1579.123, 25.0),
        ("T", "Q", 1664.524, 26.0),
        ("Q", "S", 2105.962, 29.0),
        ("R", "T", 2266.035, 30.0),
    ] {
        builder.distance(from, to, length, millimetres);
    }
    for (at, backsight, foresight, text, seconds) in [
        ("Q", "R", "S", "38-48-50.7", 4.0),
        ("Q", "S", "T", "47-46-12.4", 4.0),
        ("Q", "T", "R", "273-24-56.5", 4.4),
        ("R", "Q", "S", "269-57-33.4", 4.7),
        ("S", "R", "T", "257-32-56.8", 4.7),
        ("T", "S", "Q", "279-04-31.2", 4.5),
        ("R", "S", "T", "42-52-51.0", 4.3),
        ("R", "S", "Q", "90-02-26.7", 4.5),
        ("S", "Q", "R", "51-08-45.0", 4.3),
        ("S", "T", "Q", "51-18-16.2", 4.0),
        ("T", "R", "S", "34-40-05.7", 4.0),
    ] {
        builder.angle(at, backsight, foresight, text, seconds);
    }
    builder
}

fn oriented_quadrilateral(azimuth_weight: Weight) -> Builder {
    let mut builder = quadrilateral(FIXED);
    builder.azimuth("Q", "R", QUADRILATERAL_ORIENTATION, azimuth_weight);
    builder
}

const NEARLY_FIXED: Weight = Weight::StandardError(0.001 * ARC_SECOND);

fn assert_is_ghilanis_example_16_2(adjusted: &AdjustedNetwork) {
    assert_position(adjusted, "R", 1003.0572, 2640.0051);
    assert_position(adjusted, "S", 2323.0626, 2638.4742);
    assert_position(adjusted, "T", 2661.7386, 1096.0867);
    assert_eq!(adjusted.degrees_of_freedom, 12);
    let test = adjusted.global_test.unwrap();
    assert_near(test.sigma_zero, 0.3526, 5e-5);
    assert_near(test.lower_bound, 0.606, 5e-4);
    assert_near(test.upper_bound, 1.395, 5e-4);
    assert_eq!(test.result(), GlobalTestResult::BelowLowerBound);
    assert_eq!(adjusted.error_scale, 1.0);
}

#[test]
fn a_network_has_the_coordinates_gama_gives_ghilanis_example_16_2() {
    let adjusted = oriented_quadrilateral(NEARLY_FIXED)
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    assert_is_ghilanis_example_16_2(&adjusted);
    assert_eq!(adjusted.observations[17].check, ObservationCheck::Unchecked);
    // the 95% point of chi-squared with 2 degrees of freedom is 5.9915
    let station = position(&adjusted, "S");
    let ratio =
        station.confidence_ellipse.unwrap().semi_major / station.ellipse.unwrap().semi_major;
    assert_near(ratio, f64::sqrt(5.9915), 1e-4);
}

#[test]
fn a_fixed_azimuth_is_met_exactly() {
    let adjusted = oriented_quadrilateral(Weight::Fixed)
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    assert_is_ghilanis_example_16_2(&adjusted);
    let azimuth = adjusted.observations[17];
    assert_eq!(azimuth.check, ObservationCheck::Fixed);
    assert!(azimuth.residual.abs() < 1e-14, "{}", azimuth.residual);
}

#[test]
fn a_distance_half_a_metre_too_long_is_the_most_suspect() {
    let clean = oriented_quadrilateral(NEARLY_FIXED)
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    for wrong in 0..6 {
        let mut network = oriented_quadrilateral(NEARLY_FIXED).network;
        let Measurement::Distance { length, .. } = &mut network.observations[wrong].measurement
        else {
            panic!("the first six observations are distances");
        };
        *length += 0.5;
        let adjusted = network
            .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
            .unwrap();
        let most_suspect = adjusted
            .observations
            .iter()
            .max_by(|first, second| {
                first
                    .standardized_residual()
                    .partial_cmp(&second.standardized_residual())
                    .unwrap()
            })
            .unwrap();
        assert_eq!(most_suspect.quantity, ObservedQuantity::Observation(wrong));
        assert!(matches!(
            most_suspect.check,
            ObservationCheck::Suspect { .. }
        ));
        // the residual takes the redundancy number's share of an error, and the other measurements the rest
        let without_error = clean.observations[wrong];
        let share = -0.5 * without_error.redundancy.unwrap();
        assert_near(most_suspect.residual - without_error.residual, share, 2e-3);
    }
}

#[test]
fn an_unweighted_blunder_leaves_the_coordinates_alone() {
    let mut builder = oriented_quadrilateral(NEARLY_FIXED);
    let without = builder
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    let measurement = Measurement::Distance {
        from: 0,
        to: 1,
        length: 1650.0,
    };
    builder.observe(measurement, Weight::Unweighted);
    let with = builder
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    assert_eq!(with.stations, without.stations);
    assert_eq!(with.degrees_of_freedom, 12);
    let blunder = with.observations[18];
    assert_eq!(blunder.check, ObservationCheck::Unweighted);
    assert_near(blunder.residual, 1640.0079 - 1650.0, 1e-4);
}

fn missing_datum(network: &Network) -> (Vec<DatumPart>, Vec<String>) {
    match network.adjusted(Datum::FromStations, &MeasurementSurface::Grid) {
        Err(Error::IncompleteDatum { missing, stations }) => (missing, stations),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_network_with_no_fixed_station_or_azimuth_needs_a_free_adjustment() {
    let network = quadrilateral(FREE).network;
    let (missing, stations) = missing_datum(&network);
    assert_eq!(missing, [DatumPart::Position, DatumPart::Orientation]);
    assert_eq!(stations, ["Q", "R", "S", "T"]);
    let message = network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap_err();
    assert!(
        message
            .to_string()
            .contains("position and orientation of Q, R, S, T"),
        "{message}"
    );

    let free = network
        .adjusted(Datum::InnerConstraints, &MeasurementSurface::Grid)
        .unwrap();
    let fixed = oriented_quadrilateral(Weight::Fixed)
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    // the datum moves the coordinates and never the residuals
    assert_eq!(free.inner_constraints, 3);
    assert_eq!(free.degrees_of_freedom, fixed.degrees_of_freedom);
    for (free, fixed) in free.observations.iter().zip(&fixed.observations) {
        assert_near(free.residual, fixed.residual, 1e-9);
        assert_near(free.redundancy.unwrap(), fixed.redundancy.unwrap(), 1e-9);
    }
    // inner constraints leave the centre where the approximate coordinates have it
    let shift: f64 = free
        .stations
        .iter()
        .zip(&network.stations)
        .map(|(adjusted, station)| {
            adjusted.position.unwrap().easting.value - station.position.unwrap().easting.value
        })
        .sum();
    assert_near(shift, 0.0, 1e-9);
}

#[test]
fn a_free_distance_network_has_the_coordinates_gama_gives_hoepkes_example() {
    // gama 2.31, tests/gama-local/input/krumm/2D/Hoepke_Distance_free
    let mut builder = Builder::new();
    let stations = [
        (
            "1006",
            3578284.289,
            5708758.641,
            3578284.29198,
            5708758.62749,
        ),
        (
            "1011",
            3577052.332,
            5708103.204,
            3577052.32874,
            5708103.20696,
        ),
        (
            "1059",
            3576852.894,
            5706633.642,
            3576852.96063,
            5706633.57638,
        ),
        (
            "1087",
            3576213.699,
            5709199.889,
            3576213.66913,
            5709199.93188,
        ),
        ("20", 3579041.416, 5707194.412, 3579041.40422, 5707194.40392),
        ("75", 3575403.277, 5707682.612, 3575403.28533, 5707682.65648),
        ("86", 3575322.061, 5708700.952, 3575322.02026, 5708700.95538),
        ("87", 3576581.778, 5709938.106, 3576581.78570, 5709938.09951),
    ];
    for (name, easting, northing, ..) in stations {
        builder.point(name, easting, northing, FREE);
    }
    for (from, to, length) in [
        ("86", "1006", 2962.832),
        ("86", "87", 1765.657),
        ("86", "1087", 1021.768),
        ("86", "75", 1021.536),
        ("86", "1011", 1830.646),
        ("86", "20", 4012.921),
        ("86", "1059", 2572.516),
        ("1087", "87", 824.863),
        ("1087", "20", 3466.722),
        ("1087", "1059", 2644.789),
        ("1087", "75", 1720.130),
        ("1087", "1006", 2117.134),
        ("1087", "1011", 1380.633),
        ("1006", "75", 3075.373),
        ("1006", "20", 1737.824),
        ("1006", "1059", 2562.134),
        ("1006", "1011", 1395.459),
        ("1006", "87", 2071.154),
        ("1011", "87", 1894.263),
        ("1011", "75", 1701.824),
        ("1011", "1059", 1483.088),
        ("1011", "20", 2186.853),
        ("1059", "20", 2259.167),
        ("1059", "75", 1789.449),
        ("1059", "87", 3315.630),
        ("20", "87", 3684.782),
        ("20", "75", 3670.735),
    ] {
        // gama's file has 1 mm for every distance
        builder.distance(from, to, length, 1.0);
    }
    let adjusted = builder
        .network
        .adjusted(Datum::InnerConstraints, &MeasurementSurface::Grid)
        .unwrap();
    for (name, _, _, easting, northing) in stations {
        assert_position(&adjusted, name, easting, northing);
    }
    assert_eq!(adjusted.degrees_of_freedom, 14);
    assert_near(adjusted.global_test.unwrap().sigma_zero, 4.9543928, 1e-5);
    let point_20 = position(&adjusted, "20").easting.standard_error.unwrap();
    assert_near((point_20 * 1000.0).powi(2), 4.3739012, 1e-4);
}

#[test]
fn direction_sets_have_the_coordinates_gama_gives_bennings_example_8_3() {
    // gama 2.31, tests/gama-local/input/krumm/2D/Benning83_DistanceDirection_fix, sigma a priori 10
    let mut builder = Builder::new();
    builder.point("1", 0.0, 1000.0, FIXED);
    builder.point("2", 1000.0, 1000.0, FIXED);
    builder.point("3", 0.0, 0.0, FREE);
    builder.point("4", 1000.0, 0.0, FREE);
    builder.directions("1", &[("3", 50.001), ("4", 0.0)], 10.0);
    builder.directions("2", &[("3", 49.998), ("4", 0.0)], 10.0);
    builder.directions("3", &[("1", 0.0), ("2", 49.999), ("4", 99.997)], 10.0);
    for (from, to, length) in [
        ("1", "3", 1000.02),
        ("1", "4", 1414.20),
        ("2", "3", 1414.24),
        ("2", "4", 999.98),
        ("3", "4", 1000.00),
    ] {
        builder.distance(from, to, length, 10.0);
    }
    let adjusted = builder
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    assert_position(&adjusted, "3", -0.0100855, -0.0231397);
    assert_position(&adjusted, "4", 999.9904101, 0.0163266);
    assert_eq!(adjusted.degrees_of_freedom, 5);
    let test = adjusted.global_test.unwrap();
    assert_near(test.sigma_zero, 0.45745791, 1e-7);
    assert_eq!(test.result(), GlobalTestResult::Passed);
    let direction = adjusted.observations[0];
    assert_near(
        direction.residual / CENTESIMAL_SECOND,
        (50.0009282427 - 50.001) * 10_000.0,
        1e-4,
    );
    assert_near(
        direction.standardized_residual().unwrap(),
        0.239 * test.sigma_zero,
        5e-4,
    );
}

#[test]
fn each_missing_part_of_the_datum_is_named() {
    // one fixed station and no azimuth leaves the network free to turn
    let (missing, stations) = missing_datum(&quadrilateral(FIXED).network);
    assert_eq!(missing, [DatumPart::Orientation]);
    assert_eq!(stations, ["R", "S", "T"]);

    let mut angles_only = oriented_quadrilateral(NEARLY_FIXED).network;
    angles_only.observations.drain(..6);
    assert_eq!(missing_datum(&angles_only).0, [DatumPart::Scale]);

    let mut azimuth_only = quadrilateral(FREE);
    azimuth_only.azimuth("Q", "R", QUADRILATERAL_ORIENTATION, NEARLY_FIXED);
    assert_eq!(
        missing_datum(&azimuth_only.network).0,
        [DatumPart::Position]
    );

    let (missing, stations) = missing_datum(&level_net(FREE));
    assert_eq!(missing, [DatumPart::Height]);
    assert_eq!(stations, ["A", "B", "C", "D", "E"]);
}

#[test]
fn a_part_of_the_network_with_no_tie_is_named() {
    let mut builder = oriented_quadrilateral(NEARLY_FIXED);
    builder.point("V", 0.0, 0.0, FREE);
    builder.point("W", 100.0, 0.0, FREE);
    builder.distance("V", "W", 100.0, 5.0);
    let (missing, stations) = missing_datum(&builder.network);
    assert_eq!(missing, [DatumPart::Position, DatumPart::Orientation]);
    assert_eq!(stations, ["V", "W"]);

    let mut hinged = oriented_quadrilateral(NEARLY_FIXED);
    hinged.point("V", 0.0, 0.0, FREE);
    hinged.distance("Q", "V", 1414.0, 5.0);
    let (missing, stations) = missing_datum(&hinged.network);
    assert_eq!(missing, [DatumPart::Orientation]);
    assert_eq!(stations, ["V"]);
    for network in [builder.network, hinged.network] {
        let error = network
            .adjusted(Datum::InnerConstraints, &MeasurementSurface::Grid)
            .unwrap_err();
        assert!(
            matches!(error, Error::SeparateFreeNetwork { .. }),
            "{error}"
        );
    }
}

#[test]
fn a_station_with_too_few_measurements_is_named() {
    let mut builder = oriented_quadrilateral(NEARLY_FIXED);
    builder.point("V", 3000.0, 3000.0, FREE);
    builder.distance("S", "V", 768.0, 5.0);
    for datum in [Datum::FromStations, Datum::InnerConstraints] {
        assert_eq!(
            builder.network.adjusted(datum, &MeasurementSurface::Grid),
            Err(Error::Undetermined {
                stations: vec!["V".to_string()]
            })
        );
    }
}

#[test]
fn a_second_fixed_measurement_of_one_quantity_raises() {
    let mut builder = oriented_quadrilateral(Weight::Fixed);
    builder.azimuth("R", "Q", "180-6-30", Weight::Fixed);
    assert_eq!(
        builder
            .network
            .adjusted(Datum::FromStations, &MeasurementSurface::Grid),
        Err(Error::NothingLeftToFix {
            measurement: "azimuth R-Q".to_string()
        })
    );
}

#[test]
fn a_weighted_station_moves_and_is_checked() {
    // two fixed benchmarks 10 m apart, and B is 10 mm low by its weighted height
    let mut builder = Builder::new();
    builder.benchmark("A", 0.0, FIXED);
    let weighted = CoordinateConstraint::Weighted {
        standard_error: 0.003,
    };
    builder.benchmark("B", 9.99, weighted);
    builder.rise("A", "B", 10.0, 0.004);
    let adjusted = builder
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    // the weighted mean, with weights 1/9 and 1/16
    let height = adjusted.stations[1].height.unwrap();
    assert_near(height.value, 9.99 + 0.01 * 9.0 / 25.0, 1e-12);
    assert_eq!(adjusted.degrees_of_freedom, 1);
    let coordinate = adjusted.observations[1];
    assert_eq!(coordinate.quantity, ObservedQuantity::Height(1));
    assert_near(coordinate.residual, 0.0036, 1e-12);
    // the two values differ by 10 mm, and their difference has a standard error of 5 mm
    assert_near(coordinate.standardized_residual().unwrap(), 2.0, 1e-9);
    assert_near(coordinate.redundancy.unwrap(), 9.0 / 25.0, 1e-9);
}

#[test]
fn centring_errors_widen_short_sights() {
    let mut builder = Builder::new();
    builder.point("A", 0.0, 0.0, FIXED);
    builder.point("B", 0.0, 30.0, FIXED);
    builder.point("C", 40.0, 0.0, FREE);
    builder.distance("A", "C", 40.0, 5.0);
    builder.angle("A", "B", "C", "90-0-0", 5.0);
    let centring = CentringErrors {
        instrument: 0.003,
        target: 0.004,
    };
    for observation in &mut builder.network.observations {
        observation.centring = centring;
    }
    let adjusted = builder
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    let error = |index: usize| adjusted.observations[index].standard_error.unwrap();
    assert_near(error(0), f64::sqrt(0.005_f64.powi(2) * 2.0), 1e-15);
    // STAR*NET V10 manual, appendix B.5: d3 / (d1 d2) times I and sqrt(d1^2 + d2^2) / (d1 d2) times T
    let from_centring: f64 = 50.0 / (30.0 * 40.0) * 0.005;
    assert_near(error(1), from_centring.hypot(5.0 * ARC_SECOND), 1e-15);
}

#[test]
fn measurements_without_redundancy_are_unchecked() {
    let mut builder = Builder::new();
    builder.point("A", 0.0, 0.0, FIXED);
    builder.point("B", 10.0, 90.0, FREE);
    builder.distance("A", "B", 100.0, 5.0);
    builder.azimuth("A", "B", "0-0-0", Weight::StandardError(ARC_SECOND));
    let adjusted = builder
        .network
        .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
        .unwrap();
    assert_position(&adjusted, "B", 0.0, 100.0);
    assert_eq!(adjusted.degrees_of_freedom, 0);
    assert_eq!(adjusted.global_test, None);
    for observation in adjusted.observations {
        assert_eq!(observation.check, ObservationCheck::Unchecked);
    }
}

#[test]
fn faulty_input_raises() {
    let raised = |change: fn(&mut Network)| {
        let mut network = traverse().network;
        change(&mut network);
        network
            .adjusted(Datum::FromStations, &MeasurementSurface::Grid)
            .unwrap_err()
            .to_string()
    };
    let no_weight = raised(|network| network.observations[0].weight = Weight::StandardError(0.0));
    assert!(no_weight.contains("distance R-U"), "{no_weight}");
    let no_position = raised(|network| network.stations[4].position = None);
    assert!(no_position.contains("station U"), "{no_position}");
    let twice = raised(|network| network.stations[4].name = "R".to_string());
    assert!(twice.contains("R is in the network twice"), "{twice}");
    let at_one_point = raised(|network| {
        network.stations[4].position = network.stations[1].position.map(|mut position| {
            position.easting.constraint = CoordinateConstraint::Free;
            position
        })
    });
    assert!(at_one_point.contains("same coordinates"), "{at_one_point}");
}

#[test]
fn chi_squared_quantiles_are_those_of_the_nist_table() {
    // NIST/SEMATECH e-Handbook of Statistical Methods, section 1.3.6.7.4
    for (probability, degrees_of_freedom, expected) in [
        (0.975, 1, 5.024),
        (0.025, 1, 0.001),
        (0.975, 3, 9.348),
        (0.025, 3, 0.216),
        (0.975, 12, 23.337),
        (0.025, 12, 4.404),
        (0.95, 2, 5.991),
        (0.975, 100, 129.561),
        (0.025, 100, 74.222),
    ] {
        assert_near(
            chi_squared_quantile(probability, degrees_of_freedom),
            expected,
            6e-4,
        );
    }
}
