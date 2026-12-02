// adapted from PROJ src/projections/moll.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

pub(super) struct Mollweide {
    c_x: f64,
    c_y: f64,
    c_p: f64,
}

impl Mollweide {
    pub(super) fn with_parallel(p: f64) -> Self {
        // moll.cpp setup
        let p2 = p + p;
        let sp = p.sin();
        let r = (TAU * sp / (p2 + p2.sin())).sqrt();
        Self {
            c_x: 2.0 * r / PI,
            c_y: r / sp,
            c_p: p2 + p2.sin(),
        }
    }
}

impl ClassicProjection for Mollweide {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 30;
        const LOOP_TOL: f64 = 1e-7;
        let k = self.c_p * lp.phi.sin();
        let mut phi = lp.phi;
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let v = (phi + phi.sin() - k) / (1.0 + phi.cos());
            phi -= v;
            if v.abs() < LOOP_TOL {
                converged = true;
                break;
            }
        }
        let phi = if converged {
            phi * 0.5
        } else if phi < 0.0 {
            -FRAC_PI_2
        } else {
            FRAC_PI_2
        };
        Ok(Coord::new(
            self.c_x * lp.lambda * phi.cos(),
            self.c_y * phi.sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let theta = aasin(xy.y / self.c_y)?;
        let lambda = xy.x / (self.c_x * theta.cos());
        // moll.cpp answers HUGE_VAL, which pj_inv fails
        if lambda.is_nan() || lambda.abs() >= PI {
            return Err(outside_domain());
        }
        let two_theta = theta + theta;
        Ok(LambdaPhi {
            lambda,
            phi: aasin((two_theta + two_theta.sin()) / self.c_p)?,
        })
    }
}

pub(super) fn moll(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Mollweide::with_parallel(FRAC_PI_2)))
}

pub(super) fn wag4(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Mollweide::with_parallel(PI / 3.0)))
}

pub(super) fn wag5(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Mollweide {
        c_x: 0.90977,
        c_y: 1.65014,
        c_p: 3.00896,
    }))
}
