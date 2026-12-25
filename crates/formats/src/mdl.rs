//! Animated models (version 6): monsters, weapons and most items.

use std::ops::Range;

use crate::reader::Reader;
use crate::{Error, Result};

const MAX_SKIN_SIZE: i32 = 4096;
const MAX_VERTICES: i32 = 65536;

pub struct Mdl {
    /// Vertex positions are stored as bytes. `position * scale + origin` gives
    /// the real one.
    pub scale: [f32; 3],
    pub origin: [f32; 3],
    /// Bits, see [`flags`].
    pub flags: u32,
    pub skin_size: [u32; 2],
    /// Palette indices, one image per skin.
    pub skins: Vec<Vec<u8>>,
    pub triangles: Vec<[Corner; 3]>,
    pub frames: Vec<Frame>,
    /// Positions of all vertices, with the number of their normal.
    pub poses: Vec<Vec<[u8; 4]>>,
}

/// How a model leaves a trail or moves on its own.
pub mod flags {
    pub const ROCKET: u32 = 1;
    pub const GRENADE: u32 = 2;
    pub const GIB: u32 = 4;
    /// Turns around, like a weapon waiting to be picked up.
    pub const ROTATES: u32 = 8;
    pub const WIZARD_SPIKE: u32 = 16;
    pub const ZOMBIE_GIB: u32 = 32;
    pub const KNIGHT_SPIKE: u32 = 64;
    pub const VORE_BALL: u32 = 128;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Corner {
    pub vertex: usize,
    /// Position in the skin.
    pub texel: [i32; 2],
}

/// Usually one pose. Flames and the like have several and play on their own.
pub struct Frame {
    pub poses: Range<usize>,
    /// Seconds per pose.
    pub interval: f32,
}

fn count(value: i32, max: i32, name: &str) -> Result<usize> {
    if (1..=max).contains(&value) {
        Ok(value as usize)
    } else {
        Err(Error::invalid(format!("model with {value} {name}")))
    }
}

impl Mdl {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        if &r.array::<4>()? != b"IDPO" || r.i32()? != 6 {
            return Err(Error::invalid("not a Quake model"));
        }
        let (scale, origin) = (r.vec3()?, r.vec3()?);
        r.bytes(16)?;
        let num_skins = count(r.i32()?, 1024, "skins")?;
        let width = count(r.i32()?, MAX_SKIN_SIZE, "skin columns")?;
        let height = count(r.i32()?, MAX_SKIN_SIZE, "skin rows")?;
        let num_vertices = count(r.i32()?, MAX_VERTICES, "vertices")?;
        let num_triangles = count(r.i32()?, MAX_VERTICES, "triangles")?;
        let num_frames = count(r.i32()?, MAX_VERTICES, "frames")?;
        r.i32()?;
        let flags = r.i32()?;
        r.f32()?;

        let mut skins = Vec::new();
        for _ in 0..num_skins {
            // Animated skins only show their first image.
            let images = if r.i32()? == 0 {
                1
            } else {
                let images = count(r.i32()?, 1024, "images per skin")?;
                r.bytes(images * 4)?;
                images
            };
            skins.push(r.bytes(width * height)?.to_vec());
            r.bytes((images - 1) * width * height)?;
        }

        let texels = (0..num_vertices)
            .map(|_| Ok((r.i32()? != 0, [r.i32()?, r.i32()?])))
            .collect::<Result<Vec<_>>>()?;
        let triangles = (0..num_triangles)
            .map(|_| {
                let front = r.i32()? != 0;
                let mut corners = [Corner {
                    vertex: 0,
                    texel: [0; 2],
                }; 3];
                for corner in &mut corners {
                    let vertex = r.u32()? as usize;
                    let &(on_seam, mut texel) = texels
                        .get(vertex)
                        .ok_or_else(|| Error::invalid("model vertex out of range"))?;
                    // The skin shows the front on the left and the back on the
                    // right. Vertices between them are stored once.
                    if on_seam && !front {
                        texel[0] = texel[0].saturating_add(width as i32 / 2);
                    }
                    *corner = Corner { vertex, texel };
                }
                Ok(corners)
            })
            .collect::<Result<Vec<_>>>()?;

        let mut poses = Vec::new();
        let mut frames = Vec::new();
        for _ in 0..num_frames {
            let first = poses.len();
            let (len, interval) = if r.i32()? == 0 {
                (1, 0.1)
            } else {
                let len = count(r.i32()?, 1024, "poses per frame")?;
                r.bytes(8)?;
                let interval = r.f32()?;
                r.bytes((len - 1) * 4)?;
                (len, interval.max(0.01))
            };
            for _ in 0..len {
                r.bytes(24)?;
                let vertices = r.bytes(num_vertices * 4)?;
                poses.push(vertices.as_chunks::<4>().0.to_vec());
            }
            frames.push(Frame {
                poses: first..poses.len(),
                interval,
            });
        }
        Ok(Self {
            scale,
            origin,
            flags: flags as u32,
            skin_size: [width as u32, height as u32],
            skins,
            triangles,
            frames,
            poses,
        })
    }
}
