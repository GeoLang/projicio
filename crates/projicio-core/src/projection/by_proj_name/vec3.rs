// adapted from PROJ src/vec3.h, derived from gl-matrix, copyright (c) 2015-2021 Brandon Jones and Colin MacKenzie IV, licensed under the MIT license, see LICENSES/gl-matrix-MIT.txt

use std::ops::{Add, Neg, Sub};

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Vector3 {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) z: f64,
}

impl Vector3 {
    pub(super) const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub(super) fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub(super) fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub(super) fn length(self) -> f64 {
        // vec3.h calls the three argument std::hypot, which libstdc++ divides by the largest magnitude
        let x = self.x.abs();
        let y = self.y.abs();
        let z = self.z.abs();
        let largest = x.max(y).max(z);
        if largest == 0.0 {
            return 0.0;
        }
        largest
            * ((x / largest) * (x / largest)
                + (y / largest) * (y / largest)
                + (z / largest) * (z / largest))
                .sqrt()
    }

    pub(super) fn normalize(self) -> Self {
        let length = self.length();
        if length == 0.0 {
            return self;
        }
        Self::new(self.x / length, self.y / length, self.z / length)
    }

    pub(super) fn scale(self, factor: f64) -> Self {
        Self::new(self.x * factor, self.y * factor, self.z * factor)
    }

    pub(super) fn lerp(self, other: Self, t: f64) -> Self {
        Self::new(
            self.x + t * (other.x - self.x),
            self.y + t * (other.y - self.y),
            self.z + t * (other.z - self.z),
        )
    }

    pub(super) fn angle(self, other: Self) -> f64 {
        let a = self.scale(other.length());
        let b = other.scale(self.length());
        2.0 * (a - b).length().atan2((a + b).length())
    }
}

impl Add for Vector3 {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }
}

impl Sub for Vector3 {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }
}

impl Neg for Vector3 {
    type Output = Self;

    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}
