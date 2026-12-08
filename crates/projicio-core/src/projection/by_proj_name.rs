// adapted from PROJ src/init.cpp (pj_init_ctx_with_allow_init_epsg), src/param.cpp (pj_param), src/fwd.cpp (pj_fwd4d, fwd_finalize), src/inv.cpp (pj_inv4d, inv_prepare) and src/pj_list.h (MIT), see LICENSES/PROJ-MIT.txt

use std::cell::RefCell;
use std::f64::consts::FRAC_PI_2;

use super::epsg_method::math::outside_domain;
use super::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::iso19111::dmstor;
use crate::iso19111::proj_pipeline::StepParameter;
use crate::operation_factory::CoordinateUnits;
use crate::{Coord, Coord3d, Ellipsoid, Error, GeodeticCoord};

mod adams;
mod aea;
mod airocean;
mod airy;
mod aitoff;
mod august;
mod bacon;
mod bertin1953;
mod bipc;
mod boggs;
mod bonne;
mod calcofi;
mod cc;
mod ccon;
mod chamb;
mod collg;
mod comill;
mod crast;
mod denoy;
mod eck1;
mod eck2;
mod eck3;
mod eck4;
mod eck5;
mod eqdc;
mod fahey;
mod fouc_s;
mod gall;
mod geos;
mod gins8;
mod gn_sinu;
mod gnom;
mod goode;
mod gstmerc;
mod hammer;
mod hatano;
mod healpix;
mod hourglass;
mod igh;
mod igh_o;
mod imoll;
mod imoll_o;
mod imw_p;
mod interrupted;
mod lagrng;
mod larr;
mod lask;
mod lcca;
mod loxim;
mod mbt_fps;
mod mbtfpp;
mod mbtfpq;
mod mill;
mod mod_ster;
mod moll;
mod natearth;
mod natearth2;
mod nell;
mod nell_h;
mod nicol;
mod nsper;
mod ob_tran;
mod ocea;
mod oea;
mod patterson;
mod polyhedral;
mod putp2;
mod putp3;
mod putp4p;
mod putp5;
mod putp6;
mod qsc;
mod robin;
mod rouss;
mod rpoly;
mod s2;
mod sch;
mod sconics;
mod som;
mod sphere;
mod sphere_latitude;
mod spilhaus;
mod stere;
mod sts;
mod tcc;
mod tcea;
mod times;
mod tobmerc;
mod tpeqd;
mod urm5;
mod urmfps;
mod vandg;
mod vandg2;
mod vandg4;
mod vec3;
mod wag2;
mod wag3;
mod wag7;
mod wink1;
mod wink2;

pub(crate) enum SetupError {
    // PROJ refuses the definition with PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE
    Refused(String),
    // PROJ refuses the definition with PROJ_ERR_INVALID_OP_MISSING_ARG
    MissingArgument(String),
    // PROJ runs the definition and projicio does not
    Unported(String),
}

pub(crate) struct ProjectionParameters<'a> {
    parameters: &'a [StepParameter],
    // param.cpp pj_param marks each parameter it looks up as used, and io.cpp keeps only those in a CRS
    looked_up: RefCell<Vec<String>>,
}

impl<'a> ProjectionParameters<'a> {
    pub(crate) fn new(parameters: &'a [StepParameter]) -> Self {
        Self {
            parameters,
            looked_up: RefCell::new(Vec::new()),
        }
    }

    fn value(&self, key: &str) -> Option<&'a str> {
        self.looked_up.borrow_mut().push(key.to_string());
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

    pub(crate) fn radians(&self, key: &str) -> Result<f64, SetupError> {
        // pj_param reads an angle in degrees, minutes and seconds with dmstor.cpp
        let Some(text) = self.value(key) else {
            return Ok(0.0);
        };
        dmstor(text)
            .map(|(radians, _)| radians)
            .ok_or_else(|| SetupError::Refused(format!("Invalid value for {key}")))
    }

    fn integer(&self, key: &str) -> Result<i32, SetupError> {
        // pj_param reads an integer with atoi, and any character but a digit, a minus sign included, sets PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE, which init.cpp refuses
        let Some(text) = self.value(key) else {
            return Ok(0);
        };
        if !text.chars().all(|character| character.is_ascii_digit()) {
            return Err(SetupError::Refused(format!("Invalid value for {key}")));
        }
        if text.is_empty() {
            return Ok(0);
        }
        text.parse().map_err(|_| {
            SetupError::Unported(format!("+{key}={text} is outside the range of an int"))
        })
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
    parameters: &'a ProjectionParameters<'a>,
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
        self.with_forward_and_inverse(ForwardAndInverse::Classic(Box::new(projection)))
    }

