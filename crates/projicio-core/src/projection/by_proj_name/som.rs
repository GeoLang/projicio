// adapted from PROJ src/projections/som.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{aasin, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1e-7;

struct Orbit {
    p22: f64,
    sa: f64,
    ca: f64,
    q: f64,
    t: f64,
    u: f64,
    w: f64,
    xj: f64,
}

impl Orbit {
    fn s(&self, lamdp: f64, sdsq: f64) -> f64 {
        self.p22
            * self.sa
            * lamdp.cos()
            * ((1.0 + self.t * sdsq) / ((1.0 + self.w * sdsq) * (1.0 + self.q * sdsq))).sqrt()
    }
}

#[derive(Default)]
struct Series {
    a2: f64,
    a4: f64,
    b: f64,
    c1: f64,
    c3: f64,
}

impl Series {
    // som.cpp seraz0
    fn add_term(&mut self, orbit: &Orbit, lam_degrees: f64, mult: f64) {
        let lam = lam_degrees.to_radians();
        let sd = lam.sin();
        let sdsq = sd * sd;
        let s = orbit.s(lam, sdsq);
        let d_1 = 1.0 + orbit.q * sdsq;
        let h = ((1.0 + orbit.q * sdsq) / (1.0 + orbit.w * sdsq)).sqrt()
            * ((1.0 + orbit.w * sdsq) / (d_1 * d_1) - orbit.p22 * orbit.ca);
        let sq = (orbit.xj * orbit.xj + s * s).sqrt();
        let fc = mult * (h * orbit.xj - s * s) / sq;
        self.b += fc;
        self.a2 += fc * (lam + lam).cos();
        self.a4 += fc * (lam * 4.0).cos();
        let fc = mult * s * (h + orbit.xj) / sq;
        self.c1 += fc * lam.cos();
        self.c3 += fc * (lam * 3.0).cos();
    }
}

struct SpaceObliqueMercator {
    orbit: Orbit,
    series: Series,
    rlm: f64,
    rlm2: f64,
    es: f64,
    one_es: f64,
    rone_es: f64,
}

