// adapted from PROJ src/projections/gall.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const YF: f64 = 1.7071067811865475;
const RYF: f64 = 0.585786437626905;

struct Gall;

impl ClassicProjection for Gall {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            FRAC_1_SQRT_2 * lp.lambda,
            YF * (0.5 * lp.phi).tan(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: SQRT_2 * xy.x,
            phi: 2.0 * (xy.y * RYF).atan(),
        })
    }
}

pub(super) fn gall(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Gall))
}
