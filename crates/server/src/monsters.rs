//! How monsters walk and whom they see.
//!
//! Derived from QuakeWorld's sv_move.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

use pmove::{Contents, Vec3};

use crate::entity::flag;
use crate::world::Clip;
use crate::{Ent, Result, Server, WORLD};

const STEP_SIZE: f32 = 18.0;
/// How often the visible area of a player is computed. With several players,
/// each gets a turn.
const SIGHT_INTERVAL: f64 = 0.1;

/// Parts of the map that a player can see.
#[derive(Default)]
pub(crate) struct Sight {
    pub checked_at: f64,
    pub player: Ent,
    /// Per leaf. Empty means everything.
    pub visible: Vec<bool>,
}

/// Cuts an angle to the precision of the network protocol. Monsters turn in
/// the same steps as in the original this way.
pub(crate) fn wrap_angle(angle: f32) -> f32 {
    (360.0 / 65536.0) * ((angle * (65536.0 / 360.0)) as i32 & 65535) as f32
}

fn direction(yaw: f32) -> Vec3 {
    let yaw = f64::from(yaw).to_radians();
    Vec3::new(yaw.cos() as f32, yaw.sin() as f32, 0.0)
}

impl Server {
    /// Whether all corners stand on something that is not much lower than the
    /// middle.
    pub(crate) fn has_footing(&self, ent: Ent) -> bool {
        let origin = self.vec(ent, self.fields.origin);
        let mins = origin + self.vec(ent, self.fields.mins);
        let maxs = origin + self.vec(ent, self.fields.maxs);
        let corners = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(x, y)| {
            let pick = |high: i32, i: usize| if high == 1 { maxs[i] } else { mins[i] };
            Vec3::new(pick(x, 0), pick(y, 1), mins[2])
        });
        let below = Vec3::new(0.0, 0.0, 1.0);
        if corners
            .iter()
            .all(|&corner| self.contents(corner - below) == Contents::SOLID)
        {
            return true;
        }

