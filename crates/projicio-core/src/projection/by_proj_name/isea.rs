// adapted from PROJ src/projections/isea.cpp (MIT, its inverse from Heidelberg University's ISEAProjection.java, MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Error};

const DEG_TO_RAD: f64 = PI / 180.0;
const ANGLE_120_DEGREES: f64 = 2.0943951023931957;
const ISEA_SCALE: f64 = 0.8301572857837595;
const TOP_FACE_CENTRE_LATITUDE: f64 = 0.9184381870105285;
const MIRRORED_FACE_CENTRE_LATITUDE: f64 = 0.18871053078356206;
// isea.cpp's g, the spherical distance from the centre of a face to any of its vertices
const CENTRE_TO_VERTEX_ANGLE: f64 = 0.6523581397843682;
const TAN_CENTRE_TO_VERTEX_ANGLE: f64 = 0.7639320225002103;
const COS_CENTRE_TO_VERTEX_ANGLE: f64 = 0.7946544722917661;
const TAN_30_DEGREES: f64 = 0.5773502691896257;
const COT_THETA: f64 = 1.0 / TAN_30_DEGREES;
// isea.cpp's G, the spherical angle between the radius to a face centre and an adjacent edge, is 36 degrees
const COS_36_DEGREES: f64 = 0.8090169943749475;
const SIN_36_DEGREES: f64 = 0.5877852522924731;
const SIN_36_DEGREES_COS_CENTRE_TO_VERTEX_ANGLE: f64 = SIN_36_DEGREES * COS_CENTRE_TO_VERTEX_ANGLE;
const SQRT_3: f64 = 1.7320508075688772;
const SIN_60_DEGREES: f64 = SQRT_3 / 2.0;
const COS_30_DEGREES: f64 = SQRT_3 / 2.0;
const TABLE_G: f64 = TAN_CENTRE_TO_VERTEX_ANGLE * SIN_60_DEGREES;
const TABLE_H: f64 = 0.25 * TAN_CENTRE_TO_VERTEX_ANGLE;
// R' / R
const RPRIME_OVER_R: f64 = 0.9103832815095032;
const STANDARD_ORIENTATION_LATITUDE: f64 = 1.0172219679233507;
const STANDARD_ORIENTATION_LONGITUDE: f64 = 0.19634954084936207;

const fn face_centre(phi: f64, lambda_degrees: f64) -> LambdaPhi {
    LambdaPhi {
        lambda: DEG_TO_RAD * lambda_degrees,
        phi,
    }
}

// isea.cpp facesCenterDodecahedronVertices
const FACE_CENTRES: [LambdaPhi; 20] = [
    face_centre(TOP_FACE_CENTRE_LATITUDE, -144.0),
    face_centre(TOP_FACE_CENTRE_LATITUDE, -72.0),
    face_centre(TOP_FACE_CENTRE_LATITUDE, 0.0),
    face_centre(TOP_FACE_CENTRE_LATITUDE, 72.0),
    face_centre(TOP_FACE_CENTRE_LATITUDE, 144.0),
    face_centre(MIRRORED_FACE_CENTRE_LATITUDE, -144.0),
    face_centre(MIRRORED_FACE_CENTRE_LATITUDE, -72.0),
    face_centre(MIRRORED_FACE_CENTRE_LATITUDE, 0.0),
    face_centre(MIRRORED_FACE_CENTRE_LATITUDE, 72.0),
    face_centre(MIRRORED_FACE_CENTRE_LATITUDE, 144.0),
    face_centre(-MIRRORED_FACE_CENTRE_LATITUDE, -108.0),
    face_centre(-MIRRORED_FACE_CENTRE_LATITUDE, -36.0),
    face_centre(-MIRRORED_FACE_CENTRE_LATITUDE, 36.0),
    face_centre(-MIRRORED_FACE_CENTRE_LATITUDE, 108.0),
    face_centre(-MIRRORED_FACE_CENTRE_LATITUDE, 180.0),
    face_centre(-TOP_FACE_CENTRE_LATITUDE, -108.0),
    face_centre(-TOP_FACE_CENTRE_LATITUDE, -36.0),
    face_centre(-TOP_FACE_CENTRE_LATITUDE, 36.0),
    face_centre(-TOP_FACE_CENTRE_LATITUDE, 108.0),
    face_centre(-TOP_FACE_CENTRE_LATITUDE, 180.0),
];

