// adapted from PROJ src/projections/mill.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_4;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct Miller;

impl ClassicProjection for Miller {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            lp.lambda,
            (FRAC_PI_4 + lp.phi * 0.4).tan().ln() * 1.25,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: xy.x,
            phi: 2.5 * ((0.8 * xy.y).exp().atan() - FRAC_PI_4),
        })
    }
}

pub(super) fn mill(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Miller))
}
