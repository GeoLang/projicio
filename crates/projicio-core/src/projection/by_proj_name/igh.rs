// adapted from PROJ src/projections/igh.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

use super::gn_sinu::SphericalSinusoidal;
use super::moll::Mollweide;
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

pub(super) const DEGREE: f64 = PI / 180.0;
// igh.cpp igh_phi_boundary, 40 degrees 44 minutes 11.8 seconds, where the sinusoidal zones meet the Mollweide ones
pub(super) const SINUSOIDAL_MOLLWEIDE_BOUNDARY: f64 = (40.0 + 44.0 / 60.0 + 11.8 / 3600.0) * DEGREE;
// igh.cpp EPSLN, the slack allowed on zone edges
pub(super) const ZONE_EDGE_SLACK: f64 = 1e-10;

pub(super) struct Zone {
    projection: Box<dyn ClassicProjection + Send + Sync>,
    lam0: f64,
    pub(super) x0: f64,
    y0: f64,
}

impl Zone {
    fn new(
        projection: impl ClassicProjection + Send + Sync + 'static,
        central_meridian_degrees: f64,
        y0: f64,
    ) -> Self {
        // pj_igh_setup_zone and its copies in igh_o.cpp, imoll.cpp and imoll_o.cpp give a zone a false easting equal to its central meridian
        let central_meridian = central_meridian_degrees * DEGREE;
        Self {
            projection: Box::new(projection),
            lam0: central_meridian,
            x0: central_meridian,
            y0,
        }
    }

    pub(super) fn sinusoidal(central_meridian_degrees: f64) -> Self {
        // pj_sinu on a zone whose es is zero
        Self::new(
            SphericalSinusoidal::new(0.0, 1.0),
            central_meridian_degrees,
            0.0,
        )
    }

    pub(super) fn mollweide(central_meridian_degrees: f64, y0: f64) -> Self {
        Self::new(
            Mollweide::with_parallel(FRAC_PI_2),
            central_meridian_degrees,
            y0,
        )
    }

    pub(super) fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let xy = self.projection.forward(LambdaPhi {
            lambda: lp.lambda - self.lam0,
            phi: lp.phi,
        })?;
        Ok(Coord::new(xy.x + self.x0, xy.y + self.y0))
    }

    pub(super) fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let lp = self
            .projection
            .inverse(Coord::new(xy.x - self.x0, xy.y - self.y0))?;
        Ok(LambdaPhi {
            lambda: lp.lambda + self.lam0,
            phi: lp.phi,
        })
    }
}

pub(super) fn within_zone_edges(angle: f64, low_degrees: f64, high_degrees: f64) -> bool {
    angle >= low_degrees * DEGREE - ZONE_EDGE_SLACK
        && angle <= high_degrees * DEGREE + ZONE_EDGE_SLACK
}

pub(super) fn mollweide_zone_offset() -> Result<f64, Error> {
    // igh.cpp moves the Mollweide zones by dy0 so that at the boundary latitude they meet the sinusoidal ones, calling each zone's fwd without its central meridian
    let boundary = LambdaPhi {
        lambda: 0.0,
        phi: SINUSOIDAL_MOLLWEIDE_BOUNDARY,
    };
    let sinusoidal = SphericalSinusoidal::new(0.0, 1.0).forward(boundary)?;
    let mollweide = Mollweide::with_parallel(FRAC_PI_2).forward(boundary)?;
    Ok(sinusoidal.y - mollweide.y)
}

// igh_s_inverse's western and eastern longitudes in degrees of zones 1 to 12, outside their lobes
const ZONE_LONGITUDES: [(f64, f64); 12] = [
    (-180.0, -40.0),
    (-40.0, 180.0),
    (-180.0, -40.0),
    (-40.0, 180.0),
    (-180.0, -100.0),
    (-100.0, -20.0),
    (-20.0, 80.0),
    (80.0, 180.0),
    (-180.0, -100.0),
    (-100.0, -20.0),
    (-20.0, 80.0),
    (80.0, 180.0),
];

struct InterruptedGoodeHomolosine {
    // zones 1 to 12 of the map in igh.cpp
    zones: [Zone; 12],
    dy0: f64,
}

impl InterruptedGoodeHomolosine {
    fn new() -> Result<Self, Error> {
        let dy0 = mollweide_zone_offset()?;
        Ok(Self {
            zones: [
                Zone::mollweide(-100.0, dy0),
                Zone::mollweide(30.0, dy0),
                Zone::sinusoidal(-100.0),
                Zone::sinusoidal(30.0),
                Zone::sinusoidal(-160.0),
                Zone::sinusoidal(-60.0),
                Zone::sinusoidal(20.0),
                Zone::sinusoidal(140.0),
                Zone::mollweide(-160.0, -dy0),
                Zone::mollweide(-60.0, -dy0),
                Zone::mollweide(20.0, -dy0),
                Zone::mollweide(140.0, -dy0),
            ],
            dy0,
        })
    }
}

fn southern_zone(longitude: f64, first_zone: usize) -> usize {
    if longitude <= -100.0 * DEGREE {
        first_zone
    } else if longitude <= -20.0 * DEGREE {
        first_zone + 1
    } else if longitude <= 80.0 * DEGREE {
        first_zone + 2
    } else {
        first_zone + 3
    }
}

fn zone_number(lambda_or_x: f64, phi_or_y: f64) -> usize {
    // igh_s_forward picks the zone from lam and phi, and igh_s_inverse from x and y with the same bounds
    let western = lambda_or_x <= -40.0 * DEGREE;
    if phi_or_y >= SINUSOIDAL_MOLLWEIDE_BOUNDARY {
        if western { 1 } else { 2 }
    } else if phi_or_y >= 0.0 {
        if western { 3 } else { 4 }
    } else if phi_or_y >= -SINUSOIDAL_MOLLWEIDE_BOUNDARY {
        southern_zone(lambda_or_x, 5)
    } else {
        southern_zone(lambda_or_x, 9)
    }
}

impl ClassicProjection for InterruptedGoodeHomolosine {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        self.zones[zone_number(lp.lambda, lp.phi) - 1].forward(lp)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // igh.cpp: latitude 90 lies at y = dy0 + sqrt(2)
        let y90 = self.dy0 + SQRT_2;
        if xy.y > y90 + ZONE_EDGE_SLACK || xy.y < -y90 + ZONE_EDGE_SLACK {
            return Err(outside_domain());
        }
        let zone = zone_number(xy.x, xy.y);
        let lp = self.zones[zone - 1].inverse(xy)?;
        let northern_lobe = |west: f64, east: f64, south: f64| {
            within_zone_edges(lp.lambda, west, east) && within_zone_edges(lp.phi, south, 90.0)
        };
        let (west, east) = ZONE_LONGITUDES[zone - 1];
        let projectable = within_zone_edges(lp.lambda, west, east)
            || match zone {
                1 => northern_lobe(-40.0, -10.0, 60.0),
                2 => northern_lobe(-180.0, -160.0, 50.0) || northern_lobe(-50.0, -40.0, 60.0),
                _ => false,
            };
        if !projectable {
            return Err(outside_domain());
        }
        Ok(lp)
    }
}

pub(super) fn igh(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // igh.cpp sets es to zero, and its zones are spheres whatever the ellipsoid
    let projection = InterruptedGoodeHomolosine::new()
        .map_err(|error| SetupError::Unported(error.to_string()))?;
    Ok(setup.projection(projection))
}
