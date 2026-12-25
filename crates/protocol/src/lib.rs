//! What the client and the server say to each other.
//!
//! The layers, from the bottom up:
//!
//! - [`Link`] carries packets to one other computer. It may lose, repeat and
//!   reorder them, so almost any network technology can implement it. Nothing
//!   else in the project knows how packets travel.
//! - [`Channel`] adds messages that arrive for certain and in order, and
//!   splits messages that do not fit into one packet.
//! - [`Connection`] is the client's end: it sends commands and puts together
//!   snapshots of the game.
//!
//! Playing alone uses the same path with a link in memory.

mod channel;
mod connection;
mod link;
pub mod memory;
mod messages;
mod snapshot;
pub mod udp;
pub mod wire;

pub use channel::{Channel, Received};
pub use connection::{Connection, Update};
pub use link::{Link, Listener, MAX_PACKET};
pub use messages::*;
pub use snapshot::{EntityState, History, Snapshot, effects};

/// Client and server only talk if both have the same number. Change it with
/// every change of the messages.
pub const VERSION: u32 = 1;

/// Tells whether two files are the same.
pub fn checksum(data: &[u8]) -> u32 {
    data.iter().fold(0x811c_9dc5, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// Length of one step of the game. The result of a movement depends on it.
/// 13 ms is what the original sent at its limit of 72 frames per second.
pub const TICK_MSEC: u8 = 13;
pub const TICK: f64 = TICK_MSEC as f64 / 1000.0;
