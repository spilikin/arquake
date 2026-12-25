//! Drives the port and the original C code with the same random input and
//! requires bit-identical state after every command.

#[cfg(not(have_reference))]
#[test]
#[ignore = "needs the original source in Quake/"]
fn matches_original() {}

#[cfg(have_reference)]
#[path = "../../pmove/tests/common/mod.rs"]
mod common;

#[cfg(have_reference)]
mod differential {
    use super::common::{Brush, World};
    use pmove::*;
    use pmove_reference as c;

    const WORLDS: u64 = 300;
    const RUNS_PER_WORLD: u32 = 10;
    const COMMANDS_PER_RUN: u32 = 400;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32
        }
        fn chance(&mut self, percent: u64) -> bool {
            self.next() % 100 < percent
        }
        fn range(&mut self, min: f32, max: f32) -> f32 {
            min + (max - min) * (self.next() as f64 / u32::MAX as f64) as f32
        }
        fn pick<T: Copy>(&mut self, items: &[T]) -> T {
            items[self.next() as usize % items.len()]
        }
        fn vec3(&mut self, extent: f32) -> Vec3 {
            Vec3(std::array::from_fn(|_| self.range(-extent, extent)))
        }
    }

    fn random_world(rng: &mut Rng, center: Vec3) -> World {
        let mut brushes = vec![
            Brush::solid_box([-600.0, -600.0, -300.0], [600.0, 600.0, -200.0]),
            Brush::solid_box([-600.0, -600.0, 300.0], [600.0, 600.0, 400.0]),
            Brush::solid_box([-600.0, -600.0, -300.0], [-500.0, 600.0, 400.0]),
            Brush::solid_box([500.0, -600.0, -300.0], [600.0, 600.0, 400.0]),
            Brush::solid_box([-600.0, -600.0, -300.0], [600.0, -500.0, 400.0]),
            Brush::solid_box([-600.0, 500.0, -300.0], [600.0, 600.0, 400.0]),
            // Half the room is raised, forming a pool with an edge to climb.
            Brush::solid_box([0.0, -600.0, -300.0], [600.0, 600.0, 0.0]),
        ];
        for i in 0..5 {
            let i = i as f32;
            let rise = rng.range(8.0, 22.0);
            brushes.push(Brush::solid_box(
                [100.0 + i * 32.0, -400.0, -1.0],
                [420.0, -250.0, (i + 1.0) * rise],
            ));
        }
        for _ in 0..8 {
            let at = [rng.range(-450.0, 450.0), rng.range(-450.0, 450.0)];
            let base = if at[0] < 0.0 { -200.0 } else { 0.0 };
            let half = rng.range(16.0, 120.0);
            let height = rng.range(4.0, 120.0);
            let mut brush = Brush::solid_box(
                [at[0] - half, at[1] - half, base - 1.0],
                [at[0] + half, at[1] + half, base + height],
            );
            for _ in 0..rng.next() % 4 {
                let normal = [
                    rng.range(-1.0, 1.0),
                    rng.range(-1.0, 1.0),
                    rng.range(0.0, 1.5),
                ];
                brush = brush.cut(normal, [at[0], at[1], base + height * 0.6]);
            }
            brushes.push(brush);
        }
        if rng.chance(50) {
            let liquid = rng.pick(&[Contents::WATER, Contents::SLIME, Contents::LAVA]);
            let surface = rng.range(-30.0, 10.0);
            brushes.push(
                Brush::solid_box([-600.0, -600.0, -300.0], [600.0, 600.0, surface])
                    .filled_with(liquid),
            );
        }
        let brushes: Vec<_> = brushes.into_iter().map(|b| b.moved_by(center)).collect();
        World::new(&brushes)
    }

    struct CWorld {
        planes: Vec<c::Plane>,
        nodes: [Vec<c::ClipNode>; 2],
    }

    impl CWorld {
        fn new(world: &World) -> Self {
            let nodes = |nodes: &[ClipNode]| {
                nodes
                    .iter()
                    .map(|n| c::ClipNode {
                        plane: n.plane as i32,
                        children: n.children.map(|child| child.try_into().unwrap()),
                    })
                    .collect()
            };
            Self {
                planes: world
                    .planes
                    .iter()
                    .map(|p| c::Plane {
                        normal: p.normal.0,
                        dist: p.dist,
                        kind: p.axis.unwrap_or(3),
                        signbits: 0,
                        pad: [0; 2],
                    })
                    .collect(),
                nodes: [nodes(&world.point_nodes), nodes(&world.player_nodes)],
            }
        }

        fn shape(&self) -> c::Shape<'_> {
            c::Shape::Bsp(self.nodes.each_ref().map(|nodes| c::Hull {
                nodes,
                planes: &self.planes,
                first_node: 0,
            }))
        }
    }

    fn random_vars(rng: &mut Rng) -> MoveVars {
        if rng.chance(60) {
            return MoveVars::default();
        }
        MoveVars {
            gravity: rng.range(100.0, 1000.0),
            stop_speed: rng.range(10.0, 200.0),
            max_speed: rng.range(100.0, 600.0),
            spectator_max_speed: rng.range(100.0, 900.0),
            accelerate: rng.range(1.0, 20.0),
            air_accelerate: rng.range(0.0, 20.0),
            water_accelerate: rng.range(1.0, 20.0),
            friction: rng.range(0.0, 10.0),
            water_friction: rng.range(0.0, 10.0),
            ent_gravity: rng.range(0.1, 2.0),
        }
    }

    fn change_input(rng: &mut Rng, cmd: &mut UserCmd) {
        let moves = [0, 0, 200, 400, 400, -200, -400, 127];
        cmd.msec = rng.pick(&[1, 7, 13, 13, 14, 16, 33, 50]);
        cmd.forward_move = rng.pick(&moves);
        cmd.side_move = rng.pick(&moves);
        cmd.up_move = rng.pick(&moves);
        cmd.buttons = if rng.chance(15) { BUTTON_JUMP } else { 0 };
    }

    #[derive(Debug, Default)]
    struct Coverage {
        respawns: u32,
        ground: u32,
        air: u32,
        on_entity: u32,
        fast: u32,
        swimming: [u32; 4],
        water_jumps: u32,
        jumps: u32,
        multiple_bumps: u32,
    }

    #[test]
    fn matches_original() {
        let mut seen = Coverage::default();
        for world_index in 0..WORLDS {
            compare_in_world(world_index, &mut seen);
        }

        println!("{seen:?}");
        let counts = [
            seen.ground,
            seen.air,
            seen.on_entity,
            seen.fast,
            seen.water_jumps,
            seen.jumps,
            seen.multiple_bumps,
        ];
        assert!(
            counts.iter().chain(&seen.swimming).all(|&n| n > 100),
            "input no longer reaches every movement mode: {seen:?}"
        );
    }

    fn compare_in_world(world_index: u64, seen: &mut Coverage) {
        let mut rng =
            Rng(0x9E37_79B9_7F4A_7C15 ^ (world_index + 1).wrapping_mul(0xD134_2543_DE82_EF95));
        // Maps span +-4096 units, where f32 is much coarser than near zero.
        let center = if rng.chance(50) {
            rng.vec3(3500.0)
        } else {
            Vec3::ZERO
        };
        let world = random_world(&mut rng, center);
        let c_world = CWorld::new(&world);
        let platform = World::new(
            &[Brush::solid_box([-64.0, -64.0, -16.0], [64.0, 64.0, 16.0])
                .cut([0.5, 0.2, 1.0], [0.0, 0.0, 14.0])],
        );
        let c_platform = CWorld::new(&platform);

        for run in 0..RUNS_PER_WORLD {
            let vars = random_vars(&mut rng);
            let mut ents: Vec<PhysEnt> = (0..6)
                .map(|i| PhysEnt {
                    origin: rng.vec3(400.0),
                    shape: if i % 2 == 0 {
                        Shape::Bsp(platform.hulls())
                    } else {
                        Shape::Box {
                            mins: PLAYER_MINS,
                            maxs: PLAYER_MAXS,
                        }
                    },
                })
                .collect();
            for ent in &mut ents[..4] {
                ent.origin[2] = if ent.origin[0] < 0.0 { -176.0 } else { 24.0 };
            }
            for ent in &mut ents {
                ent.origin = ent.origin + center;
            }
            let scene = Scene {
                world: world.hulls(),
                ents: &ents,
            };
            let c_ents: Vec<c::PhysEnt> = std::iter::once(c::PhysEnt {
                origin: [0.0; 3],
                shape: c_world.shape(),
            })
            .chain(ents.iter().map(|ent| c::PhysEnt {
                origin: ent.origin.0,
                shape: match ent.shape {
                    Shape::Bsp(_) => c_platform.shape(),
                    Shape::Box { mins, maxs } => c::Shape::Box {
                        mins: mins.0,
                        maxs: maxs.0,
                    },
                },
            }))
            .collect();

            let mut state = PlayerState {
                origin: center + rng.vec3(250.0),
                velocity: rng.vec3(500.0),
                dead: rng.chance(5),
                spectator: rng.chance(5),
                ..Default::default()
            };
            let mut cmd = UserCmd::default();
            let mut turn = 0.0;
            let jumpiness = rng.pick(&[0, 0, 5, 30]);

            for tick in 0..COMMANDS_PER_RUN {
                if tick == 0 || rng.chance(8) {
                    change_input(&mut rng, &mut cmd);
                    turn = rng.range(-6.0, 6.0);
                }
                if rng.chance(jumpiness) {
                    cmd.buttons ^= BUTTON_JUMP;
                }
                if rng.chance(1) {
                    state.velocity = state.velocity + rng.vec3(900.0);
                }
                cmd.angles[0] = (cmd.angles[0] + rng.range(-3.0, 3.0)).clamp(-70.0, 80.0);
                cmd.angles[1] += turn;
                cmd.angles[2] = if rng.chance(5) {
                    rng.range(-10.0, 10.0)
                } else {
                    0.0
                };
                if rng.chance(90) {
                    state.angles = cmd.angles;
                }

                let before = state;
                let result = step_both(&mut state, &cmd, &vars, &scene, &c_ents, || {
                    format!("world {world_index} run {run} command {tick}")
                });

                if state.spectator {
                    continue;
                }
                let stuck = result.ground.is_none()
                    && state.origin == before.origin
                    && state.velocity == Vec3::ZERO;
                // Water movement can push the player through a wall.
                let escaped = (state.origin - center).0.iter().any(|c| c.abs() > 500.0);
                if stuck || escaped {
                    seen.respawns += 1;
                    state.origin = center + rng.vec3(480.0);
                    state.velocity = rng.vec3(500.0);
                    continue;
                }
                match result.ground {
                    Some(Contact::World) => seen.ground += 1,
                    Some(Contact::Entity(_)) => seen.on_entity += 1,
                    None => seen.air += 1,
                }
                seen.fast += (state.velocity[0].hypot(state.velocity[1]) > 400.0) as u32;
                seen.swimming[result.water_level as usize] += 1;
                seen.water_jumps +=
                    (before.water_jump_time == 0.0 && state.water_jump_time > 0.0) as u32;
                seen.jumps += (state.velocity[2] - before.velocity[2] > 200.0) as u32;
                seen.multiple_bumps += (result.touches.len() >= 4) as u32;
            }
        }
    }

    fn step_both(
        state: &mut PlayerState,
        cmd: &UserCmd,
        vars: &MoveVars,
        scene: &Scene,
        c_ents: &[c::PhysEnt],
        place: impl Fn() -> String,
    ) -> MoveResult {
        let before = *state;
        let mut c_state = to_c(&before);
        let result = player_move(state, cmd, vars, scene);
        let c_result = c::player_move(
            &mut c_state,
            &c::Cmd {
                msec: cmd.msec.into(),
                angles: cmd.angles.0,
                forward_move: cmd.forward_move.into(),
                side_move: cmd.side_move.into(),
                up_move: cmd.up_move.into(),
                buttons: cmd.buttons.into(),
            },
            &c_vars(vars),
            c_ents,
        );

        let touches: Vec<i32> = result.touches.iter().map(|&t| c_index(Some(t))).collect();
        let same = bits(&to_c(state)) == bits(&c_state)
            && c_index(result.ground) == c_result.ground
            && i32::from(result.water_level) == c_result.water_level
            && result.water_type.0 == c_result.water_type
            && touches == c_result.touch_index[..c_result.num_touch as usize];
        assert!(
            same,
            "{}\n\
         before: {before:?}\n{cmd:?}\n{vars:?}\n\
         rust: {state:?} {result:?}\n\
         c:    {c_state:?} {c_result:?}",
            place()
        );

        result
    }

    /// Clip trees with no geometric order. They put solid corners within an
    /// epsilon of other planes, which brush worlds almost never do.
    fn random_tree(rng: &mut Rng, extent: f32) -> World {
        let planes = (0..40)
            .map(|_| {
                let axis = rng.chance(40).then(|| rng.pick(&[0u8, 1, 2]));
                let normal = match axis {
                    Some(axis) => Vec3(std::array::from_fn(|i| (i == axis as usize) as u8 as f32)),
                    None => rng.vec3(1.0).normalize().0,
                };
                Plane {
                    normal,
                    dist: rng.range(-extent, extent),
                    axis,
                }
            })
            .collect();
        let mut nodes = Vec::new();
        for i in 0..63 {
            nodes.push(ClipNode {
                plane: (rng.next() % 40) as u32,
                children: [1, 2].map(|child| {
                    let child = 2 * i + child;
                    if child < 63 {
                        child
                    } else {
                        rng.pick(&[Contents::SOLID, Contents::EMPTY, Contents::EMPTY])
                            .0
                    }
                }),
            });
        }
        World {
            planes,
            point_nodes: nodes.clone(),
            player_nodes: nodes,
        }
    }

    #[test]
    fn matches_original_in_random_trees() {
        for tree in 0..20_000 {
            let mut rng =
                Rng(0xA076_1D64_78BD_642F ^ (tree + 1u64).wrapping_mul(0xD134_2543_DE82_EF95));
            let extent = rng.pick(&[2.0, 2.0, 6.0, 60.0]);
            let world = random_tree(&mut rng, extent);
            let c_world = CWorld::new(&world);
            let scene = Scene {
                world: world.hulls(),
                ents: &[],
            };
            let c_ents = [c::PhysEnt {
                origin: [0.0; 3],
                shape: c_world.shape(),
            }];
            let vars = MoveVars::default();
            let mut cmd = UserCmd::default();
            for tick in 0..30 {
                let mut state = PlayerState {
                    origin: rng.vec3(extent),
                    velocity: rng.vec3(800.0),
                    ..Default::default()
                };
                change_input(&mut rng, &mut cmd);
                step_both(&mut state, &cmd, &vars, &scene, &c_ents, || {
                    format!("tree {tree} command {tick}")
                });
            }
        }
    }

    fn to_c(state: &PlayerState) -> c::State {
        c::State {
            origin: state.origin.0,
            angles: state.angles.0,
            velocity: state.velocity.0,
            old_buttons: state.old_buttons.into(),
            water_jump_time: state.water_jump_time,
            dead: state.dead.into(),
            spectator: state.spectator.into(),
        }
    }

    fn bits(s: &c::State) -> ([[u32; 3]; 3], u32, i32) {
        (
            [s.origin, s.angles, s.velocity].map(|v| v.map(f32::to_bits)),
            s.water_jump_time.to_bits(),
            s.old_buttons,
        )
    }

    fn c_index(contact: Option<Contact>) -> i32 {
        match contact {
            None => -1,
            Some(Contact::World) => 0,
            Some(Contact::Entity(i)) => i as i32 + 1,
        }
    }

    fn c_vars(v: &MoveVars) -> c::MoveVars {
        c::MoveVars {
            gravity: v.gravity,
            stop_speed: v.stop_speed,
            max_speed: v.max_speed,
            spectator_max_speed: v.spectator_max_speed,
            accelerate: v.accelerate,
            air_accelerate: v.air_accelerate,
            water_accelerate: v.water_accelerate,
            friction: v.friction,
            water_friction: v.water_friction,
            ent_gravity: v.ent_gravity,
        }
    }
}
