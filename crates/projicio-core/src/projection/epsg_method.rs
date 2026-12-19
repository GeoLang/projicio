// adapted from PROJ src/fwd.cpp, src/inv.cpp, src/ell_set.cpp, src/iso19111/operation/parammappings.cpp, src/iso19111/operation/conversion.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::Projection;
use crate::{Coord, Ellipsoid, Error, Geographic};

pub(crate) mod aea;
mod aeqd;
pub(crate) mod cass;
mod cea;
mod col_urban;
mod eqc;
mod eqearth;
pub(crate) mod geodesic;
mod krovak;
mod labrd;
mod laea;
mod lane_math;
mod lcc;
pub(crate) mod math;
mod merc;
mod nzmg;
mod omerc;
pub(crate) mod options_without_epsg_method;
mod ortho;
pub(crate) mod poly;
mod somerc;
pub(crate) mod stere;
mod sterea;
pub(crate) mod tmerc;
mod tmerczoned;

use fearless_simd::{Simd, f64x4, mask64x4, prelude::*};
use math::{
    adjlon, adjlon_lanes, illegal_argument_value, outside_domain, prepare_angular_input,
    prepare_angular_input_lanes,
};
use tmerc::TransverseMercatorAlgorithm;

const LATITUDE_OF_NATURAL_ORIGIN: u32 = 8801;
pub(crate) const LONGITUDE_OF_NATURAL_ORIGIN: u32 = 8802;
const SCALE_FACTOR_AT_NATURAL_ORIGIN: u32 = 8805;
const FALSE_EASTING: u32 = 8806;
const FALSE_NORTHING: u32 = 8807;
const LATITUDE_OF_PROJECTION_CENTRE: u32 = 8811;
const LONGITUDE_OF_PROJECTION_CENTRE: u32 = 8812;
const AZIMUTH_AT_PROJECTION_CENTRE: u32 = 8813;
const ANGLE_FROM_RECTIFIED_TO_SKEW_GRID: u32 = 8814;
const SCALE_FACTOR_AT_PROJECTION_CENTRE: u32 = 8815;
const EASTING_AT_PROJECTION_CENTRE: u32 = 8816;
const NORTHING_AT_PROJECTION_CENTRE: u32 = 8817;
const LATITUDE_OF_PSEUDO_STANDARD_PARALLEL: u32 = 8818;
const SCALE_FACTOR_ON_PSEUDO_STANDARD_PARALLEL: u32 = 8819;
const LATITUDE_OF_FALSE_ORIGIN: u32 = 8821;
const LONGITUDE_OF_FALSE_ORIGIN: u32 = 8822;
const LATITUDE_OF_FIRST_STANDARD_PARALLEL: u32 = 8823;
const LATITUDE_OF_SECOND_STANDARD_PARALLEL: u32 = 8824;
const EASTING_AT_FALSE_ORIGIN: u32 = 8826;
const NORTHING_AT_FALSE_ORIGIN: u32 = 8827;
const INITIAL_LONGITUDE: u32 = 8830;
const ZONE_WIDTH: u32 = 8831;
const LATITUDE_OF_STANDARD_PARALLEL: u32 = 8832;
pub(crate) const LONGITUDE_OF_ORIGIN: u32 = 8833;
const COLATITUDE_OF_CONE_AXIS: u32 = 1036;
const ELLIPSOID_SCALING_FACTOR: u32 = 1038;
const PROJECTION_PLANE_ORIGIN_HEIGHT: u32 = 1039;

#[derive(Debug, Clone, Copy)]
pub(crate) struct LambdaPhi {
    pub(crate) lambda: f64,
    pub(crate) phi: f64,
}

pub(crate) trait ClassicProjection {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error>;
    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error>;

