// adapted from PROJ src/projections/tmerc.cpp, stere.cpp, omerc.cpp, krovak.cpp and nzmg.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::krovak::Krovak;
use super::nzmg::NewZealandMapGrid;
use super::omerc::ObliqueMercator;
use super::stere::Stereographic;
use super::tmerc::TransverseMercator;
use super::{
    ClassicProjection, EllipsoidConstants, EpsgMethodProjection, Origin, Parameters, krovak, nzmg,
};
use crate::{Ellipsoid, Error};

pub(crate) use super::krovak::KrovakAxes;
pub(crate) use super::omerc::{CentralLine, ObliqueMercatorDefinition};
pub(crate) use super::tmerc::TransverseMercatorAlgorithm;

pub(crate) fn czech_krovak(
    method_code: u32,
    parameters: &[(u32, f64)],
    ellipsoid: &Ellipsoid,
) -> Result<EpsgMethodProjection, Error> {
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
) -> Result<EpsgMethodProjection, Error> {
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let tmerc = TransverseMercator::new(&shape, phi0, k0, algorithm);
    Ok(EpsgMethodProjection::new(ellipsoid, shape.a, origin, tmerc))
}

pub(crate) fn stereographic(
    phi0: f64,
    latitude_of_true_scale: f64,
    k0: f64,
    origin: Origin,
    ellipsoid: &Ellipsoid,
) -> Result<EpsgMethodProjection, Error> {
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let stere = Stereographic::new(&shape, phi0, latitude_of_true_scale, k0);
    Ok(EpsgMethodProjection::new(ellipsoid, shape.a, origin, stere))
}

pub(crate) fn oblique_mercator(
    definition: &ObliqueMercatorDefinition,
    x0: f64,
    y0: f64,
    ellipsoid: &Ellipsoid,
) -> Result<EpsgMethodProjection, Error> {
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let omerc = ObliqueMercator::new(&shape, definition)?;
    // omerc.cpp sets lam0 from its central line and ignores +lon_0
    let origin = Origin {
        lam0: omerc.lam0,
        x0,
        y0,
    };
    Ok(EpsgMethodProjection::new(ellipsoid, shape.a, origin, omerc))
}

pub(crate) fn new_zealand_map_grid(ellipsoid: &Ellipsoid) -> EpsgMethodProjection {
    // nzmg.cpp forces the International 1924 major axis and the grid's own origin whatever the definition gives
    let origin = Origin {
        lam0: nzmg::LONGITUDE_OF_ORIGIN_DEGREES.to_radians(),
        x0: nzmg::FALSE_EASTING,
        y0: nzmg::FALSE_NORTHING,
    };
    EpsgMethodProjection::new(
        ellipsoid,
        nzmg::SEMI_MAJOR_AXIS,
        origin,
        NewZealandMapGrid::new(),
    )
}

pub(crate) fn transverse_mercator_classic(
    phi0: f64,
    k0: f64,
    algorithm: TransverseMercatorAlgorithm,
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn ClassicProjection + Send + Sync>, Error> {
    // ob_tran.cpp calls tmerc.cpp's fwd and inv alone, without the origin a utm setup sets
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    Ok(Box::new(TransverseMercator::new(
        &shape, phi0, k0, algorithm,
    )))
}

pub(crate) fn oblique_mercator_classic(
    definition: &ObliqueMercatorDefinition,
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn ClassicProjection + Send + Sync>, Error> {
    // ob_tran.cpp calls omerc.cpp's fwd and inv alone, without the lam0 its setup sets
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    Ok(Box::new(ObliqueMercator::new(&shape, definition)?))
}

pub(crate) fn krovak_classic(
    method_code: u32,
    phi0: f64,
    k0: f64,
    origin: &Origin,
    axes: KrovakAxes,
) -> Result<Box<dyn ClassicProjection + Send + Sync>, Error> {
    // ob_tran.cpp calls krovak.cpp's fwd and inv alone, which still read the x0 and y0 of the string and the Bessel ellipsoid the setup forces
    let projection = if matches!(method_code, 1042 | 1043) {
        Krovak::modified(phi0, k0, origin, axes)?
    } else {
        Krovak::standard(phi0, k0, origin, axes)?
    };
    Ok(Box::new(projection))
}

pub(crate) fn new_zealand_map_grid_classic() -> Box<dyn ClassicProjection + Send + Sync> {
    // ob_tran.cpp calls nzmg.cpp's fwd and inv alone, without the origin and major axis its setup forces
    Box::new(NewZealandMapGrid::new())
}
