// adapted from PROJ src/projections/ccon.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

struct CentralConic {
    phi1: f64,
    sin_phi1: f64,
    cot_phi1: f64,
}

impl ClassicProjection for CentralConic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let r = self.cot_phi1 - (lp.phi - self.phi1).tan();
        let angle = lp.lambda * self.sin_phi1;
        Ok(Coord::new(r * angle.sin(), self.cot_phi1 - r * angle.cos()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = self.cot_phi1 - xy.y;
        Ok(LambdaPhi {
            lambda: xy.x.atan2(y) / self.sin_phi1,
            phi: self.phi1 - (hypot(xy.x, y) - self.cot_phi1).atan(),
        })
    }
}

pub(super) fn ccon(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi1 = setup.parameters.radians("lat_1")?;
    if phi1.abs() < EPS10 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1: |lat_1| should be > 0".to_string(),
        ));
    }
    let (sin_phi1, cos_phi1) = phi1.sin_cos();
    Ok(setup.projection(CentralConic {
        phi1,
        sin_phi1,
        cot_phi1: cos_phi1 / sin_phi1,
    }))
}
