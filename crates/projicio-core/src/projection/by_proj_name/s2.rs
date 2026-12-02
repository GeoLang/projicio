// adapted from PROJ src/projections/s2.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_1_PI, FRAC_PI_2, FRAC_PI_4};

use super::{ForwardAndInverse, ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Coord3d, Error};

pub(super) struct GeocentricLatitude {
    a_squared: f64,
    b: f64,
    one_minus_f: f64,
    one_minus_f_squared: f64,
}

impl GeocentricLatitude {
    pub(super) fn on(shape: &EllipsoidConstants) -> Option<Self> {
        // s2.cpp and airocean.cpp shift latitudes between the ellipsoid and the sphere, as described in [LK12], only where es is not zero
        if shape.es == 0.0 {
            return None;
        }
        // ell_set.cpp pj_calc_ellipsoid_params sets b from f
        let b = (1.0 - shape.f) * shape.a;
        let one_minus_f = 1.0 - (shape.a - b) / shape.a;
        Some(Self {
            a_squared: shape.a * shape.a,
            b,
            one_minus_f,
            one_minus_f_squared: one_minus_f * one_minus_f,
        })
    }

    pub(super) fn geocentric(&self, phi: f64) -> f64 {
        (self.one_minus_f_squared * phi.tan()).atan()
    }

    pub(super) fn geodetic(&self, phi: f64) -> f64 {
        let tan_phi = phi.tan();
        let xa = self.b / (tan_phi * tan_phi + self.one_minus_f_squared).sqrt();
        let latitude = ((self.a_squared - xa * xa).sqrt() / (self.one_minus_f * xa)).atan();
        if phi < 0.0 { -latitude } else { latitude }
    }
}

pub(super) fn unit_sphere_point(longitude: f64, latitude: f64) -> Coord3d {
    let (sin_latitude, cos_latitude) = latitude.sin_cos();
    Coord3d {
        x: cos_latitude * longitude.cos(),
        y: cos_latitude * longitude.sin(),
        z: sin_latitude,
    }
}

#[derive(Clone, Copy)]
enum Face {
    Front,
    Right,
    Top,
    Back,
    Left,
    Bottom,
}

impl Face {
    fn uv(self, p: Coord3d) -> Coord {
        // s2.cpp ValidFaceXYZtoUV
        match self {
            Face::Front => Coord::new(p.y / p.x, p.z / p.x),
            Face::Right => Coord::new(-p.x / p.y, p.z / p.y),
            Face::Top => Coord::new(-p.x / p.z, -p.y / p.z),
            Face::Back => Coord::new(p.z / p.x, p.y / p.x),
            Face::Left => Coord::new(p.z / p.y, -p.x / p.y),
            Face::Bottom => Coord::new(-p.y / p.z, -p.x / p.z),
        }
    }

    fn sphere_point(self, u: f64, v: f64) -> Coord3d {
        // s2.cpp UVtoSphereXYZ
        let major = 1.0 / (1.0 + u * u + v * v).sqrt();
        let minor_1 = u * major;
        let minor_2 = v * major;
        let (x, y, z) = match self {
            Face::Front => (major, minor_1, minor_2),
            Face::Right => (-minor_1, major, minor_2),
            Face::Top => (-minor_1, -minor_2, major),
            Face::Back => (-major, -minor_2, -minor_1),
            Face::Left => (minor_2, -major, -minor_1),
            Face::Bottom => (minor_2, minor_1, -major),
        };
        Coord3d { x, y, z }
    }
}

#[derive(Clone, Copy)]
enum UvToSt {
    Linear,
    Quadratic,
    Tangent,
    NoConversion,
}

// s2.cpp's Tangent STtoUV adds 2 to the power -53 of s, since tan(pi / 4) is slightly less than 1
const TWO_TO_THE_53: f64 = 9007199254740992.0;

