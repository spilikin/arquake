//! Plays a game, on this computer or on another one.

use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::io;
use std::rc::Rc;

use formats::Bsp;
use pmove::{BUTTON_ATTACK, BUTTON_JUMP, Contents, UserCmd, Vec3, angle_vectors};
use protocol::{
    ClientMessage, Connection, Effect, EntityState, Event, Level, Link, Mode, PlayerInfo,
    PlayerView, Snapshot, TICK, TICK_MSEC, Totals, Update, items, memory,
};
use render::{Camera, Colors, Entity, Fog, Light, Particle};
use server::Host;
use sound::Listener;

use crate::audio::{Audio, OwnSound};
use crate::campaign::Campaigns;
use crate::effects::Effects;
use crate::entities::Entities;
use crate::library::{LEVEL_MODELS, Library};
use crate::messages::Messages;
use crate::predict::Surroundings;
use crate::routes::{Routes, Way};
use crate::view::{Motion, View};

/// Longer pauses are dropped instead of caught up with.
const MAX_FRAME_TIME: f64 = 0.25;

const FORWARD_SPEED: i16 = 400;
const SIDE_SPEED: i16 = 350;
const UP_SPEED: i16 = 200;
/// The player cannot move this far in one command, only be teleported.
const MAX_MOVE: f32 = 64.0;
const PITCH_RANGE: std::ops::RangeInclusive<f32> = -70.0..=80.0;

/// How far the picture of a distant game lies behind its latest snapshot. This
/// hides one that is late or lost.
const REMOTE_DELAY: f64 = 0.06;
/// Differences of the clocks above this are corrected at once.
const MAX_CLOCK_ERROR: f64 = 0.25;
/// Share by which corrected predictions fade per second.
const ERROR_FADE: f32 = 10.0;

const NUM_ITEMS: usize = 32;

#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub sink: bool,
    pub attack: bool,
    pub walk: bool,
}

/// What the renderer has to load.
pub enum Change {
    Level,
    Model(String),
}

pub struct Game {
    campaigns: Rc<Campaigns>,
    /// Of the campaign that is played.
    library: Rc<Library>,
    audio: Rc<Audio>,
    /// If the game runs on this computer.
    host: Option<Host>,
    connection: Connection,
    /// Seconds since the start.
    clock: f64,
    /// Time not yet covered by a movement command.
    pending: f64,
    play: Option<Play>,
    changes: Vec<Change>,
    pub messages: Messages,
    routes: Routes,
    angles: Vec3,
    impulse: u8,
}

/// Fog that turns into another.
struct FogChange {
    from: Fog,
    goal: Fog,
    /// Time when it began.
    start: f64,
    seconds: f64,
}

impl FogChange {
    fn at(&self, time: f64) -> Fog {
        let elapsed = time - self.start;
        if elapsed >= self.seconds {
            return self.goal;
        }
        self.from
            .blend(self.goal, (elapsed / self.seconds).max(0.0) as f32)
    }
}

/// The current level.
struct Play {
    level: Level,
    map: Rc<Bsp>,
    title: String,
    /// Per model, see [`formats::mdl::flags`].
    model_flags: Vec<u32>,
    frags: Vec<i32>,
    pings: HashMap<usize, Ping>,
    /// Latest news of the server. Nothing can be seen before the first.
    snapshot: Option<Snapshot>,
    /// Before and after the latest command.
    previous: PlayerView,
    current: PlayerView,
    /// Where the player would be without the last correction. Fades away.
    error: Vec3,
    entities: Entities,
    /// Time of the server minus own time.
    clock_offset: f64,
    /// Time that is shown. Never goes back.
    shown: f64,
    /// Effects from the future.
    waiting: VecDeque<(f64, Effect)>,
    effects: Effects,
    view: View,
    ending: Option<Ending>,
    fog: FogChange,
    /// When each item was picked up.
    item_times: [f64; NUM_ITEMS],
    hurt_at: f64,
}

