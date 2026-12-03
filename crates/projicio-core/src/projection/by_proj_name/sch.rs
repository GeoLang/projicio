// adapted from PROJ src/projections/sch.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{
    ForwardAndInverse, ProjNamedProjection, ProjectionSetup, SetupError, ThreeDimensionalProjection,
};
use crate::datum_transformation::GeocentricConversion;
use crate::{Coord3d, Ellipsoid, Error, GeocentricCoord, GeodeticCoord};

struct SphericalCrossTrackHeight {
    a: f64,
    radius_of_curvature: f64,
    // sch.cpp transMat, row by row
    rotation: [f64; 9],
    offset: [f64; 3],
    ellipsoid: GeocentricConversion,
    // sch.cpp cart_sph, on the sphere of the radius of curvature at the peg point
    sphere: GeocentricConversion,
}

impl ThreeDimensionalProjection for SphericalCrossTrackHeight {
    fn forward(&self, lpz: GeodeticCoord) -> Result<Coord3d, Error> {
        let xyz = self.ellipsoid.cartesian(lpz);
        let [r0, r1, r2, r3, r4, r5, r6, r7, r8] = self.rotation;
        let x = xyz.x - self.offset[0];
        let y = xyz.y - self.offset[1];
        let z = xyz.z - self.offset[2];
        let local = self.sphere.inverse(GeocentricCoord {
            x: r0 * x + r3 * y + r6 * z,
            y: r1 * x + r4 * y + r7 * z,
            z: r2 * x + r5 * y + r8 * z,
        });
        Ok(Coord3d {
            x: local.longitude * (self.radius_of_curvature / self.a),
            y: local.latitude * (self.radius_of_curvature / self.a),
            z: local.height,
        })
    }

    fn inverse(&self, xyz: Coord3d) -> Result<GeodeticCoord, Error> {
        let local = self.sphere.cartesian(GeodeticCoord {
            longitude: xyz.x * (self.a / self.radius_of_curvature),
            latitude: xyz.y * (self.a / self.radius_of_curvature),
            height: xyz.z,
        });
        let [r0, r1, r2, r3, r4, r5, r6, r7, r8] = self.rotation;
        let (x, y, z) = (local.x, local.y, local.z);
        Ok(self.ellipsoid.inverse(GeocentricCoord {
            x: r0 * x + r1 * y + r2 * z + self.offset[0],
            y: r3 * x + r4 * y + r5 * z + self.offset[1],
            z: r6 * x + r7 * y + r8 * z + self.offset[2],
        }))
    }
}

fn required_radians(setup: &ProjectionSetup, key: &str) -> Result<f64, SetupError> {
    if !setup.parameters.has(key) {
        return Err(SetupError::MissingArgument(format!(
            "Missing parameter {key}."
        )));
    }
    setup.parameters.radians(key)
}

pub(super) fn sch(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let peg_latitude = required_radians(setup, "plat_0")?;
    let peg_longitude = required_radians(setup, "plon_0")?;
    let peg_heading = required_radians(setup, "phdg_0")?;
    let average_height = setup.parameters.number("h_0")?;
    let shape = &setup.ellipsoid;
    let unported = |error: Error| SetupError::Unported(error.to_string());
    let ellipsoid =
        GeocentricConversion::new(&Ellipsoid::new(shape.a, shape.f)).map_err(unported)?;

    // sch.cpp pj_sch_setup
    let (sin_latitude, cos_latitude) = peg_latitude.sin_cos();
    let (sin_longitude, cos_longitude) = peg_longitude.sin_cos();
    let (sin_heading, cos_heading) = peg_heading.sin_cos();
    let curvature_denominator = (1.0 - shape.es * sin_latitude * sin_latitude).sqrt();
    let east_radius = shape.a / curvature_denominator;
    let north_radius = shape.a * (1.0 - shape.es) / curvature_denominator.powf(3.0);
    let radius_of_curvature = average_height
        + (east_radius * north_radius)
            / (east_radius * cos_heading * cos_heading + north_radius * sin_heading * sin_heading);
    let sphere =
        GeocentricConversion::new(&Ellipsoid::new(radius_of_curvature, 0.0)).map_err(unported)?;
    let rotation = [
        cos_latitude * cos_longitude,
        -sin_heading * sin_longitude - sin_latitude * cos_longitude * cos_heading,
        sin_longitude * cos_heading - sin_latitude * cos_longitude * sin_heading,
        cos_latitude * sin_longitude,
        cos_longitude * sin_heading - sin_latitude * sin_longitude * cos_heading,
        -cos_longitude * cos_heading - sin_latitude * sin_longitude * sin_heading,
        sin_latitude,
        cos_latitude * cos_heading,
        cos_latitude * sin_heading,
    ];
    let peg = ellipsoid.cartesian(GeodeticCoord {
        longitude: peg_longitude,
        latitude: peg_latitude,
        height: average_height,
    });
    let offset = [
        peg.x - radius_of_curvature * cos_latitude * cos_longitude,
        peg.y - radius_of_curvature * cos_latitude * sin_longitude,
        peg.z - radius_of_curvature * sin_latitude,
    ];
    let sch = SphericalCrossTrackHeight {
        a: shape.a,
        radius_of_curvature,
        rotation,
        offset,
        ellipsoid,
        sphere,
    };
    Ok(setup.with_forward_and_inverse(ForwardAndInverse::ThreeDimensional(Box::new(sch))))
}
