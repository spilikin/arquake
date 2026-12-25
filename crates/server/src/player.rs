//! Runs the player's commands.
//!
//! Derived from QuakeWorld's sv_user.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

use pmove::{
    BUTTON_ATTACK, BUTTON_JUMP, Contact, MoveVars, PLAYER_MINS, PhysEnt, PlayerState, Scene, Shape,
    UserCmd, Vec3, player_move,
};

use crate::entity::{flag, movetype, solid};
use crate::{Dialect, Ent, PLAYER, Result, Server, WORLD};

pub(crate) const NAME: &str = "player";

/// Solids further away than this cannot be reached in one command.
const REACH: Vec3 = Vec3::new(256.0, 256.0, 256.0);
const MAX_COMMAND: u8 = 50;
/// Degrees per second by which recoil fades.
const PUNCH_FADE: f32 = 10.0;

#[derive(Default)]
pub(crate) struct Player {
    /// What the player takes along to the next level. Its meaning is up to
    /// QuakeC.
    pub spawn_parameters: [f32; 16],
    old_buttons: u8,
    flying: bool,
}

impl Server {
    /// Advances the whole game by one command.
    pub fn run_command(&mut self, cmd: &UserCmd) -> Result<()> {
        if cmd.msec > MAX_COMMAND {
            let half = UserCmd {
                msec: cmd.msec / 2,
                ..*cmd
            };
            self.run_command(&half)?;
            return self.run_command(&UserCmd { impulse: 0, ..half });
        }
        self.frame_time = f64::from(cmd.msec) * 0.001;
        self.run_entities(|server| server.run_player(cmd))
    }

    /// Flying through walls, to look around. Monsters do not mind.
    pub fn toggle_flying(&mut self) {
        self.player.flying = !self.player.flying;
        let safe = flag::GOD_MODE | flag::NO_TARGET;
        self.set_flag(PLAYER, safe, self.player.flying);
    }

    pub fn is_flying(&self) -> bool {
        self.player.flying
    }

    /// The game wants the player to look in this direction.
    pub fn take_view_angles(&mut self) -> Option<Vec3> {
        if self.num(PLAYER, self.fields.fixangle) == 0.0 {
            return None;
        }
        self.set_num(PLAYER, self.fields.fixangle, 0.0);
        Some(self.vec(PLAYER, self.fields.angles))
    }

    fn move_vars(&self) -> MoveVars {
        let own = |field: Option<usize>, default: f32| {
            let value = field.map_or(0.0, |field| self.num(PLAYER, field));
            if value == 0.0 { default } else { value }
        };
        MoveVars {
            gravity: self.cvar("sv_gravity"),
            max_speed: own(self.fields.maxspeed, MoveVars::default().max_speed),
            ent_gravity: own(self.fields.gravity, 1.0),
            ..Default::default()
        }
    }

    fn run_player(&mut self, cmd: &UserCmd) -> Result<()> {
        let f = &self.fields;
        let (v_angle, angles, button0, button2, impulse) =
            (f.v_angle, f.angles, f.button0, f.button2, f.impulse);
        let alive = self.num(PLAYER, f.health) > 0.0;
        let walks = self.movetype(PLAYER) == movetype::WALK;
        // Quake's own program moves the player itself in some cases. That
        // would come on top of QuakeWorld's movement.
        let guard = self.dialect == Dialect::Quake && alive && walks;

        self.set_vec(PLAYER, v_angle, cmd.angles);
        self.set_num(PLAYER, button0, f32::from(cmd.buttons & BUTTON_ATTACK != 0));
        let jump = cmd.buttons & BUTTON_JUMP != 0 && !guard;
        self.set_num(PLAYER, button2, f32::from(jump));
        if cmd.impulse != 0 {
            self.set_num(PLAYER, impulse, f32::from(cmd.impulse));
        }
        if alive {
            let body = Vec3::new(-cmd.angles[0] / 3.0, cmd.angles[1], 0.0);
            self.set_vec(PLAYER, angles, body);
        }
        self.fade_punch();

        self.before_move(guard)?;
        if !self.is_free(PLAYER) && self.think(PLAYER)? {
            if self.movetype(PLAYER) != movetype::NONE || self.player.flying {
                self.move_player(cmd)?;
            }
            let after = self.vm.global(self.globals.PlayerPostThink);
            self.call_with(after, PLAYER, WORLD)?;
            self.run_new_missile()?;
        }
        Ok(())
    }

