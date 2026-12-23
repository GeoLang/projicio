use super::observation::{Measurement, Network, NetworkState};
use crate::{Error, Heights, Point, ProjectedGrid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AzimuthNorth {
    Grid,
    Geodetic,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroundHeights {
    Project { above_geoid_metres: f64 },
    Stations,
}

pub struct GroundMeasurements {
    pub grid: ProjectedGrid,
    pub heights: GroundHeights,
    pub geoid_metres: f64,
    pub azimuths_from: Option<AzimuthNorth>,
}

pub enum MeasurementSurface {
    Grid,
    Ground(Box<GroundMeasurements>),
}

const LARGEST_UNIT_DIFFERENCE: f64 = 1e-9;

impl GroundMeasurements {
    pub(super) fn check(&self, metres_per_unit: f64) -> Result<(), Error> {
        let mut entered = vec![self.geoid_metres];
        if let GroundHeights::Project { above_geoid_metres } = self.heights {
            entered.push(above_geoid_metres);
        }
        if let Some(height) = entered.into_iter().find(|height| !height.is_finite()) {
            return Err(Error::NotAHeight(height));
        }
        let grid_metres_per_unit = self.grid.metres_per_grid_unit();
        if (metres_per_unit / grid_metres_per_unit - 1.0).abs() > LARGEST_UNIT_DIFFERENCE {
            return Err(Error::DifferentGridUnit {
                crs: self.grid.crs_name().to_string(),
                grid_metres_per_unit,
                metres_per_unit,
            });
        }
        Ok(())
    }

    pub(crate) fn combined_factor(
        &self,
        from: Point,
        to: Point,
        station_heights_metres: [Option<f64>; 2],
    ) -> Result<Option<f64>, Error> {
        let above_geoid_metres = match (self.heights, station_heights_metres) {
            (GroundHeights::Project { above_geoid_metres }, _) => above_geoid_metres,
            (GroundHeights::Stations, [Some(start), Some(end)]) => (start + end) / 2.0,
            (GroundHeights::Stations, _) => return Ok(None),
        };
        let heights = Heights {
            above_geoid_metres,
            geoid_metres: self.geoid_metres,
        };
        Ok(Some(self.grid.line_factors(from, to, heights)?.combined()))
    }

    fn grid_correction(
        &self,
        network: &Network,
        measurement: &Measurement,
        state: &NetworkState,
    ) -> Result<Option<f64>, Error> {
        let point_of = |station| network.point_of(&state.points, station);
        let arc_to_chord = |from, to| {
            self.grid
                .arc_to_chord_radians(point_of(from)?, point_of(to)?)
        };
        Ok(match *measurement {
            Measurement::Distance { from, to, length } => {
                let height_metres = |station: usize| {
                    state.heights[station].map(|height| height * network.metres_per_unit)
                };
                let heights = [from, to].map(height_metres);
                let factor = self
                    .combined_factor(point_of(from)?, point_of(to)?, heights)?
                    .ok_or_else(|| {
                        let without_height = if heights[0].is_none() { from } else { to };
                        Error::NoHeightToReduceWith {
                            station: network.stations[without_height].name.clone(),
                        }
                    })?;
                Some(length * (factor - 1.0))
            }
            Measurement::Angle {
                at,
                backsight,
                foresight,
                ..
            } => Some(arc_to_chord(at, foresight)? - arc_to_chord(at, backsight)?),
            Measurement::Direction { set, to, .. } => {
                Some(arc_to_chord(network.direction_set_stations[set], to)?)
            }
            Measurement::Azimuth { from, to, .. } => {
                match self.azimuths_from.ok_or(Error::NoAzimuthNorth)? {
                    AzimuthNorth::Grid => None,
                    AzimuthNorth::Geodetic => {
                        let convergence =
                            self.grid.factors_at(point_of(from)?)?.convergence_radians;
                        Some(arc_to_chord(from, to)? - convergence)
                    }
                }
            }
            Measurement::HeightDifference { .. } => None,
        })
    }
}

impl Network {
    pub(super) fn grid_correction(
        &self,
        surface: &MeasurementSurface,
        measurement: &Measurement,
        state: &NetworkState,
    ) -> Result<Option<f64>, Error> {
        match surface {
            MeasurementSurface::Grid => Ok(None),
            MeasurementSurface::Ground(ground) => ground
                .grid_correction(self, measurement, state)
                .map_err(|error| Error::Measurement {
                    measurement: self.measurement_text(measurement),
                    reason: error.to_string(),
                }),
        }
    }
}