    fn lanes(&self) -> Option<ClassicLanes<'_>> {
        None
    }

    fn has_forward(&self) -> bool {
        // pipeline.cpp refuses a step whose fwd or inv the PROJ setup leaves unset, where the step runs in that direction
        true
    }

    fn has_inverse(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct EllipsoidConstants {
    pub(crate) a: f64,
    pub(crate) f: f64,
    pub(crate) es: f64,
    pub(crate) e: f64,
    pub(crate) one_es: f64,
    pub(crate) rone_es: f64,
    pub(crate) n: f64,
}

impl EllipsoidConstants {
    fn new(a: f64, f: f64) -> Result<Self, Error> {
        if a.is_nan() || a <= 0.0 {
            return Err(illegal_argument_value(format!(
                "invalid semi-major axis {a}"
            )));
        }
        if !(0.0..1.0).contains(&f) {
            return Err(illegal_argument_value(format!("invalid flattening {f}")));
        }
        let es = 2.0 * f - f * f;
        let e = es.sqrt();
        let alpha = e.asin();
        let one_es = 1.0 - es;
        Ok(Self {
            a,
            f,
            es,
            e,
            one_es,
            rone_es: 1.0 / one_es,
            n: (alpha / 2.0).tan().powi(2),
        })
    }

    pub(crate) fn from_ellipsoid(ellipsoid: &Ellipsoid) -> Result<Self, Error> {
        Self::new(ellipsoid.a, ellipsoid.f)
    }

    // PROJ's +R_A, the sphere with the ellipsoid's surface area
    fn authalic_sphere(&self) -> Result<Self, Error> {
        const SIXTH: f64 = 1.0 / 6.0;
        const RA4: f64 = 17.0 / 360.0;
        const RA6: f64 = 67.0 / 3024.0;
        let es = self.es;
        Self::new(self.a * (1.0 - es * (SIXTH + es * (RA4 + es * RA6))), 0.0)
    }
}

pub(crate) struct EpsgMethodProjection {
    ellipsoid: Ellipsoid,
    a: f64,
    lam0: f64,
    x0: f64,
    y0: f64,
    // init.cpp's +over, which fwd.cpp and inv.cpp read to leave longitudes past 180 degrees unwrapped
    pub(crate) over: bool,
    classic: Box<dyn ClassicProjection + Send + Sync>,
}

impl EpsgMethodProjection {
    fn new(
        ellipsoid: &Ellipsoid,
        a: f64,
        origin: Origin,
        classic: impl ClassicProjection + Send + Sync + 'static,
    ) -> Self {
        Self {
            ellipsoid: *ellipsoid,
            a,
            lam0: origin.lam0,
            x0: origin.x0,
            y0: origin.y0,
            over: false,
            classic: Box::new(classic),
        }
    }
}

impl EpsgMethodProjection {
    pub(crate) fn forward_radians(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let prepared = prepare_angular_input(lp.lambda, lp.phi)?;
        let lambda = if self.over {
            lp.lambda - self.lam0
        } else {
            adjlon(prepared.lambda - self.lam0)
        };
        let xy = self.classic.forward(LambdaPhi {
            lambda,
            phi: prepared.phi,
        })?;
        if !(xy.x.is_finite() && xy.y.is_finite()) {
            return Err(outside_domain());
        }
        Ok(Coord::new(xy.x * self.a + self.x0, xy.y * self.a + self.y0))
    }

    pub(crate) fn inverse_radians(&self, coord: Coord) -> Result<LambdaPhi, Error> {
        // inv.cpp inv_prepare sets this error code for a HUGE_VAL coordinate
        if !(coord.x.is_finite() && coord.y.is_finite()) {
            return Err(outside_domain());
        }
        let ra = 1.0 / self.a;
        let xy = Coord::new((coord.x - self.x0) * ra, (coord.y - self.y0) * ra);
        let lp = self.classic.inverse(xy)?;
        if !(lp.lambda.is_finite() && lp.phi.is_finite()) {
            return Err(outside_domain());
        }
        let lambda = if self.over {
            lp.lambda + self.lam0
        } else {
            adjlon(lp.lambda + self.lam0)
        };
        Ok(LambdaPhi {
            lambda,
            phi: lp.phi,
        })
    }
}

pub(crate) struct CoordLanes<S: Simd> {
    pub(crate) x: f64x4<S>,
    pub(crate) y: f64x4<S>,
    pub(crate) valid: mask64x4<S>,
}

pub(crate) struct LambdaPhiLanes<S: Simd> {
    pub(crate) lambda: f64x4<S>,
    pub(crate) phi: f64x4<S>,
    pub(crate) valid: mask64x4<S>,
}

#[derive(Clone, Copy)]
pub(crate) enum ClassicLanes<'a> {
    TransverseMercator(&'a tmerc::PoderEngsager),
    LambertConformalConic(&'a lcc::LambertConformalConic),
    Mercator(&'a merc::Mercator),
}

impl ClassicLanes<'_> {
    #[inline(always)]
    fn forward<S: Simd>(self, simd: S, lambda: f64x4<S>, phi: f64x4<S>) -> CoordLanes<S> {
        match self {
            Self::TransverseMercator(exact) => exact.forward_lanes(simd, lambda, phi),
            Self::LambertConformalConic(lcc) => lcc.forward_lanes(simd, lambda, phi),
            Self::Mercator(merc) => merc.forward_lanes(simd, lambda, phi),
        }
    }

    #[inline(always)]
    fn inverse<S: Simd>(self, simd: S, x: f64x4<S>, y: f64x4<S>) -> LambdaPhiLanes<S> {
        match self {
            Self::TransverseMercator(exact) => exact.inverse_lanes(simd, x, y),
            Self::LambertConformalConic(lcc) => lcc.inverse_lanes(simd, x, y),
            Self::Mercator(merc) => merc.inverse_lanes(simd, x, y),
        }
    }
}

pub(crate) struct EpsgMethodLanes<'a> {
    projection: &'a EpsgMethodProjection,
    classic: ClassicLanes<'a>,
}

impl EpsgMethodProjection {
    pub(crate) fn lanes(&self) -> Option<EpsgMethodLanes<'_>> {
        Some(EpsgMethodLanes {
            projection: self,
            classic: self.classic.lanes()?,
        })
    }
}

