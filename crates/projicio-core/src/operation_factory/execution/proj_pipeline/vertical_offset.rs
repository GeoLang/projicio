// adapted from PROJ src/transformations/vertoffset.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{
    ARC_SECOND_TO_RADIAN, NotExecutable, PipelineStep, degrees_in_radians, number, step_ellipsoid,
};

pub(super) struct VerticalOffset {
    longitude_origin: f64,
    latitude_origin: f64,
    offset: f64,
    latitude_slope: f64,
    longitude_slope: f64,
    meridian_radius: f64,
    normal_radius: f64,
}

impl VerticalOffset {
    fn at(&self, longitude: f64, latitude: f64) -> f64 {
        // vertoffset.cpp get_forward_offset
        self.offset
            + self.latitude_slope * self.meridian_radius * (latitude - self.latitude_origin)
            + self.longitude_slope * self.normal_radius * longitude * latitude.cos()
    }

    pub(super) fn forward(&self, [longitude, latitude, height, time]: [f64; 4]) -> [f64; 4] {
        // vertoffset.cpp forward_3d adds back the lon_0 fwd.cpp takes off, since it changes only the height
        [
            longitude + self.longitude_origin,
            latitude,
            height + self.at(longitude, latitude),
            time,
        ]
    }

    pub(super) fn inverse(&self, [x, latitude, height, time]: [f64; 4]) -> [f64; 4] {
        // vertoffset.cpp reverse_3d takes off the lon_0 inv.cpp adds back
        let longitude = x - self.longitude_origin;
        [
            longitude,
            latitude,
            height - self.at(longitude, latitude),
            time,
        ]
    }
}

pub(super) fn vertical_offset(step: &PipelineStep) -> Result<VerticalOffset, NotExecutable> {
    // vertoffset.cpp reads the slopes in arc-seconds and takes the radii of curvature at lat_0 on the step's ellipsoid
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let ellipsoid = step_ellipsoid(step)?;
    let es = ellipsoid.e2();
    let latitude_origin = degrees_in_radians(step, "lat_0")?.unwrap_or(0.0);
    let sin_latitude_origin = latitude_origin.sin();
    let one_minus_es_sin_squared = 1.0 - es * (sin_latitude_origin * sin_latitude_origin);
    Ok(VerticalOffset {
        longitude_origin: degrees_in_radians(step, "lon_0")?.unwrap_or(0.0),
        latitude_origin,
        offset: value("dh")?,
        latitude_slope: value("slope_lat")? * ARC_SECOND_TO_RADIAN,
        longitude_slope: value("slope_lon")? * ARC_SECOND_TO_RADIAN,
        meridian_radius: ellipsoid.a * (1.0 - es)
            / (one_minus_es_sin_squared * one_minus_es_sin_squared.sqrt()),
        normal_radius: ellipsoid.a / one_minus_es_sin_squared.sqrt(),
    })
}
