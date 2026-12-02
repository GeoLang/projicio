// adapted from PROJ src/projections/spilhaus.cpp and src/latitudes.cpp (pj_conformal_lat, pj_conformal_lat_inverse) (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{PI, TAU};

use super::adams::Adams;
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin, aatan2, sinhpsi2tanphi};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

fn conformal_latitude(phi: f64, e: f64) -> f64 {
    // latitudes.cpp pj_conformal_lat
    if e == 0.0 {
        return phi;
    }
    let (sin_phi, cos_phi) = phi.sin_cos();
    ((sin_phi / cos_phi).asinh() - e * (e * sin_phi).atanh())
        .sinh()
        .atan()
}

fn geographic_latitude(conformal_latitude: f64, e: f64) -> Result<f64, Error> {
    // latitudes.cpp pj_conformal_lat_inverse
    if e == 0.0 {
        return Ok(conformal_latitude);
    }
    Ok(sinhpsi2tanphi(conformal_latitude.tan(), e)?.atan())
}

struct Spilhaus {
    e: f64,
    k0: f64,
    cos_alpha: f64,
    sin_alpha: f64,
    beta: f64,
    lambda_0: f64,
    conformal_distortion: f64,
    cos_rotation: f64,
    sin_rotation: f64,
}

impl ClassicProjection for Spilhaus {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sin_phi_c, cos_phi_c) = conformal_latitude(lp.phi, self.e).sin_cos();
        let (sin_lambda, cos_lambda) = (lp.lambda - self.lambda_0).sin_cos();
        // Snyder's Map Projections, A Working Manual, formula 5-7
        let phi = aasin(self.sin_alpha * sin_phi_c - self.cos_alpha * cos_phi_c * cos_lambda)?;
        // formula 5-8b
        let mut lambda = self.beta
            + (cos_phi_c * sin_lambda)
                .atan2(self.sin_alpha * cos_phi_c * cos_lambda + self.cos_alpha * sin_phi_c);
        while lambda > PI {
            lambda -= TAU;
        }
        while lambda < -PI {
            lambda += TAU;
        }
        let adams = Adams::WORLD_IN_A_SQUARE_2.forward(LambdaPhi { lambda, phi })?;
        let factor = self.conformal_distortion * self.k0;
        Ok(Coord::new(
            -(adams.x * self.cos_rotation + adams.y * self.sin_rotation) * factor,
            -(adams.x * -self.sin_rotation + adams.y * self.cos_rotation) * factor,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let factor = 1.0 / (self.conformal_distortion * self.k0);
        let adams = Coord::new(
            -(xy.x * self.cos_rotation + xy.y * -self.sin_rotation) * factor,
            -(xy.x * self.sin_rotation + xy.y * self.cos_rotation) * factor,
        );
        let lp = Adams::WORLD_IN_A_SQUARE_2.inverse(adams)?;
        let (sin_phi_s, cos_phi_s) = lp.phi.sin_cos();
        let (sin_lambda_s, cos_lambda_s) = (lp.lambda - self.beta).sin_cos();
        let phi_c = aasin(self.sin_alpha * sin_phi_s + self.cos_alpha * cos_phi_s * cos_lambda_s)?;
        let lambda = self.lambda_0
            + aatan2(
                cos_phi_s * sin_lambda_s,
                self.sin_alpha * cos_phi_s * cos_lambda_s - self.cos_alpha * sin_phi_s,
            );
        Ok(LambdaPhi {
            lambda,
            phi: geographic_latitude(phi_c, self.e)?,
        })
    }
}

pub(super) fn spilhaus(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // spilhaus.cpp's defaults come from OSGeo/PROJ issue 1851
    let parameters = &setup.parameters;
    let lam0 = if parameters.has("lon_0") {
        setup.lam0
    } else {
        66.94970198_f64.to_radians()
    };
    let phi0 = if parameters.has("lat_0") {
        setup.phi0
    } else {
        (-49.56371678_f64).to_radians()
    };
    let azimuth = if parameters.has("azi") {
        parameters.radians("azi")?
    } else {
        40.17823482_f64.to_radians()
    };
    let rotation = if parameters.has("rot") {
        parameters.radians("rot")?
    } else {
        45.0_f64.to_radians()
    };
    let shape = &setup.ellipsoid;
    let conformal_latitude_of_centre = conformal_latitude(phi0, shape.e);
    let sin_alpha = -conformal_latitude_of_centre.cos() * azimuth.cos();
    let sin_phi0 = phi0.sin();
    let projection = Spilhaus {
        e: shape.e,
        k0: setup.k0,
        cos_alpha: (1.0 - sin_alpha * sin_alpha).sqrt(),
        sin_alpha,
        beta: PI + (-azimuth.sin()).atan2(-conformal_latitude_of_centre.tan()),
        lambda_0: azimuth.tan().atan2(-conformal_latitude_of_centre.sin()),
        conformal_distortion: phi0.cos()
            / (1.0 - shape.es * sin_phi0 * sin_phi0).sqrt()
            / conformal_latitude_of_centre.cos(),
        cos_rotation: rotation.cos(),
        sin_rotation: rotation.sin(),
    };
    Ok(ProjNamedProjection {
        lam0,
        ..setup.projection(projection)
    })
}
