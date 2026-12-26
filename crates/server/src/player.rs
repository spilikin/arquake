//! Runs the player's commands.
//!
//! Derived from QuakeWorld's sv_user.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

use std::collections::VecDeque;

use pmove::{
    BUTTON_ATTACK, BUTTON_JUMP, Contact, MoveVars, PLAYER_MINS, PhysEnt, PlayerState, Scene, Shape,
    UserCmd, Vec3, player_move,
};

use protocol::effects;

use crate::entity::{EntityInfo, flag, movetype, solid};
use crate::{Dialect, Effect, Ent, Event, Inventory, PlayerInfo, Result, Server, WORLD};

/// Solids further away than this cannot be reached in one command.
const REACH: Vec3 = Vec3::new(256.0, 256.0, 256.0);
const MAX_COMMAND: u8 = 50;
/// Degrees per second by which recoil fades.
const PUNCH_FADE: f32 = 10.0;
/// Players run on their own clocks. This much of a delay can be made up for by
/// running commands faster than time passes, so nobody gains speed that way.
const MAX_CREDIT: f64 = 0.25;
/// Clocks of different computers differ slightly.
const CLOCK_TOLERANCE: f64 = 1.01;
const MAX_QUEUE: usize = 128;

pub(crate) struct Player {
    pub info: PlayerInfo,
    /// What the player takes along to the next level. Its meaning is up to
    /// QuakeC.
    pub inventory: Inventory,
    pub old_buttons: u8,
    pub is_flying: bool,
    /// Density and color, if they differ from those of the map.
    pub fog: Option<[f32; 4]>,
    queue: VecDeque<UserCmd>,
    /// Time that the player's commands may still use up.
    credit: f64,
}

impl Player {
    pub fn new(info: PlayerInfo, inventory: Inventory) -> Self {
        Self {
            info,
            inventory,
            old_buttons: 0,
            is_flying: false,
            fog: None,
            queue: VecDeque::new(),
            credit: 0.0,
        }
    }
}

impl Server {
    /// Lets a player join as entity `ent`, between 1 and the number of
    /// players. Without an inventory, the player starts fresh.
    pub fn add_player(
        &mut self,
        ent: Ent,
        info: &PlayerInfo,
        inventory: Option<&Inventory>,
    ) -> Result<()> {
        let inventory = match inventory {
            Some(inventory) => *inventory,
            None => {
                self.call_with(self.vm.global(self.globals.SetNewParms), WORLD, WORLD)?;
                self.read_parameters()
            }
        };
        self.entities[ent] = EntityInfo::default();
        self.vm.clear_entity(ent);
        self.players[ent - 1] = Some(Player::new(info.clone(), inventory));
        self.set_player_info(ent, info);
        self.write_parameters(&inventory);
        self.call_with(self.vm.global(self.globals.ClientConnect), ent, WORLD)?;
        self.call_with(self.vm.global(self.globals.PutClientInServer), ent, WORLD)?;
        self.collect_news();
        Ok(())
    }

    pub fn has_player(&self, ent: Ent) -> bool {
        self.players[ent - 1].is_some()
    }

    /// Commands that wait for their time.
    pub(crate) fn queued(&self, ent: Ent) -> usize {
        self.players[ent - 1].as_ref().map_or(0, |p| p.queue.len())
    }

    pub fn remove_player(&mut self, ent: Ent) -> Result<()> {
        let result = self.call_with(self.vm.global(self.globals.ClientDisconnect), ent, WORLD);
        self.free(ent);
        self.players[ent - 1] = None;
        result
    }

    /// Name and colors of a player.
    pub fn set_player_info(&mut self, ent: Ent, info: &PlayerInfo) {
        let name = self.vm.add_string(info.name.as_bytes());
        self.vm.set_field(ent, self.fields.netname, name);
        self.set_num(ent, self.fields.colormap, ent as f32);
        self.set_num(ent, self.fields.team, f32::from(info.pants) + 1.0);
        if let Some(player) = &mut self.players[ent - 1] {
            player.info = info.clone();
        }
    }

    pub fn frags(&self, ent: Ent) -> i32 {
        self.int(ent, self.fields.frags)
    }

    /// What a player takes to the next level.
    pub fn carry_over(&mut self, ent: Ent) -> Result<Inventory> {
        self.call_with(self.vm.global(self.globals.SetChangeParms), ent, WORLD)?;
        Ok(self.read_parameters())
    }

    fn read_parameters(&self) -> Inventory {
        std::array::from_fn(|i| self.global_num(self.globals.parm1 + i))
    }

    pub(crate) fn write_parameters(&mut self, inventory: &Inventory) {
        for (i, &value) in inventory.iter().enumerate() {
            self.set_global_num(self.globals.parm1 + i, value);
        }
    }

    /// Hands in a command. It runs in one of the next ticks.
    pub fn queue(&mut self, ent: Ent, cmd: UserCmd) {
        if let Some(player) = &mut self.players[ent - 1] {
            if player.queue.len() >= MAX_QUEUE {
                player.queue.pop_front();
            }
            player.queue.push_back(cmd);
        }
    }

