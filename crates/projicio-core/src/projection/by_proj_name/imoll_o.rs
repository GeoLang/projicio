// adapted from PROJ src/projections/imoll_o.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::SQRT_2;

use super::igh::{DEGREE, ZONE_EDGE_SLACK, Zone, within_zone_edges};
use super::imoll::{ZoneJoin, joined_zones, seam_x};
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

// imoll_o_s_inverse's western and eastern longitudes in degrees of zones 1 to 6
const ZONE_LONGITUDES: [(f64, f64); 6] = [
    (-180.0, -90.0),
    (-90.0, 60.0),
    (60.0, 180.0),
    (-180.0, -60.0),
    (-60.0, 90.0),
    (90.0, 180.0),
];

fn zone_number(lp: LambdaPhi) -> usize {
    let (first_zone, west_edge, east_edge) = if lp.phi >= 0.0 {
        (1, -90.0, 60.0)
    } else {
        (4, -60.0, 90.0)
    };
    if lp.lambda <= west_edge * DEGREE {
        first_zone
    } else if lp.lambda >= east_edge * DEGREE {
        first_zone + 2
    } else {
        first_zone + 1
    }
}

fn zones_forward(zones: &[Zone; 6], lp: LambdaPhi) -> Result<Coord, Error> {
    zones[zone_number(lp) - 1].forward(lp)
}

// imoll_o.cpp joins zone 2 to zone 1, zone 3 to the shifted zone 2, then each southern zone to the northern zone above it
const JOINS: [ZoneJoin; 5] = [
    ZoneJoin {
        zone: 2,
        neighbour: 1,
        longitude_degrees: -90.0,
        zone_phi: ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 3,
        neighbour: 2,
        longitude_degrees: 60.0,
        zone_phi: ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 4,
        neighbour: 1,
        longitude_degrees: -180.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 5,
        neighbour: 2,
        longitude_degrees: -60.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 6,
        neighbour: 3,
        longitude_degrees: 90.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
];

struct InterruptedMollweideOceanic {
    // zones 1 to 6 of the map in imoll_o.cpp
    zones: [Zone; 6],
    // imoll_o.cpp boundary12, boundary23, boundary45 and boundary56, the x of the seams between zones
    seam_1_2: f64,
    seam_2_3: f64,
    seam_4_5: f64,
    seam_5_6: f64,
}

impl InterruptedMollweideOceanic {
    fn new() -> Result<Self, Error> {
        let zones = [
            Zone::mollweide(-140.0, 0.0),
            Zone::mollweide(-10.0, 0.0),
            Zone::mollweide(130.0, 0.0),
            Zone::mollweide(-110.0, 0.0),
            Zone::mollweide(20.0, 0.0),
            Zone::mollweide(150.0, 0.0),
        ];
        let zones = joined_zones(zones, &JOINS)?;
        let forward = |lp: LambdaPhi| zones_forward(&zones, lp);
        let seam_1_2 = seam_x(forward, -90.0, ZONE_EDGE_SLACK)?;
        let seam_2_3 = seam_x(forward, 60.0, ZONE_EDGE_SLACK)?;
        let seam_4_5 = seam_x(forward, -60.0, -ZONE_EDGE_SLACK)?;
        let seam_5_6 = seam_x(forward, 90.0, -ZONE_EDGE_SLACK)?;
        Ok(Self {
            zones,
            seam_1_2,
            seam_2_3,
            seam_4_5,
            seam_5_6,
        })
    }

    fn inverse_zone_number(&self, xy: Coord) -> usize {
        let (first_zone, west_seam, east_seam) = if xy.y >= 0.0 {
            (1, self.seam_1_2, self.seam_2_3)
        } else {
            (4, self.seam_4_5, self.seam_5_6)
        };
        if xy.x <= west_seam {
            first_zone
        } else if xy.x >= east_seam {
            first_zone + 2
        } else {
            first_zone + 1
        }
    }
}

impl ClassicProjection for InterruptedMollweideOceanic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        zones_forward(&self.zones, lp)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // imoll_o.cpp: latitude 90 lies at y = sqrt(2)
        if xy.y > SQRT_2 + ZONE_EDGE_SLACK || xy.y < -SQRT_2 + ZONE_EDGE_SLACK {
            return Err(outside_domain());
        }
        let zone = self.inverse_zone_number(xy);
        let lp = self.zones[zone - 1].inverse(xy)?;
        let (west, east) = ZONE_LONGITUDES[zone - 1];
        let in_hemisphere = if zone <= 3 {
            lp.phi >= -ZONE_EDGE_SLACK
        } else {
            lp.phi <= ZONE_EDGE_SLACK
        };
        if !(within_zone_edges(lp.lambda, west, east) && in_hemisphere) {
            return Err(outside_domain());
        }
        Ok(lp)
    }
}

pub(super) fn imoll_o(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // imoll_o.cpp sets es to zero, and its zones are spheres whatever the ellipsoid
    let projection = InterruptedMollweideOceanic::new()
        .map_err(|error| SetupError::Unported(error.to_string()))?;
    Ok(setup.projection(projection))
}
