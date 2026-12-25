//! QuakeWorld player movement.
//!
//! The server and client prediction both run [`player_move`] and must get
//! bit-identical results, so the arithmetic follows the C evaluation order and
//! precision exactly. `f64` appears wherever the C source mixes a `float` with
//! an unsuffixed literal; narrowing those to `f32` changes results.
//!
//! Derived from QuakeWorld, Copyright (C) 1996-1997 Id Software, Inc.

mod hull;
mod math;
mod movement;
mod trace;

pub use hull::{ClipNode, Contents, Hull, Plane, Trace};
pub use math::{Vec3, angle_vectors};
pub use movement::{
    BUTTON_ATTACK, BUTTON_JUMP, MoveResult, MoveVars, PlayerState, Touches, UserCmd, player_move,
};
pub use trace::{BoxHull, BspHulls, Contact, PLAYER_MAXS, PLAYER_MINS, PhysEnt, Scene, Shape};
