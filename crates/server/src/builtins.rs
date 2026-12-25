//! The functions that QuakeC can call.
//!
//! Derived from QuakeWorld's pr_cmds.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

use pmove::{Vec3, angle_vectors};
use progs::Error;

use crate::entity::{flag, solid};
use crate::view::EntityState;
use crate::world::Clip;
use crate::{Dialect, Ent, Event, Exit, Model, PLAYER, Result, Server, WORLD};

const DROP_HEIGHT: f32 = 256.0;
const AIM_RANGE: f32 = 2048.0;
/// The value of `takedamage` for things worth aiming at.
const DAMAGE_AIM: i32 = 2;
const NUM_SPAWN_PARAMETERS: usize = 16;
/// Files without a map are treated as this large until QuakeC says otherwise.
const DEFAULT_SIZE: Vec3 = Vec3::new(16.0, 16.0, 16.0);

/// Destinations of game messages that everybody or one player must get.
const RELIABLE: [i32; 2] = [1, 2];
const MESSAGE_INTERMISSION: f32 = 30.0;
const MESSAGE_FINALE: f32 = 31.0;

/// A game message that is being written. The program sends them value by
/// value. Effects are not shown yet, so most of them are dropped.
#[derive(Default)]
pub(crate) enum Message {
    #[default]
    None,
    Finale,
    /// Camera position and angles collected so far.
    Intermission(Vec<f32>),
}

/// The rerelease finds its additional functions by name.
fn number_of_named(name: &str) -> i32 {
    match name {
        "ex_bprint" => 23,
        "ex_sprint" => 24,
        "ex_centerprint" => 73,
        _ => 0,
    }
}

fn yaw_of(v: Vec3) -> f32 {
    if v[0] == 0.0 && v[1] == 0.0 {
        return 0.0;
    }
    whole_degrees(v[1], v[0])
}

/// The original cuts angles to whole degrees.
fn whole_degrees(y: f32, x: f32) -> f32 {
    let degrees = f64::from(y).atan2(f64::from(x)).to_degrees().trunc() as f32;
    if degrees < 0.0 {
        degrees + 360.0
    } else {
        degrees
    }
}

fn pitch_of(v: Vec3) -> f32 {
    if v[0] == 0.0 && v[1] == 0.0 {
        return if v[2] > 0.0 { 90.0 } else { 270.0 };
    }
    whole_degrees(v[2], v[0].hypot(v[1]))
}

/// Reads the number at the start of a text, like C's `atof`.
pub(crate) fn leading_number(text: &str) -> f32 {
    let text = text.trim_start();
    let len = text
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && "+-".contains(c)))
        .count();
    text[..len].parse().unwrap_or(0.0)
}

impl Server {
    fn arg_num(&self, i: usize) -> f32 {
        f32::from_bits(self.vm.parameter(i))
    }

    fn arg_vec(&self, i: usize) -> Vec3 {
        Vec3(self.vm.vector_parameter(i))
    }

    fn arg_ent(&self, i: usize) -> Result<Ent> {
        let ent = self.vm.parameter(i) as Ent;
        if ent < self.entities.len() {
            Ok(ent)
        } else {
            Err(Error::new("not an entity"))
        }
    }

    fn arg_text(&self, i: usize) -> String {
        self.text_of(self.vm.parameter(i))
    }

    pub(crate) fn text_of(&self, string: u32) -> String {
        self.vm.string(string).iter().map(|&b| b as char).collect()
    }

    /// All parameters from `first` on as one text.
    fn arg_message(&self, first: usize) -> String {
        let parts: Vec<String> = (first..self.vm.arguments())
            .map(|i| self.arg_text(i))
            .collect();
        self.texts.message(&parts)
    }

    fn return_num(&mut self, value: f32) {
        self.vm.set_result(value.to_bits());
    }

    fn return_ent(&mut self, ent: Ent) {
        self.vm.set_result(ent as u32);
    }

    fn this(&self) -> Ent {
        let ent = self.vm.global(self.self_global) as Ent;
        if ent < self.entities.len() {
            ent
        } else {
            WORLD
        }
    }

