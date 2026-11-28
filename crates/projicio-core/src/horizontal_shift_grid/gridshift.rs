// adapted from PROJ src/transformations/gridshift.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::geotiff::GenericShiftGridSet;
use super::grid::{
    MAX_ITERATIONS, cell_and_fraction, cell_position_fits_int32, converged, outside_grid,
};
use super::reader::ARC_SECOND_TO_RADIAN;
use crate::Error;
use crate::projection::epsg_method::LambdaPhi;
use crate::projection::epsg_method::math::adjlon;

const HORIZONTAL_OFFSET: &str = "HORIZONTAL_OFFSET";

struct OffsetBands {
    longitude_band: usize,
    latitude_band: usize,
    biquadratic: bool,
}

fn offset_bands(grids: &GenericShiftGridSet, index: usize) -> Result<OffsetBands, String> {
    // gridshift.cpp gridshiftData::grid_interpolate's GridInfo for a geographic HORIZONTAL_OFFSET grid
    let grid = &grids.grids[index];
    let raster = &grid.raster;
    let mut longitude_band = None;
    let mut latitude_band = None;
    for band in 0..raster.band_count() {
        let description = grid.metadata_item("DESCRIPTION", Some(band));
        let is_offset = matches!(description, Some("latitude_offset" | "longitude_offset"));
        if is_offset
            && grid
                .metadata_item("UNITTYPE", Some(band))
                .is_some_and(|unit| unit != "arc-second")
        {
            return Err("gridshift: Only unit=arc-second currently handled".into());
        }
        match description {
            Some("latitude_offset") => latitude_band = Some(band),
            Some("longitude_offset") => longitude_band = Some(band),
            Some(
                "ellipsoidal_height_offset"
                | "geoid_undulation"
                | "hydroid_height"
                | "vertical_offset",
            ) => {
                return Err(format!(
                    "band {band} of grid {} is a vertical offset, and projicio applies horizontal offsets only",
                    grids.name
                ));
            }
            _ => {}
        }
    }
    // gridshift.cpp takes latitude then longitude when no band is described
    if raster.band_count() >= 2 && latitude_band.is_none() && longitude_band.is_none() {
        latitude_band = Some(0);
        longitude_band = Some(1);
    }
    let (Some(longitude_band), Some(latitude_band)) = (longitude_band, latitude_band) else {
        return Err("gridshift: grid has not expected samples".into());
    };
    // gridshift.cpp interpolates bilinearly in a grid that names no interpolation_method
    let interpolation = grid
        .metadata_item("interpolation_method", None)
        .unwrap_or("bilinear");
    if interpolation != "bilinear" && interpolation != "biquadratic" {
        return Err("gridshift: Unsupported interpolation_method in grid".into());
    }
    Ok(OffsetBands {
        longitude_band,
        latitude_band,
        biquadratic: interpolation == "biquadratic" && raster.width >= 3 && raster.height >= 3,
    })
}

pub(super) struct HorizontalOffsetGrids {
    grids: GenericShiftGridSet,
    // one per grid of grids, by index
    offset_bands: Vec<OffsetBands>,
}

fn quadratic(position: f64, at_0: f64, at_1: f64, at_2: f64) -> f64 {
    // gridshift.cpp's port of NOAA's qterp, for a position between 0 and 2
    let first_difference = at_1 - at_0;
    let second_difference = (at_2 - at_1) - first_difference;
    at_0 + position * first_difference + 0.5 * position * (position - 1.0) * second_difference
}

struct FirstShift {
    index: usize,
    normalized: LambdaPhi,
    shift: LambdaPhi,
}

