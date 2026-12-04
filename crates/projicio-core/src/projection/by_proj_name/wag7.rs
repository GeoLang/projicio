// adapted from PROJ src/projections/wag7.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct WagnerVII;

impl ClassicProjection for WagnerVII {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let sin_theta = 0.9063077870366499 * lp.phi.sin();
        let ct = sin_theta.asin().cos();
        let lambda = lp.lambda / 3.0;
        let d = 1.0 / (0.5 * (1.0 + ct * lambda.cos())).sqrt();
        Ok(Coord::new(
            2.66723 * ct * lambda.sin() * d,
            sin_theta * (1.24104 * d),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // wag7.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("wag7"))
    }
}

pub(super) fn wag7(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(WagnerVII))
}
