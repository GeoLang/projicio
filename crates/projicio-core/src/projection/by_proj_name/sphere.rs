// adapted from PROJ src/sphere.h, derived from A5's modules/utils/vector.ts, copyright (c) A5 contributors, licensed under the Apache License, Version 2.0, see LICENSES/Apache-2.0.txt

use super::vec3::Vector3;
use crate::hypot::hypot;

// sphere.h vector_difference, for unit vectors a and b
pub(super) fn sine_of_half_angle(a: Vector3, b: Vector3) -> f64 {
    let difference = (a - b).length();
    let sum = (a + b).length();
    difference / hypot(difference, sum)
}

pub(super) fn triple_product(a: Vector3, b: Vector3, c: Vector3) -> f64 {
    a.dot(b.cross(c))
}

// sphere.h quadruple_product, (a × b) × (c × d)
pub(super) fn quadruple_product(a: Vector3, b: Vector3, c: Vector3, d: Vector3) -> Vector3 {
    let cross_cd = c.cross(d);
    let triple_acd = a.dot(cross_cd);
    let triple_bcd = b.dot(cross_cd);
    b.scale(triple_acd) - a.scale(triple_bcd)
}

pub(super) fn slerp(a: Vector3, b: Vector3, t: f64) -> Vector3 {
    let gamma = a.angle(b);
    if gamma == 0.0 {
        return a.lerp(b, t);
    }
    let sin_gamma = gamma.sin();
    let weight_a = ((1.0 - t) * gamma).sin() / sin_gamma;
    let weight_b = (t * gamma).sin() / sin_gamma;
    a.scale(weight_a) + b.scale(weight_b)
}

pub(super) fn spherical_triangle_area(v1: Vector3, v2: Vector3, v3: Vector3) -> f64 {
    let numerator = triple_product(v1, v2, v3);
    let denominator = 1.0 + v1.dot(v2) + v2.dot(v3) + v3.dot(v1);
    2.0 * numerator.atan2(denominator)
}
