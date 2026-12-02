// adapted from PROJ src/projections/omerc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::math::{aasin, adjlon, phi2, tsfn};
use super::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1e-7;
const EPS: f64 = 1e-10;

fn outside_domain() -> Error {
    Error::ProjectionError("coordinate outside the projection domain".into())
}

fn illegal_value(reason: &str) -> Error {
    Error::ProjectionError(format!("omerc: {reason}"))
}

struct CentreConstants {
    a: f64,
    b: f64,
    big_e: f64,
    d: f64,
    f: f64,
}

// the central line omerc.cpp reads from alpha, from gamma, or from two points when neither is given
pub(crate) enum CentralLine {
    Azimuth {
        centre_longitude: f64,
        azimuth: f64,
        rectified_grid_angle: f64,
        no_offset: bool,
    },
    RectifiedGridAngle {
        centre_longitude: f64,
        angle: f64,
        no_offset: bool,
    },
    TwoPoints {
        first: LambdaPhi,
        second: LambdaPhi,
    },
}

pub(crate) struct ObliqueMercatorDefinition {
    pub(crate) phi0: f64,
    pub(crate) k0: f64,
    pub(crate) central_line: CentralLine,
    // omerc.cpp's +no_rot
    pub(crate) no_rotation: bool,
}

struct CentralLineAngles {
    lam0: f64,
    gamma0: f64,
    gamma: f64,
    alpha_c: f64,
    no_offset: bool,
}

pub(super) struct ObliqueMercator {
    pub(super) lam0: f64,
    e: f64,
    a: f64,
    b: f64,
    big_e: f64,
    ar_b: f64,
    br_a: f64,
    r_b: f64,
    singam: f64,
    cosgam: f64,
    sinrot: f64,
    cosrot: f64,
    v_pole_n: f64,
    v_pole_s: f64,
    u_0: f64,
    no_rotation: bool,
}

fn check_latitude_of_centre(phi0: f64) -> Result<(), Error> {
    if (phi0.abs() - FRAC_PI_2).abs() <= TOL {
        return Err(illegal_value(
            "invalid value for lat_0: |lat_0| should be < 90 degrees",
        ));
    }
    Ok(())
}

fn check_two_points(phi0: f64, first: &LambdaPhi, second: &LambdaPhi) -> Result<(), Error> {
    // omerc.cpp checks these before its setup, in this order
    if first.phi.abs() > FRAC_PI_2 - TOL {
        return Err(illegal_value(
            "invalid value for lat_1: |lat_1| should be < 90 degrees",
        ));
    }
    if second.phi.abs() > FRAC_PI_2 - TOL {
        return Err(illegal_value(
            "invalid value for lat_2: |lat_2| should be < 90 degrees",
        ));
    }
    if (first.phi - second.phi).abs() <= TOL {
        return Err(illegal_value(
            "invalid value for lat_1/lat_2: lat_1 should be different from lat_2",
        ));
    }
    if first.phi.abs() <= TOL {
        return Err(illegal_value(
            "invalid value for lat_1: lat_1 should be different from 0",
        ));
    }
    check_latitude_of_centre(phi0)
}

impl ObliqueMercator {
    pub(super) fn new(
        shape: &EllipsoidConstants,
        definition: &ObliqueMercatorDefinition,
    ) -> Result<Self, Error> {
        let ObliqueMercatorDefinition {
            phi0,
            k0,
            ref central_line,
            no_rotation,
        } = *definition;
        if let CentralLine::TwoPoints { first, second } = central_line {
            check_two_points(phi0, first, second)?;
        }
        let com = shape.one_es.sqrt();
        let CentreConstants { a, b, big_e, d, f } = if phi0.abs() > EPS {
            let sinph0 = phi0.sin();
            let cosph0 = phi0.cos();
            let con = 1.0 - shape.es * sinph0 * sinph0;
            let cos_squared = cosph0 * cosph0;
            let b = (1.0 + shape.es * cos_squared * cos_squared / shape.one_es).sqrt();
            let d = b * com / (cosph0 * con.sqrt());
            let mut f = d * d - 1.0;
            if f <= 0.0 {
                f = 0.0;
            } else {
                f = f.sqrt();
                if phi0 < 0.0 {
                    f = -f;
                }
            }
            f += d;
            CentreConstants {
                a: b * k0 * com / con,
                b,
                big_e: f * tsfn(phi0, sinph0, shape.e).powf(b),
                d,
                f,
            }
        } else {
            CentreConstants {
                a: k0,
                b: 1.0 / com,
                big_e: 1.0,
                d: 1.0,
                f: 1.0,
            }
        };

        let CentralLineAngles {
            lam0,
            gamma0,
            gamma,
            alpha_c,
            no_offset,
        } = match *central_line {
            CentralLine::Azimuth {
                centre_longitude,
                azimuth,
                rectified_grid_angle,
                no_offset,
            } => {
                let gamma0 = aasin(azimuth.sin() / d)?;
                check_latitude_of_centre(phi0)?;
                CentralLineAngles {
                    lam0: centre_longitude - aasin(0.5 * (f - 1.0 / f) * gamma0.tan())? / b,
                    gamma0,
                    gamma: rectified_grid_angle,
                    alpha_c: azimuth,
                    no_offset,
                }
            }
            CentralLine::RectifiedGridAngle {
                centre_longitude,
                angle,
                no_offset,
            } => {
                let alpha_c = aasin(d * angle.sin()).map_err(|_| {
                    illegal_value(&format!(
                        "invalid value for gamma: given lat_0 value, |gamma| should be <= {} degrees",
                        (1.0 / d).asin().to_degrees()
                    ))
                })?;
                check_latitude_of_centre(phi0)?;
                CentralLineAngles {
                    lam0: centre_longitude - aasin(0.5 * (f - 1.0 / f) * angle.tan())? / b,
                    gamma0: angle,
                    gamma: angle,
                    alpha_c,
                    no_offset,
                }
            }
            CentralLine::TwoPoints { first, second } => {
                two_point_angles(shape, b, big_e, d, first, second)?
            }
        };

        let r_b = 1.0 / b;
        let ar_b = a * r_b;
        let br_a = 1.0 / ar_b;
        let u_0 = if no_offset {
            0.0
        } else {
            let u_0 = (ar_b * ((d * d - 1.0).sqrt() / alpha_c.cos()).atan()).abs();
            if phi0 < 0.0 { -u_0 } else { u_0 }
        };
        let half_gamma0 = 0.5 * gamma0;
        Ok(Self {
            lam0,
            e: shape.e,
            a,
            b,
            big_e,
            ar_b,
            br_a,
            r_b,
            singam: gamma0.sin(),
            cosgam: gamma0.cos(),
            sinrot: gamma.sin(),
            cosrot: gamma.cos(),
            v_pole_n: ar_b * (FRAC_PI_4 - half_gamma0).tan().ln(),
            v_pole_s: ar_b * (FRAC_PI_4 + half_gamma0).tan().ln(),
            u_0,
            no_rotation,
        })
    }
}

