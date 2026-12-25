//! The whole program apart from window and renderer: menus, games, settings.

use std::collections::HashSet;
use std::error::Error;
use std::rc::Rc;

use protocol::{ClientMessage, Mode};
use render::{Camera, Frame, PictureData, Renderer};
use server::{Host, SavedGame, Settings as Rules};
use winit::keyboard::KeyCode;

use crate::audio::Audio;
use crate::game::{Change, Game, Input};
use crate::hud;
use crate::library::Library;
use crate::menu::{Context, HostChoice, Menu, NUM_SLOTS, Request};
use crate::pictures::{CHAR, Canvas, Font};
use crate::settings::{Action, Button, Settings, Storage};
use crate::transport;

const FIRST_MAP: &str = "start";
const QUICK_SAVE: &str = "quick";
/// What the game code understands as "next weapon" and "previous weapon".
const NEXT_WEAPON: u8 = 10;
const PREVIOUS_WEAPON: u8 = 12;
const DEGREES_PER_COUNT: f32 = 0.022;
const MAX_CHAT: usize = 100;

pub struct Client {
    library: Rc<Library>,
    audio: Rc<Audio>,
    pub settings: Settings,
    storage: Storage,
    /// Port for games that others can join.
    port: Option<u16>,
    game: Option<Game>,
    menu: Option<Menu>,
    /// Descriptions of the saved games.
    slots: Vec<Option<String>>,
    /// The line that is being typed.
    chat: Option<String>,
    held: HashSet<Action>,
    time: f64,
    /// The renderer still has a level that is over.
    is_stale: bool,
    pub is_over: bool,
}

/// What has to be known to start a game.
pub struct NewGame {
    pub map: String,
    pub rules: Rules,
    /// Whether others can join.
    pub is_open: bool,
}

impl Client {
    pub fn new(
        library: Rc<Library>,
        audio: Rc<Audio>,
        storage: Storage,
        port: Option<u16>,
    ) -> Self {
        let settings = storage.load_settings();
        audio.set_volume(settings.volume, settings.music);
        Self {
            menu: Some(Menu::new(&settings)),
            library,
            audio,
            settings,
            storage,
            port,
            game: None,
            slots: Vec::new(),
            chat: None,
            held: HashSet::new(),
            time: 0.0,
            is_stale: false,
            is_over: false,
        }
    }

    pub fn game(&mut self) -> Option<&mut Game> {
        self.game.as_mut()
    }

    pub fn pictures(&self) -> &[PictureData] {
        self.library.pictures.data()
    }

    /// Whether the mouse steers the view.
    pub fn wants_mouse(&self) -> bool {
        self.game.is_some() && self.menu.is_none()
    }

    /// Whether time must go on even if nothing can be seen.
    pub fn is_shared(&self) -> bool {
        self.game.as_ref().is_some_and(|game| !game.is_single())
    }

    pub fn start(&mut self, new: &NewGame) -> Result<(), Box<dyn Error>> {
        let source = self.library.source(new.rules.mode)?;
        let mut host = Host::new(source, new.rules.clone(), &new.map)?;
        if new.is_open {
            for listener in transport::listen(self.port)? {
                host.listen(listener);
            }
        }
        self.play(host);
        Ok(())
    }

    fn play(&mut self, host: Host) {
        let (library, audio) = (Rc::clone(&self.library), Rc::clone(&self.audio));
        let info = self.settings.player.clone();
        self.replace_game(Some(Game::host(library, audio, host, info)));
    }

    pub fn join(&mut self, address: &str) -> Result<(), Box<dyn Error>> {
        let link = transport::connect(address).map_err(|e| format!("{address}: {e}"))?;
        let (library, audio) = (Rc::clone(&self.library), Rc::clone(&self.audio));
        let info = self.settings.player.clone();
        self.settings.address = address.into();
        self.storage.save_settings(&self.settings);
        self.replace_game(Some(Game::join(library, audio, link, info)));
        Ok(())
    }

    fn replace_game(&mut self, game: Option<Game>) {
        if let Some(mut old) = std::mem::replace(&mut self.game, game) {
            old.leave();
            self.is_stale = true;
        }
        self.menu = self.game.is_none().then(|| Menu::new(&self.settings));
        self.chat = None;
        self.held.clear();
    }

    /// Ends the game and tells why.
    fn fail(&mut self, e: &dyn Error) {
        eprintln!("{e}");
        self.replace_game(None);
        let text = wrap(&e.to_string(), 34);
        self.menu = Some(Menu::with_notice(&self.settings, text));
    }

