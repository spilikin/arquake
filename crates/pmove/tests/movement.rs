mod common;

use common::{Brush, World};
use pmove::*;

const STANDING: Vec3 = Vec3::new(0.0, 0.0, 24.03125);

fn floor() -> Brush {
    Brush::solid_box([-9000.0, -9000.0, -64.0], [9000.0, 9000.0, 0.0])
}

fn standing() -> PlayerState {
    PlayerState {
        origin: STANDING,
        ..Default::default()
    }
}

fn forward() -> UserCmd {
    UserCmd {
        msec: 13,
        forward_move: 400,
        ..Default::default()
    }
}

fn step(state: &mut PlayerState, cmd: &UserCmd, world: &World) -> MoveResult {
    let scene = Scene {
        world: world.hulls(),
        ents: &[],
    };
    player_move(state, cmd, &MoveVars::default(), &scene)
}

fn horizontal_speed(state: &PlayerState) -> f32 {
    state.velocity[0].hypot(state.velocity[1])
}

#[test]
fn running_settles_at_max_speed() {
    let world = World::new(&[floor()]);
    let mut state = standing();
    for _ in 0..200 {
        let result = step(&mut state, &forward(), &world);
        assert_eq!(result.ground, Some(Contact::World));
    }
    assert!((horizontal_speed(&state) - 320.0).abs() < 0.1);
}

#[test]
fn strafe_jumping_exceeds_max_speed() {
    let world = World::new(&[floor()]);
    let mut state = standing();
    for _ in 0..100 {
        step(&mut state, &forward(), &world);
    }

    let mut cmd = UserCmd {
        forward_move: 0,
        side_move: -400,
        ..forward()
    };
    let mut on_ground = true;
    for _ in 0..300 {
        cmd.buttons = if on_ground { BUTTON_JUMP } else { 0 };
        // Keep the wish direction nearly perpendicular to the velocity.
        let heading = state.velocity[1].atan2(state.velocity[0]).to_degrees();
        cmd.angles = Vec3::new(0.0, heading, 0.0);
        state.angles = cmd.angles;
        on_ground = step(&mut state, &cmd, &world).ground.is_some();
    }
    assert!(horizontal_speed(&state) > 400.0, "{state:?}");
}

#[test]
fn jumping_on_landing_skips_friction() {
    let world = World::new(&[floor()]);
    let fast = PlayerState {
        velocity: Vec3::new(500.0, 0.0, 0.0),
        ..standing()
    };
    let idle = UserCmd {
        msec: 13,
        ..Default::default()
    };

    let mut hopping = fast;
    step(
        &mut hopping,
        &UserCmd {
            buttons: BUTTON_JUMP,
            ..idle
        },
        &world,
    );
    assert_eq!(horizontal_speed(&hopping), 500.0);

    let mut sliding = fast;
    step(&mut sliding, &idle, &world);
    assert!(horizontal_speed(&sliding) < 480.0);
}

#[test]
fn holding_jump_does_not_pogo() {
    let world = World::new(&[floor()]);
    let cmd = UserCmd {
        msec: 13,
        buttons: BUTTON_JUMP,
        ..Default::default()
    };
    let mut state = standing();
    let grounded: Vec<bool> = (0..200)
        .map(|_| step(&mut state, &cmd, &world).ground.is_some())
        .collect();
    assert!(!grounded[0]);
    let landed = grounded.iter().position(|&g| g).expect("never landed");
    assert!(grounded[landed..].iter().all(|&g| g));
}

#[test]
fn steps_up_18_units_but_not_19() {
    for (height, climbs) in [(18.0, true), (19.0, false)] {
        let ledge = Brush::solid_box([64.0, -512.0, 0.0], [9000.0, 512.0, height]);
        let world = World::new(&[floor(), ledge]);
        let mut state = standing();
        for _ in 0..60 {
            step(&mut state, &forward(), &world);
        }
        assert_eq!(state.origin[0] > 64.0, climbs, "height {height}: {state:?}");
    }
}

#[test]
fn touched_entities_are_reported_by_index() {
    let world = World::new(&[floor()]);
    let monster = |x| PhysEnt {
        origin: Vec3::new(x, 0.0, 24.0),
        shape: Shape::Box {
            mins: PLAYER_MINS,
            maxs: PLAYER_MAXS,
        },
    };
    let ents = [monster(-500.0), monster(40.0)];
    let scene = Scene {
        world: world.hulls(),
        ents: &ents,
    };
    let mut state = standing();
    let touched = (0..30).any(|_| {
        let result = player_move(&mut state, &forward(), &MoveVars::default(), &scene);
        result.touches.contains(&Contact::Entity(1))
    });
    assert!(touched);
    assert!(state.origin[0] < 8.0);
}
