use std::path::PathBuf;

use pmove::Vec3;
use render::Camera;

use crate::level::Level;
use crate::view::VIEW_HEIGHT;

pub const USAGE: &str = "\
usage: arquake [options]

  --basedir DIR        Quake directory with id1 inside (default: gamedata)
  --map NAME           map to load (default: e1m1)
  --original           use the original maps even if the rerelease is present
  --fullscreen         start in fullscreen
  --screenshot FILE    write a PNG instead of opening a window
  --position X,Y,Z     camera for the screenshot
  --angles PITCH,YAW   camera for the screenshot

keys: WASD move, mouse look, Space jump, C sink, F fly, R restart,
      V speed display, F11 fullscreen, Esc quit";

pub struct Options {
    basedir: PathBuf,
    original: bool,
    pub map: String,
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

    pub fn camera(&self, level: &Level) -> Camera {
        let (origin, angles) = level.spawn_point();
        Camera {
            position: self
                .position
                .unwrap_or(origin + Vec3::new(0.0, 0.0, VIEW_HEIGHT)),
            angles: self.angles.unwrap_or(angles),
        }
    }
}

fn numbers<const N: usize>(text: &str) -> Result<[f32; N], String> {
    let numbers: Option<Vec<f32>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
    numbers
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| format!("expected {N} numbers separated by commas, got {text}"))
}
