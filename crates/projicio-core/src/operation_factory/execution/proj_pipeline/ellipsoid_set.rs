// adapted from PROJ src/ell_set.cpp (pj_ellipsoid, ellps_ellps, ellps_size, ellps_shape, ellps_spherification, pj_calc_ellipsoid_params), src/datum_set.cpp and src/datums.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{
    NotExecutable, NotExecutableKind, PARAMETERS_SUPPRESSING_DEFAULT_ELLIPSOID, PipelineStep,
    parsed_number, refused, refused_with,
};
use crate::iso19111::{dmstor, proj_named_ellipsoid};
use crate::{Ellipsoid, ProjErrorCode};

// datums.cpp pj_datums, with the ellps= parameter datum_set.cpp appends for each datum
const DATUM_ELLIPSOIDS: [(&str, &str); 10] = [
    ("WGS84", "WGS84"),
    ("GGRS87", "GRS80"),
    ("NAD83", "GRS80"),
    ("NAD27", "clrk66"),
    ("potsdam", "bessel"),
    ("carthage", "clrk80ign"),
    ("hermannskogel", "bessel"),
    ("ire65", "mod_airy"),
    ("nzgd49", "intl"),
    ("OSGB36", "airy"),
];

const SHAPE_PARAMETERS: [&str; 5] = ["rf", "f", "es", "e", "b"];

pub(super) const SPHERIFICATION_PARAMETERS: [&str; 8] = [
    "R_A", "R_V", "R_a", "R_g", "R_h", "R_lat_a", "R_lat_g", "R_C",
];

#[derive(Clone, Copy)]
struct EllipsoidFields {
    // ell_set.cpp marks a PJ field it has not set yet with zero
    a: f64,
    es: f64,
    e: f64,
    f: f64,
    b: f64,
}

fn major_axis(step: &PipelineStep, key: &str, text: &str) -> Result<f64, NotExecutable> {
    let a = parsed_number(step, key, text)?;
    if a <= 0.0 || a == f64::INFINITY {
        return Err(refused(step, "Invalid value for major axis"));
    }
    Ok(a)
}

fn ellipsoid_name(step: &PipelineStep) -> Result<Option<&str>, NotExecutable> {
    let datum_ellipsoid = match step.value("datum") {
        Some(datum) => {
            let (_, name) = DATUM_ELLIPSOIDS
                .iter()
                .find(|(datum_name, _)| *datum_name == datum)
                .ok_or_else(|| refused(step, "Unknown value for datum"))?;
            Some(*name)
        }
        None => None,
    };
    let defaulted = !PARAMETERS_SUPPRESSING_DEFAULT_ELLIPSOID
        .iter()
        .any(|key| step.has(key));
    // datum_set.cpp appends the datum's ellps= after the step's own parameters, and init.cpp appends ellps=GRS80 to a step without ellipsoid parameters
    Ok(step
        .value("ellps")
        .or(datum_ellipsoid)
        .or(defaulted.then_some("GRS80")))
}