impl HorizontalOffsetGrids {
    pub fn new(grids: GenericShiftGridSet) -> Result<Self, String> {
        // gridshift.cpp gridshiftData::checkGridTypes, for files holding HORIZONTAL_OFFSET grids only
        for grid in grids.top_level_grids() {
            match grid.metadata_item("TYPE", None) {
                Some(HORIZONTAL_OFFSET) => {}
                Some(other) => {
                    return Err(format!(
                        "grid {} has TYPE {other}, and projicio applies HORIZONTAL_OFFSET grids only",
                        grids.name
                    ));
                }
                None => return Err("Missing TYPE metadata item in grid(s).".into()),
            }
            let constant_offset = grid.metadata_item("constant_offset", Some(0)).is_some()
                || grid.metadata_item("constant_offset", Some(1)).is_some();
            if constant_offset {
                return Err(format!(
                    "grid {} has a constant_offset, which applies to projected grids only",
                    grids.name
                ));
            }
        }
        let offset_bands = (0..grids.grids.len())
            .map(|index| offset_bands(&grids, index))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            grids,
            offset_bands,
        })
    }

    fn interpolate(&self, index: usize, point: LambdaPhi) -> Result<Option<LambdaPhi>, Error> {
        // gridshift.cpp gridshiftData::grid_interpolate
        let raster = &self.grids.grids[index].raster;
        let bands = &self.offset_bands[index];
        let extent = &raster.extent;
        let x = (point.lambda - extent.west) / extent.resolution_x;
        let y = (point.phi - extent.south) / extent.resolution_y;
        let (Some((mut column, mut fraction_x)), Some((mut row, mut fraction_y))) = (
            cell_and_fraction(x, raster.width),
            cell_and_fraction(y, raster.height),
        ) else {
            return Ok(None);
        };
        let window = if bands.biquadratic {
            // gridshift.cpp moves the 3 by 3 window back one node before the middle of a cell and at the last cell
            if (fraction_x <= 0.5 && column > 0) || column + 2 == raster.width {
                column -= 1;
                fraction_x += 1.0;
            }
            if (fraction_y <= 0.5 && row > 0) || row + 2 == raster.height {
                row -= 1;
                fraction_y += 1.0;
            }
            3
        } else {
            2
        };
        let mut shifts = Vec::with_capacity(window * window);
        let mut nodata_found = false;
        for window_row in 0..window {
            for window_column in 0..window {
                let [longitude, latitude] = raster.values(
                    [bands.longitude_band, bands.latitude_band],
                    column + window_column,
                    row + window_row,
                )?;
                nodata_found |= raster.is_nodata(longitude) || raster.is_nodata(latitude);
                shifts.push([f64::from(longitude), f64::from(latitude)]);
            }
        }
        // gridshift.cpp asks for latitude then longitude when the grid stores them in that order
        let requested_bands = if bands.longitude_band == 1 && bands.latitude_band == 0 {
            [0, 1]
        } else {
            [bands.longitude_band, bands.latitude_band]
        };
        if nodata_found && !raster.skips_nodata_test(column, row, window, requested_bands) {
            return Ok(None);
        }
        let node =
            |window_column: usize, window_row: usize| shifts[window_row * window + window_column];
        let arc_seconds = if bands.biquadratic {
            let along_rows = [0, 1, 2].map(|window_row| {
                [0, 1].map(|component| {
                    quadratic(
                        fraction_x,
                        node(0, window_row)[component],
                        node(1, window_row)[component],
                        node(2, window_row)[component],
                    )
                })
            });
            [0, 1].map(|component| {
                quadratic(
                    fraction_y,
                    along_rows[0][component],
                    along_rows[1][component],
                    along_rows[2][component],
                )
            })
        } else {
            let south_west = node(0, 0);
            let south_east = node(1, 0);
            let north_west = node(0, 1);
            let north_east = node(1, 1);
            let weight_south_west = (1.0 - fraction_x) * (1.0 - fraction_y);
            let weight_south_east = fraction_x * (1.0 - fraction_y);
            let weight_north_west = (1.0 - fraction_x) * fraction_y;
            let weight_north_east = fraction_x * fraction_y;
            [0, 1].map(|component| {
                weight_south_west * south_west[component]
                    + weight_south_east * south_east[component]
                    + weight_north_west * north_west[component]
                    + weight_north_east * north_east[component]
            })
        };
        // gridshift.cpp's 1 / 3600 / 180 * pi rounds to the same double as ARC_SECOND_TO_RADIAN
        Ok(Some(LambdaPhi {
            lambda: arc_seconds[0] * ARC_SECOND_TO_RADIAN,
            phi: arc_seconds[1] * ARC_SECOND_TO_RADIAN,
        }))
    }

    fn normalized(&self, index: usize, point: LambdaPhi) -> LambdaPhi {
        // gridshift.cpp normalizeX
        let extent = &self.grids.grids[index].raster.extent;
        let epsilon = extent.epsilon();
        let lambda = if point.lambda < extent.west - epsilon {
            point.lambda + 2.0 * PI
        } else if point.lambda > extent.east + epsilon {
            point.lambda - 2.0 * PI
        } else {
            point.lambda
        };
        LambdaPhi {
            lambda,
            phi: point.phi,
        }
    }

    fn first_shift(&self, point: LambdaPhi) -> Result<FirstShift, Error> {
        let outside = || outside_grid(&self.grids.name, point);
        let index = self
            .grids
            .grid_at(Some(HORIZONTAL_OFFSET), point)
            .ok_or_else(outside)?;
        let normalized = self.normalized(index, point);
        let shift = self.interpolate(index, normalized)?.ok_or_else(outside)?;
        Ok(FirstShift {
            index,
            normalized,
            shift,
        })
    }

    pub fn apply_forward(&self, point: LambdaPhi) -> Result<LambdaPhi, Error> {
        // gridshift.cpp gridshiftData::apply and grid_apply_internal for PJ_FWD
        let FirstShift { shift, .. } = self.first_shift(point)?;
        let shifted = LambdaPhi {
            lambda: point.lambda + shift.lambda,
            phi: point.phi + shift.phi,
        };
        if shifted.lambda.is_infinite() || shifted.phi.is_infinite() {
            return Err(outside_grid(&self.grids.name, point));
        }
        Ok(shifted)
    }

    pub fn apply_inverse(&self, point: LambdaPhi) -> Result<LambdaPhi, Error> {
        // gridshift.cpp gridshiftData::apply and grid_apply_internal for PJ_INV
        let FirstShift {
            mut index,
            mut normalized,
            shift,
        } = self.first_shift(point)?;
        let mut guess = LambdaPhi {
            lambda: normalized.lambda - shift.lambda,
            phi: normalized.phi - shift.phi,
        };
        // gridshift.cpp follows NOAA's NCAT and takes the first estimate of a biquadratic grid
        if !self.offset_bands[index].biquadratic {
            let mut iterations_left = MAX_ITERATIONS;
            loop {
                let extent = &self.grids.grids[index].raster.extent;
                // grid_interpolate casts cell indices to int32, and cct reports estimates past that range as outside the grid
                if !(cell_position_fits_int32((guess.lambda - extent.west) / extent.resolution_x)
                    && cell_position_fits_int32((guess.phi - extent.south) / extent.resolution_y))
                {
                    return Err(outside_grid(&self.grids.name, point));
                }
                let difference = match self.interpolate(index, guess)? {
                    Some(shift) => {
                        let difference = LambdaPhi {
                            lambda: guess.lambda + shift.lambda - normalized.lambda,
                            phi: guess.phi + shift.phi - normalized.phi,
                        };
                        guess.lambda -= difference.lambda;
                        guess.phi -= difference.phi;
                        difference
                    }
                    None => {
                        let next = self.grids.grid_at(Some(HORIZONTAL_OFFSET), guess);
                        let Some(next) = next.filter(|&next| next != index) else {
                            break;
                        };
                        index = next;
                        normalized = self.normalized(index, point);
                        LambdaPhi {
                            lambda: f64::MAX,
                            phi: f64::MAX,
                        }
                    }
                };
                iterations_left -= 1;
                if iterations_left == 0 || converged(difference) {
                    break;
                }
            }
            // grid_apply_internal decrements before its convergence test, so a run converging on the tenth pass also fails
            if iterations_left == 0 {
                return Err(Error::GridError(format!(
                    "inverse shift through grid {} did not converge at longitude {} latitude {}",
                    self.grids.name,
                    point.lambda.to_degrees(),
                    point.phi.to_degrees()
                )));
            }
        }
        Ok(LambdaPhi {
            lambda: adjlon(guess.lambda),
            phi: guess.phi,
        })
    }
}
