// adapted from PROJ src/init.cpp (pj_init_ctx_with_allow_init_epsg), src/iso19111/io.cpp (PROJStringParser::Private::buildProjectedCRS), src/projections/tmerc.cpp, src/projections/stere.cpp and src/projections/omerc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::{
    CoordinateUnits, NotExecutable, StepOperation, StepOperator, degrees_in_radians, number,
    refused, step_ellipsoid, with_over_of_step,
};
use crate::iso19111::dmstor;
use crate::iso19111::proj_pipeline::PipelineStep;
use crate::operation_factory::execution::utm_central_meridian;
use crate::projection::epsg_method::math::adjlon;
use crate::projection::epsg_method::options_without_epsg_method::{
    CentralLine, ObliqueMercatorDefinition, TransverseMercatorAlgorithm, oblique_mercator,
    oblique_mercator_classic, stereographic, transverse_mercator, transverse_mercator_classic,
};
use crate::projection::epsg_method::{ClassicProjection, EpsgMethodProjection, LambdaPhi, Origin};
use crate::{Ellipsoid, Error};

// init.cpp's lam0, phi0, x0, y0 and k0, which every projection reads
struct OriginAndScale {
    lam0: f64,
    phi0: f64,
    x0: f64,
    y0: f64,
    k0: f64,
}

impl OriginAndScale {
    fn origin(&self) -> Origin {
        Origin {
            lam0: self.lam0,
            x0: self.x0,
            y0: self.y0,
        }
    }
}

fn origin_and_scale(step: &PipelineStep) -> Result<OriginAndScale, NotExecutable> {
    let phi0 = degrees_in_radians(step, "lat_0")?.unwrap_or(0.0);
    if phi0.abs() > FRAC_PI_2 {
        return Err(refused(
            step,
            "Invalid value for lat_0: |lat_0| should be <= 90°",
        ));
    }
    let k0 = match number(step, "k_0")? {
        Some(k0) => k0,
        None => number(step, "k")?.unwrap_or(1.0),
    };
    if k0 <= 0.0 {
        return Err(refused(step, "Invalid value for k/k_0: it should be > 0"));
    }
    Ok(OriginAndScale {
        lam0: degrees_in_radians(step, "lon_0")?.unwrap_or(0.0),
        phi0,
        x0: number(step, "x_0")?.unwrap_or(0.0),
        y0: number(step, "y_0")?.unwrap_or(0.0),
        k0,
    })
}

fn projection_step(
    step: &PipelineStep,
    projection: Result<EpsgMethodProjection, Error>,
) -> Result<StepOperator, NotExecutable> {
    // PROJ's setup of these projections refuses the same parameters
    let projection = projection.map_err(|error| refused(step, &error.to_string()))?;
    Ok(StepOperator {
        operation: StepOperation::Projection(Box::new(with_over_of_step(step, projection)?)),
        left: CoordinateUnits::Radians,
        right: CoordinateUnits::Projected,
    })
}

pub(super) fn chooses_transverse_mercator_algorithm(step: &PipelineStep) -> bool {
    // the EPSG Transverse Mercator conversion io.cpp reads carries neither +approx nor +algo
    step.has("approx") || step.has("algo")
}

fn transverse_mercator_algorithm(
    step: &PipelineStep,
) -> Result<TransverseMercatorAlgorithm, NotExecutable> {
    // tmerc.cpp getAlgoFromParams, with proj.ini's tmerc_default_algo of poder_engsager
    if step.has("approx") {
        return Ok(TransverseMercatorAlgorithm::EvendenSnyder);
    }
    match step.value("algo") {
        None | Some("poder_engsager") => Ok(TransverseMercatorAlgorithm::PoderEngsager),
        Some("evenden_snyder") => Ok(TransverseMercatorAlgorithm::EvendenSnyder),
        Some("auto") => Ok(TransverseMercatorAlgorithm::Auto),
        Some(_) => Err(refused(step, "Invalid value for algo")),
    }
}

fn utm_origin_and_scale(
    step: &PipelineStep,
    ellipsoid: &Ellipsoid,
    given: &OriginAndScale,
) -> Result<OriginAndScale, NotExecutable> {
    // tmerc.cpp's utm setup, which replaces the origin and scale factor the step gives
    if ellipsoid.f == 0.0 {
        return Err(refused(
            step,
            "Invalid value for eccentricity: it should not be zero",
        ));
    }
    if !(-1000.0..=1000.0).contains(&given.lam0) {
        return Err(refused(step, "Invalid value for lon_0"));
    }
    let zone_index = match step.value("zone") {
        Some(text) => {
            // param.cpp reads an integer only from digits
            let zone = text
                .parse::<i64>()
                .ok()
                .filter(|_| text.bytes().all(|byte| byte.is_ascii_digit()))
                .filter(|zone| (1..=60).contains(zone))
                .ok_or_else(|| refused(step, "Invalid value for zone"))?;
            zone - 1
        }
        None => (((adjlon(given.lam0) + PI) * 30.0 / PI).floor() as i64).clamp(0, 59),
    };
    Ok(OriginAndScale {
        lam0: utm_central_meridian(zone_index),
        phi0: 0.0,
        x0: 500_000.0,
        y0: if step.has("south") { 10_000_000.0 } else { 0.0 },
        k0: 0.9996,
    })
}

