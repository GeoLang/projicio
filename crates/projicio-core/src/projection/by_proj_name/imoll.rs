// adapted from PROJ src/projections/imoll.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::SQRT_2;

use super::igh::{DEGREE, ZONE_EDGE_SLACK, Zone, within_zone_edges};
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

pub(super) struct ZoneJoin {
    // zone numbers from 1, as in imoll.cpp
    pub(super) zone: usize,
    pub(super) neighbour: usize,
    pub(super) longitude_degrees: f64,
    // imoll.cpp computes the zone at this latitude and the neighbour at ZONE_EDGE_SLACK
    pub(super) zone_phi: f64,
}

pub(super) fn joined_zones(mut zones: [Zone; 6], joins: &[ZoneJoin]) -> Result<[Zone; 6], Error> {
    // imoll.cpp compute_zone_offset, applied in order, so a later join can meet an already shifted zone
    for join in joins {
        let lambda = join.longitude_degrees * DEGREE;
        let x = zones[join.zone - 1]
            .forward(LambdaPhi {
                lambda,
                phi: join.zone_phi,
            })?
            .x;
        let neighbour_x = zones[join.neighbour - 1]
            .forward(LambdaPhi {
                lambda,
                phi: ZONE_EDGE_SLACK,
            })?
            .x;
        zones[join.zone - 1].x0 += neighbour_x - x;
    }
    Ok(zones)
}

pub(super) fn seam_x(
    forward: impl Fn(LambdaPhi) -> Result<Coord, Error>,
    longitude_degrees: f64,
    phi: f64,
) -> Result<f64, Error> {
    // imoll.cpp compute_zone_x_boundary
    let lambda = longitude_degrees * DEGREE;
    let west = forward(LambdaPhi {
        lambda: lambda - ZONE_EDGE_SLACK,
        phi,
    })?;
    let east = forward(LambdaPhi {
        lambda: lambda + ZONE_EDGE_SLACK,
        phi,
    })?;
    Ok((west.x + east.x) / 2.0)
}

// imoll_s_inverse's western and eastern longitudes in degrees of zones 1 to 6
const ZONE_LONGITUDES: [(f64, f64); 6] = [
    (-180.0, -40.0),
    (-40.0, 180.0),
    (-180.0, -100.0),
    (-100.0, -20.0),
    (-20.0, 80.0),
    (80.0, 180.0),
];

fn zone_number(lp: LambdaPhi) -> usize {
    if lp.phi >= 0.0 {
        return if lp.lambda <= -40.0 * DEGREE { 1 } else { 2 };
    }
    if lp.lambda <= -100.0 * DEGREE {
        3
    } else if lp.lambda <= -20.0 * DEGREE {
        4
    } else if lp.lambda <= 80.0 * DEGREE {
        5
    } else {
        6
    }
}

fn zones_forward(zones: &[Zone; 6], lp: LambdaPhi) -> Result<Coord, Error> {
    zones[zone_number(lp) - 1].forward(lp)
}

// imoll.cpp joins zones 3 and 2 to zone 1, then 4 to zone 1, and 5 and 6 to the shifted zone 2
const JOINS: [ZoneJoin; 5] = [
    ZoneJoin {
        zone: 3,
        neighbour: 1,
        longitude_degrees: -160.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 2,
        neighbour: 1,
        longitude_degrees: -40.0,
        zone_phi: ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 4,
        neighbour: 1,
        longitude_degrees: -100.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 5,
        neighbour: 2,
        longitude_degrees: -20.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
    ZoneJoin {
        zone: 6,
        neighbour: 2,
        longitude_degrees: 80.0,
        zone_phi: -ZONE_EDGE_SLACK,
    },
];

struct InterruptedMollweide {
    // zones 1 to 6 of the map in imoll.cpp
    zones: [Zone; 6],
    // imoll.cpp boundary12, boundary34, boundary45 and boundary56, the x of the seams between zones
    seam_1_2: f64,
    seam_3_4: f64,
    seam_4_5: f64,
    seam_5_6: f64,
}

impl InterruptedMollweide {
    fn new() -> Result<Self, Error> {
        let zones = [
            Zone::mollweide(-100.0, 0.0),
            Zone::mollweide(30.0, 0.0),
            Zone::mollweide(-160.0, 0.0),
            Zone::mollweide(-60.0, 0.0),
            Zone::mollweide(20.0, 0.0),
            Zone::mollweide(140.0, 0.0),
        ];
        let zones = joined_zones(zones, &JOINS)?;
        let forward = |lp: LambdaPhi| zones_forward(&zones, lp);
        let seam_1_2 = seam_x(forward, -40.0, ZONE_EDGE_SLACK)?;
        let seam_3_4 = seam_x(forward, -100.0, -ZONE_EDGE_SLACK)?;
        let seam_4_5 = seam_x(forward, -20.0, -ZONE_EDGE_SLACK)?;
        let seam_5_6 = seam_x(forward, 80.0, -ZONE_EDGE_SLACK)?;
        Ok(Self {
            zones,
            seam_1_2,
            seam_3_4,
            seam_4_5,
            seam_5_6,
        })
    }

    fn inverse_zone_number(&self, xy: Coord) -> usize {
        if xy.y >= 0.0 {
            return if xy.x <= self.seam_1_2 { 1 } else { 2 };
        }
        if xy.x <= self.seam_3_4 {
            3
        } else if xy.x <= self.seam_4_5 {
            4
        } else if xy.x <= self.seam_5_6 {
            5
        } else {
            6
        }
    }
}

impl ClassicProjection for InterruptedMollweide {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        zones_forward(&self.zones, lp)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // imoll.cpp: latitude 90 lies at y = sqrt(2)
        if xy.y > SQRT_2 + ZONE_EDGE_SLACK || xy.y < -SQRT_2 + ZONE_EDGE_SLACK {
            return Err(outside_domain());
        }
        let zone = self.inverse_zone_number(xy);
        let lp = self.zones[zone - 1].inverse(xy)?;
        let (west, east) = ZONE_LONGITUDES[zone - 1];
        let in_hemisphere = if zone <= 2 {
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

pub(super) fn imoll(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // imoll.cpp sets es to zero, and its zones are spheres whatever the ellipsoid
    let projection =
        InterruptedMollweide::new().map_err(|error| SetupError::Unported(error.to_string()))?;
    Ok(setup.projection(projection))
}
