use std::path::PathBuf;

use pmove::Vec3;
use render::Camera;

pub const USAGE: &str = "\
usage: arquake [options]

  --basedir DIR        Quake directory with id1 inside (default: gamedata)
  --map NAME           map to load (default: e1m1)
  --skill N            0 easy, 1 normal, 2 hard, 3 nightmare (default: 1)
  --deathmatch         deathmatch items, no monsters; runs qwprogs.dat
                       from the game directory if present
  --original           use the original maps even if the rerelease is present
  --fullscreen         start in fullscreen
  --screenshot FILE    write a PNG instead of opening a window
  --position X,Y,Z     camera for the screenshot
  --angles PITCH,YAW   camera for the screenshot
  --benchmark          measure drawing times on this map and quit

keys: WASD move, mouse look, left button attack, 1 to 8 or wheel weapons,
      Space jump, C sink, F fly, R restart level, V speed display,
      F11 fullscreen, Esc quit";

pub struct Options {
    basedir: PathBuf,
    original: bool,
    pub map: String,
    pub skill: u8,
    pub deathmatch: bool,
    pub benchmark: bool,
    pub fullscreen: bool,
    pub screenshot: Option<PathBuf>,
    position: Option<Vec3>,
    angles: Option<Vec3>,
}

impl Options {
    /// Returns `None` if help was asked for.
    pub fn parse(args: impl Iterator<Item = String>) -> Result<Option<Self>, String> {
        let mut options = Self {
            basedir: "gamedata".into(),
            original: false,
            map: "e1m1".into(),
            skill: 1,
            deathmatch: false,
            benchmark: false,
            fullscreen: false,
            screenshot: None,
            position: None,
            angles: None,
        };
        let mut args = args;
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--basedir" => options.basedir = value()?.into(),
                "--map" => options.map = value()?,
                "--skill" => {
                    options.skill = match value()?.parse() {
                        Ok(skill @ 0..=3) => skill,
                        _ => return Err("--skill needs a number from 0 to 3".into()),
                    };
                }
                "--benchmark" => options.benchmark = true,
                "--deathmatch" => options.deathmatch = true,
                "--original" => options.original = true,
                "--fullscreen" => options.fullscreen = true,
                "--screenshot" => options.screenshot = Some(value()?.into()),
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
        Ok(Some(options))
    }

    pub fn game_dir(&self) -> PathBuf {
        let rerelease = self.basedir.join("rerelease/id1");
        if !self.original && rerelease.is_dir() {
            rerelease
        } else {
            self.basedir.join("id1")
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

fn numbers<const N: usize>(text: &str) -> Result<[f32; N], String> {
    let numbers: Option<Vec<f32>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
    numbers
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| format!("expected {N} numbers separated by commas, got {text}"))
}
