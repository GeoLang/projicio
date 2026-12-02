// adapted from PROJ src/projections/natearth2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const A0: f64 = 0.84719;
const A1: f64 = -0.13063;
const A2: f64 = -0.04515;
const A3: f64 = 0.05494;
const A4: f64 = -0.02326;
const A5: f64 = 0.00331;
const B0: f64 = 1.01183;
const B1: f64 = -0.02625;
const B2: f64 = 0.01926;
const B3: f64 = -0.00396;
const C0: f64 = B0;
const C1: f64 = 9.0 * B1;
const C2: f64 = 11.0 * B2;
const C3: f64 = 13.0 * B3;

struct NaturalEarthII;

impl ClassicProjection for NaturalEarthII {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi2 = lp.phi * lp.phi;
        let phi4 = phi2 * phi2;
        let phi6 = phi2 * phi4;
        Ok(Coord::new(
            lp.lambda * (A0 + A1 * phi2 + phi6 * phi6 * (A2 + A3 * phi2 + A4 * phi4 + A5 * phi6)),
            lp.phi * (B0 + phi4 * phi4 * (B1 + B2 * phi2 + B3 * phi4)),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 100;
        const EPS: f64 = 1e-11;
        let max_y = 0.84719 * 0.535117535153096 * PI;
        let y = xy.y.clamp(-max_y, max_y);
        let mut yc = y;
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let y2 = yc * yc;
            let y4 = y2 * y2;
            let f = (yc * (B0 + y4 * y4 * (B1 + B2 * y2 + B3 * y4))) - y;
            let fder = C0 + y4 * y4 * (C1 + C2 * y2 + C3 * y4);
            let tol = f / fder;
            yc -= tol;
            if tol.abs() < EPS {
                converged = true;
                break;
            }
        }
        if !converged {
            return Err(outside_domain());
        }
        let y2 = yc * yc;
        let y4 = y2 * y2;
        let y6 = y2 * y4;
        Ok(LambdaPhi {
            lambda: xy.x / (A0 + A1 * y2 + y6 * y6 * (A2 + A3 * y2 + A4 * y4 + A5 * y6)),
            phi: yc,
        })
    }
}

pub(super) fn natearth2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(NaturalEarthII))
}
