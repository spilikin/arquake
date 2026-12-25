//! Readers for Quake's data files.
//!
//! Files come from mods and downloads, so every offset and index is checked
//! while loading. Code that uses the loaded data can index without checks.
//!
//! Layouts follow QuakeWorld, Copyright (C) 1996-1997 Id Software, Inc.

pub mod bsp;
pub mod entities;
mod error;
pub mod mdl;
mod pak;
mod palette;
mod reader;
mod wad;

pub use bsp::Bsp;
pub use error::{Error, Result};
pub use mdl::Mdl;
pub use pak::GameFiles;
pub use palette::Palette;
pub use wad::wad_lump;
