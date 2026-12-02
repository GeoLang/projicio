// adapted from PROJ src/init.cpp (pj_init_ctx_with_allow_init_epsg), src/param.cpp (pj_param), src/fwd.cpp (pj_fwd4d, fwd_finalize), src/inv.cpp (pj_inv4d, inv_prepare) and src/pj_list.h (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::epsg_method::math::outside_domain;
use super::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::iso19111::dmstor;
use crate::iso19111::proj_pipeline::StepParameter;
use crate::{Coord, Ellipsoid, Error};

mod eck1;
mod eck2;
mod eck3;
mod eck4;
mod eck5;
mod gall;
mod gn_sinu;
mod hammer;
mod loxim;
mod mill;
mod mod_ster;
mod moll;
mod natearth;
mod natearth2;
mod oea;
mod robin;
mod tcea;
mod urmfps;
mod wag2;
mod wag3;
mod wag7;
mod wink1;
mod wink2;

pub(crate) enum SetupError {
    // PROJ refuses the definition, as PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE or PROJ_ERR_INVALID_OP_MISSING_ARG
    Refused(String),
    // PROJ runs the definition and projicio does not
    Unported(String),
}

pub(crate) struct ProjectionParameters<'a> {
    parameters: &'a [StepParameter],
}

impl<'a> ProjectionParameters<'a> {
    pub(crate) fn new(parameters: &'a [StepParameter]) -> Self {
        Self { parameters }
    }

    fn value(&self, key: &str) -> Option<&'a str> {
        // param.cpp pj_param_exists reads the first parameter of a key
        self.parameters
            .iter()
            .find(|parameter| parameter.key == key)
            .map(|parameter| parameter.value.as_str())
    }

    fn has(&self, key: &str) -> bool {
        self.value(key).is_some()
    }

    fn number(&self, key: &str) -> Result<f64, SetupError> {
        // pj_param gives 0 for a key that is absent
        let Some(text) = self.value(key) else {
            return Ok(0.0);
        };
        text.parse()
            .map_err(|_| SetupError::Unported(format!("+{key}={text} is not a number")))
    }

    fn radians(&self, key: &str) -> Result<f64, SetupError> {
        // pj_param reads an angle in degrees, minutes and seconds with dmstor.cpp
        let Some(text) = self.value(key) else {
            return Ok(0.0);
        };
        dmstor(text)
            .map(|(radians, _)| radians)
            .ok_or_else(|| SetupError::Refused(format!("Invalid value for {key}")))
    }

    pub(crate) fn flag(&self, key: &str) -> Result<bool, SetupError> {
        // pj_param reads a key without a value, or a value starting with T or t, as true and one starting with F or f as false
        match self.value(key).map(|text| text.chars().next()) {
            None => Ok(false),
            Some(None | Some('T' | 't')) => Ok(true),
            Some(Some('F' | 'f')) => Ok(false),
            Some(Some(_)) => Err(SetupError::Refused(format!("Invalid value for {key}"))),
        }
    }
}

struct ProjectionSetup<'a> {
    parameters: ProjectionParameters<'a>,
    ellipsoid: EllipsoidConstants,
    lam0: f64,
    phi0: f64,
    k0: f64,
    x0: f64,
    y0: f64,
    over: bool,
}

impl ProjectionSetup<'_> {
    fn projection(
        &self,
        projection: impl ClassicProjection + Send + Sync + 'static,
    ) -> ProjNamedProjection {
        ProjNamedProjection {
            projection: Box::new(projection),
            a: self.ellipsoid.a,
            lam0: self.lam0,
            x0: self.x0,
            y0: self.y0,
        }
    }
}

pub(crate) struct ProjNamedProjection {
    // PROJ's classic forward and inverse, in units of the semi-major axis
    projection: Box<dyn ClassicProjection + Send + Sync>,
    // PROJ setup functions such as calcofi.cpp's and mod_ster.cpp's change these after init.cpp sets them
    a: f64,
    pub(crate) lam0: f64,
    x0: f64,
    y0: f64,
}

