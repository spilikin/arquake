//! Starts a level.
//!
//! Derived from QuakeWorld's sv_init.c and pr_edict.c, Copyright (C) 1996-1997
//! Id Software, Inc.

use std::collections::HashMap;
use std::rc::Rc;

use formats::Bsp;
use formats::entities::Entity;
use pmove::Vec3;
use progs::{Kind, Progs, Vm};

use crate::builtins::leading_number;
use crate::console::Console;
use crate::effects::Message;
use crate::entity::{movetype, solid};
use crate::names::{Fields, Globals, self_global};
use crate::{
    Dialect, Ent, Mode, Model, NUM_LIGHT_STYLES, Output, Result, Server, Texts, WORLD,
    monsters::Sight,
};

/// Steps before players enter, in which things fall to the floor.
const SETTLING_STEPS: usize = 2;
const SETTLING_TIME: f64 = 0.1;

/// Spawn flags that keep an entity out of a game.
const NOT_EASY: i32 = 256;
const NOT_NORMAL: i32 = 512;
const NOT_HARD: i32 = 1024;
const NOT_DEATHMATCH: i32 = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// 0 is easy and 3 is nightmare.
    pub skill: u8,
    pub mode: Mode,
    pub max_players: usize,
    /// Points that end a deathmatch, 0 for no limit.
    pub frag_limit: u32,
    /// Minutes, 0 for no limit.
    pub time_limit: u32,
    /// Whether all episodes are installed.
    pub registered: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            skill: 1,
            mode: Mode::Single,
            max_players: 1,
            frag_limit: 0,
            time_limit: 0,
            registered: true,
        }
    }
}

/// What a player takes from level to level.
pub type Inventory = [f32; 16];

impl Server {
    /// Loads a level. `server_flags` come from the previous one and tell which
    /// runes have been found.
    pub fn new(
        progs: Rc<Progs>,
        map: Rc<Bsp>,
        name: &str,
        settings: &Settings,
        texts: Rc<Texts>,
        server_flags: f32,
    ) -> Result<Self> {
        let mut server = Self::empty(progs, map, name, settings, texts)?;
        server.start_world(name, settings, server_flags)?;
        server.spawn_entities(settings)?;
        server.vm.world_is_writable = false;
        server.frame_time = SETTLING_TIME;
        for _ in 0..SETTLING_STEPS {
            server.run_entities()?;
        }
        server.is_running = true;
        Ok(server)
    }

    /// A level without any entities.
    pub(crate) fn empty(
        progs: Rc<Progs>,
        map: Rc<Bsp>,
        name: &str,
        settings: &Settings,
        texts: Rc<Texts>,
    ) -> Result<Self> {
        let mut models = vec![
            (String::new(), Model::None),
            (format!("maps/{name}.bsp"), Model::Map(0)),
        ];
        models.extend((1..map.models.len()).map(|i| (format!("*{i}"), Model::Map(i))));
        let dialect = Dialect::of(&progs)?;
        Ok(Self {
            fields: Fields::new(&progs)?,
            globals: Globals::new(&progs)?,
            self_global: self_global(&progs)?,
            dialect,
            vm: Vm::new(progs)?,
            map,
            texts,
            entities: Vec::new(),
            models,
            statics: Vec::new(),
            sounds: vec![String::new()],
            ambients: Vec::new(),
            light_styles: vec![String::new(); NUM_LIGHT_STYLES],
            cvars: cvars(settings, dialect),
            output: Output::default(),
            is_running: false,
            exit: None,
            message: Message::default(),
            console: Console::default(),
            time: 1.0,
            frame_time: SETTLING_TIME,
            tick: 0,
            random: 0x2545_f491,
            sight: Sight::default(),
            players: (0..settings.max_players.max(1)).map(|_| None).collect(),
        })
    }

    fn start_world(&mut self, name: &str, settings: &Settings, server_flags: f32) -> Result<()> {
        self.add_entity();
        for _ in 0..self.players.len() {
            let ent = self.add_entity();
            self.entities[ent].free = true;
        }
        let model = self.vm.add_string(self.models[1].0.clone().as_bytes());
        self.vm.set_field(WORLD, self.fields.model, model);
        self.set_num(WORLD, self.fields.modelindex, 1.0);
        self.set_num(WORLD, self.fields.solid, solid::BSP as f32);
        self.set_num(WORLD, self.fields.movetype, movetype::PUSH as f32);

        let name = self.vm.add_string(name.as_bytes());
        self.vm.set_global(self.globals.mapname, name);
        self.set_global_num(self.globals.serverflags, server_flags);
        if let Some(global) = self.globals.deathmatch {
            let is_deathmatch = settings.mode == Mode::Deathmatch;
            self.set_global_num(global, f32::from(is_deathmatch));
        }
        if let Some(global) = self.globals.coop {
            self.set_global_num(global, f32::from(settings.mode == Mode::Coop));
        }
        if self.dialect == Dialect::QuakeWorld {
            // Lets the program read its settings.
            self.call_with(self.vm.global(self.globals.StartFrame), WORLD, WORLD)?;
        }
        Ok(())
    }

