use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use internet::{Identity, Invitation};
use protocol::PlayerInfo;
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

const FILE: &str = "settings.txt";
const IDENTITY_FILE: &str = "identity";
const GAME_DATA: &str = "gamedata";
const MAX_RECENT: usize = 5;

/// Something that can be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Button {
    Key(KeyCode),
    MouseLeft,
    MouseRight,
    MouseMiddle,
    MouseBack,
    MouseForward,
    WheelUp,
    WheelDown,
}

const OTHER_BUTTONS: [(Button, &str); 7] = [
    (Button::MouseLeft, "MouseLeft"),
    (Button::MouseRight, "MouseRight"),
    (Button::MouseMiddle, "MouseMiddle"),
    (Button::MouseBack, "MouseBack"),
    (Button::MouseForward, "MouseForward"),
    (Button::WheelUp, "WheelUp"),
    (Button::WheelDown, "WheelDown"),
];

#[rustfmt::skip]
const KEYS: &[KeyCode] = {
    use KeyCode::*;
    &[
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
        Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
        NumpadAdd, NumpadSubtract, NumpadMultiply, NumpadDivide, NumpadDecimal, NumpadEnter,
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
        ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Space, Enter, Tab, Backspace, Delete, Insert,
        Home, End, PageUp, PageDown, ShiftLeft, ShiftRight, ControlLeft, ControlRight, AltLeft,
        AltRight, CapsLock, Backquote, IntlBackslash, Minus, Equal, BracketLeft, BracketRight,
        Backslash, Semicolon, Quote, Comma, Period, Slash, Escape,
    ]
};

impl Button {
    pub fn of_mouse(button: MouseButton) -> Option<Self> {
        Some(match button {
            MouseButton::Left => Self::MouseLeft,
            MouseButton::Right => Self::MouseRight,
            MouseButton::Middle => Self::MouseMiddle,
            MouseButton::Back => Self::MouseBack,
            MouseButton::Forward => Self::MouseForward,
            MouseButton::Other(_) => return None,
        })
    }

    pub fn name(self) -> String {
        if let Self::Key(key) = self {
            return format!("{key:?}");
        }
        let mut others = OTHER_BUTTONS.iter();
        let name = others.find(|(button, _)| *button == self);
        name.map_or("", |(_, name)| name).into()
    }

    /// Shorter, for the menu.
    pub fn label(self) -> String {
        let name = self.name();
        let short = name.strip_prefix("Key").or(name.strip_prefix("Digit"));
        short.unwrap_or(&name).into()
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let mut others = OTHER_BUTTONS.iter();
        if let Some((button, _)) = others.find(|(_, n)| *n == name) {
            return Some(*button);
        }
        let mut keys = KEYS.iter();
        keys.find(|key| format!("{key:?}") == name)
            .map(|key| Self::Key(*key))
    }
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    Forward,
    Back,
    Left,
    Right,
    Jump,
    Sink,
    Walk,
    Attack,
    Weapon(u8),
    NextWeapon,
    PreviousWeapon,
    Scores,
    Chat,
    Invite,
    QuickSave,
    QuickLoad,
    Restart,
    Fly,
    Speed,
}

/// The number that the expansions use for it.
const LASER_CANNON: u8 = 225;