        let floor = |p: Vec3| {
            let end = p - Vec3::new(0.0, 0.0, 2.0 * STEP_SIZE);
            let zero = Vec3::ZERO;
            let trace = self.trace(p, zero, zero, end, Clip::MapOnly, ent).trace;
            (trace.fraction < 1.0).then_some(trace.end[2])
        };
        let mut middle = (mins + maxs) * 0.5;
        middle[2] = mins[2];
        floor(middle).is_some_and(|middle| {
            let mut corners = corners.iter();
            corners.all(|&corner| floor(corner).is_some_and(|z| middle - z <= STEP_SIZE))
        })
    }

    /// Takes one step if there is ground to stand on. Returns whether it did.
    pub(crate) fn step(&mut self, ent: Ent, step: Vec3, relink: bool) -> Result<bool> {
        let origin = self.vec(ent, self.fields.origin);
        if self.has_flag(ent, flag::SWIM | flag::FLY) {
            return self.step_in_the_air(ent, origin, step, relink);
        }

        let up = Vec3::new(0.0, 0.0, STEP_SIZE);
        let mut start = origin + step + up;
        let end = start - up * 2.0;
        let mut hit = self.trace_own(ent, start, end, Clip::Everything);
        if hit.trace.all_solid {
            return Ok(false);
        }
        if hit.trace.start_solid {
            start = start - up;
            hit = self.trace_own(ent, start, end, Clip::Everything);
            if hit.trace.all_solid || hit.trace.start_solid {
                return Ok(false);
            }
        }
        let partly_grounded = self.has_flag(ent, flag::PARTIAL_GROUND);
        if hit.trace.fraction == 1.0 {
            // Monsters do not walk off ledges, unless the floor is gone.
            if partly_grounded {
                self.set_vec(ent, self.fields.origin, origin + step);
                if relink {
                    self.link(ent, true)?;
                }
                self.set_flag(ent, flag::ON_GROUND, false);
            }
            return Ok(partly_grounded);
        }

        self.set_vec(ent, self.fields.origin, hit.trace.end);
        if self.has_footing(ent) {
            self.set_flag(ent, flag::PARTIAL_GROUND, false);
            self.set_link_to(ent, self.fields.groundentity, hit.ent.unwrap_or(WORLD));
        } else if !partly_grounded {
            self.set_vec(ent, self.fields.origin, origin);
            return Ok(false);
        }
        if relink {
            self.link(ent, true)?;
        }
        Ok(true)
    }

    fn step_in_the_air(
        &mut self,
        ent: Ent,
        origin: Vec3,
        step: Vec3,
        relink: bool,
    ) -> Result<bool> {
        let enemy = self.link_to(ent, self.fields.enemy);
        let above = origin[2] - self.num(enemy, self.fields.origin + 2);
        let mut toward_enemy = 0.0;
        if above > 40.0 {
            toward_enemy -= 8.0;
        }
        if above < 30.0 {
            toward_enemy += 8.0;
        }
        let climbs: &[f32] = if enemy == WORLD {
            &[0.0]
        } else {
            &[toward_enemy, 0.0]
        };
        for &climb in climbs {
            let end = origin + step + Vec3::new(0.0, 0.0, climb);
            let trace = self.trace_own(ent, origin, end, Clip::Everything).trace;
            if trace.fraction == 1.0 {
                if self.has_flag(ent, flag::SWIM) && self.contents(trace.end) == Contents::EMPTY {
                    return Ok(false);
                }
                self.set_vec(ent, self.fields.origin, trace.end);
                if relink {
                    self.link(ent, true)?;
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Turns toward `ideal_yaw` as fast as `yaw_speed` allows.
    pub(crate) fn change_yaw(&mut self, ent: Ent) {
        let current = wrap_angle(self.num(ent, self.fields.angles + 1));
        let ideal = self.num(ent, self.fields.ideal_yaw);
        let speed = self.num(ent, self.fields.yaw_speed);
        let mut turn = ideal - current;
        if turn >= 180.0 {
            turn -= 360.0;
        } else if turn <= -180.0 {
            turn += 360.0;
        }
        let turn = if turn > 0.0 {
            turn.min(speed)
        } else {
            turn.max(-speed)
        };
        if turn != 0.0 {
            self.set_num(ent, self.fields.angles + 1, wrap_angle(current + turn));
        }
    }

    pub(crate) fn walk(&mut self, ent: Ent, yaw: f32, distance: f32) -> Result<bool> {
        if !self.has_flag(ent, flag::ON_GROUND | flag::FLY | flag::SWIM) {
            return Ok(false);
        }
        self.step(ent, direction(yaw) * distance, true)
    }

    fn step_direction(&mut self, ent: Ent, yaw: f32, distance: f32) -> Result<bool> {
        self.set_num(ent, self.fields.ideal_yaw, yaw);
        self.change_yaw(ent);
        let origin = self.vec(ent, self.fields.origin);
        let stepped = self.step(ent, direction(yaw) * distance, false)?;
        if stepped {
            let off = self.num(ent, self.fields.angles + 1) - self.num(ent, self.fields.ideal_yaw);
            if off > 45.0 && off < 315.0 {
                // Turn first, walk later.
                self.set_vec(ent, self.fields.origin, origin);
            }
        }
        self.link(ent, true)?;
        Ok(stepped)
    }

    fn choose_direction(&mut self, ent: Ent, goal: Ent, distance: f32) -> Result<()> {
        let old = wrap_angle(((self.num(ent, self.fields.ideal_yaw) / 45.0) as i32 * 45) as f32);
        let back = wrap_angle(old - 180.0);
        let delta = self.vec(goal, self.fields.origin) - self.vec(ent, self.fields.origin);
        let toward = |delta: f32, positive: f32, negative: f32| {
            if delta > 10.0 {
                Some(positive)
            } else if delta < -10.0 {
                Some(negative)
            } else {
                None
            }
        };
        let mut x = toward(delta[0], 0.0, 180.0);
        let mut y = toward(delta[1], 90.0, 270.0);

        let mut candidates = Vec::new();
        if let (Some(x), Some(y)) = (x, y) {
            // 215 instead of 225 is what the original does.
            candidates.push(match (x == 0.0, y == 90.0) {
                (true, true) => 45.0,
                (true, false) => 315.0,
                (false, true) => 135.0,
                (false, false) => 215.0,
            });
        }
        if self.random() & 1 != 0 || delta[1].abs() as i32 > delta[0].abs() as i32 {
            std::mem::swap(&mut x, &mut y);
        }
        candidates.extend(x);
        candidates.extend(y);
        candidates.retain(|&yaw| yaw != back);
        candidates.push(old);
        let circle = (0..8).map(|i| i as f32 * 45.0).filter(|&yaw| yaw != back);
        if self.random() & 1 != 0 {
            candidates.extend(circle);
        } else {
            candidates.extend(circle.rev());
        }
        candidates.push(back);
        for yaw in candidates {
            if self.step_direction(ent, yaw, distance)? {
                return Ok(());
            }
        }

        self.set_num(ent, self.fields.ideal_yaw, old);
        if !self.has_footing(ent) {
            self.set_flag(ent, flag::PARTIAL_GROUND, true);
        }
        Ok(())
    }

    pub(crate) fn move_to_goal(&mut self, ent: Ent, distance: f32) -> Result<()> {
        if !self.has_flag(ent, flag::ON_GROUND | flag::FLY | flag::SWIM) {
            return Ok(());
        }
        let goal = self.link_to(ent, self.fields.goalentity);
        let close = (0..3).all(|i| {
            let (low, high) = (self.fields.absmin + i, self.fields.absmax + i);
            self.num(goal, low) <= self.num(ent, high) + distance
                && self.num(goal, high) >= self.num(ent, low) - distance
        });
        if close && self.link_to(ent, self.fields.enemy) != WORLD {
            return Ok(());
        }
        let yaw = self.num(ent, self.fields.ideal_yaw);
        if self.random() & 3 == 1 || !self.step_direction(ent, yaw, distance)? {
            self.choose_direction(ent, goal, distance)?;
        }
        Ok(())
    }

    /// A player, if `ent` might be in sight. A cheap test before traces.
    pub(crate) fn visible_player(&mut self, ent: Ent) -> Ent {
        if self.time - self.sight.checked_at >= SIGHT_INTERVAL {
            self.sight = self.look_from_next_player();
        }
        let player = self.sight.player;
        if player == WORLD || !self.can_be_noticed(player) {
            return WORLD;
        }
        let own_leaf = self.map.leaf_at(self.eyes(ent).0);
        let seen = self.sight.visible.get(own_leaf).copied().unwrap_or(true);
        if own_leaf != 0 && seen { player } else { WORLD }
    }

    fn can_be_noticed(&self, player: Ent) -> bool {
        !self.is_free(player)
            && self.num(player, self.fields.health) > 0.0
            && !self.has_flag(player, flag::NO_TARGET)
            && self.has_flag(player, flag::CLIENT)
    }

    fn look_from_next_player(&self) -> Sight {
        let count = self.players.len();
        let mut others = (0..count).map(|i| (self.sight.player + i) % count + 1);
        let player = others.find(|&p| self.can_be_noticed(p)).unwrap_or(WORLD);
        let leaf = self.map.leaf_at(self.eyes(player).0);
        let mut visible = Vec::new();
        if let Some(leafs) = self.map.visible_leafs(leaf) {
            visible = vec![false; self.map.leafs.len()];
            for leaf in leafs {
                visible[leaf] = true;
            }
        }
        Sight {
            checked_at: self.time,
            player,
            visible,
        }
    }

    pub(crate) fn eyes(&self, ent: Ent) -> Vec3 {
        self.vec(ent, self.fields.origin) + self.vec(ent, self.fields.view_ofs)
    }
}
