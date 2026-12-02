// adapted from PROJ src/projections/putp2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_3;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C_X: f64 = 1.89490;
const C_Y: f64 = 1.71848;
const C_P: f64 = 0.6141848493043784;

struct PutninsP2;

impl ClassicProjection for PutninsP2 {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 10;
        const EPS: f64 = 1e-10;
        let p = C_P * lp.phi.sin();
        let phi_squared = lp.phi * lp.phi;
        let mut phi = lp.phi * (0.615709 + phi_squared * (0.00909953 + phi_squared * 0.0046292));
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let c = phi.cos();
            let s = phi.sin();
            let v = (phi + s * (c - 1.0) - p) / (1.0 + c * (c - 1.0) - s * s);
            phi -= v;
            if v.abs() < EPS {
                converged = true;
                break;
            }
        }
        if !converged {
            phi = if phi < 0.0 { -FRAC_PI_3 } else { FRAC_PI_3 };
        }
        Ok(Coord::new(
            C_X * lp.lambda * (phi.cos() - 0.5),
            C_Y * phi.sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = aasin(xy.y / C_Y)?;
        let c = phi.cos();
        Ok(LambdaPhi {
            lambda: xy.x / (C_X * (c - 0.5)),
            phi: aasin((phi + phi.sin() * (c - 1.0)) / C_P)?,
        })
    }
}

pub(super) fn putp2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP2))
}
