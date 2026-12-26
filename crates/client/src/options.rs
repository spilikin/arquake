use std::path::{Path, PathBuf};

use pmove::Vec3;
use protocol::Mode;
use render::Camera;
use server::Settings as Rules;

use crate::campaign::{Expansion, MAIN};

/// The whole game in one file, see [`crate::pack`].
pub const GAME_FILE: &str = "quake.arq";

pub const USAGE: &str = "\
usage: arquake [options]

Without --map, --host or --join, the game starts with its menu.

  --map NAME           play this map alone
  --game NAME          play an expansion of the rerelease: mg3. It lies beside
                       id1, or as quake-mg3.arq beside quake.arq
  --skill N            0 easy, 1 normal, 2 hard, 3 nightmare (default: 1)

  --join ADDRESS       join a game, by invitation or by address in the local
                       network
  --host               let others join, together with --map
  --dedicated          only run the server, without window and own player
  --coop               play together (default for --host)
  --deathmatch         play against each other; runs qwprogs.dat from the
                       game directory if present
  --local              keep the game off the internet, only the local network
                       can join
  --relay URL          use this relay server instead of the public ones
  --players N          places in the game (default: 8)
  --frags N            points that end a level of a deathmatch
  --minutes N          time that ends a level of a deathmatch
  --port N             port for others to join (default: 27500)

  --basedir PATH       Quake directory with id1 or quake.arq inside, or a game
                       file (default: gamedata, then the one next to the
                       settings)
  --original           use the original maps even if the rerelease is present
  --pack FILE          write everything that the game needs into one small file
                       and quit; with --game, only the expansion
  --classic-light      no shadows and highlights beyond those of the original
  --fullscreen         start in fullscreen
  --silent             no sound

  --screenshot FILE    write a PNG instead of opening a window
  --press KEYS         buttons to press before the screenshot, by the names in
                       settings.txt, separated by commas
  --wait SECONDS       time to play before the screenshot (default: 1)
  --position X,Y,Z     camera for the screenshot
  --angles PITCH,YAW   camera for the screenshot
  --benchmark          measure drawing times on this map and quit";

pub struct Options {
    basedir: Option<PathBuf>,
    original: bool,
    map: Option<String>,
    pub expansion: Option<&'static Expansion>,
    skill: u8,
    mode: Option<Mode>,
    max_players: usize,
    frag_limit: u32,
    time_limit: u32,
    pub host: bool,
    pub local: bool,
    pub relay: Option<String>,
    pub dedicated: bool,
    pub join: Option<String>,
    pub port: Option<u16>,
    pub benchmark: bool,
    pub pack: Option<PathBuf>,
    pub fullscreen: bool,
    pub classic_light: bool,
    pub silent: bool,
    pub screenshot: Option<PathBuf>,
    pub press: Vec<String>,
    pub wait: f64,
    position: Option<Vec3>,
    angles: Option<Vec3>,
}

