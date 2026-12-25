use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

/// The game's virtual file system: loose files first, then paks from the
/// highest number down.
pub struct GameFiles {
    dir: PathBuf,
    paks: Vec<Pak>,
}

impl GameFiles {
    /// Opens a game directory such as `id1`.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        // Installations differ in case: pak0.pak, PAK0.PAK.
        let mut numbered = Vec::new();
        for entry in fs::read_dir(&dir)? {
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
        let paks = numbered
            .iter()
            .map(|(_, path)| Pak::open(path))
            .collect::<Result<_>>()?;
        Ok(Self { dir, paks })
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let name = name.to_ascii_lowercase();
        let stays_inside = Path::new(&name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !stays_inside {
            return Err(Error::NotFound(name));
        }
        match fs::read(self.dir.join(&name)) {
            Ok(data) => return Ok(data),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        self.paks
            .iter()
            .find_map(|pak| pak.read(&name))
            .unwrap_or(Err(Error::NotFound(name)))
    }

    pub fn contains(&self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        self.dir.join(&name).is_file() || self.paks.iter().any(|p| p.entries.contains_key(&name))
    }

    /// Sorted names of all packed files.
    pub fn packed_names(&self) -> Vec<&str> {
        let mut names: Vec<_> = self
            .paks
            .iter()
            .flat_map(|pak| pak.entries.keys().map(String::as_str))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }
}
