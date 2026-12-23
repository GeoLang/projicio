use std::path::PathBuf;

use projicio_survey::{
    AdjustedCoordinate, AdjustedObservation, AdjustedStation, CentringErrors, Datum, DistanceError,
    Error, GlobalTestResult, InstrumentErrors, LengthUnit, ObservationCheck, StarNetAdjustment,
    StarNetDimensions, StarNetFile, StarNetProject, angle_text,
};

#[derive(clap::Args)]
pub struct AdjustArguments {
    #[arg(
        help = "STAR*NET data file, with C, E, A, D, B, M, BM, L, DB, DN, DE, TB, T, TE and SS lines"
    )]
    pub file: PathBuf,
    #[arg(
        long,
        help = "Length unit of the project: metre, foot, us-survey-foot, chain, rod or vara=<metres>. Results and --*-error lengths are in it, and .UNITS changes the lines after it"
    )]
    unit: LengthUnit,
    #[arg(
        long,
        value_parser = dimensions,
        help = "2 or 3: whether heights are adjusted, and whether lines start in the 2D or 3D form. .2D and .3D change the form of the lines after them"
    )]
    dimensions: StarNetDimensions,
    #[arg(
        long,
        help = "Adjust a network with no fixed stations, leaving its centre, orientation and scale as the approximate coordinates have them"
    )]
    free: bool,
    #[arg(long, help = "Print JSON")]
    pub json: bool,
    #[arg(long, value_parser = error_size, help = "Default standard error of an angle, in seconds")]
    angle_error: Option<f64>,
    #[arg(long, value_parser = error_size, help = "Default standard error of a direction, in seconds")]
    direction_error: Option<f64>,
    #[arg(long, value_parser = error_size, help = "Default standard error of a bearing or azimuth, in seconds")]
    azimuth_error: Option<f64>,
    #[arg(long, value_parser = error_size, help = "Default standard error of a zenith angle, in seconds")]
    zenith_error: Option<f64>,
    #[arg(long, value_parser = error_size, help = "Default standard error of a distance")]
    distance_error: Option<f64>,
    #[arg(long, value_parser = error_size, requires = "distance_error", default_value_t = 0.0, help = "Parts per million of the distance, added to --distance-error as the root of the sum of squares")]
    distance_ppm: f64,
    #[arg(long, value_parser = error_size, help = "Default standard error of levelling, per root mile when the unit is a foot and per root kilometre otherwise")]
    levelling_error: Option<f64>,
    #[arg(long, value_parser = error_size, default_value_t = 0.0, help = "Centring error of the instrument, for lines that take a default standard error")]
    instrument_centring: f64,
    #[arg(long, value_parser = error_size, default_value_t = 0.0, help = "Centring error of the target, for lines that take a default standard error")]
    target_centring: f64,
}

fn dimensions(text: &str) -> Result<StarNetDimensions, String> {
    match text {
        "2" => Ok(StarNetDimensions::Two),
        "3" => Ok(StarNetDimensions::Three),
        _ => Err("the dimensions are 2 or 3".to_string()),
    }
}

fn error_size(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|size| size.is_finite() && *size >= 0.0)
        .ok_or_else(|| "an error is zero or more".to_string())
}

const SECOND_RADIANS: f64 = std::f64::consts::PI / 648_000.0;

impl AdjustArguments {
    pub fn adjusted(&self, text: &str) -> Result<StarNetAdjustment, Error> {
        let radians = |seconds: Option<f64>| seconds.map(|seconds| seconds * SECOND_RADIANS);
        let project = StarNetProject {
            unit: self.unit,
            dimensions: self.dimensions,
            instrument: InstrumentErrors {
                angle_radians: radians(self.angle_error),
                direction_radians: radians(self.direction_error),
                azimuth_radians: radians(self.azimuth_error),
                zenith_radians: radians(self.zenith_error),
                distance: self.distance_error.map(|constant| DistanceError {
                    constant,
                    parts_per_million: self.distance_ppm,
                }),
                levelling_per_root_section: self.levelling_error,
                centring: CentringErrors {
                    instrument: self.instrument_centring,
                    target: self.target_centring,
                },
            },
        };
        let datum = if self.free {
            Datum::InnerConstraints
        } else {
            Datum::FromStations
        };
        StarNetFile::parse(text, project)?.adjusted(datum)
    }
}

