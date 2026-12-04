// adapted from PROJ src/projections/bertin1953.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{adjlon, no_inverse_operation};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const HAMMER_WIDTH: f64 = 1.68;
const PRE_PROJECTION_THRESHOLD: f64 = 1.4;
const POST_PROJECTION_DIVISOR: f64 = 12.0;

struct Bertin1953 {
    cos_delta_phi: f64,
    sin_delta_phi: f64,
}

impl ClassicProjection for Bertin1953 {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let lambda = lp.lambda - 16.5 * PI / 180.0;
        let cos_phi = lp.phi.cos();
        let x = lambda.cos() * cos_phi;
        let y = lambda.sin() * cos_phi;
        let z = lp.phi.sin();
        // bertin1953.cpp also rotates by delta gamma, whose cosine is 1 and sine 0, so those terms drop out
        let z0 = z * self.cos_delta_phi + x * self.sin_delta_phi;
        let lambda = y.atan2(x * self.cos_delta_phi - z * self.sin_delta_phi);
        let mut phi = z0.asin();
        let mut lambda = adjlon(lambda);

        if lambda + phi < -PRE_PROJECTION_THRESHOLD {
            let d = (lambda - phi + 1.6) * (lambda + phi + PRE_PROJECTION_THRESHOLD) / 8.0;
            lambda += d;
            phi -= 0.8 * d * (phi + PI / 2.0).sin();
        }

        let cos_phi = phi.cos();
        let d = (2.0 / (1.0 + cos_phi * (lambda / 2.0).cos())).sqrt();
        let mut x = HAMMER_WIDTH * d * cos_phi * (lambda / 2.0).sin();
        let mut y = d * phi.sin();

        let d = (1.0 - (lambda * phi).cos()) / POST_PROJECTION_DIVISOR;
        if y < 0.0 {
            x *= 1.0 + d;
        }
        if y > 0.0 {
            y *= 1.0 + d / 1.5 * x * x;
        }
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // bertin1953.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("bertin1953"))
    }
}

pub(super) fn bertin1953(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // bertin1953.cpp sets phi0 to -42 degrees and lam0 to zero, whatever the step gives
    let delta_phi = -42.0 * PI / 180.0;
    Ok(ProjNamedProjection {
        lam0: 0.0,
        ..setup.projection(Bertin1953 {
            cos_delta_phi: delta_phi.cos(),
            sin_delta_phi: delta_phi.sin(),
        })
    })
}
