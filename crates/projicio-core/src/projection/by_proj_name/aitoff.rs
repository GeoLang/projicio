// adapted from PROJ src/projections/aitoff.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

#[derive(Clone, Copy)]
enum AitoffMode {
    Aitoff,
    WinkelTripel { cos_phi1: f64 },
}

struct Aitoff {
    mode: AitoffMode,
}

impl Aitoff {
    fn forward_xy(&self, lambda: f64, phi: f64) -> Coord {
        let c = 0.5 * lambda;
        let d = (phi.cos() * c.cos()).acos();
        let (x, y) = if d != 0.0 {
            let y = 1.0 / d.sin();
            (2.0 * d * phi.cos() * c.sin() * y, y * (d * phi.sin()))
        } else {
            (0.0, 0.0)
        };
        match self.mode {
            AitoffMode::Aitoff => Coord::new(x, y),
            AitoffMode::WinkelTripel { cos_phi1 } => {
                Coord::new((x + lambda * cos_phi1) * 0.5, (y + phi) * 0.5)
            }
        }
    }
}

impl ClassicProjection for Aitoff {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(self.forward_xy(lp.lambda, lp.phi))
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
                let mut f1 = 2.0 * d * c * cp * sl;
                let mut f2 = d * c * sp;
                let mut f1p = 2.0 * (sl * cl * sp * cp / c - d * sp * sl);
                let mut f1l = cp * cp * sl * sl / c + d * cp * cl * sp * sp;
                let mut f2p = sp * sp * cl / c + d * sl * sl * cp;
                let mut f2l = 0.5 * (sp * cp * sl / c - d * sp * cp * cp * sl * cl);
                if let AitoffMode::WinkelTripel { cos_phi1 } = self.mode {
                    f1 = 0.5 * (f1 + lambda * cos_phi1);
                    f2 = 0.5 * (f2 + phi);
                    f1p *= 0.5;
                    f1l = 0.5 * (f1l + cos_phi1);
                    f2p = 0.5 * (f2p + 1.0);
                    f2l *= 0.5;
                }
                f1 -= xy.x;
                f2 -= xy.y;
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
            let at_pole = (phi.abs() - FRAC_PI_2).abs() < EPSILON;
            if at_pole && matches!(self.mode, AitoffMode::Aitoff) {
                lambda = 0.0;
            }
            let xy_solution = self.forward_xy(lambda, phi);
            let solution_above_epsilon =
                (xy.x - xy_solution.x).abs() > EPSILON || (xy.y - xy_solution.y).abs() > EPSILON;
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
    Ok(setup.projection(Aitoff {
        mode: AitoffMode::Aitoff,
    }))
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
    Ok(setup.projection(Aitoff {
        mode: AitoffMode::WinkelTripel { cos_phi1 },
    }))
}
