// adapted from PROJ src/projections/wag3.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TWO_THIRDS: f64 = 0.6666666666666666;

struct WagnerIII {
    c_x: f64,
}

impl ClassicProjection for WagnerIII {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            self.c_x * lp.lambda * (TWO_THIRDS * lp.phi).cos(),
            lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: xy.x / (self.c_x * (TWO_THIRDS * xy.y).cos()),
            phi: xy.y,
        })
    }
}

pub(super) fn wag3(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let ts = setup.parameters.radians("lat_ts")?;
    Ok(setup.projection(WagnerIII {
        c_x: ts.cos() / (2.0 * ts / 3.0).cos(),
    }))
}
