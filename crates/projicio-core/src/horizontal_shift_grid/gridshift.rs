// adapted from PROJ src/transformations/gridshift.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

use super::geotiff::{GenericShiftGrid, GenericShiftGridSet};
use super::grid::{
    MAX_ITERATIONS, cell_and_fraction, cell_position_fits_int32, converged, outside_grid,
};
use super::reader::ARC_SECOND_TO_RADIAN;
use crate::projection::epsg_method::LambdaPhi;
use crate::projection::epsg_method::math::adjlon;
use crate::{Error, ProjErrorCode};

const HORIZONTAL_OFFSET: &str = "HORIZONTAL_OFFSET";
const GEOGRAPHIC_3D_OFFSET: &str = "GEOGRAPHIC_3D_OFFSET";
const ELLIPSOIDAL_HEIGHT_OFFSET: &str = "ELLIPSOIDAL_HEIGHT_OFFSET";
const VERTICAL_OFFSET_VERTICAL_TO_VERTICAL: &str = "VERTICAL_OFFSET_VERTICAL_TO_VERTICAL";
const VERTICAL_OFFSET_GEOGRAPHIC_TO_VERTICAL: &str = "VERTICAL_OFFSET_GEOGRAPHIC_TO_VERTICAL";

#[derive(Clone, Copy)]
struct HorizontalBands {
    longitude_band: usize,
    latitude_band: usize,
}

struct OffsetBands {
    // None when the grid has no longitude and latitude bands, or easting and northing bands
    horizontal: Option<HorizontalBands>,
    // gridshift.cpp GridInfo::eastingNorthingOffset, offsets in metres rather than arc-seconds
    easting_northing: bool,
    height_band: Option<usize>,
    biquadratic: bool,
}

// gridshift.cpp's +no_z_transform
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightOffset {
    Applied,
    Skipped,
}

