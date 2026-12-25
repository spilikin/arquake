use crate::{Error, Result};

/// Colors from this index up ignore lighting.
const FIRST_FULLBRIGHT: u8 = 224;

#[derive(Clone)]
pub struct Palette([[u8; 3]; 256]);

impl Palette {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let (colors, _) = data.as_chunks::<3>();
        let colors = colors
            .first_chunk::<256>()
            .ok_or_else(|| Error::invalid("palette is too short"))?;
        Ok(Self(*colors))
    }

    pub fn rgb(&self, index: u8) -> [u8; 3] {
        self.0[index as usize]
    }

    pub fn is_fullbright(index: u8) -> bool {
        index >= FIRST_FULLBRIGHT
    }
}
