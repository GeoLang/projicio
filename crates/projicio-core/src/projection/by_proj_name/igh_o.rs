// adapted from PROJ src/projections/igh_o.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::SQRT_2;

use super::igh::{
    DEGREE, SINUSOIDAL_MOLLWEIDE_BOUNDARY, ZONE_EDGE_SLACK, Zone, mollweide_zone_offset,
    within_zone_edges,
};
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

// igh_o_s_inverse's western and eastern longitudes in degrees of zones 1 to 12, outside their lobes
const ZONE_LONGITUDES: [(f64, f64); 12] = [
    (-180.0, -90.0),
    (-90.0, 60.0),
    (60.0, 180.0),
    (-180.0, -90.0),
    (-90.0, 60.0),
    (60.0, 180.0),
    (-180.0, -60.0),
    (-60.0, 90.0),
    (90.0, 180.0),
    (-180.0, -60.0),
    (-60.0, 90.0),
    (90.0, 180.0),
];

struct InterruptedGoodeHomolosineOceanic {
    // zones 1 to 12 of the map in igh_o.cpp
    zones: [Zone; 12],
    dy0: f64,
}

impl InterruptedGoodeHomolosineOceanic {
    fn new() -> Result<Self, Error> {
        let dy0 = mollweide_zone_offset()?;
        Ok(Self {
            zones: [
                Zone::mollweide(-140.0, dy0),
                Zone::mollweide(-10.0, dy0),
                Zone::mollweide(130.0, dy0),
                Zone::sinusoidal(-140.0),
                Zone::sinusoidal(-10.0),
                Zone::sinusoidal(130.0),
                Zone::sinusoidal(-110.0),
                Zone::sinusoidal(20.0),
                Zone::sinusoidal(150.0),
                Zone::mollweide(-110.0, -dy0),
                Zone::mollweide(20.0, -dy0),
                Zone::mollweide(150.0, -dy0),
            ],
            dy0,
        })
    }
}

fn zone_in_row(longitude: f64, first_zone: usize, west_edge: f64, east_edge: f64) -> usize {
    if longitude <= west_edge * DEGREE {
        first_zone
    } else if longitude >= east_edge * DEGREE {
        first_zone + 2
    } else {
        first_zone + 1
    }
}

fn zone_number(lambda_or_x: f64, phi_or_y: f64) -> usize {
    // igh_o_s_forward picks the zone from lam and phi, and igh_o_s_inverse from x and y with the same bounds
    if phi_or_y >= SINUSOIDAL_MOLLWEIDE_BOUNDARY {
        zone_in_row(lambda_or_x, 1, -90.0, 60.0)
    } else if phi_or_y >= 0.0 {
        zone_in_row(lambda_or_x, 4, -90.0, 60.0)
    } else if phi_or_y >= -SINUSOIDAL_MOLLWEIDE_BOUNDARY {
        zone_in_row(lambda_or_x, 7, -60.0, 90.0)
    } else {
        zone_in_row(lambda_or_x, 10, -60.0, 90.0)
    }
}

impl ClassicProjection for InterruptedGoodeHomolosineOceanic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        self.zones[zone_number(lp.lambda, lp.phi) - 1].forward(lp)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // igh_o.cpp: latitude 90 lies at y = dy0 + sqrt(2)
        let y90 = self.dy0 + SQRT_2;
        if xy.y > y90 + ZONE_EDGE_SLACK || xy.y < -y90 + ZONE_EDGE_SLACK {
            return Err(outside_domain());
        }
        let zone = zone_number(xy.x, xy.y);
        let lp = self.zones[zone - 1].inverse(xy)?;
        let lobe = |west: f64, east: f64, south: f64, north: f64| {
            within_zone_edges(lp.lambda, west, east) && within_zone_edges(lp.phi, south, north)
        };
        let (west, east) = ZONE_LONGITUDES[zone - 1];
        let projectable = within_zone_edges(lp.lambda, west, east)
            || match zone {
                1 => lobe(160.0, 180.0, 50.0, 90.0),
                3 => lobe(-180.0, -160.0, 50.0, 90.0),
                11 => lobe(90.0, 100.0, -90.0, -40.0),
                _ => false,
            };
        if !projectable {
            return Err(outside_domain());
        }
        Ok(lp)
    }
}

pub(super) fn igh_o(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // igh_o.cpp sets es to zero, and its zones are spheres whatever the ellipsoid
    let projection = InterruptedGoodeHomolosineOceanic::new()
        .map_err(|error| SetupError::Unported(error.to_string()))?;
    Ok(setup.projection(projection))
}
