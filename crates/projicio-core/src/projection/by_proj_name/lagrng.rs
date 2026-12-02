// adapted from PROJ src/projections/lagrng.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1e-10;

struct Lagrange {
    a1: f64,
    a2: f64,
    hrw: f64,
    hw: f64,
    rw: f64,
    w: f64,
}

impl ClassicProjection for Lagrange {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let sin_phi = lp.phi.sin();
        if (sin_phi.abs() - 1.0).abs() < TOL {
            return Ok(Coord::new(0.0, if lp.phi < 0.0 { -2.0 } else { 2.0 }));
        }
        let v = self.a1 * ((1.0 + sin_phi) / (1.0 - sin_phi)).powf(self.hrw);
        let lambda = lp.lambda * self.rw;
        let c = 0.5 * (v + 1.0 / v) + lambda.cos();
        if c < TOL {
            return Err(outside_domain());
        }
        Ok(Coord::new(2.0 * lambda.sin() / c, (v - 1.0 / v) / c))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        if (xy.y.abs() - 2.0).abs() < TOL {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: if xy.y < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
            });
        }
        let x2 = xy.x * xy.x;
        let y2p = 2.0 + xy.y;
        let y2m = 2.0 - xy.y;
        let c = y2p * y2m - x2;
        if c.abs() < TOL {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda: self.w * (4.0 * xy.x).atan2(c),
            phi: 2.0
                * ((y2p * y2p + x2) / (self.a2 * (y2m * y2m + x2)))
                    .powf(self.hw)
                    .atan()
                - FRAC_PI_2,
        })
    }
}

pub(super) fn lagrng(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let w = if parameters.has("W") {
        parameters.number("W")?
    } else {
        2.0
    };
    if w <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for W: it should be > 0".to_string(),
        ));
    }
    let rw = 1.0 / w;
    let hrw = 0.5 * rw;
    let sin_phi1 = parameters.radians("lat_1")?.sin();
    if (sin_phi1.abs() - 1.0).abs() < TOL {
        return Err(SetupError::Refused(
            "Invalid value for lat_1: |lat_1| should be < 90°".to_string(),
        ));
    }
    let a1 = ((1.0 - sin_phi1) / (1.0 + sin_phi1)).powf(hrw);
    Ok(setup.projection(Lagrange {
        a1,
        a2: a1 * a1,
        hrw,
        hw: 0.5 * w,
        rw,
        w,
    }))
}