fn shaped(step: &PipelineStep, fields: EllipsoidFields) -> Result<EllipsoidFields, NotExecutable> {
    // ell_set.cpp ellps_shape
    let given = SHAPE_PARAMETERS
        .iter()
        .find_map(|key| step.value(key).map(|text| (*key, text)));
    let Some((key, text)) = given else {
        // ell_set.cpp keeps the shape ellps= gives, and makes a sphere when there is none
        if fields.es != 0.0 {
            return Ok(fields);
        }
        return Ok(EllipsoidFields {
            es: 0.0,
            f: 0.0,
            b: fields.a,
            ..fields
        });
    };
    let value = parsed_number(step, key, text)?;
    let a = fields.a;
    let shape = match key {
        "rf" => {
            if value <= 0.0 || value == f64::INFINITY {
                return Err(refused(step, "Invalid value for rf. Should be > 0"));
            }
            let f = 1.0 / value;
            EllipsoidFields {
                a,
                es: 2.0 * f - f * f,
                e: 0.0,
                f,
                b: 0.0,
            }
        }
        "f" => {
            if value < 0.0 || value == f64::INFINITY {
                return Err(refused(step, "Invalid value for f. Should be >= 0"));
            }
            EllipsoidFields {
                a,
                es: 2.0 * value - value * value,
                e: 0.0,
                f: value,
                b: 0.0,
            }
        }
        "es" => {
            if !(0.0..1.0).contains(&value) {
                return Err(refused(
                    step,
                    "Invalid value for es. Should be in [0,1[ range",
                ));
            }
            EllipsoidFields {
                a,
                es: value,
                e: 0.0,
                f: 0.0,
                b: 0.0,
            }
        }
        "e" => {
            if !(0.0..1.0).contains(&value) {
                return Err(refused(
                    step,
                    "Invalid value for e. Should be in [0,1[ range",
                ));
            }
            EllipsoidFields {
                a,
                es: value * value,
                e: value,
                f: 0.0,
                b: 0.0,
            }
        }
        _ => {
            if value <= 0.0 || value == f64::INFINITY {
                return Err(refused(step, "Invalid value for b. Should be > 0"));
            }
            // ell_set.cpp leaves es and f at zero when b equals a
            let f = if value == a { 0.0 } else { (a - value) / a };
            EllipsoidFields {
                a,
                es: 2.0 * f - f * f,
                e: 0.0,
                f,
                b: value,
            }
        }
    };
    if shape.es.is_nan() || shape.es < 0.0 {
        return Err(refused(step, "Invalid eccentricity"));
    }
    Ok(shape)
}

fn calculated(
    step: &PipelineStep,
    fields: EllipsoidFields,
) -> Result<EllipsoidFields, NotExecutable> {
    // ell_set.cpp pj_calc_ellipsoid_params, for the fields projicio's Ellipsoid keeps
    let e = if fields.e == 0.0 {
        fields.es.sqrt()
    } else {
        fields.e
    };
    let f = if fields.f == 0.0 {
        1.0 - e.asin().cos()
    } else {
        fields.f
    };
    if !(0.0..1.0).contains(&f) || fields.es == 1.0 {
        return Err(refused(step, "Invalid eccentricity"));
    }
    let b = if fields.b == 0.0 {
        (1.0 - f) * fields.a
    } else {
        fields.b
    };
    Ok(EllipsoidFields { e, f, b, ..fields })
}

fn spherified(step: &PipelineStep, fields: EllipsoidFields) -> Result<Ellipsoid, NotExecutable> {
    // ell_set.cpp ellps_spherification
    const SIXTH: f64 = 1.0 / 6.0;
    const RA4: f64 = 17.0 / 360.0;
    const RA6: f64 = 67.0 / 3024.0;
    const RV4: f64 = 5.0 / 72.0;
    const RV6: f64 = 55.0 / 1296.0;
    let EllipsoidFields { a, es, b, f, .. } = fields;
    let given = SPHERIFICATION_PARAMETERS
        .iter()
        .find_map(|key| step.value(key).map(|text| (*key, text)));
    let Some((key, text)) = given else {
        return Ok(Ellipsoid::new(a, f));
    };
    let radius = match key {
        "R_A" => a * (1.0 - es * (SIXTH + es * (RA4 + es * RA6))),
        "R_V" => a * (1.0 - es * (SIXTH + es * (RV4 + es * RV6))),
        "R_a" => (a + b) / 2.0,
        "R_g" => (a * b).sqrt(),
        "R_h" => {
            if a + b == 0.0 {
                return Err(refused_with(
                    step,
                    ProjErrorCode::CoordTransfmOutsideProjectionDomain,
                    "R_h of an ellipsoid whose axes sum to zero",
                ));
            }
            (2.0 * a * b) / (a + b)
        }
        "R_lat_a" | "R_lat_g" => {
            // dmstor.cpp reads zero from a flag without a value, and HUGE_VAL from what it cannot read
            let latitude = dmstor(text).map_or(f64::INFINITY, |(radians, _)| radians);
            if latitude.abs() > FRAC_PI_2 {
                return Err(refused(
                    step,
                    "Invalid value for lat_g. |lat_g| should be <= 90°",
                ));
            }
            let sin_latitude = latitude.sin();
            let t = 1.0 - es * sin_latitude * sin_latitude;
            if t == 0.0 {
                return Err(refused(step, "Invalid eccentricity"));
            }
            if key == "R_lat_a" {
                a * ((1.0 - es + t) / (2.0 * t * t.sqrt()))
            } else {
                a * ((1.0 - es).sqrt() / t)
            }
        }
        // ell_set.cpp runs before init.cpp reads lat_0, so R_C takes the conformal sphere at a zero phi0
        _ => a * (1.0 - es).sqrt(),
    };
    if radius <= 0.0 {
        return Err(refused(step, "Invalid or missing major axis"));
    }
    Ok(Ellipsoid::new(radius, 0.0))
}