// isea.cpp isea_triangle_xy's y for each row of five triangles
const TRIANGLE_ROW_Y: [f64; 4] = [5.0 * TABLE_H, TABLE_H, -TABLE_H, -5.0 * TABLE_H];

// isea.cpp ISEAPlanarProjection::cartesianToGeo's faces for each rhombus, the top triangle first
const RHOMBUS_FACES: [(usize, usize); 10] = [
    (0, 5),
    (10, 15),
    (1, 6),
    (11, 16),
    (2, 7),
    (12, 17),
    (3, 8),
    (13, 18),
    (4, 9),
    (14, 19),
];

#[derive(Clone, Copy)]
struct SinCos {
    sin: f64,
    cos: f64,
}

fn safe_arc_sin(t: f64) -> f64 {
    const SAFE_ARC_EPSILON: f64 = 1e-15;
    if t.abs() < SAFE_ARC_EPSILON {
        0.0
    } else if (t - 1.0).abs() < SAFE_ARC_EPSILON {
        FRAC_PI_2
    } else if (t + 1.0).abs() < SAFE_ARC_EPSILON {
        -FRAC_PI_2
    } else {
        t.asin()
    }
}

fn safe_arc_cos(t: f64) -> f64 {
    const SAFE_ARC_EPSILON: f64 = 1e-15;
    if t.abs() < SAFE_ARC_EPSILON {
        FRAC_PI_2
    } else if (t + 1.0).abs() < SAFE_ARC_EPSILON {
        PI
    } else if (t - 1.0).abs() < SAFE_ARC_EPSILON {
        0.0
    } else {
        t.acos()
    }
}

fn azimuth_adjustment(triangle: usize) -> f64 {
    if (5..=9).contains(&triangle) || triangle == 15 || triangle == 16 {
        PI
    } else if triangle >= 17 {
        -PI
    } else {
        0.0
    }
}

fn triangle_centre(triangle: usize) -> Coord {
    let triangle = triangle % FACE_CENTRES.len();
    let mut x = TABLE_G * ((triangle % 5) as f64 - 2.0) * 2.0;
    if triangle > 9 {
        x += TABLE_G;
    }
    Coord::new(
        x * RPRIME_OVER_R,
        TRIANGLE_ROW_Y[triangle / 5] * RPRIME_OVER_R,
    )
}

fn is_down_triangle(triangle: usize) -> bool {
    (triangle / 5) % 2 == 1
}

fn normalize_longitude(longitude: f64) -> f64 {
    let mut longitude = longitude % TAU;
    while longitude > PI {
        longitude -= TAU;
    }
    while longitude < -PI {
        longitude += TAU;
    }
    longitude
}

// isea.cpp snyder_ctran: the coordinates of pt with the old north pole at np
fn snyder_ctran(np: LambdaPhi, pt: LambdaPhi) -> LambdaPhi {
    let dlambda = pt.lambda - np.lambda;
    let (sin_p, cos_p) = pt.phi.sin_cos();
    let (sin_a, cos_a) = np.phi.sin_cos();
    let (sin_dlambda, cos_dlambda) = dlambda.sin_cos();
    let sin_phip = sin_a * sin_p - cos_a * cos_p * cos_dlambda;
    let lp_b = (cos_p * sin_dlambda).atan2(sin_a * cos_p * cos_dlambda + cos_a * sin_p);
    LambdaPhi {
        lambda: normalize_longitude(lp_b + np.lambda),
        phi: safe_arc_sin(sin_phip),
    }
}

fn isea_rotate(pt: Coord, degrees: f64) -> Coord {
    let mut rad = -degrees * PI / 180.0;
    while rad >= TAU {
        rad -= TAU;
    }
    while rad <= -TAU {
        rad += TAU;
    }
    Coord::new(
        pt.x * rad.cos() + pt.y * rad.sin(),
        -pt.x * rad.sin() + pt.y * rad.cos(),
    )
}

