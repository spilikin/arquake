//! Bindings to the original `pmove.c`, compiled from the `Quake/` checkout.
//!
//! Empty when the checkout is missing. Types mirror `csrc/reference.c`.
#![cfg(have_reference)]

use std::sync::Mutex;

pub const MAX_PHYSENTS: usize = 32;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct ClipNode {
    pub plane: i32,
    pub children: [i16; 2],
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Plane {
    pub normal: [f32; 3],
    pub dist: f32,
    /// 0 to 2 for axial planes, 3 and up otherwise.
    pub kind: u8,
    pub signbits: u8,
    pub pad: [u8; 2],
}

pub struct Hull<'a> {
    pub nodes: &'a [ClipNode],
    pub planes: &'a [Plane],
    pub first_node: i32,
}

pub enum Shape<'a> {
    /// Hulls 0 and 1.
    Bsp([Hull<'a>; 2]),
    Box {
        mins: [f32; 3],
        maxs: [f32; 3],
    },
}

pub struct PhysEnt<'a> {
    pub origin: [f32; 3],
    pub shape: Shape<'a>,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct State {
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub velocity: [f32; 3],
    pub old_buttons: i32,
    pub water_jump_time: f32,
    pub dead: i32,
    pub spectator: i32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Cmd {
    pub msec: i32,
    pub angles: [f32; 3],
    pub forward_move: i32,
    pub side_move: i32,
    pub up_move: i32,
    pub buttons: i32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MoveVars {
    pub gravity: f32,
    pub stop_speed: f32,
    pub max_speed: f32,
    pub spectator_max_speed: f32,
    pub accelerate: f32,
    pub air_accelerate: f32,
    pub water_accelerate: f32,
    pub friction: f32,
    pub water_friction: f32,
    pub ent_gravity: f32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MoveResult {
    /// Index into the physents, or -1 in the air.
    pub ground: i32,
    pub water_level: i32,
    pub water_type: i32,
    pub num_touch: i32,
    pub touch_index: [i32; MAX_PHYSENTS],
}

#[repr(C)]
struct RawHull {
    nodes: *const ClipNode,
    num_nodes: i32,
    first_node: i32,
    planes: *const Plane,
}

#[repr(C)]
struct RawEnt {
    origin: [f32; 3],
    is_bsp: i32,
    hulls: [RawHull; 2],
    mins: [f32; 3],
    maxs: [f32; 3],
}

unsafe extern "C" {
    fn ref_player_move(
        state: *mut State,
        cmd: *const Cmd,
        vars: *const MoveVars,
        ents: *const RawEnt,
        num_ents: i32,
        result: *mut MoveResult,
    );
}

/// The C code keeps its state in globals.
static LOCK: Mutex<()> = Mutex::new(());

/// Runs the original `PlayerMove`. `ents[0]` is the world and must be a BSP.
pub fn player_move(state: &mut State, cmd: &Cmd, vars: &MoveVars, ents: &[PhysEnt]) -> MoveResult {
    assert!(ents.len() <= MAX_PHYSENTS);
    assert!(matches!(ents[0].shape, Shape::Bsp(_)));

    let raw: Vec<RawEnt> = ents.iter().map(RawEnt::from).collect();
    let mut result = MoveResult::default();
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the layouts match csrc/reference.c, every pointer outlives the
    // call, and the lock serializes access to the C globals.
    unsafe {
        ref_player_move(
            state,
            cmd,
            vars,
            raw.as_ptr(),
            raw.len() as i32,
            &mut result,
        );
    }
    result
}

impl From<&PhysEnt<'_>> for RawEnt {
    fn from(ent: &PhysEnt) -> Self {
        let empty = || RawHull {
            nodes: std::ptr::null(),
            num_nodes: 0,
            first_node: 0,
            planes: std::ptr::null(),
        };
        let mut raw = RawEnt {
            origin: ent.origin,
            is_bsp: 0,
            hulls: [empty(), empty()],
            mins: [0.0; 3],
            maxs: [0.0; 3],
        };
        match &ent.shape {
            Shape::Bsp(hulls) => {
                raw.is_bsp = 1;
                raw.hulls = hulls.each_ref().map(|hull| RawHull {
                    nodes: hull.nodes.as_ptr(),
                    num_nodes: hull.nodes.len() as i32,
                    first_node: hull.first_node,
                    planes: hull.planes.as_ptr(),
                });
            }
            Shape::Box { mins, maxs } => {
                raw.mins = *mins;
                raw.maxs = *maxs;
            }
        }
        raw
    }
}
