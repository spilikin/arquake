//! The copy of Quake that belongs to the app. It lies next to the settings, so
//! that the game does not depend on other folders and drives.

use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use formats::GameFiles;

use crate::campaign::{EXPANSIONS, Expansion};
use crate::options::GAME_FILE;
use crate::pack::is_needed;

const EDITIONS: [&str; 2] = ["id1", "rerelease/id1"];

pub type Failure = Box<dyn Error + Send + Sync>;

/// What somebody wants to choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// Together with the expansions that lie beside it.
    Quake,
    Expansion,
}

/// What has been copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Imported {
    Quake,
    Expansion(&'static Expansion),
}

/// How far the copying is, for others to watch.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    /// Zero until it begins.
    total: AtomicU64,
    is_waiting: AtomicBool,
}

impl Progress {
    /// From 0 to 1.
    pub fn share(&self) -> Option<f32> {
        let [done, total] = [&self.done, &self.total].map(|n| n.load(Ordering::Relaxed));
        (total > 0).then(|| done as f32 / total as f32)
    }

    pub fn text(&self) -> Option<String> {
        if self.is_waiting.load(Ordering::Relaxed) {
            return Some("Waiting for files from iCloud".into());
        }
        let share = self.share()?;
        Some(format!("Copying the game, {:.0}%", share * 100.0))
    }
}

/// Copies what somebody has chosen to `place` and replaces what is there.
/// Returns nothing if it is not in `chosen`.
pub fn import(
    wanted: Wanted,
    chosen: &Path,
    place: &Path,
    progress: &Progress,
) -> Result<Option<Imported>, Failure> {
    let imported = match wanted {
        Wanted::Quake => import_quake(chosen, place, progress)?.then_some(Imported::Quake),
        Wanted::Expansion => import_expansion(chosen, place, progress)?.map(Imported::Expansion),
    };
    progress.total.store(0, Ordering::Relaxed);
    Ok(imported)
}

/// Copies game files that somebody has opened, unless they are there already.
/// Takes along what lies beside them, and asks `may_replace` before another
/// Quake goes. Returns nothing if everything stays as it is.
pub fn open(
    files: &[PathBuf],
    place: &Path,
    progress: &Progress,
    may_replace: impl FnOnce() -> bool,
) -> Result<Option<Imported>, Failure> {
    let mut quake = None;
    let mut expansion = None;
    for file in files {
        fetch(file, progress)?;
        let content = GameFiles::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        if content.contains("gfx.wad") {
            quake = Some(file.clone());
        } else if Expansion::of(&content).is_some() {
            expansion = Some(file.clone());
        } else {
            return Err(format!("ARQuake does not know the game in {}.", file.display()).into());
        }
    }
    let has_quake = find(place).is_some();
    if !has_quake && quake.is_none() {
        let beside = expansion
            .as_ref()
            .map(|file| file.with_file_name(GAME_FILE));
        quake = beside.filter(|file| is_readable(file));
    }
    let Some(quake) = quake else {
        return match expansion {
            Some(_) if !has_quake => {
                Err("This is an expansion. Open the file with Quake first, then this one.".into())
            }
            Some(file) if is_there(&file, place) => Ok(None),
            Some(file) => import(Wanted::Expansion, &file, place, progress),
            None => Ok(None),
        };
    };
    let folder = quake.parent().unwrap_or(&quake);
    if is_there(&quake, place) {
        let mut result = None;
        for known in &EXPANSIONS {
            let file = folder.join(known.file());
            if is_readable(&file) && known.place_in(place).is_none() {
                result = import(Wanted::Expansion, &file, place, progress)?;
            }
        }
        return Ok(result);
    }
    if has_quake && !may_replace() {
        return Ok(None);
    }
    replace_quake(&quake, Some(folder), place, progress)?;
    progress.total.store(0, Ordering::Relaxed);
    Ok(Some(Imported::Quake))
}

