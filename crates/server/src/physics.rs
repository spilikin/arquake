//! Movement of everything except players.
//!
//! Derived from QuakeWorld's sv_phys.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

use pmove::{Contents, Vec3};

use crate::entity::{flag, movetype, solid};
use crate::world::{Clip, Hit};
use crate::{Dialect, Ent, PLAYER, Result, Server, WORLD};

const MAX_VELOCITY: f32 = 2000.0;
const STOP_EPSILON: f32 = 0.1;
/// Steepest surface that things can lie on, as the Z of its normal.
const MIN_GROUND_NORMAL: f32 = 0.7;
/// Bouncing things come to rest below this speed.
const MIN_BOUNCE_SPEED: f32 = 60.0;
const MAX_BUMPS: usize = 4;
/// A missile moves this far ahead in the frame it is fired.
const NEW_MISSILE_TIME: f64 = 0.05;
/// Smaller corrections by QuakeC do not carry riders along.
const MIN_SNAP: f32 = 1.0 / 64.0;

fn clip_velocity(velocity: Vec3, normal: Vec3, bounce: f32) -> Vec3 {
    let clipped = velocity - normal * (velocity.dot(normal) * bounce);
    Vec3(
        clipped
            .0
            .map(|v| if v.abs() < STOP_EPSILON { 0.0 } else { v }),
    )
}

impl Server {
    /// Moves everything by one step. The caller has set the step length.
    pub(crate) fn run_entities(
        &mut self,
        run_player: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.tick += 1;
        self.set_global_num(self.globals.frametime, self.frame_time as f32);
        self.call_with(self.vm.global(self.globals.StartFrame), WORLD, WORLD)?;

        let retouch = self.global_num(self.globals.force_retouch);
        let mut run_player = Some(run_player);
        let mut ent = WORLD;
        while ent < self.entities.len() {
            if !self.is_free(ent) {
                if retouch != 0.0 {
                    self.link(ent, true)?;
                }
                if ent != PLAYER {
                    self.run_entity(ent)?;
                    self.run_new_missile()?;
                } else if let Some(run) = run_player.take() {
                    run(self)?;
                }
            }
            ent += 1;
        }
        if retouch != 0.0 {
            self.set_global_num(self.globals.force_retouch, retouch - 1.0);
        }
        self.time += self.frame_time;
        Ok(())
    }

    fn run_entity(&mut self, ent: Ent) -> Result<()> {
        if self.is_free(ent) || self.entities[ent].tick == self.tick {
            return Ok(());
        }
        self.entities[ent].tick = self.tick;
        match self.movetype(ent) {
            movetype::PUSH => self.run_pusher(ent),
            movetype::NOCLIP => self.run_noclip(ent),
            movetype::STEP => self.run_step(ent),
            movetype::TOSS | movetype::BOUNCE | movetype::FLY | movetype::FLY_MISSILE => {
                self.run_toss(ent)
            }
            _ => self.think(ent).map(drop),
        }
    }

    /// QuakeWorld's program asks for missiles to start at once.
    pub(crate) fn run_new_missile(&mut self) -> Result<()> {
        let Some(global) = self.globals.newmis else {
            return Ok(());
        };
        let missile = self.vm.global(global) as Ent;
        if missile == WORLD || missile >= self.entities.len() {
            return Ok(());
        }
        self.vm.set_global(global, 0);
        let frame_time = std::mem::replace(&mut self.frame_time, NEW_MISSILE_TIME);
        let result = self.run_entity(missile);
        self.frame_time = frame_time;
        result
    }

    /// Calls the think function if its time has come. Returns whether the
    /// entity still exists.
    pub(crate) fn think(&mut self, ent: Ent) -> Result<bool> {
        loop {
            let next = f64::from(self.num(ent, self.fields.nextthink));
            if next <= 0.0 || next > self.time + self.frame_time {
                return Ok(true);
            }
            self.set_num(ent, self.fields.nextthink, 0.0);
            let time = self.time;
            self.time = next.max(time);
            let think = self.vm.field(ent, self.fields.think);
            let result = self.call_with(think, ent, WORLD);
            self.time = time;
            result?;
            if self.is_free(ent) {
                return Ok(false);
            }
            // Quake's own program can ask to think again at the same time.
            if self.dialect == Dialect::Quake {
                return Ok(true);
            }
        }
    }

