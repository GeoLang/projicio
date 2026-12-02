// adapted from PROJ src/projections/cc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct CentralCylindrical;

impl ClassicProjection for CentralCylindrical {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const EPS10: f64 = 1e-10;
        if (lp.phi.abs() - FRAC_PI_2).abs() <= EPS10 {
            return Err(outside_domain());
        }
        Ok(Coord::new(lp.lambda, lp.phi.tan()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: xy.x,
            phi: xy.y.atan(),
        })
    }
}

pub(super) fn cc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(CentralCylindrical))
}
