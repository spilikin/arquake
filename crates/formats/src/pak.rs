use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::archive::Archive;
use crate::reader::Reader;
use crate::{Error, Result};

const ENTRY_SIZE: usize = 64;

struct Pak {
    file: Mutex<File>,
    entries: HashMap<String, (u32, u32)>,
}

impl Pak {
    fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut header = [0; 12];
        file.read_exact(&mut header)?;
        let mut r = Reader::new(&header);
        if &r.array::<4>()? != b"PACK" {
            return Err(Error::invalid("not a pak file"));
        }
        let (offset, len) = (r.u32()?, r.u32()?);
        if u64::from(offset) + u64::from(len) > size {
            return Err(Error::invalid("pak directory lies outside the file"));
        }
        let mut directory = vec![0; len as usize];
        file.seek(SeekFrom::Start(offset.into()))?;
        file.read_exact(&mut directory)?;

        let mut entries = HashMap::new();
        for entry in directory.as_chunks::<ENTRY_SIZE>().0 {
            let mut r = Reader::new(entry);
            let name = r.name::<56>()?;
            let (offset, len) = (r.u32()?, r.u32()?);
            if u64::from(offset) + u64::from(len) > size {
                return Err(Error::invalid(format!("pak entry {name} is truncated")));
            }
            entries.insert(name, (offset, len));
        }
        Ok(Self {
            file: Mutex::new(file),
            entries,
        })
    }

    fn read(&self, name: &str) -> Option<Result<Vec<u8>>> {
        let &(offset, len) = self.entries.get(name)?;
        let read = || {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            let mut data = vec![0; len as usize];
            file.seek(SeekFrom::Start(offset.into()))?;
            file.read_exact(&mut data)?;
            Ok(data)
        };
        Some(read())
    }
}

enum Package {
    Pak(Pak),
    Archive(Archive),
}

impl Package {
    fn read(&self, name: &str) -> Option<Result<Vec<u8>>> {
        match self {
            Self::Pak(pak) => pak.read(name),
            Self::Archive(archive) => archive.read(name),
        }
    }

    fn contains(&self, name: &str) -> bool {
        match self {
            Self::Pak(pak) => pak.entries.contains_key(name),
            Self::Archive(archive) => archive.contains(name),
        }
    }

    fn names(&self) -> Vec<&str> {
        match self {
            Self::Pak(pak) => pak.entries.keys().map(String::as_str).collect(),
            Self::Archive(archive) => archive.names().collect(),
        }
    }
}

/// A game directory: loose files first, then paks from the highest number down.
/// Or everything from one archive.
struct Layer {
    /// Where loose files lie.
    dir: Option<PathBuf>,
    packages: Vec<Package>,
}

impl Layer {
    fn open(path: &Path) -> Result<Self> {
        if path.is_file() {
            return Ok(Self {
                dir: None,
                packages: vec![Package::Archive(Archive::open(path)?)],
            });
        }
        // Installations differ in case: pak0.pak, PAK0.PAK.
        let mut numbered = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let number = name
                .strip_prefix("pak")
                .and_then(|n| n.strip_suffix(".pak"))
                .and_then(|n| n.parse::<u32>().ok());
            if let Some(number) = number {
                numbered.push((number, entry.path()));
            }
        }
        numbered.sort_by(|a, b| b.cmp(a));
        let packages = numbered
            .iter()
            .map(|(_, path)| Pak::open(path).map(Package::Pak))
            .collect::<Result<_>>()?;
        Ok(Self {
            dir: Some(path.into()),
            packages,
        })
    }

    fn read(&self, name: &str) -> Option<Result<Vec<u8>>> {
        if let Some(dir) = &self.dir {
            match fs::read(dir.join(name)) {
                Ok(data) => return Some(Ok(data)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Some(Err(e.into())),
            }
        }
        self.packages.iter().find_map(|package| package.read(name))
    }

    fn contains(&self, name: &str) -> bool {
        let is_loose = self.dir.as_ref().is_some_and(|d| d.join(name).is_file());
        is_loose || self.packages.iter().any(|p| p.contains(name))
    }
}

/// The game's virtual file system.
pub struct GameFiles {
    /// An expansion comes before the game that it needs.
    layers: Vec<Layer>,
}

impl GameFiles {
    /// Opens a game directory such as `id1`, or an archive.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let layer = Layer::open(path.as_ref())?;
        Ok(Self {
            layers: vec![layer],
        })
    }

    /// Adds the game that an expansion was made for. Its files are used where
    /// the expansion has none.
    pub fn based_on(mut self, base: Self) -> Self {
        self.layers.extend(base.layers);
        self
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let name = name.to_ascii_lowercase();
        let stays_inside = Path::new(&name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !stays_inside {
            return Err(Error::NotFound(name));
        }
        let mut layers = self.layers.iter();
        let found = layers.find_map(|layer| layer.read(&name));
        found.unwrap_or(Err(Error::NotFound(name)))
    }

    pub fn contains(&self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        self.layers.iter().any(|layer| layer.contains(&name))
    }

    /// Sorted names of all packed files.
    pub fn packed_names(&self) -> Vec<&str> {
        let packages = self.layers.iter().flat_map(|layer| &layer.packages);
        let mut names: Vec<_> = packages.flat_map(Package::names).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Sorted names of all files, packed or loose.
    pub fn names(&self) -> Result<Vec<String>> {
        let mut names: Vec<_> = self.packed_names().into_iter().map(String::from).collect();
        for dir in self.layers.iter().filter_map(|layer| layer.dir.as_ref()) {
            add_loose_names(dir, "", &mut names)?;
        }
        names.sort_unstable();
        names.dedup();
        Ok(names)
    }
}

fn add_loose_names(dir: &Path, prefix: &str, names: &mut Vec<String>) -> Result<()> {
    /// The game nests no deeper. Links could lead in circles.
    const MAX_DEPTH: usize = 4;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = format!("{prefix}{}", name.to_ascii_lowercase());
        if !path.is_dir() {
            names.push(name);
        } else if name.split('/').count() < MAX_DEPTH {
            add_loose_names(&path, &format!("{name}/"), names)?;
        }
    }
    Ok(())
}
