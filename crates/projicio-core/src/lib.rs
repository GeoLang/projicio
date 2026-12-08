mod datum_transformation;
mod ellipsoid;
pub mod epsg;
mod error;
pub mod horizontal_shift_grid;
mod hypot;
pub mod iso19111;
pub mod operation_factory;
mod projection;
pub mod registry;
mod sqlite_file;
mod transform;

pub use datum_transformation::{
    DatumTransformation, GeocentricConversion, GeocentricCoord, GeodeticCoord, Helmert,
    geocentric_transformation_from_epsg_method, transformation_from_epsg_method,
};
pub use ellipsoid::Ellipsoid;
pub use error::{Error, ProjErrorCode};
pub use horizontal_shift_grid::grid_transformation_from_epsg_method;
pub use operation_factory::CrsToCrsOptions;
pub use projection::{Projection, from_epsg_method};
pub use transform::{Transform, missing_grids, missing_grids_at, visualization_order_swaps_axes};

/// A 2D coordinate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coord {
    pub x: f64,
    pub y: f64,
}

impl Coord {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coord3d {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Coord3d {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
}

/// A geographic coordinate in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geographic {
    pub lon: f64,
    pub lat: f64,
}

impl Geographic {
    pub fn new(lon: f64, lat: f64) -> Self {
        Self { lon, lat }
    }
}
