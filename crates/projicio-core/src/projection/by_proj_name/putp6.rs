// adapted from PROJ src/projections/putp6.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct PutninsP6 {
    c_x: f64,
    c_y: f64,
    a: f64,
    b: f64,
    d: f64,
}

impl ClassicProjection for PutninsP6 {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 10;
        const EPS: f64 = 1e-10;
        const CON_POLE: f64 = 1.732050807568877;
        let p = self.b * lp.phi.sin();
        let mut phi = lp.phi * 1.10265779;
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let r = (1.0 + phi * phi).sqrt();
            let v = ((self.a - r) * phi - (phi + r).ln() - p) / (self.a - 2.0 * r);
            phi -= v;
            if v.abs() < EPS {
                converged = true;
                break;
            }
        }
        let sqrt_1_plus_phi_squared = if converged {
            (1.0 + phi * phi).sqrt()
        } else {
            phi = if p < 0.0 { -CON_POLE } else { CON_POLE };
            2.0
        };
        Ok(Coord::new(
            self.c_x * lp.lambda * (self.d - sqrt_1_plus_phi_squared),
            self.c_y * phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y / self.c_y;
        let r = (1.0 + phi * phi).sqrt();
        Ok(LambdaPhi {
            lambda: xy.x / (self.c_x * (self.d - r)),
            phi: aasin(((self.a - r) * phi - (phi + r).ln()) / self.b)?,
        })
    }
}

pub(super) fn putp6(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP6 {
        c_x: 1.01346,
        c_y: 0.91910,
        a: 4.0,
        b: 2.147143718212938,
        d: 2.0,
    }))
}

pub(super) fn putp6p(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP6 {
        c_x: 0.44329,
        c_y: 0.80404,
        a: 6.0,
        b: 5.61125,
        d: 3.0,
    }))
}
