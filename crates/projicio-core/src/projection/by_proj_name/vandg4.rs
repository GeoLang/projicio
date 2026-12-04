// adapted from PROJ src/projections/vandg4.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct VanDerGrintenIV;

impl ClassicProjection for VanDerGrintenIV {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const TOL: f64 = 1e-10;
        if lp.phi.abs() < TOL {
            return Ok(Coord::new(lp.lambda, 0.0));
        }
        if lp.lambda.abs() < TOL || (lp.phi.abs() - FRAC_PI_2).abs() < TOL {
            return Ok(Coord::new(0.0, lp.phi));
        }
        let bt = (FRAC_2_PI * lp.phi).abs();
        let bt2 = bt * bt;
        let ct = 0.5 * (bt * (8.0 - bt * (2.0 + bt2)) - 5.0) / (bt2 * (bt - 1.0));
        let ct2 = ct * ct;
        let dt = FRAC_2_PI * lp.lambda;
        let dt = dt + 1.0 / dt;
        let dt = (dt * dt - 4.0).sqrt();
        let dt = if lp.lambda.abs() - FRAC_PI_2 < 0.0 {
            -dt
        } else {
            dt
        };
        let dt2 = dt * dt;
        let x1 = bt + ct;
        let x1 = x1 * x1;
        let t = bt + 3.0 * ct;
        let ft = x1 * (bt2 + ct2 * dt2 - 1.0)
            + (1.0 - bt2) * (bt2 * (t * t + 4.0 * ct2) + ct2 * (12.0 * bt * ct + 4.0 * ct2));
        let x1 = (dt * (x1 + ct2 - 1.0) + 2.0 * ft.sqrt()) / (4.0 * x1 + dt2);
        let x = FRAC_PI_2 * x1;
        let y = FRAC_PI_2 * (1.0 + dt * x1.abs() - x1 * x1).sqrt();
        Ok(Coord::new(
            if lp.lambda < 0.0 { -x } else { x },
            if lp.phi < 0.0 { -y } else { y },
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // vandg4.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("vandg4"))
    }
}

pub(super) fn vandg4(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(VanDerGrintenIV))
}
