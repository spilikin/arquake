use std::error::Error;
use std::rc::Rc;

use formats::{Bsp, GameFiles, Mdl, Palette};
use render::Renderer;
use server::{Carried, Model, Progs, Server, Settings, Texts};

const QUAKEWORLD_PROGRAM: &str = "qwprogs.dat";
const PROGRAM: &str = "progs.dat";
/// Part of the full game, but not of the free episode.
const REGISTERED_FILE: &str = "maps/e2m1.bsp";

/// The installed game, from which levels are started.
pub struct Library {
    files: GameFiles,
    progs: Rc<Progs>,
    texts: Rc<Texts>,
    settings: Settings,
    palette: Palette,
    font: Vec<u8>,
}

impl Library {
    pub fn new(files: GameFiles, skill: u8, deathmatch: bool) -> Result<Self, Box<dyn Error>> {
        let program = match files.read(QUAKEWORLD_PROGRAM) {
            Ok(program) if deathmatch => program,
            _ => files.read(PROGRAM)?,
        };
        let texts = files.read("localization/loc_english.txt");
        let texts = Texts::parse(&String::from_utf8_lossy(&texts.unwrap_or_default()));
        let wad = files.read("gfx.wad")?;
        Ok(Self {
            progs: Rc::new(Progs::parse(&program)?),
            texts: Rc::new(texts),
            settings: Settings {
                skill,
                deathmatch,
                registered: files.read(REGISTERED_FILE).is_ok(),
            },
            palette: Palette::parse(&files.read("gfx/palette.lmp")?)?,
            font: formats::wad_lump(&wad, "conchars")?.to_vec(),
            files,
        })
    }

    pub fn start(
        &self,
        map: &str,
        skill: u8,
        carried: Option<&Carried>,
    ) -> Result<Server, Box<dyn Error>> {
        let settings = Settings {
            skill,
            ..self.settings
        };
        let bsp = self.load_map(map).map_err(|e| format!("{map}: {e}"))?;
        Ok(Server::new(
            Rc::clone(&self.progs),
            Rc::new(bsp),
            map,
            &settings,
            Rc::clone(&self.texts),
            carried,
        )?)
    }

    fn load_map(&self, map: &str) -> Result<Bsp, Box<dyn Error>> {
        let data = self.files.read(&format!("maps/{map}.bsp"))?;
        let lit = self.files.read(&format!("maps/{map}.lit")).ok();
        let bsp = Bsp::parse(&data, lit.as_deref()).or_else(|e| {
            // Colored light is optional, so a stale file should not block the
            // map.
            let plain = Bsp::parse(&data, None)?;
            eprintln!("ignoring colored light: {e}");
            Ok::<_, formats::Error>(plain)
        })?;
        Ok(bsp)
    }

    /// The skill to begin with.
    pub fn skill(&self) -> u8 {
        self.settings.skill
    }

    /// Name of a level for people.
    pub fn title(&self, bsp: &Bsp) -> String {
        let world = bsp.entities.first();
        let title = world.and_then(|e| e.get("message")).unwrap_or("");
        self.texts.get(title).replace("\\n", "\n")
    }

    /// Hands everything that a level needs to the renderer.
    pub fn show(&self, server: &Server, renderer: &mut Renderer) -> Result<(), render::Error> {
        enum Loaded {
            None,
            Map(usize),
            Bsp(Box<Bsp>),
            Mdl(Mdl),
        }
        let load = |name: &str| -> formats::Result<Loaded> {
            // Sprites are not supported yet.
            Ok(if name.ends_with(".bsp") {
                Loaded::Bsp(Box::new(Bsp::parse(&self.files.read(name)?, None)?))
            } else if name.ends_with(".mdl") {
                Loaded::Mdl(Mdl::parse(&self.files.read(name)?)?)
            } else {
                Loaded::None
            })
        };
        let loaded: Vec<(&str, Loaded)> = server
            .models()
            .map(|(name, model)| {
                let model = match model {
                    Model::None => Loaded::None,
                    Model::Map(part) => Loaded::Map(part),
                    // Some programs name files that were never released.
                    Model::File => load(name).unwrap_or_else(|e| {
                        eprintln!("{name}: {e}");
                        Loaded::None
                    }),
                };
                (name, model)
            })
            .collect();
        let models: Vec<(&str, render::Model)> = loaded
            .iter()
            .map(|(name, model)| {
                let model = match model {
                    Loaded::None => render::Model::None,
                    Loaded::Map(part) => render::Model::Map(*part),
                    Loaded::Bsp(bsp) => render::Model::Bsp(bsp),
                    Loaded::Mdl(mdl) => render::Model::Mdl(mdl),
                };
                (*name, model)
            })
            .collect();
        renderer.load_font(&self.font, &self.palette)?;
        renderer.load_map(server.map(), &self.palette, &models)
    }
}