    pub(crate) fn limit_velocity(&mut self, ent: Ent) {
        for field in [self.fields.velocity, self.fields.origin] {
            let finite = self.vec(ent, field).0;
            let finite = finite.map(|v| if v.is_nan() { 0.0 } else { v });
            self.set_vec(ent, field, Vec3(finite));
        }
        let velocity = self.vec(ent, self.fields.velocity).0;
        let limited = velocity.map(|v| v.clamp(-MAX_VELOCITY, MAX_VELOCITY));
        self.set_vec(ent, self.fields.velocity, Vec3(limited));
    }

    fn add_gravity(&mut self, ent: Ent) {
        // Quake lets map makers change the gravity of single entities.
        let own = match (self.dialect, self.fields.gravity) {
            (Dialect::Quake, Some(field)) => self.num(ent, field),
            _ => 0.0,
        };
        let scale = if own == 0.0 { 1.0 } else { own };
        let fall = scale * self.cvar("sv_gravity") * self.frame_time as f32;
        let z = self.fields.velocity + 2;
        self.set_num(ent, z, self.num(ent, z) - fall);
    }

    fn turn(&mut self, ent: Ent) {
        let turn = self.vec(ent, self.fields.avelocity) * self.frame_time as f32;
        let angles = self.vec(ent, self.fields.angles) + turn;
        self.set_vec(ent, self.fields.angles, angles);
    }

    fn run_noclip(&mut self, ent: Ent) -> Result<()> {
        if !self.think(ent)? {
            return Ok(());
        }
        self.turn(ent);
        let velocity = self.vec(ent, self.fields.velocity);
        let origin = self.vec(ent, self.fields.origin) + velocity * self.frame_time as f32;
        self.set_vec(ent, self.fields.origin, origin);
        self.link(ent, false)
    }

    fn set_ground(&mut self, ent: Ent, ground: Ent) {
        self.set_flag(ent, flag::ON_GROUND, true);
        self.set_link_to(ent, self.fields.groundentity, ground);
    }

    /// Things that fall, fly or bounce.
    fn run_toss(&mut self, ent: Ent) -> Result<()> {
        if !self.think(ent)? {
            return Ok(());
        }
        let kind = self.movetype(ent);
        if self.num(ent, self.fields.velocity + 2) > 0.0 {
            self.set_flag(ent, flag::ON_GROUND, false);
        }
        if self.has_flag(ent, flag::ON_GROUND) {
            return Ok(());
        }
        self.limit_velocity(ent);
        if !matches!(kind, movetype::FLY | movetype::FLY_MISSILE) {
            self.add_gravity(ent);
        }
        self.turn(ent);
        let step = self.vec(ent, self.fields.velocity) * self.frame_time as f32;
        let hit = self.push_entity(ent, step)?;
        if hit.trace.fraction == 1.0 || self.is_free(ent) {
            return Ok(());
        }

        let bounce = if kind == movetype::BOUNCE { 1.5 } else { 1.0 };
        let velocity = self.vec(ent, self.fields.velocity);
        let velocity = clip_velocity(velocity, hit.trace.normal, bounce);
        self.set_vec(ent, self.fields.velocity, velocity);
        let rests = velocity[2] < MIN_BOUNCE_SPEED || kind != movetype::BOUNCE;
        if hit.trace.normal[2] > MIN_GROUND_NORMAL && rests {
            self.set_ground(ent, hit.ent.unwrap_or(WORLD));
            self.set_vec(ent, self.fields.velocity, Vec3::ZERO);
            self.set_vec(ent, self.fields.avelocity, Vec3::ZERO);
        }
        self.check_water(ent);
        Ok(())
    }