fn station_line(station: &AdjustedStation) -> String {
    let coordinates: Vec<AdjustedCoordinate> = station
        .position
        .map(|position| [position.easting, position.northing])
        .into_iter()
        .flatten()
        .chain(station.height)
        .collect();
    let values: Vec<String> = coordinates
        .iter()
        .map(|coordinate| format!("{:.4}", coordinate.value))
        .collect();
    let errors: Vec<String> = coordinates
        .iter()
        .map(|coordinate| match coordinate.standard_error {
            Some(0.0) => "fixed".to_string(),
            Some(error) => format!("{error:.4}"),
            None => "not adjusted".to_string(),
        })
        .collect();
    let mut line = format!(
        "station {} {}, standard errors {}",
        station.name,
        values.join(" "),
        errors.join(" ")
    );
    let ellipses = station
        .position
        .and_then(|position| position.ellipse.zip(position.confidence_ellipse));
    if let Some((ellipse, confidence)) = ellipses {
        line.push_str(&format!(
            ", ellipse {:.4} by {:.4} at {:.1}°, 95% {:.4} by {:.4}",
            ellipse.semi_major,
            ellipse.semi_minor,
            ellipse.major_azimuth.azimuth_radians().to_degrees(),
            confidence.semi_major,
            confidence.semi_minor
        ));
    }
    line
}

fn observation_line(adjustment: &StarNetAdjustment, observation: &AdjustedObservation) -> String {
    let described = adjustment.described(observation.quantity);
    let place = described
        .line
        .map_or(String::new(), |line| format!("line {line} "));
    let (observed, unit, error_unit) = if described.is_angular {
        (angle_text(observation.observed), "\"", SECOND_RADIANS)
    } else {
        (format!("{:.4}", observation.observed), "", 1.0)
    };
    let error_text = |error: f64| {
        let decimals = if described.is_angular { 2 } else { 4 };
        format!("{:.decimals$}{unit}", error / error_unit)
    };
    let weight = observation.standard_error.map_or(String::new(), |error| {
        format!(", standard error {}", error_text(error))
    });
    let redundancy = observation
        .redundancy
        .filter(|_| observation.check != ObservationCheck::Unchecked)
        .map_or(String::new(), |redundancy| {
            format!(", redundancy {redundancy:.3}")
        });
    let check = match observation.check {
        ObservationCheck::Fixed => "fixed".to_string(),
        ObservationCheck::Unweighted => "not weighted".to_string(),
        ObservationCheck::Unchecked => "unchecked".to_string(),
        ObservationCheck::Accepted {
            standardized_residual,
        } => format!("standardized {standardized_residual:.2}"),
        ObservationCheck::Suspect {
            standardized_residual,
        } => format!("standardized {standardized_residual:.2} SUSPECT"),
    };
    format!(
        "{place}{} {observed}, residual {}{weight}{redundancy}, {check}",
        described.text,
        error_text(observation.residual)
    )
}

