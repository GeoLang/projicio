// adapted from PROJ src/projections/denoy.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C0: f64 = 0.95;
const C1: f64 = -0.08333333333333333;
const C3: f64 = 0.0016666666666666666;
const D1: f64 = 0.9;
const D5: f64 = 0.03;

struct DenoyerSemiElliptical;

impl ClassicProjection for DenoyerSemiElliptical {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let abs_lambda = lp.lambda.abs();
        let phi = lp.phi;
        Ok(Coord::new(
            lp.lambda
                * ((C0 + abs_lambda * (C1 + abs_lambda * abs_lambda * C3))
                    * (phi * (D1 + D5 * phi * phi * phi * phi)))
                    .cos(),
            phi,
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // denoy.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("denoy"))
    }
}

pub(super) fn denoy(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(DenoyerSemiElliptical))
}
