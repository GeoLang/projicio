// adapted from PROJ src/projections/nicol.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-10;

struct NicolosiGlobular;

impl ClassicProjection for NicolosiGlobular {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        if lp.lambda.abs() < EPS {
            return Ok(Coord::new(0.0, lp.phi));
        }
        if lp.phi.abs() < EPS {
            return Ok(Coord::new(lp.lambda, 0.0));
        }
        if (lp.lambda.abs() - FRAC_PI_2).abs() < EPS {
            return Ok(Coord::new(
                lp.lambda * lp.phi.cos(),
                FRAC_PI_2 * lp.phi.sin(),
            ));
        }
        if (lp.phi.abs() - FRAC_PI_2).abs() < EPS {
            return Ok(Coord::new(0.0, lp.phi));
        }
        let tb = FRAC_PI_2 / lp.lambda - lp.lambda / FRAC_PI_2;
        let c = lp.phi / FRAC_PI_2;
        let sp = lp.phi.sin();
        let d = (1.0 - c * c) / (sp - c);
        let tb_over_d = tb / d;
        let r2 = tb_over_d * tb_over_d;
        let m = (tb * sp / d - 0.5 * tb) / (1.0 + r2);
        let n = (sp / r2 + 0.5 * d) / (1.0 + 1.0 / r2);
        let cos_phi = lp.phi.cos();
        let x = (m * m + cos_phi * cos_phi / (1.0 + r2)).sqrt();
        let y = (n * n - (sp * sp / r2 + d * sp - 1.0) / (1.0 + 1.0 / r2)).sqrt();
        Ok(Coord::new(
            FRAC_PI_2 * (m + if lp.lambda < 0.0 { -x } else { x }),
            FRAC_PI_2 * (n + if lp.phi < 0.0 { y } else { -y }),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // nicol.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("nicol"))
    }
}

pub(super) fn nicol(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(NicolosiGlobular))
}
