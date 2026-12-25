//! Runs one command through the port and the original and compares every bit.

// Each test binary compiles its own copy and uses a different subset.
#![allow(dead_code)]

use pmove::*;
use pmove_reference as c;

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
    pub fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * (self.next() as f64 / u32::MAX as f64) as f32
    }
    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.next() as usize % items.len()]
    }
    pub fn vec3(&mut self, extent: f32) -> Vec3 {
        Vec3(std::array::from_fn(|_| self.range(-extent, extent)))
    }
}

pub struct CWorld {
    planes: Vec<c::Plane>,
    nodes: [Vec<c::ClipNode>; 2],
    first_nodes: [i32; 2],
}

impl CWorld {
    pub fn new(hulls: BspHulls) -> Self {
        let hulls = [hulls.point, hulls.player];
        Self {
            planes: hulls[0]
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
            nodes: hulls.map(|hull| {
                let node = |n: &ClipNode| c::ClipNode {
                    plane: n.plane as i32,
                    children: n.children.map(|child| child.try_into().unwrap()),
                };
                hull.nodes.iter().map(node).collect()
            }),
            first_nodes: hulls.map(|hull| hull.first_node),
        }
    }

    pub fn shape(&self) -> c::Shape<'_> {
        c::Shape::Bsp([0, 1].map(|i| c::Hull {
            nodes: &self.nodes[i],
            planes: &self.planes,
            first_node: self.first_nodes[i],
        }))
    }
}

pub fn step_both(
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
