// adapted from PROJ src/projections/aitoff.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

fn aitoff_forward(lambda: f64, phi: f64) -> Coord {
    let sin_half_lambda = (0.5 * lambda).sin();
    let sin_phi = phi.sin();
    let cos_phi = phi.cos();
    // aitoff_s_forward takes alpha from atan2, acos loses the relative accuracy near the origin
    let sin_alpha = hypot(cos_phi * sin_half_lambda, sin_phi);
    let alpha_over_sin_alpha = if sin_alpha == 0.0 {
        1.0
    } else {
        sin_alpha.atan2(cos_phi * (0.5 * lambda).cos()) / sin_alpha
    };
    Coord::new(
        2.0 * cos_phi * sin_half_lambda * alpha_over_sin_alpha,
        sin_phi * alpha_over_sin_alpha,
    )
}

struct Aitoff;

impl ClassicProjection for Aitoff {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(aitoff_forward(lp.lambda, lp.phi))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // aitoff_s_inverse_closed, whose domain is the ellipse x^2 + 4 y^2 <= (2 pi)^2 covering the sphere twice
        let half_x = 0.5 * xy.x;
        let alpha = hypot(half_x, xy.y);
        if alpha > PI {
            return Err(outside_domain());
        }
        let sin_alpha = alpha.sin();
        let phi = if alpha == 0.0 {
            xy.y
        } else {
            (xy.y / alpha * sin_alpha).asin()
        };
        let lambda = 2.0 * (half_x * sin_alpha).atan2(alpha * alpha.cos());
        Ok(LambdaPhi { lambda, phi })
    }
}

struct WinkelTripel {
    cos_phi1: f64,
}

impl ClassicProjection for WinkelTripel {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let aitoff = aitoff_forward(lp.lambda, lp.phi);
        Ok(Coord::new(
            (aitoff.x + lp.lambda * self.cos_phi1) * 0.5,
            (aitoff.y + lp.phi) * 0.5,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // aitoff_s_inverse, Newton-Raphson after Bildirici and Ipbuker
        const MAX_ITERATIONS: u32 = 10;
        const MAX_ROUNDS: u32 = 20;
        const EPSILON: f64 = 1e-12;
        if xy.x.abs() < EPSILON && xy.y.abs() < EPSILON {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: 0.0,
            });
        }
        let cos_phi1 = self.cos_phi1;
        let mut phi = xy.y;
        let mut lambda = xy.x;
        let mut iteration;
        let mut round = 0;
        loop {
            iteration = 0;
            loop {
                let sl = (lambda * 0.5).sin();
                let cl = (lambda * 0.5).cos();
                let sp = phi.sin();
                let cp = phi.cos();
                let d = cp * cl;
                let c = 1.0 - d * d;
                let denominator = c.powf(1.5);
                if denominator == 0.0 {
                    return Err(outside_domain());
                }
                let d = d.acos() / denominator;
                let f1 = 0.5 * (2.0 * d * c * cp * sl + lambda * cos_phi1) - xy.x;
                let f2 = 0.5 * (d * c * sp + phi) - xy.y;
                let f1p = sl * cl * sp * cp / c - d * sp * sl;
                let f1l = 0.5 * (cp * cp * sl * sl / c + d * cp * cl * sp * sp + cos_phi1);
                let f2p = 0.5 * (sp * sp * cl / c + d * sl * sl * cp + 1.0);
                let f2l = 0.25 * (sp * cp * sl / c - d * sp * cp * cp * sl * cl);
                let determinant = f1p * f2l - f2p * f1l;
                let dl = ((f2 * f1p - f1 * f2p) / determinant) % PI;
                let dp = (f1 * f2l - f2 * f1l) / determinant;
                phi -= dp;
                lambda -= dl;
                let step_above_epsilon = dp.abs() > EPSILON || dl.abs() > EPSILON;
                if !step_above_epsilon {
                    break;
                }
                // aitoff.cpp tests iter++ < MAXITER, so an exhausted loop leaves the count one past the limit
                iteration += 1;
                if iteration > MAX_ITERATIONS {
                    break;
                }
            }
            if phi > FRAC_PI_2 {
                phi -= 2.0 * (phi - FRAC_PI_2);
            }
            if phi < -FRAC_PI_2 {
                phi -= 2.0 * (phi + FRAC_PI_2);
            }
            // aitoff_s_inverse checks the solution with the acos form of the Aitoff forward, not aitoff_s_forward's atan2 form
            let half_lambda = 0.5 * lambda;
            let d = (phi.cos() * half_lambda.cos()).acos();
            let (aitoff_x, aitoff_y) = if d != 0.0 {
                let y = 1.0 / d.sin();
                (
                    2.0 * d * phi.cos() * half_lambda.sin() * y,
                    y * (d * phi.sin()),
                )
            } else {
                (0.0, 0.0)
            };
            let x_solution = (aitoff_x + lambda * cos_phi1) * 0.5;
            let y_solution = (aitoff_y + phi) * 0.5;
            let solution_above_epsilon =
                (xy.x - x_solution).abs() > EPSILON || (xy.y - y_solution).abs() > EPSILON;
            if !solution_above_epsilon {
                break;
            }
            round += 1;
            if round > MAX_ROUNDS {
                break;
            }
        }
        // aitoff.cpp fails only when both counts stop exactly at their limit
        if iteration == MAX_ITERATIONS && round == MAX_ROUNDS {
            return Err(outside_domain());
        }
        Ok(LambdaPhi { lambda, phi })
    }
}

pub(super) fn aitoff(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Aitoff))
}

pub(super) fn wintri(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let cos_phi1 = if parameters.has("lat_1") {
        let cos_phi1 = parameters.radians("lat_1")?.cos();
        if cos_phi1 == 0.0 {
            return Err(SetupError::Refused(
                "Invalid value for lat_1: |lat_1| should be < 90°".to_string(),
            ));
        }
        cos_phi1
    } else {
        FRAC_2_PI
    };
    Ok(setup.projection(WinkelTripel { cos_phi1 }))
}
