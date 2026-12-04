// adapted from PROJ src/projections/boggs.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-7;
const FXC: f64 = 2.00276;
const FXC2: f64 = 1.11072;
const FYC: f64 = 0.49931;

struct BoggsEumorphic;

impl ClassicProjection for BoggsEumorphic {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 20;
        if (lp.phi.abs() - FRAC_PI_2).abs() < EPS {
            // boggs.cpp leaves theta unhalved at the poles
            return Ok(Coord::new(0.0, FYC * (lp.phi + SQRT_2 * lp.phi.sin())));
        }
        let c = lp.phi.sin() * PI;
        let mut theta = lp.phi;
        for _ in 0..ITERATIONS {
            let step = (theta + theta.sin() - c) / (1.0 + theta.cos());
            theta -= step;
            if step.abs() < EPS {
                break;
            }
        }
        theta *= 0.5;
        Ok(Coord::new(
            FXC * lp.lambda / (1.0 / lp.phi.cos() + FXC2 / theta.cos()),
            FYC * (lp.phi + SQRT_2 * theta.sin()),
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // boggs.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("boggs"))
    }
}

pub(super) fn boggs(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(BoggsEumorphic))
}
