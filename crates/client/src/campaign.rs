//! Quake itself and the expansions that are installed beside it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use formats::GameFiles;

use crate::library::Library;

/// Name of Quake itself among the campaigns.
pub const MAIN: &str = "";

#[derive(Debug, PartialEq, Eq)]
pub struct Expansion {
    /// Its directory in the rerelease.
    pub id: &'static str,
    pub title: &'static str,
    /// A map that nothing else contains, to recognize it.
    marker: &'static str,
    pub coop_maps: &'static [&'static str],
    pub deathmatch_maps: &'static [&'static str],
}

/// Those that have been tested.
pub const EXPANSIONS: [Expansion; 1] = [Expansion {
    id: "mg3",
    title: "Dawn of the Machine",
    marker: "maps/map2b.bsp",
    coop_maps: &[
        "start", "hub", "map1", "map2", "map3", "map4", "map5", "map6", "map7", "map8",
    ],
    deathmatch_maps: &["dm1"],
}];

impl Expansion {
    pub fn find(id: &str) -> Option<&'static Self> {
        EXPANSIONS.iter().find(|expansion| expansion.id == id)
    }

    pub fn of(files: &GameFiles) -> Option<&'static Self> {
        EXPANSIONS.iter().find(|e| files.contains(e.marker))
    }

    /// Name of the file that holds the whole expansion.
    pub fn file(&self) -> String {
        format!("quake-{}.arq", self.id)
    }

    /// Where it lies in a folder with Quake, if it does.
    pub fn place_in(&self, folder: &Path) -> Option<PathBuf> {
        let dirs = [folder.join("rerelease").join(self.id), folder.join(self.id)];
        let mut dirs = dirs.into_iter();
        dirs.find(|dir| dir.join("pak0.pak").is_file())
            .or_else(|| Some(folder.join(self.file())).filter(|file| file.is_file()))
    }
}

/// For people.
pub fn title(campaign: &str) -> &str {
    match Expansion::find(campaign) {
        Some(expansion) => expansion.title,
        None if campaign == MAIN => "Quake",
        None => "an unknown expansion",
    }
}

#[derive(Clone)]
pub struct Installed {
    pub expansion: &'static Expansion,
    path: PathBuf,
    /// In bytes.
    pub size: u64,
}

pub struct Campaigns {
    pub main: Rc<Library>,
    pub main_size: u64,
    pub expansions: Vec<Installed>,
    opened: RefCell<HashMap<&'static str, Rc<Library>>>,
}

impl Campaigns {
    /// `dirs` are the game directory and that of the other edition, `basedir`
    /// is the folder or file that they come from.
    pub fn open(dirs: &(PathBuf, PathBuf), basedir: &Path) -> Result<Self, Box<dyn Error>> {
        let (dir, other_dir) = dirs;
        let main = Library::open(dir, Some(other_dir))?;
        let folder = match basedir.is_file() {
            true => basedir.parent().unwrap_or(basedir),
            false => basedir,
        };
        // Expansions of the rerelease need its files.
        let known = EXPANSIONS.iter().filter(|_| main.is_rerelease);
        let expansions = known.filter_map(|expansion| {
            let path = expansion.place_in(folder)?;
            let size = size_of(&path);
            Some(Installed {
                expansion,
                path,
                size,
            })
        });
        Ok(Self {
            expansions: expansions.collect(),
            main_size: size_of(dir),
            opened: RefCell::default(),
            main: Rc::new(main),
        })
    }

    #[cfg(test)]
    pub fn only(library: Rc<Library>) -> Self {
        Self {
            main: library,
            main_size: 0,
            expansions: Vec::new(),
            opened: RefCell::default(),
        }
    }

    /// The same without one of the expansions.
    pub fn without(&self, expansion: &Expansion) -> Self {
        let mut expansions = self.expansions.clone();
        expansions.retain(|installed| installed.expansion != expansion);
        Self {
            main: Rc::clone(&self.main),
            main_size: self.main_size,
            expansions,
            opened: RefCell::default(),
        }
    }

    /// The files of a campaign.
    pub fn library(&self, campaign: &str) -> Result<Rc<Library>, Box<dyn Error>> {
        if campaign == MAIN {
            return Ok(Rc::clone(&self.main));
        }
        if let Some(library) = self.opened.borrow().get(campaign) {
            return Ok(Rc::clone(library));
        }
        let mut installed = self.expansions.iter();
        let found = installed.find(|installed| installed.expansion.id == campaign);
        let Some(installed) = found else {
            let title = title(campaign);
            return Err(match Expansion::find(campaign) {
                Some(_) => format!(
                    "This game needs the expansion {title}. \
                     Add it in the options, under game data."
                ),
                None => format!("This game needs {title}."),
            }
            .into());
        };
        let library = Library::open_expansion(installed.expansion, &installed.path, &self.main)?;
        let library = Rc::new(library);
        let mut opened = self.opened.borrow_mut();
        opened.insert(installed.expansion.id, Rc::clone(&library));
        Ok(library)
    }
}

pub fn size_of(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return fs::metadata(path).map_or(0, |data| data.len());
    };
    let entries = entries.filter_map(Result::ok);
    entries
        .map(|entry| match entry.metadata() {
            Ok(data) if data.is_dir() => size_of(&entry.path()),
            Ok(data) => data.len(),
            Err(_) => 0,
        })
        .sum()
}

/// "72 MB", for people.
pub fn describe_size(bytes: u64) -> String {
    match bytes / 1_000_000 {
        0 => "less than 1 MB".into(),
        megabytes @ 1..1000 => format!("{megabytes} MB"),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}
