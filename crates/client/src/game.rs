use pmove::{BUTTON_JUMP, PlayerState, Scene, UserCmd, Vec3, player_move};
use render::Frame;

use crate::level::Level;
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
}

pub struct Game {
    pub level: Level,
    player: PlayerState,
    previous_origin: Vec3,
    on_ground: bool,
    angles: Vec3,
    view: View,
    time: f64,
    /// Time not yet covered by a movement command.
    pending: f64,
}

impl Game {
    pub fn new(level: Level) -> Self {
        let mut game = Self {
            level,
            player: PlayerState::default(),
            previous_origin: Vec3::ZERO,
            on_ground: false,
            angles: Vec3::ZERO,
            view: View::default(),
            time: 0.0,
            pending: 0.0,
        };
        game.respawn();
        game
    }

    pub fn respawn(&mut self) {
        let (origin, angles) = self.level.spawn_point();
        self.player = PlayerState {
            origin,
            ..Default::default()
        };
        self.previous_origin = origin;
        self.angles = angles;
    }

    pub fn toggle_flying(&mut self) {
        self.player.spectator = !self.player.spectator;
    }

    pub fn turn(&mut self, dx: f64, dy: f64) {
        let scale = SENSITIVITY * DEGREES_PER_COUNT;
        self.angles[1] = (self.angles[1] - (dx * scale) as f32).rem_euclid(360.0);
        self.angles[0] =
            (self.angles[0] + (dy * scale) as f32).clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
    }

    /// Runs the commands that fit into `frame_time` and returns what to draw.
    pub fn advance(&mut self, frame_time: f64, input: Input) -> Frame {
        let frame_time = frame_time.min(MAX_FRAME_TIME);
        self.time += frame_time;
        self.pending += frame_time;
        while self.pending >= COMMAND_TIME {
            self.pending -= COMMAND_TIME;
            self.run_command(input);
        }

        // Draw between the last two positions, so motion stays smooth at any
        // display rate.
        let blend = (self.pending / COMMAND_TIME) as f32;
        let motion = Motion {
            origin: self.previous_origin + (self.player.origin - self.previous_origin) * blend,
            velocity: self.player.velocity,
            on_ground: self.on_ground,
            flying: self.player.spectator,
        };
        Frame {
            camera: self.view.update(&motion, self.angles, frame_time),
            time: self.time,
            light_styles: self.level.light_styles(self.time),
        }
    }

    fn run_command(&mut self, input: Input) {
        let axis = |plus: bool, minus: bool, speed: i16| (plus as i16 - minus as i16) * speed;
        let flying = self.player.spectator;
        let cmd = UserCmd {
            msec: COMMAND_MSEC,
            angles: self.angles,
            forward_move: axis(input.forward, input.back, FORWARD_SPEED),
            side_move: axis(input.right, input.left, SIDE_SPEED),
            up_move: axis(flying && input.jump, input.sink, UP_SPEED),
            buttons: if input.jump { BUTTON_JUMP } else { 0 },
            impulse: 0,
        };
        self.previous_origin = self.player.origin;
        self.player.angles = self.angles;
        let solids = self.level.solids_near(self.player.origin);
        let scene = Scene {
            world: self.level.bsp.hulls(0),
            ents: &solids,
        };
        let vars = self.level.move_vars();
        let result = player_move(&mut self.player, &cmd, &vars, &scene);
        self.on_ground = result.ground.is_some();

        if self.level.is_below(self.player.origin) {
            self.respawn();
        }
    }
}
