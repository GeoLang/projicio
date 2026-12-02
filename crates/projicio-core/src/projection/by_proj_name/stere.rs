// adapted from PROJ src/projections/stere.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::stere::Stereographic;

const UPS_SCALE_FACTOR: f64 = 0.994;
const UPS_FALSE_EASTING: f64 = 2_000_000.0;
const UPS_FALSE_NORTHING: f64 = 2_000_000.0;

pub(super) fn ups(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let phi0 = if setup.parameters.flag("south")? {
        -FRAC_PI_2
    } else {
        FRAC_PI_2
    };
    if setup.ellipsoid.es == 0.0 {
        return Err(SetupError::Refused(
            "Invalid value for es: only ellipsoidal formulation supported".to_string(),
        ));
    }
    // stere.cpp's ups fixes the origin, the scale factor and true scale at the pole, whatever the step gives
    let projection = Stereographic::new(&setup.ellipsoid, phi0, FRAC_PI_2, UPS_SCALE_FACTOR);
    Ok(ProjNamedProjection {
        lam0: 0.0,
        x0: UPS_FALSE_EASTING,
        y0: UPS_FALSE_NORTHING,
        ..setup.projection(projection)
    })
}