pub struct Ending {
    /// Position and angles, unless the view stays with the player.
    camera: Option<(Vec3, Vec3)>,
    pub totals: Totals,
    /// The story, with the time when it began.
    pub text: Option<(f64, String)>,
}

/// What the player sees of the world.
pub struct Scene {
    pub camera: Camera,
    pub entities: Vec<Entity>,
    pub lights: Vec<Light>,
    pub particles: Vec<Particle>,
    /// Colors over the whole screen, with their opacity.
    pub tints: Vec<[f32; 4]>,
    pub fog: Fog,
}

/// How far away a player is.
#[derive(Clone, Copy)]
pub struct Ping {
    pub milliseconds: u32,
    pub is_relayed: bool,
}

pub struct Score<'a> {
    pub player: usize,
    pub info: &'a PlayerInfo,
    pub frags: i32,
    /// Nothing for whoever hosts the game.
    pub ping: Option<Ping>,
}

/// What the status bar shows.
pub struct Status<'a> {
    pub player: &'a PlayerView,
    pub time: f64,
    pub title: &'a str,
    pub mode: Mode,
    pub totals: Totals,
    pub item_times: &'a [f64; NUM_ITEMS],
    pub hurt_at: f64,
    pub ending: Option<&'a Ending>,
    /// The best first.
    pub scores: Vec<Score<'a>>,
    /// Number of the own player.
    pub own: usize,
    pub speed: f32,
}

impl Game {
    /// A game on this computer. Others can join if the host listens.
    pub fn host(
        campaigns: Rc<Campaigns>,
        audio: Rc<Audio>,
        mut host: Host,
        info: PlayerInfo,
    ) -> Self {
        let (own, other) = memory::pair();
        host.connect(Box::new(other));
        Self::new(campaigns, audio, Some(host), Box::new(own), info)
    }

    /// Joins a game on another computer.
    pub fn join(
        campaigns: Rc<Campaigns>,
        audio: Rc<Audio>,
        link: Box<dyn Link>,
        info: PlayerInfo,
    ) -> Self {
        Self::new(campaigns, audio, None, link, info)
    }

    fn new(
        campaigns: Rc<Campaigns>,
        audio: Rc<Audio>,
        host: Option<Host>,
        link: Box<dyn Link>,
        info: PlayerInfo,
    ) -> Self {
        Self {
            library: Rc::clone(&campaigns.main),
            campaigns,
            audio,
            host,
            connection: Connection::new(link, info, 0.0),
            clock: 0.0,
            pending: 0.0,
            play: None,
            changes: Vec::new(),
            messages: Messages::default(),
            routes: Routes::default(),
            angles: Vec3::ZERO,
            impulse: 0,
        }
    }

    pub fn library(&self) -> &Rc<Library> {
        &self.library
    }

    /// The level and its map, once there is something to see.
    pub fn level(&self) -> Option<(&Level, &Rc<Bsp>)> {
        let play = self.play.as_ref()?;
        play.snapshot.as_ref()?;
        Some((&play.level, &play.map))
    }

    pub fn host_mut(&mut self) -> Option<&mut Host> {
        self.host.as_mut()
    }

    /// Whether nobody else minds a pause.
    pub fn is_single(&self) -> bool {
        self.host.as_ref().is_some_and(|h| h.mode() == Mode::Single)
    }

    pub fn is_remote(&self) -> bool {
        self.host.is_none()
    }

