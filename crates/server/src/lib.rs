//! Runs the game: entities, QuakeC, physics and the player.
//!
//! [`Server`] runs one level. Players join with [`Server::add_player`], hand in
//! commands with [`Server::queue`], and [`Server::tick`] advances the world.
//! [`Host`] adds everything around it: connections, changes of levels, saving.
//!
//! Works with the single-player program from the pak files and with
//! QuakeWorld's. Players move by QuakeWorld's rules in both cases.
//!
//! Derived from QuakeWorld's server, Copyright (C) 1996-1997 Id Software, Inc.

#![allow(clippy::too_many_arguments)]

mod builtins;
mod console;
mod effects;
mod entity;
mod host;
mod monsters;
mod names;
mod physics;
mod player;
mod save;
mod spawn;
mod text;
mod view;
mod world;

use std::collections::HashMap;
use std::rc::Rc;

use formats::Bsp;
use progs::{Error, Step, Vm};
use protocol::Ambient;

pub use host::{Host, LevelSource};
pub use progs::{Error as GameError, Progs, Result};
pub use protocol::{Effect, EntityState, Event, Mode, PlayerInfo, PlayerView, Totals};
pub use save::SavedGame;
pub use spawn::{Inventory, Settings};
pub use text::Texts;

use entity::EntityInfo;
use names::{Fields, Globals};
use pmove::Vec3;

/// Entity number. 0 is the world.
pub type Ent = usize;
const WORLD: Ent = 0;

pub const NUM_LIGHT_STYLES: usize = 64;

/// Which of the two engines a program was written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    Quake,
    QuakeWorld,
}

impl Dialect {
    fn of(progs: &Progs) -> Result<Self> {
        match progs.interface {
            5927 => Ok(Self::Quake),
            54730 => Ok(Self::QuakeWorld),
            other => Err(Error::new(format!(
                "QuakeC program for an unknown engine ({other})"
            ))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    None,
    /// Part of the map. 0 is the world.
    Map(usize),
    /// Some other file, by the name it was loaded with.
    File,
}

/// What happened since the last look, each for one player or for all.
#[derive(Default)]
pub struct Output {
    pub events: Vec<(Option<Ent>, Event)>,
    pub effects: Vec<(Option<Ent>, Effect)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Restart,
    Map(String),
    /// The story is over.
    End,
}

pub struct Server {
    vm: Vm,
    fields: Fields,
    globals: Globals,
    self_global: usize,
    dialect: Dialect,
    map: Rc<Bsp>,
    texts: Rc<Texts>,
    entities: Vec<EntityInfo>,
    /// Indexed by the `modelindex` field.
    models: Vec<(String, Model)>,
    statics: Vec<EntityState>,
    sounds: Vec<String>,
    ambients: Vec<Ambient>,
    light_styles: Vec<String>,
    cvars: HashMap<String, String>,
    output: Output,
    /// From now on, others have to be told about changes.
    is_running: bool,
    exit: Option<Exit>,
    /// Game messages arrive in pieces, see `effects.rs`.
    message: effects::Message,
    console: console::Console,
    time: f64,
    /// Length of the current step.
    frame_time: f64,
    tick: u64,
    random: u32,
    sight: monsters::Sight,
    /// The player with entity number 1 comes first.
    players: Vec<Option<player::Player>>,
}

impl Server {
    pub fn map(&self) -> &Rc<Bsp> {
        &self.map
    }

    pub fn models(&self) -> impl Iterator<Item = (&str, Model)> {
        self.models.iter().map(|(name, model)| (&**name, *model))
    }

    /// Letters from `a`, dark, to `z`, played at ten per second.
    pub fn light_style(&self, style: usize) -> &str {
        self.light_styles.get(style).map_or("", String::as_str)
    }

    pub fn take_output(&mut self) -> Output {
        std::mem::take(&mut self.output)
    }

    fn tell(&mut self, to: Option<Ent>, event: Event) {
        self.output.events.push((to, event));
    }

    fn show(&mut self, to: Option<Ent>, effect: Effect) {
        self.output.effects.push((to, effect));
    }

    pub(crate) fn is_player(&self, ent: Ent) -> bool {
        (1..=self.players.len()).contains(&ent)
    }

    /// Set when the game wants to leave the level.
    pub fn exit(&self) -> Option<&Exit> {
        self.exit.as_ref()
    }

    /// Runs a QuakeC function to its end.
    fn call(&mut self, function: u32) -> Result<()> {
        let mut call = self.vm.start(function as usize)?;
        loop {
            let step = match self.vm.run(&mut call) {
                Ok(Step::Done) => return Ok(()),
                Ok(Step::Engine(function)) => self.engine_function(function),
                Err(e) => Err(e),
            };
            if let Err(e) = step {
                let message = format!("{}: {e}", self.vm.current_function());
                self.vm.abandon(&call);
                return Err(Error::new(message));
            }
        }
    }

    /// Calls a function on behalf of two entities.
    fn call_with(&mut self, function: u32, this: Ent, other: Ent) -> Result<()> {
        self.set_global_num(self.globals.time, self.time as f32);
        self.vm.set_global(self.self_global, this as u32);
        self.vm.set_global(self.globals.other, other as u32);
        self.call(function)
    }

    fn global_num(&self, offset: usize) -> f32 {
        f32::from_bits(self.vm.global(offset))
    }

    fn set_global_num(&mut self, offset: usize, value: f32) {
        self.vm.set_global(offset, value.to_bits());
    }

    fn global_vec(&self, offset: usize) -> Vec3 {
        Vec3([0, 1, 2].map(|i| self.global_num(offset + i)))
    }

    fn set_global_vec(&mut self, offset: usize, value: Vec3) {
        for i in 0..3 {
            self.set_global_num(offset + i, value[i]);
        }
    }

    fn cvar(&self, name: &str) -> f32 {
        let value = self.cvars.get(name);
        value.and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
    }

    /// Between 0 and 32767, like the C library of the time.
    fn random(&mut self) -> u32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 8) & 0x7fff
    }
}
