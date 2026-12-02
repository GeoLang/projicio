// adapted from PROJ src/projections/goode.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::gn_sinu::SphericalSinusoidal;
use super::moll::Mollweide;
use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const MOLLWEIDE_Y_CORRECTION: f64 = 0.0528;
const SINUSOIDAL_LATITUDE_LIMIT: f64 = 0.7109307819790236;

struct GoodeHomolosine {
    sinusoidal: SphericalSinusoidal,
    mollweide: Mollweide,
}

impl ClassicProjection for GoodeHomolosine {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        if lp.phi.abs() <= SINUSOIDAL_LATITUDE_LIMIT {
            return self.sinusoidal.forward(lp);
        }
        let xy = self.mollweide.forward(lp)?;
        let correction = if lp.phi >= 0.0 {
            MOLLWEIDE_Y_CORRECTION
        } else {
            -MOLLWEIDE_Y_CORRECTION
        };
        Ok(Coord::new(xy.x, xy.y - correction))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        if xy.y.abs() <= SINUSOIDAL_LATITUDE_LIMIT {
            return self.sinusoidal.inverse(xy);
        }
        let correction = if xy.y >= 0.0 {
            MOLLWEIDE_Y_CORRECTION
        } else {
            -MOLLWEIDE_Y_CORRECTION
        };
        self.mollweide.inverse(Coord::new(xy.x, xy.y + correction))
    }
}

pub(super) fn goode(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // goode.cpp sets es to zero on itself and on its sinu, so both zones are spherical
    Ok(setup.projection(GoodeHomolosine {
        sinusoidal: SphericalSinusoidal::new(0.0, 1.0),
        mollweide: Mollweide::with_parallel(FRAC_PI_2),
    }))
}
