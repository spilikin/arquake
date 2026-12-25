// Derived from QuakeWorld's mathlib.c, Copyright (C) 1996-1997 Id Software, Inc.

use std::ops::{Add, Index, IndexMut, Mul, Sub};

const PITCH: usize = 0;
const YAW: usize = 1;
const ROLL: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(transparent)]
pub struct Vec3(pub [f32; 3]);

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self([x, y, z])
    }

    pub fn dot(self, o: Self) -> f32 {
        self[0] * o[0] + self[1] * o[1] + self[2] * o[2]
    }

    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self[1] * o[2] - self[2] * o[1],
            self[2] * o[0] - self[0] * o[2],
            self[0] * o[1] - self[1] * o[0],
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    /// Returns the unit vector and the original length. Zero stays zero.
    pub fn normalize(self) -> (Self, f32) {
        let length = self.length();
        if length == 0.0 {
            return (self, length);
        }
        // Multiplying by the reciprocal rounds differently from dividing.
        (self * (1.0 / length), length)
    }
}

impl Index<usize> for Vec3 {
    type Output = f32;
    fn index(&self, i: usize) -> &f32 {
        &self.0[i]
    }
}

impl IndexMut<usize> for Vec3 {
    fn index_mut(&mut self, i: usize) -> &mut f32 {
        &mut self.0[i]
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self[0] + o[0], self[1] + o[1], self[2] + o[2])
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self[0] - o[0], self[1] - o[1], self[2] - o[2])
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        Self::new(self[0] * s, self[1] * s, self[2] * s)
    }
}

/// Forward and right vectors for a set of view angles in degrees.
pub(crate) fn angle_vectors(angles: Vec3) -> (Vec3, Vec3) {
    // sin and cos come from the platform's libm, so the last bit may differ
    // between operating systems.
    let sin_cos = |degrees: f32| {
        let radians = (degrees as f64 * (std::f64::consts::PI * 2.0 / 360.0)) as f32 as f64;
        (radians.sin() as f32, radians.cos() as f32)
    };
    let (sy, cy) = sin_cos(angles[YAW]);
    let (sp, cp) = sin_cos(angles[PITCH]);
    let (sr, cr) = sin_cos(angles[ROLL]);

    let forward = Vec3::new(cp * cy, cp * sy, -sp);
    let right = Vec3::new(
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    );
    (forward, right)
}
