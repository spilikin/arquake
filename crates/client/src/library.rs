use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use formats::md5::Vertex;
use formats::mdl::flags;
use formats::{Bsp, ColorImage, GameFiles, Md5, Mdl, Palette, Sound, Sprite};
use protocol::{Level, Mode, checksum};
use render::{Renderer, SkyBox};
use server::{GameError, LevelSource, Progs, Texts};

use crate::campaign::{Expansion, MAIN};
use crate::pictures::Pictures;

const QUAKEWORLD_PROGRAM: &str = "qwprogs.dat";
const PROGRAM: &str = "progs.dat";
/// Only the rerelease has it.
const TEXTS: &str = "localization/loc_english.txt";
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

/// Boxes that were made like maps, with their detailed model, the middle of the
/// box and whether the model must turn by a right angle. Maps start at a
/// corner, models in the middle.
const BOXES: [(&str, &str, [f32; 2], bool); 11] = [
    ("maps/b_batt0.bsp", "progs/cellssmall", [12.0, 12.0], false),
    ("maps/b_batt1.bsp", "progs/cellslarge", [16.0, 16.0], false),
    ("maps/b_bh10.bsp", "progs/health15", [16.0, 16.0], false),
    ("maps/b_bh25.bsp", "progs/health25", [16.0, 16.0], false),
    ("maps/b_bh100.bsp", "progs/health100", [16.0, 16.0], false),
    ("maps/b_nail0.bsp", "progs/nailssmall", [12.0, 12.0], false),
    ("maps/b_nail1.bsp", "progs/nailslarge", [16.0, 16.0], false),
    ("maps/b_rock0.bsp", "progs/rocketssmall", [8.0, 8.0], false),
    ("maps/b_rock1.bsp", "progs/rocketslarge", [16.0, 8.0], true),
    (
        "maps/b_shell0.bsp",
        "progs/shellssmall",
        [12.0, 12.0],
        false,
    ),
    (
        "maps/b_shell1.bsp",
        "progs/shellslarge",
        [16.0, 16.0],
        false,
    ),
];
/// The detailed boxes were made smaller than the old ones.
const BOX_SCALE: f32 = 1.6;
/// The only detailed model that points up instead of forward.
const UPRIGHT_MODEL: &str = "progs/grenade.mdl";

/// Quake or an expansion: levels, models, pictures and sounds.
pub struct Library {
    /// See [`Level::campaign`].
    pub campaign: &'static str,
    /// The game directory or file of Quake itself.
    path: PathBuf,
    files: GameFiles,
    /// The other edition of the game, in case a server uses its maps.
    other_files: Option<GameFiles>,
    texts: Rc<Texts>,
    palette: Palette,
    pub pictures: Pictures,
    pub is_registered: bool,
    /// Which Quake this is, for people.
    pub edition: &'static str,
    pub is_rerelease: bool,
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
    Md5 { model: Md5, rotates: bool },
    Sprite(Sprite),
}

impl Loaded {
    fn model(&self) -> render::Model<'_> {
        match self {
            Self::None => render::Model::None,
            Self::Map(part) => render::Model::Map(*part),
            Self::Bsp(bsp) => render::Model::Bsp(bsp),
            Self::Mdl(mdl) => render::Model::Mdl(mdl),
            Self::Md5 { model, rotates } => render::Model::Md5 {
                model,
                rotates: *rotates,
            },
            Self::Sprite(sprite) => render::Model::Sprite(sprite),
        }
    }
}

/// The part of the map that a model name stands for.
pub fn map_part(name: &str) -> Option<usize> {
    if let Some(map) = name.strip_prefix("maps/") {
        let is_item = map.starts_with("b_") || map.contains('/');
        return (!is_item).then_some(0);
    }
    name.strip_prefix('*')?.parse().ok()
}

