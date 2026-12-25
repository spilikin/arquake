// Derived from QuakeWorld's pmove.c, Copyright (C) 1996-1997 Id Software, Inc.

use std::ops::Deref;

use crate::hull::Contents;
use crate::math::{Vec3, angle_vectors};
use crate::trace::{Contact, PLAYER_MAXS, PLAYER_MINS, PlayerTrace, Scene};

pub const BUTTON_ATTACK: u8 = 1;
pub const BUTTON_JUMP: u8 = 2;

const STEP_SIZE: f32 = 18.0;
const STOP_EPSILON: f64 = 0.1;
/// Steepest walkable slope, as the Z component of the surface normal.
const MIN_GROUND_NORMAL: f64 = 0.7;
const MAX_CLIP_PLANES: usize = 5;
const MAX_BUMPS: usize = 4;
/// One per ground check and one per bump, in two slide moves.
const MAX_TOUCHES: usize = 2 + 2 * MAX_BUMPS;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UserCmd {
    /// Duration. Callers split commands longer than 50 ms before moving.
    pub msec: u8,
    pub angles: Vec3,
    pub forward_move: i16,
    pub side_move: i16,
    pub up_move: i16,
    pub buttons: u8,
    pub impulse: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerState {
    pub origin: Vec3,
    pub angles: Vec3,
    pub velocity: Vec3,
    pub old_buttons: u8,
    pub water_jump_time: f32,
    pub dead: bool,
    pub spectator: bool,
}

/// Physics parameters the server sends to clients. Defaults are the server's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveVars {
    pub gravity: f32,
    pub stop_speed: f32,
    pub max_speed: f32,
    pub spectator_max_speed: f32,
    pub accelerate: f32,
    /// Part of the protocol, but movement ignores it: QuakeWorld accelerates
    /// with `accelerate` in the air as well.
    pub air_accelerate: f32,
    pub water_accelerate: f32,
    pub friction: f32,
    pub water_friction: f32,
    /// Per-player gravity multiplier.
    pub ent_gravity: f32,
}

impl Default for MoveVars {
    fn default() -> Self {
        Self {
            gravity: 800.0,
            stop_speed: 100.0,
            max_speed: 320.0,
            spectator_max_speed: 500.0,
            accelerate: 10.0,
            air_accelerate: 0.7,
            water_accelerate: 10.0,
            friction: 4.0,
            water_friction: 4.0,
            ent_gravity: 1.0,
        }
    }
}

/// Contacts made during a move, in order. May contain duplicates.
#[derive(Clone, Copy, Debug)]
pub struct Touches {
    items: [Contact; MAX_TOUCHES],
    len: usize,
}

impl Touches {
    fn push(&mut self, contact: Contact) {
        self.items[self.len] = contact;
        self.len += 1;
    }
}

impl Deref for Touches {
    type Target = [Contact];
    fn deref(&self) -> &[Contact] {
        &self.items[..self.len]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MoveResult {
    pub ground: Option<Contact>,
    /// 0 dry, 1 feet, 2 waist, 3 eyes.
    pub water_level: u8,
    pub water_type: Contents,
    pub touches: Touches,
}

/// Advances `state` by one command.
pub fn player_move(
    state: &mut PlayerState,
    cmd: &UserCmd,
    vars: &MoveVars,
    scene: &Scene,
) -> MoveResult {
    let (forward, right) = angle_vectors(state.angles);
    let mut mover = Mover {
        state,
        cmd,
        vars,
        scene,
        frame_time: (cmd.msec as f64 * 0.001) as f32,
        forward,
        right,
        result: MoveResult {
            ground: None,
            water_level: 0,
            water_type: Contents::EMPTY,
            touches: Touches {
                items: [Contact::World; MAX_TOUCHES],
                len: 0,
            },
        },
    };
    if mover.state.spectator {
        mover.spectator_move();
    } else {
        mover.walk_or_swim();
    }
    mover.result
}

struct Mover<'a> {
    state: &'a mut PlayerState,
    cmd: &'a UserCmd,
    vars: &'a MoveVars,
    scene: &'a Scene<'a>,
    frame_time: f32,
    forward: Vec3,
    right: Vec3,
    result: MoveResult,
}

fn too_steep(normal: Vec3) -> bool {
    (normal[2] as f64) < MIN_GROUND_NORMAL
}

fn clip_velocity(velocity: Vec3, normal: Vec3) -> Vec3 {
    let clipped = velocity - normal * velocity.dot(normal);
    Vec3(clipped.0.map(|v| {
        if (v as f64) > -STOP_EPSILON && (v as f64) < STOP_EPSILON {
            0.0
        } else {
            v
        }
    }))
}

impl Mover<'_> {
    fn walk_or_swim(&mut self) {
        self.nudge_position();
        self.state.angles = self.cmd.angles;
        self.categorize_position();

        if self.result.water_level == 2 {
            self.check_water_jump();
        }
        if self.state.velocity[2] < 0.0 {
            self.state.water_jump_time = 0.0;
        }

        // Jumping leaves the ground before friction applies. Bunny hopping
        // keeps its speed because of this order.
        if self.cmd.buttons & BUTTON_JUMP != 0 {
            self.jump();
        } else {
            self.state.old_buttons &= !BUTTON_JUMP;
        }
        self.friction();

        if self.result.water_level >= 2 {
            self.water_move();
        } else {
            self.air_move();
        }
        self.categorize_position();
    }