    /// News for the renderer since the last call.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// Current time for messages.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    pub fn send(&mut self, message: &ClientMessage) {
        self.connection.send(message);
    }

    pub fn leave(&mut self) {
        self.connection.leave(self.clock);
        self.audio.stop_all();
    }

    /// Weapon keys. The game sees the last one pressed.
    pub fn select(&mut self, impulse: u8) {
        self.impulse = impulse;
    }

    /// Turns the view, in degrees to the right and down.
    pub fn turn(&mut self, right: f32, down: f32) {
        if self.play.as_ref().is_some_and(|play| play.ending.is_some()) {
            return;
        }
        self.angles[1] = (self.angles[1] - right).rem_euclid(360.0);
        self.angles[0] = (self.angles[0] + down).clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
    }

    /// Runs the commands that fit into `frame_time`.
    pub fn advance(&mut self, frame_time: f64, input: Input) -> Result<(), Box<dyn Error>> {
        self.pending += frame_time.min(MAX_FRAME_TIME);
        while self.pending >= TICK {
            self.pending -= TICK;
            self.clock += TICK;
            self.step(input)?;
        }
        Ok(())
    }

    fn step(&mut self, input: Input) -> Result<(), Box<dyn Error>> {
        if self.host.is_none() {
            self.receive()?;
        }
        let is_playing = self.level().is_some();
        if is_playing {
            let cmd = self.command(input);
            self.connection.command(cmd);
        }
        self.connection.transmit(self.clock).map_err(explain)?;
        if let Some(host) = &mut self.host {
            host.tick()?;
            self.receive()?;
        }
        if let Some(play) = &mut self.play {
            play.predict(&self.connection);
        }
        Ok(())
    }

    fn command(&mut self, input: Input) -> UserCmd {
        let axis = |plus: bool, minus: bool, speed: i16| {
            let speed = if input.walk { speed / 2 } else { speed };
            (i16::from(plus) - i16::from(minus)) * speed
        };
        let button = |on: bool, button: u8| if on { button } else { 0 };
        let is_flying = self.play.as_ref().is_some_and(|p| p.current.is_flying);
        UserCmd {
            msec: TICK_MSEC,
            angles: self.angles,
            forward_move: axis(input.forward, input.back, FORWARD_SPEED),
            side_move: axis(input.right, input.left, SIDE_SPEED),
            up_move: axis(is_flying && input.jump, input.sink, UP_SPEED),
            buttons: button(input.attack, BUTTON_ATTACK) | button(input.jump, BUTTON_JUMP),
            impulse: std::mem::take(&mut self.impulse),
        }
    }

    fn receive(&mut self) -> Result<(), Box<dyn Error>> {
        for update in self.connection.receive(self.clock).map_err(explain)? {
            match update {
                Update::Level(level) => self.enter(*level)?,
                Update::Event(event) => self.handle(event),
                Update::Snapshot(snapshot) => {
                    let (clock, is_local) = (self.clock, self.connection.is_local());
                    if let Some(play) = &mut self.play {
                        play.accept(*snapshot, clock, is_local);
                    }
                }
            }
        }
        Ok(())
    }

    fn enter(&mut self, level: Level) -> Result<(), Box<dyn Error>> {
        if level.campaign != self.library.campaign {
            self.library = self.campaigns.library(&level.campaign)?;
        }
        let loaded = self.library.load_map(&level.map, Some(level.checksum))?;
        self.audio.set_library(&self.library);
        self.audio.load(&level.sounds, &level.ambients);
        // Map makers name the track by its number.
        let world = loaded.bsp.entities.first();
        let track = world.and_then(|world| world.get("sounds")?.trim().parse().ok());
        self.audio.play_music(track.unwrap_or(0));
        self.messages = Messages::default();
        self.angles = Vec3::ZERO;
        self.connection.ready(level.number);
        let is_there = |player| level.players.iter().any(|(number, _)| *number == player);
        self.routes.keep_only(is_there);
        self.changes.clear();
        self.changes.push(Change::Level);
        let play = Play::new(level, loaded.bsp, &self.library);
        self.messages.center(play.title.clone(), self.clock);
        self.play = Some(play);
        Ok(())
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Print(text) => self.messages.print(&text, self.clock),
            Event::Chat(text) => {
                self.messages.print(&text, self.clock);
                self.audio.play(OwnSound::Talk);
            }
            Event::Center(text) => self.messages.center(text, self.clock),
            Event::Turn(angles) => self.angles = Vec3::new(angles[0], angles[1], 0.0),
            Event::Track(track) => self.audio.play_music(track),
            event => {
                match event {
                    Event::Ping(player, milliseconds, is_relayed) => {
                        let ping = Ping {
                            milliseconds,
                            is_relayed,
                        };
                        self.tell_route(player, ping);
                    }
                    Event::Player(player, None) => self.routes.forget(player),
                    _ => {}
                }
                if let Some(play) = &mut self.play {
                    play.handle(event, &self.library, &self.audio, &mut self.changes);
                }
            }
        }
    }

    /// Guests learn about their own connection, the host about all of them.
    fn tell_route(&mut self, player: usize, ping: Ping) {
        let Some(play) = &self.play else {
            return;
        };
        if self.host.is_none() && player != play.level.player {
            return;
        }
        let Some(way) = self.routes.update(player, ping) else {
            return;
        };
        let way = match way {
            Way::Direct => "directly",
            Way::Relay => "through a relay",
        };
        let info = play.level.players.iter().find(|(n, _)| *n == player);
        let who = match info {
            Some((_, info)) if self.host.is_some() => format!("{} is connected", info.name),
            _ => "Connected".into(),
        };
        let text = format!("{who} {way}, {} ms\n", ping.milliseconds);
        self.messages.print(&text, self.clock);
    }

    /// Draws up the scene. `frame_time` is 0 while the game pauses.
    pub fn scene(&mut self, frame_time: f64) -> Option<Scene> {
        self.level()?;
        let time = self.clock + self.pending;
        let blend = (self.pending / TICK) as f32;
        let play = self.play.as_mut()?;
        Some(play.scene(
            self.angles,
            blend,
            frame_time,
            time,
            &self.library,
            &self.audio,
        ))
    }

    /// Brightness per light style.
    pub fn light_styles(&self) -> [f32; render::NUM_LIGHT_STYLES] {
        let play = self.play.as_ref();
        let step = play.map_or(0, |play| (play.shown * 10.0) as usize);
        std::array::from_fn(|style| {
            let letters = play.and_then(|play| play.level.light_styles.get(style));
            match letters.map_or(&[][..], |letters| letters.as_bytes()) {
                [] => 1.0,
                letters => {
                    f32::from(letters[step % letters.len()].saturating_sub(b'a')) * 22.0 / 256.0
                }
            }
        })
    }

    /// Time that drives animations.
    pub fn shown_time(&self) -> f64 {
        self.play.as_ref().map_or(0.0, |play| play.shown)
    }

    pub fn status(&self) -> Option<Status<'_>> {
        let play = self.play.as_ref()?;
        let snapshot = play.snapshot.as_ref()?;
        let players = play.level.players.iter();
        let mut scores: Vec<_> = players
            .map(|(player, info)| Score {
                player: *player,
                info,
                frags: play.frags.get(*player).copied().unwrap_or(0),
                ping: play.pings.get(player).copied(),
            })
            .collect();
        scores.sort_by_key(|score| (std::cmp::Reverse(score.frags), score.player));
        Some(Status {
            player: &snapshot.player,
            time: play.shown,
            title: &play.title,
            mode: play.level.mode,
            totals: snapshot.totals,
            item_times: &play.item_times,
            hurt_at: play.hurt_at,
            ending: play.ending.as_ref(),
            scores,
            own: play.level.player,
            speed: play.current.velocity[0].hypot(play.current.velocity[1]),
        })
    }
}