impl EpsgMethodLanes<'_> {
    #[inline(always)]
    pub(crate) fn forward_radians<S: Simd>(
        &self,
        simd: S,
        lambda: f64x4<S>,
        phi: f64x4<S>,
    ) -> CoordLanes<S> {
        let projection = self.projection;
        let prepared = prepare_angular_input_lanes(simd, lambda, phi);
        let lambda = if projection.over {
            lambda - projection.lam0
        } else {
            adjlon_lanes(prepared.lambda - projection.lam0)
        };
        let normalized = self.classic.forward(simd, lambda, prepared.phi);
        let finite = normalized.x.is_finite() & normalized.y.is_finite();
        CoordLanes {
            x: normalized.x * projection.a + projection.x0,
            y: normalized.y * projection.a + projection.y0,
            valid: prepared.valid & normalized.valid & finite,
        }
    }

    #[inline(always)]
    pub(crate) fn inverse_radians<S: Simd>(
        &self,
        simd: S,
        x: f64x4<S>,
        y: f64x4<S>,
    ) -> LambdaPhiLanes<S> {
        let projection = self.projection;
        let ra = 1.0 / projection.a;
        let normalized =
            self.classic
                .inverse(simd, (x - projection.x0) * ra, (y - projection.y0) * ra);
        let finite = x.is_finite()
            & y.is_finite()
            & normalized.lambda.is_finite()
            & normalized.phi.is_finite();
        let lambda = normalized.lambda + projection.lam0;
        LambdaPhiLanes {
            lambda: if projection.over {
                lambda
            } else {
                adjlon_lanes(lambda)
            },
            phi: normalized.phi,
            valid: normalized.valid & finite,
        }
    }
}