    fn with_forward_and_inverse(
        &self,
        forward_and_inverse: ForwardAndInverse,
    ) -> ProjNamedProjection {
        ProjNamedProjection {
            projection: forward_and_inverse,
            a: self.ellipsoid.a,
            lam0: self.lam0,
            x0: self.x0,
            y0: self.y0,
            over: self.over,
            from_greenwich: None,
            right: CoordinateUnits::Projected,
        }
    }
}

trait ThreeDimensionalProjection {
    fn forward(&self, lpz: GeodeticCoord) -> Result<Coord3d, Error>;
    fn inverse(&self, xyz: Coord3d) -> Result<GeodeticCoord, Error>;
}

enum ForwardAndInverse {
    // PROJ's fwd and inv, in units of the semi-major axis, which leave the height as it is
    Classic(Box<dyn ClassicProjection + Send + Sync>),
    // s2.cpp's fwd and inv, whose P->right of PJ_IO_UNITS_PROJECTED leaves x and y unscaled by the semi-major axis
    Projected(Box<dyn ClassicProjection + Send + Sync>),
    // sch.cpp's fwd3d and inv3d, which pj_fwd4d and pj_inv4d call with the height, x and y in units of the semi-major axis
    ThreeDimensional(Box<dyn ThreeDimensionalProjection + Send + Sync>),
}

pub(crate) struct ProjNamedProjection {
    projection: ForwardAndInverse,
    // PROJ setup functions such as calcofi.cpp's and mod_ster.cpp's change these after init.cpp sets them
    a: f64,
    pub(crate) lam0: f64,
    x0: f64,
    y0: f64,
    pub(crate) over: bool,
    // s2.cpp sets P->from_greenwich, which fwd.cpp and inv.cpp then use in place of init.cpp's +pm
    pub(crate) from_greenwich: Option<f64>,
    // ob_tran.cpp sets P->right to PJ_IO_UNITS_WHATEVER where the projection it rotates outputs radians
    pub(crate) right: CoordinateUnits,
}

impl ProjNamedProjection {
    pub(crate) fn into_classic_projection(
        self,
    ) -> Option<Box<dyn ClassicProjection + Send + Sync>> {
        // ob_tran.cpp calls the fwd and inv of the projection it rotates, which sch.cpp leaves unset
        match self.projection {
            ForwardAndInverse::Classic(projection) | ForwardAndInverse::Projected(projection) => {
                Some(projection)
            }
            ForwardAndInverse::ThreeDimensional(_) => None,
        }
    }

    pub(crate) fn has_forward(&self) -> bool {
        match &self.projection {
            ForwardAndInverse::Classic(projection) | ForwardAndInverse::Projected(projection) => {
                projection.has_forward()
            }
            ForwardAndInverse::ThreeDimensional(_) => true,
        }
    }

    pub(crate) fn has_inverse(&self) -> bool {
        match &self.projection {
            ForwardAndInverse::Classic(projection) | ForwardAndInverse::Projected(projection) => {
                projection.has_inverse()
            }
            ForwardAndInverse::ThreeDimensional(_) => true,
        }
    }

    fn semi_major_axis_scale(&self) -> f64 {
        // fwd_finalize and inv_prepare scale PJ_IO_UNITS_CLASSIC coordinates by the semi-major axis and leave PJ_IO_UNITS_PROJECTED ones
        match self.projection {
            ForwardAndInverse::Projected(_) => 1.0,
            ForwardAndInverse::Classic(_) | ForwardAndInverse::ThreeDimensional(_) => self.a,
        }
    }

