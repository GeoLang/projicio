// adapted from PROJ src/projections/tmerc.cpp, stere.cpp, omerc.cpp and krovak.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::krovak::KrovakAxes;
use super::omerc::ObliqueMercator;
use super::stere::Stereographic;
use super::tmerc::TransverseMercator;
use super::{EllipsoidConstants, Origin, Parameters, boxed, krovak};
use crate::{Ellipsoid, Error, Projection};

pub(crate) use super::omerc::{CentralLine, ObliqueMercatorDefinition};
pub(crate) use super::tmerc::TransverseMercatorAlgorithm;

pub(crate) fn czech_krovak(
    method_code: u32,
    parameters: &[(u32, f64)],
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn Projection + Send + Sync>, Error> {
    // krovak.cpp's +czech keeps the westing and southing that io.cpp reads as the axes of EPSG's Krovak
    let parameters = Parameters {
        method_code,
        values: parameters,
    };
    krovak(&parameters, ellipsoid, KrovakAxes::WestingSouthing)
}

pub(crate) fn transverse_mercator(
    phi0: f64,
    k0: f64,
    origin: Origin,
    algorithm: TransverseMercatorAlgorithm,
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn Projection + Send + Sync>, Error> {
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let tmerc = TransverseMercator::new(&shape, phi0, k0, algorithm);
    Ok(boxed(ellipsoid, shape.a, origin, tmerc))
}

pub(crate) fn stereographic(
    phi0: f64,
    latitude_of_true_scale: f64,
    k0: f64,
    origin: Origin,
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn Projection + Send + Sync>, Error> {
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let stere = Stereographic::new(&shape, phi0, latitude_of_true_scale, k0);
    Ok(boxed(ellipsoid, shape.a, origin, stere))
}

pub(crate) fn oblique_mercator(
    definition: &ObliqueMercatorDefinition,
    x0: f64,
    y0: f64,
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn Projection + Send + Sync>, Error> {
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let omerc = ObliqueMercator::new(&shape, definition)?;
    // omerc.cpp sets lam0 from its central line and ignores +lon_0
    let origin = Origin {
        lam0: omerc.lam0,
        x0,
        y0,
    };
    Ok(boxed(ellipsoid, shape.a, origin, omerc))
}