// gridshift.cpp's +interpolation, which replaces the interpolation_method of every grid
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridInterpolation {
    Bilinear,
    Biquadratic,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Shift {
    pub(super) lambda: f64,
    pub(super) phi: f64,
    pub(super) height: f64,
}

fn offset_bands(
    grid: &GenericShiftGrid,
    grid_type: &str,
    height_offset: HeightOffset,
    interpolation: Option<GridInterpolation>,
) -> Result<OffsetBands, String> {
    // gridshift.cpp gridshiftData::grid_interpolate's GridInfo for a grid searched as grid_type
    let raster = &grid.raster;
    let projected = !raster.extent.is_geographic;
    let mut easting_northing = false;
    let mut longitude_band = None;
    let mut latitude_band = None;
    let mut height_band = None;
    for band in 0..raster.band_count() {
        let description = grid.metadata_item("DESCRIPTION", Some(band));
        let unit = grid.metadata_item("UNITTYPE", Some(band));
        match description {
            Some("latitude_offset" | "longitude_offset")
                if !projected && unit.is_some_and(|unit| unit != "arc-second") =>
            {
                return Err("gridshift: Only unit=arc-second currently handled".into());
            }
            Some("latitude_offset") if !projected => latitude_band = Some(band),
            Some("longitude_offset") if !projected => longitude_band = Some(band),
            Some("easting_offset" | "northing_offset")
                if projected && unit.is_some_and(|unit| unit != "metre") =>
            {
                return Err("gridshift: Only unit=metre currently handled".into());
            }
            Some("easting_offset") if projected => {
                easting_northing = true;
                longitude_band = Some(band);
            }
            Some("northing_offset") if projected => {
                easting_northing = true;
                latitude_band = Some(band);
            }
            Some(
                "ellipsoidal_height_offset"
                | "geoid_undulation"
                | "hydroid_height"
                | "vertical_offset",
            ) => {
                if unit.is_some_and(|unit| unit != "metre") {
                    return Err("gridshift: Only unit=metre currently handled".into());
                }
                height_band = Some(band);
            }
            _ => {}
        }
    }
    // gridshift.cpp takes latitude then longitude, or easting then northing, when no band is described, in a HORIZONTAL_OFFSET grid only
    if raster.band_count() >= 2
        && latitude_band.is_none()
        && longitude_band.is_none()
        && grid_type == HORIZONTAL_OFFSET
    {
        easting_northing = projected;
        latitude_band = Some(if projected { 1 } else { 0 });
        longitude_band = Some(if projected { 0 } else { 1 });
    }
    let horizontal = match (longitude_band, latitude_band) {
        (Some(longitude_band), Some(latitude_band)) => Some(HorizontalBands {
            longitude_band,
            latitude_band,
        }),
        _ if grid_type == HORIZONTAL_OFFSET || grid_type == GEOGRAPHIC_3D_OFFSET => {
            return Err("gridshift: grid has not expected samples".into());
        }
        _ => None,
    };
    if height_band.is_none() && grid_type != HORIZONTAL_OFFSET {
        return Err("gridshift: grid has not expected samples".into());
    }
    let biquadratic = match interpolation {
        Some(interpolation) => interpolation == GridInterpolation::Biquadratic,
        // gridshift.cpp interpolates bilinearly in a grid that names no interpolation_method
        None => match grid.metadata_item("interpolation_method", None) {
            None | Some("bilinear") => false,
            Some("biquadratic") => true,
            Some(_) => return Err("gridshift: Unsupported interpolation_method in grid".into()),
        },
    };
    Ok(OffsetBands {
        horizontal,
        easting_northing,
        height_band: height_band.filter(|_| height_offset == HeightOffset::Applied),
        biquadratic: biquadratic && raster.width >= 3 && raster.height >= 3,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GridIndex {
    set: usize,
    grid: usize,
}

pub(super) struct HorizontalOffsetGrids {
    // gridshift.cpp m_grids, one set per file of +grids, searched in that order
    grid_sets: Vec<GenericShiftGridSet>,
    // the file names of grid_sets, for errors
    name: String,
    main_grid_type: &'static str,
    // gridshift.cpp m_auxGridType, the grids of a second pass that shifts the height alone
    auxiliary_grid_type: Option<&'static str>,
    has_horizontal_offset: bool,
    // gridshift.cpp's isVerticalOnly, true when no grid has the HORIZONTAL_OFFSET or GEOGRAPHIC_3D_OFFSET type
    shifts_height_only: bool,
    // gridshift.cpp's apply overwrites m_mainGridType with HORIZONTAL_OFFSET through a reference
    searches_horizontal_offset_only: AtomicBool,
    // by set, then by grid index within the set, failing only when a point falls in that grid
    offset_bands: Vec<Vec<Result<OffsetBands, String>>>,
    // gridshift.cpp m_offsetX and m_offsetY, from a projected grid's constant_offset
    constant_offset: [f64; 2],
    // gridshift.cpp checkGridTypes's isProjectedCoord, from the last top level grid it reads
    is_projected: bool,
}

fn quadratic(position: f64, at_0: f64, at_1: f64, at_2: f64) -> f64 {
    // gridshift.cpp's port of NOAA's qterp, for a position between 0 and 2
    let first_difference = at_1 - at_0;
    let second_difference = (at_2 - at_1) - first_difference;
    at_0 + position * first_difference + 0.5 * position * (position - 1.0) * second_difference
}

struct FoundGrid {
    index: GridIndex,
    // gridshift.cpp's bFoundGeog3DOffset, set when the main search under GEOGRAPHIC_3D_OFFSET finds a grid without the fallback
    skips_auxiliary_pass: bool,
}

struct FirstShift {
    index: GridIndex,
    normalized: LambdaPhi,
    shift: Shift,
    skips_auxiliary_pass: bool,
}

const ZERO_SHIFT: Shift = Shift {
    lambda: 0.0,
    phi: 0.0,
    height: 0.0,
};

#[derive(Default)]
struct GridTypesFound {
    horizontal_offset: bool,
    geographic_3d_offset: bool,
    ellipsoidal_height_offset: bool,
    vertical_to_vertical: bool,
    geographic_to_vertical: bool,
}

impl HorizontalOffsetGrids {
    pub fn new(
        grid_sets: Vec<GenericShiftGridSet>,
        height_offset: HeightOffset,
        interpolation: Option<GridInterpolation>,
    ) -> Result<Self, String> {
        // gridshift.cpp gridshiftData::checkGridTypes, which reads the top level grids of every set
        let mut found = GridTypesFound::default();
        let mut top_level_count = 0;
        let mut is_projected = false;
        let mut constant_offset_text: [Option<&str>; 2] = [None, None];
        let mut typed_subtrees_by_set: Vec<Vec<(&'static str, Vec<usize>)>> = Vec::new();
        for grids in &grid_sets {
            let mut typed_subtrees = Vec::new();
            for subtree in grids.top_level_subtrees() {
                let grid = &grids.grids[subtree[0]];
                top_level_count += 1;
                let grid_type = match grid.metadata_item("TYPE", None) {
                    Some(HORIZONTAL_OFFSET) => {
                        found.horizontal_offset = true;
                        for (band, text) in constant_offset_text.iter_mut().enumerate() {
                            if text.is_none() {
                                *text = grid.metadata_item("constant_offset", Some(band));
                            }
                        }
                        HORIZONTAL_OFFSET
                    }
                    Some(GEOGRAPHIC_3D_OFFSET) => {
                        found.geographic_3d_offset = true;
                        GEOGRAPHIC_3D_OFFSET
                    }
                    Some(ELLIPSOIDAL_HEIGHT_OFFSET) => {
                        found.ellipsoidal_height_offset = true;
                        ELLIPSOIDAL_HEIGHT_OFFSET
                    }
                    Some(VERTICAL_OFFSET_VERTICAL_TO_VERTICAL) => {
                        found.vertical_to_vertical = true;
                        VERTICAL_OFFSET_VERTICAL_TO_VERTICAL
                    }
                    Some(VERTICAL_OFFSET_GEOGRAPHIC_TO_VERTICAL) => {
                        found.geographic_to_vertical = true;
                        VERTICAL_OFFSET_GEOGRAPHIC_TO_VERTICAL
                    }
                    Some(_) => {
                        return Err("Unhandled value for TYPE metadata item in grid(s).".into());
                    }
                    None => return Err("Missing TYPE metadata item in grid(s).".into()),
                };
                is_projected = !grid.raster.extent.is_geographic;
                typed_subtrees.push((grid_type, subtree));
            }
            typed_subtrees_by_set.push(typed_subtrees);
        }
        let has_constant_offset = constant_offset_text.iter().any(Option::is_some);
        if has_constant_offset && top_level_count > 1 {
            return Err(
                "Shift offset found in one grid. Only one grid with shift offset is supported at a time."
                    .into(),
            );
        }
        let parsed_offset = |text: Option<&str>| -> Result<f64, String> {
            // gridshift.cpp parses a missing offset as an empty string, which c_locale_stod refuses
            text.ok_or("Invalid offset value")?
                .trim()
                .parse()
                .map_err(|_| "Invalid offset value".to_string())
        };
        let constant_offset = if has_constant_offset {
            [
                parsed_offset(constant_offset_text[0])?,
                parsed_offset(constant_offset_text[1])?,
            ]
        } else {
            [0.0, 0.0]
        };
        let height_only_types = [
            found.ellipsoidal_height_offset,
            found.vertical_to_vertical,
            found.geographic_to_vertical,
        ];
        if height_only_types
            .iter()
            .filter(|has_type| **has_type)
            .count()
            > 1
        {
            return Err("Unsupported mix of grid types.".into());
        }
        // gridshift.cpp checkGridTypes ends on VERTICAL_OFFSET_VERTICAL_TO_VERTICAL when +grids opened no grid at all
        let height_only_grid_type = if found.ellipsoidal_height_offset {
            ELLIPSOIDAL_HEIGHT_OFFSET
        } else if found.geographic_to_vertical {
            VERTICAL_OFFSET_GEOGRAPHIC_TO_VERTICAL
        } else {
            VERTICAL_OFFSET_VERTICAL_TO_VERTICAL
        };
        let has_height_only_grid = height_only_types.contains(&true);
        let main_grid_type = if found.geographic_3d_offset {
            GEOGRAPHIC_3D_OFFSET
        } else if found.horizontal_offset {
            HORIZONTAL_OFFSET
        } else {
            height_only_grid_type
        };
        let mut bands_by_set: Vec<Vec<Result<OffsetBands, String>>> =
            Vec::with_capacity(grid_sets.len());
        for (grids, typed_subtrees) in grid_sets.iter().zip(typed_subtrees_by_set) {
            let mut bands_by_index = Vec::with_capacity(grids.grids.len());
            for (grid_type, subtree) in typed_subtrees {
                for index in subtree {
                    bands_by_index.push((
                        index,
                        offset_bands(&grids.grids[index], grid_type, height_offset, interpolation),
                    ));
                }
            }
            bands_by_index.sort_by_key(|(index, _)| *index);
            bands_by_set.push(bands_by_index.into_iter().map(|(_, bands)| bands).collect());
        }
        let name = grid_sets
            .iter()
            .map(|grids| grids.name.as_str())
            .collect::<Vec<_>>()
            .join(",");
        Ok(Self {
            name,
            main_grid_type,
            auxiliary_grid_type: (found.horizontal_offset && has_height_only_grid)
                .then_some(height_only_grid_type),
            has_horizontal_offset: found.horizontal_offset,
            shifts_height_only: !(found.geographic_3d_offset || found.horizontal_offset),
            searches_horizontal_offset_only: AtomicBool::new(false),
            offset_bands: bands_by_set,
            constant_offset,
            is_projected,
            grid_sets,
        })
    }

    pub(super) fn is_projected(&self) -> bool {
        self.is_projected
    }

    fn grid(&self, index: GridIndex) -> &GenericShiftGrid {
        &self.grid_sets[index.set].grids[index.grid]
    }

    fn grid_at(&self, grid_type: &str, point: LambdaPhi) -> Option<GridIndex> {
        // gridshift.cpp gridshiftData::findGrid takes the first set with a grid of the type at the point
        self.grid_sets.iter().enumerate().find_map(|(set, grids)| {
            let grid = grids.grid_at(Some(grid_type), point)?;
            Some(GridIndex { set, grid })
        })
    }

    fn searched_grid_type(&self) -> &'static str {
        if self.searches_horizontal_offset_only.load(Ordering::Relaxed) {
            return HORIZONTAL_OFFSET;
        }
        self.main_grid_type
    }

    fn grid_for(&self, point: LambdaPhi) -> Option<FoundGrid> {
        // gridshift.cpp gridshiftData::apply, which falls back to the HORIZONTAL_OFFSET grids of a file mixing them with GEOGRAPHIC_3D_OFFSET grids
        let main_is_geographic_3d_offset = self.main_grid_type == GEOGRAPHIC_3D_OFFSET;
        if let Some(index) = self.grid_at(self.searched_grid_type(), point) {
            return Some(FoundGrid {
                index,
                skips_auxiliary_pass: main_is_geographic_3d_offset,
            });
        }
        if !main_is_geographic_3d_offset || !self.has_horizontal_offset {
            return None;
        }
        self.searches_horizontal_offset_only
            .store(true, Ordering::Relaxed);
        let index = self.grid_at(HORIZONTAL_OFFSET, point)?;
        Some(FoundGrid {
            index,
            skips_auxiliary_pass: false,
        })
    }

    fn interpolate(&self, index: GridIndex, point: LambdaPhi) -> Result<Option<Shift>, Error> {
        // gridshift.cpp gridshiftData::grid_interpolate, which returns no shift from a grid whose bands it cannot read
        let Ok(bands) = &self.offset_bands[index.set][index.grid] else {
            return Ok(None);
        };
        let raster = &self.grid(index).raster;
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
        // gridshift.cpp reads no value from a grid without horizontal offsets whose height is skipped
        if bands.horizontal.is_none() && bands.height_band.is_none() {
            return Ok(Some(ZERO_SHIFT));
        }
        let mut reader = raster.block_reader();
        let mut shifts = [[0.0; 3]; 9];
        let mut nodata_found = false;
        for window_row in 0..window {
            for window_column in 0..window {
                let shift = &mut shifts[window_row * window + window_column];
                let (window_column, window_row) = (column + window_column, row + window_row);
                let (longitude, latitude) = match bands.horizontal {
                    Some(horizontal) => {
                        let [longitude, latitude] = reader.values(
                            [horizontal.longitude_band, horizontal.latitude_band],
                            window_column,
                            window_row,
                        )?;
                        nodata_found |= raster.is_nodata(longitude) || raster.is_nodata(latitude);
                        (f64::from(longitude), f64::from(latitude))
                    }
                    None => (0.0, 0.0),
                };
                let height = match bands.height_band {
                    Some(height_band) => {
                        let [height] = reader.values([height_band], window_column, window_row)?;
                        nodata_found |= raster.is_nodata(height);
                        f64::from(height)
                    }
                    None => 0.0,
                };
                *shift = [longitude, latitude, height];
            }
        }
        if nodata_found {
            // gridshift.cpp's band order is latitude then longitude when the grid stores them in that order, then the height
            let mut requested_bands = match bands.horizontal {
                Some(HorizontalBands {
                    longitude_band: 1,
                    latitude_band: 0,
                }) => vec![0, 1],
                Some(horizontal) => vec![horizontal.longitude_band, horizontal.latitude_band],
                None => Vec::new(),
            };
            requested_bands.extend(bands.height_band);
            if !raster.skips_nodata_test(column, row, window, &requested_bands) {
                // gridshift.cpp grid_interpolate returns a zero shift on nodata in a grid without horizontal offsets
                return Ok(bands.horizontal.is_none().then_some(ZERO_SHIFT));
            }
        }
        let node =
            |window_column: usize, window_row: usize| shifts[window_row * window + window_column];
        let interpolated = if bands.biquadratic {
            let mut interpolated = [0.0; 3];
            for (component, value) in interpolated.iter_mut().enumerate() {
                let mut along_rows = [0.0; 3];
                for (window_row, along_row) in along_rows.iter_mut().enumerate() {
                    *along_row = quadratic(
                        fraction_x,
                        node(0, window_row)[component],
                        node(1, window_row)[component],
                        node(2, window_row)[component],
                    );
                }
                *value = quadratic(fraction_y, along_rows[0], along_rows[1], along_rows[2]);
            }
            interpolated
        } else {
            let south_west = node(0, 0);
            let south_east = node(1, 0);
            let north_west = node(0, 1);
            let north_east = node(1, 1);
            let weight_south_west = (1.0 - fraction_x) * (1.0 - fraction_y);
            let weight_south_east = fraction_x * (1.0 - fraction_y);
            let weight_north_west = (1.0 - fraction_x) * fraction_y;
            let weight_north_east = fraction_x * fraction_y;
            [0, 1, 2].map(|component| {
                weight_south_west * south_west[component]
                    + weight_south_east * south_east[component]
                    + weight_north_west * north_west[component]
                    + weight_north_east * north_east[component]
            })
        };
        // gridshift.cpp's 1 / 3600 / 180 * pi rounds to the same double as ARC_SECOND_TO_RADIAN
        let horizontal_factor = if bands.easting_northing {
            1.0
        } else {
            ARC_SECOND_TO_RADIAN
        };
        Ok(Some(Shift {
            lambda: interpolated[0] * horizontal_factor,
            phi: interpolated[1] * horizontal_factor,
            height: interpolated[2],
        }))
    }

    fn normalized(&self, index: GridIndex, point: LambdaPhi) -> LambdaPhi {
        // gridshift.cpp normalizeX
        let extent = &self.grid(index).raster.extent;
        if !extent.is_geographic {
            return point;
        }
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

    fn no_shift_error(&self, index: GridIndex, point: LambdaPhi) -> Error {
        // gridshift.cpp gridshiftData::apply sets PROJ_ERR_COORD_TRANSFM_OUTSIDE_GRID when grid_interpolate gives no shift, unreadable bands included
        match &self.offset_bands[index.set][index.grid] {
            Err(reason) => Error::Proj {
                code: ProjErrorCode::CoordTransfmOutsideGrid,
                reason: format!("grid {}: {reason}", self.name),
            },
            Ok(_) => outside_grid(&self.name, point),
        }
    }

    fn first_shift(&self, point: LambdaPhi) -> Result<FirstShift, Error> {
        let FoundGrid {
            index,
            skips_auxiliary_pass,
        } = self
            .grid_for(point)
            .ok_or_else(|| outside_grid(&self.name, point))?;
        let normalized = self.normalized(index, point);
        let shift = self
            .interpolate(index, normalized)?
            .ok_or_else(|| self.no_shift_error(index, point))?;
        Ok(FirstShift {
            index,
            normalized,
            shift,
            skips_auxiliary_pass,
        })
    }

    pub fn apply_forward(&self, point: LambdaPhi, height: f64) -> Result<(LambdaPhi, f64), Error> {
        // gridshift.cpp pj_gridshift_forward_3d adds the constant offset after gridshiftData::apply
        let (shifted, height) = self.shifted_forward(point, height)?;
        Ok((
            LambdaPhi {
                lambda: shifted.lambda + self.constant_offset[0],
                phi: shifted.phi + self.constant_offset[1],
            },
            height,
        ))
    }

    fn shifted_forward(&self, point: LambdaPhi, height: f64) -> Result<(LambdaPhi, f64), Error> {
        // gridshift.cpp gridshiftData::apply and grid_apply_internal for PJ_FWD
        let FirstShift {
            shift,
            skips_auxiliary_pass,
            ..
        } = self.first_shift(point)?;
        let shifted = LambdaPhi {
            lambda: point.lambda + shift.lambda,
            phi: point.phi + shift.phi,
        };
        if shifted.lambda.is_infinite() || shifted.phi.is_infinite() {
            return Err(outside_grid(&self.name, point));
        }
        let shifted_height = height + shift.height;
        if skips_auxiliary_pass {
            return Ok((shifted, shifted_height));
        }
        let Some(auxiliary) = self.auxiliary_shift(shifted)? else {
            return Ok((shifted, shifted_height));
        };
        // grid_apply_internal adds every component of the auxiliary grid's shift going forward
        Ok((
            LambdaPhi {
                lambda: shifted.lambda + auxiliary.lambda,
                phi: shifted.phi + auxiliary.phi,
            },
            shifted_height + auxiliary.height,
        ))
    }

    fn auxiliary_shift(&self, point: LambdaPhi) -> Result<Option<Shift>, Error> {
        // gridshift.cpp gridshiftData::apply's second pass, at the point the first pass returned
        let Some(auxiliary_grid_type) = self.auxiliary_grid_type else {
            return Ok(None);
        };
        let index = self
            .grid_at(auxiliary_grid_type, point)
            .ok_or_else(|| outside_grid(&self.name, point))?;
        let shift = self
            .interpolate(index, self.normalized(index, point))?
            .ok_or_else(|| self.no_shift_error(index, point))?;
        Ok(Some(shift))
    }

    pub fn apply_inverse(&self, point: LambdaPhi, height: f64) -> Result<(LambdaPhi, f64), Error> {
        // gridshift.cpp pj_gridshift_reverse_3d takes the constant offset off before gridshiftData::apply
        self.shifted_inverse(
            LambdaPhi {
                lambda: point.lambda - self.constant_offset[0],
                phi: point.phi - self.constant_offset[1],
            },
            height,
        )
    }

    fn shifted_inverse(&self, point: LambdaPhi, height: f64) -> Result<(LambdaPhi, f64), Error> {
        // gridshift.cpp gridshiftData::apply and grid_apply_internal for PJ_INV
        let FirstShift {
            mut index,
            mut normalized,
            mut shift,
            skips_auxiliary_pass,
        } = self.first_shift(point)?;
        // grid_apply_internal takes the height shift at the input point off a height only grid, and leaves the longitude unnormalized
        if self.shifts_height_only {
            return Ok((point, height - shift.height));
        }
        let mut guess = LambdaPhi {
            lambda: normalized.lambda - shift.lambda,
            phi: normalized.phi - shift.phi,
        };
        // gridshift.cpp follows NOAA's NCAT and takes the first estimate of a biquadratic grid
        let biquadratic = self.offset_bands[index.set][index.grid]
            .as_ref()
            .is_ok_and(|bands| bands.biquadratic);
        if !biquadratic {
            let mut iterations_left = MAX_ITERATIONS;
            loop {
                let extent = &self.grid(index).raster.extent;
                // grid_interpolate casts cell indices to int32, and cct reports estimates past that range as outside the grid
                if !(cell_position_fits_int32((guess.lambda - extent.west) / extent.resolution_x)
                    && cell_position_fits_int32((guess.phi - extent.south) / extent.resolution_y))
                {
                    return Err(outside_grid(&self.name, point));
                }
                let difference = match self.interpolate(index, guess)? {
                    Some(next_shift) => {
                        // grid_apply_internal takes the height off with the last shift it interpolated
                        shift = next_shift;
                        let difference = LambdaPhi {
                            lambda: guess.lambda + shift.lambda - normalized.lambda,
                            phi: guess.phi + shift.phi - normalized.phi,
                        };
                        guess.lambda -= difference.lambda;
                        guess.phi -= difference.phi;
                        difference
                    }
                    None => {
                        // grid_interpolate returns no height shift outside the grid
                        shift.height = 0.0;
                        let next = self.grid_at(self.searched_grid_type(), guess);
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
                    self.name,
                    point.lambda.to_degrees(),
                    point.phi.to_degrees()
                )));
            }
        }
        let unshifted = LambdaPhi {
            lambda: if self.grid(index).raster.extent.is_geographic {
                adjlon(guess.lambda)
            } else {
                guess.lambda
            },
            phi: guess.phi,
        };
        let unshifted_height = height - shift.height;
        if skips_auxiliary_pass {
            return Ok((unshifted, unshifted_height));
        }
        let Some(auxiliary) = self.auxiliary_shift(unshifted)? else {
            return Ok((unshifted, unshifted_height));
        };
        // grid_apply_internal takes off only the height of the auxiliary grid's shift going back
        Ok((unshifted, unshifted_height - auxiliary.height))
    }
}