    pub fn close(&mut self) {
        if let Some(game) = &mut self.game {
            game.leave();
        }
        self.storage.save_settings(&self.settings);
    }

    fn save(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        let host = self.game.as_mut().and_then(Game::host_mut);
        let saved = host.and_then(|host| host.save());
        let saved = saved.ok_or("this moment cannot be saved")?;
        self.storage.write_game(name, &saved.to_file())?;
        Ok(())
    }

    fn load(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        let data = self.storage.read_game(name);
        let saved = SavedGame::from_file(&data.map_err(|_| "there is no saved game")?)?;
        let host = Host::resume(self.library.source(Mode::Single)?, &saved)?;
        self.play(host);
        Ok(())
    }

    fn describe_slots(&mut self) {
        let describe = |i: usize| {
            let data = self.storage.read_game(&slot_name(i)).ok()?;
            let Ok(saved) = SavedGame::from_file(&data) else {
                return Some("- unreadable -".into());
            };
            let map = self.library.load_map(&saved.map, None).ok();
            let title = map.map_or_else(|| saved.map.clone(), |m| self.library.title(&m.bsp));
            let title: String = title
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(20)
                .collect();
            let [killed, all] = saved.totals.monsters;
            Some(format!("{title:20} {killed:3}/{all}"))
        };
        self.slots = (0..NUM_SLOTS).map(describe).collect();
    }

    fn print(&mut self, text: &str) {
        if let Some(game) = &mut self.game {
            let time = game.clock();
            game.messages.print(&format!("{text}\n"), time);
        }
    }

    /// Reports a problem that does not end the game.
    fn attempt(&mut self, done: &str, result: Result<(), Box<dyn Error>>) {
        match result {
            Ok(()) => self.print(done),
            Err(e) => self.print(&e.to_string()),
        }
    }

    fn open_menu(&mut self) {
        self.describe_slots();
        self.menu = Some(Menu::new(&self.settings));
        self.held.clear();
    }

    /// A button goes down or up. `text` is what it types.
    pub fn press(&mut self, button: Button, is_down: bool, is_repeat: bool, text: Option<&str>) {
        if !is_down {
            if let Some(action) = self.settings.action(button) {
                self.held.remove(&action);
            }
            return;
        }
        if self.menu.is_some() {
            self.press_in_menu(button, text);
        } else if self.chat.is_some() {
            self.press_in_chat(button, text);
        } else if button == Button::Key(KeyCode::Escape) {
            self.open_menu();
        } else if let Some(action) = self.settings.action(button)
            && !is_repeat
        {
            self.act(action);
        }
    }

    fn press_in_menu(&mut self, button: Button, text: Option<&str>) {
        let can_save = self.game.as_ref().is_some_and(Game::is_single);
        let Some(menu) = &mut self.menu else {
            return;
        };
        let mut context = Context {
            library: &self.library,
            settings: &mut self.settings,
            slots: &self.slots,
            can_save,
        };
        let request = menu.press(button, text, &mut context);
        for sound in menu.sounds.drain(..) {
            self.audio.play(sound);
        }
        self.audio
            .set_volume(self.settings.volume, self.settings.music);
        if self.slots.is_empty() {
            self.describe_slots();
        }
        let Some(request) = request else {
            return;
        };
        if let Err(e) = self.fulfil(request) {
            let text = wrap(&e.to_string(), 34);
            self.menu = Some(Menu::with_notice(&self.settings, text));
        }
    }

    fn fulfil(&mut self, request: Request) -> Result<(), Box<dyn Error>> {
        match request {
            Request::Close => {
                if self.game.is_some() {
                    self.menu = None;
                }
            }
            Request::NewGame => {
                let is_registered = self.library.is_registered;
                self.start(&NewGame {
                    map: FIRST_MAP.into(),
                    rules: Rules {
                        registered: is_registered,
                        ..Rules::default()
                    },
                    is_open: false,
                })?;
            }
            Request::Load(slot) => self.load(&slot_name(slot))?,
            Request::Save(slot) => {
                self.save(&slot_name(slot))?;
                self.menu = None;
                self.print("Game saved");
            }
            Request::Join(address) => self.join(&address)?,
            Request::Host(HostChoice {
                mode,
                map,
                max_players,
                frag_limit,
                time_limit,
            }) => {
                let rules = Rules {
                    mode,
                    max_players,
                    frag_limit,
                    time_limit,
                    registered: self.library.is_registered,
                    ..Rules::default()
                };
                self.start(&NewGame {
                    map,
                    rules,
                    is_open: true,
                })?;
            }
            Request::Apply => {
                self.storage.save_settings(&self.settings);
                let info = self.settings.player.clone();
                if let Some(game) = &mut self.game {
                    game.send(&ClientMessage::Info(info));
                }
            }
            Request::Quit => self.is_over = true,
        }
        Ok(())
    }

