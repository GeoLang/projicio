// adapted from PROJ src/projections/patterson.cpp, copyright (c) 2014 Bojan Savric, licensed under the Apache License, Version 2.0, see LICENSES/Apache-2.0.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const K1: f64 = 1.0148;
const K2: f64 = 0.23185;
const K3: f64 = -0.14499;
const K4: f64 = 0.02406;

struct Patterson;

impl ClassicProjection for Patterson {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi_squared = lp.phi * lp.phi;
        Ok(Coord::new(
            lp.lambda,
            lp.phi
                * (K1 + phi_squared * phi_squared * (K2 + phi_squared * (K3 + K4 * phi_squared))),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const C1: f64 = K1;
        const C2: f64 = 5.0 * K2;
        const C3: f64 = 7.0 * K3;
        const C4: f64 = 9.0 * K4;
        const EPS11: f64 = 1.0e-11;
        const MAX_Y: f64 = 1.790857183;
        const ITERATIONS: usize = 100;
        // patterson.cpp starts Newton-Raphson from the unclamped y and clamps only the target
        let mut yc = xy.y;
        let y = xy.y.clamp(-MAX_Y, MAX_Y);
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let y2 = yc * yc;
            let f = (yc * (K1 + y2 * y2 * (K2 + y2 * (K3 + K4 * y2)))) - y;
            let fder = C1 + y2 * y2 * (C2 + y2 * (C3 + C4 * y2));
            let tol = f / fder;
            yc -= tol;
            if tol.abs() < EPS11 {
                converged = true;
                break;
            }
        }
        if !converged {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda: xy.x,
            phi: yc,
        })
    }
}

pub(super) fn patterson(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Patterson))
}
