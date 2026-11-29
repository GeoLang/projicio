// adapted from PROJ src/transformations/deformation.cpp and src/grids.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::geotiff::GenericShiftGridSet;
use super::grid::outside_grid;
use super::xyzgridshift::bilinear_three_bands;
use crate::datum_transformation::GeocentricConversion;
use crate::projection::epsg_method::LambdaPhi;
use crate::{Ellipsoid, Error, GeocentricCoord};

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
                .ok_or_else(|| {
                    Error::InvalidCoordinate(format!(
                        "the deformation step counts years from {reference_epoch} and needs a coordinate epoch"
                    ))
                }),
        }
    }
}

fn velocity_bands(grids: &GenericShiftGridSet, index: usize) -> Result<[usize; 3], String> {
    // deformation.cpp pj_deformation_get_grid_values
    let grid = &grids.grids[index];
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

pub struct VelocityGridShift {
    grids: GenericShiftGridSet,
    // one per grid of grids, by index, failing only when a point falls in that grid
    velocity_bands: Vec<Result<[usize; 3], String>>,
    // deformation.cpp's own cart step, on the step's ellipsoid
    cart: GeocentricConversion,
    time: DeformationTime,
}

impl VelocityGridShift {
    pub(super) fn new(
        grids: GenericShiftGridSet,
        ellipsoid: &Ellipsoid,
        time: DeformationTime,
    ) -> Result<Self, Error> {
        let velocity_bands = (0..grids.grids.len())
            .map(|index| velocity_bands(&grids, index))
            .collect();
        Ok(Self {
            grids,
            velocity_bands,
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
        let index = self
            .grids
            .grid_at(None, location)
            .ok_or_else(|| outside_grid(&self.grids.name, location))?;
        let bands = self.velocity_bands[index]
            .clone()
            .map_err(|reason| Error::GridError(format!("grid {}: {reason}", self.grids.name)))?;
        let [east, north, up] = bilinear_three_bands(&self.grids, index, location, bands)?
            .map(|millimetres_per_year| millimetres_per_year / 1000.0);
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
        Ok(GeocentricCoord {
            x: point.x + years * shift.x,
            y: point.y + years * shift.y,
            z: point.z + years * shift.z,
        })
    }

    pub fn inverse(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        // deformation.cpp pj_deformation_reverse_shift, which adds the vertical shift in the loop and takes it off at the end
        let years = self.time.years(epoch)?;
        let first = self.shift(point)?;
        let mut out = GeocentricCoord {
            x: point.x - years * first.x,
            y: point.y - years * first.y,
            z: point.z + years * first.z,
        };
        for _ in 0..REVERSE_ITERATIONS {
            // pj_deformation_reverse_shift keeps its estimate when a later lookup falls outside the grid
            let Ok(delta) = self.shift(out) else {
                break;
            };
            let difference = GeocentricCoord {
                x: out.x + years * delta.x - point.x,
                y: out.y + years * delta.y - point.y,
                z: out.z - years * delta.z - point.z,
            };
            out.x += difference.x;
            out.y += difference.y;
            out.z += difference.z;
            if difference.x.hypot(difference.y) <= REVERSE_TOLERANCE {
                break;
            }
        }
        out.z = point.z - years * first.z;
        Ok(out)
    }
}
