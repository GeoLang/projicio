// adapted from PROJ src/projections/rouss.cpp and src/proj_mdist.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const MERIDIAN_DISTANCE_MAX_ITERATIONS: usize = 20;

struct EvendenMeridianDistance {
    es: f64,
    scaled_elliptic_integral: f64,
    b: Vec<f64>,
}

impl EvendenMeridianDistance {
    fn new(es: f64) -> Self {
        // proj_mdist.cpp proj_mdist_ini
        let mut terms = [0.0; MERIDIAN_DISTANCE_MAX_ITERATIONS];
        let mut ens = es;
        let mut numf = 1.0;
        let mut twon1 = 1.0;
        let mut denfi = 1.0;
        let mut denf = 1.0;
        let mut twon = 4.0;
        let mut el = 1.0;
        let mut es_sum = 1.0;
        let mut count = MERIDIAN_DISTANCE_MAX_ITERATIONS;
        for (i, term) in terms.iter_mut().enumerate().skip(1) {
            numf *= twon1 * twon1;
            let den = twon * denf * denf * twon1;
            let t = numf / den;
            *term = t * ens;
            es_sum -= *term;
            ens *= es;
            twon *= 4.0;
            denfi += 1.0;
            denf *= denfi;
            twon1 += 2.0;
            if es_sum == el {
                count = i;
                break;
            }
            el = es_sum;
        }
        let scaled_elliptic_integral = es_sum;
        let mut b = Vec::with_capacity(count);
        es_sum = 1.0 - es_sum;
        b.push(es_sum);
        let mut numf = 1.0;
        let mut denf = 1.0;
        let mut numfi = 2.0;
        let mut denfi = 3.0;
        for term in &terms[1..count] {
            es_sum -= term;
            numf *= numfi;
            denf *= denfi;
            b.push(es_sum * numf / denf);
            numfi += 2.0;
            denfi += 2.0;
        }
        Self {
            es,
            scaled_elliptic_integral,
            b,
        }
    }

    fn distance(&self, phi: f64, sin_phi: f64, cos_phi: f64) -> f64 {
        // proj_mdist.cpp proj_mdist
        let sc = sin_phi * cos_phi;
        let sin_phi2 = sin_phi * sin_phi;
        let d =
            phi * self.scaled_elliptic_integral - self.es * sc / (1.0 - self.es * sin_phi2).sqrt();
        let sum = self
            .b
            .iter()
            .rev()
            .skip(1)
            .fold(self.b[self.b.len() - 1], |sum, coefficient| {
                coefficient + sin_phi2 * sum
            });
        d + sc * sum
    }

    fn latitude(&self, distance: f64) -> Result<f64, Error> {
        // proj_mdist.cpp proj_inv_mdist
        const TOL: f64 = 1e-14;
        let k = 1.0 / (1.0 - self.es);
        let mut phi = distance;
        for _ in 0..MERIDIAN_DISTANCE_MAX_ITERATIONS {
            let s = phi.sin();
            let t = 1.0 - self.es * s * s;
            let t = (self.distance(phi, s, phi.cos()) - distance) * (t * t.sqrt()) * k;
            phi -= t;
            if t.abs() < TOL {
                return Ok(phi);
            }
        }
        Err(outside_domain())
    }
}

struct Roussilhe {
    k0: f64,
    es: f64,
    s0: f64,
    meridian: EvendenMeridianDistance,
    a: [f64; 6],
    b: [f64; 8],
    c: [f64; 8],
    d: [f64; 11],
}

