//! Flat images that turn to the viewer, such as explosions and bubbles.

use crate::reader::Reader;
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    /// Stands upright and turns to the viewer.
    Upright,
    /// Always flat on the screen.
    Screen,
    /// Has its own direction.
    Fixed,
}

pub struct Sprite {
    pub facing: Facing,
    pub frames: Vec<SpriteFrame>,
}

pub struct SpriteFrame {
    /// One image, or several that play in a loop.
    pub images: Vec<SpriteImage>,
    /// Seconds per image.
    pub interval: f32,
}

pub struct SpriteImage {
    /// Left and top edge, seen from the middle of the sprite.
    pub origin: [i32; 2],
    pub size: [u32; 2],
    /// Palette indices. 255 is transparent.
    pub pixels: Vec<u8>,
}

impl Sprite {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        if &r.array::<4>()? != b"IDSP" || r.i32()? != 1 {
            return Err(Error::invalid("not a Quake sprite"));
        }
        let facing = match r.i32()? {
            0 | 1 => Facing::Upright,
            3 => Facing::Fixed,
            _ => Facing::Screen,
        };
        r.bytes(12)?;
        let count = r.i32()?;
        if !(1..=1024).contains(&count) {
            return Err(Error::invalid(format!("sprite with {count} frames")));
        }
        r.bytes(8)?;
        let frames = (0..count).map(|_| frame(&mut r)).collect::<Result<_>>()?;
        Ok(Self { facing, frames })
    }
}

fn frame(r: &mut Reader) -> Result<SpriteFrame> {
    let (count, interval) = if r.i32()? == 0 {
        (1, 0.1)
    } else {
        let count = r.i32()?;
        if !(1..=1024).contains(&count) {
            return Err(Error::invalid(format!("sprite frame with {count} images")));
        }
        let interval = r.f32()?;
        r.bytes((count as usize - 1) * 4)?;
        (count, interval.max(0.01))
    };
    let images = (0..count).map(|_| image(r)).collect::<Result<_>>()?;
    Ok(SpriteFrame { images, interval })
}

fn image(r: &mut Reader) -> Result<SpriteImage> {
    let origin = [r.i32()?, r.i32()?];
    let size = [r.u32()?, r.u32()?];
    if size.iter().any(|n| !(1..=1024).contains(n)) {
        return Err(Error::invalid("sprite with an unusual size"));
    }
    let pixels = r.bytes((size[0] * size[1]) as usize)?.to_vec();
    Ok(SpriteImage {
        origin,
        size,
        pixels,
    })
}
