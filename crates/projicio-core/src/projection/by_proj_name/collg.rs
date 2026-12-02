// adapted from PROJ src/projections/collg.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_2_SQRT_PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin_with_tolerance, asqrt};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const FYC: f64 = 1.772453850905516;
const ONE_EPS: f64 = 1.0000001;

struct Collignon;

impl ClassicProjection for Collignon {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let root = asqrt(1.0 - lp.phi.sin());
        Ok(Coord::new(
            FRAC_2_SQRT_PI * lp.lambda * root,
            FYC * (1.0 - root),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let t = xy.y / FYC - 1.0;
        let phi = aasin_with_tolerance(1.0 - t * t, ONE_EPS)?;
        let one_minus_sin_phi = 1.0 - phi.sin();
        let lambda = if one_minus_sin_phi <= 0.0 {
            0.0
        } else {
            xy.x / (FRAC_2_SQRT_PI * one_minus_sin_phi.sqrt())
        };
        Ok(LambdaPhi { lambda, phi })
    }
}

pub(super) fn collg(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Collignon))
}
