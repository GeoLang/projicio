use std::f64::consts::{PI, TAU};

use crate::{Direction, Error, Point, inverse};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CoordinateConstraint {
    Fixed,
    Free,
    Weighted { standard_error: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationCoordinate {
    pub value: f64,
    pub constraint: CoordinateConstraint,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationPosition {
    pub easting: StationCoordinate,
    pub northing: StationCoordinate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub name: String,
    pub position: Option<StationPosition>,
    pub height: Option<StationCoordinate>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measurement {
    Distance {
        from: usize,
        to: usize,
        length: f64,
    },
    Angle {
        at: usize,
        backsight: usize,
        foresight: usize,
        clockwise_radians: f64,
    },
    Direction {
        set: usize,
        to: usize,
        reading_radians: f64,
    },
    Azimuth {
        from: usize,
        to: usize,
        azimuth: Direction,
    },
    HeightDifference {
        from: usize,
        to: usize,
        rise: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Weight {
    Fixed,
    Unweighted,
    StandardError(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CentringErrors {
    pub instrument: f64,
    pub target: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    pub measurement: Measurement,
    pub weight: Weight,
    pub centring: CentringErrors,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Network {
    pub metres_per_unit: f64,
    pub stations: Vec<Station>,
    pub direction_set_stations: Vec<usize>,
    pub observations: Vec<Observation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Parameter {
    Easting(usize),
    Northing(usize),
    Height(usize),
    Orientation(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Term {
    pub parameter: Parameter,
    pub derivative: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LinearizedMeasurement {
    pub terms: Vec<Term>,
    pub observed_minus_computed: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct NetworkState {
    pub points: Vec<Option<Point>>,
    pub heights: Vec<Option<f64>>,
    pub orientations: Vec<f64>,
}

pub(super) fn wrapped_to_half_turn(radians: f64) -> f64 {
    let wrapped = (radians + PI).rem_euclid(TAU) - PI;
    if wrapped == -PI { PI } else { wrapped }
}

impl Measurement {
    pub fn is_angular(&self) -> bool {
        matches!(
            self,
            Self::Angle { .. } | Self::Direction { .. } | Self::Azimuth { .. }
        )
    }

    pub fn observed(&self) -> f64 {
        match self {
            Self::Distance { length, .. } => *length,
            Self::Angle {
                clockwise_radians, ..
            } => *clockwise_radians,
            Self::Direction {
                reading_radians, ..
            } => *reading_radians,
            Self::Azimuth { azimuth, .. } => azimuth.azimuth_radians(),
            Self::HeightDifference { rise, .. } => *rise,
        }
    }
}

struct Sight {
    from: usize,
    to: usize,
    azimuth_radians: f64,
    distance: f64,
}

impl Sight {
    fn azimuth_terms(&self, sign: f64) -> [Term; 4] {
        let per_easting = sign * self.azimuth_radians.cos() / self.distance;
        let per_northing = -sign * self.azimuth_radians.sin() / self.distance;
        ends(self.from, self.to, per_easting, per_northing)
    }

    fn distance_terms(&self) -> [Term; 4] {
        let (per_easting, per_northing) = self.azimuth_radians.sin_cos();
        ends(self.from, self.to, per_easting, per_northing)
    }
}

fn ends(from: usize, to: usize, per_easting: f64, per_northing: f64) -> [Term; 4] {
    [
        (Parameter::Easting(to), per_easting),
        (Parameter::Northing(to), per_northing),
        (Parameter::Easting(from), -per_easting),
        (Parameter::Northing(from), -per_northing),
    ]
    .map(|(parameter, derivative)| Term {
        parameter,
        derivative,
    })
}

fn with_repeated_parameters_summed(terms: impl IntoIterator<Item = Term>) -> Vec<Term> {
    let mut summed: Vec<Term> = Vec::new();
    for term in terms {
        match summed
            .iter_mut()
            .find(|known| known.parameter == term.parameter)
        {
            Some(known) => known.derivative += term.derivative,
            None => summed.push(term),
        }
    }
    summed
}

impl Network {
    pub fn station_index(&self, name: &str) -> Option<usize> {
        self.stations
            .iter()
            .position(|station| station.name == name)
    }

    pub fn measured_stations(&self, measurement: &Measurement) -> Vec<usize> {
        match *measurement {
            Measurement::Distance { from, to, .. }
            | Measurement::Azimuth { from, to, .. }
            | Measurement::HeightDifference { from, to, .. } => vec![from, to],
            Measurement::Angle {
                at,
                backsight,
                foresight,
                ..
            } => vec![at, backsight, foresight],
            Measurement::Direction { set, to, .. } => vec![self.direction_set_stations[set], to],
        }
    }

    pub fn measurement_text(&self, measurement: &Measurement) -> String {
        let names: Vec<&str> = self
            .measured_stations(measurement)
            .into_iter()
            .map(|station| self.stations[station].name.as_str())
            .collect();
        let kind = match measurement {
            Measurement::Distance { .. } => "distance",
            Measurement::Angle { .. } => "angle",
            Measurement::Direction { .. } => "direction",
            Measurement::Azimuth { .. } => "azimuth",
            Measurement::HeightDifference { .. } => "height difference",
        };
        format!("{kind} {}", names.join("-"))
    }

    pub(super) fn point_of(
        &self,
        points: &[Option<Point>],
        station: usize,
    ) -> Result<Point, Error> {
        points[station].ok_or_else(|| Error::NoApproximateCoordinates {
            station: self.stations[station].name.clone(),
        })
    }

    fn sight(&self, points: &[Option<Point>], from: usize, to: usize) -> Result<Sight, Error> {
        let (direction, distance) =
            inverse(self.point_of(points, from)?, self.point_of(points, to)?).map_err(|_| {
                Error::StationsAtOnePoint {
                    first: self.stations[from].name.clone(),
                    second: self.stations[to].name.clone(),
                }
            })?;
        Ok(Sight {
            from,
            to,
            azimuth_radians: direction.azimuth_radians(),
            distance,
        })
    }

    pub(super) fn approximate_state(&self) -> Result<NetworkState, Error> {
        let points: Vec<Option<Point>> = self
            .stations
            .iter()
            .map(|station| {
                station.position.map(|position| Point {
                    easting: position.easting.value,
                    northing: position.northing.value,
                })
            })
            .collect();
        let mut orientations = vec![None; self.direction_set_stations.len()];
        for observation in &self.observations {
            if let Measurement::Direction {
                set,
                to,
                reading_radians,
            } = observation.measurement
                && orientations[set].is_none()
            {
                let sight = self.sight(&points, self.direction_set_stations[set], to)?;
                orientations[set] = Some(sight.azimuth_radians - reading_radians);
            }
        }
        Ok(NetworkState {
            points,
            heights: self
                .stations
                .iter()
                .map(|station| station.height.map(|height| height.value))
                .collect(),
            orientations: orientations
                .into_iter()
                .map(|orientation| orientation.unwrap_or(0.0))
                .collect(),
        })
    }

    pub(super) fn linearized(
        &self,
        measurement: &Measurement,
        state: &NetworkState,
    ) -> Result<LinearizedMeasurement, Error> {
        let sight = |from, to| self.sight(&state.points, from, to);
        let observed = measurement.observed();
        Ok(match *measurement {
            Measurement::Distance { from, to, .. } => {
                let sight = sight(from, to)?;
                LinearizedMeasurement {
                    terms: with_repeated_parameters_summed(sight.distance_terms()),
                    observed_minus_computed: observed - sight.distance,
                }
            }
            Measurement::Angle {
                at,
                backsight,
                foresight,
                ..
            } => {
                let backsight = sight(at, backsight)?;
                let foresight = sight(at, foresight)?;
                let computed = foresight.azimuth_radians - backsight.azimuth_radians;
                LinearizedMeasurement {
                    terms: with_repeated_parameters_summed(
                        foresight
                            .azimuth_terms(1.0)
                            .into_iter()
                            .chain(backsight.azimuth_terms(-1.0)),
                    ),
                    observed_minus_computed: wrapped_to_half_turn(observed - computed),
                }
            }
            Measurement::Direction { set, to, .. } => {
                let sight = sight(self.direction_set_stations[set], to)?;
                let computed = sight.azimuth_radians - state.orientations[set];
                let orientation = Term {
                    parameter: Parameter::Orientation(set),
                    derivative: -1.0,
                };
                LinearizedMeasurement {
                    terms: with_repeated_parameters_summed(
                        sight.azimuth_terms(1.0).into_iter().chain([orientation]),
                    ),
                    observed_minus_computed: wrapped_to_half_turn(observed - computed),
                }
            }
            Measurement::Azimuth { from, to, .. } => {
                let sight = sight(from, to)?;
                LinearizedMeasurement {
                    terms: with_repeated_parameters_summed(sight.azimuth_terms(1.0)),
                    observed_minus_computed: wrapped_to_half_turn(observed - sight.azimuth_radians),
                }
            }
            Measurement::HeightDifference { from, to, .. } => {
                let height_of = |station: usize| {
                    state.heights[station].ok_or_else(|| Error::NoApproximateHeight {
                        station: self.stations[station].name.clone(),
                    })
                };
                let rise = height_of(to)? - height_of(from)?;
                let term = |station, derivative| Term {
                    parameter: Parameter::Height(station),
                    derivative,
                };
                LinearizedMeasurement {
                    terms: with_repeated_parameters_summed([term(to, 1.0), term(from, -1.0)]),
                    observed_minus_computed: observed - rise,
                }
            }
        })
    }

    pub(super) fn centring_error(
        &self,
        observation: &Observation,
        state: &NetworkState,
    ) -> Result<f64, Error> {
        // STAR*NET V10 manual, appendix B.5, has these formulas and leaves levelled height differences as they are
        let CentringErrors { instrument, target } = observation.centring;
        let one_sight = instrument.hypot(target);
        let distance = |from, to| Ok::<f64, Error>(self.sight(&state.points, from, to)?.distance);
        Ok(match observation.measurement {
            Measurement::Distance { .. } => one_sight,
            Measurement::Angle {
                at,
                backsight,
                foresight,
                ..
            } => {
                let to_backsight = distance(at, backsight)?;
                let to_foresight = distance(at, foresight)?;
                let between = if backsight == foresight {
                    0.0
                } else {
                    distance(backsight, foresight)?
                };
                (between * instrument).hypot(to_backsight.hypot(to_foresight) * target)
                    / (to_backsight * to_foresight)
            }
            Measurement::Direction { set, to, .. } => {
                one_sight / distance(self.direction_set_stations[set], to)?
            }
            Measurement::Azimuth { from, to, .. } => one_sight / distance(from, to)?,
            Measurement::HeightDifference { .. } => 0.0,
        })
    }
}
