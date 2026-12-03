// adapted from PROJ src/projections/healpix.cpp and src/projections/polyhedral.cpp (MIT), see LICENSES/PROJ-MIT.txt

use crate::projection::epsg_method::EllipsoidConstants;
use crate::projection::epsg_method::math::{AuthalicLatitude, authalic_q};

// healpix.cpp auth_lat and polyhedral.cpp's apa and qp, the latitude on the sphere the projection maps
pub(super) enum SphereLatitude {
    Geographic,
    Authalic {
        shape: EllipsoidConstants,
        authalic: AuthalicLatitude,
    },
}

impl SphereLatitude {
    pub(super) fn new(shape: &EllipsoidConstants) -> Self {
        if shape.es == 0.0 {
            return SphereLatitude::Geographic;
        }
        let qp = authalic_q(1.0, shape);
        SphereLatitude::Authalic {
            shape: *shape,
            authalic: AuthalicLatitude::new(shape, qp),
        }
    }

    pub(super) fn sphere_latitude(&self, phi: f64) -> f64 {
        match self {
            SphereLatitude::Geographic => phi,
            SphereLatitude::Authalic { shape, authalic } => {
                authalic.authalic(phi, phi.sin(), phi.cos(), shape)
            }
        }
    }

    pub(super) fn geographic_latitude(&self, beta: f64) -> f64 {
        match self {
            SphereLatitude::Geographic => beta,
            SphereLatitude::Authalic { shape, authalic } => authalic.geographic(beta, shape),
        }
    }

    pub(super) fn authalic_radius_over_semi_major_axis(&self) -> f64 {
        match self {
            SphereLatitude::Geographic => 1.0,
            SphereLatitude::Authalic { authalic, .. } => (0.5 * authalic.qp).sqrt(),
        }
    }
}