    fn push_entity(&mut self, ent: Ent, step: Vec3) -> Result<Hit> {
        let origin = self.vec(ent, self.fields.origin);
        let clip = if self.movetype(ent) == movetype::FLY_MISSILE {
            Clip::Missile
        } else if matches!(self.solid(ent), solid::TRIGGER | solid::NOT) {
            Clip::MapOnly
        } else {
            Clip::Everything
        };
        let hit = self.trace_own(ent, origin, origin + step, clip);
        self.set_vec(ent, self.fields.origin, hit.trace.end);
        self.link(ent, true)?;
        if let Some(other) = hit.ent {
            self.impact(ent, other)?;
        }
        Ok(hit)
    }

    fn check_water(&mut self, ent: Ent) {
        let contents = self.contents(self.vec(ent, self.fields.origin));
        let just_spawned = self.num(ent, self.fields.watertype) == 0.0;
        let (kind, level) = if just_spawned || contents.0 <= Contents::WATER.0 {
            (contents, 1.0)
        } else {
            (Contents::EMPTY, contents.0 as f32)
        };
        self.set_num(ent, self.fields.watertype, kind.0 as f32);
        self.set_num(ent, self.fields.waterlevel, level);
    }

    /// Monsters fall here. They walk from their think functions.
    fn run_step(&mut self, ent: Ent) -> Result<()> {
        if !self.has_flag(ent, flag::ON_GROUND | flag::FLY | flag::SWIM) {
            self.add_gravity(ent);
            self.limit_velocity(ent);
            self.fly_move(ent)?;
            self.link(ent, true)?;
        }
        if !self.is_free(ent) && self.think(ent)? {
            self.check_water(ent);
        }
        Ok(())
    }

    /// Moves along the velocity and slides along whatever is in the way.
    fn fly_move(&mut self, ent: Ent) -> Result<()> {
        let first = self.vec(ent, self.fields.velocity);
        let mut original = first;
        let mut planes: Vec<Vec3> = Vec::new();
        let mut time_left = self.frame_time as f32;
        for _ in 0..MAX_BUMPS {
            let origin = self.vec(ent, self.fields.origin);
            let velocity = self.vec(ent, self.fields.velocity);
            let end = origin + velocity * time_left;
            let hit = self.trace_own(ent, origin, end, Clip::Everything);
            if hit.trace.all_solid {
                self.set_vec(ent, self.fields.velocity, Vec3::ZERO);
                return Ok(());
            }
            if hit.trace.fraction > 0.0 {
                self.set_vec(ent, self.fields.origin, hit.trace.end);
                original = velocity;
                planes.clear();
            }
            let Some(other) = hit.ent.filter(|_| hit.trace.fraction < 1.0) else {
                break;
            };
            if hit.trace.normal[2] > MIN_GROUND_NORMAL && self.solid(other) == solid::BSP {
                self.set_ground(ent, other);
            }
            self.impact(ent, other)?;
            if self.is_free(ent) {
                break;
            }
            time_left -= time_left * hit.trace.fraction;
            planes.push(hit.trace.normal);

            let along_one = planes.iter().enumerate().find_map(|(i, &plane)| {
                let slid = clip_velocity(original, plane, 1.0);
                let mut others = planes.iter().enumerate().filter(|&(j, _)| j != i);
                others.all(|(_, &p)| slid.dot(p) >= 0.0).then_some(slid)
            });
            let slid = match (along_one, &planes[..]) {
                (Some(slid), _) => slid,
                (None, &[a, b]) => {
                    let crease = a.cross(b);
                    crease * crease.dot(self.vec(ent, self.fields.velocity))
                }
                _ => Vec3::ZERO,
            };
            // Never go back, or things would shake in corners.
            let blocked = slid.dot(first) <= 0.0;
            let slid = if blocked { Vec3::ZERO } else { slid };
            self.set_vec(ent, self.fields.velocity, slid);
            if blocked {
                break;
            }
        }
        Ok(())
    }