fn isea_tri_plane(triangle: usize, pt: Coord) -> Coord {
    let pt = if is_down_triangle(triangle) {
        Coord::new(-pt.x, -pt.y)
    } else {
        pt
    };
    let centre = triangle_centre(triangle);
    Coord::new(pt.x + centre.x, pt.y + centre.y)
}

// isea.cpp isea_ptdd: projected triangle coordinates to quad coordinates and the quad number
fn isea_ptdd(triangle: usize, pt: Coord) -> (i32, Coord) {
    let down = is_down_triangle(triangle);
    let quadz = (triangle % 5 + (triangle / 10) * 5 + 1) as i32;
    let pt = isea_rotate(pt, if down { 240.0 } else { 60.0 });
    if down {
        return (quadz, Coord::new(pt.x + 0.5, pt.y + COS_30_DEGREES));
    }
    (quadz, pt)
}

// glibc's lround on x86-64 answers LONG_MIN for NaN and values outside the range of a long, where `as` saturates
fn lround(value: f64) -> i64 {
    let rounded = value.round();
    let long_min = i64::MIN as f64;
    if (long_min..-long_min).contains(&rounded) {
        rounded as i64
    } else {
        i64::MIN
    }
}

// isea.cpp hex_xy and hex_iso, which convert the same way in both directions
fn flip_hex_y(x: i64, y: i64) -> i64 {
    if x >= 0 { -y - (x + 1) / 2 } else { -y - x / 2 }
}

// isea.cpp hexbin2
fn hexbin2(width: f64, x: f64, y: f64) -> Result<(i64, i64), Error> {
    let x = x / (30.0 * PI / 180.0).cos();
    let y = y - x / 2.0;
    if width == 0.0 {
        return Err(outside_domain());
    }
    let x = x / width;
    let y = y / width;
    let z = -x - y;
    let rx = (x + 0.5).floor();
    let mut ix = lround(rx);
    let ry = (y + 0.5).floor();
    let mut iy = lround(ry);
    let rz = (z + 0.5).floor();
    let iz = lround(rz);
    let int_max = f64::from(i32::MAX);
    if (ix as f64 + iy as f64).abs() > int_max
        || (ix as f64 + iy as f64 + iz as f64).abs() > int_max
    {
        return Err(outside_domain());
    }
    let s = ix + iy + iz;
    if s != 0 {
        let abs_dx = (rx - x).abs();
        let abs_dy = (ry - y).abs();
        let abs_dz = (rz - z).abs();
        // isea.cpp also corrects iz in the remaining case, which nothing reads
        if abs_dx >= abs_dy && abs_dx >= abs_dz {
            ix -= s;
        } else if abs_dy >= abs_dx && abs_dy >= abs_dz {
            iy -= s;
        }
    }
    Ok((ix, flip_hex_y(ix, iy)))
}

fn next_quad(quadz: i32, wrap_at: i32, wrap_to: i32) -> i32 {
    if quadz + 1 == wrap_at {
        wrap_to
    } else {
        quadz + 1
    }
}

// isea.cpp isea_dddi_ap3odd
fn isea_dddi_ap3odd(resolution: i32, quadz: i32, pt: Coord) -> Result<(i32, Coord), Error> {
    let sidelength = (2.0f64.powf(f64::from(resolution)) + 1.0) / 2.0;
    let hexwidth = (PI / 6.0).cos() / sidelength;
    let maxcoord = lround(sidelength * 2.0);
    let (hx, hy) = hexbin2(hexwidth, pt.x, pt.y)?;
    let hy = flip_hex_y(hx, hy);
    let hz = -hx - hy;
    let d = hx - hz;
    let i = hx + hy + hy;
    let (quadz, d, i) = if quadz <= 5 {
        if d == 0 && i == maxcoord {
            (0, 0, 0)
        } else if i == maxcoord {
            (next_quad(quadz, 6, 1), 0, maxcoord - d)
        } else if d == maxcoord {
            (quadz + 5, 0, i)
        } else {
            (quadz, d, i)
        }
    } else if i == 0 && d == maxcoord {
        (11, 0, 0)
    } else if d == maxcoord {
        (next_quad(quadz, 11, 6), maxcoord - i, 0)
    } else if i == maxcoord {
        ((quadz - 4) % 5, d, 0)
    } else {
        (quadz, d, i)
    };
    Ok((quadz, Coord::new(d as f64, i as f64)))
}