/// Errors of the connection in words for the player.
fn explain(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::TimedOut => "the server does not answer".into(),
        _ => e.to_string(),
    }
}

impl Play {
    fn new(level: Level, map: Rc<Bsp>, library: &Library) -> Self {
        let blank = PlayerView::default();
        Self {
            title: library.title(&map),
            model_flags: level
                .models
                .iter()
                .map(|m| library.model_flags(m))
                .collect(),
            frags: vec![0; level.max_players + 1],
            pings: HashMap::new(),
            snapshot: None,
            previous: blank,
            current: blank,
            error: Vec3::ZERO,
            entities: Entities::new(level.statics.clone()),
            clock_offset: 0.0,
            shown: 0.0,
            waiting: VecDeque::new(),
            effects: Effects::default(),
            view: View::default(),
            ending: None,
            fog: FogChange {
                from: Fog::of(&map),
                goal: Fog::of(&map),
                start: 0.0,
                seconds: 0.0,
            },
            item_times: [f64::NEG_INFINITY; NUM_ITEMS],
            hurt_at: f64::NEG_INFINITY,
            level,
            map,
        }
    }

    fn accept(&mut self, snapshot: Snapshot, clock: f64, is_local: bool) {
        // A local server runs one step ahead of what is shown, so that there
        // is something to glide to.
        let delay = if is_local { TICK } else { REMOTE_DELAY };
        let offset = snapshot.time - delay - clock;
        let error = offset - self.clock_offset;
        if is_local || self.snapshot.is_none() || error.abs() > MAX_CLOCK_ERROR {
            self.clock_offset = offset;
        } else {
            self.clock_offset += error * 0.05;
        }
        let known = self.snapshot.as_ref().map_or(!0, |s| s.player.items);
        for (i, time) in self.item_times.iter_mut().enumerate() {
            if snapshot.player.items & !known & (1 << i) != 0 {
                *time = snapshot.time;
            }
        }
        if self.snapshot.is_none() {
            (self.previous, self.current) = (snapshot.player, snapshot.player);
            self.shown = snapshot.time - delay;
        }
        self.entities.add(snapshot.time, snapshot.entities.clone());
        let effects = snapshot.effects.iter().map(|&e| (snapshot.time, e));
        self.waiting.extend(effects);
        self.snapshot = Some(snapshot);
    }

