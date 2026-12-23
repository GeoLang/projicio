use serde_json::{Map, Value, json};

use super::{Sideshot, StarNetFile};
use crate::{
    AdjustedCoordinate, AdjustedNetwork, Datum, Direction, Error, ErrorEllipse, GlobalTestResult,
    Measurement, MeasurementSurface, ObservationCheck, ObservedQuantity, Point, inverse,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SideshotPoint {
    pub name: String,
    pub point: Point,
    pub height: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StarNetAdjustment {
    pub file: StarNetFile,
    pub network: AdjustedNetwork,
    pub sideshots: Vec<SideshotPoint>,
}

pub struct DescribedObservation {
    pub text: String,
    pub line: Option<usize>,
    pub is_angular: bool,
}

const SECONDS_PER_DEGREE: f64 = 3600.0;

fn ellipse_json(ellipse: &ErrorEllipse) -> Value {
    json!({
        "semiMajor": ellipse.semi_major,
        "semiMinor": ellipse.semi_minor,
        "majorAzimuth": ellipse.major_azimuth.azimuth_radians().to_degrees(),
    })
}

fn point_along(from: Point, direction: Direction, distance: f64) -> Point {
    let (east, north) = direction.azimuth_radians().sin_cos();
    Point {
        easting: from.easting + distance * east,
        northing: from.northing + distance * north,
    }
}

struct SideshotStations {
    at: Point,
    backsight: Point,
    height_at: Option<f64>,
}

// one reduction leaves up to 0.3 mm on a 10 km sideshot
const SIDESHOT_REDUCTIONS: usize = 2;

fn sideshot_point(
    sideshot: &Sideshot,
    stations: &SideshotStations,
    surface: &MeasurementSurface,
    metres_per_unit: f64,
) -> Result<Point, Error> {
    let SideshotStations {
        at,
        backsight,
        height_at,
    } = *stations;
    let (to_backsight, _) = inverse(at, backsight)?;
    let direction = to_backsight.turned_right(sideshot.clockwise_radians);
    let mut point = point_along(at, direction, sideshot.distance);
    let MeasurementSurface::Ground(ground) = surface else {
        return Ok(point);
    };
    let height_there = height_at
        .zip(sideshot.rise)
        .map(|(height, rise)| height + rise);
    let heights_metres =
        [height_at, height_there].map(|height| height.map(|height| height * metres_per_unit));
    let backsight_correction = ground.grid.arc_to_chord_radians(at, backsight)?;
    for _ in 0..SIDESHOT_REDUCTIONS {
        let factor = ground
            .combined_factor(at, point, heights_metres)?
            .ok_or_else(|| Error::NoHeightToReduceWith {
                station: sideshot.name.clone(),
            })?;
        let correction = ground.grid.arc_to_chord_radians(at, point)? - backsight_correction;
        point = point_along(
            at,
            direction.turned_right(correction),
            sideshot.distance * factor,
        );
    }
    Ok(point)
}

fn sideshot_points(
    file: &StarNetFile,
    network: &AdjustedNetwork,
    surface: &MeasurementSurface,
) -> Result<Vec<SideshotPoint>, Error> {
    file.sideshots
        .iter()
        .map(|sideshot| {
            let in_line = |reason: String| Error::StarNetFile {
                line: sideshot.line,
                reason,
            };
            let point_of = |station: usize| {
                let station = &network.stations[station];
                station
                    .position
                    .map(|position| Point {
                        easting: position.easting.value,
                        northing: position.northing.value,
                    })
                    .ok_or_else(|| in_line(format!("station {} has no coordinates", station.name)))
            };
            let height_at = network.stations[sideshot.at]
                .height
                .map(|height| height.value);
            let stations = SideshotStations {
                at: point_of(sideshot.at)?,
                backsight: point_of(sideshot.backsight)?,
                height_at,
            };
            let point = sideshot_point(sideshot, &stations, surface, file.network.metres_per_unit)
                .map_err(|error| in_line(error.to_string()))?;
            Ok(SideshotPoint {
                name: sideshot.name.clone(),
                point,
                height: height_at
                    .zip(sideshot.rise)
                    .map(|(height, rise)| height + rise),
            })
        })
        .collect()
}

impl StarNetFile {
    pub fn adjusted(
        self,
        datum: Datum,
        surface: &MeasurementSurface,
    ) -> Result<StarNetAdjustment, Error> {
        let network = self.network.adjusted(datum, surface)?;
        let sideshots = sideshot_points(&self, &network, surface)?;
        Ok(StarNetAdjustment {
            file: self,
            network,
            sideshots,
        })
    }
}

impl StarNetAdjustment {
    pub fn described(&self, quantity: ObservedQuantity) -> DescribedObservation {
        let coordinate = |kind: &str, station: usize| DescribedObservation {
            text: format!("{kind} {}", self.file.network.stations[station].name),
            line: None,
            is_angular: false,
        };
        match quantity {
            ObservedQuantity::Observation(index) => {
                let measurement: &Measurement = &self.file.network.observations[index].measurement;
                DescribedObservation {
                    text: self.file.network.measurement_text(measurement),
                    line: Some(self.file.observation_lines[index]),
                    is_angular: measurement.is_angular(),
                }
            }
            ObservedQuantity::Easting(station) => coordinate("easting", station),
            ObservedQuantity::Northing(station) => coordinate("northing", station),
            ObservedQuantity::Height(station) => coordinate("height", station),
        }
    }

    pub fn to_json(&self) -> Value {
        let network = &self.network;
        let stations: Vec<Value> = network
            .stations
            .iter()
            .map(|station| {
                let mut object = Map::from_iter([("name".to_string(), json!(station.name))]);
                let mut add_coordinate = |name: &str, coordinate: AdjustedCoordinate| {
                    object.insert(name.to_string(), json!(coordinate.value));
                    object.insert(
                        format!("{name}StandardError"),
                        json!(coordinate.standard_error),
                    );
                };
                if let Some(position) = station.position {
                    add_coordinate("easting", position.easting);
                    add_coordinate("northing", position.northing);
                }
                if let Some(height) = station.height {
                    add_coordinate("height", height);
                }
                if let Some(position) = station.position {
                    for (name, ellipse) in [
                        ("ellipse", position.ellipse),
                        ("ellipse95", position.confidence_ellipse),
                    ] {
                        let ellipse = ellipse.as_ref().map(ellipse_json);
                        object.insert(name.to_string(), json!(ellipse));
                    }
                }
                Value::Object(object)
            })
            .collect();
        let observations: Vec<Value> = network
            .observations
            .iter()
            .map(|observation| {
                let described = self.described(observation.quantity);
                let (value_unit, error_unit) = if described.is_angular {
                    let degree = 1.0_f64.to_degrees();
                    (degree, degree * SECONDS_PER_DEGREE)
                } else {
                    (1.0, 1.0)
                };
                let status = match observation.check {
                    ObservationCheck::Fixed => "fixed",
                    ObservationCheck::Unweighted => "unweighted",
                    ObservationCheck::Unchecked => "unchecked",
                    ObservationCheck::Accepted { .. } => "accepted",
                    ObservationCheck::Suspect { .. } => "suspect",
                };
                json!({
                    "observation": described.text,
                    "line": described.line,
                    "isAngle": described.is_angular,
                    "observed": observation.observed * value_unit,
                    "gridCorrection": observation.grid_correction.map(|correction| correction * error_unit),
                    "adjusted": observation.adjusted() * value_unit,
                    "residual": observation.residual * error_unit,
                    "standardError": observation.standard_error.map(|error| error * error_unit),
                    "redundancy": observation.redundancy,
                    "standardizedResidual": observation.standardized_residual(),
                    "status": status,
                })
            })
            .collect();
        let sideshots: Vec<Value> = self
            .sideshots
            .iter()
            .map(|sideshot| {
                json!({
                    "name": sideshot.name,
                    "easting": sideshot.point.easting,
                    "northing": sideshot.point.northing,
                    "height": sideshot.height,
                })
            })
            .collect();
        json!({
            "degreesOfFreedom": network.degrees_of_freedom,
            "iterations": network.iterations,
            "innerConstraints": network.inner_constraints,
            "globalTest": network.global_test.map(|test| json!({
                "sigmaZero": test.sigma_zero,
                "lowerBound": test.lower_bound,
                "upperBound": test.upper_bound,
                "result": match test.result() {
                    GlobalTestResult::Passed => "passed",
                    GlobalTestResult::AboveUpperBound => "aboveUpperBound",
                    GlobalTestResult::BelowLowerBound => "belowLowerBound",
                },
            })),
            "errorScale": network.error_scale,
            "stations": stations,
            "observations": observations,
            "sideshots": sideshots,
        })
    }
}