/// All actions with their names in the file, their names in the menu and the
/// usual buttons.
#[rustfmt::skip]
pub const ACTIONS: &[(Action, &str, &str, &[Button])] = {
    use Action::*;
    use Button::*;
    use KeyCode::*;
    &[
        (Forward, "forward", "Move forward", &[Key(KeyW), Key(ArrowUp)]),
        (Back, "back", "Move back", &[Key(KeyS), Key(ArrowDown)]),
        (Left, "left", "Move left", &[Key(KeyA), Key(ArrowLeft)]),
        (Right, "right", "Move right", &[Key(KeyD), Key(ArrowRight)]),
        (Jump, "jump", "Jump, swim up", &[Key(Space), MouseRight]),
        (Sink, "sink", "Swim down", &[Key(KeyC)]),
        (Walk, "walk", "Walk or run", &[Key(ShiftLeft)]),
        (Attack, "attack", "Attack", &[MouseLeft, Key(ControlLeft)]),
        (Weapon(1), "weapon1", "Axe", &[Key(Digit1)]),
        (Weapon(2), "weapon2", "Shotgun", &[Key(Digit2)]),
        (Weapon(3), "weapon3", "Double shotgun", &[Key(Digit3)]),
        (Weapon(4), "weapon4", "Nailgun", &[Key(Digit4)]),
        (Weapon(5), "weapon5", "Super nailgun", &[Key(Digit5)]),
        (Weapon(6), "weapon6", "Grenades", &[Key(Digit6)]),
        (Weapon(7), "weapon7", "Rockets", &[Key(Digit7)]),
        (Weapon(8), "weapon8", "Thunderbolt", &[Key(Digit8)]),
        (Weapon(LASER_CANNON), "laser_cannon", "Laser cannon", &[Key(Digit9)]),
        (NextWeapon, "next_weapon", "Next weapon", &[WheelUp]),
        (PreviousWeapon, "previous_weapon", "Previous weapon", &[WheelDown]),
        (Scores, "scores", "Show scores", &[Key(Tab)]),
        (Chat, "chat", "Chat", &[Key(KeyT)]),
        (Invite, "invite", "Copy invitation", &[Key(KeyI)]),
        (QuickSave, "quick_save", "Quick save", &[Key(F6)]),
        (QuickLoad, "quick_load", "Quick load", &[Key(F9)]),
        (Restart, "restart", "Restart level", &[Key(KeyR)]),
        (Fly, "fly", "Fly around", &[Key(KeyF)]),
        (Speed, "speed", "Show speed", &[Key(KeyV)]),
    ]
};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub player: PlayerInfo,
    /// Degrees per mouse step, in the units of the original.
    pub sensitivity: f32,
    pub invert_mouse: bool,
    pub always_run: bool,
    /// From 0 to 1.
    pub volume: f32,
    /// Volume of the music, from 0 to 1.
    pub music: f32,
    /// From 0 to 1.
    pub brightness: f32,
    pub fov: f32,
    /// Shadows and highlights that the original does not have.
    pub modern_light: bool,
    pub show_speed: bool,
    pub show_crosshair: bool,
    pub fullscreen: bool,
    /// Whether to look for a new version at every start.
    pub check_updates: bool,
    /// Whether unfinished versions count, too.
    pub betas: bool,
    /// The server that was joined last.
    pub address: String,
    /// Names and addresses of the games joined last, the latest first.
    pub recent: Vec<(String, String)>,
    /// Whether friends can join over the internet.
    pub internet: bool,
    /// Used instead of the public relay servers, unless it is empty.
    pub relay: String,
    buttons: BTreeMap<Button, Action>,
}

impl Default for Settings {
    fn default() -> Self {
        let actions = ACTIONS.iter();
        let buttons = actions.flat_map(|(action, _, _, b)| b.iter().map(move |b| (*b, *action)));
        Self {
            player: PlayerInfo::default(),
            sensitivity: 3.0,
            invert_mouse: false,
            always_run: true,
            volume: 0.7,
            music: 0.5,
            brightness: 0.3,
            fov: 90.0,
            modern_light: true,
            show_speed: false,
            show_crosshair: false,
            fullscreen: false,
            check_updates: true,
            betas: false,
            address: String::new(),
            recent: Vec::new(),
            internet: true,
            relay: String::new(),
            buttons: buttons.collect(),
        }
    }
}

impl Settings {
    /// Forgets everything but who plays and how to reach others.
    pub fn reset(&mut self) {
        let old = std::mem::take(self);
        self.player = old.player;
        self.address = old.address;
        self.recent = old.recent;
        self.internet = old.internet;
        self.relay = old.relay;
        self.check_updates = old.check_updates;
        self.betas = old.betas;
    }

    pub fn action(&self, button: Button) -> Option<Action> {
        self.buttons.get(&button).copied()
    }

    pub fn buttons(&self, action: Action) -> impl Iterator<Item = Button> {
        let all = self.buttons.iter();
        all.filter(move |(_, a)| **a == action).map(|(b, _)| *b)
    }

    /// Gives an action one more button. With more than two, the old ones go.
    pub fn bind(&mut self, action: Action, button: Button) {
        if self.buttons(action).count() >= 2 {
            self.unbind(action);
        }
        self.buttons.insert(button, action);
    }

    pub fn unbind(&mut self, action: Action) {
        self.buttons.retain(|_, a| *a != action);
    }

    /// Puts a game on top of the list.
    pub fn remember(&mut self, name: &str, address: &str) {
        let invitation = Invitation::find(address);
        self.recent.retain(|(_, known)| {
            // A renewed invitation of the same host replaces the old one.
            let is_same_host = match (invitation, Invitation::find(known)) {
                (Some(a), Some(b)) => a.has_same_host(&b),
                _ => false,
            };
            known != address && !is_same_host
        });
        self.recent.insert(0, (name.into(), address.into()));
        self.recent.truncate(MAX_RECENT);
    }

    /// Exponent for the renderer. Less is brighter.
    pub fn gamma(&self) -> f32 {
        1.0 - self.brightness * 0.5
    }

