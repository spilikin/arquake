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
    /// Shows the horizontal speed, to practice strafe jumping.
    pub show_speed: bool,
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
            show_speed: true,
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
            text: if self.show_speed {
                format!("{:.0}", self.speed())
            } else {
                String::new()
            },
        }
    }

    fn speed(&self) -> f32 {
        self.player.velocity[0].hypot(self.player.velocity[1])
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

#[cfg(test)]
mod tests {
    use super::*;

    fn e1m1() -> Game {
        let dir = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            Into::into,
        );
        let files = formats::GameFiles::open(dir.join("id1")).unwrap();
        let bsp = formats::Bsp::parse(&files.read("maps/e1m1.bsp").unwrap(), None).unwrap();
        Game::new(Level::new(bsp))
    }

    const FORWARD: Input = Input {
        forward: true,
        back: false,
        left: false,
        right: false,
        jump: false,
        sink: false,
    };

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn display_rate_does_not_change_movement() {
        let end = |rate: u32| {
            let mut game = e1m1();
            for _ in 0..rate {
                game.advance(1.0 / f64::from(rate), FORWARD);
            }
            // A command more or less may fit in, depending on rounding.
            game.player.origin[1]
        };
        let start = e1m1().player.origin[1];
        assert!((end(60) - start).abs() > 200.0);
        assert!((end(60) - end(144)).abs() < 5.0);
        assert!((end(60) - end(30)).abs() < 5.0);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn running_reaches_full_speed_and_respawn_resets() {
        let mut game = e1m1();
        let start = game.player.origin;
        // The floor is level this far, then steps lead down.
        for _ in 0..12 {
            game.advance(1.0 / 60.0, FORWARD);
        }
        assert!(game.on_ground);
        assert!((game.speed() - 320.0).abs() < 1.0, "{}", game.speed());
        game.respawn();
        assert_eq!(game.player.origin, start);
        assert_eq!(game.speed(), 0.0);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn doors_are_solid_and_flying_ignores_walls() {
        let mut game = e1m1();
        let door = game
            .level
            .bsp
            .entities
            .iter()
            .find(|e| e.class() == "func_door")
            .and_then(|e| e.get("model")?.strip_prefix('*')?.parse::<usize>().ok())
            .unwrap();
        let bounds = &game.level.bsp.models[door];
        let center = (Vec3(bounds.mins) + Vec3(bounds.maxs)) * 0.5;
        assert!(!game.level.solids_near(center).is_empty());

        let start = game.player.origin;
        game.toggle_flying();
        for _ in 0..600 {
            game.advance(1.0 / 60.0, FORWARD);
        }
        let flown = (game.player.origin - start).length();
        assert!(flown > 3000.0, "flying should pass through walls: {flown}");
    }
}
