use std::error::Error;

use pmove::{BUTTON_ATTACK, BUTTON_JUMP, UserCmd, Vec3, angle_vectors};
use render::{Camera, Entity, Frame, Place, Text};
use server::{Carried, Event, Exit, PlayerView, Server};

use crate::entities::Entities;
use crate::level::Library;
use crate::messages::{Messages, results};
use crate::view::{Motion, View};

/// Movement depends on the command length. 13 ms is what the original sent
/// at its limit of 72 frames per second.
const COMMAND_MSEC: u8 = 13;
const COMMAND_TIME: f64 = COMMAND_MSEC as f64 / 1000.0;
/// Longer pauses are dropped instead of caught up with.
const MAX_FRAME_TIME: f64 = 0.25;

const FORWARD_SPEED: i16 = 400;
const SIDE_SPEED: i16 = 350;
const UP_SPEED: i16 = 200;
/// The player cannot move this far in one command, only be teleported.
const MAX_MOVE: f32 = 64.0;
const SENSITIVITY: f64 = 3.0;
const DEGREES_PER_COUNT: f64 = 0.022;
const PITCH_RANGE: std::ops::RangeInclusive<f32> = -70.0..=80.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub sink: bool,
    pub attack: bool,
}

pub struct Game {
    library: Library,
    server: Server,
    map: String,
    title: String,
    /// What the player had when the level began.
    carried: Option<Carried>,
    /// Shows the horizontal speed, to practice strafe jumping.
    pub show_speed: bool,
    level_changed: bool,
    previous: PlayerView,
    current: PlayerView,
    entities: Entities,
    messages: Messages,
    intermission: Option<Intermission>,
    angles: Vec3,
    impulse: u8,
    view: View,
    time: f64,
    /// Time not yet covered by a movement command.
    pending: f64,
}

struct Intermission {
    /// Position and angles, unless the view stays with the player.
    camera: Option<(Vec3, Vec3)>,
    text: String,
}

