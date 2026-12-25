use std::fs;
use std::path::PathBuf;

use formats::{Error, GameFiles, Palette, write_archive};

fn pak(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut data = b"PACK\0\0\0\0\0\0\0\0".to_vec();
    let mut directory = Vec::new();
    for (name, contents) in files {
        let mut entry = [0; 64];
        entry[..name.len()].copy_from_slice(name.as_bytes());
        entry[56..60].copy_from_slice(&(data.len() as u32).to_le_bytes());
        entry[60..].copy_from_slice(&(contents.len() as u32).to_le_bytes());
        directory.extend(entry);
        data.extend(*contents);
    }
    let offset = data.len() as u32;
    data[4..8].copy_from_slice(&offset.to_le_bytes());
    data[8..12].copy_from_slice(&(directory.len() as u32).to_le_bytes());
    data.extend(directory);
    data
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("arquake-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn higher_paks_and_loose_files_take_precedence() {
    let dir = TempDir::new("precedence");
    let old = pak(&[("a.txt", b"old"), ("B.txt", b"b"), ("c.txt", b"old")]);
    let new = pak(&[("a.txt", b"new"), ("c.txt", b"new")]);
    fs::write(dir.0.join("PAK0.PAK"), old).unwrap();
    fs::write(dir.0.join("pak1.pak"), new).unwrap();
    fs::write(dir.0.join("c.txt"), b"loose").unwrap();

    let files = GameFiles::open(&dir.0).unwrap();
    assert_eq!(files.read("a.txt").unwrap(), b"new");
    assert_eq!(files.read("b.TXT").unwrap(), b"b");
    assert_eq!(files.read("c.txt").unwrap(), b"loose");
    assert_eq!(files.packed_names(), ["a.txt", "b.txt", "c.txt"]);
    assert!(matches!(files.read("d.txt"), Err(Error::NotFound(_))));

    fs::create_dir(dir.0.join("Music")).unwrap();
    fs::write(dir.0.join("Music/Track02.ogg"), b"music").unwrap();
    let names = files.names().unwrap();
    let expected = ["a.txt", "b.txt", "c.txt", "music/track02.ogg"];
    let others = ["pak0.pak", "pak1.pak"];
    assert_eq!(names, [&expected[..], &others].concat());
}

#[test]
fn an_archive_replaces_the_directory() {
    let dir = TempDir::new("archive");
    let path = dir.0.join("game");
    let files = [("a.txt".to_string(), b"hello".to_vec())];
    fs::write(&path, write_archive(&files).unwrap()).unwrap();
    let files = GameFiles::open(&path).unwrap();
    assert_eq!(files.read("A.txt").unwrap(), b"hello");
    assert!(files.contains("a.TXT") && !files.contains("b.txt"));
    assert_eq!(files.names().unwrap(), ["a.txt"]);
    assert!(matches!(files.read("b.txt"), Err(Error::NotFound(_))));
}

#[test]
fn names_cannot_leave_the_game_directory() {
    let dir = TempDir::new("escape");
    let game = dir.0.join("id1");
    fs::create_dir_all(&game).unwrap();
    fs::write(dir.0.join("secret"), b"x").unwrap();
    let files = GameFiles::open(&game).unwrap();
    assert!(matches!(files.read("../secret"), Err(Error::NotFound(_))));
    let absolute = dir.0.join("secret");
    assert!(files.read(absolute.to_str().unwrap()).is_err());
}

#[test]
fn damaged_paks_are_rejected() {
    let good = pak(&[("a.txt", b"hello")]);
    let mut outside = good.clone();
    let entry_size = outside.len() - 4;
    outside[entry_size..].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut bad_directory = good.clone();
    bad_directory[4..8].copy_from_slice(&u32::MAX.to_le_bytes());

    for (i, data) in [&good[..20], &outside, &bad_directory, b"RIFF", b""]
        .into_iter()
        .enumerate()
    {
        let dir = TempDir::new(&format!("damaged{i}"));
        fs::write(dir.0.join("pak0.pak"), data).unwrap();
        assert!(GameFiles::open(&dir.0).is_err(), "case {i}");
    }
}

#[test]
fn palette_needs_256_colors() {
    let data: Vec<u8> = (0..768).map(|i| (i / 3) as u8).collect();
    assert_eq!(Palette::parse(&data).unwrap().rgb(200), [200; 3]);
    assert!(Palette::parse(&data[..767]).is_err());
}