impl Projection for EpsgMethodProjection {
    fn forward(&self, geo: Geographic) -> Result<Coord, Error> {
        self.forward_radians(LambdaPhi {
            lambda: geo.lon.to_radians(),
            phi: geo.lat.to_radians(),
        })
    }

    fn inverse(&self, coord: Coord) -> Result<Geographic, Error> {
        let lp = self.inverse_radians(coord)?;
        Ok(Geographic::new(lp.lambda.to_degrees(), lp.phi.to_degrees()))
    }

    fn ellipsoid(&self) -> &Ellipsoid {
        &self.ellipsoid
    }
}

pub(crate) struct Parameters<'a> {
    pub(crate) method_code: u32,
    pub(crate) values: &'a [(u32, f64)],
}

impl Parameters<'_> {
    pub(crate) fn get(&self, parameter_code: u32) -> Result<f64, Error> {
        self.values
            .iter()
            .find(|(code, _)| *code == parameter_code)
            .map(|(_, value)| *value)
            .ok_or_else(|| {
                Error::ProjectionError(format!(
                    "EPSG method {}: missing parameter {parameter_code}",
                    self.method_code
                ))
            })
    }

    // init.cpp refuses a scale factor that is not positive, for every projection
    fn scale_factor(&self, parameter_code: u32) -> Result<f64, Error> {
        let value = self.get(parameter_code)?;
        if value.is_nan() || value <= 0.0 {
            return Err(illegal_argument_value(format!(
                "EPSG method {}: invalid value {value} for parameter {parameter_code}",
                self.method_code
            )));
        }
        Ok(value)
    }

    fn require_zero(&self, parameter_code: u32) -> Result<(), Error> {
        let value = self.get(parameter_code)?;
        if value != 0.0 {
            return Err(self.unsupported_value(parameter_code, value));
        }
        Ok(())
    }

    pub(crate) fn unsupported_value(&self, parameter_code: u32, value: f64) -> Error {
        Error::ProjectionError(format!(
            "EPSG method {}: unsupported value {value} for parameter {parameter_code}",
            self.method_code
        ))
    }
}

pub(crate) struct Origin {
    pub(crate) lam0: f64,
    pub(crate) x0: f64,
    pub(crate) y0: f64,
}

impl Origin {
    fn natural(parameters: &Parameters) -> Result<Self, Error> {
        Ok(Self {
            lam0: parameters.get(LONGITUDE_OF_NATURAL_ORIGIN)?,
            x0: parameters.get(FALSE_EASTING)?,
            y0: parameters.get(FALSE_NORTHING)?,
        })
    }

    fn false_origin(parameters: &Parameters) -> Result<Self, Error> {
        Ok(Self {
            lam0: parameters.get(LONGITUDE_OF_FALSE_ORIGIN)?,
            x0: parameters.get(EASTING_AT_FALSE_ORIGIN)?,
            y0: parameters.get(NORTHING_AT_FALSE_ORIGIN)?,
        })
    }
}

fn oblique_mercator(
    parameters: &Parameters,
    shape: &EllipsoidConstants,
    ellipsoid: &Ellipsoid,
    x0: f64,
    y0: f64,
) -> Result<EpsgMethodProjection, Error> {
    let phi0 = parameters.get(LATITUDE_OF_PROJECTION_CENTRE)?;
    let lonc = parameters.get(LONGITUDE_OF_PROJECTION_CENTRE)?;
    let alpha = parameters.get(AZIMUTH_AT_PROJECTION_CENTRE)?;
    let gamma = parameters.get(ANGLE_FROM_RECTIFIED_TO_SKEW_GRID)?;
    let k0 = parameters.scale_factor(SCALE_FACTOR_AT_PROJECTION_CENTRE)?;
    // conversion.cpp maps a 90 degree azimuth and skew angle to somerc, comparing in degrees
    let swiss =
        (alpha.to_degrees() - 90.0).abs() < 1e-4 && (gamma.to_degrees() - 90.0).abs() < 1e-4;
    if swiss {
        let origin = Origin { lam0: lonc, x0, y0 };
        let somerc = somerc::SwissObliqueMercator::new(shape, phi0, k0)?;
        return Ok(EpsgMethodProjection::new(
            ellipsoid, shape.a, origin, somerc,
        ));
    }
    let definition = omerc::ObliqueMercatorDefinition {
        phi0,
        k0,
        central_line: omerc::CentralLine::Azimuth {
            centre_longitude: lonc,
            azimuth: alpha,
            rectified_grid_angle: gamma,
            no_offset: parameters.method_code == 9812,
        },
        no_rotation: false,
    };
    let omerc = omerc::ObliqueMercator::new(shape, &definition)?;
    let origin = Origin {
        lam0: omerc.lam0,
        x0,
        y0,
    };
    Ok(EpsgMethodProjection::new(ellipsoid, shape.a, origin, omerc))
}