/// Looks for a game file that was delivered together with the app: beside it,
/// or on a disk image that is still open after the app was copied from there.
#[cfg(target_os = "macos")]
pub fn find_delivered() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let app = program
        .ancestors()
        .find(|dir| dir.extension().is_some_and(|e| e == "app"));
    // Other drives are left alone. They can be slow, and macOS would ask for
    // permission to look at them.
    let images = fs::read_dir("/Volumes").into_iter().flatten().flatten();
    let images = images.map(|entry| entry.path()).filter(|path| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with("ARQuake")
    });
    let folders = app.and_then(Path::parent).map(PathBuf::from).into_iter();
    let mut files = folders.chain(images).map(|dir| dir.join(GAME_FILE));
    files.find(|file| is_readable(file))
}

/// macOS may refuse access to files that nobody has chosen.
fn is_readable(file: &Path) -> bool {
    file.is_file() && File::open(file).is_ok()
}

/// Whether the app has a copy of this very file.
fn is_there(file: &Path, place: &Path) -> bool {
    let files = EXPANSIONS.iter().map(Expansion::file);
    let mut names = files.chain([GAME_FILE.to_string()]);
    names.any(|name| is_same(file, &place.join(name)).unwrap_or(false))
}

fn is_same(a: &Path, b: &Path) -> io::Result<bool> {
    let [mut a, mut b] = [File::open(a)?, File::open(b)?];
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let mut buffers = [vec![0; 1 << 20], vec![0; 1 << 20]];
    loop {
        let len = a.read(&mut buffers[0])?;
        if len == 0 {
            return Ok(true);
        }
        b.read_exact(&mut buffers[1][..len])?;
        if buffers[0][..len] != buffers[1][..len] {
            return Ok(false);
        }
    }
}

fn import_quake(chosen: &Path, place: &Path, progress: &Progress) -> Result<bool, Failure> {
    let Some(source) = find(chosen) else {
        return Ok(false);
    };
    let folder = match source.is_file() {
        true => Some(chosen).filter(|chosen| chosen.is_dir()),
        false => Some(source.as_path()),
    };
    replace_quake(&source, folder, place, progress)?;
    Ok(true)
}

/// Copies the game in `source` and the expansions in `folder`.
fn replace_quake(
    source: &Path,
    folder: Option<&Path>,
    place: &Path,
    progress: &Progress,
) -> Result<(), Failure> {
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent)?;
    }
    let new = place.with_extension("new");
    remove(&new)?;
    let copied = copy_quake(source, folder, &new, progress).and_then(|()| check(&new));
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
    // A link leads to the files of somebody else.
    if !old.is_symlink() {
        keep_expansions(&old, place)?;
    }
    remove(&old)?;
    Ok(())
}

/// Moves the expansions that the new copy does not bring along.
fn keep_expansions(old: &Path, new: &Path) -> io::Result<()> {
    for expansion in &EXPANSIONS {
        if expansion.place_in(new).is_some() {
            continue;
        }
        if let Some(path) = expansion.place_in(old)
            && let Ok(name) = path.strip_prefix(old)
        {
            let target = new.join(name);
            fs::create_dir_all(target.parent().unwrap_or(new))?;
            fs::rename(&path, target)?;
        }
    }
    Ok(())
}

fn import_expansion(
    chosen: &Path,
    place: &Path,
    progress: &Progress,
) -> Result<Option<&'static Expansion>, Failure> {
    let Some((expansion, source)) = find_expansion(chosen, progress)? else {
        return Ok(None);
    };
    if place.is_symlink() {
        import_quake(place, place, progress)?;
    }
    if find(place).is_none() {
        return Err("this app has no Quake of its own, it runs from another folder".into());
    }
    let new = place.join(format!("{}.new", expansion.id));
    let target = match source.is_file() {
        true => place.join(expansion.file()),
        false => place.join("rerelease").join(expansion.id),
    };
    remove(&new)?;
    let mut jobs = Vec::new();
    if source.is_file() {
        jobs.push(Job::new(source, new.clone())?);
    } else {
        list_files(&source, "", &new, &mut jobs)?;
    }
    let copied = copy(&jobs, progress).and_then(|()| check_expansion(expansion, &new));
    if let Err(e) = copied {
        remove(&new)?;
        return Err(e);
    }
    remove_expansion(place, expansion)?;
    fs::create_dir_all(target.parent().unwrap_or(place))?;
    fs::rename(&new, target)?;
    Ok(Some(expansion))
}

