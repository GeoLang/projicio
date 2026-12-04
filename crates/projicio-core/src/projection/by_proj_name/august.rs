// adapted from PROJ src/projections/august.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const M: f64 = 1.333333333333333;

struct AugustEpicycloidal;

impl ClassicProjection for AugustEpicycloidal {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let t = (0.5 * lp.phi).tan();
        let c1 = (1.0 - t * t).sqrt();
        let lambda = lp.lambda * 0.5;
        let c = 1.0 + c1 * lambda.cos();
        let x1 = lambda.sin() * c1 / c;
        let y1 = t / c;
        let x12 = x1 * x1;
        let y12 = y1 * y1;
        Ok(Coord::new(
            M * x1 * (3.0 + x12 - 3.0 * y12),
            M * y1 * (3.0 + 3.0 * x12 - y12),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // august.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("august"))
    }
}

pub(super) fn august(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(AugustEpicycloidal))
}