impl ClassicProjection for Roussilhe {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let [a1, a2, a3, a4, a5, a6] = self.a;
        let [b1, b2, b3, b4, b5, b6, b7, b8] = self.b;
        let cp = lp.phi.cos();
        let sp = lp.phi.sin();
        let s = self.meridian.distance(lp.phi, sp, cp) - self.s0;
        let s2 = s * s;
        let al = lp.lambda * cp / (1.0 - self.es * sp * sp).sqrt();
        let al2 = al * al;
        Ok(Coord::new(
            self.k0 * al * (1.0 + s2 * (a1 + s2 * a4) - al2 * (a2 + s * a3 + s2 * a5 + al2 * a6)),
            self.k0
                * (al2 * (b1 + al2 * b4)
                    + s * (1.0
                        + al2 * (b3 - al2 * b6)
                        + s2 * (b2 + s2 * b8)
                        + s * al2 * (b5 + s * b7))),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let [c1, c2, c3, c4, c5, c6, c7, c8] = self.c;
        let [d1, d2, d3, d4, d5, d6, d7, d8, d9, d10, d11] = self.d;
        let x = xy.x / self.k0;
        let y = xy.y / self.k0;
        let x2 = x * x;
        let y2 = y * y;
        let al = x
            * (1.0 - c1 * y2
                + x2 * (c2 + c3 * y - c4 * x2 + c5 * y2 - c7 * x2 * y)
                + y2 * (c6 * y2 - c8 * x2 * y));
        let s = self.s0
            + y * (1.0 + y2 * (-d2 + d8 * y2))
            + x2 * (-d1
                + y * (-d3 + y * (-d5 + y * (-d7 + y * d11)))
                + x2 * (d4 + y * (d6 + y * d10) - x2 * d9));
        let phi = self.meridian.latitude(s)?;
        let s = phi.sin();
        Ok(LambdaPhi {
            lambda: al * (1.0 - self.es * s * s).sqrt() / phi.cos(),
            phi,
        })
    }
}

pub(super) fn rouss(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let shape = &setup.ellipsoid;
    let phi0 = setup.phi0;
    let meridian = EvendenMeridianDistance::new(shape.es);
    let sin_phi0 = phi0.sin();
    let s0 = meridian.distance(phi0, sin_phi0, phi0.cos());
    let es2 = shape.es * sin_phi0 * sin_phi0;
    let t = 1.0 - es2;
    let n0 = 1.0 / t.sqrt();
    let r_r0_2 = t * t / shape.one_es;
    let r_r0_4 = r_r0_2 * r_r0_2;
    let t = phi0.tan();
    let t2 = t * t;
    let a1 = r_r0_2 / 4.0;
    let a2 = r_r0_2 * (2.0 * t2 - 1.0 - 2.0 * es2) / 12.0;
    let a = [
        a1,
        a2,
        r_r0_2 * t * (1.0 + 4.0 * t2) / (12.0 * n0),
        r_r0_4 / 24.0,
        r_r0_4 * (-1.0 + t2 * (11.0 + 12.0 * t2)) / 24.0,
        r_r0_4 * (-2.0 + t2 * (11.0 - 2.0 * t2)) / 240.0,
    ];
    let b = [
        t / (2.0 * n0),
        r_r0_2 / 12.0,
        r_r0_2 * (1.0 + 2.0 * t2 - 2.0 * es2) / 4.0,
        r_r0_2 * t * (2.0 - t2) / (24.0 * n0),
        r_r0_2 * t * (5.0 + 4.0 * t2) / (8.0 * n0),
        r_r0_4 * (-2.0 + t2 * (-5.0 + 6.0 * t2)) / 48.0,
        r_r0_4 * (5.0 + t2 * (19.0 + 12.0 * t2)) / 24.0,
        r_r0_4 / 120.0,
    ];
    let c = [
        a1,
        a2,
        r_r0_2 * t * (1.0 + t2) / (3.0 * n0),
        r_r0_4 * (-3.0 + t2 * (34.0 + 22.0 * t2)) / 240.0,
        r_r0_4 * (4.0 + t2 * (13.0 + 12.0 * t2)) / 24.0,
        r_r0_4 / 16.0,
        r_r0_4 * t * (11.0 + t2 * (33.0 + t2 * 16.0)) / (48.0 * n0),
        r_r0_4 * t * (1.0 + t2 * 4.0) / (36.0 * n0),
    ];
    let d = [
        t / (2.0 * n0),
        r_r0_2 / 12.0,
        r_r0_2 * (2.0 * t2 + 1.0 - 2.0 * es2) / 4.0,
        r_r0_2 * t * (1.0 + t2) / (8.0 * n0),
        r_r0_2 * t * (1.0 + t2 * 2.0) / (4.0 * n0),
        r_r0_4 * (1.0 + t2 * (6.0 + t2 * 6.0)) / 16.0,
        r_r0_4 * t2 * (3.0 + t2 * 4.0) / 8.0,
        r_r0_4 / 80.0,
        r_r0_4 * t * (-21.0 + t2 * (178.0 - t2 * 26.0)) / 720.0,
        r_r0_4 * t * (29.0 + t2 * (86.0 + t2 * 48.0)) / (96.0 * n0),
        r_r0_4 * t * (37.0 + t2 * 44.0) / (96.0 * n0),
    ];
    Ok(setup.projection(Roussilhe {
        k0: setup.k0,
        es: shape.es,
        s0,
        meridian,
        a,
        b,
        c,
        d,
    }))
}
