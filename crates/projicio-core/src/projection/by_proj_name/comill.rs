// adapted from PROJ src/projections/comill.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const K1: f64 = 0.9902;
const K2: f64 = 0.1604;
const K3: f64 = -0.03054;

struct CompactMiller;

impl ClassicProjection for CompactMiller {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let lat_sq = lp.phi * lp.phi;
        Ok(Coord::new(
            lp.lambda,
            lp.phi * (K1 + lat_sq * (K2 + K3 * lat_sq)),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const C1: f64 = K1;
        const C2: f64 = 3.0 * K2;
        const C3: f64 = 5.0 * K3;
        const EPS: f64 = 1e-11;
        const MAX_Y: f64 = 0.6000207669862655 * PI;
        const MAX_ITER: usize = 100;
        let y = xy.y.clamp(-MAX_Y, MAX_Y);
        let mut yc = y;
        for _ in 0..MAX_ITER {
            let y2 = yc * yc;
            let f = (yc * (K1 + y2 * (K2 + K3 * y2))) - y;
            let fder = C1 + y2 * (C2 + C3 * y2);
            let tol = f / fder;
            yc -= tol;
            if tol.abs() < EPS {
                return Ok(LambdaPhi {
                    lambda: xy.x,
                    phi: yc,
                });
            }
        }
        Err(outside_domain())
    }
}

pub(super) fn comill(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(CompactMiller))
}