    fn to_text(&self) -> String {
        let mut lines = vec![
            format!("name {}", self.player.name),
            format!("shirt {}", self.player.shirt),
            format!("pants {}", self.player.pants),
            format!("sensitivity {}", self.sensitivity),
            format!("invert_mouse {}", self.invert_mouse),
            format!("always_run {}", self.always_run),
            format!("volume {}", self.volume),
            format!("music {}", self.music),
            format!("brightness {}", self.brightness),
            format!("fov {}", self.fov),
            format!("modern_light {}", self.modern_light),
            format!("show_speed {}", self.show_speed),
            format!("show_crosshair {}", self.show_crosshair),
            format!("fullscreen {}", self.fullscreen),
            format!("check_updates {}", self.check_updates),
            format!("betas {}", self.betas),
            format!("address {}", self.address),
            format!("internet {}", self.internet),
            format!("relay {}", self.relay),
        ];
        for (name, address) in &self.recent {
            lines.push(format!("recent {address} {name}"));
        }
        for (action, name, _, _) in ACTIONS {
            let buttons: Vec<String> = self.buttons(*action).map(Button::name).collect();
            lines.push(format!("bind_{name} {}", buttons.join(" ")));
        }
        lines.join("\n") + "\n"
    }

    /// Lines that make no sense are ignored, so that a mistake in one does not
    /// cost the others.
    fn from_text(text: &str) -> Self {
        fn set<T: std::str::FromStr>(place: &mut T, value: &str) {
            if let Ok(value) = value.parse() {
                *place = value;
            }
        }
        let mut settings = Self::default();
        for line in text.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            let value = value.trim();
            match key {
                "name" => settings.player.name = value.into(),
                "shirt" => set(&mut settings.player.shirt, value),
                "pants" => set(&mut settings.player.pants, value),
                "sensitivity" => set(&mut settings.sensitivity, value),
                "invert_mouse" => set(&mut settings.invert_mouse, value),
                "always_run" => set(&mut settings.always_run, value),
                "volume" => set(&mut settings.volume, value),
                "music" => set(&mut settings.music, value),
                "brightness" => set(&mut settings.brightness, value),
                "fov" => set(&mut settings.fov, value),
                "modern_light" => set(&mut settings.modern_light, value),
                "show_speed" => set(&mut settings.show_speed, value),
                "show_crosshair" => set(&mut settings.show_crosshair, value),
                "fullscreen" => set(&mut settings.fullscreen, value),
                "check_updates" => set(&mut settings.check_updates, value),
                "betas" => set(&mut settings.betas, value),
                "address" => settings.address = value.into(),
                "internet" => set(&mut settings.internet, value),
                "relay" => settings.relay = value.into(),
                "recent" if settings.recent.len() < MAX_RECENT => {
                    if let Some((address, name)) = value.split_once(' ') {
                        settings.recent.push((name.into(), address.into()));
                    }
                }
                _ => {
                    let name = key.strip_prefix("bind_");
                    let action = ACTIONS.iter().find(|(_, n, _, _)| Some(*n) == name);
                    if let Some((action, ..)) = action {
                        settings.unbind(*action);
                        for button in value.split_whitespace().filter_map(Button::from_name) {
                            settings.buttons.insert(button, *action);
                        }
                    }
                }
            }
        }
        settings.player = settings.player.cleaned();
        let limit = |value: f32, from: f32, to: f32, default: f32| {
            if value.is_finite() {
                value.clamp(from, to)
            } else {
                default
            }
        };
        settings.sensitivity = limit(settings.sensitivity, 0.1, 30.0, 3.0);
        settings.volume = limit(settings.volume, 0.0, 1.0, 0.7);
        settings.music = limit(settings.music, 0.0, 1.0, 0.5);
        settings.brightness = limit(settings.brightness, 0.0, 1.0, 0.3);
        settings.fov = limit(settings.fov, 60.0, 130.0, 90.0);
        settings
    }
}

/// The directory for settings and saved games.
pub struct Storage {
    /// Without one, nothing is kept.
    dir: Option<PathBuf>,
}

