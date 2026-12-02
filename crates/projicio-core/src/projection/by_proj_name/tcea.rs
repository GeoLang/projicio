// adapted from PROJ src/projections/tcea.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct TransverseCylindricalEqualArea {
    k0: f64,
    phi0: f64,
}

impl ClassicProjection for TransverseCylindricalEqualArea {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(
            lp.phi.cos() * lp.lambda.sin() / self.k0,
            self.k0 * (lp.phi.tan().atan2(lp.lambda.cos()) - self.phi0),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = xy.y / self.k0 + self.phi0;
        let x = xy.x * self.k0;
        let t = (1.0 - x * x).sqrt();
        Ok(LambdaPhi {
            lambda: x.atan2(t * y.cos()),
            phi: (t * y.sin()).asin(),
        })
    }
}

pub(super) fn tcea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(TransverseCylindricalEqualArea {
        k0: setup.k0,
        phi0: setup.phi0,
    }))
}
