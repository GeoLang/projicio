// adapted from PROJ src/projections/fouc_s.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct FoucautSinusoidal {
    n: f64,
    n1: f64,
}

impl FoucautSinusoidal {
    fn latitude_by_newton(&self, y: f64) -> f64 {
        const ITERATIONS: usize = 10;
        const LOOP_TOL: f64 = 1e-7;
        let mut phi = y;
        for _ in 0..ITERATIONS {
            let v = (self.n * phi + self.n1 * phi.sin() - y) / (self.n + self.n1 * phi.cos());
            phi -= v;
            if v.abs() < LOOP_TOL {
                return phi;
            }
        }
        if y < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 }
    }
}

impl ClassicProjection for FoucautSinusoidal {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let t = lp.phi.cos();
        Ok(Coord::new(
            lp.lambda * t / (self.n + self.n1 * t),
            self.n * lp.phi + self.n1 * lp.phi.sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = if self.n == 0.0 {
            aasin(xy.y)?
        } else {
            self.latitude_by_newton(xy.y)
        };
        let cos_phi = phi.cos();
        Ok(LambdaPhi {
            lambda: xy.x * (self.n + self.n1 * cos_phi) / cos_phi,
            phi,
        })
    }
}

pub(super) fn fouc_s(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let n = setup.parameters.number("n")?;
    // fouc_s.cpp refuses with n < 0 || n > 1, which lets a NaN n through
    if !(0.0..=1.0).contains(&n) && !n.is_nan() {
        return Err(SetupError::Refused(
            "Invalid value for n: it should be in [0,1] range.".to_string(),
        ));
    }
    Ok(setup.projection(FoucautSinusoidal { n, n1: 1.0 - n }))
}