impl ClassicProjection for SpaceObliqueMercator {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let Orbit {
            p22, sa, ca, xj, ..
        } = self.orbit;
        let phi = lp.phi.clamp(-FRAC_PI_2, FRAC_PI_2);
        let mut lampp = if phi >= 0.0 { FRAC_PI_2 } else { 1.5 * PI };
        let tanphi = phi.tan();
        let mut nn = 0;
        let mut l: i32;
        let mut lamt = 0.0;
        let mut lamdp = 0.0;
        loop {
            let mut sav = lampp;
            let lamtp = lp.lambda + p22 * lampp;
            let cl = lamtp.cos();
            let fac = if cl < 0.0 {
                lampp + lampp.sin() * FRAC_PI_2
            } else {
                lampp - lampp.sin() * FRAC_PI_2
            };
            // som.cpp counts l down from 50 and ends at -1 when the loop runs out, which it treats as converged
            l = 50;
            while l >= 0 {
                lamt = lp.lambda + p22 * sav;
                let c = lamt.cos();
                if c.abs() < TOL {
                    lamt -= TOL;
                }
                let xlam = (self.one_es * tanphi * sa + lamt.sin() * ca) / c;
                lamdp = xlam.atan() + fac;
                if (sav.abs() - lamdp.abs()).abs() < TOL {
                    break;
                }
                sav = lamdp;
                l -= 1;
            }
            if l == 0 {
                break;
            }
            nn += 1;
            if nn >= 3 || (lamdp > self.rlm && lamdp < self.rlm2) {
                break;
            }
            if lamdp <= self.rlm {
                lampp = 2.5 * PI;
            } else if lamdp >= self.rlm2 {
                lampp = FRAC_PI_2;
            }
        }
        if l == 0 {
            return Err(outside_domain());
        }
        let sp = phi.sin();
        let phidp = aasin(
            (self.one_es * ca * sp - sa * phi.cos() * lamt.sin())
                / (1.0 - self.es * sp * sp).sqrt(),
        )?;
        let tanph = (FRAC_PI_4 + 0.5 * phidp).tan().ln();
        let sd = lamdp.sin();
        let s = self.orbit.s(lamdp, sd * sd);
        let d = (xj * xj + s * s).sqrt();
        let Series { a2, a4, b, c1, c3 } = self.series;
        Ok(Coord::new(
            b * lamdp + a2 * (2.0 * lamdp).sin() + a4 * (lamdp * 4.0).sin() - tanph * s / d,
            c1 * sd + c3 * (lamdp * 3.0).sin() + tanph * xj / d,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let Orbit {
            p22,
            sa,
            ca,
            q,
            u,
            xj,
            ..
        } = self.orbit;
        let Series { a2, a4, b, c1, c3 } = self.series;
        let mut lamdp = xy.x / b;
        let mut s;
        let mut nn = 50;
        loop {
            let sav = lamdp;
            let sd = lamdp.sin();
            s = self.orbit.s(lamdp, sd * sd);
            lamdp = xy.x + xy.y * s / xj
                - a2 * (2.0 * lamdp).sin()
                - a4 * (lamdp * 4.0).sin()
                - s / xj * (c1 * lamdp.sin() + c3 * (lamdp * 3.0).sin());
            lamdp /= b;
            let unconverged = (lamdp - sav).abs() >= TOL;
            if !unconverged {
                break;
            }
            nn -= 1;
            if nn == 0 {
                break;
            }
        }
        let sl = lamdp.sin();
        let fac =
            ((1.0 + s * s / xj / xj).sqrt() * (xy.y - c1 * sl - c3 * (lamdp * 3.0).sin())).exp();
        let phidp = 2.0 * (fac.atan() - FRAC_PI_4);
        let dd = sl * sl;
        if lamdp.cos().abs() < TOL {
            lamdp -= TOL;
        }
        let spp = phidp.sin();
        let sppsq = spp * spp;
        let denom = 1.0 - sppsq * (1.0 + u);
        if denom == 0.0 {
            return Err(outside_domain());
        }
        let mut lamt = (((1.0 - sppsq * self.rone_es) * lamdp.tan() * ca
            - spp * sa * ((1.0 + q * dd) * (1.0 - sppsq) - sppsq * u).sqrt() / lamdp.cos())
            / denom)
            .atan();
        let sl = if lamt >= 0.0 { 1.0 } else { -1.0 };
        let scl = if lamdp.cos() >= 0.0 { 1.0 } else { -1.0 };
        lamt -= FRAC_PI_2 * (1.0 - scl) * sl;
        let phi = if sa.abs() < TOL {
            aasin(spp / (self.one_es * self.one_es + self.es * sppsq).sqrt())?
        } else {
            ((lamdp.tan() * lamt.cos() - ca * lamt.sin()) / (self.one_es * sa)).atan()
        };
        Ok(LambdaPhi {
            lambda: lamt - p22 * lamdp,
            phi,
        })
    }
}

struct OrbitParameters {
    lam0: f64,
    alf: f64,
    p22: f64,
    rlm: f64,
}

// som.cpp som_setup
fn space_oblique_mercator(
    setup: &ProjectionSetup,
    parameters: OrbitParameters,
) -> ProjNamedProjection {
    let shape = &setup.ellipsoid;
    let sa = parameters.alf.sin();
    let mut ca = parameters.alf.cos();
    if ca.abs() < 1e-9 {
        ca = 1e-9;
    }
    let esc = shape.es * ca * ca;
    let ess = shape.es * sa * sa;
    let w = (1.0 - esc) * shape.rone_es;
    let orbit = Orbit {
        p22: parameters.p22,
        sa,
        ca,
        q: ess * shape.rone_es,
        t: ess * (2.0 - shape.es) * shape.rone_es * shape.rone_es,
        u: esc * shape.rone_es,
        w: w * w - 1.0,
        xj: shape.one_es * shape.one_es * shape.one_es,
    };
    let mut series = Series::default();
    series.add_term(&orbit, 0.0, 1.0);
    let mut lam = 9.0;
    while lam <= 81.0001 {
        series.add_term(&orbit, lam, 4.0);
        lam += 18.0;
    }
    let mut lam = 18.0;
    while lam <= 72.0001 {
        series.add_term(&orbit, lam, 2.0);
        lam += 18.0;
    }
    series.add_term(&orbit, 90.0, 1.0);
    series.a2 /= 30.0;
    series.a4 /= 60.0;
    series.b /= 30.0;
    series.c1 /= 15.0;
    series.c3 /= 45.0;
    let projection = SpaceObliqueMercator {
        orbit,
        series,
        rlm: parameters.rlm,
        rlm2: parameters.rlm + TAU,
        es: shape.es,
        one_es: shape.one_es,
        rone_es: shape.rone_es,
    };
    ProjNamedProjection {
        lam0: parameters.lam0,
        ..setup.projection(projection)
    }
}

pub(super) fn som(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let lam0 = parameters.radians("asc_lon")?;
    if !(-TAU..=TAU).contains(&lam0) {
        return Err(SetupError::Refused(
            "Invalid value for ascending longitude: should be in [-2pi, 2pi] range".to_string(),
        ));
    }
    let alf = parameters.radians("inc_angle")?;
    if !(0.0..=PI).contains(&alf) {
        return Err(SetupError::Refused(
            "Invalid value for inclination angle: should be in [0, pi] range".to_string(),
        ));
    }
    let p22 = parameters.number("ps_rev")?;
    if p22 < 0.0 {
        return Err(SetupError::Refused(
            "Number of days per rotation should be positive".to_string(),
        ));
    }
    Ok(space_oblique_mercator(
        setup,
        OrbitParameters {
            lam0,
            alf,
            p22,
            rlm: 0.0,
        },
    ))
}

pub(super) fn misrsom(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let path = setup.parameters.integer("path")?;
    if !(1..=233).contains(&path) {
        return Err(SetupError::Refused(
            "Invalid value for path: path should be in [1, 233] range".to_string(),
        ));
    }
    Ok(space_oblique_mercator(
        setup,
        OrbitParameters {
            lam0: 129.3056f64.to_radians() - TAU / 233.0 * f64::from(path),
            alf: 98.30382f64.to_radians(),
            p22: 98.88 / 1440.0,
            rlm: 0.0,
        },
    ))
}

pub(super) fn lsat(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let land = parameters.integer("lsat")?;
    if !(1..=5).contains(&land) {
        return Err(SetupError::Refused(
            "Invalid value for lsat: lsat should be in [1, 5] range".to_string(),
        ));
    }
    let path = parameters.integer("path")?;
    let max_path = if land <= 3 { 251 } else { 233 };
    if !(1..=max_path).contains(&path) {
        return Err(SetupError::Refused(format!(
            "Invalid value for path: path should be in [1, {max_path}] range"
        )));
    }
    let (lam0, p22, alf) = if land <= 3 {
        (
            128.87f64.to_radians() - TAU / 251.0 * f64::from(path),
            103.2669323,
            99.092f64.to_radians(),
        )
    } else {
        (
            129.3f64.to_radians() - TAU / 233.0 * f64::from(path),
            98.8841202,
            98.2f64.to_radians(),
        )
    };
    Ok(space_oblique_mercator(
        setup,
        OrbitParameters {
            lam0,
            alf,
            p22: p22 / 1440.0,
            rlm: PI * (1.0 / 248.0 + 0.5161290322580645),
        },
    ))
}
