// adapted from PROJ src/projections/bipc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-10;
const EPS10: f64 = 1e-10;
const ONE_PLUS_EPSILON: f64 = 1.000000001;
const LAMBDA_B: f64 = -0.3489497672625068;
const N: f64 = 0.6305584488127469;
const F: f64 = 1.8972474256746104;
const AZIMUTH_A_TO_B: f64 = 0.8165004367468637;
const AZIMUTH_B_TO_A: f64 = 1.8226184385618593;
const T: f64 = 1.27246578267089;
const RHO_C: f64 = 1.2070912152156872;
const COS_AZIMUTH_C: f64 = 0.6969152303867837;
const SIN_AZIMUTH_C: f64 = 0.7171535133114361;
// bipc.cpp's C45 and S45 both round to the double nearest 1/sqrt(2)
const COS_45: f64 = FRAC_1_SQRT_2;
const SIN_45: f64 = FRAC_1_SQRT_2;
const COS_20: f64 = 0.9396926207859084;
const SIN_MINUS_20: f64 = -0.3420201433256687;
const RADIANS_110: f64 = 1.9198621771937625;
const RADIANS_104: f64 = 1.8151424220741028;

fn acos_or_unit(value: f64) -> Result<f64, Error> {
    if value.abs() <= 1.0 {
        return Ok(value.acos());
    }
    if value.abs() > ONE_PLUS_EPSILON {
        return Err(outside_domain());
    }
    // bipc.cpp keeps -1 or 1 itself, not its arc cosine, for a value just past -1 or 1
    Ok(if value < 0.0 { -1.0 } else { 1.0 })
}

struct BipolarConic {
    noskew: bool,
}

impl ClassicProjection for BipolarConic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sin_phi, cos_phi) = lp.phi.sin_cos();
        let (sin_dlam, cos_dlam) = (LAMBDA_B - lp.lambda).sin_cos();
        let at_pole = (lp.phi.abs() - FRAC_PI_2).abs() < EPS10;
        let tan_phi = (!at_pole).then_some(sin_phi / cos_phi);
        let mut azimuth = match tan_phi {
            Some(tan_phi) => sin_dlam.atan2(COS_45 * (tan_phi - cos_dlam)),
            None if lp.phi < 0.0 => PI,
            None => 0.0,
        };
        let from_pole_a = azimuth > AZIMUTH_B_TO_A;
        let (z, pole_azimuth, y_offset) = if from_pole_a {
            let (sin_dlam, cos_dlam) = (lp.lambda + RADIANS_110).sin_cos();
            let z = acos_or_unit(SIN_MINUS_20 * sin_phi + COS_20 * cos_phi * cos_dlam)?;
            if let Some(tan_phi) = tan_phi {
                azimuth = sin_dlam.atan2(COS_20 * tan_phi - SIN_MINUS_20 * cos_dlam);
            }
            (z, AZIMUTH_A_TO_B, RHO_C)
        } else {
            let z = acos_or_unit(SIN_45 * (sin_phi + cos_phi * cos_dlam))?;
            (z, AZIMUTH_B_TO_A, -RHO_C)
        };
        if z < 0.0 {
            return Err(outside_domain());
        }
        let t = (0.5 * z).tan().powf(N);
        let mut r = F * t;
        let alpha = 0.5 * (RADIANS_104 - z);
        if alpha < 0.0 {
            return Err(outside_domain());
        }
        let alpha = acos_or_unit((t + alpha.powf(N)) / T)?;
        let t = N * (pole_azimuth - azimuth);
        let signed_t = if from_pole_a { t } else { -t };
        if t.abs() < alpha {
            r /= (alpha + signed_t).cos();
        }
        let signed_r = if from_pole_a { -r } else { r };
        let mut x = r * t.sin();
        let mut y = y_offset + signed_r * t.cos();
        if self.noskew {
            let skewed_x = x;
            x = -x * COS_AZIMUTH_C - y * SIN_AZIMUTH_C;
            y = -y * COS_AZIMUTH_C + skewed_x * SIN_AZIMUTH_C;
        }
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 10;
        let mut x = xy.x;
        let mut y = xy.y;
        if self.noskew {
            let unskewed_x = x;
            x = -x * COS_AZIMUTH_C + y * SIN_AZIMUTH_C;
            y = -y * COS_AZIMUTH_C - unskewed_x * SIN_AZIMUTH_C;
        }
        let from_pole_a = x < 0.0;
        let (sin_pole_latitude, cos_pole_latitude, pole_azimuth) = if from_pole_a {
            y = RHO_C - y;
            (SIN_MINUS_20, COS_20, AZIMUTH_A_TO_B)
        } else {
            y += RHO_C;
            (SIN_45, COS_45, AZIMUTH_B_TO_A)
        };
        let initial_r = hypot(x, y);
        let mut r = initial_r;
        let mut previous_r = initial_r;
        let azimuth = x.atan2(y);
        let signed_azimuth = if from_pole_a { azimuth } else { -azimuth };
        let mut z = 0.0;
        let mut converged = false;
        for _ in 0..ITERATIONS {
            z = 2.0 * (r / F).powf(1.0 / N).atan();
            let alpha =
                (((0.5 * z).tan().powf(N) + (0.5 * (RADIANS_104 - z)).tan().powf(N)) / T).acos();
            if azimuth.abs() < alpha {
                r = initial_r * (alpha + signed_azimuth).cos();
            }
            if (previous_r - r).abs() < EPS {
                converged = true;
                break;
            }
            previous_r = r;
        }
        if !converged {
            return Err(outside_domain());
        }
        let azimuth = pole_azimuth - azimuth / N;
        let phi =
            (sin_pole_latitude * z.cos() + cos_pole_latitude * z.sin() * azimuth.cos()).asin();
        let lambda = azimuth
            .sin()
            .atan2(cos_pole_latitude / z.tan() - sin_pole_latitude * azimuth.cos());
        Ok(LambdaPhi {
            lambda: if from_pole_a {
                lambda - RADIANS_110
            } else {
                LAMBDA_B - lambda
            },
            phi,
        })
    }
}

pub(super) fn bipc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(BipolarConic {
        noskew: setup.parameters.flag("ns")?,
    }))
}