struct Grid {
    aperture: i32,
    resolution: i32,
}

impl Grid {
    // isea.cpp isea_dddi
    fn dddi(&self, quadz: i32, pt: Coord) -> Result<(i32, Coord), Error> {
        if self.aperture == 3 && self.resolution % 2 != 0 {
            return isea_dddi_ap3odd(self.resolution, quadz, pt);
        }
        let sidelength = if self.aperture > 0 {
            let sidelength = f64::from(self.aperture).powf(f64::from(self.resolution) / 2.0);
            if sidelength.abs() > f64::from(i32::MAX) {
                return Err(outside_domain());
            }
            lround(sidelength)
        } else {
            i64::from(self.resolution)
        };
        if sidelength == 0 {
            return Err(outside_domain());
        }
        let hexwidth = 1.0 / sidelength as f64;
        let v = isea_rotate(pt, -30.0);
        let (hx, hy) = hexbin2(hexwidth, v.x, v.y)?;
        let hy = flip_hex_y(hx, hy);
        let hz = -hx - hy;
        let (quadz, x, z) = if quadz <= 5 {
            if hx == 0 && hz == -sidelength {
                (0, 0, 0)
            } else if hz == -sidelength {
                (next_quad(quadz, 6, 1), 0, hx - sidelength)
            } else if hx == sidelength {
                (quadz + 5, 0, hz)
            } else {
                (quadz, hx, hz)
            }
        } else if hz == 0 && hx == sidelength {
            (11, 0, 0)
        } else if hx == sidelength {
            let x = hy + sidelength;
            (next_quad(quadz, 11, 6), x, -x)
        } else if hy == -sidelength {
            (quadz - 4, hx, -hx)
        } else {
            (quadz, hx, hz)
        };
        Ok((quadz, Coord::new(x as f64, (-z) as f64)))
    }

    // isea.cpp isea_ptdi
    fn ptdi(&self, triangle: usize, pt: Coord) -> Result<(i32, Coord), Error> {
        let (quadz, v) = isea_ptdd(triangle, pt);
        self.dddi(quadz, v)
    }

    // isea.cpp isea_hex
    fn hex(&self, triangle: usize, pt: Coord) -> Result<Coord, Error> {
        let (quadz, v) = self.ptdi(triangle, pt)?;
        if !(f64::from(i32::MIN >> 4)..=f64::from(i32::MAX >> 4)).contains(&v.x) {
            return Err(outside_domain());
        }
        Ok(Coord::new(f64::from(v.x as i32 * 16 + quadz), v.y))
    }
}

#[derive(Clone, Copy)]
enum QuadOutput {
    // +mode=dd
    Doubles,
    // +mode=di
    Integers,
    // +mode=hex
    Hex,
}

#[derive(Clone, Copy)]
enum Output {
    Plane,
    Quad(QuadOutput),
}

// isea.cpp ISEAPlanarProjection with the pj_isea_data values pj_isea_data::initialize sets for it
struct PlanarInverse {
    orientation: LambdaPhi,
    orientation_latitude: SinCos,
    a: f64,
    r2: f64,
    rprime_2x: f64,
    rprime_tang: f64,
    rprime2_tan2g: f64,
    center_to_base: f64,
    tri_width: f64,
    y_offsets: [f64; 4],
    xo: f64,
    yo: f64,
    sx: f64,
    sy: f64,
}

