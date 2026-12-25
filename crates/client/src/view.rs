// Derived from QuakeWorld's view.c, Copyright (C) 1996-1997 Id Software, Inc.

use std::f32::consts::PI;

use pmove::{Vec3, angle_vectors};
use render::Camera;

pub const VIEW_HEIGHT: f32 = 22.0;

const ROLL_ANGLE: f32 = 2.0;
const ROLL_SPEED: f32 = 200.0;
const BOB: f32 = 0.02;
const BOB_CYCLE: f64 = 0.6;
const STEP_SPEED: f32 = 80.0;
const MAX_STEP_LAG: f32 = 12.0;

/// Turns the player's position into a camera: bobbing, leaning into strafes
/// and gliding up stairs.
#[derive(Default)]
pub struct View {
    bob: f32,
    bob_time: f64,
    smooth_z: f32,
}

pub struct Motion {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub on_ground: bool,
    pub flying: bool,
}

impl View {
    pub fn update(&mut self, motion: &Motion, angles: Vec3, frame_time: f64) -> Camera {
        self.update_bob(motion, frame_time);

        let z = motion.origin[2];
        if motion.on_ground && z > self.smooth_z {
            self.smooth_z = (self.smooth_z + frame_time as f32 * STEP_SPEED)
                .min(z)
                .max(z - MAX_STEP_LAG);
        } else {
            self.smooth_z = z;
        }

        let mut position = motion.origin;
        position[2] = self.smooth_z + VIEW_HEIGHT + self.bob;
        let mut angles = angles;
        angles[2] = roll(angles, motion.velocity);
        Camera { position, angles }
    }

    fn update_bob(&mut self, motion: &Motion, frame_time: f64) {
        if motion.flying {
            self.bob = 0.0;
            return;
        }
        if !motion.on_ground {
            return;
        }
        self.bob_time += frame_time;
        let cycle = ((self.bob_time % BOB_CYCLE) / BOB_CYCLE) as f32 * 2.0 * PI;
        let speed = motion.velocity[0].hypot(motion.velocity[1]);
        let bob = speed * BOB;
        self.bob = (bob * 0.3 + bob * 0.7 * cycle.sin()).clamp(-7.0, 4.0);
    }
}

fn roll(angles: Vec3, velocity: Vec3) -> f32 {
    let (_, right) = angle_vectors(angles);
    let side = velocity.dot(right);
    (side.abs() / ROLL_SPEED).min(1.0) * ROLL_ANGLE * side.signum()
}
