// adapted from PROJ src/projections/gins8.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const CL: f64 = 0.000952426;
const CP: f64 = 0.162388;
const C12: f64 = 0.08333333333333333;

struct GinsburgVIII;

impl ClassicProjection for GinsburgVIII {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let t = lp.phi * lp.phi;
        let y = lp.phi * (1.0 + t * C12);
        let x = lp.lambda * (1.0 - CP * t);
        let t = lp.lambda * lp.lambda;
        Ok(Coord::new(x * (0.87 - CL * t * t), y))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // gins8.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("gins8"))
    }
}

pub(super) fn gins8(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(GinsburgVIII))
}