impl Library {
    pub fn open(dir: &Path, other_dir: Option<&Path>) -> Result<Self, Box<dyn Error>> {
        let files =
            GameFiles::open(dir).map_err(|e| format!("no Quake in {}: {e}", dir.display()))?;
        let edition = if dir.is_file() {
            "a single game file"
        } else if dir.ends_with("rerelease/id1") {
            "the rerelease of 2021"
        } else {
            "the original of 1996"
        };
        let other_files = other_dir.and_then(|dir| GameFiles::open(dir).ok());
        Self::with(files, other_files, MAIN, edition, dir)
    }

    /// An expansion, which also uses the files of Quake.
    pub fn open_expansion(
        expansion: &'static Expansion,
        path: &Path,
        main: &Self,
    ) -> Result<Self, Box<dyn Error>> {
        let files = GameFiles::open(path).map_err(|e| format!("{}: {e}", expansion.title))?;
        let files = files.based_on(GameFiles::open(&main.path)?);
        Self::with(files, None, expansion.id, expansion.title, &main.path)
    }

    fn with(
        files: GameFiles,
        other_files: Option<GameFiles>,
        campaign: &'static str,
        edition: &'static str,
        path: &Path,
    ) -> Result<Self, Box<dyn Error>> {
        let texts = files.read(TEXTS);
        let is_rerelease = texts.is_ok();
        let texts = Texts::parse(&String::from_utf8_lossy(&texts.unwrap_or_default()));
        let palette = Palette::parse(&files.read("gfx/palette.lmp")?)?;
        Ok(Self {
            campaign,
            path: path.into(),
            edition,
            is_rerelease,
            pictures: Pictures::load(&files, &palette)?,
            texts: Rc::new(texts),
            palette,
            is_registered: files.read(REGISTERED_FILE).is_ok(),
            files,
            other_files,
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
        self.texts.title(bsp)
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
                match self.detailed_box(name) {
                    Some(model) => Loaded::Md5 {
                        model,
                        rotates: false,
                    },
                    None => Loaded::Bsp(Box::new(Bsp::parse(&data, None)?)),
                }
            } else if name.ends_with(".spr") {
                Loaded::Sprite(Sprite::parse(&data)?)
            } else {
                let mdl = Mdl::parse(&data)?;
                match self.detailed_model(name, &mdl) {
                    Some(model) => Loaded::Md5 {
                        model,
                        rotates: mdl.flags & flags::ROTATES != 0,
                    },
                    None => Loaded::Mdl(mdl),
                }
            })
        };
        // Some programs name files that were never released.
        load().unwrap_or_else(|e| {
            eprintln!("{name}: {e}");
            Loaded::None
        })
    }

    /// The model that the rerelease shows instead, if it can stand in for every
    /// frame. Programs choose frames by number.
    fn detailed_model(&self, name: &str, mdl: &Mdl) -> Option<Md5> {
        let mut model = self.load_md5(name.strip_suffix(".mdl")?)?;
        if name == UPRIGHT_MODEL {
            for Vertex { position, normal } in model.poses.iter_mut().flatten() {
                [*position, *normal] = [*position, *normal].map(|[x, y, z]| [z, y, -x]);
            }
        }
        let is_plain = mdl.frames.len() == mdl.poses.len();
        (is_plain && model.poses.len() >= mdl.frames.len()).then_some(model)
    }

    fn detailed_box(&self, name: &str) -> Option<Md5> {
        let mut boxes = BOXES.iter();
        let &(_, detailed, middle, turns) = boxes.find(|(old, ..)| *old == name)?;
        let mut model = self.load_md5(detailed)?;
        for Vertex { position, normal } in model.poses.iter_mut().flatten() {
            if turns {
                [*position, *normal] = [*position, *normal].map(|[x, y, z]| [y, -x, z]);
            }
            *position = position.map(|v| v * BOX_SCALE);
            position[0] += middle[0];
            position[1] += middle[1];
        }
        Some(model)
    }

    /// `name` comes without its extension.
    fn load_md5(&self, name: &str) -> Option<Md5> {
        let mesh = self.files.read(&format!("{name}.md5mesh")).ok()?;
        let animation = self.files.read(&format!("{name}.md5anim")).ok();
        let image = |skin, image| {
            let name = format!("{name}_{skin:02}_{image:02}.lmp");
            self.files.read(&name).ok()
        };
        let images = |skin| (0..100).map_while(|i| image(skin, i)).collect::<Vec<_>>();
        let skins: Vec<_> = (0..100)
            .map(images)
            .take_while(|images| !images.is_empty())
            .collect();
        Md5::parse(&mesh, animation.as_deref(), &skins)
            .map_err(|e| eprintln!("{name}: {e}"))
            .ok()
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
        renderer.load_map(bsp, &self.palette, &models, self.sky_box(bsp).as_ref())
    }

    /// The surroundings that the map names, if it does.
    fn sky_box(&self, bsp: &Bsp) -> Option<SkyBox> {
        let world = bsp.entities.first()?;
        let name = world.get("sky").or(world.get("_sky"))?;
        let mut sides = Vec::new();
        for side in ["rt", "lf", "bk", "ft", "up", "dn"] {
            let name = format!("gfx/env/{name}{side}.tga");
            let read = || ColorImage::parse_tga(&self.files.read(&name)?);
            sides.push(read().map_err(|e| eprintln!("{name}: {e}")).ok()?);
        }
        let is_even = sides.iter().all(|side| side.size == sides[0].size);
        SkyBox::try_from(sides).ok().filter(|_| is_even)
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

    fn campaign(&self) -> &str {
        self.library.campaign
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

    /// Lowest and highest corner.
    fn bounds(points: impl Iterator<Item = [f32; 3]>) -> [[f32; 3]; 2] {
        points.fold([[f32::MAX; 3], [f32::MIN; 3]], |[low, high], p| {
            [
                [0, 1, 2].map(|i| low[i].min(p[i])),
                [0, 1, 2].map(|i| high[i].max(p[i])),
            ]
        })
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn detailed_models_stand_where_the_old_ones_do() {
        let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            Into::into,
        );
        let dir = data.join("rerelease/id1");
        if !dir.is_dir() {
            return;
        }
        let library = Library::open(&dir, None).unwrap();
        let names = library.files.packed_names().into_iter();
        let names =
            names.filter_map(|name| Some(format!("{}.mdl", name.strip_suffix(".md5mesh")?)));
        let names: Vec<_> = names.filter(|name| library.files.contains(name)).collect();
        assert_eq!(names.len(), 48);
        for name in names {
            let mdl = Mdl::parse(&library.files.read(&name).unwrap()).unwrap();
            let model = library.detailed_model(&name, &mdl).expect(&name);
            assert_eq!(model.skins.len(), mdl.skins.len(), "{name}");
            // Flashes of weapons are hidden in other places.
            if name.starts_with("progs/v_") {
                continue;
            }
            for (number, (old, new)) in mdl.poses.iter().zip(&model.poses).enumerate() {
                let old = old
                    .iter()
                    .map(|v| [0, 1, 2].map(|i| f32::from(v[i]) * mdl.scale[i] + mdl.origin[i]));
                let (old, new) = (bounds(old), bounds(new.iter().map(|v| v.position)));
                for i in 0..3 {
                    let size = (old[1][i] - old[0][i]).max(16.0);
                    let distance = (old[0][i] + old[1][i] - new[0][i] - new[1][i]).abs() / 2.0;
                    assert!(distance < 0.5 * size, "{name}, frame {number}");
                }
            }
        }
        for (name, ..) in BOXES {
            let bsp = Bsp::parse(&library.files.read(name).unwrap(), None).unwrap();
            let model = library.detailed_box(name).expect(name);
            let old = bounds(bsp.faces.iter().flat_map(|f| f.vertices.iter().copied()));
            let new = bounds(model.poses[0].iter().map(|v| v.position));
            for (old, new) in old.iter().flatten().zip(new.iter().flatten()) {
                assert!((old - new).abs() < 1.1, "{name}");
            }
        }
    }
}