    fn press_in_chat(&mut self, button: Button, text: Option<&str>) {
        let Some(line) = &mut self.chat else {
            return;
        };
        match button {
            Button::Key(KeyCode::Escape) => self.chat = None,
            Button::Key(KeyCode::Backspace) => {
                line.pop();
            }
            Button::Key(KeyCode::Enter | KeyCode::NumpadEnter) => {
                let line = self.chat.take().unwrap_or_default();
                if let (Some(game), false) = (&mut self.game, line.trim().is_empty()) {
                    game.send(&ClientMessage::Say(line));
                }
            }
            _ => {
                let typed = text.unwrap_or("").chars();
                line.extend(typed.filter(|c| (' '..='~').contains(c)));
                line.truncate(MAX_CHAT);
            }
        }
    }

    fn act(&mut self, action: Action) {
        let Some(game) = &mut self.game else {
            return;
        };
        let is_single = game.is_single();
        match action {
            Action::Weapon(number) => game.select(number),
            Action::NextWeapon => game.select(NEXT_WEAPON),
            Action::PreviousWeapon => game.select(PREVIOUS_WEAPON),
            Action::Chat if !is_single => self.chat = Some(String::new()),
            Action::Speed => self.settings.show_speed = !self.settings.show_speed,
            Action::QuickSave => {
                let result = self.save(QUICK_SAVE);
                self.attempt("Game saved", result);
            }
            Action::QuickLoad if is_single => {
                let result = self.load(QUICK_SAVE);
                self.attempt("Game loaded", result);
            }
            Action::Fly if is_single => {
                if let Some(host) = game.host_mut() {
                    host.toggle_flying();
                }
            }
            Action::Restart if is_single => {
                let result = game.host_mut().map_or(Ok(()), Host::restart);
                if let Err(e) = result {
                    self.fail(&e);
                }
            }
            Action::Chat | Action::QuickLoad | Action::Fly | Action::Restart => {}
            held => {
                self.held.insert(held);
            }
        }
    }

    /// Buttons are not reported while another window has the focus.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    /// The mouse moved by this many steps.
    pub fn turn(&mut self, dx: f64, dy: f64) {
        let scale = self.settings.sensitivity * DEGREES_PER_COUNT;
        let down = if self.settings.invert_mouse { -dy } else { dy };
        if self.wants_mouse()
            && let Some(game) = &mut self.game
        {
            game.turn(dx as f32 * scale, down as f32 * scale);
        }
    }

    fn input(&self) -> Input {
        if self.menu.is_some() || self.chat.is_some() {
            return Input::default();
        }
        let held = |action| self.held.contains(&action);
        Input {
            forward: held(Action::Forward),
            back: held(Action::Back),
            left: held(Action::Left),
            right: held(Action::Right),
            jump: held(Action::Jump),
            sink: held(Action::Sink),
            attack: held(Action::Attack),
            walk: held(Action::Walk) == self.settings.always_run,
        }
    }

    fn is_paused(&self) -> bool {
        let is_ready = self
            .game
            .as_ref()
            .is_some_and(|game| game.level().is_some());
        is_ready && self.menu.is_some() && !self.is_shared()
    }

    /// Lets time pass.
    pub fn advance(&mut self, frame_time: f64) {
        self.time += frame_time;
        if self.is_paused() {
            return;
        }
        let input = self.input();
        if let Some(game) = &mut self.game
            && let Err(e) = game.advance(frame_time, input)
        {
            self.fail(&*e);
        }
    }

    /// Loads new levels and models. Returns whether that took a while.
    pub fn update(&mut self, renderer: &mut Renderer) -> Result<bool, render::Error> {
        if std::mem::take(&mut self.is_stale) {
            renderer.unload_map();
        }
        let Some(game) = &mut self.game else {
            return Ok(false);
        };
        // The level is only complete with the first snapshot.
        if game.level().is_none() {
            return Ok(false);
        }
        let changes = game.take_changes();
        for change in &changes {
            match change {
                Change::Level => {
                    if let Some((level, map)) = game.level() {
                        self.library.show(level, map, renderer)?;
                        // Models that were added since are part of the level.
                        return Ok(true);
                    }
                }
                Change::Model(name) => self.library.show_model(name, renderer)?,
            }
        }
        Ok(!changes.is_empty())
    }

