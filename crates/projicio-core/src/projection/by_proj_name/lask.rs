// adapted from PROJ src/projections/lask.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const A10: f64 = 0.975534;
const A12: f64 = -0.119161;
const A32: f64 = -0.0143059;
const A14: f64 = -0.0547009;
const B01: f64 = 1.00384;
const B21: f64 = 0.0802894;
const B03: f64 = 0.0998909;
const B41: f64 = 0.000199025;
const B23: f64 = -0.02855;
const B05: f64 = -0.0491032;

struct Laskowski;

impl ClassicProjection for Laskowski {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let l2 = lp.lambda * lp.lambda;
        let p2 = lp.phi * lp.phi;
        Ok(Coord::new(
            lp.lambda * (A10 + p2 * (A12 + l2 * A32 + p2 * A14)),
            lp.phi * (B01 + l2 * (B21 + p2 * B23 + l2 * B41) + p2 * (B03 + p2 * B05)),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // lask.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("lask"))
    }
}

pub(super) fn lask(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Laskowski))
}