impl ProjNamedProjection {
    pub(crate) fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let xy = self.projection.forward(lp)?;
        // pj_fwd4d fails a HUGE_VAL x, and fwd_finalize scales PJ_IO_UNITS_CLASSIC output by the semi-major axis before adding the false origin
        if xy.x == f64::INFINITY {
            return Err(outside_domain());
        }
        Ok(Coord::new(xy.x * self.a + self.x0, xy.y * self.a + self.y0))
    }

    pub(crate) fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // inv_prepare takes the false origin off and multiplies by ra, the inverse of the semi-major axis
        let ra = 1.0 / self.a;
        let lp = self
            .projection
            .inverse(Coord::new((xy.x - self.x0) * ra, (xy.y - self.y0) * ra))?;
        if lp.lambda == f64::INFINITY {
            return Err(outside_domain());
        }
        Ok(lp)
    }
}

type Constructor = fn(&ProjectionSetup) -> Result<ProjNamedProjection, SetupError>;

// pj_list.h names, each with the PJ_PROJECTION setup function of its file in PROJ's src/projections
const PROJ_NAMED_PROJECTIONS: [(&str, Constructor); 36] = [
    ("alsk", mod_ster::alsk),
    ("eck1", eck1::eck1),
    ("eck2", eck2::eck2),
    ("eck3", eck3::eck3),
    ("eck4", eck4::eck4),
    ("eck5", eck5::eck5),
    ("eck6", gn_sinu::eck6),
    ("gall", gall::gall),
    ("gn_sinu", gn_sinu::gn_sinu),
    ("gs48", mod_ster::gs48),
    ("gs50", mod_ster::gs50),
    ("hammer", hammer::hammer),
    ("kav7", eck3::kav7),
    ("lee_os", mod_ster::lee_os),
    ("loxim", loxim::loxim),
    ("mbtfps", gn_sinu::mbtfps),
    ("mil_os", mod_ster::mil_os),
    ("mill", mill::mill),
    ("moll", moll::moll),
    ("natearth", natearth::natearth),
    ("natearth2", natearth2::natearth2),
    ("oea", oea::oea),
    ("putp1", eck3::putp1),
    ("robin", robin::robin),
    ("sinu", gn_sinu::sinu),
    ("tcea", tcea::tcea),
    ("urmfps", urmfps::urmfps),
    ("wag1", urmfps::wag1),
    ("wag2", wag2::wag2),
    ("wag3", wag3::wag3),
    ("wag4", moll::wag4),
    ("wag5", moll::wag5),
    ("wag6", eck3::wag6),
    ("wag7", wag7::wag7),
    ("wink1", wink1::wink1),
    ("wink2", wink2::wink2),
];

pub(crate) fn proj_named_projection(
    name: &str,
    parameters: &[StepParameter],
    ellipsoid: &Ellipsoid,
) -> Result<ProjNamedProjection, SetupError> {
    let (_, constructor) = PROJ_NAMED_PROJECTIONS
        .iter()
        .find(|(proj_name, _)| *proj_name == name)
        .ok_or_else(|| SetupError::Unported(format!("projection {name} is not ported")))?;
    let parameters = ProjectionParameters::new(parameters);
    // init.cpp reads these for every projection before its setup function
    let phi0 = parameters.radians("lat_0")?;
    if phi0.abs() > FRAC_PI_2 {
        return Err(SetupError::Refused(
            "Invalid value for lat_0: |lat_0| should be <= 90°".to_string(),
        ));
    }
    let k0 = if parameters.has("k_0") {
        parameters.number("k_0")?
    } else if parameters.has("k") {
        parameters.number("k")?
    } else {
        1.0
    };
    if k0 <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for k/k_0: it should be > 0".to_string(),
        ));
    }
    let ellipsoid = EllipsoidConstants::from_ellipsoid(ellipsoid)
        .map_err(|error| SetupError::Refused(error.to_string()))?;
    let setup = ProjectionSetup {
        ellipsoid,
        lam0: parameters.radians("lon_0")?,
        phi0,
        k0,
        x0: parameters.number("x_0")?,
        y0: parameters.number("y_0")?,
        over: parameters.flag("over")?,
        parameters,
    };
    constructor(&setup)
}
