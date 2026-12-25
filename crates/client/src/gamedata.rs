//! The copy of Quake that belongs to the app. It lies next to the settings, so
//! that the game does not depend on other folders and drives.

use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use formats::GameFiles;

use crate::options::GAME_FILE;
use crate::pack::is_needed;

const EDITIONS: [&str; 2] = ["id1", "rerelease/id1"];

pub type Failure = Box<dyn Error + Send + Sync>;

/// Copies the game that somebody has chosen to `place` and replaces the one
/// there. Returns false if there is no Quake in `chosen`.
pub fn import(chosen: &Path, place: &Path) -> Result<bool, Failure> {
    let Some(source) = find(chosen) else {
        return Ok(false);
    };
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent)?;
    }
    let new = place.with_extension("new");
    remove(&new)?;
    let copied = copy(&source, &new).and_then(|()| check(&new));
    if let Err(e) = copied {
        remove(&new)?;
        return Err(e);
    }
    let old = place.with_extension("old");
    remove(&old)?;
    if place.is_symlink() || place.exists() {
        fs::rename(place, &old)?;
    }
    fs::rename(&new, place)?;
    remove(&old)?;
    Ok(true)
}

/// Removes the copy. Earlier versions made a link to the original instead, of
/// which only the link goes. Returns false if there is nothing.
pub fn remove(place: &Path) -> io::Result<bool> {
    if place.is_symlink() {
        fs::remove_file(place)?;
    } else if place.is_dir() {
        fs::remove_dir_all(place)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// The game file or the folder with the editions. People may also pick `id1`
/// itself or the folder of the rerelease.
fn find(chosen: &Path) -> Option<PathBuf> {
    if chosen.is_file() {
        return Some(chosen.into());
    }
    let mut candidates = chosen.ancestors().take(3);
    let found = candidates.find(|dir| {
        let has_pak = |edition: &&str| dir.join(edition).join("pak0.pak").is_file();
        EDITIONS.iter().any(has_pak)
    });
    let Some(found) = found else {
        return Some(chosen.join(GAME_FILE)).filter(|file| file.is_file());
    };
    let is_rerelease = found.file_name().is_some_and(|name| name == "rerelease");
    let folder = if is_rerelease { found.parent()? } else { found };
    Some(folder.into())
}

fn copy(source: &Path, target: &Path) -> Result<(), Failure> {
    if source.is_file() {
        fs::create_dir_all(target)?;
        fs::copy(source, target.join(GAME_FILE))?;
        return Ok(());
    }
    for edition in EDITIONS {
        let dir = source.join(edition);
        if dir.is_dir() {
            copy_files(&dir, "", &target.join(edition))?;
        }
    }
    Ok(())
}

/// Copies what the game reads. Other files in the folder can be large.
fn copy_files(dir: &Path, prefix: &str, target: &Path) -> io::Result<()> {
    /// The game nests no deeper. Links could lead in circles.
    const MAX_DEPTH: usize = 4;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = format!("{prefix}{}", name.to_ascii_lowercase());
        let is_pak = name.starts_with("pak") && name.ends_with(".pak");
        if path.is_dir() {
            if name.split('/').count() < MAX_DEPTH {
                copy_files(&path, &format!("{name}/"), target)?;
            }
        } else if is_pak || is_needed(&name) {
            let target = target.join(&name);
            fs::create_dir_all(target.parent().unwrap_or(&target))?;
            fs::copy(&path, target)?;
        }
    }
    Ok(())
}

/// A damaged copy must not replace one that works.
fn check(dir: &Path) -> Result<(), Failure> {
    for name in [EDITIONS[0], EDITIONS[1], GAME_FILE] {
        let path = dir.join(name);
        if path.exists() {
            let files = GameFiles::open(&path).map_err(|e| format!("{name}: {e}"))?;
            if !files.contains("gfx.wad") {
                return Err(format!("{name} is not a complete Quake").into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY_PAK: &[u8] = b"PACK\x0c\0\0\0\0\0\0\0";

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("arquake-{}-{name}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, name: &str, data: &[u8]) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_the_game_from_any_of_its_folders() {
        let root = TempDir::new("folders");
        for edition in EDITIONS {
            root.write(&format!("game/{edition}/pak0.pak"), b"");
        }
        fs::create_dir_all(root.0.join("other")).unwrap();
        let game = Some(root.0.join("game"));
        for chosen in ["game", "game/id1", "game/rerelease", "game/rerelease/id1"] {
            assert_eq!(find(&root.0.join(chosen)), game, "{chosen}");
        }
        assert_eq!(find(&root.0.join("other")), None);
        root.write("other/quake.arq", b"");
        let file = root.0.join("other/quake.arq");
        assert_eq!(find(&root.0.join("other")), Some(file.clone()));
        assert_eq!(find(&file), Some(file));
    }

    #[test]
    fn games_are_copied_and_replaced() {
        let root = TempDir::new("import");
        root.write("game/id1/PAK0.PAK", EMPTY_PAK);
        root.write("game/id1/pak0.pak", EMPTY_PAK);
        root.write("game/id1/gfx.wad", b"pictures");
        root.write("game/id1/Music/track02.ogg", b"music");
        root.write("game/id1/s0.sav", b"other");
        let place = root.0.join("library/gamedata");
        let read = |name: &str| fs::read(place.join(name)).ok();

        assert!(import(&root.0.join("game"), &place).unwrap());
        assert_eq!(read("id1/pak0.pak").as_deref(), Some(EMPTY_PAK));
        assert_eq!(read("id1/music/track02.ogg").unwrap(), b"music");
        assert_eq!(read("id1/s0.sav"), None);

        // What does not work leaves the old copy alone.
        fs::create_dir_all(root.0.join("nothing")).unwrap();
        assert!(!import(&root.0.join("nothing"), &place).unwrap());
        root.write("broken.arq", b"nonsense, but long enough");
        assert!(import(&root.0.join("broken.arq"), &place).is_err());
        assert_eq!(read("id1/gfx.wad").unwrap(), b"pictures");

        let files = [("gfx.wad".to_string(), b"packed".to_vec())];
        root.write("My Quake.arq", &formats::write_archive(&files).unwrap());
        assert!(import(&root.0.join("My Quake.arq"), &place).unwrap());
        assert!(place.join(GAME_FILE).is_file() && !place.join("id1").exists());
        // The copy itself can be chosen, too.
        assert!(import(&place, &place).unwrap());
        assert!(place.join(GAME_FILE).is_file());
        assert_eq!(fs::read_dir(place.parent().unwrap()).unwrap().count(), 1);
        assert!(remove(&place).unwrap());
        assert!(!remove(&place).unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn links_go_without_the_original() {
        let root = TempDir::new("link");
        root.write("game/id1/pak0.pak", EMPTY_PAK);
        root.write("game/id1/gfx.wad", b"pictures");
        let place = root.0.join("gamedata");
        let game = root.0.join("game");
        std::os::unix::fs::symlink(&game, &place).unwrap();
        assert!(import(&place, &place).unwrap());
        assert!(!place.is_symlink() && place.join("id1/gfx.wad").is_file());
        assert!(remove(&place).unwrap());
        std::os::unix::fs::symlink(&game, &place).unwrap();
        assert!(remove(&place).unwrap());
        assert!(game.join("id1/gfx.wad").is_file());
    }
}