    fn before_move(&mut self, guard: bool) -> Result<()> {
        let before = self.vm.global(self.globals.PlayerPreThink);
        if !guard {
            return self.call_with(before, PLAYER, WORLD);
        }
        // Water friction and jumping out of water are part of the movement
        // code. Without time passing, QuakeC adds no friction.
        let velocity = self.vec(PLAYER, self.fields.velocity);
        let teleport_time = self.num(PLAYER, self.fields.teleport_time);
        let frame_time = self.global_num(self.globals.frametime);
        self.set_global_num(self.globals.frametime, 0.0);
        let result = self.call_with(before, PLAYER, WORLD);
        self.set_global_num(self.globals.frametime, frame_time);
        if self.has_flag(PLAYER, flag::WATER_JUMP) {
            self.set_flag(PLAYER, flag::WATER_JUMP, false);
            self.set_vec(PLAYER, self.fields.velocity, velocity);
            self.set_num(PLAYER, self.fields.teleport_time, teleport_time);
        }
        result
    }

    fn fade_punch(&mut self) {
        let Some(field) = self.fields.punchangle else {
            return;
        };
        let (direction, length) = self.vec(PLAYER, field).normalize();
        let length = (length - PUNCH_FADE * self.frame_time as f32).max(0.0);
        self.set_vec(PLAYER, field, direction * length);
    }

    fn move_player(&mut self, cmd: &UserCmd) -> Result<()> {
        // The movement code always uses the normal player box.
        let shift = self.vec(PLAYER, self.fields.mins) - PLAYER_MINS;
        let mut state = PlayerState {
            origin: self.vec(PLAYER, self.fields.origin) + shift,
            angles: cmd.angles,
            velocity: self.vec(PLAYER, self.fields.velocity),
            old_buttons: self.player.old_buttons,
            water_jump_time: self.num(PLAYER, self.fields.teleport_time),
            dead: self.num(PLAYER, self.fields.health) <= 0.0,
            spectator: self.player.flying,
        };
        let vars = self.move_vars();
        let (ents, solids) = self.solids_near(state.origin);
        let scene = Scene {
            world: self.map.hulls(0),
            ents: &solids,
        };
        let result = player_move(&mut state, cmd, &vars, &scene);
        let number = |contact: &Contact| match contact {
            Contact::World => WORLD,
            Contact::Entity(i) => ents[*i],
        };
        let ground = result.ground.as_ref().map(number);
        let mut touched: Vec<Ent> = result.touches.iter().map(number).collect();
        touched.sort_unstable();
        touched.dedup();

        self.player.old_buttons = state.old_buttons;
        self.set_num(PLAYER, self.fields.teleport_time, state.water_jump_time);
        let level = f32::from(result.water_level);
        self.set_num(PLAYER, self.fields.waterlevel, level);
        let kind = result.water_type.0 as f32;
        self.set_num(PLAYER, self.fields.watertype, kind);
        self.set_flag(PLAYER, flag::ON_GROUND, ground.is_some());
        if let Some(ground) = ground {
            self.set_link_to(PLAYER, self.fields.groundentity, ground);
        }
        self.set_vec(PLAYER, self.fields.origin, state.origin - shift);
        self.set_vec(PLAYER, self.fields.velocity, state.velocity);

        if self.player.flying {
            return self.link(PLAYER, false);
        }
        self.link(PLAYER, true)?;
        for ent in touched {
            let touch = self.vm.field(ent, self.fields.touch);
            if touch != 0 && !self.is_free(ent) {
                self.call_with(touch, ent, PLAYER)?;
            }
        }
        Ok(())
    }

    fn solids_near(&self, position: Vec3) -> (Vec<Ent>, Vec<PhysEnt<'_>>) {
        self.solids_in(position - REACH, position + REACH)
            .filter(|&ent| {
                ent != PLAYER
                    && self.link_to(ent, self.fields.owner) != PLAYER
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
