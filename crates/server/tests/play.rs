//! Does what a player does and checks that the game reacts.

mod support;

use std::rc::Rc;

use formats::entities::Entity;
use pmove::{
    BUTTON_ATTACK, BUTTON_JUMP, Contents, MoveVars, PlayerState, Scene, UserCmd, Vec3, player_move,
};
use server::{EntityState, Event, Exit, Server, Settings};
use support::{Data, NORMAL, fly_to, look_at, mover, wait};

/// The first map entity of a kind that takes part at normal skill.
fn entity(server: &Server, wanted: impl Fn(&Entity) -> bool) -> Entity {
    const NOT_NORMAL: i32 = 512;
    let absent = |e: &Entity| e.number("spawnflags").unwrap_or(0.0) as i32 & NOT_NORMAL != 0;
    let mut entities = server.map().entities.iter();
    entities.find(|e| wanted(e) && !absent(e)).unwrap().clone()
}

fn origin(entity: &Entity) -> Vec3 {
    Vec3(entity.vector("origin").unwrap())
}

fn model(entity: &Entity) -> usize {
    entity.get("model").unwrap()[1..].parse().unwrap()
}

fn bounds(server: &Server, model: usize) -> (Vec3, Vec3) {
    let model = &server.map().models[model];
    (Vec3(model.mins), Vec3(model.maxs))
}

