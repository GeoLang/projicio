// adapted from PROJ src/projections/polyhedral/state.h (MIT), see LICENSES/PROJ-MIT.txt, and the fwd and inv of src/projections/polyhedral.cpp, derived from A5, copyright (c) A5 contributors, licensed under the Apache License, Version 2.0, see LICENSES/Apache-2.0.txt

use std::f64::consts::{FRAC_PI_2, PI};

use super::super::sphere::triple_product;
use super::super::sphere_latitude::SphereLatitude;
use super::super::vec3::Vector3;
use super::super::{ProjectionSetup, SetupError};
use super::conway::{Mesh, Surface, conway_meta};
use super::snyder::{
    FaceTriangle, SphericalTriangle, face_to_barycentric, snyder_forward, snyder_inverse,
};
use super::unfold::unfold_net;
use crate::projection::epsg_method::math::{aasin, aatan2, adjlon, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const RADIANS_PER_DEGREE: f64 = PI / 180.0;

// state.h DefaultOrigin, the point of the root face placed at (0, 0) without +lat_0 or +lon_0
#[derive(Clone, Copy)]
pub(super) enum DefaultOrigin {
    FaceCentroid,
    FaceBoundingBoxCentre,
}

pub(super) struct PolyhedralDefaults {
    pub(super) orient_authalic_latitude_degrees: f64,
    pub(super) orient_longitude_degrees: f64,
    pub(super) azimuth_degrees: f64,
    pub(super) default_origin: DefaultOrigin,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ProjectedFaces {
    Polyhedron,
    DualPolyhedron,
}

pub(super) struct Unfolding<const FACE_VERTICES: usize> {
    pub(super) polyhedron: Mesh<'static, FACE_VERTICES>,
    pub(super) parents: &'static [usize],
    pub(super) faces: ProjectedFaces,
}

// state.h orient_up_in_poly, geographic north in the coordinates of the polyhedron
fn up_direction(defaults: &PolyhedralDefaults) -> Vector3 {
    let latitude = defaults.orient_authalic_latitude_degrees * RADIANS_PER_DEGREE;
    let azimuth = defaults.azimuth_degrees * RADIANS_PER_DEGREE;
    Vector3::new(
        -azimuth.cos() * latitude.cos(),
        -azimuth.sin() * latitude.cos(),
        latitude.sin(),
    )
}

// state.h set_orient_from_angles, which turns the orient point to the north pole, then by the azimuth
fn orientation_matrix(
    latitude_degrees: f64,
    longitude_degrees: f64,
    azimuth_degrees: f64,
) -> [[f64; 3]; 3] {
    let latitude = latitude_degrees * RADIANS_PER_DEGREE;
    let longitude = longitude_degrees * RADIANS_PER_DEGREE;
    let azimuth = azimuth_degrees * RADIANS_PER_DEGREE;
    let colatitude = FRAC_PI_2 - latitude;
    let (sin_colatitude, cos_colatitude) = colatitude.sin_cos();
    let (sin_longitude, cos_longitude) = longitude.sin_cos();
    let (sin_azimuth, cos_azimuth) = azimuth.sin_cos();
    let rotation = [
        [
            cos_colatitude * cos_longitude,
            cos_colatitude * sin_longitude,
            -sin_colatitude,
        ],
        [-sin_longitude, cos_longitude, 0.0],
        [
            sin_colatitude * cos_longitude,
            sin_colatitude * sin_longitude,
            cos_colatitude,
        ],
    ];
    [
        [0, 1, 2]
            .map(|column| cos_azimuth * rotation[0][column] - sin_azimuth * rotation[1][column]),
        [0, 1, 2]
            .map(|column| sin_azimuth * rotation[0][column] + cos_azimuth * rotation[1][column]),
        rotation[2],
    ]
}

// state.h face_reference_point, over every corner of the fan of triangles of one face
fn face_reference_point(fan: &[FaceTriangle], default_origin: DefaultOrigin) -> Coord {
    let corners: Vec<Coord> = fan
        .iter()
        .flat_map(|triangle| [triangle.a, triangle.b, triangle.c])
        .collect();
    match default_origin {
        DefaultOrigin::FaceCentroid => {
            let count = corners.len() as f64;
            let sum_x: f64 = corners.iter().map(|corner| corner.x).sum();
            let sum_y: f64 = corners.iter().map(|corner| corner.y).sum();
            Coord::new(sum_x / count, sum_y / count)
        }
        DefaultOrigin::FaceBoundingBoxCentre => {
            let xs = corners.iter().map(|corner| corner.x);
            let ys = corners.iter().map(|corner| corner.y);
            let min_x = xs.clone().fold(f64::INFINITY, f64::min);
            let max_x = xs.fold(f64::NEG_INFINITY, f64::max);
            let min_y = ys.clone().fold(f64::INFINITY, f64::min);
            let max_y = ys.fold(f64::NEG_INFINITY, f64::max);
            Coord::new(0.5 * (min_x + max_x), 0.5 * (min_y + max_y))
        }
    }
}

// state.h pj_polyhedral_data, with the net coordinates on the unit authalic sphere
pub(super) struct PolyhedralSnyderEqualArea {
    spherical_triangles: Vec<SphericalTriangle>,
    face_triangles: Vec<FaceTriangle>,
    orientation: [[f64; 3]; 3],
    origin_in_net: Coord,
    latitude: SphereLatitude,
    authalic_radius_over_semi_major_axis: f64,
}

impl PolyhedralSnyderEqualArea {
    // state.h load_meshes and apply_polyhedral_params, and polyhedral_setup's authalic latitude
    pub(super) fn new<const FACE_VERTICES: usize>(
        setup: &ProjectionSetup,
        unfolding: &Unfolding<FACE_VERTICES>,
        defaults: &PolyhedralDefaults,
    ) -> Result<Self, SetupError> {
        let net = unfold_net(
            &unfolding.polyhedron,
            unfolding.parents,
            up_direction(defaults),
        );
        let mut spherical_corners = conway_meta(&unfolding.polyhedron, Surface::UnitSphere);
        let mut face_corners = conway_meta(&net.mesh(), Surface::Plane);
        if unfolding.faces == ProjectedFaces::DualPolyhedron {
            // conway.h's dual swaps each triangle's face centre and polyhedron vertex
            for corners in spherical_corners.iter_mut().chain(face_corners.iter_mut()) {
                corners.swap(0, 2);
            }
        }

        let latitude = SphereLatitude::new(&setup.ellipsoid);
        let parameters = &setup.parameters;
        let orient_latitude_degrees = if parameters.has("orient_lat") {
            let geodetic_degrees = parameters.number("orient_lat")?;
            match &latitude {
                SphereLatitude::Geographic => geodetic_degrees,
                SphereLatitude::Authalic { .. } => {
                    latitude.sphere_latitude(geodetic_degrees * RADIANS_PER_DEGREE)
                        / RADIANS_PER_DEGREE
                }
            }
        } else {
            defaults.orient_authalic_latitude_degrees
        };
        let orient_longitude_degrees = if parameters.has("orient_lon") {
            parameters.number("orient_lon")?
        } else {
            defaults.orient_longitude_degrees
        };
        let azimuth_degrees = if parameters.has("azi") {
            parameters.number("azi")?
        } else {
            defaults.azimuth_degrees
        };

        let mut projection = Self {
            spherical_triangles: spherical_corners
                .into_iter()
                .map(|[a, b, c]| SphericalTriangle { a, b, c })
                .collect(),
            face_triangles: face_corners
                .into_iter()
                .map(|[a, b, c]| FaceTriangle {
                    a: Coord::new(a.x, a.y),
                    b: Coord::new(b.x, b.y),
                    c: Coord::new(c.x, c.y),
                })
                .collect(),
            orientation: orientation_matrix(
                orient_latitude_degrees,
                orient_longitude_degrees,
                azimuth_degrees,
            ),
            origin_in_net: Coord::new(0.0, 0.0),
            authalic_radius_over_semi_major_axis: latitude.authalic_radius_over_semi_major_axis(),
            latitude,
        };
        projection.origin_in_net = if parameters.has("lat_0") || parameters.has("lon_0") {
            let anchor = projection.to_cartesian(setup.lam0, setup.phi0);
            let message = "+lat_0 / +lon_0 lies outside the polyhedron's coverage; cannot be used as projected origin";
            projection
                .net_point(anchor)
                .ok_or_else(|| SetupError::Refused(message.to_string()))?
        } else {
            let fan_size = 2 * FACE_VERTICES;
            let root_fan = net.root_face_index * fan_size..(net.root_face_index + 1) * fan_size;
            face_reference_point(
                &projection.face_triangles[root_fan],
                defaults.default_origin,
            )
        };
        Ok(projection)
    }

    // state.h lonlat_to_cart
    fn to_cartesian(&self, lambda: f64, phi: f64) -> Vector3 {
        let authalic_latitude = self.latitude.sphere_latitude(phi);
        let (sin_latitude, cos_latitude) = authalic_latitude.sin_cos();
        let (sin_longitude, cos_longitude) = lambda.sin_cos();
        let x = cos_latitude * cos_longitude;
        let y = cos_latitude * sin_longitude;
        let z = sin_latitude;
        let [row_x, row_y, row_z] = self.orientation;
        Vector3::new(
            row_x[0] * x + row_x[1] * y + row_x[2] * z,
            row_y[0] * x + row_y[1] * y + row_y[2] * z,
            row_z[0] * x + row_z[1] * y + row_z[2] * z,
        )
    }

    // state.h cart_to_lonlat, which rotates back by the transposed orientation
    fn to_geographic(&self, v: Vector3) -> Result<LambdaPhi, Error> {
        let m = &self.orientation;
        let x = m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z;
        let y = m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z;
        let z = m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z;
        let authalic_latitude = aasin(z)?;
        Ok(LambdaPhi {
            lambda: adjlon(aatan2(y, x)),
            phi: self.latitude.geographic_latitude(authalic_latitude),
        })
    }

    // state.h find_triangle followed by snyder_fwd
    fn net_point(&self, v: Vector3) -> Option<Coord> {
        let index = self.spherical_triangles.iter().position(|triangle| {
            if v.dot(triangle.a) <= 0.0 {
                return false;
            }
            let t1 = triple_product(v, triangle.a, triangle.b);
            let t2 = triple_product(v, triangle.b, triangle.c);
            let t3 = triple_product(v, triangle.c, triangle.a);
            (t1 >= 0.0 && t2 >= 0.0 && t3 >= 0.0) || (t1 <= 0.0 && t2 <= 0.0 && t3 <= 0.0)
        })?;
        Some(snyder_forward(
            v,
            &self.spherical_triangles[index],
            &self.face_triangles[index],
        ))
    }
}

impl ClassicProjection for PolyhedralSnyderEqualArea {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let point = self
            .net_point(self.to_cartesian(lp.lambda, lp.phi))
            .ok_or_else(outside_domain)?;
        let scale = self.authalic_radius_over_semi_major_axis;
        Ok(Coord::new(
            (point.x - self.origin_in_net.x) * scale,
            (point.y - self.origin_in_net.y) * scale,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let scale = self.authalic_radius_over_semi_major_axis;
        let point = Coord::new(
            xy.x / scale + self.origin_in_net.x,
            xy.y / scale + self.origin_in_net.y,
        );
        let (face, spherical) = self
            .face_triangles
            .iter()
            .zip(&self.spherical_triangles)
            .find(|(face, _)| {
                let barycentric = face_to_barycentric(point, face);
                barycentric.u >= -1e-10 && barycentric.v >= -1e-10 && barycentric.w >= -1e-10
            })
            .ok_or_else(outside_domain)?;
        self.to_geographic(snyder_inverse(point, face, spherical))
    }
}
