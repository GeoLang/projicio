// adapted from PROJ src/conversions/topocentric.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{
    NotExecutable, PipelineStep, degrees_in_radians, number, refused, refused_with, step_ellipsoid,
};
use crate::ProjErrorCode;
use crate::datum_transformation::GeocentricConversion;
use crate::{GeocentricCoord, GeodeticCoord};

pub(super) struct Topocentric {
    origin: [f64; 3],
    sin_latitude: f64,
    cos_latitude: f64,
    sin_longitude: f64,
    cos_longitude: f64,
}

impl Topocentric {
    fn new(origin: [f64; 3], longitude: f64, latitude: f64) -> Self {
        let (sin_longitude, cos_longitude) = longitude.sin_cos();
        let (sin_latitude, cos_latitude) = latitude.sin_cos();
        Self {
            origin,
            sin_latitude,
            cos_latitude,
            sin_longitude,
            cos_longitude,
        }
    }

    pub(super) fn forward(&self, [x, y, z, time]: [f64; 4]) -> [f64; 4] {
        // topocentric.cpp topocentric_fwd, from geocentric to east, north and up
        let dx = x - self.origin[0];
        let dy = y - self.origin[1];
        let dz = z - self.origin[2];
        [
            -dx * self.sin_longitude + dy * self.cos_longitude,
            -dx * self.sin_latitude * self.cos_longitude
                - dy * self.sin_latitude * self.sin_longitude
                + dz * self.cos_latitude,
            dx * self.cos_latitude * self.cos_longitude
                + dy * self.cos_latitude * self.sin_longitude
                + dz * self.sin_latitude,
            time,
        ]
    }

    pub(super) fn inverse(&self, [east, north, up, time]: [f64; 4]) -> [f64; 4] {
        // topocentric.cpp topocentric_inv
        [
            self.origin[0]
                - east * self.sin_longitude
                - north * self.sin_latitude * self.cos_longitude
                + up * self.cos_latitude * self.cos_longitude,
            self.origin[1] + east * self.cos_longitude
                - north * self.sin_latitude * self.sin_longitude
                + up * self.cos_latitude * self.sin_longitude,
            self.origin[2] + north * self.cos_latitude + up * self.sin_latitude,
            time,
        ]
    }
}

pub(super) fn topocentric(step: &PipelineStep) -> Result<Topocentric, NotExecutable> {
    // topocentric.cpp takes the origin as X_0, Y_0 and Z_0, or as lon_0, lat_0 and h_0, never both
    let geocentric_origin = step.has("X_0");
    if !geocentric_origin && !step.has("lon_0") {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "missing X_0 or lon_0",
        ));
    }
    let has_any = |keys: [&str; 3]| keys.iter().any(|key| step.has(key));
    if has_any(["X_0", "Y_0", "Z_0"]) && has_any(["lon_0", "lat_0", "h_0"]) {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMutuallyExclusiveArgs,
            "(X_0,Y_0,Z_0) and (lon_0,lat_0,h_0) are mutually exclusive",
        ));
    }
    if geocentric_origin && (!step.has("Y_0") || !step.has("Z_0")) {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "missing Y_0 and/or Z_0",
        ));
    }
    if step.has("lon_0") && !step.has("lat_0") {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "missing lat_0",
        ));
    }
    // topocentric.cpp converts the origin with a cart step on the step's ellipsoid
    let cart = GeocentricConversion::new(&step_ellipsoid(step)?)
        .map_err(|error| refused(step, &error.to_string()))?;
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    if geocentric_origin {
        let origin = [value("X_0")?, value("Y_0")?, value("Z_0")?];
        let geodetic = cart.inverse(GeocentricCoord {
            x: origin[0],
            y: origin[1],
            z: origin[2],
        });
        return Ok(Topocentric::new(
            origin,
            geodetic.longitude,
            geodetic.latitude,
        ));
    }
    let longitude = degrees_in_radians(step, "lon_0")?.unwrap_or(0.0);
    let latitude = degrees_in_radians(step, "lat_0")?.unwrap_or(0.0);
    let geocentric = cart
        .forward(GeodeticCoord {
            longitude,
            latitude,
            height: value("h_0")?,
        })
        .map_err(|error| refused(step, &error.to_string()))?;
    Ok(Topocentric::new(
        [geocentric.x, geocentric.y, geocentric.z],
        longitude,
        latitude,
    ))
}