    pub(crate) fn forward(&self, lpz: GeodeticCoord) -> Result<Coord3d, Error> {
        let xyz = match &self.projection {
            ForwardAndInverse::Classic(projection) | ForwardAndInverse::Projected(projection) => {
                let xy = projection.forward(LambdaPhi {
                    lambda: lpz.longitude,
                    phi: lpz.latitude,
                })?;
                Coord3d {
                    x: xy.x,
                    y: xy.y,
                    z: lpz.height,
                }
            }
            ForwardAndInverse::ThreeDimensional(projection) => projection.forward(lpz)?,
        };
        // pj_fwd4d fails a HUGE_VAL x, and fwd_finalize scales by the semi-major axis before adding the false origin
        if xyz.x == f64::INFINITY {
            return Err(outside_domain());
        }
        // fwd_finalize neither scales nor offsets PJ_IO_UNITS_WHATEVER output
        if self.right == CoordinateUnits::Whatever {
            return Ok(xyz);
        }
        let scale = self.semi_major_axis_scale();
        Ok(Coord3d {
            x: xyz.x * scale + self.x0,
            y: xyz.y * scale + self.y0,
            z: xyz.z,
        })
    }

    pub(crate) fn inverse(&self, xyz: Coord3d) -> Result<GeodeticCoord, Error> {
        // inv_prepare takes the false origin off and multiplies by ra, the inverse of the semi-major axis, except for PJ_IO_UNITS_WHATEVER input
        let xy = if self.right == CoordinateUnits::Whatever {
            Coord::new(xyz.x, xyz.y)
        } else {
            let ra = 1.0 / self.semi_major_axis_scale();
            Coord::new((xyz.x - self.x0) * ra, (xyz.y - self.y0) * ra)
        };
        let lpz = match &self.projection {
            ForwardAndInverse::Classic(projection) | ForwardAndInverse::Projected(projection) => {
                let lp = projection.inverse(xy)?;
                GeodeticCoord {
                    longitude: lp.lambda,
                    latitude: lp.phi,
                    height: xyz.z,
                }
            }
            ForwardAndInverse::ThreeDimensional(projection) => projection.inverse(Coord3d {
                x: xy.x,
                y: xy.y,
                z: xyz.z,
            })?,
        };
        if lpz.longitude == f64::INFINITY {
            return Err(outside_domain());
        }
        Ok(lpz)
    }
}

type Constructor = fn(&ProjectionSetup) -> Result<ProjNamedProjection, SetupError>;