    pub fn draw(&mut self, renderer: &mut Renderer, frame_time: f64) -> Result<(), render::Error> {
        let frame = self.frame(frame_time, renderer.size());
        let map = self.game.as_ref().and_then(Game::level);
        renderer.draw(map.map(|(_, map)| &**map), &frame)
    }

    /// Draws up everything. Time does not pass, except for effects.
    pub fn frame(&mut self, frame_time: f64, size: [u32; 2]) -> Frame {
        let frame_time = if self.is_paused() { 0.0 } else { frame_time };
        let library = Rc::clone(&self.library);
        let mut canvas = Canvas::new(&library.pictures, size);
        let mut frame = Frame {
            camera: Camera {
                position: pmove::Vec3::ZERO,
                angles: pmove::Vec3::ZERO,
            },
            time: 0.0,
            light_styles: [1.0; render::NUM_LIGHT_STYLES],
            entities: Vec::new(),
            lights: Vec::new(),
            particles: Vec::new(),
            overlay: Vec::new(),
            fov: self.settings.fov,
            gamma: self.settings.gamma(),
        };
        let scene = self.game.as_mut().and_then(|game| game.scene(frame_time));
        match (scene, &self.game) {
            (Some(scene), Some(game)) => {
                scene.tints.iter().for_each(|&tint| canvas.tint(tint));
                frame.camera = scene.camera;
                frame.entities = scene.entities;
                frame.lights = scene.lights;
                frame.particles = scene.particles;
                frame.light_styles = game.light_styles();
                frame.time = game.shown_time();
                self.draw_hud(&mut canvas, game);
            }
            (_, game) => {
                canvas.background("conback");
                if game.is_some() {
                    canvas.picture_centered("loading", (canvas.height / 2.0).floor() - 24.0);
                    if game.as_ref().is_some_and(Game::is_remote) {
                        let text = format!("connecting to {}", self.settings.address);
                        let y = (canvas.height / 2.0).floor() + 16.0;
                        canvas.text_centered(&text, y, Font::White);
                    }
                }
            }
        }
        if let Some(menu) = &self.menu {
            if self.game.is_some() {
                canvas.tint([0.0, 0.0, 0.0, 0.5]);
            }
            let context = Context {
                library: &library,
                settings: &mut self.settings,
                slots: &self.slots,
                can_save: false,
            };
            menu.draw(&mut canvas, &context, self.time);
        }
        frame.overlay = canvas.finish();
        frame
    }

    fn draw_hud(&self, canvas: &mut Canvas, game: &Game) {
        let Some(status) = game.status() else {
            return;
        };
        let show_scores = self.held.contains(&Action::Scores);
        let show_speed = self.settings.show_speed;
        hud::draw(canvas, &self.library, &status, show_scores, show_speed);
        if status.ending.is_none() {
            hud::draw_messages(canvas, &game.messages, game.clock());
        }
        if let Some(line) = &self.chat {
            let y = canvas.height - 72.0;
            let columns = (canvas.width / CHAR) as usize - 8;
            let skipped = line.len().saturating_sub(columns);
            canvas.text(&format!("say: {}_", &line[skipped..]), CHAR, y, Font::White);
        }
    }
}

fn slot_name(slot: usize) -> String {
    format!("slot{}", slot + 1)
}