fn require_semi_major_axis(
    parameters: &Parameters,
    ellipsoid: &Ellipsoid,
    a: f64,
) -> Result<(), Error> {
    if (ellipsoid.a - a).abs() > 1e-3 {
        return Err(Error::ProjectionError(format!(
            "EPSG method {}: PROJ fixes the semi-major axis at {a} m, got {} m",
            parameters.method_code, ellipsoid.a
        )));
    }
    Ok(())
}

fn krovak(
    parameters: &Parameters,
    ellipsoid: &Ellipsoid,
    axes: krovak::KrovakAxes,
) -> Result<EpsgMethodProjection, Error> {
    require_semi_major_axis(parameters, ellipsoid, krovak::BESSEL_SEMI_MAJOR_AXIS)?;
    // conversion.cpp refuses any other cone axis or pseudo standard parallel, krovak.cpp hardcodes them
    let colatitude = parameters.get(COLATITUDE_OF_CONE_AXIS)?;
    if (colatitude.to_degrees() - 30.2881397).abs() > 1e-7 {
        return Err(parameters.unsupported_value(COLATITUDE_OF_CONE_AXIS, colatitude));
    }
    let pseudo_standard_parallel = parameters.get(LATITUDE_OF_PSEUDO_STANDARD_PARALLEL)?;
    if (pseudo_standard_parallel.to_degrees() - 78.5).abs() > 1e-8 {
        return Err(parameters.unsupported_value(
            LATITUDE_OF_PSEUDO_STANDARD_PARALLEL,
            pseudo_standard_parallel,
        ));
    }
    let origin = Origin {
        lam0: parameters.get(LONGITUDE_OF_ORIGIN)?,
        x0: parameters.get(FALSE_EASTING)?,
        y0: parameters.get(FALSE_NORTHING)?,
    };
    let phi0 = parameters.get(LATITUDE_OF_PROJECTION_CENTRE)?;
    let k0 = parameters.scale_factor(SCALE_FACTOR_ON_PSEUDO_STANDARD_PARALLEL)?;
    let projection = if matches!(parameters.method_code, 1042 | 1043) {
        krovak::Krovak::modified(phi0, k0, &origin, axes)?
    } else {
        krovak::Krovak::standard(phi0, k0, &origin, axes)?
    };
    Ok(EpsgMethodProjection::new(
        ellipsoid,
        krovak::BESSEL_SEMI_MAJOR_AXIS,
        origin,
        projection,
    ))
}

