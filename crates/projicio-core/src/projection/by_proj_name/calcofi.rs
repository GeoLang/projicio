// adapted from PROJ src/projections/calcofi.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{outside_domain, phi2, tsfn};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS10: f64 = 1e-10;
const DEGREES_TO_LINE: f64 = 5.0;
const DEGREES_TO_STATION: f64 = 15.0;
const LINE_TO_RADIANS: f64 = 0.003490658503988659;
const STATION_TO_RADIANS: f64 = 0.0011635528346628863;
// calcofi.cpp's reference point O, at line 80 and station 60, longitude -121.15 and latitude 34.15 degrees
const POINT_O_LINE: f64 = 80.0;
const POINT_O_STATION: f64 = 60.0;
const POINT_O_LAMBDA: f64 = -2.11446638879113;
const POINT_O_PHI: f64 = 0.5960299395560635;
// calcofi.cpp ROTATION_ANGLE, the 30 degrees of the CalCOFI grid
const ROTATION_ANGLE: f64 = FRAC_PI_6;

fn line_and_station(
    lp: LambdaPhi,
    mercator_y: impl Fn(f64) -> f64,
    latitude_of_mercator_y: impl Fn(f64) -> Result<f64, Error>,
) -> Result<Coord, Error> {
    // calcofi_e_forward and calcofi_s_forward, which differ in their Mercator only
    if (lp.phi.abs() - FRAC_PI_2).abs() <= EPS10 {
        return Err(outside_domain());
    }
    let y = mercator_y(lp.phi);
    let point_o_y = mercator_y(POINT_O_PHI);
    let l1 = (y - point_o_y) * ROTATION_ANGLE.tan();
    let l2 = -lp.lambda - l1 + POINT_O_LAMBDA;
    let station_60_y = l2 * ROTATION_ANGLE.cos() * ROTATION_ANGLE.sin() + y;
    let station_60_latitude = latitude_of_mercator_y(station_60_y)?;
    Ok(Coord::new(
        POINT_O_LINE
            - (station_60_latitude - POINT_O_PHI).to_degrees() * DEGREES_TO_LINE
                / ROTATION_ANGLE.cos(),
        POINT_O_STATION
            + (station_60_latitude - lp.phi).to_degrees() * DEGREES_TO_STATION
                / ROTATION_ANGLE.sin(),
    ))
}

fn longitude_and_latitude(xy: Coord, mercator_y: impl Fn(f64) -> f64) -> LambdaPhi {
    // calcofi_e_inverse and calcofi_s_inverse, which differ in their Mercator only
    let station_60_latitude =
        POINT_O_PHI - LINE_TO_RADIANS * (xy.x - POINT_O_LINE) * ROTATION_ANGLE.cos();
    let phi =
        station_60_latitude - STATION_TO_RADIANS * (xy.y - POINT_O_STATION) * ROTATION_ANGLE.sin();
    let point_o_y = mercator_y(POINT_O_PHI);
    let station_60_y = mercator_y(station_60_latitude);
    let y = mercator_y(phi);
    let l1 = (y - point_o_y) * ROTATION_ANGLE.tan();
    let l2 = (station_60_y - y) / (ROTATION_ANGLE.cos() * ROTATION_ANGLE.sin());
    LambdaPhi {
        lambda: POINT_O_LAMBDA - (l1 + l2),
        phi,
    }
}

struct EllipsoidalCalcofi {
    e: f64,
}

impl EllipsoidalCalcofi {
    fn mercator_y(&self, phi: f64) -> f64 {
        -tsfn(phi, phi.sin(), self.e).ln()
    }
}

impl ClassicProjection for EllipsoidalCalcofi {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        line_and_station(lp, |phi| self.mercator_y(phi), |y| phi2((-y).exp(), self.e))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(longitude_and_latitude(xy, |phi| self.mercator_y(phi)))
    }
}

struct SphericalCalcofi;

fn spherical_mercator_y(phi: f64) -> f64 {
    (FRAC_PI_4 + 0.5 * phi).tan().ln()
}

impl ClassicProjection for SphericalCalcofi {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        line_and_station(lp, spherical_mercator_y, |y| {
            Ok(FRAC_PI_2 - 2.0 * (-y).exp().atan())
        })
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(longitude_and_latitude(xy, spherical_mercator_y))
    }
}

pub(super) fn calcofi(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let projection = if setup.ellipsoid.es != 0.0 {
        setup.projection(EllipsoidalCalcofi {
            e: setup.ellipsoid.e,
        })
    } else {
        setup.projection(SphericalCalcofi)
    };
    // calcofi.cpp ignores lon_0, the semi-major axis and the false origin, and sets over, so its line and station numbers pass through unscaled and unwrapped
    Ok(ProjNamedProjection {
        a: 1.0,
        lam0: 0.0,
        x0: 0.0,
        y0: 0.0,
        over: true,
        ..projection
    })
}
