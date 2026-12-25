use crate::reader::Reader;
use crate::{Error, Result};

/// An image for menus and the status bar.
pub struct Picture {
    pub size: [u32; 2],
    /// Palette indices. 255 is transparent.
    pub pixels: Vec<u8>,
}

impl Picture {
    /// Reads a `.lmp` file or a picture from `gfx.wad`.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        let size = [r.u32()?, r.u32()?];
        if size.iter().any(|n| !(1..=2048).contains(n)) {
            return Err(Error::invalid("picture with an unusual size"));
        }
        let pixels = r.bytes((size[0] * size[1]) as usize)?.to_vec();
        Ok(Self { size, pixels })
    }
}
