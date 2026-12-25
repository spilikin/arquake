// Derived from QuakeWorld's view.c, Copyright (C) 1996-1997 Id Software, Inc.

use std::f32::consts::PI;

use pmove::{Vec3, angle_vectors};
use render::Camera;

const ROLL_ANGLE: f32 = 2.0;
const ROLL_SPEED: f32 = 200.0;
const BOB: f32 = 0.02;
const BOB_CYCLE: f64 = 0.6;
const STEP_SPEED: f32 = 80.0;
const MAX_STEP_LAG: f32 = 12.0;
/// Lying on the side.
const DEAD_ROLL: f32 = 80.0;
/// Degrees that the view tips when hurt, per point of damage.
const HURT_KICK: f32 = 0.6;
const HURT_TIME: f32 = 0.5;
/// Degrees per second by which recoil fades.
const RECOIL_FADE: f32 = 10.0;

/// Turns the player's position into a camera: bobbing, leaning into strafes
/// and gliding up stairs.
#[derive(Default)]
pub struct View {
    bob: f32,
    bob_time: f64,
    /// Unknown before the first frame.
    smooth_z: Option<f32>,
    /// Pitch and roll from the last hit, and the time it has left.
    hurt: ([f32; 2], f32),
    recoil: f32,
    damage: Tint,
    bonus: Tint,
}

/// A color over the whole screen that fades away.
#[derive(Default)]
struct Tint {
    color: [f32; 3],
    /// Opacity from 0 to 1.
    amount: f32,
}

pub struct Motion {
    pub origin: Vec3,
    pub velocity: Vec3,
    /// From the middle of the player to the eyes.
    pub view_offset: Vec3,
    pub on_ground: bool,
    pub flying: bool,
    pub dead: bool,
}

impl View {
    /// The player was hurt from somewhere.
    pub fn hurt(&mut self, health: u8, armor: u8, direction: Vec3, angles: Vec3) {
        let count = ((f32::from(health) + f32::from(armor)) / 2.0).max(10.0);
        self.damage.color = match (armor, health) {
            (armor, health) if armor > health => [0.78, 0.39, 0.39],
            (1.., _) => [0.86, 0.2, 0.2],
            _ => [1.0, 0.0, 0.0],
        };
        self.damage.amount = (self.damage.amount + 3.0 * count / 255.0).min(0.6);
        let (forward, right) = angle_vectors(angles);
        let (direction, _) = direction.normalize();
        let kick = [direction.dot(forward), direction.dot(right)].map(|d| count * d * HURT_KICK);
        self.hurt = (kick, HURT_TIME);
    }

    /// The player picked something up.
    pub fn flash(&mut self) {
        self.bonus = Tint {
            color: [0.84, 0.73, 0.27],
            amount: 0.2,
        };
    }

    pub fn kick(&mut self, degrees: f32) {
        self.recoil = degrees;
    }

    /// Colors to put over the scene, with their opacity.
    pub fn tints(&self) -> impl Iterator<Item = [f32; 4]> {
        let tints = [&self.damage, &self.bonus].into_iter();
        tints.filter(|tint| tint.amount > 0.0).map(
            |Tint {
                 color: [r, g, b],
                 amount,
             }| [*r, *g, *b, *amount],
        )
    }

    pub fn bob(&self) -> f32 {
        self.bob
    }

    pub fn update(&mut self, motion: &Motion, angles: Vec3, frame_time: f64) -> Camera {
        self.update_bob(motion, frame_time);

        let z = motion.origin[2];
        let smooth_z = match self.smooth_z {
            Some(smooth_z) if motion.on_ground && z > smooth_z => (smooth_z
                + frame_time as f32 * STEP_SPEED)
                .min(z)
                .max(z - MAX_STEP_LAG),
            _ => z,
        };
        self.smooth_z = Some(smooth_z);

        let mut position = motion.origin + motion.view_offset;
        position[2] += smooth_z - z + self.bob;
        let mut angles = angles;
        angles[2] = if motion.dead {
            DEAD_ROLL
        } else {
            roll(angles, motion.velocity)
        };
        let ([pitch, roll], left) = self.hurt;
        let part = left / HURT_TIME;
        angles[0] += pitch * part + self.recoil;
        angles[2] += roll * part;
        let seconds = frame_time as f32;
        self.hurt.1 = (left - seconds).max(0.0);
        self.recoil = (self.recoil + RECOIL_FADE * seconds).min(0.0);
        self.damage.amount -= 0.6 * seconds;
        self.bonus.amount -= 0.4 * seconds;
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

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW_HEIGHT: f32 = 22.0;

    fn standing(z: f32) -> Motion {
        Motion {
            origin: Vec3::new(0.0, 0.0, z),
            velocity: Vec3::ZERO,
            view_offset: Vec3::new(0.0, 0.0, VIEW_HEIGHT),
            on_ground: true,
            flying: false,
            dead: false,
        }
    }

    #[test]
    fn steps_up_are_smooth_and_drops_are_instant() {
        let mut view = View::default();
        let mut height = |z| view.update(&standing(z), Vec3::ZERO, 0.01).position[2];
        height(0.0);
        assert_eq!(height(8.0), VIEW_HEIGHT + 0.8);
        for _ in 0..20 {
            height(8.0);
        }
        assert_eq!(height(8.0), VIEW_HEIGHT + 8.0);
        assert_eq!(height(0.0), VIEW_HEIGHT);
    }

    #[test]
    fn leans_into_strafes() {
        let right = Vec3::new(0.0, -400.0, 0.0);
        assert!((roll(Vec3::ZERO, right) - ROLL_ANGLE).abs() < 1e-3);
        assert!((roll(Vec3::ZERO, right * -0.25) + ROLL_ANGLE / 2.0).abs() < 1e-3);
    }
}
