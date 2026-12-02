// adapted from PROJ src/projections/imw_p.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::sconics::standard_parallels;
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{MeridianDistance, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1e-10;

enum StandardParallel {
    Equator,
    Arc { sin_phi: f64, radius: f64 },
}

impl StandardParallel {
    fn new(phi: f64, es: f64) -> Self {
        if phi == 0.0 {
            return Self::Equator;
        }
        // imw_p.cpp xy
        let sin_phi = phi.sin();
        Self::Arc {
            sin_phi,
            radius: 1.0 / (phi.tan() * (1.0 - es * sin_phi * sin_phi).sqrt()),
        }
    }

    fn point(&self, lambda: f64) -> Coord {
        match *self {
            Self::Equator => Coord::new(lambda, 0.0),
            Self::Arc { sin_phi, radius } => {
                let angle = lambda * sin_phi;
                Coord::new(radius * angle.sin(), radius * (1.0 - angle.cos()))
            }
        }
    }
}

struct LocatedPoint {
    xy: Coord,
    // imw_p.cpp loc_for leaves yc as it was for a point on the equator
    southern_parallel_y: Option<f64>,
}

struct InternationalMapOfTheWorldPolyconic {
    es: f64,
    meridian_distance: MeridianDistance,
    phi1: f64,
    phi2: f64,
    southern: StandardParallel,
    northern: StandardParallel,
    c2: f64,
    p: f64,
    pp: f64,
    q: f64,
    qp: f64,
}

impl InternationalMapOfTheWorldPolyconic {
    fn locate(&self, lp: LambdaPhi) -> LocatedPoint {
        // imw_p.cpp loc_for
        if lp.phi == 0.0 {
            return LocatedPoint {
                xy: Coord::new(lp.lambda, 0.0),
                southern_parallel_y: None,
            };
        }
        let sp = lp.phi.sin();
        let m = self.meridian_distance.mlfn(lp.phi, sp, lp.phi.cos());
        let xa = self.pp + self.qp * m;
        let ya = self.p + self.q * m;
        let r = 1.0 / (lp.phi.tan() * (1.0 - self.es * sp * sp).sqrt());
        let mut c = (r * r - xa * xa).sqrt();
        if lp.phi < 0.0 {
            c = -c;
        }
        c += ya - r;
        let northern = self.northern.point(lp.lambda);
        let xb = northern.x;
        let yb = self.c2 + northern.y;
        let southern = self.southern.point(lp.lambda);
        let xc = southern.x;
        let yc = southern.y;
        let d = (xb - xc) / (yb - yc);
        let b = xc + d * (c + r - yc);
        let mut x = d * (r * r * (1.0 + d * d) - b * b).sqrt();
        if lp.phi > 0.0 {
            x = -x;
        }
        x = (b + x) / (1.0 + d * d);
        let mut y = (r * r - x * x).sqrt();
        if lp.phi > 0.0 {
            y = -y;
        }
        y += c + r;
        LocatedPoint {
            xy: Coord::new(x, y),
            southern_parallel_y: Some(yc),
        }
    }
}

impl ClassicProjection for InternationalMapOfTheWorldPolyconic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(self.locate(lp).xy)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        const ITERATIONS: usize = 1000;
        let mut lp = LambdaPhi {
            lambda: xy.x / self.phi2.cos(),
            phi: self.phi2,
        };
        let mut yc = 0.0;
        // imw_p.cpp fails when only the thousandth step converges, so that step is never run
        for _ in 1..ITERATIONS {
            let located = self.locate(lp);
            if let Some(southern_parallel_y) = located.southern_parallel_y {
                yc = southern_parallel_y;
            }
            let t = located.xy;
            let denominator = t.y - yc;
            if denominator != 0.0 || (t.y - xy.y).abs() > TOL {
                if denominator == 0.0 {
                    return Err(outside_domain());
                }
                lp.phi = (lp.phi - self.phi1) * (xy.y - yc) / denominator + self.phi1;
            }
            if t.x != 0.0 && (t.x - xy.x).abs() > TOL {
                lp.lambda = lp.lambda * xy.x / t.x;
            }
            let unconverged = (t.x - xy.x).abs() > TOL || (t.y - xy.y).abs() > TOL;
            if !unconverged {
                return Ok(lp);
            }
        }
        Err(outside_domain())
    }
}

pub(super) fn imw_p(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parallels = standard_parallels(&setup.parameters)?;
    let sigma = 0.5 * (parallels.phi2 + parallels.phi1);
    let (phi1, phi2) = if parallels.phi2 < parallels.phi1 {
        (parallels.phi2, parallels.phi1)
    } else {
        (parallels.phi1, parallels.phi2)
    };
    let lam1 = if setup.parameters.has("lon_1") {
        setup.parameters.radians("lon_1")?
    } else {
        let degrees: f64 = match sigma.to_degrees().abs() {
            mean if mean <= 60.0 => 2.0,
            mean if mean <= 76.0 => 4.0,
            _ => 8.0,
        };
        degrees.to_radians()
    };
    let shape = &setup.ellipsoid;
    let meridian_distance = MeridianDistance::new(shape.n);
    let southern = StandardParallel::new(phi1, shape.es);
    let northern = StandardParallel::new(phi2, shape.es);
    let Coord { x: x1, y: y1 } = southern.point(lam1);
    let Coord { x: x2, y: t2 } = northern.point(lam1);
    let m1 = meridian_distance.mlfn(phi1, phi1.sin(), phi1.cos());
    let m2 = meridian_distance.mlfn(phi2, phi2.sin(), phi2.cos());
    let t = m2 - m1;
    let s = x2 - x1;
    let y2 = (t * t - s * s).sqrt() + y1;
    let t = 1.0 / t;
    Ok(setup.projection(InternationalMapOfTheWorldPolyconic {
        es: shape.es,
        meridian_distance,
        phi1,
        phi2,
        southern,
        northern,
        c2: y2 - t2,
        p: (m2 * y1 - m1 * y2) * t,
        pp: (m2 * x1 - m1 * x2) * t,
        q: (y2 - y1) * t,
        qp: (x2 - x1) * t,
    }))
}