    pub(crate) fn engine_function(&mut self, function: usize) -> Result<()> {
        let function = &self.vm.progs().functions[function];
        let number = match function.first_statement {
            0 => number_of_named(&function.name),
            n => -n,
        };
        // In QuakeWorld, texts come after a message level.
        let level = (self.dialect == Dialect::QuakeWorld) as usize;
        match number {
            1 => self.make_vectors(self.arg_vec(0)),
            2 => {
                let ent = self.arg_ent(0)?;
                self.set_vec(ent, self.fields.origin, self.arg_vec(1));
                self.link(ent, false)?;
            }
            3 => self.set_model(self.arg_ent(0)?, self.vm.parameter(1))?,
            4 => self.set_size(self.arg_ent(0)?, self.arg_vec(1), self.arg_vec(2))?,
            7 => {
                let value = self.random() as f32 / 32767.0;
                self.return_num(value);
            }
            9 => self.vm.set_vector_result(self.arg_vec(0).normalize().0.0),
            10 => return Err(Error::new(self.arg_message(0))),
            11 => {
                // One broken entity should not end the game.
                self.free(self.this());
            }
            12 => self.return_num(self.arg_vec(0).length()),
            13 => self.return_num(yaw_of(self.arg_vec(0))),
            14 => {
                let ent = self.allocate()?;
                self.return_ent(ent);
            }
            15 => {
                let ent = self.arg_ent(0)?;
                if ent <= PLAYER {
                    return Err(Error::new("cannot remove the world or a player"));
                }
                self.free(ent);
            }
            16 => self.trace_line()?,
            17 => {
                let ent = self.visible_player(self.this());
                self.return_ent(ent);
            }
            18 => self.find()?,
            19 | 68 | 76 | 77 => self.vm.set_result(self.vm.parameter(0)),
            20 | 75 => {
                self.vm.set_result(self.vm.parameter(0));
                self.model_index(&self.arg_text(0));
            }
            22 => self.find_radius(),
            23 => self.events.push(Event::Print(self.arg_message(level))),
            24 => self.events.push(Event::Print(self.arg_message(1 + level))),
            26 => {
                let value = self.arg_num(0);
                let text = if value == value.trunc() {
                    format!("{value:.0}")
                } else {
                    format!("{value:5.1}")
                };
                self.return_text(&text);
            }
            27 => {
                let [x, y, z] = self.arg_vec(0).0;
                self.return_text(&format!("'{x:5.1} {y:5.1} {z:5.1}'"));
            }
            32 => {
                let walked = self.walk(self.this(), self.arg_num(0), self.arg_num(1))?;
                self.return_num(f32::from(walked));
            }
            34 => self.drop_to_floor()?,
            35 => {
                let style = self.arg_num(0) as usize;
                let text = self.arg_text(1);
                if let Some(slot) = self.light_styles.get_mut(style) {
                    *slot = text;
                }
            }
            36 => {
                let value = self.arg_num(0);
                let half = if value > 0.0 { 0.5 } else { -0.5 };
                self.return_num((value + half).trunc());
            }
            37 => self.return_num(self.arg_num(0).floor()),
            38 => self.return_num(self.arg_num(0).ceil()),
            40 => {
                let stands = self.has_footing(self.arg_ent(0)?);
                self.return_num(f32::from(stands));
            }
            41 => self.return_num(self.contents(self.arg_vec(0)).0 as f32),
            43 => self.return_num(self.arg_num(0).abs()),
            44 => self.aim()?,
            45 => self.return_num(self.cvar(&self.arg_text(0))),
            46 => self.command(&self.arg_text(0)),
            47 => {
                let next = self.arg_ent(0)? + 1;
                let found = (next..self.entities.len()).find(|&ent| !self.is_free(ent));
                self.return_ent(found.unwrap_or(WORLD));
            }
            49 => self.change_yaw(self.this()),
            51 => {
                let v = self.arg_vec(0);
                self.vm.set_vector_result([pitch_of(v), yaw_of(v), 0.0]);
            }
            52..=57 => self.write_number(self.arg_num(0) as i32, self.arg_num(1)),
            58 => self.write_text(self.arg_text(1)),
            67 => self.move_to_goal(self.this(), self.arg_num(0))?,
            69 => self.make_static(self.arg_ent(0)?),
            70 => self.leave_to(self.arg_text(0)),
            72 => {
                let (name, value) = (self.arg_text(0), self.arg_text(1));
                self.cvars.insert(name, value);
            }
            73 => self.events.push(Event::Center(self.arg_message(1))),
            78 => self.set_spawn_parameters(),
            80 => {
                let value = self.info(self.arg_ent(0)?, &self.arg_text(1));
                self.return_text(&value);
            }
            81 => self.return_num(leading_number(&self.arg_text(0))),
            // Sounds, effects, debugging, and functions of the rerelease that
            // report "not available" with a zero.
            _ => self.vm.set_result(0),
        }
        Ok(())
    }

    fn return_text(&mut self, text: &str) {
        let bytes = text.chars().map(|c| c as u8).collect();
        let string = self.vm.add_temporary_string(bytes);
        self.vm.set_result(string);
    }

