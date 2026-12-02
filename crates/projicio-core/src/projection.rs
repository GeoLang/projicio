use crate::{Coord, Ellipsoid, Error, Geographic};

pub(crate) mod by_proj_name;
pub(crate) mod epsg_method;

pub use epsg_method::from_epsg_method;

/// Trait for map projections (geographic → projected and inverse).
pub trait Projection {
    /// Project geographic coordinates (lon/lat in radians) to planar (x, y) in meters.
    fn forward(&self, geo: Geographic) -> Result<Coord, Error>;

    /// Inverse projection: planar (x, y) in meters to geographic (lon/lat in degrees).
    fn inverse(&self, coord: Coord) -> Result<Geographic, Error>;

    /// The ellipsoid used by this projection.
    fn ellipsoid(&self) -> &Ellipsoid;
}
