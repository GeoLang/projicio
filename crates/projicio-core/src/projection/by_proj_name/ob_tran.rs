// adapted from PROJ src/projections/ob_tran.cpp and src/projections/latlong.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ForwardAndInverse, ProjNamedProjection, ProjectionSetup, SetupError};
use crate::operation_factory::{RotatedProjection, rotated_projection};
use crate::projection::epsg_method::math::{aasin, aatan2, adjlon};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error, Geographic, Projection};

const TOL: f64 = 1e-10;

struct LongitudeLatitude;

impl ClassicProjection for LongitudeLatitude {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(lp.lambda, lp.phi))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: xy.x,
            phi: xy.y,
        })
    }
}

struct EpsgMethodLink {
    projection: Box<dyn Projection + Send + Sync>,
    a: f64,
}

impl ClassicProjection for EpsgMethodLink {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let xy = self
            .projection
            .forward(Geographic::new(lp.lambda.to_degrees(), lp.phi.to_degrees()))?;
        // rotated_projection leaves +lon_0, +x_0 and +y_0 out of the EPSG method projection, so this is its fwd in units of the semi-major axis
        Ok(Coord::new(xy.x / self.a, xy.y / self.a))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let geographic = self
            .projection
            .inverse(Coord::new(xy.x * self.a, xy.y * self.a))?;
        Ok(LambdaPhi {
            lambda: geographic.lon.to_radians(),
            phi: geographic.lat.to_radians(),
        })
    }
}

enum Rotation {
    // ob_tran.cpp o_forward and o_inverse
    Oblique {
        sin_pole_latitude: f64,
        cos_pole_latitude: f64,
    },
    // ob_tran.cpp t_forward and t_inverse
    Transverse,
}

struct GeneralOblique {
    link: Box<dyn ClassicProjection + Send + Sync>,
    pole_longitude: f64,
    rotation: Rotation,
}

impl ClassicProjection for GeneralOblique {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sin_lambda, cos_lambda) = lp.lambda.sin_cos();
        let (sin_phi, cos_phi) = lp.phi.sin_cos();
        let rotated = match self.rotation {
            // Snyder's Map Projections, A Working Manual, formulas 5-8b and 5-7
            Rotation::Oblique {
                sin_pole_latitude,
                cos_pole_latitude,
            } => LambdaPhi {
                lambda: adjlon(
                    aatan2(
                        cos_phi * sin_lambda,
                        sin_pole_latitude * cos_phi * cos_lambda + cos_pole_latitude * sin_phi,
                    ) + self.pole_longitude,
                ),
                phi: aasin(sin_pole_latitude * sin_phi - cos_pole_latitude * cos_phi * cos_lambda)?,
            },
            Rotation::Transverse => LambdaPhi {
                lambda: adjlon(aatan2(cos_phi * sin_lambda, sin_phi) + self.pole_longitude),
                phi: aasin(-cos_phi * cos_lambda)?,
            },
        };
        self.link.forward(rotated)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let lp = self.link.inverse(xy)?;
        // ob_tran.cpp passes a HUGE_VAL longitude of the rotated projection on unrotated
        if lp.lambda == f64::INFINITY {
            return Ok(lp);
        }
        let (sin_lambda, cos_lambda) = (lp.lambda - self.pole_longitude).sin_cos();
        let (sin_phi, cos_phi) = lp.phi.sin_cos();
        match self.rotation {
            // formulas 5-9 and 5-10b
            Rotation::Oblique {
                sin_pole_latitude,
                cos_pole_latitude,
            } => Ok(LambdaPhi {
                lambda: aatan2(
                    cos_phi * sin_lambda,
                    sin_pole_latitude * cos_phi * cos_lambda - cos_pole_latitude * sin_phi,
                ),
                phi: aasin(sin_pole_latitude * sin_phi + cos_pole_latitude * cos_phi * cos_lambda)?,
            }),
            Rotation::Transverse => Ok(LambdaPhi {
                lambda: aatan2(cos_phi * sin_lambda, -sin_phi),
                phi: aasin(cos_phi * cos_lambda)?,
            }),
        }
    }
}

struct Pole {
    pole_longitude: f64,
    pole_latitude: f64,
}