/// Removes the copy. Earlier versions made a link to the original instead, of
/// which only the link goes. Returns false if there is nothing.
pub fn remove(place: &Path) -> io::Result<bool> {
    if place.is_symlink() || place.is_file() {
        fs::remove_file(place)?;
    } else if place.is_dir() {
        fs::remove_dir_all(place)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// Returns false if the copy of the app has no such expansion.
pub fn remove_expansion(place: &Path, expansion: &Expansion) -> io::Result<bool> {
    if place.is_symlink() {
        return Ok(false);
    }
    let mut is_removed = false;
    while let Some(path) = expansion.place_in(place) {
        is_removed |= remove(&path)?;
    }
    Ok(is_removed)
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

/// A file with an expansion, its folder, or the one with everything.
fn find_expansion(
    chosen: &Path,
    progress: &Progress,
) -> Result<Option<(&'static Expansion, PathBuf)>, Failure> {
    if chosen.is_file() {
        fetch(chosen, progress)?;
        let files = GameFiles::open(chosen)?;
        if files.contains("gfx.wad") {
            return Err("This file is a whole Quake, not an expansion.".into());
        }
        return Ok(Expansion::of(&files).map(|expansion| (expansion, chosen.into())));
    }
    let name = chosen.file_name();
    let itself = EXPANSIONS.iter().find(|e| {
        name.is_some_and(|name| name.eq_ignore_ascii_case(e.id))
            && chosen.join("pak0.pak").is_file()
    });
    if let Some(expansion) = itself {
        return Ok(Some((expansion, chosen.into())));
    }
    let mut known = EXPANSIONS.iter();
    Ok(known.find_map(|e| Some((e, e.place_in(chosen)?))))
}

/// A file to copy.
struct Job {
    source: PathBuf,
    target: PathBuf,
    size: u64,
}

impl Job {
    fn new(source: PathBuf, target: PathBuf) -> io::Result<Self> {
        let size = fs::metadata(&source)?.len();
        Ok(Self {
            source,
            target,
            size,
        })
    }
}

fn copy_quake(
    source: &Path,
    folder: Option<&Path>,
    target: &Path,
    progress: &Progress,
) -> Result<(), Failure> {
    let mut jobs = Vec::new();
    if source.is_file() {
        jobs.push(Job::new(source.into(), target.join(GAME_FILE))?);
    } else {
        for edition in EDITIONS {
            let dir = source.join(edition);
            if dir.is_dir() {
                list_files(&dir, "", &target.join(edition), &mut jobs)?;
            }
        }
    }
    for expansion in &EXPANSIONS {
        match folder.and_then(|folder| expansion.place_in(folder)) {
            Some(file) if file.is_file() => {
                if !is_readable(&file) {
                    continue;
                }
                jobs.push(Job::new(file, target.join(expansion.file()))?);
            }
            Some(dir) => {
                let target = target.join("rerelease").join(expansion.id);
                list_files(&dir, "", &target, &mut jobs)?;
            }
            None => {}
        }
    }
    copy(&jobs, progress)
}

/// Finds what the game reads. Other files in the folder can be large.
fn list_files(dir: &Path, prefix: &str, target: &Path, jobs: &mut Vec<Job>) -> io::Result<()> {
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
                list_files(&path, &format!("{name}/"), target, jobs)?;
            }
        } else if is_pak || is_needed(&name) {
            jobs.push(Job::new(path, target.join(&name))?);
        }
    }
    Ok(())
}

