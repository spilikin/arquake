//! Readers for Quake's data files.
//!
//! Files come from mods and downloads, so every offset and index is checked
//! while loading. Code that uses the loaded data can index without checks.
//!
//! Layouts follow QuakeWorld, Copyright (C) 1996-1997 Id Software, Inc.

mod archive;
pub mod bsp;
pub mod entities;
mod error;
pub mod md5;
pub mod mdl;
pub mod opus;
mod pak;
mod palette;
mod picture;
mod reader;
mod sound;
pub mod sprite;
mod tga;
mod wad;

pub use archive::{in_parallel, write_archive};
pub use bsp::Bsp;
pub use error::{Error, Result};
pub use md5::Md5;
pub use mdl::Mdl;
pub use pak::GameFiles;
pub use palette::Palette;
pub use picture::Picture;
pub use sound::Sound;
pub use sprite::Sprite;
pub use tga::ColorImage;
pub use wad::wad_lumps;
