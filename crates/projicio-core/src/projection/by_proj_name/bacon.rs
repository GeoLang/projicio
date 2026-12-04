// adapted from PROJ src/projections/bacon.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::no_inverse_operation;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const HALF_PI_SQUARED: f64 = 2.4674011002723395;
const EPS: f64 = 1e-10;

struct Globular {
    name: &'static str,
    y_from_sine_of_latitude: bool,
    ortelius: bool,
}

impl ClassicProjection for Globular {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let y = if self.y_from_sine_of_latitude {
            FRAC_PI_2 * lp.phi.sin()
        } else {
            lp.phi
        };
        let ax = lp.lambda.abs();
        if ax < EPS {
            return Ok(Coord::new(0.0, y));
        }
        let x = if self.ortelius && ax >= FRAC_PI_2 {
            (HALF_PI_SQUARED - lp.phi * lp.phi + EPS).sqrt() + ax - FRAC_PI_2
        } else {
            let f = 0.5 * (HALF_PI_SQUARED / ax + ax);
            ax - f + (f * f - y * y).sqrt()
        };
        Ok(Coord::new(if lp.lambda < 0.0 { -x } else { x }, y))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // bacon.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation(self.name))
    }
}

pub(super) fn bacon(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Globular {
        name: "bacon",
        y_from_sine_of_latitude: true,
        ortelius: false,
    }))
}

pub(super) fn apian(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Globular {
        name: "apian",
        y_from_sine_of_latitude: false,
        ortelius: false,
    }))
}

pub(super) fn ortel(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Globular {
        name: "ortel",
        y_from_sine_of_latitude: false,
        ortelius: true,
    }))
}
