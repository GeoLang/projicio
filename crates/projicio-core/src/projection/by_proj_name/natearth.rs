// adapted from PROJ src/projections/natearth.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const A0: f64 = 0.8707;
const A1: f64 = -0.131979;
const A2: f64 = -0.013791;
const A3: f64 = 0.003971;
const A4: f64 = -0.001529;
const B0: f64 = 1.007226;
const B1: f64 = 0.015085;
const B2: f64 = -0.044475;
const B3: f64 = 0.028874;
const B4: f64 = -0.005916;
const C0: f64 = B0;
const C1: f64 = 3.0 * B1;
const C2: f64 = 7.0 * B2;
const C3: f64 = 9.0 * B3;
const C4: f64 = 11.0 * B4;

struct NaturalEarth;

impl ClassicProjection for NaturalEarth {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi2 = lp.phi * lp.phi;
        let phi4 = phi2 * phi2;
        Ok(Coord::new(
            lp.lambda * (A0 + phi2 * (A1 + phi2 * (A2 + phi4 * phi2 * (A3 + phi2 * A4)))),
            lp.phi * (B0 + phi2 * (B1 + phi4 * (B2 + B3 * phi2 + B4 * phi4))),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 100;
        const EPS: f64 = 1e-11;
        let max_y = 0.8707 * 0.52 * PI;
        let y = xy.y.clamp(-max_y, max_y);
        let mut yc = y;
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let y2 = yc * yc;
            let y4 = y2 * y2;
            let f = (yc * (B0 + y2 * (B1 + y4 * (B2 + B3 * y2 + B4 * y4)))) - y;
            let fder = C0 + y2 * (C1 + y4 * (C2 + C3 * y2 + C4 * y4));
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
        Ok(LambdaPhi {
            lambda: xy.x / (A0 + y2 * (A1 + y2 * (A2 + y2 * y2 * y2 * (A3 + y2 * A4)))),
            phi: yc,
        })
    }
}

pub(super) fn natearth(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(NaturalEarth))
}