fn new_zealand_map_grid(
    parameters: &Parameters,
    ellipsoid: &Ellipsoid,
) -> Result<EpsgMethodProjection, Error> {
    require_semi_major_axis(parameters, ellipsoid, nzmg::SEMI_MAJOR_AXIS)?;
    // nzmg.cpp ignores the conversion's own origin, so any other origin is refused rather than dropped
    let given = [
        (
            LATITUDE_OF_NATURAL_ORIGIN,
            nzmg::LATITUDE_OF_ORIGIN_DEGREES.to_radians(),
            1e-12,
        ),
        (
            LONGITUDE_OF_NATURAL_ORIGIN,
            nzmg::LONGITUDE_OF_ORIGIN_DEGREES.to_radians(),
            1e-12,
        ),
        (FALSE_EASTING, nzmg::FALSE_EASTING, 1e-6),
        (FALSE_NORTHING, nzmg::FALSE_NORTHING, 1e-6),
    ];
    for (code, fixed, tolerance) in given {
        let value = parameters.get(code)?;
        if (value - fixed).abs() > tolerance {
            return Err(parameters.unsupported_value(code, value));
        }
    }
    Ok(options_without_epsg_method::new_zealand_map_grid(ellipsoid))
}

pub fn from_epsg_method(
    method_code: u32,
    parameters: &[(u32, f64)],
    ellipsoid: &Ellipsoid,
) -> Result<Box<dyn Projection + Send + Sync>, Error> {
    let projection =
        epsg_method_projection(method_code, parameters, ellipsoid)?.ok_or_else(|| {
            Error::ProjectionError(format!("EPSG method {method_code} is not implemented"))
        })?;
    Ok(Box::new(projection))
}

