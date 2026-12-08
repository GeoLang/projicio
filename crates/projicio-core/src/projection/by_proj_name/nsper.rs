// adapted from PROJ src/projections/nsper.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    NorthPole,
    SouthPole,
    Equatorial,
    Oblique,
}

struct Tilt {
    cg: f64,
    sg: f64,
    cw: f64,
    sw: f64,
}

struct NearSidedPerspective {
    mode: Mode,
    phi0: f64,
    sinph0: f64,
    cosph0: f64,
    p: f64,
    rp: f64,
    pn1: f64,
    pfact: f64,
    h: f64,
    tilt: Option<Tilt>,
}

impl ClassicProjection for NearSidedPerspective {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let sin_phi = lp.phi.sin();
        let cos_phi = lp.phi.cos();
        let cos_lambda = lp.lambda.cos();
        let cosz = match self.mode {
            Mode::Oblique => self.sinph0 * sin_phi + self.cosph0 * cos_phi * cos_lambda,
            Mode::Equatorial => cos_phi * cos_lambda,
            Mode::SouthPole => -sin_phi,
            Mode::NorthPole => sin_phi,
        };
        if cosz < self.rp {
            return Err(outside_domain());
        }
        let scale = self.pn1 / (self.p - cosz);
        let x = scale * cos_phi * lp.lambda.sin();
        let y = scale
            * match self.mode {
                Mode::Oblique => self.cosph0 * sin_phi - self.sinph0 * cos_phi * cos_lambda,
                Mode::Equatorial => sin_phi,
                Mode::NorthPole => cos_phi * -cos_lambda,
                Mode::SouthPole => cos_phi * cos_lambda,
            };
        let Some(tilt) = &self.tilt else {
            return Ok(Coord::new(x, y));
        };
        let yt = y * tilt.cg + x * tilt.sg;
        let ba = 1.0 / (yt * tilt.sw * self.h + tilt.cw);
        Ok(Coord::new(
            (x * tilt.cg - y * tilt.sg) * tilt.cw * ba,
            yt * ba,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let (mut x, mut y) = (xy.x, xy.y);
        if let Some(tilt) = &self.tilt {
            let yt = 1.0 / (self.pn1 - y * tilt.sw);
            let bm = self.pn1 * x * yt;
            let bq = self.pn1 * y * tilt.cw * yt;
            x = bm * tilt.cg + bq * tilt.sg;
            y = bq * tilt.cg - bm * tilt.sg;
        }
        let rh = hypot(x, y);
        if rh.abs() <= EPS10 {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: self.phi0,
            });
        }
        let sinz = 1.0 - rh * rh * self.pfact;
        if sinz < 0.0 {
            return Err(outside_domain());
        }
        let sinz = (self.p - sinz.sqrt()) / (self.pn1 / rh + rh / self.pn1);
        let cosz = (1.0 - sinz * sinz).sqrt();
        let phi = match self.mode {
            Mode::Oblique => {
                let phi = (cosz * self.sinph0 + y * sinz * self.cosph0 / rh).asin();
                y = (cosz - self.sinph0 * phi.sin()) * rh;
                x *= sinz * self.cosph0;
                phi
            }
            Mode::Equatorial => {
                let phi = (y * sinz / rh).asin();
                y = cosz * rh;
                x *= sinz;
                phi
            }
            Mode::NorthPole => {
                y = -y;
                cosz.asin()
            }
            Mode::SouthPole => -cosz.asin(),
        };
        Ok(LambdaPhi {
            lambda: x.atan2(y),
            phi,
        })
    }
}

fn near_sided_perspective(
    setup: &ProjectionSetup,
    tilt: Option<Tilt>,
) -> Result<ProjNamedProjection, SetupError> {
    // nsper.cpp nsper_setup
    let height = setup.parameters.number("h")?;
    let phi0 = setup.phi0;
    let mode = if (phi0.abs() - FRAC_PI_2).abs() < EPS10 {
        if phi0 < 0.0 {
            Mode::SouthPole
        } else {
            Mode::NorthPole
        }
    } else if phi0.abs() < EPS10 {
        Mode::Equatorial
    } else {
        Mode::Oblique
    };
    let pn1 = height / setup.ellipsoid.a;
    if pn1 <= 0.0 || pn1 > 1e10 {
        return Err(SetupError::Refused("Invalid value for h".to_string()));
    }
    let p = 1.0 + pn1;
    let h = 1.0 / pn1;
    Ok(setup.projection(NearSidedPerspective {
        mode,
        phi0,
        sinph0: phi0.sin(),
        cosph0: phi0.cos(),
        p,
        rp: 1.0 / p,
        pn1,
        pfact: (p + 1.0) * h,
        h,
        tilt,
    }))
}

pub(super) fn nsper(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    near_sided_perspective(setup, None)
}

pub(super) fn tpers(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let omega = setup.parameters.radians("tilt")?;
    let gamma = setup.parameters.radians("azi")?;
    let tilt = Tilt {
        cg: gamma.cos(),
        sg: gamma.sin(),
        cw: omega.cos(),
        sw: omega.sin(),
    };
    near_sided_perspective(setup, Some(tilt))
}
