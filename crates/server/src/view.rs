use pmove::Vec3;
use protocol::{EntityState, PlayerView, Totals};

use crate::entity::{flag, movetype, solid};
use crate::{Dialect, Ent, Server};

/// Players a little away from a corner already see what is behind it.
const EYE_MARGIN: Vec3 = Vec3::new(8.0, 8.0, 8.0);
const FIRST_RUNE_BIT: u32 = 28;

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
            effects: self.lights_of(ent),
            colors: self.num(ent, f.colormap) as usize,
            steps: self.movetype(ent) == movetype::STEP,
            is_solid: self.solid(ent) == solid::BSP
                || (self.is_player(ent) && self.solid(ent) == solid::SLIDE_BOX),
            transparency: self.transparency(ent),
        }
    }

    /// Zero in the program's field stands for solid.
    fn transparency(&self, ent: Ent) -> u8 {
        match self.fields.alpha.map(|field| self.num(ent, field)) {
            Some(alpha) if alpha != 0.0 => 255 - (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            _ => 0,
        }
    }

    /// The two games number their colored lights differently.
    fn lights_of(&self, ent: Ent) -> u32 {
        let effects = self.num(ent, self.fields.effects) as u32;
        match self.dialect {
            Dialect::Quake => effects,
            Dialect::QuakeWorld => effects & 0xf | (effects >> 2 & 0x30),
        }
    }

    fn is_shown(&self, ent: Ent) -> bool {
        !self.is_free(ent)
            && self.num(ent, self.fields.modelindex) != 0.0
            && !self
                .vm
                .string(self.vm.field(ent, self.fields.model))
                .is_empty()
    }

    /// Everything visible that can move or change, players included.
    pub fn entities(&self) -> impl Iterator<Item = EntityState> {
        (1..self.entities.len())
            .filter(|&ent| self.is_shown(ent))
            .map(|ent| self.entity_state(ent))
    }

    /// Only what a player might see, without the player.
    pub fn entities_near(&self, player: Ent) -> Vec<EntityState> {
        let eyes = self.eyes(player);
        let (mins, maxs) = (eyes - EYE_MARGIN, eyes + EYE_MARGIN);
        let mut visible = vec![false; self.map.leafs.len()];
        for leaf in self.map.leafs_touching(mins.0, maxs.0) {
            // Leaf 0 is the outside. Whoever flies there sees everything.
            match self.map.visible_leafs(leaf) {
                Some(leafs) => leafs.into_iter().for_each(|leaf| visible[leaf] = true),
                None if leaf != 0 => visible.fill(true),
                None => {}
            }
        }
        if self.map.leaf_at(eyes.0) == 0 {
            visible.fill(true);
        }
        let is_near = |ent: Ent| {
            let mins = self.vec(ent, self.fields.absmin);
            let maxs = self.vec(ent, self.fields.absmax);
            let mut leafs = self.map.leafs_touching(mins.0, maxs.0).into_iter();
            leafs.any(|leaf| visible[leaf])
        };
        (1..self.entities.len())
            .filter(|&ent| ent != player && self.is_shown(ent) && is_near(ent))
            .map(|ent| self.entity_state(ent))
            .collect()
    }

    pub fn player(&self, player: Ent) -> PlayerView {
        let f = &self.fields;
        let weapon = self.text_of(self.vm.field(player, f.weaponmodel));
        let weapon = self.models.iter().position(|(name, _)| *name == weapon);
        let mut items = self.num(player, f.items) as u32;
        if self.dialect == Dialect::Quake {
            // The runes are kept with the server, not with the player.
            items |= (self.global_num(self.globals.serverflags) as u32) << FIRST_RUNE_BIT;
        }
        let vars = self.move_vars(player);
        let state = self.players[player - 1].as_ref();
        let is_flying = state.is_some_and(|p| p.is_flying);
        let stock = [f.ammo_shells, f.ammo_nails, f.ammo_rockets, f.ammo_cells];
        PlayerView {
            origin: self.vec(player, f.origin),
            velocity: self.vec(player, f.velocity),
            view_offset: self.vec(player, f.view_ofs),
            punch: f
                .punchangle
                .map_or(Vec3::ZERO, |punch| self.vec(player, punch)),
            on_ground: self.has_flag(player, flag::ON_GROUND),
            health: self.int(player, f.health),
            armor: self.int(player, f.armorvalue),
            ammo: self.int(player, f.currentammo),
            ammo_stock: stock.map(|field| self.int(player, field)),
            items,
            active_weapon: self.num(player, f.weapon) as u32,
            weapon_model: weapon.unwrap_or(0),
            weapon_frame: self.num(player, f.weaponframe) as usize,
            can_move: self.movetype(player) != movetype::NONE || is_flying,
            is_flying,
            old_buttons: state.map_or(0, |p| p.old_buttons),
            water_jump_time: self.num(player, f.teleport_time),
            gravity: vars.gravity,
            own_gravity: vars.ent_gravity,
            max_speed: vars.max_speed,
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