const PRECISION: f64 = DEG_TO_RAD * 1e-11;
const PRECISION_PER_DEFINITION: f64 = DEG_TO_RAD * 1e-5;
const AZ_MAX: f64 = DEG_TO_RAD * 120.0;
const WEST_VERTEX_LON: f64 = DEG_TO_RAD * -144.0;

impl PlanarInverse {
    fn new(orientation: LambdaPhi, shape: &EllipsoidConstants) -> Self {
        let (r2, rprime) = if shape.e > 0.0 {
            let a2 = shape.a * shape.a;
            let b = (1.0 - shape.f) * shape.a;
            let c2 = b * b;
            let log1pe_1me = ((1.0 + shape.e) / (1.0 - shape.e)).ln();
            let s = PI * (2.0 * a2 + c2 / shape.e * log1pe_1me);
            let r2 = s / (4.0 * PI);
            (r2, RPRIME_OVER_R * r2.sqrt())
        } else {
            (shape.a * shape.a, RPRIME_OVER_R * shape.a)
        };
        let rprime_tang = rprime * TAN_CENTRE_TO_VERTEX_ANGLE;
        let center_to_base = rprime_tang / 2.0;
        let tri_width = rprime_tang * SQRT_3;
        Self {
            orientation,
            orientation_latitude: SinCos {
                sin: orientation.phi.sin(),
                cos: orientation.phi.cos(),
            },
            a: shape.a,
            r2,
            rprime_2x: 2.0 * rprime,
            rprime_tang,
            rprime2_tan2g: rprime_tang * rprime_tang,
            center_to_base,
            tri_width,
            y_offsets: [
                -2.0 * center_to_base,
                -4.0 * center_to_base,
                -5.0 * center_to_base,
                -7.0 * center_to_base,
            ],
            xo: 2.5 * tri_width,
            yo: -1.5 * center_to_base,
            sx: 1.0 / tri_width,
            sy: 1.0 / (3.0 * center_to_base),
        }
    }

    // isea.cpp ISEAPlanarProjection::cartesianToGeo, None where it answers false
    fn cartesian_to_geo(&self, input: Coord, face_latitudes: &[SinCos; 20]) -> Option<LambdaPhi> {
        const EPSILON: f64 = 1e-11;
        // sin and cos of -60 degrees
        const SR: f64 = -SIN_60_DEGREES;
        const CR: f64 = 0.5;
        const SHEAR_X: f64 = 1.0 / SQRT_3;
        let mut position = input;
        if position.x < 0.0
            || (position.x < self.tri_width / 2.0
                && position.y < 0.0
                && position.y * CR < position.x * SR)
        {
            position.x += 5.0 * self.tri_width;
        }
        let yp = -(position.x * SR + position.y * CR);
        let mut x = (position.x * CR - position.y * SR + yp * SHEAR_X) * self.sx;
        let mut y = yp * self.sy;

        if x < 0.0 || (y > x && x < 5.0 - EPSILON) {
            x += EPSILON;
        } else if x > 5.0 || (y < x && x > 0.0 + EPSILON) {
            x -= EPSILON;
        }
        if y < 0.0 || (x > y && y < 6.0 - EPSILON) {
            y += EPSILON;
        } else if y > 6.0 || (x < y && y > 0.0 + EPSILON) {
            y -= EPSILON;
        }

        if !((0.0..=5.0).contains(&x) && (0.0..=6.0).contains(&y)) {
            return None;
        }
        let ix = (x as i32).clamp(0, 4);
        let iy = (y as i32).clamp(0, 5);
        if iy != ix && iy != ix + 1 {
            return None;
        }
        let (top_face, bottom_face) = RHOMBUS_FACES[(ix + iy) as usize];
        let top = x - f64::from(ix) > y - f64::from(iy);
        let face = if top { top_face } else { bottom_face };

        let fy = face / 5;
        let fx = face - 5 * fy;
        let rx = position.x - (2 * fx + fy / 2 + 1) as f64 * self.tri_width / 2.0;
        let ry = position.y - (self.y_offsets[fy] + 3.0 * self.center_to_base);
        let mut dst = self.icosahedron_to_sphere(face, rx, ry, face_latitudes[face]);
        if dst.lambda < -PI - EPSILON {
            dst.lambda += TAU;
        } else if dst.lambda > PI + EPSILON {
            dst.lambda -= TAU;
        }
        Some(dst)
    }

