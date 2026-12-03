// adapted from PROJ src/projections/tmerc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::math::{
    AUXILIARY_ORDER, AuxiliaryLatitude, MeridianDistance, auxiliary_coefficients,
    auxiliary_convert, auxiliary_convert_with_sine, rectifying_radius,
};
use super::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;

// tmerc.cpp refuses easting beyond 150 degrees of arc in the normalized plane
const MAX_NORMALIZED_EASTING: f64 = 2.623395162778;

// tmerc.cpp's FC1 to FC8
const FC1: f64 = 1.0;
const FC2: f64 = 0.5;
const FC3: f64 = 1.0 / 6.0;
const FC4: f64 = 1.0 / 12.0;
const FC5: f64 = 0.05;
const FC6: f64 = 1.0 / 30.0;
const FC7: f64 = 1.0 / 42.0;
const FC8: f64 = 1.0 / 56.0;

// tmerc.cpp's TMercAlgo, which +approx and +algo choose
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransverseMercatorAlgorithm {
    EvendenSnyder,
    PoderEngsager,
    Auto,
}

pub(crate) enum TransverseMercator {
    PoderEngsager(PoderEngsager),
    EvendenSnyder(EvendenSnyder),
    Auto {
        approximate: EvendenSnyder,
        exact: PoderEngsager,
    },
    Spherical(Spherical),
}

pub(crate) struct PoderEngsager {
    qn: f64,
    zb: f64,
    cgb: [f64; AUXILIARY_ORDER],
    cbg: [f64; AUXILIARY_ORDER],
    utg: [f64; AUXILIARY_ORDER],
    gtu: [f64; AUXILIARY_ORDER],
}

pub(crate) struct Spherical {
    esp: f64,
    ml0: f64,
    phi0: f64,
}

impl TransverseMercator {
    pub(crate) fn new(
        shape: &EllipsoidConstants,
        phi0: f64,
        k0: f64,
        algorithm: TransverseMercatorAlgorithm,
    ) -> Self {
        if shape.es == 0.0 {
            return Self::Spherical(Spherical {
                esp: k0,
                ml0: 0.5 * k0,
                phi0,
            });
        }
        // tmerc.cpp getAlgoFromParams runs auto as poder_engsager here, where its switch between the two was never worked out
        let outside_auto_criterion = shape.es > 0.1 || phi0 != 0.0 || (k0 - 1.0).abs() > 0.01;
        let algorithm = match algorithm {
            TransverseMercatorAlgorithm::Auto if outside_auto_criterion => {
                TransverseMercatorAlgorithm::PoderEngsager
            }
            chosen => chosen,
        };
        match algorithm {
            TransverseMercatorAlgorithm::Auto => Self::Auto {
                approximate: EvendenSnyder::new(shape, phi0, k0),
                exact: PoderEngsager::new(shape, phi0, k0),
            },
            TransverseMercatorAlgorithm::PoderEngsager => {
                Self::PoderEngsager(PoderEngsager::new(shape, phi0, k0))
            }
            TransverseMercatorAlgorithm::EvendenSnyder => {
                Self::EvendenSnyder(EvendenSnyder::new(shape, phi0, k0))
            }
        }
    }
}

impl ClassicProjection for TransverseMercator {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        match self {
            Self::PoderEngsager(exact) => exact.forward(lp),
            Self::EvendenSnyder(approximate) => approximate.forward(lp),
            // tmerc.cpp auto_e_fwd
            Self::Auto { approximate, exact } => {
                if lp.lambda.abs() > 3.0_f64.to_radians() {
                    exact.forward(lp)
                } else {
                    approximate.forward(lp)
                }
            }
            Self::Spherical(spherical) => spherical.forward(lp),
        }
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        match self {
            Self::PoderEngsager(exact) => exact.inverse(xy),
            Self::EvendenSnyder(approximate) => approximate.inverse(xy),
            // tmerc.cpp auto_e_inv approximates three degrees from the central meridian by this parabola
            Self::Auto { approximate, exact } => {
                if xy.x.abs() > 0.053 - 0.022 * xy.y * xy.y {
                    exact.inverse(xy)
                } else {
                    approximate.inverse(xy)
                }
            }
            Self::Spherical(spherical) => spherical.inverse(xy),
        }
    }
}

pub(crate) struct EvendenSnyder {
    es: f64,
    k0: f64,
    esp: f64,
    ml0: f64,
    meridian_distance: MeridianDistance,
}