fn replaced_ellipsoid(
    step: &PipelineStep,
    name: Option<&str>,
    held: Option<Ellipsoid>,
) -> Result<Ellipsoid, NotExecutable> {
    // ell_set.cpp pj_ellipsoid on a PJ holding the ellipsoid of an earlier call, where +R overrules every other ellipsoid parameter
    if let Some(text) = step.value("R") {
        return Ok(Ellipsoid::new(major_axis(step, "R", text)?, 0.0));
    }
    let named = name
        .map(|name| {
            proj_named_ellipsoid(name)
                .ok_or_else(|| refused(step, &format!("Unrecognized value for +ellps: {name}")))
        })
        .transpose()?;
    // ell_set.cpp ellps_ellps replaces the held ellipsoid with the named one, and ellps_size and ellps_shape keep what neither parameter changes
    let start = named.or(held);
    let a = match step.value("a") {
        Some(text) => major_axis(step, "a", text)?,
        None => start.map(|start| start.a).ok_or_else(|| {
            refused_with(
                step,
                ProjErrorCode::InvalidOpMissingArg,
                "Major axis not given",
            )
        })?,
    };
    let f = start.map_or(0.0, |start| start.f);
    let fields = EllipsoidFields {
        a,
        es: 2.0 * f - f * f,
        e: 0.0,
        f,
        b: 0.0,
    };
    let fields = calculated(step, shaped(step, fields)?)?;
    spherified(step, fields)
}

pub(super) fn step_ellipsoid(step: &PipelineStep) -> Result<Ellipsoid, NotExecutable> {
    replaced_ellipsoid(step, ellipsoid_name(step)?, None)
}

fn unless_refused(
    ellipsoid: Result<Ellipsoid, NotExecutable>,
    fallback: Ellipsoid,
) -> Result<Ellipsoid, NotExecutable> {
    match ellipsoid {
        Err(NotExecutable {
            kind: NotExecutableKind::Refused(_),
            ..
        }) => Ok(fallback),
        other => other,
    }
}

