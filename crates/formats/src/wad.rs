use crate::reader::{Reader, slice};
use crate::{Error, Result};

const ENTRY_SIZE: usize = 32;

/// Finds an uncompressed picture or font in a WAD2 file such as `gfx.wad`.
pub fn wad_lump<'a>(wad: &'a [u8], name: &str) -> Result<&'a [u8]> {
    let mut r = Reader::new(wad);
    if &r.array::<4>()? != b"WAD2" {
        return Err(Error::invalid("not a wad file"));
    }
    let (count, offset) = (r.i32()?, r.i32()?);
    let directory = slice(wad, offset, count.saturating_mul(ENTRY_SIZE as i32))?;
    for entry in directory.as_chunks::<ENTRY_SIZE>().0 {
        let mut r = Reader::new(entry);
        let (offset, len) = (r.i32()?, r.i32()?);
        r.bytes(8)?;
        if r.name::<16>()? == name {
            return slice(wad, offset, len);
        }
    }
    Err(Error::NotFound(name.into()))
}
