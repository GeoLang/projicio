// adapted from PROJ src/projections/eck2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const FXC: f64 = 0.46065886596178063;
const FYC: f64 = 1.4472025091165353;
const C13: f64 = 0.3333333333333333;
const ONE_EPS: f64 = 1.0000001;

struct EckertII;

impl ClassicProjection for EckertII {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let root = (4.0 - 3.0 * lp.phi.abs().sin()).sqrt();
        let y = FYC * (2.0 - root);
        Ok(Coord::new(
            FXC * lp.lambda * root,
            if lp.phi < 0.0 { -y } else { y },
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let root = 2.0 - xy.y.abs() / FYC;
        let lambda = xy.x / (FXC * root);
        let sin_phi = (4.0 - root * root) * C13;
        let phi = if sin_phi.abs() >= 1.0 {
            if sin_phi.abs() > ONE_EPS {
                return Err(outside_domain());
            }
            if sin_phi < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 }
        } else {
            sin_phi.asin()
        };
        Ok(LambdaPhi {
            lambda,
            phi: if xy.y < 0.0 { -phi } else { phi },
        })
    }
}

pub(super) fn eck2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(EckertII))
}