// pj_list.h names, each with the PJ_PROJECTION setup function of its file in PROJ's src/projections
const PROJ_NAMED_PROJECTIONS: [(&str, Constructor); 138] = [
    ("adams_hemi", adams::adams_hemi),
    ("adams_ws1", adams::adams_ws1),
    ("adams_ws2", adams::adams_ws2),
    ("airocean", airocean::airocean),
    ("airy", airy::airy),
    ("aitoff", aitoff::aitoff),
    ("alsk", mod_ster::alsk),
    ("apian", bacon::apian),
    ("august", august::august),
    ("bacon", bacon::bacon),
    ("bertin1953", bertin1953::bertin1953),
    ("bipc", bipc::bipc),
    ("boggs", boggs::boggs),
    ("bonne", bonne::bonne),
    ("calcofi", calcofi::calcofi),
    ("cc", cc::cc),
    ("ccon", ccon::ccon),
    ("chamb", chamb::chamb),
    ("collg", collg::collg),
    ("comill", comill::comill),
    ("crast", crast::crast),
    ("denoy", denoy::denoy),
    ("dsea", polyhedral::dsea),
    ("eck1", eck1::eck1),
    ("eck2", eck2::eck2),
    ("eck3", eck3::eck3),
    ("eck4", eck4::eck4),
    ("eck5", eck5::eck5),
    ("eck6", gn_sinu::eck6),
    ("eqdc", eqdc::eqdc),
    ("euler", sconics::euler),
    ("fahey", fahey::fahey),
    ("fouc", sts::fouc),
    ("fouc_s", fouc_s::fouc_s),
    ("gall", gall::gall),
    ("geos", geos::geos),
    ("gins8", gins8::gins8),
    ("gn_sinu", gn_sinu::gn_sinu),
    ("gnom", gnom::gnom),
    ("goode", goode::goode),
    ("gs48", mod_ster::gs48),
    ("gs50", mod_ster::gs50),
    ("gstmerc", gstmerc::gstmerc),
    ("guyou", adams::guyou),
    ("hammer", hammer::hammer),
    ("hatano", hatano::hatano),
    ("healpix", healpix::healpix),
    ("hourglass", hourglass::hourglass),
    ("igh", igh::igh),
    ("igh_o", igh_o::igh_o),
    ("imoll", imoll::imoll),
    ("imoll_o", imoll_o::imoll_o),
    ("imw_p", imw_p::imw_p),
    ("interrupted", interrupted::interrupted),
    ("isea", polyhedral::isea),
    ("ivea", polyhedral::ivea),
    ("kav5", sts::kav5),
    ("kav7", eck3::kav7),
    ("lagrng", lagrng::lagrng),
    ("larr", larr::larr),
    ("lask", lask::lask),
    ("lcca", lcca::lcca),
    ("leac", aea::leac),
    ("lee_os", mod_ster::lee_os),
    ("loxim", loxim::loxim),
    ("lsat", som::lsat),
    ("mbt_fps", mbt_fps::mbt_fps),
    ("mbt_s", sts::mbt_s),
    ("mbtfpp", mbtfpp::mbtfpp),
    ("mbtfpq", mbtfpq::mbtfpq),
    ("mbtfps", gn_sinu::mbtfps),
    ("mil_os", mod_ster::mil_os),
    ("mill", mill::mill),
    ("misrsom", som::misrsom),
    ("moll", moll::moll),
    ("murd1", sconics::murd1),
    ("murd2", sconics::murd2),
    ("murd3", sconics::murd3),
    ("natearth", natearth::natearth),
    ("natearth2", natearth2::natearth2),
    ("nell", nell::nell),
    ("nell_h", nell_h::nell_h),
    ("nicol", nicol::nicol),
    ("nsper", nsper::nsper),
    ("ob_tran", ob_tran::ob_tran),
    ("ocea", ocea::ocea),
    ("oea", oea::oea),
    ("ortel", bacon::ortel),
    ("patterson", patterson::patterson),
    ("pconic", sconics::pconic),
    ("peirce_q", adams::peirce_q),
    ("putp1", eck3::putp1),
    ("putp2", putp2::putp2),
    ("putp3", putp3::putp3),
    ("putp3p", putp3::putp3p),
    ("putp4p", putp4p::putp4p),
    ("putp5", putp5::putp5),
    ("putp5p", putp5::putp5p),
    ("putp6", putp6::putp6),
    ("putp6p", putp6::putp6p),
    ("qsc", qsc::qsc),
    ("qua_aut", sts::qua_aut),
    ("rhealpix", healpix::rhealpix),
    ("robin", robin::robin),
    ("rouss", rouss::rouss),
    ("rpoly", rpoly::rpoly),
    ("s2", s2::s2),
    ("sch", sch::sch),
    ("sinu", gn_sinu::sinu),
    ("som", som::som),
    ("spilhaus", spilhaus::spilhaus),
    ("tcc", tcc::tcc),
    ("tcea", tcea::tcea),
    ("times", times::times),
    ("tissot", sconics::tissot),
    ("tobmerc", tobmerc::tobmerc),
    ("tpeqd", tpeqd::tpeqd),
    ("tpers", nsper::tpers),
    ("tsea", polyhedral::tsea),
    ("ups", stere::ups),
    ("urm5", urm5::urm5),
    ("urmfps", urmfps::urmfps),
    ("vandg", vandg::vandg),
    ("vandg2", vandg2::vandg2),
    ("vandg3", vandg2::vandg3),
    ("vandg4", vandg4::vandg4),
    ("vitk1", sconics::vitk1),
    ("wag1", urmfps::wag1),
    ("wag2", wag2::wag2),
    ("wag3", wag3::wag3),
    ("wag4", moll::wag4),
    ("wag5", moll::wag5),
    ("wag6", eck3::wag6),
    ("wag7", wag7::wag7),
    ("weren", putp4p::weren),
    ("wink1", wink1::wink1),
    ("wink2", wink2::wink2),
    ("wintri", aitoff::wintri),
];

