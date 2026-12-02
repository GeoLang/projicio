// adapted from PROJ src/projections/tobmerc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct ToblerMercator {
    k0: f64,
}

impl ClassicProjection for ToblerMercator {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        if lp.phi.abs() >= FRAC_PI_2 {
            return Err(outside_domain());
        }
        let cos_phi = lp.phi.cos();
        Ok(Coord::new(
            self.k0 * lp.lambda * cos_phi * cos_phi,
            self.k0 * lp.phi.tan().asinh(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = (xy.y / self.k0).sinh().atan();
        let cos_phi = phi.cos();
        Ok(LambdaPhi {
            lambda: xy.x / self.k0 / (cos_phi * cos_phi),
            phi,
        })
    }
}

pub(super) fn tobmerc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(ToblerMercator { k0: setup.k0 }))
}