pub(crate) fn epsg_method_projection(
    method_code: u32,
    parameters: &[(u32, f64)],
    ellipsoid: &Ellipsoid,
) -> Result<Option<EpsgMethodProjection>, Error> {
    let p = Parameters {
        method_code,
        values: parameters,
    };
    let shape = EllipsoidConstants::from_ellipsoid(ellipsoid)?;
    let a = shape.a;
    let projection = match method_code {
        9807 | 1111 => {
            let tmerc = tmerc::TransverseMercator::new(
                &shape,
                p.get(LATITUDE_OF_NATURAL_ORIGIN)?,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
                TransverseMercatorAlgorithm::PoderEngsager,
            );
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, tmerc)
        }
        // conversion.cpp maps this to tmerc with +axis=wsu, which matches EPSG only with a zero false origin
        9808 => {
            p.require_zero(FALSE_EASTING)?;
            p.require_zero(FALSE_NORTHING)?;
            let tmerc = tmerc::TransverseMercator::new(
                &shape,
                p.get(LATITUDE_OF_NATURAL_ORIGIN)?,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
                TransverseMercatorAlgorithm::PoderEngsager,
            );
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, tmerc)
        }
        // tmerczoned.cpp ignores the latitude of natural origin
        9824 => {
            p.require_zero(LATITUDE_OF_NATURAL_ORIGIN)?;
            let zoned = tmerczoned::TransverseMercatorZoned::new(
                &shape,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
                p.get(ZONE_WIDTH)?,
            )?;
            let origin = Origin {
                lam0: p.get(INITIAL_LONGITUDE)?,
                x0: p.get(FALSE_EASTING)?,
                y0: p.get(FALSE_NORTHING)?,
            };
            EpsgMethodProjection::new(ellipsoid, a, origin, zoned)
        }
        9801 => {
            let phi1 = p.get(LATITUDE_OF_NATURAL_ORIGIN)?;
            let lcc = lcc::LambertConformalConic::new(
                &shape,
                phi1,
                phi1,
                phi1,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, lcc)
        }
        1102 => {
            let phi1 = p.get(LATITUDE_OF_NATURAL_ORIGIN)?;
            let lcc = lcc::LambertConformalConic::new(
                &shape,
                p.get(LATITUDE_OF_FALSE_ORIGIN)?,
                phi1,
                phi1,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::false_origin(&p)?, lcc)
        }
        // conversion.cpp maps the Belgian variant to plain lcc and marks it FIXME
        9802 | 9803 | 1051 => {
            let k0 = if method_code == 1051 {
                p.scale_factor(ELLIPSOID_SCALING_FACTOR)?
            } else {
                1.0
            };
            let lcc = lcc::LambertConformalConic::new(
                &shape,
                p.get(LATITUDE_OF_FALSE_ORIGIN)?,
                p.get(LATITUDE_OF_FIRST_STANDARD_PARALLEL)?,
                p.get(LATITUDE_OF_SECOND_STANDARD_PARALLEL)?,
                k0,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::false_origin(&p)?, lcc)
        }
        9822 => {
            let aea = aea::AlbersEqualArea::new(
                &shape,
                p.get(LATITUDE_OF_FALSE_ORIGIN)?,
                p.get(LATITUDE_OF_FIRST_STANDARD_PARALLEL)?,
                p.get(LATITUDE_OF_SECOND_STANDARD_PARALLEL)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::false_origin(&p)?, aea)
        }
        // parammappings.cpp maps the modified variant to the exact azimuthal equidistant too
        1125 | 9832 => {
            let aeqd = aeqd::AzimuthalEquidistant::new(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?)?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, aeqd)
        }
        9831 => {
            let guam =
                aeqd::AzimuthalEquidistant::guam(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?)?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, guam)
        }
        9806 => {
            let cass = cass::CassiniSoldner::new(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?);
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, cass)
        }
        9833 => {
            let cass = cass::CassiniSoldner::hyperbolic(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?);
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, cass)
        }
        9809 => {
            let sterea = sterea::ObliqueStereographic::new(
                &shape,
                p.get(LATITUDE_OF_NATURAL_ORIGIN)?,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, sterea)
        }
        // stere.cpp puts the true-scale latitude on the pole when lat_ts is absent
        9810 => {
            let stere = stere::Stereographic::new(
                &shape,
                p.get(LATITUDE_OF_NATURAL_ORIGIN)?,
                FRAC_PI_2,
                p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?,
            );
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, stere)
        }
        // conversion.cpp puts the origin on the pole on the standard parallel's side
        9829 => {
            let lat_ts = p.get(LATITUDE_OF_STANDARD_PARALLEL)?;
            let phi0 = if lat_ts >= 0.0 { FRAC_PI_2 } else { -FRAC_PI_2 };
            let stere = stere::Stereographic::new(&shape, phi0, lat_ts, 1.0);
            let origin = Origin {
                lam0: p.get(LONGITUDE_OF_ORIGIN)?,
                x0: p.get(FALSE_EASTING)?,
                y0: p.get(FALSE_NORTHING)?,
            };
            EpsgMethodProjection::new(ellipsoid, a, origin, stere)
        }
        9812 => oblique_mercator(
            &p,
            &shape,
            ellipsoid,
            p.get(FALSE_EASTING)?,
            p.get(FALSE_NORTHING)?,
        )?,
        9815 => oblique_mercator(
            &p,
            &shape,
            ellipsoid,
            p.get(EASTING_AT_PROJECTION_CENTRE)?,
            p.get(NORTHING_AT_PROJECTION_CENTRE)?,
        )?,
        9820 => {
            let laea =
                laea::LambertAzimuthalEqualArea::new(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?)?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, laea)
        }
        1027 => {
            let sphere = shape.authalic_sphere()?;
            let laea =
                laea::LambertAzimuthalEqualArea::new(&sphere, p.get(LATITUDE_OF_NATURAL_ORIGIN)?)?;
            EpsgMethodProjection::new(ellipsoid, sphere.a, Origin::natural(&p)?, laea)
        }
        // conversion.cpp refuses a non-zero latitude of natural origin for Mercator
        9804 => {
            p.require_zero(LATITUDE_OF_NATURAL_ORIGIN)?;
            let merc =
                merc::Mercator::with_scale(&shape, p.scale_factor(SCALE_FACTOR_AT_NATURAL_ORIGIN)?);
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, merc)
        }
        9805 => {
            let merc = merc::Mercator::with_standard_parallel(
                &shape,
                p.get(LATITUDE_OF_FIRST_STANDARD_PARALLEL)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, merc)
        }
        1024 => {
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, merc::Mercator::web())
        }
        9819 | 1041 | 1042 | 1043 => krovak(&p, ellipsoid, krovak::KrovakAxes::EastingNorthing)?,
        9818 => {
            let poly = poly::Polyconic::new(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?);
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, poly)
        }
        9813 => {
            let labrd = labrd::Laborde::new(
                &shape,
                p.get(LATITUDE_OF_PROJECTION_CENTRE)?,
                p.get(AZIMUTH_AT_PROJECTION_CENTRE)?,
                p.scale_factor(SCALE_FACTOR_AT_PROJECTION_CENTRE)?,
            )?;
            let origin = Origin {
                lam0: p.get(LONGITUDE_OF_PROJECTION_CENTRE)?,
                x0: p.get(FALSE_EASTING)?,
                y0: p.get(FALSE_NORTHING)?,
            };
            EpsgMethodProjection::new(ellipsoid, a, origin, labrd)
        }
        9811 => new_zealand_map_grid(&p, ellipsoid)?,
        9835 => {
            let cea = cea::CylindricalEqualArea::new(
                &shape,
                p.get(LATITUDE_OF_FIRST_STANDARD_PARALLEL)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, cea)
        }
        9834 => {
            let sphere = shape.authalic_sphere()?;
            let cea = cea::CylindricalEqualArea::new(
                &sphere,
                p.get(LATITUDE_OF_FIRST_STANDARD_PARALLEL)?,
            )?;
            EpsgMethodProjection::new(ellipsoid, sphere.a, Origin::natural(&p)?, cea)
        }
        // EPSG's method has no latitude of origin, PROJ's mapping adds one, and eqc.cpp defaults lat_0 to zero
        1028 | 1029 => {
            let latitude_of_origin = parameters
                .iter()
                .find(|(code, _)| *code == LATITUDE_OF_NATURAL_ORIGIN)
                .map_or(0.0, |(_, value)| *value);
            let eqc = eqc::EquidistantCylindrical::new(
                &shape,
                p.get(LATITUDE_OF_FIRST_STANDARD_PARALLEL)?,
                latitude_of_origin,
            )?;
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, eqc)
        }
        1078 => EpsgMethodProjection::new(
            ellipsoid,
            a,
            Origin::natural(&p)?,
            eqearth::EqualEarth::new(&shape),
        ),
        9840 => {
            let ortho =
                ortho::Orthographic::new(&shape, p.get(LATITUDE_OF_NATURAL_ORIGIN)?, 0.0, 1.0);
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, ortho)
        }
        1130 => {
            let ortho = ortho::Orthographic::new(
                &shape,
                p.get(LATITUDE_OF_PROJECTION_CENTRE)?,
                p.get(AZIMUTH_AT_PROJECTION_CENTRE)?,
                p.scale_factor(SCALE_FACTOR_AT_PROJECTION_CENTRE)?,
            );
            let origin = Origin {
                lam0: p.get(LONGITUDE_OF_PROJECTION_CENTRE)?,
                x0: p.get(EASTING_AT_PROJECTION_CENTRE)?,
                y0: p.get(NORTHING_AT_PROJECTION_CENTRE)?,
            };
            EpsgMethodProjection::new(ellipsoid, a, origin, ortho)
        }
        1052 => {
            let col_urban = col_urban::ColombiaUrban::new(
                &shape,
                p.get(LATITUDE_OF_NATURAL_ORIGIN)?,
                p.get(PROJECTION_PLANE_ORIGIN_HEIGHT)?,
            );
            EpsgMethodProjection::new(ellipsoid, a, Origin::natural(&p)?, col_urban)
        }
        // PROJ 9.9.0 has no projection for these and refuses to export them to a PROJ string
        9816 | 9817 | 9826 | 9828 | 9830 => {
            return Err(Error::ProjectionError(format!(
                "EPSG method {method_code} has no PROJ implementation"
            )));
        }
        _ => return Ok(None),
    };
    Ok(Some(projection))
}