    // isea.cpp ISEAPlanarProjection::icosahedronToSphere
    fn icosahedron_to_sphere(
        &self,
        face: usize,
        x: f64,
        y: f64,
        face_latitude: SinCos,
    ) -> LambdaPhi {
        let mut az = x.atan2(y);
        let rho = (x * x + y * y).sqrt();
        let mut az_adjustment = if face <= 4 || (10..=14).contains(&face) {
            0.0
        } else {
            DEG_TO_RAD * 180.0
        };
        az += az_adjustment;
        while az < 0.0 {
            az_adjustment += AZ_MAX;
            az += AZ_MAX;
        }
        while az > AZ_MAX {
            az_adjustment -= AZ_MAX;
            az -= AZ_MAX;
        }
        let (sin_az, cos_az) = az.sin_cos();
        let cot_az = cos_az / sin_az;
        let area = self.rprime2_tan2g / (2.0 * (cot_az + COT_THETA));
        let mut delta_az = 10.0 * PRECISION;
        let deg_area_over_r2_plus_180_minus_36 = area / self.r2 - WEST_VERTEX_LON;
        let mut az_earth = az;
        // isea.cpp runs Newton's method until the step is below PRECISION, with no cap on the iterations
        while delta_az.abs() > PRECISION {
            let (sin_az_earth, cos_az_earth) = az_earth.sin_cos();
            let h = (sin_az_earth * SIN_36_DEGREES_COS_CENTRE_TO_VERTEX_ANGLE
                - cos_az_earth * COS_36_DEGREES)
                .acos();
            let f_az_earth = deg_area_over_r2_plus_180_minus_36 - h - az_earth;
            let f2_az_earth = (cos_az_earth * SIN_36_DEGREES_COS_CENTRE_TO_VERTEX_ANGLE
                + sin_az_earth * COS_36_DEGREES)
                / h.sin()
                - 1.0;
            delta_az = -f_az_earth / f2_az_earth;
            az_earth += delta_az;
        }
        let (sin_az_earth, cos_az_earth) = az_earth.sin_cos();
        let q = TAN_CENTRE_TO_VERTEX_ANGLE.atan2(cos_az_earth + sin_az_earth * COT_THETA);
        let d = self.rprime_tang / (cos_az + sin_az * COT_THETA);
        let f = d / (self.rprime_2x * (q / 2.0).sin());
        let z = 2.0 * (rho / (self.rprime_2x * f)).asin();

        az_earth -= az_adjustment;
        let (sin_z, cos_z) = z.sin_cos();
        let cos_lat0_sin_z = face_latitude.cos * sin_z;
        let lat_sin = face_latitude.sin * cos_z + cos_lat0_sin_z * az_earth.cos();
        let lat = safe_arc_sin(lat_sin);
        let lon = FACE_CENTRES[face].lambda
            + (az_earth.sin() * cos_lat0_sin_z).atan2(cos_z - face_latitude.sin * lat.sin());
        self.revert_orientation(LambdaPhi {
            lambda: lon,
            phi: lat,
        })
    }

    fn revert_orientation(&self, c: LambdaPhi) -> LambdaPhi {
        let away_from_poles = DEG_TO_RAD * -90.0 + PRECISION_PER_DEFINITION
            ..=DEG_TO_RAD * 90.0 - PRECISION_PER_DEFINITION;
        let lon = if away_from_poles.contains(&c.phi) {
            c.lambda
        } else {
            0.0
        };
        if self.orientation.phi == 0.0 && self.orientation.lambda == 0.0 {
            return LambdaPhi {
                lambda: lon,
                phi: c.phi,
            };
        }
        let (sin_lat, cos_lat) = c.phi.sin_cos();
        let (sin_lon, cos_lon) = lon.sin_cos();
        let cos_lon_cos_lat = cos_lon * cos_lat;
        LambdaPhi {
            phi: (sin_lat * self.orientation_latitude.cos
                - cos_lon_cos_lat * self.orientation_latitude.sin)
                .asin(),
            lambda: (sin_lon * cos_lat).atan2(
                cos_lon_cos_lat * self.orientation_latitude.cos
                    + sin_lat * self.orientation_latitude.sin,
            ) - self.orientation.lambda,
        }
    }
}

