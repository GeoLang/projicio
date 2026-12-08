// adapted from PROJ src/projections/oea.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::{aacos, aasin, aatan2};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct OblatedEqualArea {
    theta: f64,
    m: f64,
    n: f64,
    two_r_m: f64,
    two_r_n: f64,
    rm: f64,
    rn: f64,
    hm: f64,
    hn: f64,
    cp0: f64,
    sp0: f64,
}

impl ClassicProjection for OblatedEqualArea {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sp, cp) = lp.phi.sin_cos();
        let cl = lp.lambda.cos();
        let az = aatan2(cp * lp.lambda.sin(), self.cp0 * sp - self.sp0 * cp * cl) + self.theta;
        let shz = (0.5 * aacos(self.sp0 * sp + self.cp0 * cp * cl)?).sin();
        let m = aasin(shz * az.sin())?;
        let n = aasin(shz * az.cos() * m.cos() / (m * self.two_r_m).cos())?;
        Ok(Coord::new(
            self.m * (m * self.two_r_m).sin() * n.cos() / (n * self.two_r_n).cos(),
            self.n * (n * self.two_r_n).sin(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let n = self.hn * aasin(xy.y * self.rn)?;
        let m = self.hm * aasin(xy.x * self.rm * (n * self.two_r_n).cos() / n.cos())?;
        let xp = 2.0 * m.sin();
        let yp = 2.0 * n.sin() * (m * self.two_r_m).cos() / m.cos();
        let az = aatan2(xp, yp) - self.theta;
        let c_az = az.cos();
        let z = 2.0 * aasin(0.5 * hypot(xp, yp))?;
        let (sz, cz) = z.sin_cos();
        Ok(LambdaPhi {
            lambda: aatan2(sz * az.sin(), self.cp0 * cz - self.sp0 * sz * c_az),
            phi: aasin(self.sp0 * cz + self.cp0 * sz * c_az)?,
        })
    }
}

pub(super) fn oea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let n = parameters.number("n")?;
    if n <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for n: it should be > 0".to_string(),
        ));
    }
    let m = parameters.number("m")?;
    if m <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for m: it should be > 0".to_string(),
        ));
    }
    let rn = 1.0 / n;
    let rm = 1.0 / m;
    Ok(setup.projection(OblatedEqualArea {
        theta: parameters.radians("theta")?,
        m,
        n,
        two_r_m: 2.0 * rm,
        two_r_n: 2.0 * rn,
        rm,
        rn,
        hm: 0.5 * m,
        hn: 0.5 * n,
        cp0: setup.phi0.cos(),
        sp0: setup.phi0.sin(),
    }))
}