// pj_list.h names whose setup in PROJ's src/projections sets P->es to zero whatever the ellipsoid
pub(crate) const SETUPS_SETTING_ES_TO_ZERO: [&str; 105] = [
    "adams_hemi",
    "adams_ws1",
    "adams_ws2",
    "airy",
    "aitoff",
    "apian",
    "august",
    "bacon",
    "bertin1953",
    "bipc",
    "boggs",
    "cc",
    "chamb",
    "collg",
    "comill",
    "crast",
    "denoy",
    "eck1",
    "eck2",
    "eck3",
    "eck4",
    "eck5",
    "eck6",
    "euler",
    "fahey",
    "fouc",
    "fouc_s",
    "gall",
    "gins8",
    "gn_sinu",
    "gnom",
    "goode",
    "gs48",
    "guyou",
    "hammer",
    "hatano",
    "igh",
    "igh_o",
    "imoll",
    "imoll_o",
    "kav5",
    "kav7",
    "lagrng",
    "larr",
    "lask",
    "lee_os",
    "loxim",
    "mbt_fps",
    "mbt_s",
    "mbtfpp",
    "mbtfpq",
    "mbtfps",
    "mil_os",
    "mill",
    "moll",
    "murd1",
    "murd2",
    "murd3",
    "natearth",
    "natearth2",
    "nell",
    "nell_h",
    "nicol",
    "nsper",
    "ocea",
    "oea",
    "ortel",
    "patterson",
    "pconic",
    "peirce_q",
    "putp1",
    "putp2",
    "putp3",
    "putp3p",
    "putp4p",
    "putp5",
    "putp5p",
    "putp6",
    "putp6p",
    "qua_aut",
    "robin",
    "rpoly",
    "tcc",
    "tcea",
    "times",
    "tissot",
    "tpeqd",
    "tpers",
    "urm5",
    "urmfps",
    "vandg",
    "vandg3",
    "vandg4",
    "vitk1",
    "wag1",
    "wag2",
    "wag3",
    "wag4",
    "wag5",
    "wag6",
    "wag7",
    "weren",
    "wink1",
    "wink2",
    "wintri",
];

pub(crate) struct LatitudeOfOriginAndScale {
    phi0: f64,
    k0: f64,
}

pub(crate) fn latitude_of_origin_and_scale(
    parameters: &ProjectionParameters,
) -> Result<LatitudeOfOriginAndScale, SetupError> {
    // init.cpp reads and checks these for every projection before its setup function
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
    Ok(LatitudeOfOriginAndScale { phi0, k0 })
}

// pj_list.h names that neither PROJ_NAMED_PROJECTIONS nor a step of ProjPipeline runs
const PROJ_OPERATIONS_NOT_PORTED: [&str; 1] = ["horner"];

pub(crate) fn proj_named_projection(
    name: &str,
    parameters: &[StepParameter],
    ellipsoid: &Ellipsoid,
) -> Result<ProjNamedProjection, SetupError> {
    proj_named_setup(name, &ProjectionParameters::new(parameters), ellipsoid)
}

pub(crate) fn parameters_read_by_setup(
    name: &str,
    parameters: &[StepParameter],
    ellipsoid: &Ellipsoid,
) -> Result<Vec<String>, SetupError> {
    let tracked = ProjectionParameters::new(parameters);
    proj_named_setup(name, &tracked, ellipsoid)?;
    Ok(tracked.looked_up.into_inner())
}

fn proj_named_setup(
    name: &str,
    parameters: &ProjectionParameters,
    ellipsoid: &Ellipsoid,
) -> Result<ProjNamedProjection, SetupError> {
    let Some((_, constructor)) = PROJ_NAMED_PROJECTIONS
        .iter()
        .find(|(proj_name, _)| *proj_name == name)
    else {
        if PROJ_OPERATIONS_NOT_PORTED.contains(&name) {
            return Err(SetupError::Unported(format!(
                "projection {name} is not ported"
            )));
        }
        // init.cpp refuses a +proj= that names no operation of pj_list.h
        return Err(SetupError::Refused("Unknown projection".to_string()));
    };
    let LatitudeOfOriginAndScale { phi0, k0 } = latitude_of_origin_and_scale(parameters)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(key: &str, value: &str) -> StepParameter {
        StepParameter {
            key: key.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn integer_parameters_refuse_any_character_but_a_digit() {
        // cct refuses +proj=rhealpix +north_square=-1 and +proj=lsat +lsat=1 +path=2x with error 1027
        let parameters = [
            parameter("path", "12"),
            parameter("north_square", "-1"),
            parameter("lsat", "2x"),
            parameter("south_square", ""),
        ];
        let parameters = ProjectionParameters::new(&parameters);
        assert!(matches!(parameters.integer("path"), Ok(12)));
        assert!(matches!(
            parameters.integer("north_square"),
            Err(SetupError::Refused(_))
        ));
        assert!(matches!(
            parameters.integer("lsat"),
            Err(SetupError::Refused(_))
        ));
        assert!(matches!(parameters.integer("south_square"), Ok(0)));
        assert!(matches!(parameters.integer("resolution"), Ok(0)));
    }
}
