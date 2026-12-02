// adapted from PROJ src/projections/eck5.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const XF: f64 = 0.4410127717245515;
const RXF: f64 = 2.267508027238226;
const YF: f64 = 0.882025543449103;
const RYF: f64 = 1.133754013619113;

struct EckertV;

impl ClassicProjection for EckertV {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            XF * (1.0 + lp.phi.cos()) * lp.lambda,
            YF * lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = RYF * xy.y;
        Ok(LambdaPhi {
            lambda: RXF * xy.x / (1.0 + phi.cos()),
            phi,
        })
    }
}

pub(super) fn eck5(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertV))
}