fn two_point_angles(
    shape: &EllipsoidConstants,
    b: f64,
    big_e: f64,
    d: f64,
    first: LambdaPhi,
    second: LambdaPhi,
) -> Result<CentralLineAngles, Error> {
    // omerc.cpp's setup from lat_1, lon_1, lat_2 and lon_2
    let h = tsfn(first.phi, first.phi.sin(), shape.e).powf(b);
    let l = tsfn(second.phi, second.phi.sin(), shape.e).powf(b);
    let f = big_e / h;
    let p = (l - h) / (l + h);
    if p == 0.0 {
        return Err(illegal_value("invalid value for eccentricity"));
    }
    let j = (big_e * big_e - l * h) / (big_e * big_e + l * h);
    let lam1 = first.lambda;
    let mut lam2 = second.lambda;
    let con = lam1 - lam2;
    if con < -PI {
        lam2 -= TAU;
    } else if con > PI {
        lam2 += TAU;
    }
    let lam0 = adjlon(0.5 * (lam1 + lam2) - (j * (0.5 * b * (lam1 - lam2)).tan() / p).atan() / b);
    let denominator = f - 1.0 / f;
    if denominator == 0.0 {
        return Err(illegal_value("invalid value for eccentricity"));
    }
    let gamma0 = (2.0 * (b * adjlon(lam1 - lam0)).sin() / denominator).atan();
    let alpha_c = aasin(d * gamma0.sin())?;
    Ok(CentralLineAngles {
        lam0,
        gamma0,
        gamma: alpha_c,
        alpha_c,
        no_offset: false,
    })
}

impl ClassicProjection for ObliqueMercator {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let mut u;
        let v;
        if (lp.phi.abs() - FRAC_PI_2).abs() > EPS {
            let w = self.big_e / tsfn(lp.phi, lp.phi.sin(), self.e).powf(self.b);
            let one_div_w = 1.0 / w;
            let s = 0.5 * (w - one_div_w);
            let t = 0.5 * (w + one_div_w);
            let big_v = (self.b * lp.lambda).sin();
            let big_u = (s * self.singam - big_v * self.cosgam) / t;
            if (big_u.abs() - 1.0).abs() < EPS {
                return Err(outside_domain());
            }
            v = 0.5 * self.ar_b * ((1.0 - big_u) / (1.0 + big_u)).ln();
            let temp = (self.b * lp.lambda).cos();
            u = if temp.abs() < TOL {
                self.a * lp.lambda
            } else {
                self.ar_b * (s * self.cosgam + big_v * self.singam).atan2(temp)
            };
        } else {
            v = if lp.phi > 0.0 {
                self.v_pole_n
            } else {
                self.v_pole_s
            };
            u = self.ar_b * lp.phi;
        }
        if self.no_rotation {
            return Ok(Coord::new(u, v));
        }
        u -= self.u_0;
        Ok(Coord::new(
            v * self.cosrot + u * self.sinrot,
            u * self.cosrot - v * self.sinrot,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let (v, u) = if self.no_rotation {
            (xy.y, xy.x)
        } else {
            (
                xy.x * self.cosrot - xy.y * self.sinrot,
                xy.y * self.cosrot + xy.x * self.sinrot + self.u_0,
            )
        };
        let qp = (-self.br_a * v).exp();
        if qp == 0.0 {
            return Err(outside_domain());
        }
        let sp = 0.5 * (qp - 1.0 / qp);
        let tp = 0.5 * (qp + 1.0 / qp);
        let vp = (self.br_a * u).sin();
        let up = (vp * self.cosgam + sp * self.singam) / tp;
        if (up.abs() - 1.0).abs() < EPS {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: if up < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
            });
        }
        let phi = self.big_e / ((1.0 + up) / (1.0 - up)).sqrt();
        let phi = phi2(phi.powf(1.0 / self.b), self.e)?;
        let lambda = -self.r_b * (sp * self.cosgam - vp * self.singam).atan2((self.br_a * u).cos());
        Ok(LambdaPhi { lambda, phi })
    }
}
