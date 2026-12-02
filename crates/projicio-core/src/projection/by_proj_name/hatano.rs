// adapted from PROJ src/projections/hatano.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin_with_tolerance;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-7;
const ONE_TOL: f64 = 1.000001;
const CN: f64 = 2.67595;
const CS: f64 = 2.43763;
const RCN: f64 = 0.3736990601468637;
const RCS: f64 = 0.4102345310814193;
const FYCN: f64 = 1.75859;
const FYCS: f64 = 1.93052;
const RYCN: f64 = 0.5686373742600607;
const RYCS: f64 = 0.5179951515653813;
const FXC: f64 = 0.85;
const RXC: f64 = 1.1764705882352942;

struct HatanoAsymmetricalEqualArea;

impl ClassicProjection for HatanoAsymmetricalEqualArea {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 20;
        let c = lp.phi.sin() * if lp.phi < 0.0 { CS } else { CN };
        let mut phi = lp.phi;
        for _ in 0..ITERATIONS {
            let step = (phi + phi.sin() - c) / (1.0 + phi.cos());
            phi -= step;
            if step.abs() < EPS {
                break;
            }
        }
        let half_phi = 0.5 * phi;
        Ok(Coord::new(
            FXC * lp.lambda * half_phi.cos(),
            half_phi.sin() * if half_phi < 0.0 { FYCS } else { FYCN },
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let south = xy.y < 0.0;
        let theta = aasin_with_tolerance(xy.y * if south { RYCS } else { RYCN }, ONE_TOL)?;
        let lambda = RXC * xy.x / theta.cos();
        let two_theta = theta + theta;
        let sin_phi = (two_theta + two_theta.sin()) * if south { RCS } else { RCN };
        Ok(LambdaPhi {
            lambda,
            phi: aasin_with_tolerance(sin_phi, ONE_TOL)?,
        })
    }
}

pub(super) fn hatano(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(HatanoAsymmetricalEqualArea))
}