impl Storage {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    /// Where macOS and other systems expect such files.
    pub fn default_dir() -> Option<PathBuf> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        Some(if cfg!(target_os = "macos") {
            home.join("Library/Application Support/arquake")
        } else {
            home.join(".local/share/arquake")
        })
    }

    pub fn load_settings(&self) -> Settings {
        let text = self
            .dir
            .as_ref()
            .map(|dir| fs::read_to_string(dir.join(FILE)));
        match text {
            Some(Ok(text)) => Settings::from_text(&text),
            _ => Settings::default(),
        }
    }

    pub fn save_settings(&self, settings: &Settings) {
        let is_kept = self.dir.is_some();
        if let Err(e) = self.write(FILE, settings.to_text().as_bytes())
            && is_kept
        {
            eprintln!("cannot keep the settings: {e}");
        }
    }

    /// The identity from the last time, or a new one.
    pub fn load_identity(&self) -> Identity {
        let kept = self.dir().and_then(|dir| fs::read(dir.join(IDENTITY_FILE)));
        kept.ok()
            .and_then(|bytes| Identity::from_bytes(&bytes))
            .unwrap_or_else(|| {
                let identity = Identity::generate();
                self.save_identity(&identity);
                identity
            })
    }

    pub fn save_identity(&self, identity: &Identity) {
        let is_kept = self.dir.is_some();
        if let Err(e) = self.write(IDENTITY_FILE, &identity.to_bytes())
            && is_kept
        {
            eprintln!("cannot keep the identity, invitations will change: {e}");
        }
    }

    /// Where the app keeps its copy of Quake.
    pub fn game_data(&self) -> io::Result<PathBuf> {
        Ok(self.dir()?.join(GAME_DATA))
    }

    pub fn read_game(&self, name: &str) -> io::Result<Vec<u8>> {
        fs::read(self.dir()?.join(format!("{name}.sav")))
    }

    pub fn write_game(&self, name: &str, data: &[u8]) -> io::Result<()> {
        self.write(&format!("{name}.sav"), data)
    }

    fn dir(&self) -> io::Result<&Path> {
        let dir = self.dir.as_deref();
        dir.ok_or_else(|| io::Error::other("there is no directory for it"))
    }

    /// Replaces a file in one step, so that a crash leaves the old one.
    fn write(&self, name: &str, data: &[u8]) -> io::Result<()> {
        let dir = self.dir()?;
        fs::create_dir_all(dir)?;
        let unfinished = dir.join(format!("{name}.new"));
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        // The identity is a secret, the rest is nobody's business either.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&unfinished)?.write_all(data)?;
        fs::rename(unfinished, dir.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file() {
        let mut settings = Settings {
            sensitivity: 4.5,
            address: "10.0.0.2:4000".into(),
            always_run: false,
            show_crosshair: true,
            internet: false,
            relay: "https://relay.example".into(),
            ..Settings::default()
        };
        settings.remember("Ann of Quake", "10.0.0.2");
        settings.unbind(Action::Fly);
        settings.bind(Action::Jump, Button::WheelDown);
        assert_eq!(Settings::from_text(&settings.to_text()), settings);
        assert_eq!(settings.action(Button::WheelDown), Some(Action::Jump));
        assert_eq!(settings.buttons(Action::Jump).count(), 1);
    }

    #[test]
    fn a_reset_keeps_friends_and_name() {
        let mut settings = Settings {
            fov: 120.0,
            address: "10.0.0.2".into(),
            ..Settings::default()
        };
        settings.remember("Ann", "10.0.0.2");
        settings.player.name = "Bob".into();
        settings.unbind(Action::Jump);
        settings.reset();
        let mut expected = Settings {
            address: "10.0.0.2".into(),
            ..Settings::default()
        };
        expected.remember("Ann", "10.0.0.2");
        expected.player.name = "Bob".into();
        assert_eq!(settings, expected);
    }

    #[test]
    fn recent_games_are_listed_once_per_host() {
        let mut settings = Settings::default();
        let mut friend = Identity::generate();
        settings.remember("friend", &friend.invitation().to_string());
        settings.remember("server", "10.0.0.2");
        friend.renew();
        let renewed = friend.invitation().to_string();
        settings.remember("friend", &renewed);
        let expected = [("friend", renewed.as_str()), ("server", "10.0.0.2")];
        let expected = expected.map(|(name, address)| (name.into(), address.into()));
        assert_eq!(settings.recent, expected);
        for i in 0..9 {
            settings.remember("other", &format!("10.0.1.{i}"));
        }
        assert_eq!(settings.recent.len(), MAX_RECENT);
    }

    #[test]
    fn mistakes_in_the_file_do_no_harm() {
        let settings = Settings::from_text("fov NaN\nvolume 9\nfoo\nbind_jump Nothing KeyJ\n");
        assert_eq!((settings.fov, settings.volume), (90.0, 1.0));
        let jump = settings.action(Button::Key(KeyCode::KeyJ));
        assert_eq!(jump, Some(Action::Jump));
        assert_eq!(settings.action(Button::Key(KeyCode::Space)), None);
    }

    #[test]
    fn every_button_has_a_name() {
        for (_, name, _, buttons) in ACTIONS {
            for button in *buttons {
                assert_eq!(Button::from_name(&button.name()), Some(*button), "{name}");
            }
        }
    }
}
