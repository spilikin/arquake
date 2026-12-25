//! Loader and interpreter for compiled QuakeC (`progs.dat`, version 6).
//!
//! The interpreter knows nothing about the game. When a program calls an
//! engine function, [`Vm::run`] returns, and the caller does the work and
//! resumes. Engine functions can start further calls in between, because all
//! state lives in the [`Vm`].
//!
//! Derived from QuakeWorld's pr_exec.c and pr_edict.c, Copyright (C) 1996-1997
//! Id Software, Inc.

mod file;
mod vm;

use std::fmt;

pub use file::{Def, Function, Kind, Progs};
pub use vm::{Call, Memory, Step, Vm};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}