    /// Network coordinates are cut to 1/8 unit, which can put the player
    /// slightly inside a solid.
    fn nudge_position(&mut self) {
        const OFFSETS: [f32; 3] = [0.0, -0.125, 0.125];
        let base = self.state.origin;
        for z in OFFSETS {
            for x in OFFSETS {
                for y in OFFSETS {
                    let candidate = base + Vec3::new(x, y, z);
                    if self.scene.player_fits(candidate) {
                        self.state.origin = candidate;
                        return;
                    }
                }
            }
        }
    }

    fn categorize_position(&mut self) {
        let origin = self.state.origin;

        if self.state.velocity[2] > 180.0 {
            self.result.ground = None;
        } else {
            let below = Vec3::new(origin[0], origin[1], origin[2] - 1.0);
            let tr = self.scene.trace_player(origin, below);
            self.result.ground = if too_steep(tr.trace.normal) {
                None
            } else {
                tr.contact
            };
            if self.result.ground.is_some() {
                self.state.water_jump_time = 0.0;
                if !tr.is_stuck() {
                    self.state.origin = tr.trace.end;
                }
            }
            if let Some(contact @ Contact::Entity(_)) = tr.contact {
                self.result.touches.push(contact);
            }
        }

        self.result.water_level = 0;
        self.result.water_type = Contents::EMPTY;
        let feet = self.state.origin[2];
        let probes = [
            feet + PLAYER_MINS[2] + 1.0,
            feet + (PLAYER_MINS[2] + PLAYER_MAXS[2]) * 0.5,
            feet + 22.0,
        ];
        for (level, z) in (1..).zip(probes) {
            let contents = self
                .scene
                .point_contents(Vec3::new(origin[0], origin[1], z));
            if !contents.is_liquid() {
                break;
            }
            if level == 1 {
                self.result.water_type = contents;
            }
            self.result.water_level = level;
        }
    }

    fn jump(&mut self) {
        let state = &mut *self.state;
        if state.dead {
            state.old_buttons |= BUTTON_JUMP;
            return;
        }
        if state.water_jump_time != 0.0 {
            state.water_jump_time -= self.frame_time;
            if state.water_jump_time < 0.0 {
                state.water_jump_time = 0.0;
            }
            return;
        }
        if self.result.water_level >= 2 {
            self.result.ground = None;
            state.velocity[2] = match self.result.water_type {
                Contents::WATER => 100.0,
                Contents::SLIME => 80.0,
                _ => 50.0,
            };
            return;
        }
        if self.result.ground.is_none() || state.old_buttons & BUTTON_JUMP != 0 {
            return;
        }
        self.result.ground = None;
        state.velocity[2] += 270.0;
        state.old_buttons |= BUTTON_JUMP;
    }

    /// Hops out of the water when swimming against a low ledge.
    fn check_water_jump(&mut self) {
        if self.state.water_jump_time != 0.0 || self.state.velocity[2] < -180.0 {
            return;
        }
        let (flat_forward, _) = Vec3::new(self.forward[0], self.forward[1], 0.0).normalize();
        let mut spot = self.state.origin + flat_forward * 24.0;
        spot[2] += 8.0;
        if self.scene.point_contents(spot) != Contents::SOLID {
            return;
        }
        spot[2] += 24.0;
        if self.scene.point_contents(spot) != Contents::EMPTY {
            return;
        }
        self.state.velocity = flat_forward * 50.0;
        self.state.velocity[2] = 310.0;
        self.state.water_jump_time = 2.0;
        self.state.old_buttons |= BUTTON_JUMP;
    }