    fn handle(
        &mut self,
        event: Event,
        library: &Library,
        audio: &Audio,
        changes: &mut Vec<Change>,
    ) {
        match event {
            Event::Flash => self.view.flash(),
            Event::Intermission(camera) => {
                let totals = self
                    .snapshot
                    .as_ref()
                    .map_or_else(Totals::default, |s| s.totals);
                self.ending = Some(Ending {
                    camera,
                    totals,
                    text: None,
                });
            }
            Event::Finale(text) => {
                let totals = self
                    .snapshot
                    .as_ref()
                    .map_or_else(Totals::default, |s| s.totals);
                let camera = self.ending.take().and_then(|ending| ending.camera);
                self.ending = Some(Ending {
                    camera,
                    totals,
                    text: Some((self.shown, text)),
                });
            }
            Event::LightStyle(style, text) => {
                if let Some(place) = self.level.light_styles.get_mut(style) {
                    *place = text;
                }
            }
            Event::Model(name) => {
                self.model_flags.push(library.model_flags(&name));
                self.level.models.push(name.clone());
                changes.push(Change::Model(name));
            }
            Event::Sound(name) => {
                audio.add(&name);
                self.level.sounds.push(name);
            }
            Event::Static(entity) => self.entities.statics.push(entity),
            Event::Player(player, info) => {
                let players = &mut self.level.players;
                players.retain(|(number, _)| *number != player);
                if info.is_none() {
                    self.pings.remove(&player);
                }
                players.extend(info.map(|info| (player, info)));
            }
            Event::Score(player, frags) => {
                if let Some(place) = self.frags.get_mut(player) {
                    *place = frags;
                }
            }
            Event::Ping(player, milliseconds, is_relayed) => {
                let ping = Ping {
                    milliseconds,
                    is_relayed,
                };
                self.pings.insert(player, ping);
            }
            Event::Print(_)
            | Event::Center(_)
            | Event::Turn(_)
            | Event::Track(_)
            | Event::Chat(_) => {}
            Event::Fog([density, red, green, blue], seconds) => {
                let goal = Fog {
                    density: density.max(0.0),
                    color: [red, green, blue].map(|c| c.clamp(0.0, 1.0)),
                    sky: self.fog.goal.sky,
                };
                self.fog = FogChange {
                    from: self.fog.at(self.shown),
                    goal,
                    start: self.shown,
                    seconds: f64::from(seconds.max(0.0)),
                };
            }
        }
    }

