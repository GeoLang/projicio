// adapted from PROJ src/projections/interrupted.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::gn_sinu::sinusoidal;
use super::{ProjNamedProjection, ProjectionParameters, ProjectionSetup, SetupError};
use crate::iso19111::as_double;
use crate::projection::epsg_method::cass::CassiniSoldner;
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::poly::Polyconic;
use crate::projection::epsg_method::tmerc::{TransverseMercator, TransverseMercatorAlgorithm};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct Gore {
    centre_longitude: f64,
    east_longitude: f64,
    centre_x: f64,
    east_x: f64,
}

struct LongitudeRange {
    centre_longitude: f64,
    centre_x: f64,
    west_longitude: f64,
    east_longitude: f64,
}

struct Interrupted {
    base: Box<dyn ClassicProjection + Send + Sync>,
    gores: Vec<Gore>,
}

impl Interrupted {
    fn range_of_x(&self, x: f64) -> LongitudeRange {
        let Some(index) = self.gores.iter().position(|gore| x <= gore.east_x) else {
            // interrupted_inverse keeps zero centres and a zero range for an x east of every gore
            return LongitudeRange {
                centre_longitude: 0.0,
                centre_x: 0.0,
                west_longitude: 0.0,
                east_longitude: 0.0,
            };
        };
        let gore = &self.gores[index];
        LongitudeRange {
            centre_longitude: gore.centre_longitude,
            centre_x: gore.centre_x,
            west_longitude: if index > 0 {
                self.gores[index - 1].east_longitude
            } else {
                -PI
            },
            east_longitude: if index + 1 == self.gores.len() {
                PI
            } else {
                gore.east_longitude
            },
        }
    }
}

impl ClassicProjection for Interrupted {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        // interrupted_forward keeps a zero centre for a longitude east of every gore, which only +over or a NaN gives
        let (centre_longitude, centre_x) = self
            .gores
            .iter()
            .find(|gore| lp.lambda <= gore.east_longitude)
            .map_or((0.0, 0.0), |gore| (gore.centre_longitude, gore.centre_x));
        let xy = self.base.forward(LambdaPhi {
            lambda: lp.lambda - centre_longitude,
            phi: lp.phi,
        })?;
        Ok(Coord::new(xy.x + centre_x, xy.y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let range = self.range_of_x(xy.x);
        let lp = self.base.inverse(Coord::new(xy.x - range.centre_x, xy.y))?;
        let lambda = lp.lambda + range.centre_longitude;
        if lambda > range.east_longitude || lambda < range.west_longitude {
            return Err(outside_domain());
        }
        Ok(LambdaPhi {
            lambda,
            phi: lp.phi,
        })
    }
}

const MAXIMUM_EQUAL_GORES: usize = 360;

fn gore_sizes(parameters: &ProjectionParameters) -> Result<Vec<f64>, SetupError> {
    let sizes = match parameters.value("gores") {
        Some(text) => {
            let mut sizes = Vec::new();
            for gore in text.split(',').filter(|gore| !gore.is_empty()) {
                let size = as_double(gore).map_err(|_| {
                    SetupError::Refused("Invalid value for gores parameter".to_string())
                })?;
                sizes.push(size);
            }
            sizes
        }
        None => vec![3.0],
    };
    if sizes.len() != 1 {
        return Ok(sizes);
    }
    // interrupted.cpp makes a single size into that many gores of size 1, truncating it with static_cast<size_t>
    let count = sizes[0] as usize;
    if count > MAXIMUM_EQUAL_GORES {
        return Err(SetupError::Refused(format!(
            "Invalid value for gores parameter: {count} gores, and {MAXIMUM_EQUAL_GORES} is the most"
        )));
    }
    Ok(vec![1.0; count])
}

pub(super) fn interrupted(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let shape = &setup.ellipsoid;
    // interrupted.cpp builds the base with none of the step's parameters, only its ellipsoid and k0, so tmerc takes proj.ini's tmerc_default_algo
    let base: Box<dyn ClassicProjection + Send + Sync> = match parameters.value("base") {
        Some("cass") => Box::new(CassiniSoldner::new(shape, 0.0)),
        Some("poly") => Box::new(Polyconic::new(shape, 0.0)),
        Some("sinu") => sinusoidal(shape),
        Some("tmerc") => Box::new(TransverseMercator::new(
            shape,
            0.0,
            setup.k0,
            TransverseMercatorAlgorithm::PoderEngsager,
        )),
        _ => {
            return Err(SetupError::Refused(
                "Invalid value for base parameter".to_string(),
            ));
        }
    };
    let sizes = gore_sizes(parameters)?;
    if sizes.is_empty() {
        return Err(SetupError::Refused("Invalid 0 gores".to_string()));
    }
    let total_size: f64 = sizes.iter().sum();
    let longitude_semi_widths: Vec<f64> = sizes.iter().map(|size| size * PI / total_size).collect();
    let mut x_semi_widths = Vec::with_capacity(sizes.len());
    for &longitude_semi_width in &longitude_semi_widths {
        // interrupted.cpp's base shares the step's context, so an error of its fwd here fails the setup
        let xy = base
            .forward(LambdaPhi {
                lambda: longitude_semi_width,
                phi: 0.0,
            })
            .map_err(|error| SetupError::Refused(error.to_string()))?;
        x_semi_widths.push(xy.x);
    }
    let mut west_longitude = -PI;
    let mut west_x = -x_semi_widths.iter().sum::<f64>();
    let mut gores = Vec::with_capacity(sizes.len());
    for (longitude_semi_width, x_semi_width) in longitude_semi_widths.into_iter().zip(x_semi_widths)
    {
        let gore = Gore {
            centre_longitude: west_longitude + longitude_semi_width,
            east_longitude: west_longitude + longitude_semi_width * 2.0,
            centre_x: west_x + x_semi_width,
            east_x: west_x + x_semi_width * 2.0,
        };
        west_longitude = gore.east_longitude;
        west_x = gore.east_x;
        gores.push(gore);
    }
    let last = gores.len() - 1;
    gores[last].east_longitude += 1.0;
    gores[last].east_x += 100.0;
    Ok(setup.projection(Interrupted { base, gores }))
}
