use formats::Bsp;
use formats::bsp::FaceLight;

use crate::Error;

const WIDTH: u32 = 2048;
const MAX_HEIGHT: u32 = 8192;

/// All light samples of a map in one image. The layers of a face, one per
/// light style, lie side by side.
pub(crate) struct LightAtlas {
    pub size: [u32; 2],
    pub pixels: Vec<[u8; 4]>,
    /// Top left corner per face.
    pub positions: Vec<Option<[u32; 2]>>,
}

fn block(light: &FaceLight) -> [u32; 2] {
    [light.size[0] * light.layers() as u32, light.size[1]]
}

impl LightAtlas {
    pub fn new(bsp: &Bsp) -> Result<Self, Error> {
        let mut lit: Vec<(usize, &FaceLight)> = bsp
            .faces
            .iter()
            .enumerate()
            .filter_map(|(i, face)| Some((i, face.light.as_ref()?)))
            .filter(|(_, light)| light.layers() > 0)
            .collect();
        // Rows of similar height waste little space.
        lit.sort_by_key(|(_, light)| std::cmp::Reverse(light.size[1]));

        let mut positions = vec![None; bsp.faces.len()];
        let (mut x, mut y, mut row_height) = (0, 0, 0);
        for &(face, light) in &lit {
            let [width, height] = block(light);
            if x + width > WIDTH {
                (x, y) = (0, y + row_height);
                row_height = 0;
            }
            positions[face] = Some([x, y]);
            x += width;
            row_height = row_height.max(height);
        }
        let height = (y + row_height).max(1);
        if height > MAX_HEIGHT {
            return Err(Error::new("the map has too much light data"));
        }

        let mut pixels = vec![[0; 4]; (WIDTH * height) as usize];
        for &(face, light) in &lit {
            let Some([x, y]) = positions[face] else {
                continue;
            };
            let [columns, rows] = light.size;
            let mut samples = bsp.lighting[light.offset..].iter();
            for layer in 0..light.layers() as u32 {
                for row in 0..rows {
                    let start = ((y + row) * WIDTH + x + layer * columns) as usize;
                    let line = &mut pixels[start..start + columns as usize];
                    for (pixel, &[r, g, b]) in line.iter_mut().zip(&mut samples) {
                        *pixel = [r, g, b, 255];
                    }
                }
            }
        }
        Ok(Self {
            size: [WIDTH, height],
            pixels,
            positions,
        })
    }
}