    fn friction(&mut self) {
        if self.state.water_jump_time != 0.0 {
            return;
        }
        let velocity = self.state.velocity;
        let speed = velocity.length();
        if speed < 1.0 {
            self.state.velocity[0] = 0.0;
            self.state.velocity[1] = 0.0;
            return;
        }

        let mut friction = self.vars.friction;
        if self.result.ground.is_some() {
            let origin = self.state.origin;
            let start = Vec3::new(
                origin[0] + velocity[0] / speed * 16.0,
                origin[1] + velocity[1] / speed * 16.0,
                origin[2] + PLAYER_MINS[2],
            );
            let stop = Vec3::new(start[0], start[1], start[2] - 34.0);
            // Brake harder at the edge of a dropoff.
            if self.scene.trace_player(start, stop).trace.fraction == 1.0 {
                friction *= 2.0;
            }
        }

        let drop = if self.result.water_level >= 2 {
            speed * self.vars.water_friction * self.result.water_level as f32 * self.frame_time
        } else if self.result.ground.is_some() {
            speed.max(self.vars.stop_speed) * friction * self.frame_time
        } else {
            0.0
        };
        self.state.velocity = velocity * ((speed - drop).max(0.0) / speed);
    }

    fn ground_accelerate(&mut self, wish_dir: Vec3, wish_speed: f32, accel: f32) {
        if self.state.dead || self.state.water_jump_time != 0.0 {
            return;
        }
        let add_speed = wish_speed - self.state.velocity.dot(wish_dir);
        if add_speed <= 0.0 {
            return;
        }
        // air_accelerate multiplies in a different order, which rounds differently.
        let accel_speed = (accel * self.frame_time * wish_speed).min(add_speed);
        self.state.velocity = self.state.velocity + wish_dir * accel_speed;
    }

    /// Air steering: the cap is 30 but the rate still uses the full wish
    /// speed. Turning keeps the projection small, so speed can keep growing.
    fn air_accelerate(&mut self, wish_dir: Vec3, wish_speed: f32, accel: f32) {
        if self.state.dead || self.state.water_jump_time != 0.0 {
            return;
        }
        let add_speed = wish_speed.min(30.0) - self.state.velocity.dot(wish_dir);
        if add_speed <= 0.0 {
            return;
        }
        let accel_speed = (accel * wish_speed * self.frame_time).min(add_speed);
        self.state.velocity = self.state.velocity + wish_dir * accel_speed;
    }

    fn wish_velocity(&self) -> Vec3 {
        self.forward * self.cmd.forward_move as f32 + self.right * self.cmd.side_move as f32
    }

    fn water_move(&mut self) {
        let mut wish_velocity = self.wish_velocity();
        let cmd = self.cmd;
        if cmd.forward_move == 0 && cmd.side_move == 0 && cmd.up_move == 0 {
            wish_velocity[2] -= 60.0;
        } else {
            wish_velocity[2] += cmd.up_move as f32;
        }
        let (wish_dir, wish_speed) = wish_velocity.normalize();
        let wish_speed = (wish_speed.min(self.vars.max_speed) as f64 * 0.7) as f32;
        self.ground_accelerate(wish_dir, wish_speed, self.vars.water_accelerate);

        // Assume a stair or slope and press down from step height above.
        let dest = self.state.origin + self.state.velocity * self.frame_time;
        let mut start = dest;
        start[2] += STEP_SIZE + 1.0;
        let tr = self.scene.trace_player(start, dest);
        if !tr.is_stuck() {
            self.state.origin = tr.trace.end;
            return;
        }
        self.slide_move();
    }

    fn air_move(&mut self) {
        self.forward[2] = 0.0;
        self.right[2] = 0.0;
        self.forward = self.forward.normalize().0;
        self.right = self.right.normalize().0;

        let mut wish_velocity = self.wish_velocity();
        wish_velocity[2] = 0.0;
        let (wish_dir, wish_speed) = wish_velocity.normalize();
        let wish_speed = wish_speed.min(self.vars.max_speed);
        let gravity = self.vars.ent_gravity * self.vars.gravity * self.frame_time;

        if self.result.ground.is_some() {
            self.state.velocity[2] = 0.0;
            self.ground_accelerate(wish_dir, wish_speed, self.vars.accelerate);
            self.state.velocity[2] -= gravity;
            self.ground_move();
        } else {
            self.air_accelerate(wish_dir, wish_speed, self.vars.accelerate);
            self.state.velocity[2] -= gravity;
            self.slide_move();
        }
    }

