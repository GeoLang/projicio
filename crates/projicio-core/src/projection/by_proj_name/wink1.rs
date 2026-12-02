// adapted from PROJ src/projections/wink1.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct WinkelI {
    cos_phi1: f64,
}

impl ClassicProjection for WinkelI {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            0.5 * lp.lambda * (self.cos_phi1 + lp.phi.cos()),
            lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: 2.0 * xy.x / (self.cos_phi1 + xy.y.cos()),
            phi: xy.y,
        })
    }
}

pub(super) fn wink1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(WinkelI {
        cos_phi1: setup.parameters.radians("lat_ts")?.cos(),
    }))
}
