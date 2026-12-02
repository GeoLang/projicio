// adapted from PROJ src/projections/fahey.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::asqrt;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const FXC: f64 = 0.819152;
const FYC: f64 = 1.819152;
const TOL: f64 = 1e-6;

struct Fahey;

impl ClassicProjection for Fahey {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let t = (0.5 * lp.phi).tan();
        Ok(Coord::new(FXC * lp.lambda * asqrt(1.0 - t * t), FYC * t))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let t = xy.y / FYC;
        let one_minus_t_squared = 1.0 - t * t;
        let lambda = if one_minus_t_squared.abs() < TOL {
            0.0
        } else {
            xy.x / (FXC * one_minus_t_squared.sqrt())
        };
        Ok(LambdaPhi {
            lambda,
            phi: 2.0 * t.atan(),
        })
    }
}

pub(super) fn fahey(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Fahey))
}
