// adapted from PROJ src/projections/qsc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

#[derive(Clone, Copy)]
enum EquatorialFace {
    Front,
    Right,
    Back,
    Left,
}

#[derive(Clone, Copy)]
enum Face {
    Top,
    Bottom,
    Equatorial(EquatorialFace),
}

// qsc.cpp's areas of a cube face: Zero is the area of definition, the others follow counterclockwise
#[derive(Clone, Copy)]
enum Area {
    Zero,
    One,
    Two,
    Three,
}

// qsc.cpp qsc_fwd_equat_face_theta
fn equatorial_face_theta(phi: f64, y: f64, x: f64) -> (f64, Area) {
    if phi < EPS10 {
        return (0.0, Area::Zero);
    }
    let theta = y.atan2(x);
    if theta.abs() <= FRAC_PI_4 {
        (theta, Area::Zero)
    } else if theta > FRAC_PI_4 && theta <= FRAC_PI_2 + FRAC_PI_4 {
        (theta - FRAC_PI_2, Area::One)
    } else if theta > FRAC_PI_2 + FRAC_PI_4 || theta <= -(FRAC_PI_2 + FRAC_PI_4) {
        let theta = if theta >= 0.0 { theta - PI } else { theta + PI };
        (theta, Area::Two)
    } else {
        (theta + FRAC_PI_2, Area::Three)
    }
}

fn shift_longitude_origin(longitude: f64, offset: f64) -> f64 {
    let slon = longitude + offset;
    if slon < -PI {
        slon + TAU
    } else if slon > PI {
        slon - TAU
    } else {
        slon
    }
}

struct EllipsoidShift {
    a: f64,
    b: f64,
    one_minus_f: f64,
    one_minus_f_squared: f64,
}

struct QuadrilateralizedSphericalCube {
    face: Face,
    ellipsoid_shift: Option<EllipsoidShift>,
}

impl ClassicProjection for QuadrilateralizedSphericalCube {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        // qsc.cpp converts the geodetic latitude to a geocentric one, the shift from the ellipsoid to the sphere
        let lat = match &self.ellipsoid_shift {
            Some(shift) => (shift.one_minus_f_squared * lp.phi.tan()).atan(),
            None => lp.phi,
        };
        let longitude = lp.lambda;
        let (phi, theta, area) = match self.face {
            Face::Top => {
                let (theta, area) = if (FRAC_PI_4..=FRAC_PI_2 + FRAC_PI_4).contains(&longitude) {
                    (longitude - FRAC_PI_2, Area::Zero)
                } else if longitude > FRAC_PI_2 + FRAC_PI_4 || longitude <= -(FRAC_PI_2 + FRAC_PI_4)
                {
                    let theta = if longitude > 0.0 {
                        longitude - PI
                    } else {
                        longitude + PI
                    };
                    (theta, Area::One)
                } else if longitude > -(FRAC_PI_2 + FRAC_PI_4) && longitude <= -FRAC_PI_4 {
                    (longitude + FRAC_PI_2, Area::Two)
                } else {
                    (longitude, Area::Three)
                };
                (FRAC_PI_2 - lat, theta, area)
            }
            Face::Bottom => {
                let (theta, area) = if (FRAC_PI_4..=FRAC_PI_2 + FRAC_PI_4).contains(&longitude) {
                    (-longitude + FRAC_PI_2, Area::Zero)
                } else if (-FRAC_PI_4..FRAC_PI_4).contains(&longitude) {
                    (-longitude, Area::One)
                } else if (-(FRAC_PI_2 + FRAC_PI_4)..-FRAC_PI_4).contains(&longitude) {
                    (-longitude - FRAC_PI_2, Area::Two)
                } else {
                    let theta = if longitude > 0.0 {
                        -longitude + PI
                    } else {
                        -longitude - PI
                    };
                    (theta, Area::Three)
                };
                (FRAC_PI_2 + lat, theta, area)
            }
            Face::Equatorial(face) => {
                let longitude = match face {
                    EquatorialFace::Front => longitude,
                    EquatorialFace::Right => shift_longitude_origin(longitude, FRAC_PI_2),
                    EquatorialFace::Back => shift_longitude_origin(longitude, PI),
                    EquatorialFace::Left => shift_longitude_origin(longitude, -FRAC_PI_2),
                };
                let (sinlat, coslat) = lat.sin_cos();
                let (sinlon, coslon) = longitude.sin_cos();
                let q = coslat * coslon;
                let r = coslat * sinlon;
                let s = sinlat;
                let (phi, x) = match face {
                    EquatorialFace::Front => (q.acos(), r),
                    EquatorialFace::Right => (r.acos(), -q),
                    EquatorialFace::Back => ((-q).acos(), -r),
                    EquatorialFace::Left => ((-r).acos(), q),
                };
                let (theta, area) = equatorial_face_theta(phi, s, x);
                (phi, theta, area)
            }
        };