pub(super) fn pipeline_ellipsoid(
    every_parameter: &PipelineStep,
    global_parameters: &PipelineStep,
) -> Result<Ellipsoid, NotExecutable> {
    // init.cpp reads a pipeline's ellipsoid from every parameter, without a datum or a default ellps=GRS80, and gives WGS 84 where pj_ellipsoid fails
    let initial = unless_refused(
        replaced_ellipsoid(every_parameter, every_parameter.value("ellps"), None),
        Ellipsoid::WGS84,
    )?;
    // pipeline.cpp set_ellipsoid runs pj_ellipsoid again over the parameters before the first +step, and gives GRS80 where it fails
    unless_refused(
        replaced_ellipsoid(
            global_parameters,
            global_parameters.value("ellps"),
            Some(initial),
        ),
        Ellipsoid::GRS80,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso19111::proj_pipeline::parse_pipeline;

    fn ellipsoid_of(text: &str) -> Option<Ellipsoid> {
        let steps = parse_pipeline(text).unwrap();
        step_ellipsoid(&steps[0]).ok()
    }

    #[test]
    fn datum_ellipsoid_applies_only_without_a_step_ellps() {
        assert_eq!(
            ellipsoid_of("+proj=cart +datum=potsdam"),
            proj_named_ellipsoid("bessel")
        );
        assert_eq!(
            ellipsoid_of("+proj=cart +datum=potsdam +ellps=GRS80"),
            proj_named_ellipsoid("GRS80")
        );
        assert_eq!(ellipsoid_of("+proj=cart +datum=unknown"), None);
    }

    #[test]
    fn pipeline_ellipsoid_comes_from_before_the_first_step_then_from_the_steps_then_wgs84() {
        // proj990.sh gie measures the deviation of 10 51 from 10 50 on clrk66, intl, WGS 84 and clrk66 for these, 111238981.661, 111242712.052, 111238680.860 and 111238981.661 mm
        let ellipsoid = |text: &str| {
            crate::operation_factory::ProjPipeline::new(text)
                .unwrap()
                .ellipsoid()
        };
        assert_eq!(
            Some(ellipsoid(
                "+proj=pipeline +ellps=clrk66 +step +proj=latlong +ellps=intl"
            )),
            proj_named_ellipsoid("clrk66")
        );
        assert_eq!(
            Some(ellipsoid(
                "+proj=pipeline +datum=NAD27 +step +proj=latlong +ellps=intl +step +proj=noop"
            )),
            proj_named_ellipsoid("intl")
        );
        assert_eq!(
            ellipsoid("+proj=pipeline +datum=NAD27 +step +proj=latlong +step +proj=noop"),
            Ellipsoid::WGS84
        );
        assert_eq!(
            Some(ellipsoid("+proj=latlong +datum=NAD27")),
            proj_named_ellipsoid("clrk66")
        );
    }

    fn pipeline_ellipsoid_of(text: &str) -> Ellipsoid {
        crate::operation_factory::ProjPipeline::new(text)
            .unwrap()
            .ellipsoid()
    }

    #[test]
    fn pipeline_parameters_before_the_first_step_reshape_the_ellipsoid_of_every_parameter() {
        // proj990.sh gie measures the deviation of 10 51 from 10 50 as 111242712.052 mm for +proj=pipeline +ellps=intl +step +proj=latlong +R=6400000, 111195051.978 mm for +proj=pipeline +R_A +step +proj=latlong and 111620462.132 mm for +proj=pipeline +rf=300 +step +proj=latlong +R=6400000
        assert_eq!(
            Some(pipeline_ellipsoid_of(
                "+proj=pipeline +ellps=intl +step +proj=latlong +R=6400000"
            )),
            proj_named_ellipsoid("intl")
        );
        let authalic = pipeline_ellipsoid_of("+proj=pipeline +R_A +step +proj=latlong");
        assert_eq!(authalic.f, 0.0);
        let one_degree_millimetres = authalic.a * 1.0_f64.to_radians() * 1000.0;
        assert!(
            (one_degree_millimetres - 111_195_051.978).abs() < 1e-3,
            "{authalic:?}"
        );
        assert_eq!(
            pipeline_ellipsoid_of("+proj=pipeline +rf=300 +step +proj=latlong +R=6400000"),
            Ellipsoid::new(6_400_000.0, 1.0 / 300.0)
        );
    }

    #[test]
    fn invalid_ellipsoid_across_pipeline_steps_runs_on_wgs84() {
        // proj990.sh gie measures the deviation of 10 51 from 10 50 as 111238680.860 mm, WGS 84's, for +proj=pipeline +step +proj=latlong +ellps=intl +step +proj=affine +rf=0.5, and cct prints 10 50 0 at 10 50 0
        let pipeline = crate::operation_factory::ProjPipeline::new(
            "+proj=pipeline +step +proj=latlong +ellps=intl +step +proj=affine +rf=0.5",
        )
        .unwrap();
        assert_eq!(pipeline.ellipsoid(), Ellipsoid::WGS84);
        let point = [10.0_f64.to_radians(), 50.0_f64.to_radians(), 0.0, 0.0];
        assert_eq!(pipeline.forward(point).unwrap(), point);
    }
}
