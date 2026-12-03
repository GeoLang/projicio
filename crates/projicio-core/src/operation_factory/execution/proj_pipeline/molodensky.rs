// adapted from PROJ src/transformations/molodensky.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{NotExecutable, PipelineStep, number, refused_with, step_ellipsoid};
use crate::projection::epsg_method::math::outside_domain;
use crate::{Error, ProjErrorCode};

fn prime_vertical_radius(a: f64, es: f64, phi: f64) -> f64 {
    // molodensky.cpp RN
    if es == 0.0 {
        return a;
    }
    let sin_phi = phi.sin();
    a / (1.0 - es * sin_phi * sin_phi).sqrt()
}

fn meridian_radius(a: f64, es: f64, phi: f64) -> f64 {
    // molodensky.cpp RM, equations 13a, 13b and 13 of Krakiwsky and Thomson's Geodetic Position Computations
    if es == 0.0 {
        return a;
    }
    if phi == 0.0 {
        return a * (1.0 - es);
    }
    if phi.abs() == FRAC_PI_2 {
        return a / (1.0 - es).sqrt();
    }
    let sin_phi = phi.sin();
    (a * (1.0 - es)) / (1.0 - es * sin_phi * sin_phi).powf(1.5)
}

#[derive(Clone, Copy)]
enum Formulas {
    Standard,
    // molodensky.cpp's +abridged
    Abridged,
}

struct Shift {
    longitude: f64,
    latitude: f64,
    height: f64,
}

pub(super) struct Molodensky {
    a: f64,
    f: f64,
    es: f64,
    dx: f64,
    dy: f64,
    dz: f64,
    da: f64,
    df: f64,
    formulas: Formulas,
}

impl Molodensky {
    fn standard_shift(&self, longitude: f64, latitude: f64, height: f64) -> Option<Shift> {
        // molodensky.cpp calc_standard_params, which fails a point where a denominator is zero
        let Self {
            a,
            f,
            es,
            dx,
            dy,
            dz,
            da,
            df,
            ..
        } = *self;
        let (sin_lambda, cos_lambda) = longitude.sin_cos();
        let (sin_phi, cos_phi) = latitude.sin_cos();
        let rho = meridian_radius(a, es, latitude);
        let nu = prime_vertical_radius(a, es, latitude);
        let latitude_numerator = (-dx * sin_phi * cos_lambda) - (dy * sin_phi * sin_lambda)
            + (dz * cos_phi)
            + ((nu * es * sin_phi * cos_phi * da) / a)
            + (sin_phi * cos_phi * (rho / (1.0 - f) + nu * (1.0 - f)) * df);
        let latitude_denominator = rho + height;
        if latitude_denominator == 0.0 {
            return None;
        }
        let longitude_denominator = (nu + height) * cos_phi;
        if longitude_denominator == 0.0 {
            return None;
        }
        Some(Shift {
            longitude: (-dx * sin_lambda + dy * cos_lambda) / longitude_denominator,
            latitude: latitude_numerator / latitude_denominator,
            height: dx * cos_phi * cos_lambda + dy * cos_phi * sin_lambda + dz * sin_phi
                - (a / nu) * da
                + nu * (1.0 - f) * sin_phi * sin_phi * df,
        })
    }

    fn abridged_shift(&self, longitude: f64, latitude: f64) -> Option<Shift> {
        // molodensky.cpp calc_abridged_params
        let Self {
            a,
            f,
            es,
            dx,
            dy,
            dz,
            da,
            df,
            ..
        } = *self;
        let (sin_lambda, cos_lambda) = longitude.sin_cos();
        let (sin_phi, cos_phi) = latitude.sin_cos();
        let adffda = a * df + f * da;
        let latitude_shift = (-dx * sin_phi * cos_lambda - dy * sin_phi * sin_lambda
            + dz * cos_phi
            + adffda * (2.0 * latitude).sin())
            / meridian_radius(a, es, latitude);
        let longitude_denominator = prime_vertical_radius(a, es, latitude) * cos_phi;
        if longitude_denominator == 0.0 {
            return None;
        }
        Some(Shift {
            longitude: (-dx * sin_lambda + dy * cos_lambda) / longitude_denominator,
            latitude: latitude_shift,
            height: dx * cos_phi * cos_lambda + dy * cos_phi * sin_lambda + dz * sin_phi - da
                + adffda * sin_phi * sin_phi,
        })
    }

    fn shift(&self, [longitude, latitude, height, _]: [f64; 4]) -> Result<Shift, Error> {
        let shift = match self.formulas {
            Formulas::Standard => self.standard_shift(longitude, latitude, height),
            Formulas::Abridged => self.abridged_shift(longitude, latitude),
        };
        // molodensky.cpp sets PROJ_ERR_COORD_TRANSFM_OUTSIDE_PROJECTION_DOMAIN
        shift.ok_or_else(outside_domain)
    }

    pub(super) fn forward(&self, point: [f64; 4]) -> Result<[f64; 4], Error> {
        // molodensky.cpp computes the shift at the input point and adds it
        let shift = self.shift(point)?;
        let [longitude, latitude, height, time] = point;
        Ok([
            longitude + shift.longitude,
            latitude + shift.latitude,
            height + shift.height,
            time,
        ])
    }

    pub(super) fn inverse(&self, point: [f64; 4]) -> Result<[f64; 4], Error> {
        // molodensky.cpp computes the shift at the shifted point and subtracts it, without iterating
        let shift = self.shift(point)?;
        let [longitude, latitude, height, time] = point;
        Ok([
            longitude - shift.longitude,
            latitude - shift.latitude,
            height - shift.height,
            time,
        ])
    }
}

pub(super) fn molodensky(step: &PipelineStep) -> Result<Molodensky, NotExecutable> {
    // molodensky.cpp refuses a step without each of dx, dy, dz, da and df
    let required = |key: &str| -> Result<f64, NotExecutable> {
        number(step, key)?.ok_or_else(|| {
            refused_with(
                step,
                ProjErrorCode::InvalidOpMissingArg,
                &format!("missing {key}"),
            )
        })
    };
    let ellipsoid = step_ellipsoid(step)?;
    Ok(Molodensky {
        a: ellipsoid.a,
        f: ellipsoid.f,
        es: ellipsoid.e2(),
        dx: required("dx")?,
        dy: required("dy")?,
        dz: required("dz")?,
        da: required("da")?,
        df: required("df")?,
        formulas: if step.has("abridged") {
            Formulas::Abridged
        } else {
            Formulas::Standard
        },
    })
}
