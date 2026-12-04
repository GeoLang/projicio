// adapted from PROJ src/projections/chamb.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aacos, aasin, adjlon, no_inverse_operation};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const THIRD: f64 = 0.3333333333333333;
const TOL: f64 = 1e-9;

#[derive(Clone, Copy)]
struct DistanceAndAzimuth {
    r: f64,
    azimuth: f64,
}

#[derive(Clone, Copy)]
struct PointOnSphere {
    phi: f64,
    sin_phi: f64,
    cos_phi: f64,
}

fn distance_and_azimuth(
    from: &PointOnSphere,
    to: &PointOnSphere,
    dlam: f64,
) -> Result<DistanceAndAzimuth, Error> {
    // chamb.cpp vect
    let dphi = to.phi - from.phi;
    let cdl = dlam.cos();
    let r = if dphi.abs() > 1.0 || dlam.abs() > 1.0 {
        aacos(from.sin_phi * to.sin_phi + from.cos_phi * to.cos_phi * cdl)?
    } else {
        let dp = (0.5 * dphi).sin();
        let dl = (0.5 * dlam).sin();
        2.0 * aasin((dp * dp + from.cos_phi * to.cos_phi * dl * dl).sqrt())?
    };
    if r.abs() > TOL {
        return Ok(DistanceAndAzimuth {
            r,
            azimuth: (to.cos_phi * dlam.sin())
                .atan2(from.cos_phi * to.sin_phi - from.sin_phi * to.cos_phi * cdl),
        });
    }
    Ok(DistanceAndAzimuth {
        r: 0.0,
        azimuth: 0.0,
    })
}

fn law_of_cosines(b: f64, c: f64, a: f64) -> Result<f64, Error> {
    aacos(0.5 * (b * b + c * c - a * a) / (b * c))
}

struct ControlPoint {
    point: PointOnSphere,
    lam: f64,
    to_next: DistanceAndAzimuth,
    projected: Coord,
}

struct ChamberlinTrimetric {
    control_points: [ControlPoint; 3],
    origin: Coord,
    beta_1: f64,
    beta_2: f64,
}

impl ClassicProjection for ChamberlinTrimetric {
    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let point = PointOnSphere {
            phi: lp.phi,
            sin_phi: lp.phi.sin(),
            cos_phi: lp.phi.cos(),
        };
        let mut v = [DistanceAndAzimuth {
            r: 0.0,
            azimuth: 0.0,
        }; 3];
        for (i, control) in self.control_points.iter().enumerate() {
            v[i] = distance_and_azimuth(&control.point, &point, lp.lambda - control.lam)?;
            // chamb.cpp answers the control point itself for a point on it
            if v[i].r == 0.0 {
                return Ok(control.projected);
            }
            v[i].azimuth = adjlon(v[i].azimuth - control.to_next.azimuth);
        }
        let mut x = self.origin.x;
        let mut y = self.origin.y;
        for (i, control) in self.control_points.iter().enumerate() {
            let j = if i == 2 { 0 } else { i + 1 };
            let mut a = law_of_cosines(control.to_next.r, v[i].r, v[j].r)?;
            if v[i].azimuth < 0.0 {
                a = -a;
            }
            match i {
                0 => {
                    x += v[i].r * a.cos();
                    y -= v[i].r * a.sin();
                }
                1 => {
                    a = self.beta_1 - a;
                    x -= v[i].r * a.cos();
                    y -= v[i].r * a.sin();
                }
                _ => {
                    a = self.beta_2 - a;
                    x += v[i].r * a.cos();
                    y += v[i].r * a.sin();
                }
            }
        }
        Ok(Coord::new(x * THIRD, y * THIRD))
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        // chamb.cpp has no inverse, and pj_inv fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(no_inverse_operation("chamb"))
    }
}

fn refused(error: Error) -> SetupError {
    SetupError::Refused(error.to_string())
}

#[derive(Clone, Copy)]
struct ControlLocation {
    point: PointOnSphere,
    lam: f64,
}

fn control_location(setup: &ProjectionSetup, index: u8) -> Result<ControlLocation, SetupError> {
    let phi = setup.parameters.radians(&format!("lat_{index}"))?;
    let lam = setup.parameters.radians(&format!("lon_{index}"))?;
    Ok(ControlLocation {
        point: PointOnSphere {
            phi,
            sin_phi: phi.sin(),
            cos_phi: phi.cos(),
        },
        lam: adjlon(lam - setup.lam0),
    })
}

pub(super) fn chamb(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let locations = [
        control_location(setup, 1)?,
        control_location(setup, 2)?,
        control_location(setup, 3)?,
    ];
    let mut to_next = [DistanceAndAzimuth {
        r: 0.0,
        azimuth: 0.0,
    }; 3];
    for i in 0..3 {
        let from = locations[i];
        let to = locations[if i == 2 { 0 } else { i + 1 }];
        to_next[i] =
            distance_and_azimuth(&from.point, &to.point, to.lam - from.lam).map_err(refused)?;
        if to_next[i].r == 0.0 {
            return Err(SetupError::Refused(
                "Invalid value for control points: they should be distinct".to_string(),
            ));
        }
    }
    let beta_0 = law_of_cosines(to_next[0].r, to_next[2].r, to_next[1].r).map_err(refused)?;
    let beta_1 = law_of_cosines(to_next[0].r, to_next[1].r, to_next[2].r).map_err(refused)?;
    let y0 = to_next[2].r * beta_0.sin();
    let x1 = 0.5 * to_next[0].r;
    let x0 = -x1;
    let x2 = x0 + to_next[2].r * beta_0.cos();
    let projected = [Coord::new(x0, y0), Coord::new(x1, y0), Coord::new(x2, 0.0)];
    let control_points = [0, 1, 2].map(|i| ControlPoint {
        point: locations[i].point,
        lam: locations[i].lam,
        to_next: to_next[i],
        projected: projected[i],
    });
    Ok(setup.projection(ChamberlinTrimetric {
        control_points,
        origin: Coord::new(x2, 2.0 * y0),
        beta_1,
        beta_2: PI - beta_0,
    }))
}
