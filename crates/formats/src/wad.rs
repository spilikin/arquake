use crate::reader::{Reader, slice};
use crate::{Error, Result};

const ENTRY_SIZE: usize = 32;

/// Names and contents of the uncompressed pictures and fonts in a WAD2 file
/// such as `gfx.wad`.
pub fn wad_lumps(wad: &[u8]) -> Result<Vec<(String, &[u8])>> {
    let mut r = Reader::new(wad);
    if &r.array::<4>()? != b"WAD2" {
        return Err(Error::invalid("not a wad file"));
    }
    let (count, offset) = (r.i32()?, r.i32()?);
    let directory = slice(wad, offset, count.saturating_mul(ENTRY_SIZE as i32))?;
    let lump = |entry: &[u8; ENTRY_SIZE]| {
        let mut r = Reader::new(entry);
        let (offset, len) = (r.i32()?, r.i32()?);
        r.bytes(8)?;
        let name = r.name::<16>()?.to_ascii_lowercase();
        Ok((name, slice(wad, offset, len)?))
    };
    directory
        .as_chunks::<ENTRY_SIZE>()
        .0
        .iter()
        .map(lump)
        .collect()
}
