use std::path::{Path, PathBuf};

use formats::{GameFiles, Picture, Sound, Sprite};

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn loads_every_sound_sprite_and_picture() {
    let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
        PathBuf::from,
    );
    for (dir, is_required) in [("id1", true), ("rerelease/id1", false)] {
        let dir = data.join(dir);
        if !dir.is_dir() && !is_required {
            continue;
        }
        let files = GameFiles::open(dir).unwrap();
        let (mut sounds, mut loops, mut sprites, mut pictures) = (0, 0, 0, 0);
        for name in files.packed_names() {
            let data = files.read(name).unwrap();
            if name.ends_with(".wav") {
                let sound = Sound::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
                sounds += 1;
                loops += usize::from(sound.loop_start.is_some());
            } else if name.ends_with(".spr") {
                let sprite = Sprite::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(!sprite.frames.is_empty());
                sprites += 1;
            } else if name.starts_with("gfx/menu") && name.ends_with(".lmp") {
                Picture::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
                pictures += 1;
            }
        }
        assert!(sounds > 100 && loops > 5 && sprites > 1 && pictures > 6);
    }
}