    /// Moves the player by the commands that the server has not confirmed.
    fn predict(&mut self, connection: &Connection) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let surroundings = Surroundings {
            map: &self.map,
            models: &self.level.models,
            entities: &snapshot.entities,
        };
        let path = surroundings.run(&snapshot.player, connection.open_commands());
        let last = std::mem::replace(
            &mut self.current,
            path.last().copied().unwrap_or(snapshot.player),
        );
        self.previous = match path.len() {
            0 => last,
            1 => snapshot.player,
            n => path[n - 2],
        };
        // The same moment, as it was predicted before.
        let correction = last.origin - self.previous.origin;
        self.error = if correction.length() > MAX_MOVE {
            Vec3::ZERO
        } else {
            self.error + correction
        };
    }

    fn scene(
        &mut self,
        angles: Vec3,
        blend: f32,
        frame_time: f64,
        clock: f64,
        library: &Library,
        audio: &Audio,
    ) -> Scene {
        self.shown = self.shown.max(clock + self.clock_offset);
        let seconds = frame_time as f32;
        self.error = self.error * (1.0 - ERROR_FADE * seconds).max(0.0);
        let origin = self.origin(blend);

        self.effects.advance(seconds);
        let mut entities: Vec<Entity> = Vec::new();
        for mut shown in self.entities.at(self.shown) {
            let flags = self.model_flags.get(shown.state.model).copied();
            self.effects.follow(&shown, flags.unwrap_or(0));
            shown.entity.colors = self.colors_of(&shown.state);
            entities.push(shown.entity);
        }
        while self
            .waiting
            .front()
            .is_some_and(|(t, _)| *t <= self.shown + TICK)
        {
            if let Some((_, effect)) = self.waiting.pop_front() {
                self.show(effect, origin, angles, audio);
            }
        }
        self.glow(origin);
        entities.extend(
            self.effects
                .entities(self.shown, (self.level.player, origin)),
        );

        let camera = self.camera(origin, angles, frame_time);
        entities.extend(self.weapon(&camera, angles));
        let leaf = &self.map.leafs[self.map.leaf_at(camera.position.0)];
        let (_, right) = angle_vectors(camera.angles);
        let listener = Listener {
            origin: camera.position,
            right,
            entity: self.level.player,
        };
        audio.listen(listener, leaf.ambience);

        let mut tints: Vec<[f32; 4]> = liquid_tint(leaf.contents).into_iter().collect();
        if self.ending.is_none() {
            tints.extend(power_tint(self.current.items));
            tints.extend(self.view.tints());
        }
        Scene {
            camera,
            entities,
            lights: self.effects.lights(),
            particles: self.effects.particles(library.palette()),
            tints,
            fog: self.fog.at(self.shown),
        }
    }

    fn colors_of(&self, state: &EntityState) -> Option<Colors> {
        let mut players = self.level.players.iter();
        let (_, info) = players.find(|(number, _)| state.colors != 0 && *number == state.colors)?;
        Some(Colors {
            shirt: info.shirt,
            pants: info.pants,
        })
    }

    fn show(&mut self, effect: Effect, origin: Vec3, angles: Vec3, audio: &Audio) {
        match effect {
            Effect::Sound(start) => audio.start(&start),
            Effect::StopSound(entity, channel) => audio.stop(entity, channel),
            Effect::Particles(origin, direction, color, count) => {
                // The largest number stands for an explosion.
                if count == u8::MAX {
                    let impact = protocol::Impact::Explosion;
                    self.effects.impact(impact, origin, self.shown, audio);
                } else {
                    self.effects
                        .splash(origin, direction, color, u32::from(count));
                }
            }
            Effect::Impact(impact, origin) => {
                self.effects.impact(impact, origin, self.shown, audio);
            }
            Effect::Beam(kind, entity, start, end) => {
                self.effects.beam(kind, entity, start, end, self.shown);
            }
            Effect::Muzzle(entity) => {
                let place = if entity == self.level.player {
                    let (forward, _) = angle_vectors(angles);
                    Some(origin + forward * 18.0)
                } else {
                    self.entities.origin(entity)
                };
                if let Some(place) = place {
                    self.effects.muzzle_flash(entity, place);
                }
            }
            Effect::Kick(degrees) => self.view.kick(degrees),
            Effect::Damage(health, armor, from) => {
                self.hurt_at = self.shown;
                self.view.hurt(health, armor, from - origin, angles);
            }
        }
    }

    /// The player's own light. The player is not among the entities.
    fn glow(&mut self, origin: Vec3) {
        let has = |item| self.current.items & item != 0 && self.current.health > 0;
        let mut lights = 0;
        if has(items::QUAD) {
            lights |= protocol::effects::QUAD_LIGHT;
        }
        if has(items::INVULNERABILITY) {
            lights |= protocol::effects::PENTAGRAM_LIGHT;
        }
        if lights != 0 {
            self.effects.glow(lights, origin);
        }
    }

    /// Draws between the last two positions, so motion stays smooth at any
    /// display rate.
    fn origin(&self, blend: f32) -> Vec3 {
        let from = self.previous.origin;
        let moved = self.current.origin - from;
        if moved.length() > MAX_MOVE {
            return self.current.origin;
        }
        from + moved * blend + self.error
    }

    fn camera(&mut self, origin: Vec3, angles: Vec3, frame_time: f64) -> Camera {
        let player = &self.current;
        if let Some(Ending { camera, .. }) = &self.ending {
            let own = (origin + player.view_offset, angles);
            let (position, angles) = camera.unwrap_or(own);
            return Camera { position, angles };
        }
        let motion = Motion {
            origin,
            velocity: player.velocity,
            view_offset: player.view_offset,
            on_ground: player.on_ground,
            flying: player.is_flying,
            dead: player.health <= 0,
        };
        let mut camera = self.view.update(&motion, angles, frame_time);
        camera.angles = camera.angles + player.punch;
        camera
    }

    /// The weapon in front of the camera.
    fn weapon(&self, camera: &Camera, angles: Vec3) -> Option<Entity> {
        let player = &self.current;
        let is_hidden = self.ending.is_some()
            || player.health <= 0
            || player.is_flying
            || player.items & items::INVISIBILITY != 0;
        if is_hidden || player.weapon_model == 0 {
            return None;
        }
        let (forward, _) = angle_vectors(angles);
        Some(Entity {
            model: LEVEL_MODELS + player.weapon_model,
            origin: camera.position + forward * (self.view.bob() * 0.4),
            angles: Vec3::new(-angles[0], angles[1], 0.0),
            frame: player.weapon_frame,
            previous_frame: player.weapon_frame,
            blend: 1.0,
            skin: 0,
            colors: None,
            in_hand: true,
            opacity: 1.0,
        })
    }
}