    fn spawn_entities(&mut self, settings: &Settings) -> Result<()> {
        let map = Rc::clone(&self.map);
        let unwanted = match (settings.mode == Mode::Deathmatch, settings.skill) {
            (true, _) => NOT_DEATHMATCH,
            (false, 0) => NOT_EASY,
            (false, 1) => NOT_NORMAL,
            (false, _) => NOT_HARD,
        };
        for (i, entity) in map.entities.iter().enumerate() {
            let ent = if i == 0 { WORLD } else { self.allocate()? };
            self.set_keys(ent, entity);
            if ent != WORLD && self.int(ent, self.fields.spawnflags) & unwanted != 0 {
                self.free(ent);
                continue;
            }
            // QuakeWorld's program has no monsters, for example.
            match self.vm.progs().function(entity.class()) {
                Some(function) => self.call_with(function as u32, ent, WORLD)?,
                None => self.free(ent),
            }
        }
        Ok(())
    }

    /// Copies the keys of a map entity into its fields.
    fn set_keys(&mut self, ent: Ent, entity: &Entity) {
        for (key, value) in entity.pairs() {
            // Keys with an underscore are notes for map tools.
            if key.starts_with('_') {
                continue;
            }
            let field = match key {
                "angle" => "angles",
                "light" => "light_lev",
                other => other,
            };
            let Some(def) = self.vm.progs().field(field) else {
                continue;
            };
            match def.kind {
                Kind::String => {
                    let bytes: Vec<u8> = unescape(value).chars().map(|c| c as u8).collect();
                    let string = self.vm.add_string(&bytes);
                    self.vm.set_field(ent, def.offset, string);
                }
                Kind::Float => self.set_num(ent, def.offset, leading_number(value)),
                Kind::Vector => {
                    let mut numbers = value.split_whitespace().map(leading_number);
                    let mut number = || numbers.next().unwrap_or(0.0);
                    let vector = if key == "angle" {
                        Vec3::new(0.0, number(), 0.0)
                    } else {
                        Vec3(std::array::from_fn(|_| number()))
                    };
                    self.set_vec(ent, def.offset, vector);
                }
                Kind::Function => {
                    let function = self.vm.progs().function(value).unwrap_or(0);
                    self.vm.set_field(ent, def.offset, function as u32);
                }
                _ => {}
            }
        }
    }

    /// The skill for the next level. A player chooses it by walking through one
    /// of the halls in the first map.
    pub fn skill(&self) -> u8 {
        let skill = self.cvars.get("skill").and_then(|s| s.trim().parse().ok());
        skill.map_or(1.0, |skill: f32| skill.clamp(0.0, 3.0)) as u8
    }

    /// Which runes have been found, for the next level.
    pub fn server_flags(&self) -> f32 {
        self.global_num(self.globals.serverflags)
    }
}

fn cvars(settings: &Settings, dialect: Dialect) -> HashMap<String, String> {
    // QuakeWorld's value switches the aiming help off.
    let aim = match dialect {
        Dialect::Quake => "0.93",
        Dialect::QuakeWorld => "2",
    };
    [
        ("skill", settings.skill.to_string()),
        (
            "deathmatch",
            u8::from(settings.mode == Mode::Deathmatch).to_string(),
        ),
        ("coop", u8::from(settings.mode == Mode::Coop).to_string()),
        ("fraglimit", settings.frag_limit.to_string()),
        ("timelimit", settings.time_limit.to_string()),
        ("maxclients", settings.max_players.to_string()),
        ("registered", u8::from(settings.registered).to_string()),
        ("sv_gravity", "800".into()),
        ("sv_aim", aim.into()),
    ]
    .map(|(name, value)| (name.into(), value))
    .into()
}

/// Backslash and n is a line break, any other backslash pair is a backslash.
fn unescape(text: &str) -> String {
    let mut chars = text.chars();
    let mut out = String::with_capacity(text.len());
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                _ => '\\',
            },
            c => c,
        });
    }
    out
}
