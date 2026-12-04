// adapted from PROJ src/projections/airy.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{no_inverse_operation, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-10;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    NorthPole,
    SouthPole,
    Equatorial,
    Oblique,
}

struct Airy {
    mode: Mode,
    p_halfpi: f64,
    sinph0: f64,
    cosph0: f64,
    cb: f64,
    no_cut: bool,
}

impl ClassicProjection for Airy {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sin_lambda, cos_lambda) = lp.lambda.sin_cos();
        if matches!(self.mode, Mode::NorthPole | Mode::SouthPole) {
            let phi = (self.p_halfpi - lp.phi).abs();
            if !self.no_cut && (phi - EPS) > FRAC_PI_2 {
                return Err(outside_domain());
            }
            let half_phi = 0.5 * phi;
            if half_phi <= EPS {
                return Ok(Coord::new(0.0, 0.0));
            }
            let t = half_phi.tan();
            let krho = -2.0 * (half_phi.cos().ln() / t + t * self.cb);
            let y = krho * cos_lambda;
            return Ok(Coord::new(
                krho * sin_lambda,
                if self.mode == Mode::NorthPole { -y } else { y },
            ));
        }
        let (sin_phi, cos_phi) = lp.phi.sin_cos();
        let mut cosz = cos_phi * cos_lambda;
        if self.mode == Mode::Oblique {
            cosz = self.sinph0 * sin_phi + self.cosph0 * cosz;
        }
        if !self.no_cut && cosz < -EPS {
            return Err(outside_domain());
        }
        let s = 1.0 - cosz;
        let krho = if s.abs() > EPS {
            let t = 0.5 * (1.0 + cosz);
            if t == 0.0 {
                return Err(outside_domain());
            }
            -t.ln() / s - self.cb / t
        } else {
            0.5 - self.cb
        };
        let y = if self.mode == Mode::Oblique {
            krho * (self.cosph0 * sin_phi - self.sinph0 * cos_phi * cos_lambda)
        } else {
            krho * sin_phi
        };
        Ok(Coord::new(krho * cos_phi * sin_lambda, y))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // airy.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("airy"))
    }
}

pub(super) fn airy(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let no_cut = parameters.flag("no_cut")?;
    let beta = 0.5 * (FRAC_PI_2 - parameters.radians("lat_b")?);
    let cb = if beta.abs() < EPS {
        -0.5
    } else {
        let cot_beta = 1.0 / beta.tan();
        cot_beta * (cot_beta * beta.cos().ln())
    };
    let phi0 = setup.phi0;
    let (mode, p_halfpi) = if (phi0.abs() - FRAC_PI_2).abs() < EPS {
        if phi0 < 0.0 {
            (Mode::SouthPole, -FRAC_PI_2)
        } else {
            (Mode::NorthPole, FRAC_PI_2)
        }
    } else if phi0.abs() < EPS {
        (Mode::Equatorial, 0.0)
    } else {
        (Mode::Oblique, 0.0)
    };
    let (sinph0, cosph0) = phi0.sin_cos();
    Ok(setup.projection(Airy {
        mode,
        p_halfpi,
        sinph0,
        cosph0,
        cb,
        no_cut,
    }))
}
