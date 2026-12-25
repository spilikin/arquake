use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use formats::{Bsp, GameFiles, Mdl, Palette, Sound, Sprite};
use protocol::{Level, Mode, checksum};
use render::Renderer;
use server::{GameError, LevelSource, Progs, Texts};

use crate::pictures::Pictures;

const QUAKEWORLD_PROGRAM: &str = "qwprogs.dat";
const PROGRAM: &str = "progs.dat";
/// Part of the full game, but not of the free episode.
const REGISTERED_FILE: &str = "maps/e2m1.bsp";

/// Models that the client needs for effects, whatever the level uses. They
/// come before those of the level.
const OWN_MODELS: [&str; 4] = [
    "progs/s_explod.spr",
    "progs/bolt.mdl",
    "progs/bolt2.mdl",
    "progs/bolt3.mdl",
];
pub const EXPLOSION: usize = 0;
pub const FIRST_BOLT: usize = 1;
/// Number of a level's first model for the renderer.
pub const LEVEL_MODELS: usize = OWN_MODELS.len();

/// The installed game: levels, models, pictures and sounds.
pub struct Library {
    files: GameFiles,
    /// The other edition of the game, in case a server uses its maps.
    other_files: Option<GameFiles>,
    texts: Rc<Texts>,
    palette: Palette,
    pub pictures: Pictures,
    pub is_registered: bool,
    /// Which Quake this is, for people.
    pub edition: &'static str,
    /// Server and client on the same computer share the map.
    last_map: RefCell<Option<(String, LoadedMap)>>,
    sounds: RefCell<HashMap<String, Option<Arc<Sound>>>>,
}

#[derive(Clone)]
pub struct LoadedMap {
    pub bsp: Rc<Bsp>,
    pub checksum: u32,
}

enum Loaded {
    None,
    Map(usize),
    Bsp(Box<Bsp>),
    Mdl(Mdl),
    Sprite(Sprite),
}

impl Loaded {
    fn model(&self) -> render::Model<'_> {
        match self {
            Self::None => render::Model::None,
            Self::Map(part) => render::Model::Map(*part),
            Self::Bsp(bsp) => render::Model::Bsp(bsp),
            Self::Mdl(mdl) => render::Model::Mdl(mdl),
            Self::Sprite(sprite) => render::Model::Sprite(sprite),
        }
    }
}

/// The part of the map that a model name stands for.
pub fn map_part(name: &str) -> Option<usize> {
    if name.starts_with("maps/") && !name.starts_with("maps/b_") {
        return Some(0);
    }
    name.strip_prefix('*')?.parse().ok()
}