    fn ground_move(&mut self) {
        self.state.velocity[2] = 0.0;
        if self.state.velocity == Vec3::ZERO {
            return;
        }
        let original = self.state.origin;
        let original_velocity = self.state.velocity;

        let dest = Vec3::new(
            original[0] + original_velocity[0] * self.frame_time,
            original[1] + original_velocity[1] * self.frame_time,
            original[2],
        );
        let tr = self.scene.trace_player(original, dest);
        if tr.trace.fraction == 1.0 {
            self.state.origin = tr.trace.end;
            return;
        }

        // Slide along the floor and again from step height, then keep
        // whichever got farther.
        self.slide_move();
        let down = self.state.origin;
        let down_velocity = self.state.velocity;

        self.state.origin = original;
        self.state.velocity = original_velocity;
        self.move_vertically(STEP_SIZE);
        self.slide_move();
        let landing = self.move_vertically(-STEP_SIZE);

        let distance = |p: Vec3| {
            let (dx, dy) = (p[0] - original[0], p[1] - original[1]);
            dx * dx + dy * dy
        };
        if too_steep(landing.trace.normal) || distance(down) > distance(self.state.origin) {
            self.state.origin = down;
            self.state.velocity = down_velocity;
        } else {
            self.state.velocity[2] = down_velocity[2];
        }
    }

    fn move_vertically(&mut self, dz: f32) -> PlayerTrace {
        let mut dest = self.state.origin;
        dest[2] += dz;
        let tr = self.scene.trace_player(self.state.origin, dest);
        if !tr.is_stuck() {
            self.state.origin = tr.trace.end;
        }
        tr
    }

    /// Moves by the current velocity, sliding along every plane hit.
    fn slide_move(&mut self) {
        let original_velocity = self.state.velocity;
        let mut planes = [Vec3::ZERO; MAX_CLIP_PLANES];
        let mut num_planes = 0;
        let mut time_left = self.frame_time;

        for _ in 0..MAX_BUMPS {
            let end = self.state.origin + self.state.velocity * time_left;
            let tr = self.scene.trace_player(self.state.origin, end);
            if tr.is_stuck() {
                self.state.velocity = Vec3::ZERO;
                return;
            }
            if tr.trace.fraction > 0.0 {
                self.state.origin = tr.trace.end;
                num_planes = 0;
            }
            let Some(contact) = tr.contact else {
                break;
            };
            self.result.touches.push(contact);
            time_left -= time_left * tr.trace.fraction;

            planes[num_planes] = tr.trace.normal;
            num_planes += 1;
            let planes = &planes[..num_planes];

            let along_plane = planes.iter().enumerate().find_map(|(i, &plane)| {
                let velocity = clip_velocity(original_velocity, plane);
                let clear = planes
                    .iter()
                    .enumerate()
                    .all(|(j, &other)| j == i || velocity.dot(other) >= 0.0);
                clear.then_some(velocity)
            });
            self.state.velocity = match (along_plane, planes) {
                (Some(velocity), _) => velocity,
                (None, &[first, second]) => {
                    let crease = first.cross(second);
                    let velocity = clip_velocity(original_velocity, second);
                    crease * crease.dot(velocity)
                }
                (None, _) => {
                    self.state.velocity = Vec3::ZERO;
                    break;
                }
            };

            // Turning back would oscillate in sloping corners.
            if self.state.velocity.dot(original_velocity) <= 0.0 {
                self.state.velocity = Vec3::ZERO;
                break;
            }
        }

        if self.state.water_jump_time != 0.0 {
            self.state.velocity = original_velocity;
        }
    }

    fn spectator_move(&mut self) {
        let speed = self.state.velocity.length();
        if speed < 1.0 {
            self.state.velocity = Vec3::ZERO;
        } else {
            let friction = self.vars.friction * 1.5;
            let drop = speed.max(self.vars.stop_speed) * friction * self.frame_time;
            self.state.velocity = self.state.velocity * ((speed - drop).max(0.0) / speed);
        }

        self.forward = self.forward.normalize().0;
        self.right = self.right.normalize().0;
        let mut wish_velocity = self.wish_velocity();
        wish_velocity[2] += self.cmd.up_move as f32;
        let (wish_dir, wish_speed) = wish_velocity.normalize();
        let wish_speed = wish_speed.min(self.vars.spectator_max_speed);

        let add_speed = wish_speed - self.state.velocity.dot(wish_dir);
        // Without input this also skips the position update, so spectators
        // stop dead instead of coasting.
        if add_speed <= 0.0 {
            return;
        }
        let accel_speed = (self.vars.accelerate * self.frame_time * wish_speed).min(add_speed);
        self.state.velocity = self.state.velocity + wish_dir * accel_speed;
        self.state.origin = self.state.origin + self.state.velocity * self.frame_time;
    }
}
