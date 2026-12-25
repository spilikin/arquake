use pmove::Vec3;

use crate::world::Link;
use crate::{Ent, Server, WORLD};

/// Entity slots, a limit against programs that never stop spawning.
const MAX_ENTITIES: usize = 8192;
/// Slots stay empty for a moment, so that clients do not mix up the old and
/// the new entity.
const REUSE_DELAY: f64 = 0.5;
/// While a map starts, many entities come and go at once.
const START_TIME: f64 = 2.0;

pub(crate) mod solid {
    pub const NOT: i32 = 0;
    pub const TRIGGER: i32 = 1;
    pub const BOX: i32 = 2;
    pub const SLIDE_BOX: i32 = 3;
    pub const BSP: i32 = 4;
}

pub(crate) mod movetype {
    pub const NONE: i32 = 0;
    pub const WALK: i32 = 3;
    pub const STEP: i32 = 4;
    pub const FLY: i32 = 5;
    pub const TOSS: i32 = 6;
    pub const PUSH: i32 = 7;
    pub const NOCLIP: i32 = 8;
    pub const FLY_MISSILE: i32 = 9;
    pub const BOUNCE: i32 = 10;
}

pub(crate) mod flag {
    pub const FLY: i32 = 1;
    pub const SWIM: i32 = 2;
    pub const CLIENT: i32 = 8;
    pub const MONSTER: i32 = 32;
    pub const GOD_MODE: i32 = 64;
    pub const NO_TARGET: i32 = 128;
    pub const ITEM: i32 = 256;
    pub const ON_GROUND: i32 = 512;
    pub const PARTIAL_GROUND: i32 = 1024;
    pub const WATER_JUMP: i32 = 2048;
}

/// What the engine knows about an entity besides its QuakeC fields.
#[derive(Clone, Default)]
pub(crate) struct EntityInfo {
    pub free: bool,
    pub freed_at: f64,
    pub link: Link,
    /// Last step in which the entity moved.
    pub tick: u64,
}

impl Server {
    pub(crate) fn num(&self, ent: Ent, field: usize) -> f32 {
        f32::from_bits(self.vm.field(ent, field))
    }

    pub(crate) fn int(&self, ent: Ent, field: usize) -> i32 {
        self.num(ent, field) as i32
    }

    pub(crate) fn set_num(&mut self, ent: Ent, field: usize, value: f32) {
        self.vm.set_field(ent, field, value.to_bits());
    }

    pub(crate) fn vec(&self, ent: Ent, field: usize) -> Vec3 {
        Vec3([0, 1, 2].map(|i| self.num(ent, field + i)))
    }

    pub(crate) fn set_vec(&mut self, ent: Ent, field: usize, value: Vec3) {
        for i in 0..3 {
            self.set_num(ent, field + i, value[i]);
        }
    }

    /// Entity that a field refers to.
    pub(crate) fn link_to(&self, ent: Ent, field: usize) -> Ent {
        let other = self.vm.field(ent, field) as Ent;
        if other < self.entities.len() {
            other
        } else {
            WORLD
        }
    }

    pub(crate) fn set_link_to(&mut self, ent: Ent, field: usize, other: Ent) {
        self.vm.set_field(ent, field, other as u32);
    }

    pub(crate) fn has_flag(&self, ent: Ent, flags: i32) -> bool {
        self.int(ent, self.fields.flags) & flags != 0
    }

    pub(crate) fn set_flag(&mut self, ent: Ent, flag: i32, on: bool) {
        let flags = self.int(ent, self.fields.flags);
        let flags = if on { flags | flag } else { flags & !flag };
        self.set_num(ent, self.fields.flags, flags as f32);
    }

    pub(crate) fn solid(&self, ent: Ent) -> i32 {
        self.int(ent, self.fields.solid)
    }

    pub(crate) fn movetype(&self, ent: Ent) -> i32 {
        self.int(ent, self.fields.movetype)
    }

    pub(crate) fn is_free(&self, ent: Ent) -> bool {
        self.entities[ent].free
    }

    pub(crate) fn add_entity(&mut self) -> Ent {
        self.entities.push(EntityInfo::default());
        self.vm.add_entity()
    }

    pub(crate) fn allocate(&mut self) -> progs::Result<Ent> {
        let first = self.players.len() + 1;
        let reusable = |info: &EntityInfo| {
            info.free && (info.freed_at < START_TIME || self.time - info.freed_at > REUSE_DELAY)
        };
        let slot = self.entities.iter().skip(first).position(reusable);
        if let Some(slot) = slot {
            let ent = first + slot;
            self.entities[ent] = EntityInfo::default();
            self.vm.clear_entity(ent);
            return Ok(ent);
        }
        if self.entities.len() >= MAX_ENTITIES {
            return Err(progs::Error::new("too many entities"));
        }
        Ok(self.add_entity())
    }

    pub(crate) fn free(&mut self, ent: Ent) {
        self.entities[ent] = EntityInfo {
            free: true,
            freed_at: self.time,
            ..Default::default()
        };
        // Other fields stay readable, because game code may still look.
        let f = &self.fields;
        let cleared = [
            f.model,
            f.takedamage,
            f.modelindex,
            f.colormap,
            f.skin,
            f.frame,
            f.solid,
        ];
        for field in cleared {
            self.vm.set_field(ent, field, 0);
        }
        self.set_vec(ent, self.fields.origin, Vec3::ZERO);
        self.set_vec(ent, self.fields.angles, Vec3::ZERO);
        self.set_num(ent, self.fields.nextthink, -1.0);
    }
}