impl Game {
    pub fn new(library: Library, map: &str) -> Result<Self, Box<dyn Error>> {
        let server = library.start(map, library.skill(), None)?;
        let player = server.player();
        let mut game = Self {
            title: String::new(),
            library,
            server,
            map: map.into(),
            carried: None,
            show_speed: true,
            level_changed: false,
            previous: player,
            current: player,
            entities: Entities::default(),
            messages: Messages::default(),
            intermission: None,
            angles: Vec3::ZERO,
            impulse: 0,
            view: View::default(),
            time: 0.0,
            pending: 0.0,
        };
        game.enter();
        Ok(game)
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    /// Whether another level has started since the last call.
    pub fn take_level_change(&mut self) -> bool {
        std::mem::take(&mut self.level_changed)
    }

    fn change_level(&mut self, exit: Exit) -> Result<(), Box<dyn Error>> {
        if let Exit::Map(map) = exit {
            self.carried = Some(self.server.carry_over()?);
            self.map = map;
        }
        let skill = self.server.skill();
        self.server = self
            .library
            .start(&self.map, skill, self.carried.as_ref())?;
        self.enter();
        Ok(())
    }

    fn enter(&mut self) {
        self.level_changed = true;
        self.current = self.server.player();
        self.previous = self.current;
        self.angles = self.server.take_view_angles().unwrap_or_default();
        self.entities = Entities::default();
        self.entities.update(self.server.entities(), self.time);
        self.intermission = None;
        self.messages = Messages::default();
        self.title = self.library.title(self.server.map());
        self.messages.center(self.title.clone(), self.time);
        self.pending = 0.0;
    }

    pub fn restart(&mut self) -> Result<(), Box<dyn Error>> {
        self.change_level(Exit::Restart)
    }

    pub fn toggle_flying(&mut self) {
        self.server.toggle_flying();
    }

    /// Weapon keys. The game sees the last one pressed.
    pub fn select(&mut self, impulse: u8) {
        self.impulse = impulse;
    }

    pub fn turn(&mut self, dx: f64, dy: f64) {
        let scale = SENSITIVITY * DEGREES_PER_COUNT;
        self.angles[1] = (self.angles[1] - (dx * scale) as f32).rem_euclid(360.0);
        self.angles[0] =
            (self.angles[0] + (dy * scale) as f32).clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
    }

    /// Runs the commands that fit into `frame_time` and returns what to draw.
    pub fn advance(&mut self, frame_time: f64, input: Input) -> Result<Frame, Box<dyn Error>> {
        let frame_time = frame_time.min(MAX_FRAME_TIME);
        self.time += frame_time;
        self.pending += frame_time;
        while self.pending >= COMMAND_TIME {
            self.pending -= COMMAND_TIME;
            self.run_command(input)?;
        }

        // Draw between the last two positions, so motion stays smooth at any
        // display rate.
        let blend = (self.pending / COMMAND_TIME) as f32;
        let camera = self.camera(blend, frame_time);
        let mut entities = self.entities.at(self.time, blend);
        entities.extend(self.weapon(&camera));
        Ok(Frame {
            entities,
            texts: self.texts(),
            light_styles: light_styles(&self.server, self.time),
            time: self.time,
            camera,
        })
    }

    fn camera(&mut self, blend: f32, frame_time: f64) -> Camera {
        let player = &self.current;
        let from = self.previous.origin;
        let moved = player.origin - from;
        let origin = if moved.length() > MAX_MOVE {
            player.origin
        } else {
            from + moved * blend
        };
        if let Some(Intermission { camera, .. }) = &self.intermission {
            let own = (origin + player.view_offset, self.angles);
            let (position, angles) = camera.unwrap_or(own);
            return Camera { position, angles };
        }
        let motion = Motion {
            origin,
            velocity: player.velocity,
            view_offset: player.view_offset,
            on_ground: player.on_ground,
            flying: self.server.is_flying(),
            dead: player.health <= 0,
        };
        let mut camera = self.view.update(&motion, self.angles, frame_time);
        camera.angles = camera.angles + player.punch;
        camera
    }

    /// The weapon in front of the camera.
    fn weapon(&self, camera: &Camera) -> Option<Entity> {
        let player = &self.current;
        let hidden = self.intermission.is_some() || player.health <= 0 || self.server.is_flying();
        if hidden || player.weapon_model == 0 {
            return None;
        }
        let (forward, _) = angle_vectors(self.angles);
        Some(Entity {
            model: player.weapon_model,
            origin: camera.position + forward * (self.view.bob() * 0.4),
            angles: Vec3::new(-self.angles[0], self.angles[1], 0.0),
            frame: player.weapon_frame,
            previous_frame: player.weapon_frame,
            blend: 1.0,
            skin: 0,
            in_hand: true,
        })
    }

    fn texts(&self) -> Vec<Text> {
        if let Some(intermission) = &self.intermission {
            return vec![Text {
                place: Place::Middle,
                text: intermission.text.clone(),
            }];
        }
        let mut texts = self.messages.at(self.time);
        let player = &self.current;
        let mut status = format!(
            "health {}   armor {}   ammo {}",
            player.health.max(0),
            player.armor,
            player.ammo
        );
        if self.show_speed {
            status = format!("{:.0}\n\n{status}", self.speed());
        }
        texts.push(Text {
            place: Place::Bottom,
            text: status,
        });
        texts
    }

    fn speed(&self) -> f32 {
        self.current.velocity[0].hypot(self.current.velocity[1])
    }

    fn run_command(&mut self, input: Input) -> Result<(), Box<dyn Error>> {
        let axis = |plus: bool, minus: bool, speed: i16| (plus as i16 - minus as i16) * speed;
        let button = |on: bool, button: u8| if on { button } else { 0 };
        let flying = self.server.is_flying();
        let cmd = UserCmd {
            msec: COMMAND_MSEC,
            angles: self.angles,
            forward_move: axis(input.forward, input.back, FORWARD_SPEED),
            side_move: axis(input.right, input.left, SIDE_SPEED),
            up_move: axis(flying && input.jump, input.sink, UP_SPEED),
            buttons: button(input.attack, BUTTON_ATTACK) | button(input.jump, BUTTON_JUMP),
            impulse: std::mem::take(&mut self.impulse),
        };
        self.server.run_command(&cmd)?;
        self.previous = std::mem::replace(&mut self.current, self.server.player());
        if let Some(angles) = self.server.take_view_angles() {
            self.angles = angles;
        }
        self.entities.update(self.server.entities(), self.time);
        for event in self.server.take_events() {
            self.show(event);
        }
        if let Some(exit) = self.server.exit().cloned() {
            self.change_level(exit)?;
        }
        Ok(())
    }

    fn show(&mut self, event: Event) {
        match event {
            Event::Print(text) => self.messages.print(&text, self.time),
            Event::Center(text) => self.messages.center(text, self.time),
            Event::Intermission(camera) => {
                self.intermission = Some(Intermission {
                    camera,
                    text: results(&self.title, &self.server.totals()),
                });
            }
            Event::Finale(text) => {
                let camera = self.intermission.take().and_then(|i| i.camera);
                self.intermission = Some(Intermission { camera, text });
            }
        }
    }
}

fn light_styles(server: &Server, time: f64) -> [f32; render::NUM_LIGHT_STYLES] {
    let step = (time * 10.0) as usize;
    std::array::from_fn(|style| match server.light_style(style).as_bytes() {
        [] => 1.0,
        letters => f32::from(letters[step % letters.len()].saturating_sub(b'a')) * 22.0 / 256.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e1m1() -> Game {
        let dir = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            Into::into,
        );
        let files = formats::GameFiles::open(dir.join("id1")).unwrap();
        Game::new(Library::new(files, 1, false).unwrap(), "e1m1").unwrap()
    }

    const FORWARD: Input = Input {
        forward: true,
        back: false,
        left: false,
        right: false,
        jump: false,
        sink: false,
        attack: false,
    };

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn display_rate_does_not_change_movement() {
        let end = |rate: u32| {
            let mut game = e1m1();
            for _ in 0..rate {
                game.advance(1.0 / f64::from(rate), FORWARD).unwrap();
            }
            // A command more or less may fit in, depending on rounding.
            game.current.origin[1]
        };
        let start = e1m1().current.origin[1];
        assert!((end(60) - start).abs() > 200.0);
        assert!((end(60) - end(144)).abs() < 5.0);
        assert!((end(60) - end(30)).abs() < 5.0);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn running_reaches_full_speed_and_restart_resets() {
        let mut game = e1m1();
        assert!(game.take_level_change());
        let start = game.current.origin;
        // The floor is level this far, then steps lead down.
        for _ in 0..12 {
            game.advance(1.0 / 60.0, FORWARD).unwrap();
        }
        assert!(game.current.on_ground);
        assert!((game.speed() - 320.0).abs() < 1.0, "{}", game.speed());
        assert!(!game.take_level_change());
        game.restart().unwrap();
        assert!(game.take_level_change());
        assert_eq!(game.current.origin, start);
        assert_eq!(game.speed(), 0.0);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn frames_show_the_weapon_and_the_status() {
        let mut game = e1m1();
        let frame = game.advance(0.1, Input::default()).unwrap();
        assert_eq!(frame.entities.iter().filter(|e| e.in_hand).count(), 1);
        let status = &frame.texts.last().unwrap().text;
        assert!(status.contains("health 100") && status.contains("ammo 25"));
        game.toggle_flying();
        let frame = game.advance(0.1, Input::default()).unwrap();
        assert!(!frame.entities.iter().any(|e| e.in_hand));
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn the_next_level_keeps_the_ammo_and_dying_there_returns_to_its_start() {
        let mut game = e1m1();
        let shooting = Input {
            attack: true,
            ..Input::default()
        };
        for _ in 0..60 {
            game.advance(1.0 / 60.0, shooting).unwrap();
        }
        let ammo = game.current.ammo;
        assert!(ammo < 25);
        // The game grants a minimum of 25 on arrival.
        game.change_level(Exit::Map("e1m2".into())).unwrap();
        assert_eq!((game.map.as_str(), game.current.ammo), ("e1m2", 25));
        let start = game.current.origin;
        for _ in 0..60 {
            game.advance(1.0 / 60.0, shooting).unwrap();
        }
        game.restart().unwrap();
        assert_eq!(game.map, "e1m2");
        assert_eq!((game.current.origin, game.current.ammo), (start, 25));
    }
}
