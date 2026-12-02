// adapted from PROJ src/projections/hammer.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin, aatan2, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct Hammer {
    w: f64,
    m: f64,
    rm: f64,
}

impl ClassicProjection for Hammer {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let cos_phi = lp.phi.cos();
        let lambda = lp.lambda * self.w;
        let denominator = 1.0 + cos_phi * lambda.cos();
        if denominator == 0.0 {
            return Err(outside_domain());
        }
        let d = (2.0 / denominator).sqrt();
        Ok(Coord::new(
            self.m * d * cos_phi * lambda.sin(),
            self.rm * d * lp.phi.sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const EPS: f64 = 1e-10;
        let z = (1.0 - 0.25 * self.w * self.w * xy.x * xy.x - 0.25 * xy.y * xy.y).sqrt();
        if (2.0 * z * z - 1.0).abs() < EPS {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda: aatan2(self.w * xy.x * z, 2.0 * z * z - 1.0) / self.w,
            phi: aasin(z * xy.y)?,
        })
    }
}

pub(super) fn hammer(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let w = if parameters.has("W") {
        let w = parameters.number("W")?.abs();
        if w <= 0.0 {
            return Err(SetupError::Refused(
                "Invalid value for W: it should be > 0".to_string(),
            ));
        }
        w
    } else {
        0.5
    };
    let m = if parameters.has("M") {
        let m = parameters.number("M")?.abs();
        if m <= 0.0 {
            return Err(SetupError::Refused(
                "Invalid value for M: it should be > 0".to_string(),
            ));
        }
        m
    } else {
        1.0
    };
    Ok(setup.projection(Hammer {
        w,
        m: m / w,
        rm: 1.0 / m,
    }))
}
