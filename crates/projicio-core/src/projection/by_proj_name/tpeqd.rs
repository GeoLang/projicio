// adapted from PROJ src/projections/tpeqd.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::{aacos, aasin, adjlon, asqrt};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct TwoPointEquidistant {
    cp1: f64,
    sp1: f64,
    cp2: f64,
    sp2: f64,
    ccs: f64,
    cs: f64,
    sc: f64,
    r2z0: f64,
    z02: f64,
    dlam2: f64,
    hz0: f64,
    thz0: f64,
    rhshz0: f64,
    ca: f64,
    sa: f64,
    lp: f64,
    lamc: f64,
}

impl ClassicProjection for TwoPointEquidistant {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let sp = lp.phi.sin();
        let cp = lp.phi.cos();
        let dl1 = lp.lambda + self.dlam2;
        let dl2 = lp.lambda - self.dlam2;
        let z1 = aacos(self.sp1 * sp + self.cp1 * cp * dl1.cos())?;
        let z2 = aacos(self.sp2 * sp + self.cp2 * cp * dl2.cos())?;
        let z1 = z1 * z1;
        let z2 = z2 * z2;
        let t = z1 - z2;
        let x = self.r2z0 * t;
        let t = self.z02 - t;
        let mut y = self.r2z0 * asqrt(4.0 * self.z02 * z2 - t * t);
        if (self.ccs * sp - cp * (self.cs * dl1.sin() - self.sc * dl2.sin())) < 0.0 {
            y = -y;
        }
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let cz1 = hypot(xy.y, xy.x + self.hz0).cos();
        let cz2 = hypot(xy.y, xy.x - self.hz0).cos();
        let s = cz1 + cz2;
        let d = cz1 - cz2;
        let mut lambda = -d.atan2(s * self.thz0);
        let mut phi = aacos(hypot(self.thz0 * s, d) * self.rhshz0)?;
        if xy.y < 0.0 {
            phi = -phi;
        }
        let sp = phi.sin();
        let cp = phi.cos();
        lambda -= self.lp;
        let s = lambda.cos();
        Ok(LambdaPhi {
            lambda: (cp * lambda.sin()).atan2(self.sa * cp * s - self.ca * sp) + self.lamc,
            phi: aasin(self.sa * sp + self.ca * cp * s)?,
        })
    }
}

pub(super) fn tpeqd(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let phi_1 = parameters.radians("lat_1")?;
    let lam_1 = parameters.radians("lon_1")?;
    let phi_2 = parameters.radians("lat_2")?;
    let lam_2 = parameters.radians("lon_2")?;
    if phi_1 == phi_2 && lam_1 == lam_2 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1/lon_1/lat_2/lon_2: the 2 points should be distinct."
                .to_string(),
        ));
    }
    let lam0 = adjlon(0.5 * (lam_1 + lam_2));
    let dlam2 = adjlon(lam_2 - lam_1);
    let cp1 = phi_1.cos();
    let cp2 = phi_2.cos();
    let sp1 = phi_1.sin();
    let sp2 = phi_2.sin();
    let cs = cp1 * sp2;
    let sc = sp1 * cp2;
    let ccs = cp1 * cp2 * dlam2.sin();
    // tpeqd.cpp takes the central angle between the two points from Vincenty's formula on the sphere
    let cs_minus_sc_cos_dlam = cs - sc * dlam2.cos();
    let cp2_sin_dlam = cp2 * dlam2.sin();
    let z0 = (cp2_sin_dlam * cp2_sin_dlam + cs_minus_sc_cos_dlam * cs_minus_sc_cos_dlam)
        .sqrt()
        .atan2(sp1 * sp2 + cp1 * cp2 * dlam2.cos());
    if z0 == 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for lat_1 and lat_2: their absolute value should be < 90°.".to_string(),
        ));
    }
    let hz0 = 0.5 * z0;
    let a12 = cp2_sin_dlam.atan2(cs_minus_sc_cos_dlam);
    let pp = aasin(cp1 * a12.sin()).map_err(|error| SetupError::Refused(error.to_string()))?;
    let half_dlam2 = 0.5 * dlam2;
    let projection = TwoPointEquidistant {
        cp1,
        sp1,
        cp2,
        sp2,
        ccs,
        cs,
        sc,
        r2z0: 0.5 / z0,
        z02: z0 * z0,
        dlam2: half_dlam2,
        hz0,
        thz0: hz0.tan(),
        rhshz0: 0.5 / hz0.sin(),
        ca: pp.cos(),
        sa: pp.sin(),
        lp: adjlon((cp1 * a12.cos()).atan2(sp1) - hz0),
        lamc: FRAC_PI_2 - (a12.sin() * sp1).atan2(a12.cos()) - half_dlam2,
    };
    Ok(ProjNamedProjection {
        lam0,
        ..setup.projection(projection)
    })
}
