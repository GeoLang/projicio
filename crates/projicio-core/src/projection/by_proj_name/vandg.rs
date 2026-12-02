// adapted from PROJ src/projections/vandg.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1.0e-10;
const THIRD: f64 = 0.3333333333333333;
const C2_27: f64 = 0.07407407407407407;
const PI4_3: f64 = 4.188790204786391;
const PISQ: f64 = 9.869604401089358;
const TPISQ: f64 = 19.739208802178716;
const HPISQ: f64 = 4.934802200544679;

struct VanDerGrinten {
    over: bool,
}

impl ClassicProjection for VanDerGrinten {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        // Snyder (1987), p. 241, equations 29-1 to 29-6
        let p2 = (lp.phi / FRAC_PI_2).abs();
        if p2 - TOL > 1.0 {
            return Err(outside_domain());
        }
        let sign = if self.over && lp.lambda.abs() > PI {
            -1.0
        } else {
            1.0
        };
        let p2 = if p2 > 1.0 { 1.0 } else { p2 };
        if lp.phi.abs() <= TOL {
            return Ok(Coord::new(lp.lambda, 0.0));
        }
        if lp.lambda.abs() <= TOL || (p2 - 1.0).abs() < TOL {
            let y = PI * (0.5 * p2.asin()).tan();
            return Ok(Coord::new(0.0, if lp.phi < 0.0 { -y } else { y }));
        }
        let al = 0.5 * sign * (PI / lp.lambda - lp.lambda / PI).abs();
        let al2 = al * al;
        let g = (1.0 - p2 * p2).sqrt();
        let g = g / (p2 + g - 1.0);
        let g2 = g * g;
        let p = g * (2.0 / p2 - 1.0);
        let p2 = p * p;
        let x = g - p2;
        let g = p2 + al2;
        let x = PI * (al * x + (al2 * x * x - g * (g2 - p2)).sqrt()).abs() / g;
        let x = if lp.lambda < 0.0 { -x } else { x };
        let y = (x / PI).abs();
        let y = 1.0 - y * (y + 2.0 * al);
        if y < -TOL {
            return Err(outside_domain());
        }
        let y = if y < 0.0 {
            0.0
        } else {
            y.sqrt() * if lp.phi < 0.0 { -PI } else { PI }
        };
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // Snyder (1987), p. 242, equations 29-11 to 29-18
        let x2 = xy.x * xy.x;
        let ay = xy.y.abs();
        if ay < TOL {
            let t = x2 * x2 + TPISQ * (x2 + HPISQ);
            let lambda = if xy.x.abs() <= TOL {
                0.0
            } else {
                0.5 * (x2 - PISQ + t.sqrt()) / xy.x
            };
            return Ok(LambdaPhi { lambda, phi: 0.0 });
        }
        let y2 = xy.y * xy.y;
        let r = x2 + y2;
        let r2 = r * r;
        let c1 = -PI * ay * (r + PISQ);
        let c3 = r2 + TAU * (ay * r + PI * (y2 + PI * (ay + FRAC_PI_2)));
        let c2 = c1 + PISQ * (r - 3.0 * y2);
        let c0 = PI * ay;
        let c2 = c2 / c3;
        let al = c1 / c3 - THIRD * c2 * c2;
        let m = 2.0 * (-THIRD * al).sqrt();
        let d = C2_27 * c2 * c2 * c2 + (c0 * c0 - THIRD * c2 * c1) / c3;
        let al_mul_m = al * m;
        if al_mul_m.abs() < 1e-16 {
            return Err(outside_domain());
        }
        let d = 3.0 * d / al_mul_m;
        let t = d.abs();
        // NaN values of t fail here as in vandg.cpp
        if t - TOL <= 1.0 {
            let d = if t > 1.0 {
                if d > 0.0 { 0.0 } else { PI }
            } else {
                d.acos()
            };
            // r exceeds pi squared for points the forward projection gives beyond 180 degrees under +over
            let d = if r > PISQ { TAU - d } else { d };
            let phi = PI * (m * (d * THIRD + PI4_3).cos() - THIRD * c2);
            let phi = if xy.y < 0.0 { -phi } else { phi };
            let t = r2 + TPISQ * (x2 - y2 + HPISQ);
            let lambda = if xy.x.abs() <= TOL {
                0.0
            } else {
                0.5 * (r - PISQ + if t <= 0.0 { 0.0 } else { t.sqrt() }) / xy.x
            };
            return Ok(LambdaPhi { lambda, phi });
        }
        Err(outside_domain())
    }
}

pub(super) fn vandg(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(VanDerGrinten { over: setup.over }))
}
