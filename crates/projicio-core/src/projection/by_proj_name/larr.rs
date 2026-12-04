// adapted from PROJ src/projections/larr.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const SIXTH: f64 = 0.16666666666666666;

struct Larrivee;

impl ClassicProjection for Larrivee {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            0.5 * lp.lambda * (1.0 + lp.phi.cos().sqrt()),
            lp.phi / ((0.5 * lp.phi).cos() * (SIXTH * lp.lambda).cos()),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // larr.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("larr"))
    }
}

pub(super) fn larr(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Larrivee))
}
