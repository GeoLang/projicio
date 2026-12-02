// adapted from PROJ src/projections/nell.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct Nell;

impl ClassicProjection for Nell {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 10;
        const LOOP_TOL: f64 = 1e-7;
        let k = 2.0 * lp.phi.sin();
        let phi_squared = lp.phi * lp.phi;
        let mut phi = lp.phi * (1.00371 + phi_squared * (-0.0935382 + phi_squared * -0.011412));
        for _ in 0..ITERATIONS {
            let v = (phi + phi.sin() - k) / (1.0 + phi.cos());
            phi -= v;
            if v.abs() < LOOP_TOL {
                break;
            }
        }
        Ok(Coord::new(0.5 * lp.lambda * (1.0 + phi.cos()), phi))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: 2.0 * xy.x / (1.0 + xy.y.cos()),
            phi: aasin(0.5 * (xy.y + xy.y.sin()))?,
        })
    }
}

pub(super) fn nell(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Nell))
}
