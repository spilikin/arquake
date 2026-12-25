//! The comparison from `differential.rs`, on real maps.
#![cfg(have_reference)]

mod support;

use std::path::Path;

use formats::{Bsp, GameFiles};
use pmove::*;
use pmove_reference as c;
use support::{CWorld, Rng, step_both};

const RUNS_PER_MAP: u32 = 30;
const COMMANDS_PER_RUN: u32 = 300;

fn compare(game: &str) {
    let dir = std::env::var_os("ARQUAKE_DATA").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
        Into::into,
    );
    let files = GameFiles::open(dir.join(game)).expect("set ARQUAKE_DATA to the Quake directory");
    let (mut maps, mut moved, mut grounded) = (0, 0, 0);

    for name in files.packed_names() {
        if !name.ends_with(".bsp") {
            continue;
        }
        let lit = files.read(&name.replace(".bsp", ".lit")).ok();
        let bsp = Bsp::parse(&files.read(name).unwrap(), lit.as_deref())
            .unwrap_or_else(|e| panic!("{name}: {e}"));

        let spawns: Vec<Vec3> = bsp
            .entities
            .iter()
            .filter(|e| {
                ["info_", "monster_"]
                    .iter()
                    .any(|p| e.class().starts_with(p))
            })
            .filter_map(|e| e.vector("origin").map(Vec3))
            .collect();
        // Item models have no spawns, and the C types hold 16-bit nodes.
        let fits_c = bsp.hulls(0).player.nodes.len().max(bsp.nodes.len()) < 32768;
        if spawns.is_empty() || !fits_c {
            continue;
        }
        maps += 1;

        let c_world = CWorld::new(bsp.hulls(0));
        let center = |i: usize| (Vec3(bsp.models[i].mins) + Vec3(bsp.models[i].maxs)) * 0.5;
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ name.len() as u64);
        for run in 0..RUNS_PER_MAP {
            let spawn = rng.pick(&spawns);
            let mut near: Vec<usize> = (1..bsp.models.len()).collect();
            near.sort_by(|&a, &b| {
                let distance = |i| (center(i) - spawn).length();
                distance(a).total_cmp(&distance(b))
            });
            near.truncate(8);
            let ents: Vec<PhysEnt> = near
                .iter()
                .map(|&i| PhysEnt {
                    // Doors and lifts stop at arbitrary positions.
                    origin: if rng.chance(20) {
                        rng.vec3(40.0)
                    } else {
                        Vec3::ZERO
                    },
                    shape: Shape::Bsp(bsp.hulls(i)),
                })
                .collect();
            let c_models: Vec<CWorld> = near.iter().map(|&i| CWorld::new(bsp.hulls(i))).collect();
            let c_ents: Vec<c::PhysEnt> = std::iter::once((Vec3::ZERO, &c_world))
                .chain(ents.iter().map(|e| e.origin).zip(&c_models))
                .map(|(origin, model)| c::PhysEnt {
                    origin: origin.0,
                    shape: model.shape(),
                })
                .collect();
            let scene = Scene {
                world: bsp.hulls(0),
                ents: &ents,
            };

            let vars = MoveVars::default();
            let mut state = PlayerState {
                origin: spawn,
                ..Default::default()
            };
            let mut cmd = UserCmd::default();
            let mut turn = 0.0;
            for tick in 0..COMMANDS_PER_RUN {
                if tick % 25 == 0 {
                    cmd.msec = rng.pick(&[7, 13, 13, 14, 33]);
                    cmd.forward_move = rng.pick(&[400, 400, 200, 0, -400]);
                    cmd.side_move = rng.pick(&[0, 0, 350, -350]);
                    cmd.up_move = rng.pick(&[0, 0, 200, -200]);
                    turn = rng.range(-5.0, 5.0);
                }
                cmd.buttons = if rng.chance(1) { BUTTON_JUMP } else { 0 };
                cmd.angles[1] += turn;
                state.angles = cmd.angles;
                let before = state.origin;
                let result = step_both(&mut state, &cmd, &vars, &scene, &c_ents, || {
                    format!("{game}/{name} run {run} command {tick}")
                });
                moved += (state.origin != before) as u32;
                grounded += result.ground.is_some() as u32;
            }
        }
    }
    println!("{game}: {maps} maps, moved {moved}, on ground {grounded}");
    assert!(maps >= 30);
    let commands = maps * RUNS_PER_MAP * COMMANDS_PER_RUN;
    assert!(moved > commands / 2 && grounded > commands / 4);
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn original_maps_match() {
    compare("id1");
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn rerelease_maps_match() {
    compare("rerelease/id1");
}
