// adapted from PROJ src/projections/sts.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct SineTangentSeries {
    c_x: f64,
    c_y: f64,
    c_p: f64,
    tangent: bool,
}

impl SineTangentSeries {
    fn new(p: f64, q: f64, tangent: bool) -> Self {
        // sts.cpp setup
        Self {
            c_x: q / p,
            c_y: p,
            c_p: 1.0 / q,
            tangent,
        }
    }
}

impl ClassicProjection for SineTangentSeries {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let x = self.c_x * lp.lambda * lp.phi.cos();
        let phi = lp.phi * self.c_p;
        let c = phi.cos();
        if self.tangent {
            return Ok(Coord::new(x * (c * c), self.c_y * phi.tan()));
        }
        Ok(Coord::new(x / c, self.c_y * phi.sin()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = xy.y / self.c_y;
        let phi = if self.tangent { y.atan() } else { aasin(y)? };
        let c = phi.cos();
        let phi = phi / self.c_p;
        let lambda = xy.x / (self.c_x * phi.cos());
        let lambda = if self.tangent {
            lambda / (c * c)
        } else {
            lambda * c
        };
        Ok(LambdaPhi { lambda, phi })
    }
}

pub(super) fn fouc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(SineTangentSeries::new(2.0, 2.0, true)))
}

pub(super) fn kav5(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(SineTangentSeries::new(1.50488, 1.35439, false)))
}

pub(super) fn qua_aut(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(SineTangentSeries::new(2.0, 2.0, false)))
}

pub(super) fn mbt_s(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(SineTangentSeries::new(1.48875, 1.36509, false)))
}
