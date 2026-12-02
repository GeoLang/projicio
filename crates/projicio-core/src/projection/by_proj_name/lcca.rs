// adapted from PROJ src/projections/lcca.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{MeridianDistance, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct LambertConformalConicAlternative {
    k0: f64,
    origin_radius: f64,
    cone_constant: f64,
    origin_meridian_distance: f64,
    cubic_coefficient: f64,
    meridian_distance: MeridianDistance,
}

impl LambertConformalConicAlternative {
    fn radius_change(&self, s: f64) -> f64 {
        s * (1.0 + s * s * self.cubic_coefficient)
    }

    fn radius_change_derivative(&self, s: f64) -> f64 {
        1.0 + 3.0 * s * s * self.cubic_coefficient
    }
}

impl ClassicProjection for LambertConformalConicAlternative {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let s = self
            .meridian_distance
            .mlfn(lp.phi, lp.phi.sin(), lp.phi.cos())
            - self.origin_meridian_distance;
        let r = self.origin_radius - self.radius_change(s);
        let angle = lp.lambda * self.cone_constant;
        Ok(Coord::new(
            self.k0 * (r * angle.sin()),
            self.k0 * (self.origin_radius - r * angle.cos()),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 10;
        const TOLERANCE: f64 = 1e-12;
        let x = xy.x / self.k0;
        let y = xy.y / self.k0;
        let theta = x.atan2(self.origin_radius - y);
        let dr = y - x * (0.5 * theta).tan();
        let mut s = dr;
        for _ in 0..ITERATIONS {
            let step = (self.radius_change(s) - dr) / self.radius_change_derivative(s);
            s -= step;
            if step.abs() < TOLERANCE {
                return Ok(LambdaPhi {
                    lambda: theta / self.cone_constant,
                    phi: self
                        .meridian_distance
                        .inv_mlfn(s + self.origin_meridian_distance),
                });
            }
        }
        Err(outside_domain())
    }
}

pub(super) fn lcca(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi0 = setup.phi0;
    if phi0 == 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for lat_0: it should be different from 0.".to_string(),
        ));
    }
    let shape = &setup.ellipsoid;
    let meridian_distance = MeridianDistance::new(shape.n);
    let sin_phi0 = phi0.sin();
    let origin_meridian_distance = meridian_distance.mlfn(phi0, sin_phi0, phi0.cos());
    let squared_prime_vertical_radius = 1.0 / (1.0 - shape.es * (sin_phi0 * sin_phi0));
    let prime_vertical_radius = squared_prime_vertical_radius.sqrt();
    let meridian_radius = squared_prime_vertical_radius * (shape.one_es * prime_vertical_radius);
    Ok(setup.projection(LambertConformalConicAlternative {
        k0: setup.k0,
        origin_radius: prime_vertical_radius / phi0.tan(),
        cone_constant: sin_phi0,
        origin_meridian_distance,
        cubic_coefficient: 1.0 / (6.0 * meridian_radius * prime_vertical_radius),
        meridian_distance,
    }))
}
