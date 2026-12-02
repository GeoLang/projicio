// adapted from PROJ src/projections/putp5.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C: f64 = 1.01346;
const D: f64 = 1.2158542;

struct PutninsP5 {
    a: f64,
    b: f64,
}

impl ClassicProjection for PutninsP5 {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            C * lp.lambda * (self.a - self.b * (1.0 + D * lp.phi * lp.phi).sqrt()),
            C * lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y / C;
        Ok(LambdaPhi {
            lambda: xy.x / (C * (self.a - self.b * (1.0 + D * phi * phi).sqrt())),
            phi,
        })
    }
}

pub(super) fn putp5(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP5 { a: 2.0, b: 1.0 }))
}

pub(super) fn putp5p(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP5 { a: 1.5, b: 0.5 }))
}
