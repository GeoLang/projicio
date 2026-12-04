// adapted from PROJ src/projections/urm5.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin, no_inverse_operation};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct UrmaevV {
    m: f64,
    rmn: f64,
    q3: f64,
    n: f64,
}

impl ClassicProjection for UrmaevV {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = aasin(self.n * lp.phi.sin())?;
        let phi_squared = phi * phi;
        Ok(Coord::new(
            self.m * lp.lambda * phi.cos(),
            phi * (1.0 + phi_squared * self.q3) * self.rmn,
        ))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // urm5.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("urm5"))
    }
}

pub(super) fn urm5(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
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
    let q3 = parameters.number("q")? / 3.0;
    let alpha = parameters.radians("alpha")?;
    let t = n * alpha.sin();
    let denominator = (1.0 - t * t).sqrt();
    if denominator == 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for n / alpha: n * sin(|alpha|) should be < 1.".to_string(),
        ));
    }
    let m = alpha.cos() / denominator;
    Ok(setup.projection(UrmaevV {
        m,
        rmn: 1.0 / (m * n),
        q3,
        n,
    }))
}