    /// Doors, lifts and trains. They have their own clock, which stops while
    /// something blocks them.
    fn run_pusher(&mut self, ent: Ent) -> Result<()> {
        let start = self.num(ent, self.fields.ltime);
        let next = self.num(ent, self.fields.nextthink);
        let frame_time = self.frame_time as f32;
        let move_time = if next < start + frame_time {
            (next - start).max(0.0)
        } else {
            frame_time
        };
        if move_time != 0.0 {
            let step = self.vec(ent, self.fields.velocity) * move_time;
            if step == Vec3::ZERO || self.push(ent, step)? {
                self.set_num(ent, self.fields.ltime, start + move_time);
            }
        }
        if next > start && next <= self.num(ent, self.fields.ltime) {
            let before = self.vec(ent, self.fields.origin);
            self.set_num(ent, self.fields.nextthink, 0.0);
            self.call_with(self.vm.field(ent, self.fields.think), ent, WORLD)?;
            if self.is_free(ent) {
                return Ok(());
            }
            // QuakeC puts movers exactly on their target. Riders come along.
            let snap = self.vec(ent, self.fields.origin) - before;
            if snap.length() > MIN_SNAP {
                self.set_vec(ent, self.fields.origin, before);
                self.push(ent, snap)?;
            }
        }
        Ok(())
    }

    /// Moves a pusher with everything on it and in its way. Returns false if
    /// something could not make room, in which case nothing moves.
    fn push(&mut self, pusher: Ent, step: Vec3) -> Result<bool> {
        let mins = self.vec(pusher, self.fields.absmin) + step;
        let maxs = self.vec(pusher, self.fields.absmax) + step;
        let start = self.vec(pusher, self.fields.origin);
        self.set_vec(pusher, self.fields.origin, start + step);
        self.link(pusher, false)?;

        let mut moved: Vec<(Ent, Vec3)> = Vec::new();
        for ent in 1..self.entities.len() {
            if self.is_free(ent)
                || matches!(
                    self.movetype(ent),
                    movetype::PUSH | movetype::NONE | movetype::NOCLIP
                )
            {
                continue;
            }
            // Things already stuck in something else stay where they are.
            self.set_num(pusher, self.fields.solid, solid::NOT as f32);
            let stuck = self.is_stuck(ent);
            self.set_num(pusher, self.fields.solid, solid::BSP as f32);
            if stuck {
                continue;
            }
            let rides = self.has_flag(ent, flag::ON_GROUND)
                && self.link_to(ent, self.fields.groundentity) == pusher;
            if !rides {
                let (low, high) = (
                    self.vec(ent, self.fields.absmin),
                    self.vec(ent, self.fields.absmax),
                );
                let apart = (0..3).any(|i| low[i] >= maxs[i] || high[i] <= mins[i]);
                if apart || !self.is_stuck(ent) {
                    continue;
                }
            }

            let origin = self.vec(ent, self.fields.origin);
            self.set_vec(ent, self.fields.origin, origin + step);
            if !self.is_stuck(ent) {
                moved.push((ent, origin));
                self.link(ent, false)?;
                continue;
            }
            self.set_vec(ent, self.fields.origin, origin);
            if !self.is_stuck(ent) {
                continue;
            }

            if self.num(ent, self.fields.mins) == self.num(ent, self.fields.maxs) {
                self.link(ent, false)?;
                continue;
            }
            if matches!(self.solid(ent), solid::NOT | solid::TRIGGER) {
                // Corpses get squashed flat.
                let flat = Vec3::new(0.0, 0.0, self.num(ent, self.fields.mins + 2));
                self.set_vec(ent, self.fields.mins, flat);
                self.set_vec(ent, self.fields.maxs, flat);
                self.link(ent, false)?;
                continue;
            }

            self.set_vec(pusher, self.fields.origin, start);
            self.link(pusher, false)?;
            let blocked = self.vm.field(pusher, self.fields.blocked);
            if blocked != 0 {
                self.call_with(blocked, pusher, ent)?;
            }
            for (ent, origin) in moved {
                if !self.is_free(ent) {
                    self.set_vec(ent, self.fields.origin, origin);
                    self.link(ent, false)?;
                }
            }
            return Ok(false);
        }
        Ok(true)
    }
}
