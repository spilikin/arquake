//! Runs the game: entities, QuakeC, physics and the player.
//!
//! There is one player and no network yet. The client calls
//! [`Server::run_command`] for every movement command and then reads the state
//! it needs.
//!
//! Works with the single-player program from the pak files and with
//! QuakeWorld's. Players move by QuakeWorld's rules in both cases.
//!
//! Derived from QuakeWorld's server, Copyright (C) 1996-1997 Id Software, Inc.

#![allow(clippy::too_many_arguments)]

mod builtins;
mod entity;
mod monsters;
mod names;
mod physics;
mod player;
mod spawn;
mod text;
mod view;
mod world;

use std::collections::HashMap;
use std::rc::Rc;

use formats::Bsp;
use progs::{Error, Step, Vm};

pub use progs::{Error as GameError, Progs, Result};
pub use spawn::{Carried, Settings};
pub use text::Texts;
pub use view::{EntityState, PlayerView, Totals};

use entity::EntityInfo;
use names::{Fields, Globals};
use pmove::Vec3;

/// Entity number. 0 is the world.
pub type Ent = usize;
const WORLD: Ent = 0;
const PLAYER: Ent = 1;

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

/// Something the client has to show once.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Print(String),
    /// Shown in the middle of the screen.
    Center(String),
    /// Story text at the end of an episode.
    Finale(String),
    /// The level is over. QuakeWorld says where the camera goes, otherwise it
    /// stays with the player.
    Intermission(Option<(Vec3, Vec3)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Restart,
    Map(String),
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
    light_styles: Vec<String>,
    cvars: HashMap<String, String>,
    events: Vec<Event>,
    exit: Option<Exit>,
    /// Game messages arrive in pieces, see `builtins.rs`.
    message: builtins::Message,
    time: f64,
    /// Length of the current step.
    frame_time: f64,
    tick: u64,
    random: u32,
    sight: monsters::Sight,
    player: player::Player,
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

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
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
