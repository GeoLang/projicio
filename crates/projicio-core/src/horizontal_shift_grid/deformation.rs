// adapted from PROJ src/transformations/deformation.cpp and src/grids.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use super::geotiff::GenericShiftGrid;
use super::grid::{HorizontalShiftGridSet, outside_grid};
use super::vertical::VerticalShiftGridSet;
use super::xyzgridshift::{ThreeBandGridList, ThreeBandGridSet};
use super::{GridFile, GridListMember, grid_list};
use crate::datum_transformation::GeocentricConversion;
use crate::hypot::hypot;
use crate::projection::epsg_method::LambdaPhi;
use crate::{Ellipsoid, Error, GeocentricCoord, ProjErrorCode};

// deformation.cpp's TOL and MAX_ITERATIONS
const REVERSE_TOLERANCE: f64 = 1e-8;
const REVERSE_ITERATIONS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeformationTime {
    // deformation.cpp's +dt, which excludes +t_epoch
    Elapsed(f64),
    SinceEpoch(f64),
}

impl DeformationTime {
    fn years(&self, epoch: Option<f64>) -> Result<f64, Error> {
        match *self {
            DeformationTime::Elapsed(years) => Ok(years),
            // deformation.cpp sets PROJ_ERR_COORD_TRANSFM_MISSING_TIME for a coordinate without a time
            DeformationTime::SinceEpoch(reference_epoch) => epoch
                .map(|epoch| epoch - reference_epoch)
                .ok_or_else(|| Error::Proj {
                    code: ProjErrorCode::CoordTransfmMissingTime,
                    reason: format!(
                        "the deformation step counts years from {reference_epoch} and needs a coordinate epoch"
                    ),
                }),
        }
    }
}

pub(super) fn velocity_grid_set(
    file: &GridFile,
    name: &str,
) -> Result<Arc<ThreeBandGridSet>, String> {
    Ok(Arc::new(ThreeBandGridSet::new(
        file.generic_shift_grids(name)?,
        velocity_bands,
    )))
}

fn velocity_bands(grid: &GenericShiftGrid) -> Result<[usize; 3], String> {
    // deformation.cpp pj_deformation_get_grid_values
    let band_count = grid.raster.band_count();
    if band_count < 3 {
        return Err("grid has not enough samples".into());
    }
    let mut bands = [0, 1, 2];
    for band in 0..band_count {
        match grid.metadata_item("DESCRIPTION", Some(band)) {
            Some("east_velocity") => bands[0] = band,
            Some("north_velocity") => bands[1] = band,
            Some("up_velocity") => bands[2] = band,
            _ => {}
        }
    }
    let unit = grid.metadata_item("UNITTYPE", Some(bands[0]));
    if unit.is_some_and(|unit| unit != "millimetres per year") {
        return Err("Only unit=millimetres per year currently handled".into());
    }
    Ok(bands)
}

enum VelocityGridFiles {
    // deformation.cpp's +grids, GeoTIFFs with east, north and up velocities
    EastNorthUp(ThreeBandGridList),
    // deformation.cpp's +xy_grids and +z_grids, east and north velocities in horizontal shift grids and up velocities in vertical shift grids
    EastNorthAndUp {
        horizontal: Vec<GridListMember<HorizontalShiftGridSet>>,
        vertical: Vec<GridListMember<VerticalShiftGridSet>>,
        horizontal_list: String,
        vertical_list: String,
    },
}

pub struct VelocityGrids(VelocityGridFiles);

fn east_north_velocity(
    members: &[GridListMember<HorizontalShiftGridSet>],
    list: &str,
    location: LambdaPhi,
) -> Result<LambdaPhi, Error> {
    // grids.cpp pj_hgrid_value uses the first grid set that covers the point, and the null grid's shifts are 0
    let member = members
        .iter()
        .find(|member| match member {
            GridListMember::Null => true,
            GridListMember::Grids(grids) => grids.covers(location),
        })
        .ok_or_else(|| outside_grid(list, location))?;
    match member {
        GridListMember::Null => Ok(LambdaPhi {
            lambda: 0.0,
            phi: 0.0,
        }),
        GridListMember::Grids(grids) => grids.value(location),
    }
}

fn up_velocity(
    members: &[GridListMember<VerticalShiftGridSet>],
    list: &str,
    location: LambdaPhi,
) -> Result<f64, Error> {
    // grids.cpp read_vgrid_value uses the first grid set that covers the point, and the null grid's value is 0
    let member = members
        .iter()
        .find(|member| match member {
            GridListMember::Null => true,
            GridListMember::Grids(grids) => grids.covers(location),
        })
        .ok_or_else(|| outside_grid(list, location))?;
    match member {
        GridListMember::Null => Ok(0.0),
        GridListMember::Grids(grids) => grids.value(location, 1.0),
    }
}

impl VelocityGrids {
    pub(super) fn east_north_up(grids: Arc<ThreeBandGridSet>) -> Self {
        Self(VelocityGridFiles::EastNorthUp(ThreeBandGridList::single(
            grids,
        )))
    }

