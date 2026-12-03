// adapted from PROJ src/projections/polyhedral.cpp, derived from A5, copyright (c) A5 contributors, licensed under the Apache License, Version 2.0, see LICENSES/Apache-2.0.txt

mod conway;
mod nets;
mod polyhedra;
mod snyder;
mod state;
mod unfold;

use std::f64::consts::PI;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use nets::{
    A5_NET_PARENTS, CRESCENT_NET_PARENTS, DSEA_NET_PARENTS, FLOWER_NET_PARENTS, ISEA_NET_PARENTS,
    TRIANGLE_NET_PARENTS, TSEA_NET_PARENTS,
};
use polyhedra::{COS_36_DEGREES, DODECAHEDRON, ICOSAHEDRON, TETRAHEDRON};
use state::{
    DefaultOrigin, PolyhedralDefaults, PolyhedralSnyderEqualArea, ProjectedFaces, Unfolding,
};

fn polyhedral_setup<const FACE_VERTICES: usize>(
    setup: &ProjectionSetup,
    unfolding: &Unfolding<FACE_VERTICES>,
    defaults: &PolyhedralDefaults,
) -> Result<ProjNamedProjection, SetupError> {
    let projection = PolyhedralSnyderEqualArea::new(setup, unfolding, defaults)?;
    // state.h apply_polyhedral_params sets P->lam0 to zero, +lon_0 moves the projected origin instead
    Ok(ProjNamedProjection {
        lam0: 0.0,
        ..setup.projection(projection)
    })
}

pub(super) fn tsea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // the tetrahedron is its own dual
    let faces = if setup.parameters.flag("dual")? {
        ProjectedFaces::DualPolyhedron
    } else {
        ProjectedFaces::Polyhedron
    };
    let parents = match setup.parameters.value("net") {
        None | Some("tsea") => TSEA_NET_PARENTS,
        Some("triangle") => TRIANGLE_NET_PARENTS,
        Some(_) => {
            return Err(SetupError::Refused(
                "invalid +net (expected tsea or triangle)".to_string(),
            ));
        }
    };
    let defaults = PolyhedralDefaults {
        orient_authalic_latitude_degrees: 90.0,
        orient_longitude_degrees: 0.0,
        azimuth_degrees: 0.0,
        default_origin: DefaultOrigin::FaceCentroid,
    };
    let unfolding = Unfolding {
        polyhedron: TETRAHEDRON,
        parents,
        faces,
    };
    polyhedral_setup(setup, &unfolding, &defaults)
}

pub(super) fn dsea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    if setup.parameters.flag("dual")? {
        return icosahedron_family(setup, ProjectedFaces::DualPolyhedron);
    }
    dodecahedron_family(setup, ProjectedFaces::Polyhedron)
}

pub(super) fn isea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    if setup.parameters.flag("dual")? {
        return dodecahedron_family(setup, ProjectedFaces::DualPolyhedron);
    }
    icosahedron_family(setup, ProjectedFaces::Polyhedron)
}

pub(super) fn ivea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    icosahedron_family(setup, ProjectedFaces::DualPolyhedron)
}

// polyhedral.cpp dodecahedron_family_setup
fn dodecahedron_family(
    setup: &ProjectionSetup,
    faces: ProjectedFaces,
) -> Result<ProjNamedProjection, SetupError> {
    // polyhedral.cpp turns the a5 net by A5's LONGITUDE_OFFSET of -93 degrees
    let (parents, orient_longitude_degrees) = match setup.parameters.value("net") {
        None | Some("dsea") => (DSEA_NET_PARENTS, -36.0),
        Some("a5") => (A5_NET_PARENTS, -36.0 - 93.0),
        Some("crescent") => (CRESCENT_NET_PARENTS, -36.0),
        Some("flower") => (FLOWER_NET_PARENTS, -36.0),
        Some(_) => {
            return Err(SetupError::Refused(
                "invalid +net (expected dsea, a5, crescent, or flower)".to_string(),
            ));
        }
    };
    let defaults = PolyhedralDefaults {
        orient_authalic_latitude_degrees: ((1.0 + 2.0 * COS_36_DEGREES) / 2.0).atan() * 180.0 / PI,
        orient_longitude_degrees,
        azimuth_degrees: 240.0,
        default_origin: DefaultOrigin::FaceCentroid,
    };
    let unfolding = Unfolding {
        polyhedron: DODECAHEDRON,
        parents,
        faces,
    };
    polyhedral_setup(setup, &unfolding, &defaults)
}

// polyhedral.cpp icosahedron_family_setup
fn icosahedron_family(
    setup: &ProjectionSetup,
    faces: ProjectedFaces,
) -> Result<ProjNamedProjection, SetupError> {
    // polyhedral.cpp gives Snyder's orientation a longitude of 11.20 degrees on an ellipsoid
    let snyder_longitude_degrees = if setup.ellipsoid.es == 0.0 {
        11.25
    } else {
        11.20
    };
    let (orient_authalic_latitude_degrees, orient_longitude_degrees) =
        match setup.parameters.value("orient") {
            None | Some("isea") => (58.282525588539, snyder_longitude_degrees),
            Some("pole") => (90.0, 0.0),
            Some(_) => {
                return Err(SetupError::Refused(
                    "invalid +orient (expected isea or pole)".to_string(),
                ));
            }
        };
    let defaults = PolyhedralDefaults {
        orient_authalic_latitude_degrees,
        orient_longitude_degrees,
        azimuth_degrees: 0.0,
        default_origin: DefaultOrigin::FaceBoundingBoxCentre,
    };
    let unfolding = Unfolding {
        polyhedron: ICOSAHEDRON,
        parents: ISEA_NET_PARENTS,
        faces,
    };
    polyhedral_setup(setup, &unfolding, &defaults)
}