fn prints(server: &mut Server) -> String {
    let events = server.take_events().into_iter();
    events
        .filter_map(|e| match e {
            Event::Print(text) => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn doors_open_and_close() {
    // Without monsters, which could hold the door open.
    let settings = Settings {
        deathmatch: true,
        ..NORMAL
    };
    let mut server = Data::original().start("e1m1", &settings, None).unwrap();
    let door = entity(&server, |e| {
        e.class() == "func_door"
            && ["targetname", "spawnflags", "wait"]
                .iter()
                .all(|key| e.get(key).is_none())
    });
    let door = model(&door);
    let closed = mover(&server, door);
    let (mins, maxs) = bounds(&server, door);
    let mut beside = (mins + maxs) * 0.5;
    let thin = if maxs[0] - mins[0] < maxs[1] - mins[1] {
        0
    } else {
        1
    };
    beside[thin] = maxs[thin] + 40.0;
    beside[2] = mins[2] + 30.0;
    fly_to(&mut server, beside);
    wait(&mut server, 100);
    let open = mover(&server, door);
    assert!((open - closed).length() > 30.0, "{closed:?} {open:?}");
    fly_to(&mut server, beside + Vec3::new(0.0, 0.0, 2000.0));
    server.toggle_flying();
    wait(&mut server, 600);
    let end = mover(&server, door);
    assert!((end - closed).length() < 0.01, "{end:?}");
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn lifts_carry_the_player() {
    let mut server = Data::original().start("e1m5", &NORMAL, None).unwrap();
    let lift = entity(&server, |e| {
        e.class() == "func_plat" && e.get("targetname").is_none()
    });
    let lift = model(&lift);
    let low = mover(&server, lift);
    let (mins, maxs) = bounds(&server, lift);
    let mut on_top = (mins + maxs) * 0.5 + low;
    on_top[2] = maxs[2] + low[2] + 25.0;
    fly_to(&mut server, on_top);
    let start = server.player().origin[2];
    let mut highest = low[2];
    for _ in 0..400 {
        wait(&mut server, 1);
        let lift = mover(&server, lift)[2];
        highest = highest.max(lift);
        let above = server.player().origin[2] - (maxs[2] + lift);
        assert!((20.0..30.0).contains(&above), "player is {above} above");
    }
    assert!(highest - low[2] > 50.0);
    assert!(server.player().origin[2] > start);
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn shooting_kills_and_uses_ammo() {
    let data = Data::original();
    let map = Rc::clone(data.start("e1m1", &NORMAL, None).unwrap().map());
    let soldiers = map.entities.iter().filter(|e| {
        e.class() == "monster_army" && e.number("spawnflags").unwrap_or(0.0) as i32 & 512 == 0
    });
    let (mut killed, mut hurt) = (0, 0);
    // Some of them wait behind closed doors.
    for soldier in soldiers {
        let mut server = data.start("e1m1", &NORMAL, None).unwrap();
        let target = origin(soldier);
        let sides = [(80.0, 0.0), (-80.0, 0.0), (0.0, 80.0), (0.0, -80.0)];
        let beside = sides
            .map(|(x, y)| target + Vec3::new(x, y, 10.0))
            .into_iter()
            .find(|&p| map.hulls(0).player.trace(target, p).fraction == 1.0);
        let Some(beside) = beside else { continue };
        fly_to(&mut server, beside);
        let ammo = server.player().ammo;
        let mut lowest = ammo;
        for _ in 0..300 {
            let from = server.player().origin + Vec3::new(0.0, 0.0, 16.0);
            let distance = |e: &EntityState| (e.origin - from).length();
            let near = server
                .entities()
                .filter(|e| e.steps)
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                .unwrap();
            let cmd = UserCmd {
                msec: 13,
                angles: look_at(from, near.origin),
                buttons: BUTTON_ATTACK,
                ..Default::default()
            };
            server.run_command(&cmd).unwrap();
            // Dead soldiers leave ammo behind, so the count can rise again.
            lowest = lowest.min(server.player().ammo);
        }
        assert!(lowest < ammo);
        killed += (server.totals().monsters[0] > 0) as u32;
        hurt += (server.player().health < 100) as u32;
    }
    assert!(killed >= 5 && hurt >= 2, "killed {killed}, hurt {hurt}");
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn items_are_picked_up() {
    for (game, message) in [("id1", "You got the"), ("rerelease/id1", "You got the")] {
        let Some(data) = Data::open(game) else {
            continue;
        };
        let mut server = data.start("e1m1", &NORMAL, None).unwrap();
        let item = entity(&server, |e| e.class() == "weapon_supershotgun");
        prints(&mut server);
        let before = server.entities().count();
        fly_to(&mut server, origin(&item) + Vec3::new(0.0, 0.0, 30.0));
        wait(&mut server, 50);
        let text = prints(&mut server);
        assert!(text.contains(message), "{text}");
        assert!(server.entities().count() < before);
    }
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn the_exit_leads_to_the_next_map_with_the_inventory() {
    let data = Data::original();
    let mut server = data.start("e1m1", &NORMAL, None).unwrap();
    let shotgun = entity(&server, |e| e.class() == "weapon_supershotgun");
    fly_to(&mut server, origin(&shotgun) + Vec3::new(0.0, 0.0, 30.0));
    wait(&mut server, 50);
    let ammo = server.player().ammo;
    assert!(ammo > 25);

    let exit = entity(&server, |e| e.class() == "trigger_changelevel");
    let (mins, maxs) = bounds(&server, model(&exit));
    server.take_events();
    fly_to(&mut server, (mins + maxs) * 0.5);
    wait(&mut server, 50);
    let events = server.take_events();
    assert!(events.contains(&Event::Intermission(None)), "{events:?}");
    assert_eq!(server.exit(), None);

    // The results stay for a while, until the player presses a button.
    wait(&mut server, 500);
    let cmd = UserCmd {
        msec: 13,
        buttons: BUTTON_ATTACK,
        ..Default::default()
    };
    server.run_command(&cmd).unwrap();
    assert_eq!(server.exit(), Some(&Exit::Map("e1m2".into())));
    let carried = server.carry_over().unwrap();
    let next = data.start("e1m2", &NORMAL, Some(&carried)).unwrap();
    assert_eq!(next.player().ammo, ammo);
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn lava_kills_and_a_button_restarts() {
    let mut server = Data::original().start("e1m7", &NORMAL, None).unwrap();
    let lava = find_liquid(&server, Contents::LAVA, 4.0);
    fly_to(&mut server, lava);
    wait(&mut server, 600);
    assert!(server.player().health <= 0);
    assert_eq!(server.exit(), None);
    let cmd = UserCmd {
        msec: 13,
        buttons: BUTTON_ATTACK,
        ..Default::default()
    };
    for _ in 0..10 {
        server.run_command(&cmd).unwrap();
        wait(&mut server, 1);
    }
    assert_eq!(server.exit(), Some(&Exit::Restart));
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn halls_of_the_first_map_set_the_skill() {
    let mut server = Data::original().start("start", &NORMAL, None).unwrap();
    assert_eq!(server.skill(), 1);
    let hall = entity(&server, |e| {
        e.class() == "trigger_setskill" && e.get("message") == Some("2")
    });
    let (mins, maxs) = bounds(&server, model(&hall));
    // Walking in matters, because a teleporter is right behind.
    let mut before = (mins + maxs) * 0.5;
    before[1] = mins[1] - 100.0;
    fly_to(&mut server, before);
    let north = UserCmd {
        msec: 13,
        angles: Vec3::new(0.0, 90.0, 0.0),
        forward_move: 400,
        ..Default::default()
    };
    for _ in 0..60 {
        server.run_command(&north).unwrap();
    }
    assert_eq!(server.skill(), 2);
}

/// A place with some depth and room around it.
fn find_liquid(server: &Server, wanted: Contents, depth: f32) -> Vec3 {
    let hulls = server.map().hulls(0);
    let world = &server.map().models[0];
    let step = 8;
    let steps = |i: usize| {
        let (low, high) = (world.mins[i] as i32, world.maxs[i] as i32);
        (low..high).step_by(step)
    };
    for x in steps(0) {
        for y in steps(1) {
            for z in steps(2) {
                let p = Vec3::new(x as f32, y as f32, z as f32);
                let fits = |dx: f32, dy: f32, dz: f32| {
                    let p = p + Vec3::new(dx, dy, dz);
                    hulls.point.contents(p) == wanted && hulls.player.contents(p) != Contents::SOLID
                };
                let near = [-40.0, 0.0, 40.0];
                if near.iter().all(|&d| fits(d, 0.0, 0.0) && fits(0.0, d, 0.0))
                    && [-1.0, 1.0].iter().all(|&d| fits(0.0, 0.0, d * depth))
                {
                    return p;
                }
            }
        }
    }
    panic!("no such liquid");
}

/// Runs the same commands through the server and through the movement code
/// alone.
fn compare_movement(server: &mut Server, commands: u32) -> Vec3 {
    let start = server.player();
    let mut state = PlayerState {
        origin: start.origin,
        velocity: start.velocity,
        ..Default::default()
    };
    let map = Rc::clone(server.map());
    let scene = Scene {
        world: map.hulls(0),
        ents: &[],
    };
    for i in 0..commands {
        let cmd = UserCmd {
            msec: 13,
            angles: Vec3::new(0.0, (i * 3 % 360) as f32, 0.0),
            forward_move: 400,
            side_move: if i % 40 < 20 { 350 } else { -350 },
            buttons: BUTTON_JUMP * (i / 25 % 2) as u8,
            ..Default::default()
        };
        server.run_command(&cmd).unwrap();
        state.angles = cmd.angles;
        player_move(&mut state, &cmd, &MoveVars::default(), &scene);
        let player = server.player();
        assert_eq!(player.origin, state.origin, "command {i}");
        assert_eq!(player.velocity, state.velocity, "command {i}");
    }
    state.origin - start.origin
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn single_player_quakec_does_not_change_movement() {
    let data = Data::original();
    let mut server = data.start("e1m1", &NORMAL, None).unwrap();
    let moved = compare_movement(&mut server, 200);
    assert!(moved.length() > 10.0);

    let mut server = data.start("e1m1", &NORMAL, None).unwrap();
    let water = find_liquid(&server, Contents::WATER, 20.0);
    fly_to(&mut server, water);
    let moved = compare_movement(&mut server, 200);
    assert!(moved.length() > 10.0);
}
