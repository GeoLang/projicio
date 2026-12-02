// adapted from PROJ src/projections/eck4.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C_X: f64 = 0.4222382003157712;
const C_Y: f64 = 1.3265004281770023;
const RC_Y: f64 = 0.7538633073600218;
const C_P: f64 = 3.5707963267948966;
const RC_P: f64 = 0.2800495767557787;

struct EckertIV {
    over: bool,
}

impl ClassicProjection for EckertIV {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 6;
        const EPS: f64 = 1e-7;
        // eck4.cpp solves theta + sin(theta) * cos(theta) + 2 * sin(theta) = C_p * sin(phi) by Newton's method
        let p = C_P * lp.phi.sin();
        let phi_squared = lp.phi * lp.phi;
        let mut theta = lp.phi * (0.895168 + phi_squared * (0.0218849 + phi_squared * 0.00826809));
        for _ in 0..ITERATIONS {
            let (s, c) = theta.sin_cos();
            let v = (theta + s * (c + 2.0) - p) / (1.0 + c * (c + 2.0) - s * s);
            theta -= v;
            if v.abs() < EPS {
                return Ok(Coord::new(
                    C_X * lp.lambda * (1.0 + theta.cos()),
                    C_Y * theta.sin(),
                ));
            }
        }
        Ok(Coord::new(
            C_X * lp.lambda,
            if theta < 0.0 { -C_Y } else { C_Y },
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let sin_theta = xy.y * RC_Y;
        let one_minus_abs_sin_theta = 1.0 - sin_theta.abs();
        let (lambda, phi) = if (0.0..=1e-12).contains(&one_minus_abs_sin_theta) {
            let phi = if sin_theta > 0.0 {
                FRAC_PI_2
            } else {
                -FRAC_PI_2
            };
            (xy.x / C_X, phi)
        } else {
            let theta = aasin(sin_theta)?;
            let cos_theta = theta.cos();
            let sin_phi = (theta + sin_theta * (cos_theta + 2.0)) * RC_P;
            (xy.x / (C_X * (1.0 + cos_theta)), aasin(sin_phi)?)
        };
        let beyond_pi = lambda.abs() - PI;
        if self.over || beyond_pi.is_nan() || beyond_pi <= 0.0 {
            return Ok(LambdaPhi { lambda, phi });
        }
        if beyond_pi > 1e-10 {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda: if lambda > 0.0 { PI } else { -PI },
            phi,
        })
    }
}

pub(super) fn eck4(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertIV { over: setup.over }))
}