impl UvToSt {
    fn st_to_uv(self, s: f64) -> f64 {
        match self {
            UvToSt::Linear => 2.0 * s - 1.0,
            UvToSt::Quadratic if s >= 0.5 => (1.0 / 3.0) * (4.0 * s * s - 1.0),
            UvToSt::Quadratic => (1.0 / 3.0) * (1.0 - 4.0 * (1.0 - s) * (1.0 - s)),
            UvToSt::Tangent => {
                let s = (FRAC_PI_2 * s - FRAC_PI_4).tan();
                s + (1.0 / TWO_TO_THE_53) * s
            }
            UvToSt::NoConversion => s,
        }
    }

    fn uv_to_st(self, u: f64) -> f64 {
        match self {
            UvToSt::Linear => 0.5 * (u + 1.0),
            UvToSt::Quadratic if u >= 0.0 => 0.5 * (1.0 + 3.0 * u).sqrt(),
            UvToSt::Quadratic => 1.0 - 0.5 * (1.0 - 3.0 * u).sqrt(),
            UvToSt::Tangent => (2.0 * FRAC_1_PI) * (u.atan() + FRAC_PI_4),
            UvToSt::NoConversion => u,
        }
    }
}

struct S2 {
    face: Face,
    uv_to_st: UvToSt,
    geocentric_latitude: Option<GeocentricLatitude>,
}

impl ClassicProjection for S2 {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let latitude = match &self.geocentric_latitude {
            Some(shift) => shift.geocentric(lp.phi),
            None => lp.phi,
        };
        let uv = self.face.uv(unit_sphere_point(lp.lambda, latitude));
        Ok(Coord::new(
            self.uv_to_st.uv_to_st(uv.x),
            self.uv_to_st.uv_to_st(uv.y),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let u = self.uv_to_st.st_to_uv(xy.x);
        let v = self.uv_to_st.st_to_uv(xy.y);
        let point = self.face.sphere_point(u, v);
        let phi = (-point.z).acos() - FRAC_PI_2;
        let phi = match &self.geocentric_latitude {
            Some(shift) => shift.geodetic(phi),
            None => phi,
        };
        Ok(LambdaPhi {
            lambda: point.y.atan2(point.x),
            phi,
        })
    }
}

fn face_of_centre(phi0: f64, lam0: f64) -> Face {
    // s2.cpp picks the cube face from the projection centre
    if phi0 >= FRAC_PI_2 - FRAC_PI_4 / 2.0 {
        Face::Top
    } else if phi0 <= -(FRAC_PI_2 - FRAC_PI_4 / 2.0) {
        Face::Bottom
    } else if lam0.abs() <= FRAC_PI_4 {
        Face::Front
    } else if lam0.abs() <= FRAC_PI_2 + FRAC_PI_4 {
        if lam0 > 0.0 { Face::Right } else { Face::Left }
    } else {
        Face::Back
    }
}

pub(super) fn s2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let uv_to_st = match setup.parameters.value("UVtoST") {
        None | Some("quadratic") => UvToSt::Quadratic,
        Some("linear") => UvToSt::Linear,
        Some("tangent") => UvToSt::Tangent,
        Some("none") => UvToSt::NoConversion,
        Some(_) => {
            return Err(SetupError::Refused(
                "Invalid value for s2 parameter: should be linear, quadratic, tangent, or none."
                    .to_string(),
            ));
        }
    };
    let s2 = S2 {
        face: face_of_centre(setup.phi0, setup.lam0),
        uv_to_st,
        geocentric_latitude: GeocentricLatitude::on(&setup.ellipsoid),
    };
    // s2.cpp sets P->right to PJ_IO_UNITS_PROJECTED, and P->from_greenwich to -lam0 so that its forward takes longitudes from Greenwich
    Ok(ProjNamedProjection {
        from_greenwich: Some(-setup.lam0),
        ..setup.with_forward_and_inverse(ForwardAndInverse::Projected(Box::new(s2)))
    })
}
