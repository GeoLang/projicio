// adapted from PROJ src/projections/rpoly.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-9;

struct RectangularPolyconic {
    phi0: f64,
    half_sin_phi1: Option<f64>,
}

impl ClassicProjection for RectangularPolyconic {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let fa = match self.half_sin_phi1 {
            Some(half_sin_phi1) => (lp.lambda * half_sin_phi1).tan() * (0.5 / half_sin_phi1),
            None => 0.5 * lp.lambda,
        };
        if lp.phi.abs() < EPS {
            return Ok(Coord::new(fa + fa, -self.phi0));
        }
        let cot_phi = 1.0 / lp.phi.tan();
        let fa = 2.0 * (fa * lp.phi.sin()).atan();
        Ok(Coord::new(
            fa.sin() * cot_phi,
            lp.phi - self.phi0 + (1.0 - fa.cos()) * cot_phi,
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // rpoly.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("rpoly"))
    }
}

pub(super) fn rpoly(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi1 = setup.parameters.radians("lat_ts")?.abs();
    let half_sin_phi1 = (phi1 > EPS).then(|| 0.5 * phi1.sin());
    Ok(setup.projection(RectangularPolyconic {
        phi0: setup.phi0,
        half_sin_phi1,
    }))
}