impl Options {
    /// Returns `None` if help was asked for.
    pub fn parse(args: impl Iterator<Item = String>) -> Result<Option<Self>, String> {
        let mut options = Self {
            basedir: None,
            original: false,
            map: None,
            expansion: None,
            skill: 1,
            mode: None,
            max_players: 8,
            frag_limit: 0,
            time_limit: 0,
            host: false,
            local: false,
            relay: None,
            dedicated: false,
            join: None,
            port: None,
            benchmark: false,
            pack: None,
            fullscreen: false,
            classic_light: false,
            silent: false,
            screenshot: None,
            press: Vec::new(),
            wait: 1.0,
            position: None,
            angles: None,
        };
        let mut args = args;
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--basedir" => options.basedir = Some(value()?.into()),
                "--map" => options.map = Some(value()?),
                "--game" => {
                    let id = value()?;
                    let expansion = Expansion::find(&id);
                    options.expansion = Some(expansion.ok_or(format!("unknown expansion {id}"))?);
                }
                "--skill" => options.skill = number(&arg, &value()?, 0, 3)?,
                "--join" => options.join = Some(value()?),
                "--local" => options.local = true,
                "--relay" => options.relay = Some(value()?),
                "--host" => options.host = true,
                "--dedicated" => options.dedicated = true,
                "--coop" => options.mode = Some(Mode::Coop),
                "--deathmatch" => options.mode = Some(Mode::Deathmatch),
                "--players" => {
                    options.max_players = number(&arg, &value()?, 1, protocol::MAX_PLAYERS)?;
                }
                "--frags" => options.frag_limit = number(&arg, &value()?, 0, 1000)?,
                "--minutes" => options.time_limit = number(&arg, &value()?, 0, 1000)?,
                "--port" => options.port = Some(number(&arg, &value()?, 1, u16::MAX)?),
                "--benchmark" => options.benchmark = true,
                "--pack" => options.pack = Some(value()?.into()),
                "--original" => options.original = true,
                "--classic-light" => options.classic_light = true,
                "--fullscreen" => options.fullscreen = true,
                "--silent" => options.silent = true,
                "--screenshot" => options.screenshot = Some(value()?.into()),
                "--press" => options.press = value()?.split(',').map(String::from).collect(),
                "--wait" => options.wait = number(&arg, &value()?, 0.0, 600.0)?,
                "--position" => {
                    let [x, y, z] = numbers(&value()?)?;
                    options.position = Some(Vec3::new(x, y, z));
                }
                "--angles" => {
                    let [pitch, yaw] = numbers(&value()?)?;
                    options.angles = Some(Vec3::new(pitch, yaw, 0.0));
                }
                "--help" | "-h" => return Ok(None),
                _ => return Err(format!("unknown option {arg}")),
            }
        }
        if options.join.is_some() && (options.host || options.dedicated || options.map.is_some()) {
            return Err("--join cannot be combined with --host, --dedicated or --map".into());
        }
        Ok(Some(options))
    }

    /// The Quake directory. `fallback` is used if neither an option names one
    /// nor `gamedata` exists in the current directory.
    pub fn basedir(&self, fallback: Option<PathBuf>) -> PathBuf {
        let here = PathBuf::from("gamedata");
        match (&self.basedir, fallback) {
            (Some(dir), _) => dir.clone(),
            (None, Some(fallback)) if !here.is_dir() => fallback,
            _ => here,
        }
    }

    pub fn has_basedir(&self) -> bool {
        self.basedir.is_some()
    }

    /// The game directory, then that of the other edition. The first can also
    /// be a game file.
    pub fn game_dirs(&self, basedir: &Path) -> (PathBuf, PathBuf) {
        let rerelease = basedir.join("rerelease/id1");
        let original = basedir.join("id1");
        let game_file = basedir.join(GAME_FILE);
        if basedir.is_file() {
            (basedir.into(), original)
        } else if !rerelease.is_dir() && !original.is_dir() && game_file.is_file() {
            (game_file, original)
        } else if !self.original && rerelease.is_dir() {
            (rerelease, original)
        } else {
            (original, rerelease)
        }
    }

    pub fn campaign(&self) -> &'static str {
        self.expansion.map_or(MAIN, |expansion| expansion.id)
    }

    /// The map to start with, unless the menu should come first.
    pub fn map(&self) -> Option<String> {
        let is_needed = self.host
            || self.dedicated
            || self.benchmark
            || self.mode.is_some()
            || self.expansion.is_some();
        let default = match (self.mode, self.expansion) {
            (Some(Mode::Deathmatch), None) => "e1m7",
            (Some(Mode::Deathmatch), Some(expansion)) => expansion.deathmatch_maps[0],
            (_, None) if self.benchmark => "e1m1",
            _ => "start",
        };
        let default = is_needed.then(|| default.into());
        self.map.clone().or(default)
    }

    pub fn rules(&self, is_registered: bool) -> Rules {
        let is_shared = self.host || self.dedicated;
        let mode = match self.mode {
            Some(mode) => mode,
            None if is_shared => Mode::Coop,
            None => Mode::Single,
        };
        Rules {
            skill: self.skill,
            mode,
            max_players: if is_shared { self.max_players } else { 1 },
            frag_limit: self.frag_limit,
            time_limit: self.time_limit,
            registered: is_registered,
        }
    }

    /// Replaces parts of the camera, for screenshots.
    pub fn place_camera(&self, camera: &mut Camera) {
        if let Some(position) = self.position {
            camera.position = position;
        }
        if let Some(angles) = self.angles {
            camera.angles = angles;
        }
    }

    pub fn moves_camera(&self) -> bool {
        self.position.is_some() || self.angles.is_some()
    }
}

fn number<T>(option: &str, text: &str, from: T, to: T) -> Result<T, String>
where
    T: std::str::FromStr + PartialOrd + std::fmt::Display,
{
    let number = text.parse().ok().filter(|n| (&from..=&to).contains(&n));
    number.ok_or_else(|| format!("{option} needs a number from {from} to {to}"))
}

fn numbers<const N: usize>(text: &str) -> Result<[f32; N], String> {
    let numbers: Option<Vec<f32>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
    numbers
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| format!("expected {N} numbers separated by commas, got {text}"))
}