/// Breaks a text into lines of at most `width` letters, if words allow it.
fn wrap(text: &str, width: usize) -> String {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.len() - 1;
        if !lines[last].is_empty() && lines[last].len() + 1 + word.len() > width {
            lines.push(word.into());
        } else {
            if !lines[last].is_empty() {
                lines[last].push(' ');
            }
            lines[last].push_str(word);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use winit::keyboard::KeyCode::{ArrowDown, Enter, Escape, KeyR, KeyW};

    const FRAME: f64 = 1.0 / 60.0;
    const SIZE: [u32; 2] = [1280, 800];

    fn client(dir: Option<PathBuf>) -> Client {
        let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            PathBuf::from,
        );
        let library = Rc::new(Library::open(&data.join("id1"), None).unwrap());
        let audio = Rc::new(Audio::silent(Rc::clone(&library)));
        Client::new(library, audio, Storage::new(dir), None)
    }

    fn play(map: &str) -> Client {
        let mut client = client(None);
        let new = NewGame {
            map: map.into(),
            rules: Rules::default(),
            is_open: false,
        };
        client.start(&new).unwrap();
        run(&mut client, 5, FRAME);
        client
    }

    fn run(client: &mut Client, frames: usize, frame_time: f64) -> Frame {
        for _ in 1..frames {
            client.advance(frame_time);
            client.frame(frame_time, SIZE);
        }
        client.advance(frame_time);
        client.frame(frame_time, SIZE)
    }

    fn tap(client: &mut Client, key: KeyCode) {
        client.press(Button::Key(key), true, false, None);
        client.press(Button::Key(key), false, false, None);
    }

    fn position(client: &mut Client) -> pmove::Vec3 {
        client.frame(0.0, SIZE).camera.position
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn display_rate_does_not_change_movement() {
        let end = |rate: u32| {
            let mut client = play("e1m1");
            let start = position(&mut client);
            client.press(Button::Key(KeyW), true, false, None);
            let frame = run(&mut client, rate as usize, 1.0 / f64::from(rate));
            (frame.camera.position - start)[1]
        };
        let normal = end(60);
        assert!(normal > 200.0);
        for rate in [30, 144] {
            // The bobbing of the view depends on the rate, the way does not.
            assert!((end(rate) - normal).abs() < 6.0, "{rate}");
        }
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn the_menu_starts_pauses_and_restarts_a_game() {
        let mut client = client(None);
        assert!(!client.wants_mouse());
        tap(&mut client, Enter);
        tap(&mut client, Enter);
        assert!(client.wants_mouse());
        run(&mut client, 5, FRAME);
        let (level, _) = client.game().unwrap().level().unwrap();
        assert_eq!(level.map, "start");

        client.press(Button::Key(KeyW), true, false, None);
        run(&mut client, 30, FRAME);
        tap(&mut client, Escape);
        let paused = client.game().unwrap().clock();
        run(&mut client, 30, FRAME);
        assert_eq!(client.game().unwrap().clock(), paused);
        tap(&mut client, Escape);
        let before = position(&mut client);
        // The menu lets go of all keys, so the player soon stands still.
        run(&mut client, 60, FRAME);
        let stopped = position(&mut client);
        assert!((stopped - before).length() < 110.0);
        tap(&mut client, KeyR);
        run(&mut client, 5, FRAME);
        assert!((position(&mut client) - stopped).length() > 40.0);

        tap(&mut client, Escape);
        for _ in 0..4 {
            tap(&mut client, ArrowDown);
        }
        tap(&mut client, Enter);
        tap(&mut client, Enter);
        assert!(client.is_over);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn saved_games_return_to_the_same_place() {
        let dir = std::env::temp_dir().join(format!("arquake-test-{}", std::process::id()));
        let mut client = client(Some(dir.clone()));
        let new = NewGame {
            map: "e1m1".into(),
            rules: Rules::default(),
            is_open: false,
        };
        client.start(&new).unwrap();
        run(&mut client, 5, FRAME);
        client.press(Button::Key(KeyW), true, false, None);
        run(&mut client, 40, FRAME);
        client.press(Button::Key(KeyW), false, false, None);
        run(&mut client, 60, FRAME);
        let place = position(&mut client);
        tap(&mut client, KeyCode::F6);
        client.press(Button::Key(KeyW), true, false, None);
        run(&mut client, 60, FRAME);
        assert!((position(&mut client) - place).length() > 50.0);
        tap(&mut client, KeyCode::F9);
        run(&mut client, 5, FRAME);
        let loaded = position(&mut client);
        client.describe_slots();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!((loaded - place).length() < 2.0, "{loaded:?} {place:?}");
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn frames_show_weapon_status_and_every_menu() {
        let mut client = play("e1m1");
        let frame = run(&mut client, 5, FRAME);
        assert_eq!(frame.entities.iter().filter(|e| e.in_hand).count(), 1);
        assert!(frame.overlay.len() > 20);
        tap(&mut client, KeyCode::KeyF);
        let frame = run(&mut client, 5, FRAME);
        assert!(!frame.entities.iter().any(|e| e.in_hand));
        // Any order of keys must leave the menu in a sane state.
        let keys = [
            ArrowDown,
            Enter,
            KeyCode::ArrowRight,
            Escape,
            KeyCode::ArrowUp,
        ];
        let mut random = 1u32;
        for _ in 0..3000 {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let key = keys[(random >> 16) as usize % keys.len()];
            if client.menu.is_none() {
                client.open_menu();
            }
            client.press_in_menu(Button::Key(key), None);
            client.frame(FRAME, SIZE);
        }
    }

    #[test]
    fn long_errors_are_wrapped() {
        assert_eq!(
            wrap("a server that does not answer", 12),
            "a server\nthat does\nnot answer"
        );
    }
}
