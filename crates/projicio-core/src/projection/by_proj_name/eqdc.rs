// adapted from PROJ src/projections/eqdc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::{MeridianDistance, msfn};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

struct EquidistantConic {
    n: f64,
    c: f64,
    rho0: f64,
    ellipsoid_meridian_distance: Option<MeridianDistance>,
}

impl ClassicProjection for EquidistantConic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let distance = match &self.ellipsoid_meridian_distance {
            Some(meridian_distance) => meridian_distance.mlfn(lp.phi, lp.phi.sin(), lp.phi.cos()),
            None => lp.phi,
        };
        let rho = self.c - distance;
        let lambda_times_n = lp.lambda * self.n;
        Ok(Coord::new(
            rho * lambda_times_n.sin(),
            self.rho0 - rho * lambda_times_n.cos(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let mut x = xy.x;
        let mut y = self.rho0 - xy.y;
        let mut rho = hypot(x, y);
        if rho == 0.0 {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: if self.n > 0.0 { FRAC_PI_2 } else { -FRAC_PI_2 },
            });
        }
        if self.n < 0.0 {
            rho = -rho;
            x = -x;
            y = -y;
        }
        let distance = self.c - rho;
        let phi = match &self.ellipsoid_meridian_distance {
            Some(meridian_distance) => meridian_distance.inv_mlfn(distance),
            None => distance,
        };
        Ok(LambdaPhi {
            lambda: x.atan2(y) / self.n,
            phi,
        })
    }
}

pub(super) fn eqdc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi1 = setup.parameters.radians("lat_1")?;
    let phi2 = setup.parameters.radians("lat_2")?;
    if phi1.abs() > FRAC_PI_2 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1: |lat_1| should be <= 90°".to_string(),
        ));
    }
    if phi2.abs() > FRAC_PI_2 {
        return Err(SetupError::Refused(
            "Invalid value for lat_2: |lat_2| should be <= 90°".to_string(),
        ));
    }
    if (phi1 + phi2).abs() < EPS10 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1 and lat_2: |lat_1 + lat_2| should be > 0".to_string(),
        ));
    }
    let (sin_phi1, cos_phi1) = phi1.sin_cos();
    let secant = (phi1 - phi2).abs() >= EPS10;
    let shape = &setup.ellipsoid;
    let phi0 = setup.phi0;
    if shape.es > 0.0 {
        let meridian_distance = MeridianDistance::new(shape.n);
        let m1 = msfn(sin_phi1, cos_phi1, shape.es);
        let ml1 = meridian_distance.mlfn(phi1, sin_phi1, cos_phi1);
        let mut n = sin_phi1;
        if secant {
            let (sin_phi2, cos_phi2) = phi2.sin_cos();
            let ml2 = meridian_distance.mlfn(phi2, sin_phi2, cos_phi2);
            if ml1 == ml2 {
                return Err(SetupError::Refused(
                    "Eccentricity too close to 1".to_string(),
                ));
            }
            n = (m1 - msfn(sin_phi2, cos_phi2, shape.es)) / (ml2 - ml1);
            if n == 0.0 {
                return Err(SetupError::Refused(
                    "Invalid value for eccentricity".to_string(),
                ));
            }
        }
        let c = ml1 + m1 / n;
        let rho0 = c - meridian_distance.mlfn(phi0, phi0.sin(), phi0.cos());
        return Ok(setup.projection(EquidistantConic {
            n,
            c,
            rho0,
            ellipsoid_meridian_distance: Some(meridian_distance),
        }));
    }
    let n = if secant {
        (cos_phi1 - phi2.cos()) / (phi2 - phi1)
    } else {
        sin_phi1
    };
    if n == 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1 and lat_2: lat_1 + lat_2 should be > 0".to_string(),
        ));
    }
    let c = phi1 + cos_phi1 / n;
    Ok(setup.projection(EquidistantConic {
        n,
        c,
        rho0: c - phi0,
        ellipsoid_meridian_distance: None,
    }))
}
