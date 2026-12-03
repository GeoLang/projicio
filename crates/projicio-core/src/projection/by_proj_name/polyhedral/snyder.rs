// adapted from PROJ src/projections/polyhedral/snyder.h, derived from A5's modules/projections/polyhedral.ts, copyright (c) A5 contributors, licensed under the Apache License, Version 2.0, see LICENSES/Apache-2.0.txt, and from DGGAL, copyright (c) 2014-2025 Ecere Corporation, licensed under the BSD 3-Clause License, see LICENSES/DGGAL-BSD-3-Clause.txt

use super::super::sphere::{quadruple_product, sine_of_half_angle, slerp, spherical_triangle_area};
use super::super::vec3::Vector3;
use crate::Coord;

pub(super) struct Barycentric {
    pub(super) u: f64,
    pub(super) v: f64,
    pub(super) w: f64,
}

pub(super) struct FaceTriangle {
    pub(super) a: Coord,
    pub(super) b: Coord,
    pub(super) c: Coord,
}

pub(super) struct SphericalTriangle {
    pub(super) a: Vector3,
    pub(super) b: Vector3,
    pub(super) c: Vector3,
}

pub(super) fn face_to_barycentric(p: Coord, triangle: &FaceTriangle) -> Barycentric {
    let d31 = [triangle.a.x - triangle.c.x, triangle.a.y - triangle.c.y];
    let d23 = [triangle.c.x - triangle.b.x, triangle.c.y - triangle.b.y];
    let d3p = [p.x - triangle.c.x, p.y - triangle.c.y];
    let determinant = d23[0] * d31[1] - d23[1] * d31[0];
    let u = (d23[0] * d3p[1] - d23[1] * d3p[0]) / determinant;
    let v = (d31[0] * d3p[1] - d31[1] * d3p[0]) / determinant;
    Barycentric {
        u,
        v,
        w: 1.0 - (u + v),
    }
}

fn barycentric_to_face(b: &Barycentric, triangle: &FaceTriangle) -> Coord {
    Coord::new(
        b.u * triangle.a.x + b.v * triangle.b.x + b.w * triangle.c.x,
        b.u * triangle.a.y + b.v * triangle.b.y + b.w * triangle.c.y,
    )
}

pub(super) fn snyder_forward(
    v: Vector3,
    spherical: &SphericalTriangle,
    face: &FaceTriangle,
) -> Coord {
    let SphericalTriangle { a, b, c } = *spherical;
    let z = (v - a).normalize();
    let mut p = quadruple_product(a, z, b, c).normalize();
    // quadruple_product gives either of the two antipodal intersections, depending on the corner winding
    if p.dot(b) + p.dot(c) < 0.0 {
        p = -p;
    }
    let h = sine_of_half_angle(a, v) / sine_of_half_angle(a, p);
    let area_abc = spherical_triangle_area(a, b, c);
    let scaled_area = h / area_abc;
    let area_apc = spherical_triangle_area(a, p, c);
    let area_abp = spherical_triangle_area(a, b, p);
    let barycentric = Barycentric {
        u: 1.0 - h,
        v: scaled_area * area_apc,
        w: scaled_area * area_abp,
    };
    barycentric_to_face(&barycentric, face)
}

pub(super) fn snyder_inverse(
    face_point: Coord,
    face: &FaceTriangle,
    spherical: &SphericalTriangle,
) -> Vector3 {
    const THRESHOLD: f64 = 1.0 - 1e-14;
    let SphericalTriangle { a, b, c } = *spherical;
    let barycentric = face_to_barycentric(face_point, face);
    if barycentric.u > THRESHOLD {
        return a;
    }
    if barycentric.v > THRESHOLD {
        return b;
    }
    if barycentric.w > THRESHOLD {
        return c;
    }
    let c1 = b.cross(c);
    let area_abc = spherical_triangle_area(a, b, c);
    let h = 1.0 - barycentric.u;
    let r = barycentric.w / h;
    let alpha = r * area_abc;
    let s = alpha.sin();
    let half_c = (alpha / 2.0).sin();
    let one_minus_cos_alpha = 2.0 * half_c * half_c;
    let c01 = a.dot(b);
    let c12 = b.dot(c);
    let c20 = c.dot(a);
    let s12 = c1.length();
    let triple_abc = a.dot(c1);
    let f = s * triple_abc + one_minus_cos_alpha * (c01 * c12 - c20);
    let g = one_minus_cos_alpha * s12 * (1.0 + c01);
    let q = (2.0 / c12.acos()) * g.atan2(f);
    let pp = slerp(b, c, q);
    let k = sine_of_half_angle(a, pp);
    let t = (h * k).asin() / k.asin();
    slerp(a, pp, t)
}
