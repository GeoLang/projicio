// adapted from PROJ src/projections/putp3.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C: f64 = 0.79788456;
const RPISQ: f64 = 0.1013211836;

struct PutninsP3 {
    a: f64,
}

impl ClassicProjection for PutninsP3 {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            C * lp.lambda * (1.0 - self.a * lp.phi * lp.phi),
            C * lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y / C;
        Ok(LambdaPhi {
            lambda: xy.x / (C * (1.0 - self.a * phi * phi)),
            phi,
        })
    }
}

pub(super) fn putp3(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP3 { a: 4.0 * RPISQ }))
}

pub(super) fn putp3p(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP3 { a: 2.0 * RPISQ }))
}