    /// Advances the game.
    pub fn tick(&mut self, seconds: f64) -> Result<()> {
        self.frame_time = seconds;
        self.run_entities()?;
        self.run_console();
        self.collect_news();
        Ok(())
    }

    /// Runs those commands of a player for which enough time has passed.
    pub(crate) fn run_commands(&mut self, ent: Ent) -> Result<()> {
        let tick_time = self.frame_time;
        if let Some(player) = &mut self.players[ent - 1] {
            player.credit = (player.credit + tick_time * CLOCK_TOLERANCE).min(MAX_CREDIT);
        }
        let mut result = Ok(());
        while result.is_ok()
            && let Some(player) = &mut self.players[ent - 1]
            && let Some(&cmd) = player.queue.front()
        {
            let length = f64::from(cmd.msec) * 0.001;
            if length > player.credit {
                break;
            }
            player.credit -= length;
            player.queue.pop_front();
            result = self.run_command(ent, &cmd);
        }
        self.set_frame_time(tick_time);
        result
    }

    fn set_frame_time(&mut self, seconds: f64) {
        self.frame_time = seconds;
        self.set_global_num(self.globals.frametime, seconds as f32);
    }

    fn run_command(&mut self, ent: Ent, cmd: &UserCmd) -> Result<()> {
        if cmd.msec > MAX_COMMAND {
            let half = UserCmd {
                msec: cmd.msec / 2,
                ..*cmd
            };
            self.run_command(ent, &half)?;
            return self.run_command(ent, &UserCmd { impulse: 0, ..half });
        }
        self.set_frame_time(f64::from(cmd.msec) * 0.001);
        self.run_player(ent, cmd)
    }

    /// Flying through walls, to look around. Monsters do not mind.
    pub fn toggle_flying(&mut self, ent: Ent) {
        if let Some(player) = &mut self.players[ent - 1] {
            player.is_flying = !player.is_flying;
            let on = player.is_flying;
            self.set_flag(ent, flag::GOD_MODE | flag::NO_TARGET, on);
        }
    }

    pub(crate) fn is_flying(&self, ent: Ent) -> bool {
        self.players[ent - 1].as_ref().is_some_and(|p| p.is_flying)
    }

    /// Things that the game leaves in fields for the engine to pass on.
    pub(crate) fn collect_news(&mut self) {
        for ent in 1..self.entities.len() {
            let effects = self.num(ent, self.fields.effects) as u32;
            if effects & effects::MUZZLE_FLASH != 0 && !self.is_free(ent) {
                self.show(None, Effect::Muzzle(ent));
                let others = effects & !effects::MUZZLE_FLASH;
                self.set_num(ent, self.fields.effects, others as f32);
            }
        }
        for ent in 1..=self.players.len() {
            if self.is_free(ent) {
                continue;
            }
            let f = &self.fields;
            let (fixangle, take, save) = (f.fixangle, f.dmg_take, f.dmg_save);
            if self.num(ent, fixangle) != 0.0 {
                self.set_num(ent, fixangle, 0.0);
                let angles = self.vec(ent, self.fields.angles);
                self.tell(Some(ent), Event::Turn(angles));
            }
            let (health, armor) = (self.num(ent, take) as u8, self.num(ent, save) as u8);
            if health != 0 || armor != 0 {
                let from = self.middle(self.link_to(ent, self.fields.dmg_inflictor));
                self.show(Some(ent), Effect::Damage(health, armor, from));
                self.set_num(ent, take, 0.0);
                self.set_num(ent, save, 0.0);
            }
        }
    }

    pub(crate) fn move_vars(&self, ent: Ent) -> MoveVars {
        let own = |field: Option<usize>, default: f32| {
            let value = field.map_or(0.0, |field| self.num(ent, field));
            if value == 0.0 { default } else { value }
        };
        MoveVars {
            gravity: self.cvar("sv_gravity"),
            max_speed: own(self.fields.maxspeed, MoveVars::default().max_speed),
            ent_gravity: own(self.fields.gravity, 1.0),
            ..Default::default()
        }
    }

    fn run_player(&mut self, ent: Ent, cmd: &UserCmd) -> Result<()> {
        let f = &self.fields;
        let (v_angle, angles, button0, button2, impulse) =
            (f.v_angle, f.angles, f.button0, f.button2, f.impulse);
        let alive = self.num(ent, f.health) > 0.0;
        let walks = self.movetype(ent) == movetype::WALK;
        // Quake's own program moves the player itself in some cases. That
        // would come on top of QuakeWorld's movement.
        let guard = self.dialect == Dialect::Quake && alive && walks;

        self.set_vec(ent, v_angle, cmd.angles);
        self.set_num(ent, button0, f32::from(cmd.buttons & BUTTON_ATTACK != 0));
        let jump = cmd.buttons & BUTTON_JUMP != 0 && !guard;
        self.set_num(ent, button2, f32::from(jump));
        if cmd.impulse != 0 {
            self.set_num(ent, impulse, f32::from(cmd.impulse));
        }
        if alive {
            let body = Vec3::new(-cmd.angles[0] / 3.0, cmd.angles[1], 0.0);
            self.set_vec(ent, angles, body);
        }
        self.fade_punch(ent);

        self.before_move(ent, guard)?;
        if !self.is_free(ent) && self.think(ent)? {
            if self.movetype(ent) != movetype::NONE || self.is_flying(ent) {
                self.move_player(ent, cmd)?;
            }
            let after = self.vm.global(self.globals.PlayerPostThink);
            self.call_with(after, ent, WORLD)?;
            self.run_new_missile()?;
        }
        Ok(())
    }