fn copy(jobs: &[Job], progress: &Progress) -> Result<(), Failure> {
    let total: u64 = jobs.iter().map(|job| job.size).sum();
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(total.max(1), Ordering::Relaxed);
    for Job {
        source,
        target,
        size,
    } in jobs
    {
        fs::create_dir_all(target.parent().unwrap_or(target))?;
        fetch(source, progress)?;
        let before = progress.done.load(Ordering::Relaxed);
        copy_file(source, target, progress).map_err(|e| format!("{}: {e}", source.display()))?;
        progress.done.store(before + size, Ordering::Relaxed);
    }
    Ok(())
}

fn copy_file(source: &Path, target: &Path, progress: &Progress) -> io::Result<()> {
    if is_on_same_drive(source, target) {
        // The system can share the data of both files, which takes no time.
        fs::copy(source, target)?;
        return Ok(());
    }
    let (mut from, mut to) = (File::open(source)?, File::create(target)?);
    let mut buffer = vec![0; 1 << 20];
    loop {
        let len = from.read(&mut buffer)?;
        if len == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..len])?;
        progress.done.fetch_add(len as u64, Ordering::Relaxed);
    }
}

#[cfg(unix)]
fn is_on_same_drive(source: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let drive = |path: &Path| fs::metadata(path).map(|data| data.dev()).ok();
    target.parent().and_then(drive) == drive(source)
}

#[cfg(not(unix))]
fn is_on_same_drive(_: &Path, _: &Path) -> bool {
    false
}

