// adapted from PROJ src/projections/wink2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, FRAC_PI_4, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::generic_inverse_2d;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct WinkelII {
    cos_phi1: f64,
}

impl WinkelII {
    fn forward_xy(&self, lp: LambdaPhi) -> Coord {
        const ITERATIONS: usize = 10;
        const LOOP_TOL: f64 = 1e-7;
        let y = lp.phi * FRAC_2_PI;
        let k = PI * lp.phi.sin();
        let mut phi = lp.phi * 1.8;
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let v = (phi + phi.sin() - k) / (1.0 + phi.cos());
            phi -= v;
            if v.abs() < LOOP_TOL {
                converged = true;
                break;
            }
        }
        let phi = if converged {
            phi * 0.5
        } else if phi < 0.0 {
            -FRAC_PI_2
        } else {
            FRAC_PI_2
        };
        Coord::new(
            0.5 * lp.lambda * (phi.cos() + self.cos_phi1),
            FRAC_PI_4 * (phi.sin() + y),
        )
    }
}

impl ClassicProjection for WinkelII {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(self.forward_xy(lp))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const DELTA_XY_TOLERANCE: f64 = 1e-10;
        let initial = LambdaPhi {
            lambda: xy.x,
            phi: xy.y,
        };
        generic_inverse_2d(
            xy,
            initial,
            DELTA_XY_TOLERANCE,
            |lp| Ok(self.forward_xy(lp)),
        )
    }
}

pub(super) fn wink2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(WinkelII {
        cos_phi1: setup.parameters.radians("lat_1")?.cos(),
    }))
}