    fn before_move(&mut self, ent: Ent, guard: bool) -> Result<()> {
        let before = self.vm.global(self.globals.PlayerPreThink);
        if !guard {
            return self.call_with(before, ent, WORLD);
        }
        // Water friction and jumping out of water are part of the movement
        // code. Without time passing, QuakeC adds no friction.
        let velocity = self.vec(ent, self.fields.velocity);
        let teleport_time = self.num(ent, self.fields.teleport_time);
        let frame_time = self.global_num(self.globals.frametime);
        self.set_global_num(self.globals.frametime, 0.0);
        let result = self.call_with(before, ent, WORLD);
        self.set_global_num(self.globals.frametime, frame_time);
        if self.has_flag(ent, flag::WATER_JUMP) {
            self.set_flag(ent, flag::WATER_JUMP, false);
            self.set_vec(ent, self.fields.velocity, velocity);
            self.set_num(ent, self.fields.teleport_time, teleport_time);
        }
        result
    }

    fn fade_punch(&mut self, ent: Ent) {
        let Some(field) = self.fields.punchangle else {
            return;
        };
        let (direction, length) = self.vec(ent, field).normalize();
        let length = (length - PUNCH_FADE * self.frame_time as f32).max(0.0);
        self.set_vec(ent, field, direction * length);
    }

    fn move_player(&mut self, ent: Ent, cmd: &UserCmd) -> Result<()> {
        // The movement code always uses the normal player box.
        let shift = self.vec(ent, self.fields.mins) - PLAYER_MINS;
        let mut state = PlayerState {
            origin: self.vec(ent, self.fields.origin) + shift,
            angles: cmd.angles,
            velocity: self.vec(ent, self.fields.velocity),
            old_buttons: self.players[ent - 1].as_ref().map_or(0, |p| p.old_buttons),
            water_jump_time: self.num(ent, self.fields.teleport_time),
            dead: self.num(ent, self.fields.health) <= 0.0,
            spectator: self.is_flying(ent),
        };
        let vars = self.move_vars(ent);
        let (ents, solids) = self.solids_near(ent, state.origin);
        let scene = Scene {
            world: self.map.hulls(0),
            ents: &solids,
        };
        let result = player_move(&mut state, cmd, &vars, &scene);
        let number_of = |contact: &Contact| match contact {
            Contact::World => WORLD,
            Contact::Entity(i) => ents[*i],
        };
        let ground = result.ground.as_ref().map(number_of);
        let mut touched: Vec<Ent> = result.touches.iter().map(number_of).collect();
        touched.sort_unstable();
        touched.dedup();

        if let Some(player) = &mut self.players[ent - 1] {
            player.old_buttons = state.old_buttons;
        }
        self.set_num(ent, self.fields.teleport_time, state.water_jump_time);
        let level = f32::from(result.water_level);
        self.set_num(ent, self.fields.waterlevel, level);
        let kind = result.water_type.0 as f32;
        self.set_num(ent, self.fields.watertype, kind);
        self.set_flag(ent, flag::ON_GROUND, ground.is_some());
        if let Some(ground) = ground {
            self.set_link_to(ent, self.fields.groundentity, ground);
        }
        self.set_vec(ent, self.fields.origin, state.origin - shift);
        self.set_vec(ent, self.fields.velocity, state.velocity);

        if self.is_flying(ent) {
            return self.link(ent, false);
        }
        self.link(ent, true)?;
        for other in touched {
            let touch = self.vm.field(other, self.fields.touch);
            if touch != 0 && !self.is_free(other) {
                self.call_with(touch, other, ent)?;
            }
        }
        Ok(())
    }

    fn solids_near(&self, player: Ent, position: Vec3) -> (Vec<Ent>, Vec<PhysEnt<'_>>) {
        self.solids_in(position - REACH, position + REACH)
            .filter(|&ent| {
                ent != player
                    && self.link_to(ent, self.fields.owner) != player
                    && matches!(self.solid(ent), solid::BSP | solid::BOX | solid::SLIDE_BOX)
            })
            .map(|ent| {
                let shape = match self.map_model(ent) {
                    Some(model) if self.solid(ent) == solid::BSP => {
                        Shape::Bsp(self.map.hulls(model))
                    }
                    _ => Shape::Box {
                        mins: self.vec(ent, self.fields.mins),
                        maxs: self.vec(ent, self.fields.maxs),
                    },
                };
                let origin = self.vec(ent, self.fields.origin);
                (ent, PhysEnt { origin, shape })
            })
            .unzip()
    }
}
