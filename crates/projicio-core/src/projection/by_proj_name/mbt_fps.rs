// adapted from PROJ src/projections/mbt_fps.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C1: f64 = 0.45503;
const C2: f64 = 1.36509;
const C3: f64 = 1.41546;
const C_X: f64 = 0.22248;
const C_Y: f64 = 1.44492;
const C1_2: f64 = 0.3333333333333333;

struct McBrydeThomasFlatPoleSine;

impl ClassicProjection for McBrydeThomasFlatPoleSine {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 10;
        const LOOP_TOL: f64 = 1e-7;
        let k = C3 * lp.phi.sin();
        let mut phi = lp.phi;
        for _ in 0..ITERATIONS {
            let t = phi / C2;
            let v = (C1 * t.sin() + phi.sin() - k) / (C1_2 * t.cos() + phi.cos());
            phi -= v;
            if v.abs() < LOOP_TOL {
                break;
            }
        }
        let t = phi / C2;
        Ok(Coord::new(
            C_X * lp.lambda * (1.0 + 3.0 * phi.cos() / t.cos()),
            C_Y * t.sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let t = aasin(xy.y / C_Y)?;
        let phi = C2 * t;
        Ok(LambdaPhi {
            lambda: xy.x / (C_X * (1.0 + 3.0 * phi.cos() / t.cos())),
            phi: aasin((C1 * t.sin() + phi.sin()) / C3)?,
        })
    }
}

pub(super) fn mbt_fps(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(McBrydeThomasFlatPoleSine))
}
