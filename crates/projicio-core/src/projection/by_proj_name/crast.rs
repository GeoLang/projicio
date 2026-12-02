// adapted from PROJ src/projections/crast.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const XM: f64 = 0.9772050238058398;
const RXM: f64 = 1.0233267079464885;
const YM: f64 = 3.0699801238394655;
const RYM: f64 = 0.32573500793527993;
const THIRD: f64 = 0.3333333333333333;

struct CrasterParabolic;

impl ClassicProjection for CrasterParabolic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = lp.phi * THIRD;
        Ok(Coord::new(
            XM * lp.lambda * (2.0 * (phi + phi).cos() - 1.0),
            YM * phi.sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = 3.0 * (xy.y * RYM).asin();
        Ok(LambdaPhi {
            lambda: xy.x * RXM / (2.0 * ((phi + phi) * THIRD).cos() - 1.0),
            phi,
        })
    }
}

pub(super) fn crast(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(CrasterParabolic))
}
