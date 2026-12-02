// adapted from PROJ src/projections/wag2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C_X: f64 = 0.92483;
const C_Y: f64 = 1.38725;
const C_P1: f64 = 0.88022;
const C_P2: f64 = 0.8855;

struct WagnerII;

impl ClassicProjection for WagnerII {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = aasin(C_P1 * (C_P2 * lp.phi).sin())?;
        Ok(Coord::new(C_X * lp.lambda * phi.cos(), C_Y * phi))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y / C_Y;
        Ok(LambdaPhi {
            lambda: xy.x / (C_X * phi.cos()),
            phi: aasin(phi.sin() / C_P1)? / C_P2,
        })
    }
}

pub(super) fn wag2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(WagnerII))
}