/// Files in iCloud Drive may exist only there. Reading them fails or hangs, so
/// they are ordered first.
#[cfg(target_os = "macos")]
fn fetch(path: &Path, progress: &Progress) -> Result<(), Failure> {
    use std::os::macos::fs::MetadataExt;
    use std::time::{Duration, Instant};
    const ONLY_ELSEWHERE: u32 = 0x4000_0000;
    const PATIENCE: Duration = Duration::from_secs(1800);
    let is_missing = || fs::metadata(path).is_ok_and(|d| d.st_flags() & ONLY_ELSEWHERE != 0);
    if !is_missing() {
        return Ok(());
    }
    let name = path.file_name().unwrap_or_default().display().to_string();
    crate::macos::download(path)
        .map_err(|e| format!("{name} is only in iCloud and cannot be downloaded: {e}"))?;
    progress.is_waiting.store(true, Ordering::Relaxed);
    let start = Instant::now();
    while is_missing() && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(200));
    }
    progress.is_waiting.store(false, Ordering::Relaxed);
    if is_missing() {
        return Err(format!(
            "{name} is still only in iCloud. Download it in the Finder, then try again."
        )
        .into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn fetch(_: &Path, _: &Progress) -> Result<(), Failure> {
    Ok(())
}

/// A damaged copy must not replace one that works.
fn check(dir: &Path) -> Result<(), Failure> {
    for name in [EDITIONS[0], EDITIONS[1], GAME_FILE] {
        let path = dir.join(name);
        if path.exists() {
            let files = GameFiles::open(&path).map_err(|e| format!("{name}: {e}"))?;
            if let Some(expansion) = Expansion::of(&files) {
                let title = expansion.title;
                return Err(format!(
                    "This is the expansion {title}. Choose Quake first, then add it."
                )
                .into());
            }
            if !files.contains("gfx.wad") {
                return Err(format!("{name} is not a complete Quake").into());
            }
        }
    }
    for expansion in &EXPANSIONS {
        if let Some(path) = expansion.place_in(dir) {
            check_expansion(expansion, &path)?;
        }
    }
    Ok(())
}

fn check_expansion(expansion: &Expansion, path: &Path) -> Result<(), Failure> {
    let files = GameFiles::open(path).map_err(|e| format!("{}: {e}", expansion.title))?;
    if Expansion::of(&files) != Some(expansion) {
        return Err(format!("{} is not complete", expansion.title).into());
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

    fn import_from(chosen: &Path, place: &Path) -> Result<bool, Failure> {
        let imported = import(Wanted::Quake, chosen, place, &Progress::default())?;
        assert!(imported.is_none_or(|imported| imported == Imported::Quake));
        Ok(imported.is_some())
    }

    fn add_from(chosen: &Path, place: &Path) -> Result<bool, Failure> {
        let imported = import(Wanted::Expansion, chosen, place, &Progress::default())?;
        assert!(imported.is_none_or(|i| i == Imported::Expansion(&EXPANSIONS[0])));
        Ok(imported.is_some())
    }

    /// A pak file with one entry.
    fn pak(name: &str) -> Vec<u8> {
        let mut file = b"PACK\x0c\0\0\0\x40\0\0\0".to_vec();
        file.extend(name.bytes());
        file.resize(12 + 56, 0);
        file.extend([12, 0, 0, 0, 0, 0, 0, 0]);
        file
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

        assert!(import_from(&root.0.join("game"), &place).unwrap());
        assert_eq!(read("id1/pak0.pak").as_deref(), Some(EMPTY_PAK));
        assert_eq!(read("id1/music/track02.ogg").unwrap(), b"music");
        assert_eq!(read("id1/s0.sav"), None);

        // What does not work leaves the old copy alone.
        fs::create_dir_all(root.0.join("nothing")).unwrap();
        assert!(!import_from(&root.0.join("nothing"), &place).unwrap());
        root.write("broken.arq", b"nonsense, but long enough");
        assert!(import_from(&root.0.join("broken.arq"), &place).is_err());
        assert_eq!(read("id1/gfx.wad").unwrap(), b"pictures");

        let files = [("gfx.wad".to_string(), b"packed".to_vec())];
        root.write("My Quake.arq", &formats::write_archive(&files).unwrap());
        assert!(import_from(&root.0.join("My Quake.arq"), &place).unwrap());
        assert!(place.join(GAME_FILE).is_file() && !place.join("id1").exists());
        // The copy itself can be chosen, too.
        assert!(import_from(&place, &place).unwrap());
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
        assert!(import_from(&place, &place).unwrap());
        assert!(!place.is_symlink() && place.join("id1/gfx.wad").is_file());
        assert!(remove(&place).unwrap());
        std::os::unix::fs::symlink(&game, &place).unwrap();
        assert!(remove(&place).unwrap());
        assert!(game.join("id1/gfx.wad").is_file());
    }

    #[test]
    fn expansions_come_along_or_are_added_later() {
        let root = TempDir::new("expansion");
        let map = "maps/map2b.bsp";
        root.write("full/rerelease/id1/pak0.pak", &pak("gfx.wad"));
        root.write("full/rerelease/mg3/pak0.pak", &pak(map));
        root.write("full/rerelease/mg3/music/track02.ogg", b"music");
        root.write("plain/rerelease/id1/pak0.pak", &pak("gfx.wad"));
        let packed =
            |name: &str| formats::write_archive(&[(name.to_string(), b"packed".to_vec())]).unwrap();
        root.write("files/other name.arq", &packed(map));
        root.write("files/quake.arq", &packed("gfx.wad"));
        let place = root.0.join("library/gamedata");
        let installed = || EXPANSIONS[0].place_in(&place);
        let dir = |name: &str| root.0.join(name);

        assert!(add_from(&dir("full"), &place).is_err());
        assert!(import_from(&dir("full"), &place).unwrap());
        assert!(place.join("rerelease/mg3/music/track02.ogg").is_file());
        // Another Quake leaves the expansion alone.
        assert!(import_from(&dir("plain"), &place).unwrap());
        assert_eq!(installed(), Some(place.join("rerelease/mg3")));
        assert!(remove_expansion(&place, &EXPANSIONS[0]).unwrap());
        assert!(!remove_expansion(&place, &EXPANSIONS[0]).unwrap());

        for name in ["full", "full/rerelease", "full/rerelease/mg3"] {
            assert!(add_from(&dir(name), &place).unwrap(), "{name}");
            assert_eq!(installed(), Some(place.join("rerelease/mg3")));
        }
        assert!(!add_from(&dir("plain"), &place).unwrap());
        assert!(add_from(&dir("files/other name.arq"), &place).unwrap());
        assert_eq!(installed(), Some(place.join("quake-mg3.arq")));
        assert!(add_from(&dir("files/quake.arq"), &place).is_err());
        assert!(import_from(&dir("files/other name.arq"), &place).is_err());

        // An unfinished copy does not count.
        root.write("bad/rerelease/mg3/pak0.pak", EMPTY_PAK);
        assert!(add_from(&dir("bad"), &place).is_err());
        assert!(place.join("quake-mg3.arq").is_file());
        assert!(!place.join("mg3.new").exists());
        assert!(import_from(&dir("files"), &place).unwrap());
        assert!(place.join(GAME_FILE).is_file() && place.join("quake-mg3.arq").is_file());
    }

    #[test]
    fn opened_files_bring_along_their_neighbors() {
        let root = TempDir::new("opened");
        let packed = |name: &str, content: &[u8]| {
            formats::write_archive(&[(name.to_string(), content.to_vec())]).unwrap()
        };
        let (quake, expansion) = ("dir/quake.arq", "dir/quake-mg3.arq");
        root.write(quake, &packed("gfx.wad", b"one"));
        root.write("alone/quake-mg3.arq", &packed("maps/map2b.bsp", b"map"));
        root.write("alone/other.arq", &packed("gfx.wad", b"two"));
        root.write("alone/unknown.arq", &packed("notes.txt", b"text"));
        let place = root.0.join("gamedata");
        let open = |name: &str, may_replace: bool| {
            let files = [root.0.join(name)];
            super::open(&files, &place, &Progress::default(), || may_replace)
        };
        let added = Some(Imported::Expansion(&EXPANSIONS[0]));

        assert!(open("alone/quake-mg3.arq", true).is_err());
        assert!(open("alone/unknown.arq", true).is_err());
        assert!(!place.exists());
        assert_eq!(open(quake, false).unwrap(), Some(Imported::Quake));
        assert_eq!(open(quake, false).unwrap(), None);
        root.write(expansion, &packed("maps/map2b.bsp", b"map"));
        assert_eq!(open(quake, false).unwrap(), added);
        assert_eq!(open(expansion, false).unwrap(), None);
        remove_expansion(&place, &EXPANSIONS[0]).unwrap();
        assert_eq!(open("alone/quake-mg3.arq", false).unwrap(), added);

        // Another Quake goes only if that is wanted.
        assert_eq!(open("alone/other.arq", false).unwrap(), None);
        assert!(is_there(&root.0.join(quake), &place));
        assert_eq!(
            open("alone/other.arq", true).unwrap(),
            Some(Imported::Quake)
        );
        assert!(!is_there(&root.0.join(quake), &place));

        remove(&place).unwrap();
        assert_eq!(open(expansion, false).unwrap(), Some(Imported::Quake));
        assert!(place.join("quake-mg3.arq").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn links_do_not_lead_to_changes_elsewhere() {
        let root = TempDir::new("expansion-link");
        root.write("game/rerelease/id1/pak0.pak", &pak("gfx.wad"));
        root.write("game/rerelease/mg3/pak0.pak", &pak("maps/map2b.bsp"));
        let place = root.0.join("gamedata");
        std::os::unix::fs::symlink(root.0.join("game"), &place).unwrap();
        assert!(!remove_expansion(&place, &EXPANSIONS[0]).unwrap());
        assert!(add_from(&root.0.join("game/rerelease/mg3"), &place).unwrap());
        assert!(!place.is_symlink());
        assert!(remove_expansion(&place, &EXPANSIONS[0]).unwrap());
        assert!(root.0.join("game/rerelease/mg3/pak0.pak").is_file());
    }
}
