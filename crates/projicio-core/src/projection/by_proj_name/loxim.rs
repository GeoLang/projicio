// adapted from PROJ src/projections/loxim.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-8;

struct Loximuthal {
    phi1: f64,
    cos_phi1: f64,
    tan_phi1: f64,
}

impl Loximuthal {
    fn is_near_a_pole(half_angle_from_south_pole: f64) -> bool {
        half_angle_from_south_pole.abs() < EPS
            || (half_angle_from_south_pole.abs() - FRAC_PI_2).abs() < EPS
    }
}

impl ClassicProjection for Loximuthal {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let y = lp.phi - self.phi1;
        if y.abs() < EPS {
            return Ok(Coord::new(lp.lambda * self.cos_phi1, y));
        }
        let x = FRAC_PI_4 + 0.5 * lp.phi;
        if Self::is_near_a_pole(x) {
            return Ok(Coord::new(0.0, y));
        }
        Ok(Coord::new(
            lp.lambda * y / (x.tan() / self.tan_phi1).ln(),
            y,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = xy.y + self.phi1;
        if xy.y.abs() < EPS {
            return Ok(LambdaPhi {
                lambda: xy.x / self.cos_phi1,
                phi,
            });
        }
        let lambda = FRAC_PI_4 + 0.5 * phi;
        if Self::is_near_a_pole(lambda) {
            return Ok(LambdaPhi { lambda: 0.0, phi });
        }
        Ok(LambdaPhi {
            lambda: xy.x * (lambda.tan() / self.tan_phi1).ln() / xy.y,
            phi,
        })
    }
}

pub(super) fn loxim(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi1 = setup.parameters.radians("lat_1")?;
    let cos_phi1 = phi1.cos();
    if cos_phi1 < EPS {
        return Err(SetupError::Refused(
            "Invalid value for lat_1: |lat_1| should be < 90°".to_string(),
        ));
    }
    Ok(setup.projection(Loximuthal {
        phi1,
        cos_phi1,
        tan_phi1: (FRAC_PI_4 + 0.5 * phi1).tan(),
    }))
}
