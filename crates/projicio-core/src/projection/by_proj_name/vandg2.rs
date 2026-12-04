// adapted from PROJ src/projections/vandg2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_2_PI, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1e-10;

struct VanDerGrintenIIOrIII {
    name: &'static str,
    van_der_grinten_iii: bool,
}

impl ClassicProjection for VanDerGrintenIIOrIII {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let bt = (FRAC_2_PI * lp.phi).abs();
        let ct = 1.0 - bt * bt;
        let ct = if ct < 0.0 { 0.0 } else { ct.sqrt() };
        if lp.lambda.abs() < TOL {
            let signed_bt = if lp.phi < 0.0 { -bt } else { bt };
            return Ok(Coord::new(0.0, PI * signed_bt / (1.0 + ct)));
        }
        let at = 0.5 * (PI / lp.lambda - lp.lambda / PI).abs();
        let (x, y) = if self.van_der_grinten_iii {
            let x1 = bt / (1.0 + ct);
            (PI * ((at * at + 1.0 - x1 * x1).sqrt() - at), PI * x1)
        } else {
            let x1 = (ct * (1.0 + at * at).sqrt() - at * ct * ct) / (1.0 + at * at * bt * bt);
            (PI * x1, PI * (1.0 - x1 * (x1 + 2.0 * at) + TOL).sqrt())
        };
        Ok(Coord::new(
            if lp.lambda < 0.0 { -x } else { x },
            if lp.phi < 0.0 { -y } else { y },
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // vandg2.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation(self.name))
    }
}

pub(super) fn vandg2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(VanDerGrintenIIOrIII {
        name: "vandg2",
        van_der_grinten_iii: false,
    }))
}

pub(super) fn vandg3(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(VanDerGrintenIIOrIII {
        name: "vandg3",
        van_der_grinten_iii: true,
    }))
}
