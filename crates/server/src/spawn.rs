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

use crate::builtins::{Message, leading_number};
use crate::entity::{movetype, solid};
use crate::names::{Fields, Globals, self_global};
use crate::player::{NAME, Player};
use crate::{
    Dialect, Ent, Model, NUM_LIGHT_STYLES, PLAYER, Result, Server, Texts, WORLD, monsters::Sight,
};

/// Steps before the player enters, in which things fall to the floor.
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
    pub deathmatch: bool,
    /// Whether all episodes are installed.
    pub registered: bool,
}

/// What survives a change of levels.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    spawn_parameters: [f32; 16],
    server_flags: f32,
}

impl Server {
    /// Loads a level and puts the player into it. Without `carried`, the player
    /// starts fresh.
    pub fn new(
        progs: Rc<Progs>,
        map: Rc<Bsp>,
        name: &str,
        settings: &Settings,
        texts: Rc<Texts>,
        carried: Option<&Carried>,
    ) -> Result<Self> {
        let mut models = vec![
            (String::new(), Model::None),
            (format!("maps/{name}.bsp"), Model::Map(0)),
        ];
        models.extend((1..map.models.len()).map(|i| (format!("*{i}"), Model::Map(i))));
        let dialect = Dialect::of(&progs)?;
        let mut server = Self {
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
            light_styles: vec![String::new(); NUM_LIGHT_STYLES],
            cvars: cvars(settings, dialect),
            events: Vec::new(),
            exit: None,
            message: Message::None,
            time: 1.0,
            frame_time: SETTLING_TIME,
            tick: 0,
            random: 0x2545_f491,
            sight: Sight::default(),
            player: Player::default(),
        };
        server.start_world(name, settings, carried)?;
        server.spawn_entities(settings)?;
        server.vm.world_is_writable = false;
        for _ in 0..SETTLING_STEPS {
            server.run_entities(|_| Ok(()))?;
        }
        server.spawn_player(carried)?;
        Ok(server)
    }

    fn start_world(
        &mut self,
        name: &str,
        settings: &Settings,
        carried: Option<&Carried>,
    ) -> Result<()> {
        self.add_entity();
        self.add_entity();
        let model = self.vm.add_string(self.models[1].0.clone().as_bytes());
        self.vm.set_field(WORLD, self.fields.model, model);
        self.set_num(WORLD, self.fields.modelindex, 1.0);
        self.set_num(WORLD, self.fields.solid, solid::BSP as f32);
        self.set_num(WORLD, self.fields.movetype, movetype::PUSH as f32);

        let name = self.vm.add_string(name.as_bytes());
        self.vm.set_global(self.globals.mapname, name);
        let flags = carried.map_or(0.0, |c| c.server_flags);
        self.set_global_num(self.globals.serverflags, flags);
        if let Some(global) = self.globals.deathmatch {
            self.set_global_num(global, f32::from(settings.deathmatch));
        }
        if let Some(global) = self.globals.coop {
            self.set_global_num(global, 0.0);
        }
        if self.dialect == Dialect::QuakeWorld {
            // Lets the program read its settings.
            self.call_with(self.vm.global(self.globals.StartFrame), WORLD, WORLD)?;
        }
        Ok(())
    }

    fn spawn_entities(&mut self, settings: &Settings) -> Result<()> {
        let map = Rc::clone(&self.map);
        let unwanted = match (settings.deathmatch, settings.skill) {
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

    fn spawn_player(&mut self, carried: Option<&Carried>) -> Result<()> {
        self.player.spawn_parameters = match carried {
            Some(carried) => carried.spawn_parameters,
            None => {
                self.call_with(self.vm.global(self.globals.SetNewParms), WORLD, WORLD)?;
                self.read_parameters()
            }
        };
        let name = self.vm.add_string(NAME.as_bytes());
        self.vm.set_field(PLAYER, self.fields.netname, name);
        self.set_num(PLAYER, self.fields.colormap, PLAYER as f32);
        for (i, value) in self.player.spawn_parameters.into_iter().enumerate() {
            self.set_global_num(self.globals.parm1 + i, value);
        }
        self.call_with(self.vm.global(self.globals.ClientConnect), PLAYER, WORLD)?;
        self.call_with(
            self.vm.global(self.globals.PutClientInServer),
            PLAYER,
            WORLD,
        )
    }

    fn read_parameters(&self) -> [f32; 16] {
        std::array::from_fn(|i| self.global_num(self.globals.parm1 + i))
    }

    /// The skill for the next level. Players choose it by walking through one
    /// of the halls in the first map.
    pub fn skill(&self) -> u8 {
        let skill = self.cvars.get("skill").and_then(|s| s.trim().parse().ok());
        skill.map_or(1.0, |skill: f32| skill.clamp(0.0, 3.0)) as u8
    }

    /// What the player takes to the next level.
    pub fn carry_over(&mut self) -> Result<Carried> {
        self.call_with(self.vm.global(self.globals.SetChangeParms), PLAYER, WORLD)?;
        Ok(Carried {
            spawn_parameters: self.read_parameters(),
            server_flags: self.global_num(self.globals.serverflags),
        })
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
        ("deathmatch", u8::from(settings.deathmatch).to_string()),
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
