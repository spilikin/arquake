//! Plays every map for a while with a player who runs around and shoots.

mod support;

use std::path::Path;
use std::rc::Rc;

use pmove::{BUTTON_ATTACK, BUTTON_JUMP, UserCmd, Vec3};
use server::{Progs, Settings};
use support::{DEATHMATCH, Data, NORMAL, me, run};

const COMMANDS: u32 = 1500;

fn play(data: &Data, settings: &Settings) {
    let maps = data.maps();
    assert!(maps.len() > 30);
    play_maps(data, settings, &maps);
}

fn play_maps(data: &Data, settings: &Settings, maps: &[String]) {
    let mut failures = Vec::new();
    for map in maps {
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
            if let Err(e) = run(&mut server, &cmd) {
                failures.push(format!("{map}, command {i}: {e}"));
                break;
            }
            let origin = me(&server).origin;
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
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn expansion_maps() {
    if Data::expansion("mg3").is_none() {
        return;
    }
    // They are large, so several run at the same time.
    const THREADS: usize = 4;
    let maps = Data::own_maps("mg3");
    assert_eq!(maps.len(), 20);
    std::thread::scope(|scope| {
        for first in 0..THREADS {
            let maps: Vec<_> = maps.iter().skip(first).step_by(THREADS).cloned().collect();
            scope.spawn(move || {
                let data = Data::expansion("mg3").unwrap();
                play_maps(&data, &NORMAL, &maps);
            });
        }
    });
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
    play(&data, &DEATHMATCH);
}
