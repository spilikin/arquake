use pmove::Vec3;

use crate::entity::{flag, movetype};
use crate::{Ent, PLAYER, Server};

/// What a client needs to draw an entity.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityState {
    /// Stays the same while the entity exists. 0 for decoration, which never
    /// changes.
    pub number: Ent,
    /// Index into [`Server::models`].
    pub model: usize,
    pub origin: Vec3,
    pub angles: Vec3,
    pub frame: usize,
    pub skin: usize,
    /// Walks in steps ten times per second, so clients should smooth it.
    pub steps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerView {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub view_offset: Vec3,
    /// Recoil and pain.
    pub punch: Vec3,
    pub on_ground: bool,
    pub health: i32,
    pub armor: i32,
    pub ammo: i32,
    /// Index into [`Server::models`], 0 for none.
    pub weapon_model: usize,
    pub weapon_frame: usize,
}

/// Results shown at the end of a level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Totals {
    pub seconds: u32,
    pub secrets: [u32; 2],
    pub monsters: [u32; 2],
}

impl Server {
    pub(crate) fn entity_state(&self, ent: Ent) -> EntityState {
        let f = &self.fields;
        EntityState {
            number: ent,
            model: self.num(ent, f.modelindex) as usize,
            origin: self.vec(ent, f.origin),
            angles: self.vec(ent, f.angles),
            frame: self.num(ent, f.frame) as usize,
            skin: self.num(ent, f.skin) as usize,
            steps: self.movetype(ent) == movetype::STEP,
        }
    }

    /// Everything visible except the player.
    pub fn entities(&self) -> impl Iterator<Item = EntityState> {
        let moving = (PLAYER + 1..self.entities.len())
            .filter(|&ent| {
                !self.is_free(ent)
                    && self.num(ent, self.fields.modelindex) != 0.0
                    && !self
                        .vm
                        .string(self.vm.field(ent, self.fields.model))
                        .is_empty()
            })
            .map(|ent| self.entity_state(ent));
        self.statics.iter().cloned().chain(moving)
    }

    pub fn player(&self) -> PlayerView {
        let f = &self.fields;
        let weapon = self.text_of(self.vm.field(PLAYER, f.weaponmodel));
        let weapon = self.models.iter().position(|(name, _)| *name == weapon);
        PlayerView {
            origin: self.vec(PLAYER, f.origin),
            velocity: self.vec(PLAYER, f.velocity),
            view_offset: self.vec(PLAYER, f.view_ofs),
            punch: f
                .punchangle
                .map_or(Vec3::ZERO, |punch| self.vec(PLAYER, punch)),
            on_ground: self.has_flag(PLAYER, flag::ON_GROUND),
            health: self.int(PLAYER, f.health),
            armor: self.int(PLAYER, f.armorvalue),
            ammo: self.int(PLAYER, f.currentammo),
            weapon_model: weapon.unwrap_or(0),
            weapon_frame: self.num(PLAYER, f.weaponframe) as usize,
        }
    }

    pub fn totals(&self) -> Totals {
        let count = |global| self.global_num(global) as u32;
        let g = &self.globals;
        Totals {
            seconds: self.time as u32,
            secrets: [count(g.found_secrets), count(g.total_secrets)],
            monsters: [count(g.killed_monsters), count(g.total_monsters)],
        }
    }
}