struct IcosahedralSnyderEqualArea {
    // isea.cpp's o_lat and o_lon
    pole: LambdaPhi,
    azimuth: f64,
    grid: Grid,
    output: Output,
    face_latitudes: [SinCos; 20],
    planar_inverse: Option<PlanarInverse>,
}

impl IcosahedralSnyderEqualArea {
    // isea.cpp isea_snyder_forward, the face and the point on it
    fn snyder_forward(&self, ll: LambdaPhi) -> Result<(usize, Coord), Error> {
        let (sin_lat, cos_lat) = ll.phi.sin_cos();
        for (i, (centre, centre_latitude)) in
            FACE_CENTRES.iter().zip(&self.face_latitudes).enumerate()
        {
            let d_lon = ll.lambda - centre.lambda;
            let cos_lat_cos_lon = cos_lat * d_lon.cos();
            let cos_z = centre_latitude.sin * sin_lat + centre_latitude.cos * cos_lat_cos_lon;
            let z = safe_arc_cos(cos_z);
            if z > CENTRE_TO_VERTEX_ANGLE + 0.000005 {
                continue;
            }
            let mut az = (cos_lat * d_lon.sin())
                .atan2(centre_latitude.cos * sin_lat - centre_latitude.sin * cos_lat_cos_lon);
            az -= azimuth_adjustment(i);
            if az < 0.0 {
                az += 2.0 * PI;
            }
            let mut az_adjust_multiples = 0;
            while az < 0.0 {
                az += ANGLE_120_DEGREES;
                az_adjust_multiples -= 1;
            }
            while az > ANGLE_120_DEGREES + f64::EPSILON {
                az -= ANGLE_120_DEGREES;
                az_adjust_multiples += 1;
            }
            let (sin_az, cos_az) = az.sin_cos();
            let q = TAN_CENTRE_TO_VERTEX_ANGLE.atan2(cos_az + sin_az * COT_THETA);
            if z > q + 0.000005 {
                continue;
            }
            // Snyder's equations 6 to 12
            let h = (sin_az * SIN_36_DEGREES_COS_CENTRE_TO_VERTEX_ANGLE - cos_az * COS_36_DEGREES)
                .acos();
            let ag = az + DEG_TO_RAD * 36.0 + h - PI;
            let mut azprime = (2.0 * ag).atan2(
                RPRIME_OVER_R
                    * RPRIME_OVER_R
                    * TAN_CENTRE_TO_VERTEX_ANGLE
                    * TAN_CENTRE_TO_VERTEX_ANGLE
                    - 2.0 * ag * COT_THETA,
            );
            let dprime = RPRIME_OVER_R * TAN_CENTRE_TO_VERTEX_ANGLE
                / (azprime.cos() + azprime.sin() * COT_THETA);
            let f = dprime / (2.0 * RPRIME_OVER_R * (q / 2.0).sin());
            let rho = 2.0 * RPRIME_OVER_R * f * (z / 2.0).sin();
            azprime += ANGLE_120_DEGREES * f64::from(az_adjust_multiples);
            return Ok((i, Coord::new(rho * azprime.sin(), rho * azprime.cos())));
        }
        // isea.cpp exits the process when a point is on no face
        Err(outside_domain())
    }
}

impl ClassicProjection for IcosahedralSnyderEqualArea {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        // isea.cpp isea_ctran
        let rotated_pole = LambdaPhi {
            lambda: self.pole.lambda + PI,
            phi: self.pole.phi,
        };
        let mut rotated = snyder_ctran(rotated_pole, lp);
        rotated.lambda = normalize_longitude(rotated.lambda - (-self.azimuth + self.pole.lambda));

