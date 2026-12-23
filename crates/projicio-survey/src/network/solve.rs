use std::collections::{BTreeMap, BTreeSet};

use super::datum::{DatumPart, datum_defects};
use super::ground::{GroundHeights, MeasurementSurface};
use super::normal_equations::{CofactorRoot, Unsolvable, WeightedEquation, solved};
use super::observation::{
    CoordinateConstraint, Measurement, Network, NetworkState, Parameter, StationCoordinate, Term,
    Weight, wrapped_to_half_turn,
};
use super::statistics::{
    ErrorEllipse, GlobalTest, GlobalTestResult, LARGEST_STANDARDIZED_RESIDUAL, PositionCovariance,
    VarianceFactor,
};
use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Datum {
    FromStations,
    InnerConstraints,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjustedCoordinate {
    pub value: f64,
    pub standard_error: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjustedPosition {
    pub easting: AdjustedCoordinate,
    pub northing: AdjustedCoordinate,
    pub ellipse: Option<ErrorEllipse>,
    pub confidence_ellipse: Option<ErrorEllipse>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdjustedStation {
    pub name: String,
    pub position: Option<AdjustedPosition>,
    pub height: Option<AdjustedCoordinate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedQuantity {
    Observation(usize),
    Easting(usize),
    Northing(usize),
    Height(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ObservationCheck {
    Fixed,
    Unweighted,
    Unchecked,
    Accepted { standardized_residual: f64 },
    Suspect { standardized_residual: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjustedObservation {
    pub quantity: ObservedQuantity,
    pub observed: f64,
    pub grid_correction: Option<f64>,
    pub residual: f64,
    pub standard_error: Option<f64>,
    pub redundancy: Option<f64>,
    pub check: ObservationCheck,
}

impl AdjustedObservation {
    pub fn adjusted(&self) -> f64 {
        self.observed + self.grid_correction.unwrap_or(0.0) + self.residual
    }

    pub fn standardized_residual(&self) -> Option<f64> {
        match self.check {
            ObservationCheck::Accepted {
                standardized_residual,
            }
            | ObservationCheck::Suspect {
                standardized_residual,
            } => Some(standardized_residual),
            ObservationCheck::Fixed
            | ObservationCheck::Unweighted
            | ObservationCheck::Unchecked => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdjustedNetwork {
    pub stations: Vec<AdjustedStation>,
    pub observations: Vec<AdjustedObservation>,
    pub degrees_of_freedom: usize,
    pub iterations: usize,
    pub inner_constraints: usize,
    pub global_test: Option<GlobalTest>,
    pub error_scale: f64,
}

struct Equation {
    quantity: ObservedQuantity,
    weight: Weight,
    observed: f64,
    grid_correction: Option<f64>,
    terms: Vec<Term>,
    observed_minus_computed: f64,
}

const MOST_UNKNOWNS: usize = 3000;
const MOST_ITERATIONS: usize = 20;
const LARGEST_FINAL_SHIFT_METRES: f64 = 1e-5;
const SMALLEST_CHECKED_REDUNDANCY: f64 = 1e-6;
// these weights only keep the normal matrix regular, since the constraints themselves are exact
const CONSTRAINT_ERROR_METRES: f64 = 0.001;
const CONSTRAINT_ERROR_RADIANS: f64 = 1e-5;

impl Network {
    pub fn adjusted(
        &self,
        datum: Datum,
        surface: &MeasurementSurface,
    ) -> Result<AdjustedNetwork, Error> {
        self.check_input()?;
        if let MeasurementSurface::Ground(ground) = surface {
            ground.check(self.metres_per_unit)?;
        }
        let mut state = self.approximate_state()?;
        let weights = self.weights_with_centring(&state)?;
        let unknowns = self.unknowns();
        if unknowns.is_empty() {
            return Err(Error::NothingToAdjust);
        }
        if unknowns.len() > MOST_UNKNOWNS {
            return Err(Error::TooManyUnknowns {
                unknowns: unknowns.len(),
                largest: MOST_UNKNOWNS,
            });
        }

        let mut iterations = 0;
        let (solution, inner_constraints) = loop {
            iterations += 1;
            let equations = self.equations(&state, &weights, surface)?;
            let inner_constraints =
                self.inner_constraints(&equations, &unknowns, &state, datum, surface)?;
            let solution = self.solved(&equations, &inner_constraints, &unknowns)?;
            let mut largest_shift: f64 = 0.0;
            for (parameter, unknown) in &unknowns {
                let correction = solution.corrections[*unknown];
                if !matches!(parameter, Parameter::Orientation(_)) {
                    largest_shift = largest_shift.max(correction.abs());
                }
                state.shift(*parameter, correction);
            }
            let largest_shift_metres = largest_shift * self.metres_per_unit;
            if largest_shift_metres < LARGEST_FINAL_SHIFT_METRES {
                break (solution, inner_constraints.len());
            }
            if iterations == MOST_ITERATIONS || !largest_shift_metres.is_finite() {
                return Err(Error::NoConvergence {
                    iterations,
                    largest_shift_metres,
                });
            }
        };

        let equations = self.equations(&state, &weights, surface)?;
        let equation_count = equations
            .iter()
            .filter(|equation| equation.weight != Weight::Unweighted)
            .count();
        let degrees_of_freedom = equation_count + inner_constraints - unknowns.len();
        let sum_of_squares: f64 = equations
            .iter()
            .filter_map(|equation| match equation.weight {
                Weight::StandardError(error) => {
                    Some((equation.observed_minus_computed / error).powi(2))
                }
                Weight::Fixed | Weight::Unweighted => None,
            })
            .sum();
        let global_test =
            (degrees_of_freedom > 0).then(|| GlobalTest::new(sum_of_squares, degrees_of_freedom));
        let (error_scale, variance_factor) = match global_test {
            Some(test) if test.result() == GlobalTestResult::AboveUpperBound => (
                test.sigma_zero,
                VarianceFactor::Estimated { degrees_of_freedom },
            ),
            _ => (1.0, VarianceFactor::Known),
        };
        let cofactors = solution.cofactor_root();
        Ok(AdjustedNetwork {
            stations: self.adjusted_stations(
                &state,
                &unknowns,
                &cofactors,
                error_scale,
                variance_factor,
            ),
            observations: equations
                .iter()
                .map(|equation| adjusted_observation(equation, &unknowns, &cofactors))
                .collect(),
            degrees_of_freedom,
            iterations,
            inner_constraints,
            global_test,
            error_scale,
        })
    }

    fn check_input(&self) -> Result<(), Error> {
        let mut names = BTreeSet::new();
        for station in &self.stations {
            if !names.insert(&station.name) {
                return Err(Error::RepeatedStation {
                    name: station.name.clone(),
                });
            }
            for (_, coordinate) in coordinates_of(0, station) {
                let reason = if !coordinate.value.is_finite() {
                    format!("{} is not a finite coordinate", coordinate.value)
                } else if let CoordinateConstraint::Weighted { standard_error } =
                    coordinate.constraint
                    && !is_standard_error(standard_error)
                {
                    format!("{standard_error} is not a standard error above zero")
                } else {
                    continue;
                };
                return Err(Error::Station {
                    station: station.name.clone(),
                    reason,
                });
            }
        }
        for observation in &self.observations {
            let measurement = &observation.measurement;
            let stations = self.measured_stations(measurement);
            if stations.iter().collect::<BTreeSet<_>>().len() < stations.len() {
                return Err(Error::MeasurementToItself {
                    measurement: self.measurement_text(measurement),
                });
            }
            let observed = measurement.observed();
            let centring = observation.centring;
            let reason = if !observed.is_finite() {
                format!("{observed} is not a finite value")
            } else if matches!(measurement, Measurement::Distance { .. }) && observed <= 0.0 {
                format!("the distance is {observed}")
            } else if let Weight::StandardError(error) = observation.weight
                && !is_standard_error(error)
            {
                format!("{error} is not a standard error above zero")
            } else if !(centring.instrument >= 0.0 && centring.target >= 0.0) {
                format!(
                    "{} and {} are not centring errors",
                    centring.instrument, centring.target
                )
            } else {
                continue;
            };
            return Err(Error::Measurement {
                measurement: self.measurement_text(measurement),
                reason,
            });
        }
        Ok(())
    }

    fn weights_with_centring(&self, state: &NetworkState) -> Result<Vec<Weight>, Error> {
        self.observations
            .iter()
            .map(|observation| {
                Ok(match observation.weight {
                    Weight::StandardError(error) => {
                        Weight::StandardError(error.hypot(self.centring_error(observation, state)?))
                    }
                    Weight::Fixed | Weight::Unweighted => observation.weight,
                })
            })
            .collect()
    }

    fn unknowns(&self) -> BTreeMap<Parameter, usize> {
        let mut measured = BTreeSet::new();
        for observation in &self.observations {
            if observation.weight == Weight::Unweighted {
                continue;
            }
            if let Measurement::Direction { set, .. } = observation.measurement {
                measured.insert(Parameter::Orientation(set));
            }
            for station in self.measured_stations(&observation.measurement) {
                match observation.measurement {
                    Measurement::HeightDifference { .. } => {
                        measured.insert(Parameter::Height(station));
                    }
                    _ => {
                        measured.insert(Parameter::Easting(station));
                        measured.insert(Parameter::Northing(station));
                    }
                }
            }
        }
        for (index, station) in self.stations.iter().enumerate() {
            for (parameter, coordinate) in coordinates_of(index, station) {
                match coordinate.constraint {
                    CoordinateConstraint::Fixed => {
                        measured.remove(&parameter);
                    }
                    CoordinateConstraint::Weighted { .. } => {
                        measured.insert(parameter);
                    }
                    CoordinateConstraint::Free => {}
                }
            }
        }
        measured
            .into_iter()
            .enumerate()
            .map(|(index, parameter)| (parameter, index))
            .collect()
    }

    fn equations(
        &self,
        state: &NetworkState,
        weights: &[Weight],
        surface: &MeasurementSurface,
    ) -> Result<Vec<Equation>, Error> {
        let mut equations = Vec::with_capacity(self.observations.len());
        for (index, (observation, weight)) in self.observations.iter().zip(weights).enumerate() {
            let measurement = &observation.measurement;
            let linearized = self.linearized(measurement, state)?;
            let grid_correction = self.grid_correction(surface, measurement, state)?;
            let difference = linearized.observed_minus_computed + grid_correction.unwrap_or(0.0);
            equations.push(Equation {
                quantity: ObservedQuantity::Observation(index),
                weight: *weight,
                observed: measurement.observed(),
                grid_correction,
                terms: linearized.terms,
                observed_minus_computed: if measurement.is_angular() {
                    wrapped_to_half_turn(difference)
                } else {
                    difference
                },
            });
        }
        for (index, station) in self.stations.iter().enumerate() {
            for (parameter, coordinate) in coordinates_of(index, station) {
                let CoordinateConstraint::Weighted { standard_error } = coordinate.constraint
                else {
                    continue;
                };
                let (quantity, computed) = match parameter {
                    Parameter::Easting(_) => (
                        ObservedQuantity::Easting(index),
                        state.points[index].map(|point| point.easting),
                    ),
                    Parameter::Northing(_) => (
                        ObservedQuantity::Northing(index),
                        state.points[index].map(|point| point.northing),
                    ),
                    Parameter::Height(_) => (ObservedQuantity::Height(index), state.heights[index]),
                    Parameter::Orientation(_) => unreachable!("stations have no orientation"),
                };
                equations.push(Equation {
                    quantity,
                    weight: Weight::StandardError(standard_error),
                    observed: coordinate.value,
                    grid_correction: None,
                    terms: vec![Term {
                        parameter,
                        derivative: 1.0,
                    }],
                    observed_minus_computed: coordinate.value
                        - computed.expect("a weighted coordinate has a value"),
                });
            }
        }
        Ok(equations)
    }

    fn inner_constraints(
        &self,
        equations: &[Equation],
        unknowns: &BTreeMap<Parameter, usize>,
        state: &NetworkState,
        datum: Datum,
        surface: &MeasurementSurface,
    ) -> Result<Vec<WeightedEquation>, Error> {
        let rows: Vec<Vec<Term>> = equations
            .iter()
            .filter(|equation| equation.weight != Weight::Unweighted)
            .map(|equation| equation.terms.clone())
            .collect();
        let defects = datum_defects(&rows, unknowns, state);
        let has_distances = self
            .observations
            .iter()
            .any(|observation| matches!(observation.measurement, Measurement::Distance { .. }));
        let reduces_with_station_heights = has_distances
            && matches!(surface, MeasurementSurface::Ground(ground) if ground.heights == GroundHeights::Stations);
        for defect in &defects {
            let missing = defect.missing.clone();
            let stations = self.names(defect.stations.iter().copied());
            if datum == Datum::FromStations {
                return Err(Error::IncompleteDatum { missing, stations });
            }
            if reduces_with_station_heights && missing.contains(&DatumPart::Height) {
                return Err(Error::FreeHeights);
            }
            if !defect.is_whole_network {
                return Err(Error::SeparateFreeNetwork { missing, stations });
            }
        }
        Ok(defects
            .into_iter()
            .flat_map(|defect| defect.free_movements)
            .map(|movement| WeightedEquation {
                coefficients: movement
                    .into_iter()
                    .map(|(parameter, change)| (unknowns[&parameter], change))
                    .collect(),
                right_side: 0.0,
                weight: (self.metres_per_unit / CONSTRAINT_ERROR_METRES).powi(2),
            })
            .collect())
    }

    fn solved(
        &self,
        equations: &[Equation],
        inner_constraints: &[WeightedEquation],
        unknowns: &BTreeMap<Parameter, usize>,
    ) -> Result<super::normal_equations::SolvedEquations, Error> {
        let equation = |equation: &Equation, weight: f64| WeightedEquation {
            coefficients: coefficients(&equation.terms, unknowns),
            right_side: equation.observed_minus_computed,
            weight,
        };
        let mut weighted = Vec::with_capacity(equations.len());
        let mut constraints = Vec::new();
        let mut fixed_measurements = Vec::new();
        for known in equations {
            match (known.weight, known.quantity) {
                (Weight::StandardError(error), _) => {
                    weighted.push(equation(known, error.powi(-2)));
                }
                (Weight::Fixed, ObservedQuantity::Observation(index)) => {
                    let measurement = &self.observations[index].measurement;
                    let error = if measurement.is_angular() {
                        CONSTRAINT_ERROR_RADIANS
                    } else {
                        CONSTRAINT_ERROR_METRES / self.metres_per_unit
                    };
                    constraints.push(equation(known, error.powi(-2)));
                    fixed_measurements.push(measurement);
                }
                (Weight::Fixed, _) | (Weight::Unweighted, _) => {}
            }
        }
        constraints.extend(inner_constraints.iter().map(|constraint| WeightedEquation {
            coefficients: constraint.coefficients.clone(),
            ..*constraint
        }));
        solved(unknowns.len(), &weighted, &constraints).map_err(|unsolvable| match unsolvable {
            Unsolvable::DependentConstraint(index) => Error::NothingLeftToFix {
                measurement: self.measurement_text(fixed_measurements[index]),
            },
            Unsolvable::FreeDirection(direction) => Error::Undetermined {
                stations: self.names(moved_stations(&direction, unknowns)),
            },
        })
    }

    fn names(&self, stations: impl IntoIterator<Item = usize>) -> Vec<String> {
        stations
            .into_iter()
            .map(|station| self.stations[station].name.clone())
            .collect()
    }

    fn adjusted_stations(
        &self,
        state: &NetworkState,
        unknowns: &BTreeMap<Parameter, usize>,
        cofactors: &CofactorRoot,
        error_scale: f64,
        variance_factor: VarianceFactor,
    ) -> Vec<AdjustedStation> {
        let covariance = |first: Parameter, second: Parameter| match (
            unknowns.get(&first),
            unknowns.get(&second),
        ) {
            (Some(first), Some(second)) => {
                cofactors.cofactor(*first, *second) * error_scale * error_scale
            }
            _ => 0.0,
        };
        let adjusted = |coordinate: StationCoordinate, parameter: Parameter, value: f64| {
            let is_known = coordinate.constraint == CoordinateConstraint::Fixed
                || unknowns.contains_key(&parameter);
            AdjustedCoordinate {
                value,
                standard_error: is_known.then(|| covariance(parameter, parameter).sqrt()),
            }
        };
        self.stations
            .iter()
            .enumerate()
            .map(|(index, station)| {
                let easting = Parameter::Easting(index);
                let northing = Parameter::Northing(index);
                let height = Parameter::Height(index);
                let has_ellipse =
                    unknowns.contains_key(&easting) || unknowns.contains_key(&northing);
                let ellipse = has_ellipse.then(|| {
                    ErrorEllipse::new(PositionCovariance {
                        easting_variance: covariance(easting, easting),
                        northing_variance: covariance(northing, northing),
                        covariance: covariance(easting, northing),
                    })
                });
                AdjustedStation {
                    name: station.name.clone(),
                    position: station
                        .position
                        .zip(state.points[index])
                        .map(|(position, point)| AdjustedPosition {
                            easting: adjusted(position.easting, easting, point.easting),
                            northing: adjusted(position.northing, northing, point.northing),
                            ellipse,
                            confidence_ellipse: ellipse.map(|ellipse| {
                                ellipse.scaled(variance_factor.ellipse_confidence_multiplier())
                            }),
                        }),
                    height: station
                        .height
                        .zip(state.heights[index])
                        .map(|(coordinate, value)| adjusted(coordinate, height, value)),
                }
            })
            .collect()
    }
}

impl NetworkState {
    fn shift(&mut self, parameter: Parameter, correction: f64) {
        let has_value = "an unknown has an approximate value";
        match parameter {
            Parameter::Easting(station) => {
                self.points[station].as_mut().expect(has_value).easting += correction;
            }
            Parameter::Northing(station) => {
                self.points[station].as_mut().expect(has_value).northing += correction;
            }
            Parameter::Height(station) => {
                *self.heights[station].as_mut().expect(has_value) += correction;
            }
            Parameter::Orientation(set) => self.orientations[set] += correction,
        }
    }
}

fn is_standard_error(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn coordinates_of(
    index: usize,
    station: &super::observation::Station,
) -> impl Iterator<Item = (Parameter, StationCoordinate)> {
    let position = station.position.map(|position| {
        [
            (Parameter::Easting(index), position.easting),
            (Parameter::Northing(index), position.northing),
        ]
    });
    let height = station
        .height
        .map(|height| (Parameter::Height(index), height));
    position.into_iter().flatten().chain(height)
}

fn coefficients(terms: &[Term], unknowns: &BTreeMap<Parameter, usize>) -> Vec<(usize, f64)> {
    terms
        .iter()
        .filter_map(|term| {
            unknowns
                .get(&term.parameter)
                .map(|unknown| (*unknown, term.derivative))
        })
        .collect()
}

const SMALLEST_NAMED_MOVEMENT: f64 = 1e-6;

fn moved_stations(direction: &[f64], unknowns: &BTreeMap<Parameter, usize>) -> BTreeSet<usize> {
    let movements: Vec<(usize, f64)> = unknowns
        .iter()
        .filter_map(|(parameter, unknown)| match parameter {
            Parameter::Easting(station)
            | Parameter::Northing(station)
            | Parameter::Height(station) => direction
                .get(*unknown)
                .map(|movement| (*station, movement.abs())),
            Parameter::Orientation(_) => None,
        })
        .collect();
    let largest = movements
        .iter()
        .map(|(_, movement)| *movement)
        .fold(0.0, f64::max);
    movements
        .into_iter()
        .filter(|(_, movement)| *movement > SMALLEST_NAMED_MOVEMENT * largest)
        .map(|(station, _)| station)
        .collect()
}

fn adjusted_observation(
    equation: &Equation,
    unknowns: &BTreeMap<Parameter, usize>,
    cofactors: &CofactorRoot,
) -> AdjustedObservation {
    let residual = -equation.observed_minus_computed;
    let without_error = |check: ObservationCheck| AdjustedObservation {
        quantity: equation.quantity,
        observed: equation.observed,
        grid_correction: equation.grid_correction,
        residual,
        standard_error: None,
        redundancy: None,
        check,
    };
    let standard_error = match equation.weight {
        Weight::Fixed => return without_error(ObservationCheck::Fixed),
        Weight::Unweighted => return without_error(ObservationCheck::Unweighted),
        Weight::StandardError(error) => error,
    };
    let adjusted_cofactor = cofactors.cofactor_of(&coefficients(&equation.terms, unknowns));
    let redundancy = 1.0 - adjusted_cofactor / (standard_error * standard_error);
    let check = if redundancy < SMALLEST_CHECKED_REDUNDANCY {
        ObservationCheck::Unchecked
    } else {
        let standardized_residual = residual.abs() / (standard_error * redundancy.sqrt());
        if standardized_residual > LARGEST_STANDARDIZED_RESIDUAL {
            ObservationCheck::Suspect {
                standardized_residual,
            }
        } else {
            ObservationCheck::Accepted {
                standardized_residual,
            }
        }
    };
    AdjustedObservation {
        standard_error: Some(standard_error),
        redundancy: Some(redundancy),
        ..without_error(check)
    }
}
