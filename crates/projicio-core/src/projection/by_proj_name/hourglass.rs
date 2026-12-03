// adapted from PROJ src/projections/hourglass.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{AuthalicLatitude, authalic_q, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Error};

struct Authalic {
    shape: EllipsoidConstants,
    latitude: AuthalicLatitude,
}

struct Hourglass {
    n: f64,
    n_plus_one: f64,
    square_root_of_s: f64,
    l: f64,
    l_power_n_minus_one_over_n: f64,
    l_power_one_minus_n: f64,
    qp: f64,
    authalic: Option<Authalic>,
    inverse_longitude_limit: Option<f64>,
}

impl ClassicProjection for Hourglass {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let beta = match &self.authalic {
            Some(authalic) => {
                let (sin_phi, cos_phi) = lp.phi.sin_cos();
                authalic
                    .latitude
                    .authalic(lp.phi, sin_phi, cos_phi, &authalic.shape)
            }
            None => lp.phi,
        };
        let sign = if lp.phi >= 0.0 { 1.0 } else { -1.0 };
        let n = self.n;
        let n_plus_one = self.n_plus_one;
        let q = self.qp * beta.sin().abs();
        Ok(Coord::new(
            lp.lambda / self.square_root_of_s / PI
                * (FRAC_PI_2 * n_plus_one / n * self.l.powf(n - 1.0) * q).powf(1.0 / n_plus_one),
            sign * self.square_root_of_s
                * (FRAC_PI_2 * n_plus_one / n * self.l.powf((1.0 - n) / n) * q)
                    .powf(n / n_plus_one),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        if xy.y.abs() <= 1e-8 {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: 0.0,
            });
        }
        let n = self.n;
        let n_plus_one = self.n_plus_one;
        let sign = if xy.y >= 0.0 { 1.0 } else { -1.0 };
        let t = (xy.y.abs() / self.square_root_of_s).powf(n_plus_one / n);
        let sin_beta = t * n / n_plus_one / PI * 2.0 / self.qp * self.l_power_n_minus_one_over_n;
        if sin_beta > 1.0 {
            return Err(outside_domain());
        }
        let u = n / n_plus_one / PI * 2.0 / self.qp * self.l_power_one_minus_n / sin_beta;
        let lambda = xy.x * PI * self.square_root_of_s * u.powf(1.0 / n_plus_one);
        let beta = sin_beta.asin();
        let phi = match &self.authalic {
            Some(authalic) => authalic.latitude.geographic(beta, &authalic.shape),
            None => beta,
        };
        if self
            .inverse_longitude_limit
            .is_some_and(|limit| lambda.abs() > limit)
        {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda,
            phi: phi * sign,
        })
    }
}

pub(super) fn hourglass(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let outinvalid = if parameters.has("outinvalid") {
        parameters.integer("outinvalid")?
    } else {
        1
    };
    let s = if parameters.has("s") {
        parameters.number("s")?
    } else {
        1.0
    };
    if s <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for ratio s should be > 0".to_string(),
        ));
    }
    let n = if parameters.has("n") {
        parameters.number("n")?
    } else {
        1.0
    };
    if n <= 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for n: it should be > 0".to_string(),
        ));
    }
    let n_plus_one = n + 1.0;
    let shape = setup.ellipsoid;
    let authalic = (shape.e != 0.0).then(|| Authalic {
        shape,
        latitude: AuthalicLatitude::new(&shape, authalic_q(1.0, &shape)),
    });
    let (l, qp) = match &authalic {
        Some(authalic) => (
            (FRAC_PI_2 * n_plus_one / n * (1.0 + shape.one_es / shape.e * shape.e.atanh())).sqrt(),
            authalic.latitude.qp,
        ),
        None => ((PI * n_plus_one / n).sqrt(), 2.0),
    };
    Ok(setup.projection(Hourglass {
        n,
        n_plus_one,
        square_root_of_s: s.sqrt(),
        l,
        l_power_n_minus_one_over_n: l.powf((n - 1.0) / n),
        l_power_one_minus_n: l.powf(1.0 - n),
        qp,
        authalic,
        inverse_longitude_limit: (outinvalid != 0)
            .then_some((2.0 * f64::from(outinvalid) - 1.0) * PI + 1e-7),
    }))
}
