// adapted from PROJ src/transformations/xyzgridshift.cpp and src/grids.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;
use std::sync::Arc;

use super::geotiff::{GenericShiftGrid, GenericShiftGridSet};
use super::{GridFile, GridListMember, InterpolationCrs, grid_list};
use crate::datum_transformation::{DatumTransformation, GeocentricConversion, GeodeticCoord};
use crate::projection::epsg_method::LambdaPhi;
use crate::{Ellipsoid, Error, GeocentricCoord};

pub(super) struct ThreeBandGridSet {
    grids: GenericShiftGridSet,
    // by grid index, failing only when a point falls in that grid
    bands: Vec<Result<[usize; 3], String>>,
}

impl ThreeBandGridSet {
    pub(super) fn new(
        grids: GenericShiftGridSet,
        bands_of: fn(&GenericShiftGrid) -> Result<[usize; 3], String>,
    ) -> Self {
        let bands = grids.grids.iter().map(bands_of).collect();
        Self { grids, bands }
    }
}

// grids.cpp's ListOfGenericGrids as deformation.cpp's +grids and xyzgridshift.cpp read it, three values a node
pub(super) struct ThreeBandGridList {
    pub(super) members: Vec<GridListMember<ThreeBandGridSet>>,
    pub(super) list: String,
}

impl ThreeBandGridList {
    pub(super) fn single(set: Arc<ThreeBandGridSet>) -> Self {
        Self {
            list: set.grids.name.clone(),
            members: vec![GridListMember::Grids(set)],
        }
    }

    pub(super) fn opened(
        list: &str,
        open: fn(&GridFile, &str) -> Result<Arc<ThreeBandGridSet>, String>,
    ) -> Result<Self, Error> {
        Ok(Self {
            members: grid_list(list, open)?,
            list: list.to_string(),
        })
    }

    pub(super) fn values_at(&self, location: LambdaPhi) -> Result<Option<[f64; 3]>, Error> {
        // grids.cpp pj_find_generic_grid takes the first set with a grid at the point, and the null grid's values are 0
        for member in &self.members {
            let set = match member {
                GridListMember::Null => return Ok(Some([0.0; 3])),
                GridListMember::Grids(set) => set,
            };
            let Some(index) = set.grids.grid_at(None, location) else {
                continue;
            };
            let bands = set.bands[index]
                .as_ref()
                .map_err(|reason| Error::GridError(format!("grid {}: {reason}", set.grids.name)))?;
            return bilinear_three_bands(&set.grids, index, location, *bands);
        }
        Ok(None)
    }
}

pub(super) fn translation_grid_set(
    file: &GridFile,
    name: &str,
) -> Result<Arc<ThreeBandGridSet>, String> {
    Ok(Arc::new(ThreeBandGridSet::new(
        file.generic_shift_grids(name)?,
        translation_bands,
    )))
}

fn translation_bands(grid: &GenericShiftGrid) -> Result<[usize; 3], String> {
    // xyzgridshift.cpp get_grid_values
    let band_count = grid.raster.band_count();
    if band_count < 3 {
        return Err("xyzgridshift: grid has not enough samples".into());
    }
    let mut bands = [0, 1, 2];
    for band in 0..band_count {
        match grid.metadata_item("DESCRIPTION", Some(band)) {
            Some("x_translation") => bands[0] = band,
            Some("y_translation") => bands[1] = band,
            Some("z_translation") => bands[2] = band,
            _ => {}
        }
    }
    let unit = grid.metadata_item("UNITTYPE", Some(bands[0]));
    if unit.is_some_and(|unit| unit != "metre") {
        return Err("xyzgridshift: Only unit=metre currently handled".into());
    }
    Ok(bands)
}

fn bilinear_three_bands(
    grids: &GenericShiftGridSet,
    index: usize,
    location: LambdaPhi,
    bands: [usize; 3],
) -> Result<Option<[f64; 3]>, Error> {
    // grids.cpp pj_bilinear_interpolation_three_samples, shared by xyzgridshift and deformation
    let raster = &grids.grids[index].raster;
    let extent = &raster.extent;
    let inverse_resolution_x = 1.0 / extent.resolution_x;
    let inverse_resolution_y = 1.0 / extent.resolution_y;
    let lambda = if location.lambda < extent.west {
        location.lambda + 2.0 * PI
    } else if location.lambda > extent.east {
        location.lambda - 2.0 * PI
    } else {
        location.lambda
    };
    let grid_x = (lambda - extent.west) * inverse_resolution_x;
    let grid_y = (location.phi - extent.south) * inverse_resolution_y;
    let column = grid_x.trunc();
    let row = grid_y.trunc();
    if !(column >= 0.0 && row >= 0.0 && column < raster.width as f64 && row < raster.height as f64)
    {
        return Ok(None);
    }
    let (column, row) = (column as usize, row as usize);
    let next_column = (column + 1).min(raster.width - 1);
    let next_row = (row + 1).min(raster.height - 1);
    let fraction_x = grid_x - column as f64;
    let fraction_y = grid_y - row as f64;
    let weight_south_west = (1.0 - fraction_x) * (1.0 - fraction_y);
    let weight_south_east = fraction_x * (1.0 - fraction_y);
    let weight_north_west = (1.0 - fraction_x) * fraction_y;
    let weight_north_east = fraction_x * fraction_y;
    let mut reader = raster.block_reader();
    let south_west = reader.values(bands, column, row)?;
    let south_east = reader.values(bands, next_column, row)?;
    let north_west = reader.values(bands, column, next_row)?;
    let north_east = reader.values(bands, next_column, next_row)?;
    Ok(Some([0, 1, 2].map(|axis| {
        weight_south_west * f64::from(south_west[axis])
            + weight_south_east * f64::from(south_east[axis])
            + weight_north_west * f64::from(north_west[axis])
            + weight_north_east * f64::from(north_east[axis])
    })))
}