fn liquid_tint(contents: Contents) -> Option<[f32; 4]> {
    match contents {
        Contents::WATER => Some([0.51, 0.31, 0.2, 0.5]),
        Contents::SLIME => Some([0.0, 0.1, 0.02, 0.59]),
        Contents::LAVA => Some([1.0, 0.31, 0.0, 0.59]),
        _ => None,
    }
}

fn power_tint(owned: u32) -> Option<[f32; 4]> {
    let tints = [
        (items::QUAD, [0.0, 0.0, 1.0, 0.12]),
        (items::SUIT, [0.0, 1.0, 0.0, 0.08]),
        (items::INVISIBILITY, [0.39, 0.39, 0.39, 0.39]),
        (items::INVULNERABILITY, [1.0, 1.0, 0.0, 0.12]),
    ];
    let mut active = tints.iter().filter(|(item, _)| owned & item != 0);
    active.next().map(|(_, tint)| *tint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::memory::BadLink;
    use server::Settings;
    use std::path::{Path, PathBuf};

    fn library() -> Rc<Library> {
        let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            PathBuf::from,
        );
        Rc::new(Library::open(&data.join("id1"), None).unwrap())
    }

    /// Walks forward and returns how far each frame moved.
    fn walk(loss: f64, delay: u64) -> Vec<f32> {
        const FRAMES: usize = 100;
        let library = library();
        let audio = Rc::new(Audio::silent(Rc::clone(&library)));
        let settings = Settings {
            mode: Mode::Coop,
            max_players: 2,
            ..Settings::default()
        };
        let source = library.source(Mode::Coop).unwrap();
        let mut host = Host::new(source, settings, "e1m1").unwrap();
        let (a, b) = memory::pair();
        host.connect(Box::new(BadLink::new(a, loss, delay, 1)));
        let link = Box::new(BadLink::new(b, loss, delay, 2));
        let mut game = Game::join(
            Rc::new(Campaigns::only(library)),
            audio,
            link,
            PlayerInfo::default(),
        );
        let mut step = |input: Input| {
            host.tick().unwrap();
            game.advance(TICK, input).unwrap();
            game.scene(TICK).map(|scene| scene.camera.position)
        };
        for _ in 0..200 {
            step(Input::default());
        }
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let mut last = step(Input::default()).unwrap();
        let mut moves = Vec::new();
        for _ in 0..FRAMES {
            let position = step(forward).unwrap();
            moves.push((position[1] - last[1]).abs());
            last = position;
        }
        moves
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn bad_connections_do_not_delay_or_shake_the_own_movement() {
        let good = walk(0.0, 0);
        let bad = walk(0.1, 6);
        assert!(good.iter().sum::<f32>() > 200.0);
        for (i, (good, bad)) in good.iter().zip(&bad).enumerate() {
            assert!((good - bad).abs() < 0.5, "frame {i}: {good} and {bad}");
        }
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn guests_and_host_learn_how_they_are_connected() {
        struct Relayed(Box<dyn Link>);
        impl Link for Relayed {
            fn send(&mut self, packet: &[u8]) -> std::io::Result<()> {
                self.0.send(packet)
            }
            fn receive(&mut self) -> std::io::Result<Option<Vec<u8>>> {
                self.0.receive()
            }
            fn is_relayed(&self) -> bool {
                true
            }
        }
        let library = library();
        let audio = Rc::new(Audio::silent(Rc::clone(&library)));
        let source = library.source(Mode::Coop).unwrap();
        let settings = Settings {
            mode: Mode::Coop,
            max_players: 3,
            ..Settings::default()
        };
        let campaigns = Rc::new(Campaigns::only(library));
        let mut host = Host::new(source, settings, "e1m1").unwrap();
        let mut guests = [false, true].map(|is_relayed| {
            let (a, b) = memory::pair();
            let a = Box::new(BadLink::new(a, 0.0, 0, 1));
            host.connect(if is_relayed { Box::new(Relayed(a)) } else { a });
            let link = Box::new(BadLink::new(b, 0.0, 0, 2));
            let info = PlayerInfo {
                name: if is_relayed { "Far" } else { "Near" }.into(),
                ..PlayerInfo::default()
            };
            Game::join(Rc::clone(&campaigns), Rc::clone(&audio), link, info)
        });
        let own = PlayerInfo::default();
        let mut game = Game::host(campaigns, audio, host, own);
        let mut heard = [const { Vec::<String>::new() }; 3];
        for _ in 0..900 {
            game.advance(TICK, Input::default()).unwrap();
            for guest in &mut guests {
                guest.advance(TICK, Input::default()).unwrap();
            }
            let all = [&game, &guests[0], &guests[1]];
            for (heard, game) in heard.iter_mut().zip(all) {
                for line in game.messages.log(game.clock) {
                    let line = line.split(',').next().unwrap();
                    if line.contains("onnected") && !heard.iter().any(|h| h == line) {
                        heard.push(line.into());
                    }
                }
            }
        }
        let [host, near, far] = heard;
        let expected = [
            "Near is connected directly",
            "Far is connected through a relay",
        ];
        assert_eq!(host, expected);
        assert_eq!(near, ["Connected directly"]);
        assert_eq!(far, ["Connected through a relay"]);
    }
}