        let (triangle, out) = self.snyder_forward(rotated)?;
        let Output::Quad(quad_output) = self.output else {
            return Ok(isea_tri_plane(triangle, out));
        };
        let out = Coord::new(
            out.x * ISEA_SCALE + 0.5,
            out.y * ISEA_SCALE + 2.0 * 0.14433756729740643,
        );
        match quad_output {
            QuadOutput::Doubles => Ok(isea_ptdd(triangle, out).1),
            QuadOutput::Integers => Ok(self.grid.ptdi(triangle, out)?.1),
            QuadOutput::Hex => self.grid.hex(triangle, out),
        }
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let Some(planar) = &self.planar_inverse else {
            return Err(Error::ProjectionError(
                "isea has an inverse only for +mode=plane with aperture 3, resolution 4, no azi and the isea or pole orientation".to_string(),
            ));
        };
        // isea_s_inverse scales back to metres and moves the origin, which differs from the forward's
        let input = Coord::new(xy.x * planar.a + planar.xo, xy.y * planar.a + planar.yo);
        planar
            .cartesian_to_geo(input, &self.face_latitudes)
            .ok_or_else(outside_domain)
    }
}

pub(super) fn isea(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let mut pole = match parameters.value("orient") {
        None | Some("isea") => LambdaPhi {
            lambda: STANDARD_ORIENTATION_LONGITUDE,
            phi: STANDARD_ORIENTATION_LATITUDE,
        },
        Some("pole") => LambdaPhi {
            lambda: 0.0,
            phi: PI / 2.0,
        },
        Some(_) => {
            return Err(SetupError::Refused(
                "Invalid value for orient: only isea or pole are supported".to_string(),
            ));
        }
    };
    let azimuth = if parameters.has("azi") {
        parameters.radians("azi")?
    } else {
        0.0
    };
    if parameters.has("lon_0") {
        pole.lambda = setup.lam0;
    }
    if parameters.has("lat_0") {
        pole.phi = setup.phi0;
    }
    let output = match parameters.value("mode") {
        None | Some("plane") => Output::Plane,
        Some("di") => Output::Quad(QuadOutput::Integers),
        Some("dd") => Output::Quad(QuadOutput::Doubles),
        Some("hex") => Output::Quad(QuadOutput::Hex),
        Some(_) => {
            return Err(SetupError::Refused(
                "Invalid value for mode: only plane, di, dd or hex are supported".to_string(),
            ));
        }
    };
    let grid = Grid {
        resolution: if parameters.has("resolution") {
            parameters.integer("resolution")?
        } else {
            4
        },
        aperture: if parameters.has("aperture") {
            parameters.integer("aperture")?
        } else {
            3
        },
    };

    // pj_isea_data::initialize: the inverse covers the default planar options and the isea and pole orientations only
    let default_planar_options = matches!(output, Output::Plane)
        && azimuth == 0.0
        && grid.aperture == 3
        && grid.resolution == 4;
    let planar_orientation = if !default_planar_options {
        None
    } else if pole.phi == STANDARD_ORIENTATION_LATITUDE
        && pole.lambda == STANDARD_ORIENTATION_LONGITUDE
    {
        Some(LambdaPhi {
            lambda: DEG_TO_RAD * -11.25,
            phi: (TOP_FACE_CENTRE_LATITUDE + MIRRORED_FACE_CENTRE_LATITUDE) / 2.0,
        })
    } else if pole.phi == PI / 2.0 && pole.lambda == 0.0 {
        Some(LambdaPhi {
            lambda: 0.0,
            phi: 0.0,
        })
    } else {
        None
    };

    let face_latitudes = FACE_CENTRES.map(|centre| SinCos {
        sin: centre.phi.sin(),
        cos: centre.phi.cos(),
    });
    Ok(setup.projection(IcosahedralSnyderEqualArea {
        pole,
        azimuth,
        grid,
        output,
        face_latitudes,
        planar_inverse: planar_orientation
            .map(|orientation| PlanarInverse::new(orientation, &setup.ellipsoid)),
    }))
}
