// adapted from PROJ src/projections/urmfps.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::aasin;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const C_X: f64 = 0.8773826753;
const C_Y: f64 = 1.139753528477;

struct UrmaevFlatPolarSinusoidal {
    n: f64,
    c_y: f64,
}

impl UrmaevFlatPolarSinusoidal {
    fn new(n: f64) -> Self {
        Self { n, c_y: C_Y / n }
    }
}

impl ClassicProjection for UrmaevFlatPolarSinusoidal {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = aasin(self.n * lp.phi.sin())?;
        Ok(Coord::new(C_X * lp.lambda * phi.cos(), self.c_y * phi))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = xy.y / self.c_y;
        Ok(LambdaPhi {
            lambda: xy.x / (C_X * y.cos()),
            phi: aasin(y.sin() / self.n)?,
        })
    }
}

pub(super) fn urmfps(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    if !parameters.has("n") {
        return Err(SetupError::MissingArgument(
            "Missing parameter n.".to_string(),
        ));
    }
    let n = parameters.number("n")?;
    if n <= 0.0 || n > 1.0 {
        return Err(SetupError::Refused(
            "Invalid value for n: it should be in ]0,1] range.".to_string(),
        ));
    }
    Ok(setup.projection(UrmaevFlatPolarSinusoidal::new(n)))
}

pub(super) fn wag1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(UrmaevFlatPolarSinusoidal::new(0.8660254037844386)))
}
