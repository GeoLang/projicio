// adapted from PROJ src/projections/mbtfpp.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin_with_tolerance;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const CSY: f64 = 0.9525793444156804;
const FXC: f64 = 0.9258200997725514;
const FYC: f64 = 3.401680257083045;
const C23: f64 = 0.6666666666666666;
const C13: f64 = 0.3333333333333333;
const ONE_EPS: f64 = 1.0000001;

struct McBrydeThomasFlatPolarParabolic;

impl ClassicProjection for McBrydeThomasFlatPolarParabolic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = (CSY * lp.phi.sin()).asin();
        Ok(Coord::new(
            FXC * lp.lambda * (2.0 * (C23 * phi).cos() - 1.0),
            FYC * (C13 * phi).sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = 3.0 * aasin_with_tolerance(xy.y / FYC, ONE_EPS)?;
        Ok(LambdaPhi {
            lambda: xy.x / (FXC * (2.0 * (C23 * phi).cos() - 1.0)),
            phi: aasin_with_tolerance(phi.sin() / CSY, ONE_EPS)?,
        })
    }
}

pub(super) fn mbtfpp(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(McBrydeThomasFlatPolarParabolic))
}
