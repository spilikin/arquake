//! Plays every map for a while with a player who runs around and shoots.

mod support;

use std::path::Path;
use std::rc::Rc;

use pmove::{BUTTON_ATTACK, BUTTON_JUMP, UserCmd, Vec3};
use server::{Progs, Settings};
use support::{Data, NORMAL};

const COMMANDS: u32 = 1500;

fn play(data: &Data, settings: &Settings) {
    let mut failures = Vec::new();
    let maps = data.maps();
    assert!(maps.len() > 30);
    for map in &maps {
        let mut server = match data.start(map, settings, None) {
            Ok(server) => server,
            Err(e) => {
                failures.push(format!("{map}: {e}"));
                continue;
            }
        };
        for i in 0..COMMANDS {
            let cmd = UserCmd {
                msec: 13,
                angles: Vec3::new(0.0, (i / 60 * 77 % 360) as f32, 0.0),
                forward_move: 400,
                buttons: (BUTTON_ATTACK * (i / 100 % 2) as u8) | (BUTTON_JUMP * (i / 30 % 2) as u8),
                impulse: if i % 200 == 0 {
                    (i / 200 % 8) as u8 + 1
                } else {
                    0
                },
                ..Default::default()
            };
            if let Err(e) = server.run_command(&cmd) {
                failures.push(format!("{map}, command {i}: {e}"));
                break;
            }
            let origin = server.player().origin;
            assert!(origin.0.iter().all(|v| v.is_finite()), "{map}: {origin:?}");
            if server.exit().is_some() {
                break;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn original_maps() {
    play(&Data::original(), &NORMAL);
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn rerelease_maps() {
    if let Some(data) = Data::open("rerelease/id1") {
        play(&data, &NORMAL);
    }
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA, and Quake/"]
fn quakeworld_program() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Quake/qw-qc/qwprogs.dat");
    let Ok(program) = std::fs::read(Path::new(path)) else {
        return;
    };
    let mut data = Data::original();
    data.progs = Rc::new(Progs::parse(&program).unwrap());
    let settings = Settings {
        deathmatch: true,
        ..NORMAL
    };
    play(&data, &settings);
}