struct TransverseMercatorSetup {
    ellipsoid: Ellipsoid,
    algorithm: TransverseMercatorAlgorithm,
    origin_and_scale: OriginAndScale,
}

fn transverse_mercator_setup(
    step: &PipelineStep,
) -> Result<TransverseMercatorSetup, NotExecutable> {
    let ellipsoid = step_ellipsoid(step)?;
    let algorithm = transverse_mercator_algorithm(step)?;
    let given = origin_and_scale(step)?;
    let origin_and_scale = if step.name == "utm" {
        utm_origin_and_scale(step, &ellipsoid, &given)?
    } else {
        given
    };
    Ok(TransverseMercatorSetup {
        ellipsoid,
        algorithm,
        origin_and_scale,
    })
}

pub(super) fn transverse_mercator_step(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let setup = transverse_mercator_setup(step)?;
    let origin_and_scale = &setup.origin_and_scale;
    let projection = transverse_mercator(
        origin_and_scale.phi0,
        origin_and_scale.k0,
        origin_and_scale.origin(),
        setup.algorithm,
        &setup.ellipsoid,
    );
    projection_step(step, projection)
}

pub(super) fn transverse_mercator_link(
    step: &PipelineStep,
) -> Result<Box<dyn ClassicProjection + Send + Sync>, NotExecutable> {
    let setup = transverse_mercator_setup(step)?;
    transverse_mercator_classic(
        setup.origin_and_scale.phi0,
        setup.origin_and_scale.k0,
        setup.algorithm,
        &setup.ellipsoid,
    )
    .map_err(|error| refused(step, &error.to_string()))
}

pub(super) fn is_polar_stereographic(step: &PipelineStep) -> bool {
    // io.cpp buildProjectedCRS reads stere as an EPSG polar stereographic only with lat_0 on a pole, and as a Stereographic with no EPSG code otherwise
    step.value("lat_0")
        .and_then(dmstor)
        .is_some_and(|(radians, _)| (radians.to_degrees().abs() - 90.0).abs() < 1e-10)
}

pub(super) fn stereographic_step(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let setup = origin_and_scale(step)?;
    // stere.cpp puts the latitude of true scale on the pole without +lat_ts
    let latitude_of_true_scale = degrees_in_radians(step, "lat_ts")?.unwrap_or(FRAC_PI_2);
    let projection = stereographic(
        setup.phi0,
        latitude_of_true_scale,
        setup.k0,
        setup.origin(),
        &step_ellipsoid(step)?,
    );
    projection_step(step, projection)
}

pub(super) fn is_oblique_mercator_without_epsg_method(step: &PipelineStep) -> bool {
    // io.cpp buildProjectedCRS keeps omerc in a Hotine variant only given +alpha, and maps +no_rot to no EPSG method
    step.has("no_rot") || !step.has("alpha")
}

fn oblique_mercator_definition(
    step: &PipelineStep,
    setup: &OriginAndScale,
) -> Result<ObliqueMercatorDefinition, NotExecutable> {
    let angle = |key: &str| degrees_in_radians(step, key);
    // omerc.cpp marks +no_off and its older spelling +no_uoff alike
    let no_offset = step.has("no_off") || step.has("no_uoff");
    let central_line = match (angle("alpha")?, angle("gamma")?) {
        (Some(azimuth), rectified_grid_angle) => CentralLine::Azimuth {
            centre_longitude: angle("lonc")?.unwrap_or(0.0),
            azimuth,
            rectified_grid_angle: rectified_grid_angle.unwrap_or(azimuth),
            no_offset,
        },
        (None, Some(rectified_grid_angle)) => CentralLine::RectifiedGridAngle {
            centre_longitude: angle("lonc")?.unwrap_or(0.0),
            angle: rectified_grid_angle,
            no_offset,
        },
        (None, None) => {
            let point =
                |longitude_key: &str, latitude_key: &str| -> Result<LambdaPhi, NotExecutable> {
                    Ok(LambdaPhi {
                        lambda: angle(longitude_key)?.unwrap_or(0.0),
                        phi: angle(latitude_key)?.unwrap_or(0.0),
                    })
                };
            CentralLine::TwoPoints {
                first: point("lon_1", "lat_1")?,
                second: point("lon_2", "lat_2")?,
            }
        }
    };
    Ok(ObliqueMercatorDefinition {
        phi0: setup.phi0,
        k0: setup.k0,
        central_line,
        no_rotation: step.has("no_rot"),
    })
}

pub(super) fn oblique_mercator_step(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let setup = origin_and_scale(step)?;
    let definition = oblique_mercator_definition(step, &setup)?;
    let projection = oblique_mercator(&definition, setup.x0, setup.y0, &step_ellipsoid(step)?);
    projection_step(step, projection)
}

pub(super) fn oblique_mercator_link(
    step: &PipelineStep,
) -> Result<Box<dyn ClassicProjection + Send + Sync>, NotExecutable> {
    let definition = oblique_mercator_definition(step, &origin_and_scale(step)?)?;
    oblique_mercator_classic(&definition, &step_ellipsoid(step)?)
        .map_err(|error| refused(step, &error.to_string()))
}
