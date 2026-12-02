// adapted from PROJ src/projections/eck1.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_1_PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const FC: f64 = 0.9213177319235613;

struct EckertI;

impl ClassicProjection for EckertI {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            FC * lp.lambda * (1.0 - FRAC_1_PI * lp.phi.abs()),
            FC * lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y / FC;
        Ok(LambdaPhi {
            lambda: xy.x / (FC * (1.0 - FRAC_1_PI * phi.abs())),
            phi,
        })
    }
}

pub(super) fn eck1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertI))
}
