// adapted from PROJ src/projections/tcc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{no_inverse_operation, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct TransverseCentralCylindrical;

impl ClassicProjection for TransverseCentralCylindrical {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const EPS10: f64 = 1e-10;
        let b = lp.phi.cos() * lp.lambda.sin();
        let bt = 1.0 - b * b;
        if bt < EPS10 {
            return Err(outside_domain());
        }
        Ok(Coord::new(
            b / bt.sqrt(),
            lp.phi.tan().atan2(lp.lambda.cos()),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // tcc.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("tcc"))
    }
}

pub(super) fn tcc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(TransverseCentralCylindrical))
}
