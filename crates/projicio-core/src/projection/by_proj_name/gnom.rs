// adapted from PROJ src/projections/gnom.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::geodesic::Geodesic;
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;
const DEG_TO_RAD: f64 = PI / 180.0;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    NorthPole,
    SouthPole,
    Equatorial,
    Oblique,
}

struct SphericalGnomonic {
    mode: Mode,
    phi0: f64,
    sinph0: f64,
    cosph0: f64,
}

impl ClassicProjection for SphericalGnomonic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let sin_phi = lp.phi.sin();
        let cos_phi = lp.phi.cos();
        let cos_lambda = lp.lambda.cos();
        let cosz = match self.mode {
            Mode::Equatorial => cos_phi * cos_lambda,
            Mode::Oblique => self.sinph0 * sin_phi + self.cosph0 * cos_phi * cos_lambda,
            Mode::SouthPole => -sin_phi,
            Mode::NorthPole => sin_phi,
        };
        if cosz <= EPS10 {
            return Err(outside_domain());
        }
        let scale = 1.0 / cosz;
        let y = scale
            * match self.mode {
                Mode::Equatorial => sin_phi,
                Mode::Oblique => self.cosph0 * sin_phi - self.sinph0 * cos_phi * cos_lambda,
                Mode::NorthPole => cos_phi * -cos_lambda,
                Mode::SouthPole => cos_phi * cos_lambda,
            };
        Ok(Coord::new(scale * cos_phi * lp.lambda.sin(), y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let rh = hypot(xy.x, xy.y);
        let z = rh.atan();
        let sinz = z.sin();
        let cosz = (1.0 - sinz * sinz).sqrt();
        if rh.abs() <= EPS10 {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: self.phi0,
            });
        }
        let (mut x, mut y) = (xy.x, xy.y);
        let phi = match self.mode {
            Mode::Oblique => {
                let phi = clamped_asin(cosz * self.sinph0 + y * sinz * self.cosph0 / rh);
                y = (cosz - self.sinph0 * phi.sin()) * rh;
                x *= sinz * self.cosph0;
                phi
            }
            Mode::Equatorial => {
                let phi = clamped_asin(y * sinz / rh);
                y = cosz * rh;
                x *= sinz;
                phi
            }
            Mode::SouthPole => z - FRAC_PI_2,
            Mode::NorthPole => {
                y = -y;
                FRAC_PI_2 - z
            }
        };
        Ok(LambdaPhi {
            lambda: x.atan2(y),
            phi,
        })
    }
}

fn clamped_asin(value: f64) -> f64 {
    // gnom.cpp answers the pole for a sine at or beyond one
    if value.abs() >= 1.0 {
        return if value > 0.0 { FRAC_PI_2 } else { -FRAC_PI_2 };
    }
    value.asin()
}

struct EllipsoidalGnomonic {
    lat0: f64,
    geodesic: Geodesic,
}

impl ClassicProjection for EllipsoidalGnomonic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let lat1 = lp.phi / DEG_TO_RAD;
        let lon1 = lp.lambda / DEG_TO_RAD;
        let inverse = self.geodesic.inverse(self.lat0, 0.0, lat1, lon1);
        if inverse.geodesic_scale <= 0.0 {
            return Err(outside_domain());
        }
        let rho = inverse.reduced_length / inverse.geodesic_scale;
        let azi0 = inverse.azi1 * DEG_TO_RAD;
        Ok(Coord::new(rho * azi0.sin(), rho * azi0.cos()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 10;
        let tolerance = 0.01 * f64::EPSILON.sqrt();
        // gnom.cpp measures the azimuth clockwise from north
        let azi0 = xy.x.atan2(xy.y) / DEG_TO_RAD;
        let mut rho = hypot(xy.x, xy.y);
        let mut s = rho.atan();
        let little = rho <= 1.0;
        if !little {
            rho = 1.0 / rho;
        }
        let line = self.geodesic.line(self.lat0, 0.0, azi0);
        let answer = |lat2: f64, lon2: f64| LambdaPhi {
            lambda: lon2 * DEG_TO_RAD,
            phi: lat2 * DEG_TO_RAD,
        };
        let mut position = line.position(s);
        let mut evaluations = 1;
        loop {
            let m = position.reduced_length;
            let scale = position.geodesic_scale;
            // gnom.cpp solves rho(s) = rho with drho/ds = 1/M^2 when rho is at most one, else 1/rho(s) = 1/rho with d(1/rho)/ds = -1/m^2
            let ds = if little {
                (m - rho * scale) * scale
            } else {
                (rho * m - scale) * m
            };
            s -= ds;
            // gnom.cpp tests !(fabs(ds) >= eps) so a NaN step ends the iteration
            let converged = ds.abs() < tolerance || ds.is_nan();
            // gnom.cpp evaluates the line ten times at most, and answers the last evaluation when the tenth step converges
            if evaluations == ITERATIONS {
                if converged {
                    return Ok(answer(position.lat2, position.lon2));
                }
                return Err(outside_domain());
            }
            position = line.position(s);
            evaluations += 1;
            if converged {
                return Ok(answer(position.lat2, position.lon2));
            }
        }
    }
}

pub(super) fn gnom(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let shape = &setup.ellipsoid;
    let phi0 = setup.phi0;
    if shape.es != 0.0 {
        return Ok(setup.projection(EllipsoidalGnomonic {
            lat0: phi0 / DEG_TO_RAD,
            geodesic: Geodesic::new(shape.f),
        }));
    }
    let mode = if (phi0.abs() - FRAC_PI_2).abs() < EPS10 {
        if phi0 < 0.0 {
            Mode::SouthPole
        } else {
            Mode::NorthPole
        }
    } else if phi0.abs() < EPS10 {
        Mode::Equatorial
    } else {
        Mode::Oblique
    };
    Ok(setup.projection(SphericalGnomonic {
        mode,
        phi0,
        sinph0: phi0.sin(),
        cosph0: phi0.cos(),
    }))
}