impl EvendenSnyder {
    fn new(shape: &EllipsoidConstants, phi0: f64, k0: f64) -> Self {
        // tmerc.cpp setup_approx
        let meridian_distance = MeridianDistance::new(shape.n);
        Self {
            es: shape.es,
            k0,
            esp: shape.es / (1.0 - shape.es),
            ml0: meridian_distance.mlfn(phi0, phi0.sin(), phi0.cos()),
            meridian_distance,
        }
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        // tmerc.cpp approx_e_fwd refuses longitudes more than 90 degrees from the central meridian
        if lp.lambda < -FRAC_PI_2 || lp.lambda > FRAC_PI_2 {
            return Err(outside_domain());
        }
        let sinphi = lp.phi.sin();
        let cosphi = lp.phi.cos();
        let mut t = if cosphi.abs() > 1e-10 {
            sinphi / cosphi
        } else {
            0.0
        };
        t *= t;
        let mut al = cosphi * lp.lambda;
        let als = al * al;
        al /= (1.0 - self.es * sinphi * sinphi).sqrt();
        let n = self.esp * cosphi * cosphi;
        let x = self.k0
            * al
            * (FC1
                + FC3
                    * als
                    * (1.0 - t
                        + n
                        + FC5
                            * als
                            * (5.0
                                + t * (t - 18.0)
                                + n * (14.0 - 58.0 * t)
                                + FC7 * als * (61.0 + t * (t * (179.0 - t) - 479.0)))));
        let y = self.k0
            * (self.meridian_distance.mlfn(lp.phi, sinphi, cosphi) - self.ml0
                + sinphi
                    * al
                    * lp.lambda
                    * FC2
                    * (1.0
                        + FC4
                            * als
                            * (5.0 - t
                                + n * (9.0 + 4.0 * n)
                                + FC6
                                    * als
                                    * (61.0
                                        + t * (t - 58.0)
                                        + n * (270.0 - 330.0 * t)
                                        + FC8 * als * (1385.0 + t * (t * (543.0 - t) - 3111.0))))));
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // tmerc.cpp approx_e_inv
        let mut phi = self.meridian_distance.inv_mlfn(self.ml0 + xy.y / self.k0);
        if phi.abs() >= FRAC_PI_2 {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: if xy.y < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
            });
        }
        let sinphi = phi.sin();
        let cosphi = phi.cos();
        let mut t = if cosphi.abs() > 1e-10 {
            sinphi / cosphi
        } else {
            0.0
        };
        let n = self.esp * cosphi * cosphi;
        let mut con = 1.0 - self.es * sinphi * sinphi;
        let d = xy.x * con.sqrt() / self.k0;
        con *= t;
        t *= t;
        let ds = d * d;
        phi -= (con * ds / (1.0 - self.es))
            * FC2
            * (1.0
                - ds * FC4
                    * (5.0 + t * (3.0 - 9.0 * n) + n * (1.0 - 4.0 * n)
                        - ds * FC6
                            * (61.0 + t * (90.0 - 252.0 * n + 45.0 * t) + 46.0 * n
                                - ds * FC8 * (1385.0 + t * (3633.0 + t * (4095.0 + 1575.0 * t))))));
        let lambda = d
            * (FC1
                - ds * FC3
                    * (1.0 + 2.0 * t + n
                        - ds * FC5
                            * (5.0 + t * (28.0 + 24.0 * t + 8.0 * n) + 6.0 * n
                                - ds * FC7 * (61.0 + t * (662.0 + t * (1320.0 + 720.0 * t))))))
            / cosphi;
        Ok(LambdaPhi { lambda, phi })
    }
}

fn outside_domain() -> Error {
    Error::ProjectionError("coordinate outside the transverse Mercator domain".into())
}

struct ComplexClenshaw {
    real: f64,
    imaginary: f64,
}

fn clen_s(
    a: &[f64],
    sin_arg_r: f64,
    cos_arg_r: f64,
    sinh_arg_i: f64,
    cosh_arg_i: f64,
) -> ComplexClenshaw {
    let r = 2.0 * cos_arg_r * cosh_arg_i;
    let i = -2.0 * sin_arg_r * sinh_arg_i;
    let (mut hr1, mut hi1, mut hi) = (0.0, 0.0, 0.0);
    let mut coefficients = a.iter().rev();
    let mut hr = *coefficients.next().expect("series has coefficients");
    for &coefficient in coefficients {
        let hr2 = hr1;
        let hi2 = hi1;
        hr1 = hr;
        hi1 = hi;
        hr = -hr2 + r * hr1 - i * hi1 + coefficient;
        hi = -hi2 + i * hr1 + r * hi1;
    }
    let r = sin_arg_r * cosh_arg_i;
    let i = cos_arg_r * sinh_arg_i;
    ComplexClenshaw {
        real: r * hr - i * hi,
        imaginary: r * hi + i * hr,
    }
}

