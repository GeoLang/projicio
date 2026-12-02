// adapted from PROJ src/projections/ocea.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct ObliqueCylindricalEqualArea {
    rok: f64,
    rtk: f64,
    sin_phi: f64,
    cos_phi: f64,
}

impl ClassicProjection for ObliqueCylindricalEqualArea {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let sin_lambda = lp.lambda.sin();
        let t = lp.lambda.cos();
        let mut x = ((lp.phi.tan() * self.cos_phi + self.sin_phi * sin_lambda) / t).atan();
        if t < 0.0 {
            x += PI;
        }
        Ok(Coord::new(
            x * self.rtk,
            self.rok * (self.sin_phi * lp.phi.sin() - self.cos_phi * lp.phi.cos() * sin_lambda),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let y = xy.y / self.rok;
        let x = xy.x / self.rtk;
        let t = (1.0 - y * y).sqrt();
        let s = x.sin();
        Ok(LambdaPhi {
            lambda: (t * self.sin_phi * s - y * self.cos_phi).atan2(t * x.cos()),
            phi: (y * self.sin_phi + t * self.cos_phi * s).asin(),
        })
    }
}

struct ObliquePole {
    lam_p: f64,
    phi_p: f64,
}

fn pole_from_azimuth(setup: &ProjectionSetup) -> Result<ObliquePole, SetupError> {
    // ocea.cpp adds pi so that alpha runs clockwise from north, as omerc.cpp's does
    let alpha = PI + setup.parameters.radians("alpha")?;
    let lonz = setup.parameters.radians("lonc")?;
    Ok(ObliquePole {
        lam_p: (-alpha.cos()).atan2(-setup.phi0.sin() * alpha.sin()) + lonz,
        phi_p: (setup.phi0.cos() * alpha.sin()).asin(),
    })
}

fn pole_from_two_points(setup: &ProjectionSetup) -> Result<ObliquePole, SetupError> {
    let parameters = &setup.parameters;
    let phi_1 = parameters.radians("lat_1")?;
    let phi_2 = parameters.radians("lat_2")?;
    let lam_1 = parameters.radians("lon_1")?;
    let lam_2 = parameters.radians("lon_2")?;
    let mut lam_p = (phi_1.cos() * phi_2.sin() * lam_1.cos()
        - phi_1.sin() * phi_2.cos() * lam_2.cos())
    .atan2(phi_1.sin() * phi_2.cos() * lam_2.sin() - phi_1.cos() * phi_2.sin() * lam_1.sin());
    // ocea.cpp flips the pole for +lon_1=-90, where lam0 wraps around
    if lam_1 == -FRAC_PI_2 {
        lam_p = -lam_p;
    }
    let cos_lam_p_minus_lam_1 = (lam_p - lam_1).cos();
    let tan_phi_1 = phi_1.tan();
    let phi_p = if tan_phi_1 == 0.0 {
        if cos_lam_p_minus_lam_1 >= 0.0 {
            -FRAC_PI_2
        } else {
            FRAC_PI_2
        }
    } else {
        (-cos_lam_p_minus_lam_1 / tan_phi_1).atan()
    };
    Ok(ObliquePole { lam_p, phi_p })
}

pub(super) fn ocea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let pole = if setup.parameters.has("alpha") {
        pole_from_azimuth(setup)?
    } else {
        pole_from_two_points(setup)?
    };
    let projection = ObliqueCylindricalEqualArea {
        rok: 1.0 / setup.k0,
        rtk: setup.k0,
        sin_phi: pole.phi_p.sin(),
        cos_phi: pole.phi_p.cos(),
    };
    Ok(ProjNamedProjection {
        lam0: pole.lam_p + FRAC_PI_2,
        ..setup.projection(projection)
    })
}