impl Library {
    pub fn open(dir: &Path, other_dir: Option<&Path>) -> Result<Self, Box<dyn Error>> {
        let files =
            GameFiles::open(dir).map_err(|e| format!("no Quake in {}: {e}", dir.display()))?;
        let texts = files.read("localization/loc_english.txt");
        let texts = Texts::parse(&String::from_utf8_lossy(&texts.unwrap_or_default()));
        let palette = Palette::parse(&files.read("gfx/palette.lmp")?)?;
        let edition = if dir.is_file() {
            "a single game file"
        } else if dir.ends_with("rerelease/id1") {
            "the rerelease of 2021"
        } else {
            "the original of 1996"
        };
        Ok(Self {
            edition,
            pictures: Pictures::load(&files, &palette)?,
            texts: Rc::new(texts),
            palette,
            is_registered: files.read(REGISTERED_FILE).is_ok(),
            files,
            other_files: other_dir.and_then(|dir| GameFiles::open(dir).ok()),
            last_map: RefCell::default(),
            sounds: RefCell::default(),
        })
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// What a server needs to run levels.
    pub fn source(self: &Rc<Self>, mode: Mode) -> Result<Box<dyn LevelSource>, Box<dyn Error>> {
        let program = match self.files.read(QUAKEWORLD_PROGRAM) {
            Ok(program) if mode == Mode::Deathmatch => program,
            _ => self.files.read(PROGRAM)?,
        };
        Ok(Box::new(Source {
            library: Rc::clone(self),
            progs: Rc::new(Progs::parse(&program)?),
            checksum: checksum(&program),
        }))
    }

    /// A map, if given one with this checksum.
    pub fn load_map(&self, map: &str, wanted: Option<u32>) -> Result<LoadedMap, Box<dyn Error>> {
        if let Some((name, loaded)) = &*self.last_map.borrow()
            && name == map
            && wanted.is_none_or(|wanted| wanted == loaded.checksum)
        {
            return Ok(loaded.clone());
        }
        let name = format!("maps/{map}.bsp");
        let mut error = format!("the map {map} is missing");
        for files in [Some(&self.files), self.other_files.as_ref()] {
            let Some(data) = files.and_then(|files| files.read(&name).ok()) else {
                continue;
            };
            let sum = checksum(&data);
            if wanted.is_some_and(|wanted| wanted != sum) {
                error = format!("the server has another version of the map {map}");
                continue;
            }
            let lit = files.and_then(|files| files.read(&format!("maps/{map}.lit")).ok());
            let bsp = Bsp::parse(&data, lit.as_deref()).or_else(|e| {
                // Colored light is optional, so a stale file should not block
                // the map.
                let plain = Bsp::parse(&data, None)?;
                eprintln!("ignoring colored light: {e}");
                Ok::<_, formats::Error>(plain)
            });
            let loaded = LoadedMap {
                bsp: Rc::new(bsp.map_err(|e| format!("{map}: {e}"))?),
                checksum: sum,
            };
            *self.last_map.borrow_mut() = Some((map.into(), loaded.clone()));
            return Ok(loaded);
        }
        Err(error.into())
    }

    /// Name of a level for people.
    pub fn title(&self, bsp: &Bsp) -> String {
        let world = bsp.entities.first();
        let title = world.and_then(|e| e.get("message")).unwrap_or("");
        self.texts.get(title).replace("\\n", "\n")
    }

    /// `None` if there is no such sound. That is remembered, so it is only
    /// reported once.
    pub fn sound(&self, name: &str) -> Option<Arc<Sound>> {
        let load = |name: &str| {
            let data = self.files.read(&format!("sound/{name}"))?;
            Sound::parse(&data)
        };
        let mut sounds = self.sounds.borrow_mut();
        let sound = sounds.entry(name.into()).or_insert_with(|| {
            let sound = load(name).map_err(|e| eprintln!("sound/{name}: {e}"));
            sound.ok().map(Arc::new)
        });
        sound.clone()
    }

    /// A piece of music by its number on the original CD, where the first track
    /// held the game itself.
    pub fn music(&self, track: u8) -> Option<Vec<u8>> {
        let editions = [Some(&self.files), self.other_files.as_ref()];
        editions.into_iter().flatten().find_map(|files| {
            let find = |number: u8| {
                let names = ["ogg", "mp3", "opus"].map(|e| format!("music/track{number:02}.{e}"));
                names.into_iter().find(|name| files.contains(name))
            };
            // Some collections only count the music.
            let is_shifted = find(1).is_some();
            let name = find(track.checked_sub(u8::from(is_shifted))?)?;
            let data = files.read(&name).map_err(|e| eprintln!("{name}: {e}"));
            data.ok()
        })
    }

    fn load_model(&self, name: &str) -> Loaded {
        if name.is_empty() {
            return Loaded::None;
        }
        if let Some(part) = map_part(name) {
            return Loaded::Map(part);
        }
        let load = || -> formats::Result<Loaded> {
            let data = self.files.read(name)?;
            Ok(if name.ends_with(".bsp") {
                Loaded::Bsp(Box::new(Bsp::parse(&data, None)?))
            } else if name.ends_with(".spr") {
                Loaded::Sprite(Sprite::parse(&data)?)
            } else {
                Loaded::Mdl(Mdl::parse(&data)?)
            })
        };
        // Some programs name files that were never released.
        load().unwrap_or_else(|e| {
            eprintln!("{name}: {e}");
            Loaded::None
        })
    }

    /// How a model behaves on its own, see [`formats::mdl::flags`].
    pub fn model_flags(&self, name: &str) -> u32 {
        const FLAGS_OFFSET: usize = 76;
        if !name.ends_with(".mdl") {
            return 0;
        }
        let data = self.files.read(name).unwrap_or_default();
        let flags = data.get(FLAGS_OFFSET..).and_then(<[u8]>::first_chunk);
        flags.map_or(0, |bytes| u32::from_le_bytes(*bytes))
    }

    /// Hands everything that a level needs to the renderer.
    pub fn show(
        &self,
        level: &Level,
        bsp: &Bsp,
        renderer: &mut Renderer,
    ) -> Result<(), render::Error> {
        let own = OWN_MODELS.iter().copied();
        let names = own.chain(level.models.iter().map(String::as_str));
        let loaded: Vec<(&str, Loaded)> = names.map(|n| (n, self.load_model(n))).collect();
        let models: Vec<_> = loaded.iter().map(|(n, m)| (*n, m.model())).collect();
        renderer.load_map(bsp, &self.palette, &models)
    }

    pub fn show_model(&self, name: &str, renderer: &mut Renderer) -> Result<(), render::Error> {
        renderer.add_model(name, &self.load_model(name).model())
    }
}

struct Source {
    library: Rc<Library>,
    progs: Rc<Progs>,
    checksum: u32,
}

impl LevelSource for Source {
    fn load(&mut self, map: &str) -> server::Result<(Rc<Bsp>, u32)> {
        let loaded = self.library.load_map(map, None);
        let LoadedMap { bsp, checksum } = loaded.map_err(|e| GameError::new(e.to_string()))?;
        Ok((bsp, checksum))
    }

    fn program(&self) -> (Rc<Progs>, u32) {
        (Rc::clone(&self.progs), self.checksum)
    }

    fn texts(&self) -> Rc<Texts> {
        Rc::clone(&self.library.texts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn both_ways_to_count_music_name_the_same_track() {
        let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            Into::into,
        );
        let start = |edition: &str| {
            let library = Library::open(&data.join(edition), None).unwrap();
            assert!(library.music(0).is_none() && library.music(1).is_none());
            library.music(2)
        };
        let expected = |name: &str| std::fs::read(data.join(name)).ok();
        assert!(start("id1") == expected("id1/music/track01.mp3"));
        if data.join("rerelease/id1").is_dir() {
            assert!(start("rerelease/id1") == expected("rerelease/id1/music/track02.ogg"));
        }
    }
}