impl PoderEngsager {
    fn new(shape: &EllipsoidConstants, phi0: f64, k0: f64) -> Self {
        let n = shape.n;
        let cgb = auxiliary_coefficients(
            n,
            AuxiliaryLatitude::Conformal,
            AuxiliaryLatitude::Geographic,
        );
        let cbg = auxiliary_coefficients(
            n,
            AuxiliaryLatitude::Geographic,
            AuxiliaryLatitude::Conformal,
        );
        let qn = k0 * rectifying_radius(n);
        let utg = auxiliary_coefficients(
            n,
            AuxiliaryLatitude::Rectifying,
            AuxiliaryLatitude::Conformal,
        );
        let gtu = auxiliary_coefficients(
            n,
            AuxiliaryLatitude::Conformal,
            AuxiliaryLatitude::Rectifying,
        );
        let z = auxiliary_convert(phi0, &cbg);
        let zb = -qn * auxiliary_convert(z, &gtu);
        Self {
            qn,
            zb,
            cgb,
            cbg,
            utg,
            gtu,
        }
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let mut cn = auxiliary_convert(lp.phi, &self.cbg);
        let sin_cn = cn.sin();
        let cos_cn = cn.cos();
        let sin_ce = lp.lambda.sin();
        let cos_ce = lp.lambda.cos();

        let cos_cn_cos_ce = cos_cn * cos_ce;
        cn = sin_cn.atan2(cos_cn_cos_ce);

        let inv_denom_tan_ce = 1.0 / sin_cn.hypot(cos_cn_cos_ce);
        let tan_ce = sin_ce * cos_cn * inv_denom_tan_ce;

        let mut ce = tan_ce.asinh();

        let two_inv_denom_tan_ce = 2.0 * inv_denom_tan_ce;
        let two_inv_denom_tan_ce_square = two_inv_denom_tan_ce * inv_denom_tan_ce;
        let tmp_r = cos_cn_cos_ce * two_inv_denom_tan_ce_square;
        let sin_arg_r = sin_cn * tmp_r;
        let cos_arg_r = cos_cn_cos_ce * tmp_r - 1.0;

        let sinh_arg_i = tan_ce * two_inv_denom_tan_ce;
        let cosh_arg_i = two_inv_denom_tan_ce_square - 1.0;

        let correction = clen_s(&self.gtu, sin_arg_r, cos_arg_r, sinh_arg_i, cosh_arg_i);
        cn += correction.real;
        ce += correction.imaginary;
        if ce.abs() > MAX_NORMALIZED_EASTING {
            return Err(outside_domain());
        }
        Ok(Coord::new(self.qn * ce, self.qn * cn + self.zb))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let mut cn = (xy.y - self.zb) / self.qn;
        let mut ce = xy.x / self.qn;
        if ce.abs() > MAX_NORMALIZED_EASTING {
            return Err(outside_domain());
        }
        let sin_arg_r = (2.0 * cn).sin();
        let cos_arg_r = (2.0 * cn).cos();

        let exp_2_ce = (2.0 * ce).exp();
        let half_inv_exp_2_ce = 0.5 / exp_2_ce;
        let sinh_arg_i = 0.5 * exp_2_ce - half_inv_exp_2_ce;
        let cosh_arg_i = 0.5 * exp_2_ce + half_inv_exp_2_ce;

        let correction = clen_s(&self.utg, sin_arg_r, cos_arg_r, sinh_arg_i, cosh_arg_i);
        cn += correction.real;
        ce += correction.imaginary;

        let sin_cn = cn.sin();
        let cos_cn = cn.cos();

        let sinh_ce = ce.sinh();
        ce = sinh_ce.atan2(cos_cn);
        let modulus_ce = sinh_ce.hypot(cos_cn);
        let rr = sin_cn.hypot(modulus_ce);
        cn = sin_cn.atan2(modulus_ce);

        let phi = auxiliary_convert_with_sine(cn, sin_cn / rr, modulus_ce / rr, &self.cgb);
        Ok(LambdaPhi { lambda: ce, phi })
    }
}

impl Spherical {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let cosphi = lp.phi.cos();
        let mut b = cosphi * lp.lambda.sin();
        if (b.abs() - 1.0).abs() <= EPS10 {
            return Err(outside_domain());
        }

        let x = self.ml0 * ((1.0 + b) / (1.0 - b)).ln();
        let mut y;
        if cosphi == 1.0 {
            y = if lp.lambda < -FRAC_PI_2 || lp.lambda > FRAC_PI_2 {
                std::f64::consts::PI
            } else {
                0.0
            };
        } else {
            y = cosphi * lp.lambda.cos() / (1.0 - b * b).sqrt();
            b = y.abs();
            if b >= 1.0 {
                if (b - 1.0) > EPS10 {
                    return Err(outside_domain());
                }
                y = 0.0;
            } else {
                y = y.acos();
            }
        }

        if lp.phi < 0.0 {
            y = -y;
        }
        y = self.esp * (y - self.phi0);
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let mut h = (xy.x / self.esp).exp();
        if h == 0.0 {
            return Err(outside_domain());
        }
        let g = 0.5 * (h - 1.0 / h);
        let d = self.phi0 + xy.y / self.esp;
        h = d.cos();
        let phi = ((1.0 - h * h) / (1.0 + g * g)).sqrt().asin().copysign(d);
        let lambda = if g != 0.0 || h != 0.0 {
            g.atan2(h)
        } else {
            0.0
        };
        Ok(LambdaPhi { lambda, phi })
    }
}