pub fn text_report(adjustment: &StarNetAdjustment) -> String {
    let network = &adjustment.network;
    let mut lines = vec![format!(
        "degrees of freedom {}, iterations {}",
        network.degrees_of_freedom, network.iterations
    )];
    if network.inner_constraints > 0 {
        lines.push(format!(
            "free adjustment with {} inner constraints",
            network.inner_constraints
        ));
    }
    lines.push(match network.global_test {
        None => "sigma zero none, no measurement is redundant".to_string(),
        Some(test) => format!(
            "sigma zero {:.4}, {} the 95% interval {:.3} to {:.3}",
            test.sigma_zero,
            match test.result() {
                GlobalTestResult::Passed => "inside",
                GlobalTestResult::AboveUpperBound => "above",
                GlobalTestResult::BelowLowerBound => "below",
            },
            test.lower_bound,
            test.upper_bound
        ),
    });
    lines.push(if network.error_scale == 1.0 {
        "coordinate errors are from the standard errors given".to_string()
    } else {
        format!(
            "coordinate errors are scaled by sigma zero, {:.4}",
            network.error_scale
        )
    });
    lines.extend(network.stations.iter().map(station_line));
    lines.extend(adjustment.sideshots.iter().map(|sideshot| {
        let height = sideshot
            .height
            .map_or(String::new(), |height| format!(" {height:.4}"));
        format!(
            "sideshot {} {:.4} {:.4}{height}",
            sideshot.name, sideshot.point.easting, sideshot.point.northing
        )
    }));
    lines.extend(
        network
            .observations
            .iter()
            .map(|observation| observation_line(adjustment, observation)),
    );
    let most_suspect = network
        .observations
        .iter()
        .filter_map(|observation| match observation.check {
            ObservationCheck::Suspect {
                standardized_residual,
            } => Some((observation, standardized_residual)),
            _ => None,
        })
        .max_by(|(_, first), (_, second)| first.total_cmp(second));
    if let Some((observation, _)) = most_suspect {
        lines.push(format!(
            "most suspect: {}",
            observation_line(adjustment, observation)
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        arguments: AdjustArguments,
    }

    fn adjusted(text: &str, options: &str) -> Result<StarNetAdjustment, Error> {
        let words = ["adjust", "network.dat"]
            .into_iter()
            .chain(options.split_whitespace());
        TestCli::parse_from(words).arguments.adjusted(text)
    }

    // Ghilani 2010 example 16.1, as in GNU Gama 2.31's Ghilani16_1_Traverse
    const TRAVERSE: &str = "C Q 800 1000 ! !
C R 1000 1000 ! !
C S 1186.5 1223 ! !
C T 1186.5 1400 ! !
C U 1100 1173.2
D R-U 200 0.05
D U-S 100 0.08
A R-Q-U 240-00-00
A U-R-S 150-00-00
A S-U-T 240-01-00
";

    #[test]
    fn an_adjustment_report_has_the_test_stations_and_measurements() {
        let adjustment =
            adjusted(TRAVERSE, "--unit metre --dimensions 2 --angle-error 30").unwrap();
        let report = text_report(&adjustment);
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(
            lines[1],
            "sigma zero 1.8187, above the 95% interval 0.268 to 1.765"
        );
        assert!(
            lines[7].starts_with(
                "station U 1173.0886 1099.9872, standard errors 0.0419 0.0526, ellipse 0.0657 by 0.0145 at 37.9°"
            ),
            "{report}"
        );
        assert!(
            lines[8].starts_with("line 6 distance R-U 200.0000, residual -0.1072"),
            "{report}"
        );
        assert!(
            lines[10].starts_with("line 8 angle R-Q-U 240°00'00\", residual -48.67\""),
            "{report}"
        );
        assert_eq!(lines.len(), 13, "{report}");
    }

    #[test]
    fn a_blunder_is_named_last() {
        let blunder = TRAVERSE.replace("D R-U 200 0.05", "D R-U 201 0.01");
        let options = "--unit metre --dimensions 2 --angle-error 5";
        let report = text_report(&adjusted(&blunder, options).unwrap());
        let last = report.lines().last().unwrap();
        assert!(
            last.starts_with("most suspect: line 6 distance R-U"),
            "{report}"
        );
    }

    #[test]
    fn a_missing_default_error_raises_with_its_line() {
        let error = adjusted(TRAVERSE, "--unit metre --dimensions 2").unwrap_err();
        assert!(error.to_string().starts_with("line 8: an angle"), "{error}");
    }
}
