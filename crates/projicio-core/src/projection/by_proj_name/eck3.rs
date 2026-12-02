// adapted from PROJ src/projections/eck3.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::asqrt;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const THREE_OVER_PI_SQUARED: f64 = 0.3039635509270133;

struct EckertIII {
    c_x: f64,
    c_y: f64,
    a: f64,
    b: f64,
}

impl ClassicProjection for EckertIII {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            self.c_x * lp.lambda * (self.a + asqrt(1.0 - self.b * lp.phi * lp.phi)),
            self.c_y * lp.phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y / self.c_y;
        let denominator = self.c_x * (self.a + asqrt(1.0 - self.b * phi * phi));
        let lambda = if denominator == 0.0 {
            f64::INFINITY
        } else {
            xy.x / denominator
        };
        Ok(LambdaPhi { lambda, phi })
    }
}

pub(super) fn eck3(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertIII {
        c_x: 0.4222382003157712,
        c_y: 0.8444764006315424,
        a: 1.0,
        b: 0.4052847345693511,
    }))
}

pub(super) fn kav7(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertIII {
        c_x: 0.8660254037844,
        c_y: 1.0,
        a: 0.0,
        b: THREE_OVER_PI_SQUARED,
    }))
}

pub(super) fn wag6(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertIII {
        c_x: 1.0,
        c_y: 1.0,
        a: 0.0,
        b: THREE_OVER_PI_SQUARED,
    }))
}

pub(super) fn putp1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertIII {
        c_x: 1.8949,
        c_y: 0.94745,
        a: -0.5,
        b: THREE_OVER_PI_SQUARED,
    }))
}
