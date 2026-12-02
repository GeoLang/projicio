// adapted from PROJ src/projections/nell_h.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct NellHammer;

impl ClassicProjection for NellHammer {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            0.5 * lp.lambda * (1.0 + lp.phi.cos()),
            2.0 * (lp.phi - (0.5 * lp.phi).tan()),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 9;
        const EPS: f64 = 1e-7;
        let p = 0.5 * xy.y;
        let mut phi = 0.0_f64;
        for _ in 0..ITERATIONS {
            let c = (0.5 * phi).cos();
            let v = (phi - (phi / 2.0).tan() - p) / (1.0 - 0.5 / (c * c));
            phi -= v;
            if v.abs() < EPS {
                return Ok(LambdaPhi {
                    lambda: 2.0 * xy.x / (1.0 + phi.cos()),
                    phi,
                });
            }
        }
        Ok(LambdaPhi {
            lambda: 2.0 * xy.x,
            phi: if p < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
        })
    }
}

pub(super) fn nell_h(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(NellHammer))
}