pub(crate) struct GeocentricTranslationGrids {
    grids: ThreeBandGridList,
    source: GeocentricConversion,
    target: GeocentricConversion,
    // xyzgridshift.cpp's own cart step, on the ellipsoid of the interpolation CRS
    grid_frame: GeocentricConversion,
    interpolation_crs: InterpolationCrs,
    // xyzgridshift.cpp's +multiplier of the translations
    multiplier: f64,
}

impl GeocentricTranslationGrids {
    pub(super) fn new(
        grids: ThreeBandGridList,
        source_ellipsoid: &Ellipsoid,
        target_ellipsoid: &Ellipsoid,
        interpolation_crs: InterpolationCrs,
        multiplier: f64,
    ) -> Result<Self, Error> {
        let grid_ellipsoid = match interpolation_crs {
            InterpolationCrs::Source => source_ellipsoid,
            InterpolationCrs::Target => target_ellipsoid,
        };
        Ok(Self {
            grids,
            source: GeocentricConversion::new(source_ellipsoid)?,
            target: GeocentricConversion::new(target_ellipsoid)?,
            grid_frame: GeocentricConversion::new(grid_ellipsoid)?,
            interpolation_crs,
            multiplier,
        })
    }

    fn translation_at(&self, point: GeocentricCoord) -> Result<[f64; 3], Error> {
        // xyzgridshift.cpp get_grid_values
        let geodetic = self.grid_frame.inverse(point);
        let location = LambdaPhi {
            lambda: geodetic.longitude,
            phi: geodetic.latitude,
        };
        // xyzgridshift.cpp fails a point outside every grid without an error code
        let translation = self.grids.values_at(location)?.ok_or_else(|| {
            Error::ProjectionError(format!(
                "longitude {} latitude {} is outside grid {}",
                location.lambda.to_degrees(),
                location.phi.to_degrees(),
                self.grids.list
            ))
        })?;
        Ok(translation.map(|component| component * self.multiplier))
    }

    fn direct_adjustment(
        &self,
        point: GeocentricCoord,
        factor: f64,
    ) -> Result<GeocentricCoord, Error> {
        // xyzgridshift.cpp direct_adjustment
        let [x, y, z] = self.translation_at(point)?;
        Ok(GeocentricCoord {
            x: point.x + factor * x,
            y: point.y + factor * y,
            z: point.z + factor * z,
        })
    }

    fn iterative_adjustment(
        &self,
        start: GeocentricCoord,
        factor: f64,
    ) -> Result<GeocentricCoord, Error> {
        // xyzgridshift.cpp iterative_adjustment, which keeps its last estimate after ten passes
        let mut point = start;
        for _ in 0..10 {
            let [x, y, z] = self
                .translation_at(point)?
                .map(|translation| translation * factor);
            let square = |value: f64| value * value;
            let squared_error = square((point.x - start.x) - x)
                + square((point.y - start.y) - y)
                + square((point.z - start.z) - z);
            point = GeocentricCoord {
                x: start.x + x,
                y: start.y + y,
                z: start.z + z,
            };
            if squared_error < 1e-10 {
                break;
            }
        }
        Ok(point)
    }

    pub(crate) fn forward_geocentric(
        &self,
        point: GeocentricCoord,
    ) -> Result<GeocentricCoord, Error> {
        // xyzgridshift.cpp reads a grid referenced to the target CRS at the point it is computing
        match self.interpolation_crs {
            InterpolationCrs::Source => self.direct_adjustment(point, 1.0),
            InterpolationCrs::Target => self.iterative_adjustment(point, 1.0),
        }
    }

    pub(crate) fn inverse_geocentric(
        &self,
        point: GeocentricCoord,
    ) -> Result<GeocentricCoord, Error> {
        match self.interpolation_crs {
            InterpolationCrs::Source => self.iterative_adjustment(point, -1.0),
            InterpolationCrs::Target => self.direct_adjustment(point, -1.0),
        }
    }
}

impl DatumTransformation for GeocentricTranslationGrids {
    fn forward(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        // singleoperation.cpp's pipeline: push v_3, cart, xyzgridshift, inverse cart, pop v_3
        let shifted = self.forward_geocentric(self.source.forward(point)?)?;
        Ok(GeodeticCoord {
            height: point.height,
            ..self.target.inverse(shifted)
        })
    }

    fn inverse(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        let shifted = self.inverse_geocentric(self.target.forward(point)?)?;
        Ok(GeodeticCoord {
            height: point.height,
            ..self.source.inverse(shifted)
        })
    }
}