    fn millimetres_per_year(&self, location: LambdaPhi) -> Result<Option<[f64; 3]>, Error> {
        match &self.0 {
            // deformation.cpp reads +grids that opened no grid as empty +xy_grids and +z_grids, whose pj_hgrid_value sets PROJ_ERR_COORD_TRANSFM_OUTSIDE_GRID
            VelocityGridFiles::EastNorthUp(grids) if grids.members.is_empty() => {
                Err(outside_grid(&grids.list, location))
            }
            VelocityGridFiles::EastNorthUp(grids) => grids.values_at(location),
            VelocityGridFiles::EastNorthAndUp {
                horizontal,
                vertical,
                horizontal_list,
                vertical_list,
            } => {
                // deformation.cpp takes the east velocity from pj_hgrid_value's longitude shift and the north velocity from its latitude shift
                let east_north = east_north_velocity(horizontal, horizontal_list, location)?;
                let up = up_velocity(vertical, vertical_list, location)?;
                Ok(Some([east_north.lambda, east_north.phi, up]))
            }
        }
    }
}

pub(crate) fn east_north_up_velocity_grids(list: &str) -> Result<VelocityGrids, Error> {
    // deformation.cpp opens +grids with pj_generic_grid_init
    Ok(VelocityGrids(VelocityGridFiles::EastNorthUp(
        ThreeBandGridList::opened(list, velocity_grid_set)?,
    )))
}

pub(crate) fn horizontal_and_vertical_velocity_grids(
    horizontal_list: &str,
    vertical_list: &str,
) -> Result<VelocityGrids, Error> {
    // deformation.cpp opens +xy_grids with pj_hgrid_init and +z_grids with pj_vgrid_init
    let horizontal = grid_list(horizontal_list, GridFile::horizontal_shift_grids)?;
    let vertical = grid_list(vertical_list, GridFile::vertical_shift_grids)?;
    Ok(VelocityGrids(VelocityGridFiles::EastNorthAndUp {
        horizontal,
        vertical,
        horizontal_list: horizontal_list.to_string(),
        vertical_list: vertical_list.to_string(),
    }))
}

pub struct VelocityGridShift {
    grids: VelocityGrids,
    // deformation.cpp's own cart step, on the step's ellipsoid
    cart: GeocentricConversion,
    time: DeformationTime,
}

impl VelocityGridShift {
    pub(crate) fn new(
        grids: VelocityGrids,
        ellipsoid: &Ellipsoid,
        time: DeformationTime,
    ) -> Result<Self, Error> {
        Ok(Self {
            grids,
            cart: GeocentricConversion::new(ellipsoid)?,
            time,
        })
    }

    fn shift(&self, cartesian: GeocentricCoord) -> Result<GeocentricCoord, Error> {
        // deformation.cpp pj_deformation_get_grid_shift: the grid's east, north and up velocities in metres per year, turned into geocentric ones
        let geodetic = self.cart.inverse(cartesian);
        let location = LambdaPhi {
            lambda: geodetic.longitude,
            phi: geodetic.latitude,
        };
        // pj_deformation_get_grid_shift gives HUGE_VAL shifts without an error code for a point outside every +grids grid
        let Some(millimetres_per_year) = self.grids.millimetres_per_year(location)? else {
            return Ok(GeocentricCoord {
                x: f64::INFINITY,
                y: f64::INFINITY,
                z: f64::INFINITY,
            });
        };
        let [east, north, up] = millimetres_per_year.map(|velocity| velocity / 1000.0);
        let (sin_phi, cos_phi) = geodetic.latitude.sin_cos();
        let (sin_lambda, cos_lambda) = geodetic.longitude.sin_cos();
        Ok(GeocentricCoord {
            x: -sin_phi * cos_lambda * north - sin_lambda * east + cos_phi * cos_lambda * up,
            y: -sin_phi * sin_lambda * north + cos_lambda * east + cos_phi * sin_lambda * up,
            z: cos_phi * north + sin_phi * up,
        })
    }

    pub fn forward(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        // deformation.cpp pj_deformation_forward_4d
        let years = self.time.years(epoch)?;
        let shift = self.shift(point)?;
        let shifted = GeocentricCoord {
            x: point.x + years * shift.x,
            y: point.y + years * shift.y,
            z: point.z + years * shift.z,
        };
        // fwd.cpp pj_fwd4d fails a HUGE_VAL x without an error code, and passes on minus infinity and NaN
        if shifted.x == f64::INFINITY {
            return Err(Error::ProjectionError(
                "the deformation step shifts the point to HUGE_VAL".to_string(),
            ));
        }
        Ok(shifted)
    }

    pub fn inverse(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        // deformation.cpp pj_deformation_reverse_shift, which adds the vertical shift in the loop and takes it off at the end
        let years = self.time.years(epoch)?;
        let first = self.shift(point)?;
        // inv.cpp pj_inv4d fails the HUGE_VAL point pj_deformation_reverse_shift returns without an error code
        if first.x == f64::INFINITY {
            return Err(Error::ProjectionError(
                "the deformation step has no velocity at the point".to_string(),
            ));
        }
        let mut out = GeocentricCoord {
            x: point.x - years * first.x,
            y: point.y - years * first.y,
            z: point.z + years * first.z,
        };
        for _ in 0..REVERSE_ITERATIONS {
            // pj_deformation_reverse_shift keeps its estimate when a later lookup falls outside every +grids grid
            let delta = self.shift(out)?;
            if delta.x == f64::INFINITY {
                break;
            }
            let difference = GeocentricCoord {
                x: out.x + years * delta.x - point.x,
                y: out.y + years * delta.y - point.y,
                z: out.z - years * delta.z - point.z,
            };
            out.x += difference.x;
            out.y += difference.y;
            out.z += difference.z;
            if hypot(difference.x, difference.y) <= REVERSE_TOLERANCE {
                break;
            }
        }
        out.z = point.z - years * first.z;
        Ok(out)
    }
}
