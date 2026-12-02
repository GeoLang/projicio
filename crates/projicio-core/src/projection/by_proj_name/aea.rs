// adapted from PROJ src/projections/aea.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::aea::AlbersEqualArea;

pub(super) fn leac(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi2 = setup.parameters.radians("lat_1")?;
    let phi1 = if setup.parameters.flag("south")? {
        -FRAC_PI_2
    } else {
        FRAC_PI_2
    };
    let projection = AlbersEqualArea::new(&setup.ellipsoid, setup.phi0, phi1, phi2)
        .map_err(|error| SetupError::Refused(error.to_string()))?;
    Ok(setup.projection(projection))
}
