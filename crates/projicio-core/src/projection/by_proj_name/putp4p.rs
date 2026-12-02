// adapted from PROJ src/projections/putp4p.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct PutninsP4Prime {
    c_x: f64,
    c_y: f64,
}

impl ClassicProjection for PutninsP4Prime {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = aasin(0.883883476 * lp.phi.sin())?;
        let x = self.c_x * lp.lambda * phi.cos();
        let phi = phi * 0.333333333333333;
        Ok(Coord::new(x / phi.cos(), self.c_y * phi.sin()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = aasin(xy.y / self.c_y)?;
        let lambda = xy.x * phi.cos() / self.c_x;
        let phi = phi * 3.0;
        Ok(LambdaPhi {
            lambda: lambda / phi.cos(),
            phi: aasin(1.13137085 * phi.sin())?,
        })
    }
}

pub(super) fn putp4p(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP4Prime {
        c_x: 0.874038744,
        c_y: 3.883251825,
    }))
}

pub(super) fn weren(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(PutninsP4Prime {
        c_x: 1.0,
        c_y: 4.442882938,
    }))
}
