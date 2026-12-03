// adapted from PROJ src/projections/gn_sinu.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ForwardAndInverse, ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{MeridianDistance, aasin, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

struct EllipsoidalSinusoidal {
    es: f64,
    meridian_distance: MeridianDistance,
}

impl ClassicProjection for EllipsoidalSinusoidal {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (s, c) = lp.phi.sin_cos();
        Ok(Coord::new(
            lp.lambda * c / (1.0 - self.es * s * s).sqrt(),
            self.meridian_distance.mlfn(lp.phi, s, c),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let phi = self.meridian_distance.inv_mlfn(xy.y);
        let lambda = if phi.abs() < FRAC_PI_2 {
            let s = phi.sin();
            xy.x * (1.0 - self.es * s * s).sqrt() / phi.cos()
        } else if phi.abs() - EPS10 < FRAC_PI_2 {
            0.0
        } else {
            return Err(outside_domain());
        };
        Ok(LambdaPhi { lambda, phi })
    }
}

pub(super) struct SphericalSinusoidal {
    m: f64,
    n: f64,
    c_x: f64,
    c_y: f64,
}

impl SphericalSinusoidal {
    pub(super) fn new(m: f64, n: f64) -> Self {
        // gn_sinu.cpp pj_gn_sinu_setup, which runs for spheres only
        let c_y = ((m + 1.0) / n).sqrt();
        Self {
            m,
            n,
            c_x: c_y / (m + 1.0),
            c_y,
        }
    }
}

impl ClassicProjection for SphericalSinusoidal {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        const ITERATIONS: usize = 8;
        const LOOP_TOL: f64 = 1e-7;
        let phi = if self.m != 0.0 {
            let k = self.n * lp.phi.sin();
            let mut phi = lp.phi;
            let mut converged = false;
            for _ in 0..ITERATIONS {
                let v = (self.m * phi + phi.sin() - k) / (self.m + phi.cos());
                phi -= v;
                if v.abs() < LOOP_TOL {
                    converged = true;
                    break;
                }
            }
            if !converged {
                return Err(outside_domain());
            }
            phi
        } else if self.n != 1.0 {
            aasin(self.n * lp.phi.sin())?
        } else {
            lp.phi
        };
        Ok(Coord::new(
            self.c_x * lp.lambda * (self.m + phi.cos()),
            self.c_y * phi,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = xy.y / self.c_y;
        let phi = if self.m != 0.0 {
            aasin((self.m * y + y.sin()) / self.n)?
        } else if self.n != 1.0 {
            aasin(y.sin() / self.n)?
        } else {
            y
        };
        Ok(LambdaPhi {
            lambda: xy.x / (self.c_x * (self.m + y.cos())),
            phi,
        })
    }
}

pub(super) fn sinusoidal(shape: &EllipsoidConstants) -> Box<dyn ClassicProjection + Send + Sync> {
    if shape.es == 0.0 {
        return Box::new(SphericalSinusoidal::new(0.0, 1.0));
    }
    Box::new(EllipsoidalSinusoidal {
        es: shape.es,
        meridian_distance: MeridianDistance::new(shape.n),
    })
}

pub(super) fn sinu(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.with_forward_and_inverse(ForwardAndInverse::Classic(sinusoidal(&setup.ellipsoid))))
}

pub(super) fn eck6(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(SphericalSinusoidal::new(1.0, 2.5707963267948966)))
}

pub(super) fn mbtfps(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(SphericalSinusoidal::new(0.5, 1.7853981633974483)))
}

pub(super) fn gn_sinu(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    for key in ["n", "m"] {
        if !parameters.has(key) {
            return Err(SetupError::MissingArgument(format!(
                "Missing parameter {key}."
            )));
        }
    }
    let n = parameters.number("n")?;
    let m = parameters.number("m")?;
    if n <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for n: it should be > 0.".to_string(),
        ));
    }
    if m < 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for m: it should be >= 0.".to_string(),
        ));
    }
    Ok(setup.projection(SphericalSinusoidal::new(m, n)))
}