    fn make_vectors(&mut self, angles: Vec3) {
        let (forward, right) = angle_vectors(angles);
        self.set_global_vec(self.globals.v_forward, forward);
        self.set_global_vec(self.globals.v_right, right);
        self.set_global_vec(self.globals.v_up, right.cross(forward));
    }

    /// Number of a model. Unknown ones are added.
    pub(crate) fn model_index(&mut self, name: &str) -> usize {
        let known = self.models.iter().position(|(n, _)| n == name);
        known.unwrap_or_else(|| {
            self.models.push((name.into(), Model::File));
            self.models.len() - 1
        })
    }

    fn set_model(&mut self, ent: Ent, string: u32) -> Result<()> {
        let index = self.model_index(&self.text_of(string));
        self.vm.set_field(ent, self.fields.model, string);
        self.set_num(ent, self.fields.modelindex, index as f32);
        match self.models[index].1 {
            Model::Map(model) => {
                let model = &self.map.models[model];
                // The engine grows map models by one unit, and QuakeC relies
                // on it.
                let margin = Vec3::new(1.0, 1.0, 1.0);
                let (mins, maxs) = (Vec3(model.mins) - margin, Vec3(model.maxs) + margin);
                self.set_size(ent, mins, maxs)
            }
            // QuakeWorld keeps the old size.
            _ if self.dialect == Dialect::QuakeWorld => Ok(()),
            Model::File => self.set_size(ent, DEFAULT_SIZE * -1.0, DEFAULT_SIZE),
            Model::None => self.set_size(ent, Vec3::ZERO, Vec3::ZERO),
        }
    }

    fn set_size(&mut self, ent: Ent, mins: Vec3, maxs: Vec3) -> Result<()> {
        self.set_vec(ent, self.fields.mins, mins);
        self.set_vec(ent, self.fields.maxs, maxs);
        self.set_vec(ent, self.fields.size, maxs - mins);
        self.link(ent, false)
    }

    fn trace_line(&mut self) -> Result<()> {
        let (start, end) = (self.arg_vec(0), self.arg_vec(1));
        let clip = match self.arg_num(2) as i32 {
            1 => Clip::MapOnly,
            2 => Clip::Missile,
            _ => Clip::Everything,
        };
        let ignore = self.arg_ent(3)?;
        let hit = self.trace(start, Vec3::ZERO, Vec3::ZERO, end, clip, ignore);
        let trace = hit.trace;
        let truth = f32::from;
        self.set_global_num(self.globals.trace_allsolid, truth(trace.all_solid));
        self.set_global_num(self.globals.trace_startsolid, truth(trace.start_solid));
        self.set_global_num(self.globals.trace_fraction, trace.fraction);
        self.set_global_num(self.globals.trace_inwater, truth(trace.in_water));
        self.set_global_num(self.globals.trace_inopen, truth(trace.in_open));
        self.set_global_vec(self.globals.trace_endpos, trace.end);
        self.set_global_vec(self.globals.trace_plane_normal, trace.normal);
        self.set_global_num(self.globals.trace_plane_dist, trace.normal.dot(trace.end));
        let ent = hit.ent.unwrap_or(WORLD);
        self.vm.set_global(self.globals.trace_ent, ent as u32);
        Ok(())
    }

    fn find(&mut self) -> Result<()> {
        let (start, field) = (self.arg_ent(0)?, self.vm.parameter(1) as usize);
        let wanted = self.vm.string(self.vm.parameter(2));
        let found = (start + 1..self.entities.len())
            .find(|&ent| !self.is_free(ent) && self.vm.string(self.vm.field(ent, field)) == wanted);
        self.return_ent(found.unwrap_or(WORLD));
        Ok(())
    }

    fn middle(&self, ent: Ent) -> Vec3 {
        let (mins, maxs) = (
            self.vec(ent, self.fields.mins),
            self.vec(ent, self.fields.maxs),
        );
        self.vec(ent, self.fields.origin) + (mins + maxs) * 0.5
    }

    /// Entities in a sphere, chained together.
    fn find_radius(&mut self) {
        let (center, radius) = (self.arg_vec(0), self.arg_num(1));
        let mut chain = WORLD;
        for ent in 1..self.entities.len() {
            if self.is_free(ent)
                || self.solid(ent) == solid::NOT
                || (center - self.middle(ent)).length() > radius
            {
                continue;
            }
            self.set_link_to(ent, self.fields.chain, chain);
            chain = ent;
        }
        self.return_ent(chain);
    }