fn pole_from_centre(setup: &ProjectionSetup) -> Result<Pole, SetupError> {
    // ob_tran.cpp's +o_alpha, +o_lon_c and +o_lat_c
    let parameters = &setup.parameters;
    let centre_longitude = parameters.radians("o_lon_c")?;
    let centre_latitude = parameters.radians("o_lat_c")?;
    let alpha = parameters.radians("o_alpha")?;
    if (centre_latitude.abs() - FRAC_PI_2).abs() <= TOL {
        return Err(SetupError::Refused(
            "Invalid value for lat_c: |lat_c| should be < 90°".to_string(),
        ));
    }
    Ok(Pole {
        pole_longitude: centre_longitude
            + aatan2(-alpha.cos(), -alpha.sin() * centre_latitude.sin()),
        pole_latitude: aasin(centre_latitude.cos() * alpha.sin())
            .map_err(|error| SetupError::Refused(error.to_string()))?,
    })
}

fn pole_from_equator_points(setup: &ProjectionSetup) -> Result<Pole, SetupError> {
    // ob_tran.cpp's +o_lon_1, +o_lat_1, +o_lon_2 and +o_lat_2
    let parameters = &setup.parameters;
    let lam1 = parameters.radians("o_lon_1")?;
    let phi1 = parameters.radians("o_lat_1")?;
    let lam2 = parameters.radians("o_lon_2")?;
    let phi2 = parameters.radians("o_lat_2")?;
    let refusal = if phi1.abs() > FRAC_PI_2 - TOL {
        Some("Invalid value for lat_1: |lat_1| should be < 90°")
    } else if phi2.abs() > FRAC_PI_2 - TOL {
        Some("Invalid value for lat_2: |lat_2| should be < 90°")
    } else if (phi1 - phi2).abs() < TOL {
        Some("Invalid value for lat_1 and lat_2: lat_1 should be different from lat_2")
    } else if phi1.abs() < TOL {
        Some("Invalid value for lat_1: lat_1 should be different from zero")
    } else {
        None
    };
    if let Some(reason) = refusal {
        return Err(SetupError::Refused(reason.to_string()));
    }
    let pole_longitude = (phi1.cos() * phi2.sin() * lam1.cos()
        - phi1.sin() * phi2.cos() * lam2.cos())
    .atan2(phi1.sin() * phi2.cos() * lam2.sin() - phi1.cos() * phi2.sin() * lam1.sin());
    Ok(Pole {
        pole_longitude,
        pole_latitude: (-(pole_longitude - lam1).cos() / phi1.tan()).atan(),
    })
}

pub(super) fn ob_tran(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let rotated = rotated_projection(setup.parameters.parameters)?;
    let parameters = &setup.parameters;
    let Pole {
        pole_longitude,
        pole_latitude,
    } = if parameters.has("o_alpha") {
        pole_from_centre(setup)?
    } else if parameters.has("o_lat_p") {
        Pole {
            pole_longitude: parameters.radians("o_lon_p")?,
            pole_latitude: parameters.radians("o_lat_p")?,
        }
    } else {
        pole_from_equator_points(setup)?
    };
    let rotation = if pole_latitude.abs() > TOL {
        Rotation::Oblique {
            sin_pole_latitude: pole_latitude.sin(),
            cos_pole_latitude: pole_latitude.cos(),
        }
    } else {
        Rotation::Transverse
    };
    let rotates_longitude_latitude = matches!(rotated, RotatedProjection::LongitudeLatitude);
    let link: Box<dyn ClassicProjection + Send + Sync> = match rotated {
        RotatedProjection::LongitudeLatitude => Box::new(LongitudeLatitude),
        RotatedProjection::EpsgMethod(projection) => Box::new(EpsgMethodLink {
            projection,
            a: setup.ellipsoid.a,
        }),
        RotatedProjection::ProjNamed(projection) => match projection.projection {
            ForwardAndInverse::Classic(link) | ForwardAndInverse::Projected(link) => link,
            // ob_tran.cpp calls the rotated projection's fwd and inv, which sch.cpp leaves unset
            ForwardAndInverse::ThreeDimensional(_) => {
                return Err(SetupError::Unported(
                    "ob_tran of a projection with only fwd3d and inv3d is not ported".to_string(),
                ));
            }
        },
    };
    let projection = setup.projection(GeneralOblique {
        link,
        pole_longitude,
        rotation,
    });
    if !rotates_longitude_latitude {
        return Ok(projection);
    }
    // fwd.cpp and inv.cpp neither scale nor offset the PJ_IO_UNITS_WHATEVER output ob_tran.cpp gives over latlong
    Ok(ProjNamedProjection {
        a: 1.0,
        x0: 0.0,
        y0: 0.0,
        ..projection
    })
}
