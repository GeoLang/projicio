// adapted from PROJ src/projections/mbtfpq.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin_with_tolerance;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-7;
const ONE_TOL: f64 = 1.000001;
const C: f64 = 1.7071067811865475;
const RC: f64 = 0.585786437626905;
const FYC: f64 = 1.874758284622695;
const RYC: f64 = 0.533402096794177;
const FXC: f64 = 0.3124597141037825;
const RXC: f64 = 3.2004125807650623;

struct McBrydeThomasFlatPolarQuartic;

impl ClassicProjection for McBrydeThomasFlatPolarQuartic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 20;
        let c = C * lp.phi.sin();
        let mut phi = lp.phi;
        for _ in 0..ITERATIONS {
            let step = ((0.5 * phi).sin() + phi.sin() - c) / (0.5 * (0.5 * phi).cos() + phi.cos());
            phi -= step;
            if step.abs() < EPS {
                break;
            }
        }
        Ok(Coord::new(
            FXC * lp.lambda * (1.0 + 2.0 * phi.cos() / (0.5 * phi).cos()),
            FYC * (0.5 * phi).sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let t = RYC * xy.y;
        let theta = 2.0 * aasin_with_tolerance(t, ONE_TOL)?;
        // mbtfpq.cpp takes t as plus or minus one where it rounds theta to plus or minus pi
        let t = t.clamp(-1.0, 1.0);
        let lambda = RXC * xy.x / (1.0 + 2.0 * theta.cos() / (0.5 * theta).cos());
        Ok(LambdaPhi {
            lambda,
            phi: aasin_with_tolerance(RC * (t + theta.sin()), ONE_TOL)?,
        })
    }
}

pub(super) fn mbtfpq(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(McBrydeThomasFlatPolarQuartic))
}
