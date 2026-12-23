use projicio_core::iso19111::Crs;
use projicio_core::{Coord3d, Transform};

use crate::{Error, Point, inverse};

const LONGEST_LINE_WITHOUT_A_MIDPOINT_METRES: f64 = 5000.0;
// Transform::jacobian differences two converted points, which is good to about 1e-10
const LARGEST_CONFORMAL_DIFFERENCE: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineFactors {
    pub grid_scale: f64,
    pub elevation: f64,
    pub convergence_radians: f64,
}

impl LineFactors {
    pub fn combined(&self) -> f64 {
        self.grid_scale * self.elevation
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heights {
    pub above_geoid_metres: f64,
    pub geoid_metres: f64,
}

pub fn elevation_factor(earth_radius: f64, height_above_geoid: f64, geoid_height: f64) -> f64 {
    earth_radius / (earth_radius + height_above_geoid + geoid_height)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridPointFactors {
    pub grid_scale: f64,
    pub convergence_radians: f64,
    pub gaussian_mean_radius_metres: f64,
}

const SCALE_GRADIENT_STEP_METRES: f64 = 1000.0;

pub struct ProjectedGrid {
    to_geographic: Transform,
    metres_per_grid_unit: f64,
    radians_per_geographic_unit: f64,
    semi_major_metres: f64,
    eccentricity_squared: f64,
}

impl ProjectedGrid {
    pub fn new(to_geographic: Transform) -> Result<Self, Error> {
        let (Crs::Projected(projected), Crs::Geographic(geographic)) =
            (to_geographic.source_crs(), to_geographic.target_crs())
        else {
            return Err(Error::NotProjected(
                to_geographic.source_crs().name().to_string(),
            ));
        };
        let ellipsoid = geographic.datum.ellipsoid();
        let semi_major_metres = ellipsoid.semi_major_axis.si_value();
        let semi_minor_metres = ellipsoid.compute_semi_minor_axis().si_value();
        Ok(Self {
            metres_per_grid_unit: projected.coordinate_system.axes[0].unit.conversion_to_si,
            radians_per_geographic_unit: geographic.coordinate_system.axes[0].unit.conversion_to_si,
            semi_major_metres,
            eccentricity_squared: 1.0 - (semi_minor_metres / semi_major_metres).powi(2),
            to_geographic,
        })
    }

    pub fn crs_name(&self) -> &str {
        self.to_geographic.source_crs().name()
    }

    pub fn metres_per_grid_unit(&self) -> f64 {
        self.metres_per_grid_unit
    }

    pub fn factors_at(&self, point: Point) -> Result<GridPointFactors, Error> {
        let conversion = |error: projicio_core::Error| Error::Conversion(error.to_string());
        let grid_point = Coord3d::new(point.easting, point.northing, 0.0);
        let latitude = self
            .to_geographic
            .convert(grid_point)
            .map_err(conversion)?
            .y
            * self.radians_per_geographic_unit;
        let degrees_per_grid_unit = self
            .to_geographic
            .jacobian(grid_point)
            .map_err(conversion)?;

        let curvature = 1.0 - self.eccentricity_squared * latitude.sin().powi(2);
        let prime_vertical_radius = self.semi_major_metres / curvature.sqrt();
        let meridian_radius = prime_vertical_radius * (1.0 - self.eccentricity_squared) / curvature;
        let east_metres = |longitude_per_grid_unit: f64| {
            longitude_per_grid_unit
                * self.radians_per_geographic_unit
                * prime_vertical_radius
                * latitude.cos()
                / self.metres_per_grid_unit
        };
        let north_metres = |latitude_per_grid_unit: f64| {
            latitude_per_grid_unit * self.radians_per_geographic_unit * meridian_radius
                / self.metres_per_grid_unit
        };
        let east_per_easting = east_metres(degrees_per_grid_unit.x_per_x);
        let east_per_northing = east_metres(degrees_per_grid_unit.x_per_y);
        let north_per_easting = north_metres(degrees_per_grid_unit.y_per_x);
        let north_per_northing = north_metres(degrees_per_grid_unit.y_per_y);

        // the Cauchy-Riemann equations are true at every point of conformal projections only
        let difference = (east_per_easting - north_per_northing)
            .abs()
            .max((east_per_northing + north_per_easting).abs());
        let along_easting = 1.0 / east_per_easting.hypot(north_per_easting);
        let along_northing = 1.0 / east_per_northing.hypot(north_per_northing);
        if difference > LARGEST_CONFORMAL_DIFFERENCE {
            return Err(Error::NotConformal {
                crs: self.to_geographic.source_crs().name().to_string(),
                easting: point.easting,
                northing: point.northing,
                along_easting,
                along_northing,
            });
        }
        Ok(GridPointFactors {
            grid_scale: along_northing,
            convergence_radians: east_per_northing.atan2(north_per_northing),
            gaussian_mean_radius_metres: (prime_vertical_radius * meridian_radius).sqrt(),
        })
    }

    pub fn line_factors(
        &self,
        from: Point,
        to: Point,
        heights: Heights,
    ) -> Result<LineFactors, Error> {
        let (start, end) = (self.factors_at(from)?, self.factors_at(to)?);
        let mean = |of: fn(&GridPointFactors) -> f64| (of(&start) + of(&end)) / 2.0;
        let mean_scale = mean(|factors| factors.grid_scale);
        let length_metres = (to.easting - from.easting).hypot(to.northing - from.northing)
            * self.metres_per_grid_unit;
        let grid_scale = if length_metres > LONGEST_LINE_WITHOUT_A_MIDPOINT_METRES {
            let middle = self.factors_at(Point {
                easting: (from.easting + to.easting) / 2.0,
                northing: (from.northing + to.northing) / 2.0,
            })?;
            // Simpson's rule
            (mean_scale + 2.0 * middle.grid_scale) / 3.0
        } else {
            mean_scale
        };
        Ok(LineFactors {
            grid_scale,
            elevation: elevation_factor(
                mean(|factors| factors.gaussian_mean_radius_metres),
                heights.above_geoid_metres,
                heights.geoid_metres,
            ),
            convergence_radians: mean(|factors| factors.convergence_radians),
        })
    }

    pub fn arc_to_chord_radians(&self, from: Point, to: Point) -> Result<f64, Error> {
        // NOAA Manual NOS NGS 5 has t = geodetic azimuth - convergence + (t - T), and this is t - T
        let (direction, length) = inverse(from, to)?;
        let (east, north) = direction.azimuth_radians().sin_cos();
        let step = SCALE_GRADIENT_STEP_METRES / self.metres_per_grid_unit;
        let relative_scale_change_to_the_right = |along: f64| {
            let scale_at = |right: f64| {
                let point = Point {
                    easting: from.easting + along * east + right * north,
                    northing: from.northing + along * north - right * east,
                };
                Ok::<f64, Error>(self.factors_at(point)?.grid_scale)
            };
            let (right, left) = (scale_at(step)?, scale_at(-step)?);
            Ok::<f64, Error>((right - left) / (step * (right + left)))
        };
        let at_start = relative_scale_change_to_the_right(0.0)?;
        let at_middle = relative_scale_change_to_the_right(length / 2.0)?;
        // geodesics curve towards the lower scale, and Simpson's rule averages that curve weighted by the distance left
        Ok(-length * (at_start + 2.0 * at_middle) / 6.0)
    }
}