        // qsc.cpp computes mu with Eq. (3-21) of [OL76] and t, the tangent of nu, with Eq. (3-38)
        let mut mu =
            ((12.0 / PI) * (theta + (theta.sin() * FRAC_PI_4.cos()).acos() - FRAC_PI_2)).atan();
        let t =
            ((1.0 - phi.cos()) / (mu.cos() * mu.cos()) / (1.0 - (1.0 / theta.cos()).atan().cos()))
                .sqrt();
        match area {
            Area::Zero => {}
            Area::One => mu += FRAC_PI_2,
            Area::Two => mu += PI,
            Area::Three => mu += 1.5 * PI,
        }
        Ok(Coord::new(t * mu.cos(), t * mu.sin()))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let nu = (xy.x * xy.x + xy.y * xy.y).sqrt().atan();
        let mut mu = xy.y.atan2(xy.x);
        let area = if xy.x >= 0.0 && xy.x >= xy.y.abs() {
            Area::Zero
        } else if xy.y >= 0.0 && xy.y >= xy.x.abs() {
            mu -= FRAC_PI_2;
            Area::One
        } else if xy.x < 0.0 && -xy.x >= xy.y.abs() {
            mu = if mu < 0.0 { mu + PI } else { mu - PI };
            Area::Two
        } else {
            mu += FRAC_PI_2;
            Area::Three
        };

        let t = (PI / 12.0) * mu.tan();
        let tantheta = t.sin() / (t.cos() - (1.0 / 2.0f64.sqrt()));
        let theta = tantheta.atan();
        let cosmu = mu.cos();
        let tannu = nu.tan();
        let cosphi = (1.0
            - cosmu * cosmu * tannu * tannu * (1.0 - (1.0 / theta.cos()).atan().cos()))
        .clamp(-1.0, 1.0);

        let mut lp = match self.face {
            Face::Top => {
                let lambda = match area {
                    Area::Zero => theta + FRAC_PI_2,
                    Area::One if theta < 0.0 => theta + PI,
                    Area::One => theta - PI,
                    Area::Two => theta - FRAC_PI_2,
                    Area::Three => theta,
                };
                LambdaPhi {
                    lambda,
                    phi: FRAC_PI_2 - cosphi.acos(),
                }
            }
            Face::Bottom => {
                let lambda = match area {
                    Area::Zero => -theta + FRAC_PI_2,
                    Area::One => -theta,
                    Area::Two => -theta - FRAC_PI_2,
                    Area::Three if theta < 0.0 => -theta - PI,
                    Area::Three => -theta + PI,
                };
                LambdaPhi {
                    lambda,
                    phi: cosphi.acos() - FRAC_PI_2,
                }
            }
            Face::Equatorial(face) => {
                // qsc.cpp goes through cartesian unit sphere coordinates q, r and s
                let q = cosphi;
                let mut t = q * q;
                let s = if t >= 1.0 {
                    0.0
                } else {
                    (1.0 - t).sqrt() * theta.sin()
                };
                t += s * s;
                let r = if t >= 1.0 { 0.0 } else { (1.0 - t).sqrt() };
                let (r, s) = match area {
                    Area::Zero => (r, s),
                    Area::One => (-s, r),
                    Area::Two => (-r, -s),
                    Area::Three => (s, -r),
                };
                let (q, r) = match face {
                    EquatorialFace::Front => (q, r),
                    EquatorialFace::Right => (-r, q),
                    EquatorialFace::Back => (-q, -r),
                    EquatorialFace::Left => (r, -q),
                };
                let lambda = r.atan2(q);
                let lambda = match face {
                    EquatorialFace::Front => lambda,
                    EquatorialFace::Right => shift_longitude_origin(lambda, -FRAC_PI_2),
                    EquatorialFace::Back => shift_longitude_origin(lambda, -PI),
                    EquatorialFace::Left => shift_longitude_origin(lambda, FRAC_PI_2),
                };
                LambdaPhi {
                    lambda,
                    phi: (-s).acos() - FRAC_PI_2,
                }
            }
        };

        // qsc.cpp shifts the latitude from the sphere back to the ellipsoid as [LK12] describes
        if let Some(shift) = &self.ellipsoid_shift {
            let invert_sign = lp.phi < 0.0;
            let tanphi = lp.phi.tan();
            let xa = shift.b / (tanphi * tanphi + shift.one_minus_f_squared).sqrt();
            lp.phi = ((shift.a * shift.a - xa * xa).sqrt() / (shift.one_minus_f * xa)).atan();
            if invert_sign {
                lp.phi = -lp.phi;
            }
        }
        Ok(lp)
    }
}

pub(super) fn qsc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let face = if setup.phi0 >= FRAC_PI_2 - FRAC_PI_4 / 2.0 {
        Face::Top
    } else if setup.phi0 <= -(FRAC_PI_2 - FRAC_PI_4 / 2.0) {
        Face::Bottom
    } else if setup.lam0.abs() <= FRAC_PI_4 {
        Face::Equatorial(EquatorialFace::Front)
    } else if setup.lam0.abs() <= FRAC_PI_2 + FRAC_PI_4 {
        if setup.lam0 > 0.0 {
            Face::Equatorial(EquatorialFace::Right)
        } else {
            Face::Equatorial(EquatorialFace::Left)
        }
    } else {
        Face::Equatorial(EquatorialFace::Back)
    };
    let shape = &setup.ellipsoid;
    let ellipsoid_shift = (shape.es != 0.0).then(|| {
        let b = shape.a * (1.0 - shape.es).sqrt();
        let one_minus_f = 1.0 - (shape.a - b) / shape.a;
        EllipsoidShift {
            a: shape.a,
            b,
            one_minus_f,
            one_minus_f_squared: one_minus_f * one_minus_f,
        }
    });
    Ok(setup.projection(QuadrilateralizedSphericalCube {
        face,
        ellipsoid_shift,
    }))
}
