use crate::error::{Error, Result};

/// An image in full color, without holes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorImage {
    pub size: [u32; 2],
    /// Rows from top to bottom.
    pub pixels: Vec<[u8; 4]>,
}

const HEADER_SIZE: usize = 18;
const PLAIN: u8 = 2;
const PACKED: u8 = 10;
const FROM_TOP: u8 = 0x20;
const MAX_SIDE: usize = 4096;

impl ColorImage {
    /// Reads a TGA file with 24 or 32 bits per pixel.
    pub fn parse_tga(data: &[u8]) -> Result<Self> {
        let damaged = || Error::invalid("damaged image");
        let header: &[u8; HEADER_SIZE] = data.first_chunk().ok_or_else(damaged)?;
        let kind = header[2];
        let depth = usize::from(header[16]) / 8;
        if ![PLAIN, PACKED].contains(&kind) || ![3, 4].contains(&depth) {
            return Err(Error::invalid("unknown kind of image"));
        }
        let side = |at: usize| usize::from(u16::from_le_bytes([header[at], header[at + 1]]));
        let (width, height) = (side(12), side(14));
        if ![width, height].iter().all(|n| (1..=MAX_SIDE).contains(n)) {
            return Err(damaged());
        }
        let count = width * height;
        let mut rest = data
            .get(HEADER_SIZE + usize::from(header[0])..)
            .ok_or_else(damaged)?;
        let mut take = |len: usize| -> Result<&[u8]> {
            let (taken, after) = rest.split_at_checked(len).ok_or_else(damaged)?;
            rest = after;
            Ok(taken)
        };
        let color = |p: &[u8]| [p[2], p[1], p[0], 255];
        let mut pixels = Vec::new();
        if kind == PLAIN {
            pixels.extend(take(count * depth)?.chunks_exact(depth).map(color));
        }
        while pixels.len() < count {
            let head = take(1)?[0];
            let len = (usize::from(head & 127) + 1).min(count - pixels.len());
            if head & 128 != 0 {
                pixels.extend(std::iter::repeat_n(color(take(depth)?), len));
            } else {
                pixels.extend(take(len * depth)?.chunks_exact(depth).map(color));
            }
        }
        if header[17] & FROM_TOP == 0 {
            pixels = pixels.rchunks_exact(width).flatten().copied().collect();
        }
        Ok(Self {
            size: [width as u32, height as u32],
            pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(kind: u8, flags: u8, data: &[u8]) -> Vec<u8> {
        let mut file = vec![0, 0, kind, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 24, flags];
        file.extend(data);
        file
    }

    #[test]
    fn rows_come_from_top_to_bottom() {
        let [red, blue] = [[0, 0, 255], [255, 0, 0]];
        let bottom_up = file(PLAIN, 0, &[red, red, blue, blue].concat());
        let packed = file(PACKED, FROM_TOP, &[129, 255, 0, 0, 1, 0, 0, 255, 0, 0, 255]);
        for file in [bottom_up, packed] {
            let image = ColorImage::parse_tga(&file).unwrap();
            assert_eq!(image.size, [2, 2]);
            assert_eq!(image.pixels[0], [0, 0, 255, 255]);
            assert_eq!(image.pixels[3], [255, 0, 0, 255]);
            for len in 0..file.len() {
                assert!(ColorImage::parse_tga(&file[..len]).is_err());
            }
        }
    }
}