    fn drop_to_floor(&mut self) -> Result<()> {
        let ent = self.this();
        let origin = self.vec(ent, self.fields.origin);
        let end = origin - Vec3::new(0.0, 0.0, DROP_HEIGHT);
        let hit = self.trace_own(ent, origin, end, Clip::Everything);
        let landed = hit.trace.fraction < 1.0 && !hit.trace.all_solid;
        if landed {
            self.set_vec(ent, self.fields.origin, hit.trace.end);
            self.link(ent, false)?;
            self.set_flag(ent, flag::ON_GROUND, true);
            self.set_link_to(ent, self.fields.groundentity, hit.ent.unwrap_or(WORLD));
        }
        self.return_num(f32::from(landed));
        Ok(())
    }

    /// Helps the player to hit things above or below the line of sight.
    fn aim(&mut self) -> Result<()> {
        let ent = self.arg_ent(0)?;
        let start = self.vec(ent, self.fields.origin) + Vec3::new(0.0, 0.0, 20.0);
        let forward = self.global_vec(self.globals.v_forward);
        let teamplay = self.cvar("teamplay") != 0.0;
        let team = self.num(ent, self.fields.team);
        let is_target = |server: &Self, other: Ent| {
            server.int(other, server.fields.takedamage) == DAMAGE_AIM
                && !(teamplay && team > 0.0 && team == server.num(other, server.fields.team))
        };
        let look = |server: &Self, end: Vec3| {
            let zero = Vec3::ZERO;
            server
                .trace(start, zero, zero, end, Clip::Everything, ent)
                .ent
        };

        let straight = look(self, start + forward * AIM_RANGE);
        let mut best = forward;
        if !straight.is_some_and(|other| is_target(self, other)) {
            let mut best_match = self.cvar("sv_aim");
            for other in 1..self.entities.len() {
                if other == ent || self.is_free(other) || !is_target(self, other) {
                    continue;
                }
                let end = self.middle(other);
                let direction = (end - start).normalize().0;
                let matching = direction.dot(forward);
                if matching < best_match || look(self, end) != Some(other) {
                    continue;
                }
                best_match = matching;
                let to = self.vec(other, self.fields.origin) - self.vec(ent, self.fields.origin);
                let mut aimed = forward * to.dot(forward);
                aimed[2] = to[2];
                best = aimed.normalize().0;
            }
        }
        self.vm.set_vector_result(best.0);
        Ok(())
    }

    /// Console commands. Only those that change the level mean something here.
    fn command(&mut self, text: &str) {
        let mut words = text.split_whitespace();
        match (words.next(), words.next()) {
            (Some("restart"), _) => {
                self.exit.get_or_insert(Exit::Restart);
            }
            (Some("map" | "changelevel"), Some(map)) => self.leave_to(map.into()),
            _ => {}
        }
    }

    fn leave_to(&mut self, map: String) {
        self.exit.get_or_insert(Exit::Map(map));
    }

    fn set_spawn_parameters(&mut self) {
        for i in 0..NUM_SPAWN_PARAMETERS {
            let value = self.player.spawn_parameters[i];
            self.set_global_num(self.globals.parm1 + i, value);
        }
    }

    fn info(&self, ent: Ent, key: &str) -> String {
        match ent {
            WORLD => self.cvars.get(key).cloned().unwrap_or_default(),
            PLAYER if key == "name" => crate::player::NAME.into(),
            _ => String::new(),
        }
    }

    fn write_number(&mut self, destination: i32, value: f32) {
        if !RELIABLE.contains(&destination) {
            return;
        }
        if let Message::Intermission(values) = &mut self.message {
            values.push(value);
            if let &[x, y, z, pitch, yaw, roll] = &values[..] {
                let camera = (Vec3::new(x, y, z), Vec3::new(pitch, yaw, roll));
                self.events.push(Event::Intermission(Some(camera)));
                self.message = Message::None;
            }
            return;
        }
        if value == MESSAGE_FINALE {
            self.message = Message::Finale;
        } else if value == MESSAGE_INTERMISSION {
            match self.dialect {
                Dialect::Quake => self.events.push(Event::Intermission(None)),
                Dialect::QuakeWorld => self.message = Message::Intermission(Vec::new()),
            }
        }
    }

    fn write_text(&mut self, text: String) {
        if let Message::Finale = self.message {
            let text = self.texts.message(&[text]);
            self.events.push(Event::Finale(text));
            self.message = Message::None;
        }
    }

    /// Turns an entity into decoration that costs nothing any more.
    fn make_static(&mut self, ent: Ent) {
        self.statics.push(EntityState {
            number: 0,
            ..self.entity_state(ent)
        });
        self.free(ent);
    }
}
