// adapted from PROJ src/projections/robin.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

// robin.cpp keeps its coefficients as float, at 5 degree intervals of latitude
#[rustfmt::skip]
const X: [[f32; 4]; 19] = [
    [1.0, 2.2199e-17, -7.15515e-05, 3.1103e-06],
    [0.9986, -0.000482243, -2.4897e-05, -1.3309e-06],
    [0.9954, -0.00083103, -4.48605e-05, -9.86701e-07],
    [0.99, -0.00135364, -5.9661e-05, 3.6777e-06],
    [0.9822, -0.00167442, -4.49547e-06, -5.72411e-06],
    [0.973, -0.00214868, -9.03571e-05, 1.8736e-08],
    [0.96, -0.00305085, -9.00761e-05, 1.64917e-06],
    [0.9427, -0.00382792, -6.53386e-05, -2.6154e-06],
    [0.9216, -0.00467746, -0.00010457, 4.81243e-06],
    [0.8962, -0.00536223, -3.23831e-05, -5.43432e-06],
    [0.8679, -0.00609363, -0.000113898, 3.32484e-06],
    [0.835, -0.00698325, -6.40253e-05, 9.34959e-07],
    [0.7986, -0.00755338, -5.00009e-05, 9.35324e-07],
    [0.7597, -0.00798324, -3.5971e-05, -2.27626e-06],
    [0.7186, -0.00851367, -7.01149e-05, -8.6303e-06],
    [0.6732, -0.00986209, -0.000199569, 1.91974e-05],
    [0.6213, -0.010418, 8.83923e-05, 6.24051e-06],
    [0.5722, -0.00906601, 0.000182, 6.24051e-06],
    [0.5322, -0.00677797, 0.000275608, 6.24051e-06],
];

#[rustfmt::skip]
const Y: [[f32; 4]; 19] = [
    [-5.20417e-18, 0.0124, 1.21431e-18, -8.45284e-11],
    [0.062, 0.0124, -1.26793e-09, 4.22642e-10],
    [0.124, 0.0124, 5.07171e-09, -1.60604e-09],
    [0.186, 0.0123999, -1.90189e-08, 6.00152e-09],
    [0.248, 0.0124002, 7.10039e-08, -2.24e-08],
    [0.31, 0.0123992, -2.64997e-07, 8.35986e-08],
    [0.372, 0.0124029, 9.88983e-07, -3.11994e-07],
    [0.434, 0.0123893, -3.69093e-06, -4.35621e-07],
    [0.4958, 0.0123198, -1.02252e-05, -3.45523e-07],
    [0.5571, 0.0121916, -1.54081e-05, -5.82288e-07],
    [0.6176, 0.0119938, -2.41424e-05, -5.25327e-07],
    [0.6769, 0.011713, -3.20223e-05, -5.16405e-07],
    [0.7346, 0.0113541, -3.97684e-05, -6.09052e-07],
    [0.7903, 0.0109107, -4.89042e-05, -1.04739e-06],
    [0.8435, 0.0103431, -6.4615e-05, -1.40374e-09],
    [0.8936, 0.00969686, -6.4636e-05, -8.547e-06],
    [0.9394, 0.00840947, -0.000192841, -4.2106e-06],
    [0.9761, 0.00616527, -0.000256, -4.2106e-06],
    [1.0, 0.00328947, -0.000319159, -4.2106e-06],
];

const FXC: f64 = 0.8487;
const FYC: f64 = 1.3523;
const C1: f64 = 11.459155902616464;
const RC1: f64 = 0.08726646259971647;
const NODES: usize = 18;
const ONE_EPS: f64 = 1.000001;

fn value(coefficients: &[f32; 4], z: f64) -> f64 {
    // robin.cpp's V macro
    let [c0, c1, c2, c3] = coefficients.map(f64::from);
    c0 + z * (c1 + z * (c2 + z * c3))
}

fn derivative(coefficients: &[f32; 4], z: f64) -> f64 {
    // robin.cpp's DV macro
    let [_, c1, c2, c3] = coefficients.map(f64::from);
    c1 + 2.0 * z * c2 + z * z * 3.0 * c3
}

struct Robinson;

impl ClassicProjection for Robinson {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let dphi = lp.phi.abs();
        if lp.phi.is_nan() {
            return Err(outside_domain());
        }
        let node = ((dphi * C1 + 1e-15).floor() as usize).min(NODES);
        let dphi = (dphi - RC1 * node as f64).to_degrees();
        let y = value(&Y[node], dphi) * FYC;
        Ok(Coord::new(
            value(&X[node], dphi) * FXC * lp.lambda,
            if lp.phi < 0.0 { -y } else { y },
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 100;
        const EPS: f64 = 1e-10;
        let lambda = xy.x / FXC;
        let phi = (xy.y / FYC).abs();
        if phi >= 1.0 {
            if phi > ONE_EPS {
                return Err(outside_domain());
            }
            return Ok(LambdaPhi {
                lambda: lambda / f64::from(X[NODES][0]),
                phi: if xy.y < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
            });
        }
        if phi.is_nan() {
            return Err(outside_domain());
        }
        let mut node = (phi * NODES as f64).floor() as usize;
        if node >= NODES {
            return Err(outside_domain());
        }
        loop {
            if f64::from(Y[node][0]) > phi {
                node -= 1;
            } else if f64::from(Y[node + 1][0]) <= phi {
                node += 1;
            } else {
                break;
            }
        }
        let coefficients = &Y[node];
        let c0 = f64::from(coefficients[0]);
        let mut t = 5.0 * (phi - c0) / (f64::from(Y[node + 1][0]) - c0);
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let t1 = (value(coefficients, t) - phi) / derivative(coefficients, t);
            t -= t1;
            if t1.abs() < EPS {
                converged = true;
                break;
            }
        }
        if !converged {
            return Err(outside_domain());
        }
        let phi = (5.0 * node as f64 + t).to_radians();
        let lambda = lambda / value(&X[node], t);
        if lambda.abs() > PI {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda,
            phi: if xy.y < 0.0 { -phi } else { phi },
        })
    }
}

pub(super) fn robin(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Robinson))
}
