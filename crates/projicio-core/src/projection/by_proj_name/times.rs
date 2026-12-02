// adapted from PROJ src/projections/times.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_4;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct Times;

impl ClassicProjection for Times {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let t = (lp.phi / 2.0).tan();
        let s = (FRAC_PI_4 * t).sin();
        let s2 = s * s;
        Ok(Coord::new(
            lp.lambda * (0.74482 - 0.34588 * s2),
            1.70711 * t,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let t = xy.y / 1.70711;
        let s = (FRAC_PI_4 * t).sin();
        let s2 = s * s;
        Ok(LambdaPhi {
            lambda: xy.x / (0.74482 - 0.34588 * s2),
            phi: 2.0 * t.atan(),
        })
    }
}

pub(super) fn times(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Times))
}
