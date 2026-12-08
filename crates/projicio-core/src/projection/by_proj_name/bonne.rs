// adapted from PROJ src/projections/bonne.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::{MeridianDistance, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

fn azimuth_from_centre(x: f64, y: f64, phi1: f64) -> f64 {
    // bonne.cpp turns both coordinates around for a southern standard parallel
    if phi1 > 0.0 {
        x.atan2(y)
    } else {
        (-x).atan2(-y)
    }
}

struct EllipsoidalBonne {
    es: f64,
    phi1: f64,
    am1: f64,
    m1: f64,
    meridian_distance: MeridianDistance,
}

impl ClassicProjection for EllipsoidalBonne {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sin_phi, cos_phi) = lp.phi.sin_cos();
        let rh = self.am1 + self.m1 - self.meridian_distance.mlfn(lp.phi, sin_phi, cos_phi);
        if rh.abs() <= EPS10 {
            return Ok(Coord::new(0.0, 0.0));
        }
        let angle = cos_phi * lp.lambda / (rh * (1.0 - self.es * sin_phi * sin_phi).sqrt());
        Ok(Coord::new(rh * angle.sin(), self.am1 - rh * angle.cos()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = self.am1 - xy.y;
        let rh = hypot(xy.x, y).copysign(self.phi1);
        let phi = self.meridian_distance.inv_mlfn(self.am1 + self.m1 - rh);
        let abs_phi = phi.abs();
        let lambda = if abs_phi < FRAC_PI_2 {
            let sin_phi = phi.sin();
            let lm = rh * (1.0 - self.es * sin_phi * sin_phi).sqrt() / phi.cos();
            lm * azimuth_from_centre(xy.x, y, self.phi1)
        } else if abs_phi - FRAC_PI_2 <= EPS10 {
            0.0
        } else {
            return Err(outside_domain());
        };
        Ok(LambdaPhi { lambda, phi })
    }
}

struct SphericalBonne {
    phi1: f64,
    cphi1: f64,
}

impl ClassicProjection for SphericalBonne {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let rh = self.cphi1 + self.phi1 - lp.phi;
        if rh.abs() <= EPS10 {
            return Ok(Coord::new(0.0, 0.0));
        }
        let angle = lp.lambda * lp.phi.cos() / rh;
        Ok(Coord::new(rh * angle.sin(), self.cphi1 - rh * angle.cos()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = self.cphi1 - xy.y;
        let rh = hypot(xy.x, y).copysign(self.phi1);
        let phi = self.cphi1 + self.phi1 - rh;
        let abs_phi = phi.abs();
        if abs_phi > FRAC_PI_2 {
            return Err(outside_domain());
        }
        let lambda = if FRAC_PI_2 - abs_phi <= EPS10 {
            0.0
        } else {
            rh / phi.cos() * azimuth_from_centre(xy.x, y, self.phi1)
        };
        Ok(LambdaPhi { lambda, phi })
    }
}

pub(super) fn bonne(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi1 = setup.parameters.radians("lat_1")?;
    if phi1.abs() < EPS10 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1: |lat_1| should be > 0".to_string(),
        ));
    }
    let shape = &setup.ellipsoid;
    if shape.es != 0.0 {
        let meridian_distance = MeridianDistance::new(shape.n);
        let (sin_phi1, cos_phi1) = phi1.sin_cos();
        let m1 = meridian_distance.mlfn(phi1, sin_phi1, cos_phi1);
        let am1 = cos_phi1 / ((1.0 - shape.es * sin_phi1 * sin_phi1).sqrt() * sin_phi1);
        return Ok(setup.projection(EllipsoidalBonne {
            es: shape.es,
            phi1,
            am1,
            m1,
            meridian_distance,
        }));
    }
    let cphi1 = if phi1.abs() + EPS10 >= FRAC_PI_2 {
        0.0
    } else {
        1.0 / phi1.tan()
    };
    Ok(setup.projection(SphericalBonne { phi1, cphi1 }))
}
