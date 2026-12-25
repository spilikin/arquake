use formats::Palette;
use formats::bsp::Texture;

use crate::gpu::{Gpu, extent};

/// An RGBA image. For walls, alpha marks texels that ignore lighting.
pub(crate) struct Image {
    pub size: [u32; 2],
    pub pixels: Vec<[u8; 4]>,
}

impl Image {
    pub fn wall(texture: &Texture, palette: &Palette) -> Self {
        Self::indexed([texture.width, texture.height], &texture.pixels, palette)
    }

    /// A wall texture or the skin of a model.
    pub fn indexed(size: [u32; 2], pixels: &[u8], palette: &Palette) -> Self {
        let pixels = pixels.iter().map(|&index| {
            let [r, g, b] = palette.rgb(index);
            [r, g, b, 255 * Palette::is_fullbright(index) as u8]
        });
        Self {
            size,
            pixels: pixels.collect(),
        }
    }

    /// The back and front cloud layers, stored right and left in one texture.
    pub fn sky(texture: &Texture, palette: &Palette) -> [Self; 2] {
        let half = (texture.width / 2).max(1);
        let layer = |first: u32| {
            let rows = texture.pixels.chunks_exact(texture.width as usize);
            let indices =
                rows.flat_map(move |row| row.iter().skip(first as usize).take(half as usize));
            let pixels = indices.map(|&index| {
                let [r, g, b] = palette.rgb(index);
                // Black is the hole in the front layer.
                [r, g, b, if index == 0 && first == 0 { 0 } else { 255 }]
            });
            Self {
                size: [half, texture.height],
                pixels: pixels.collect(),
            }
        };
        [layer(texture.width - half), layer(0)]
    }

    /// Color 0 is the transparent background.
    pub fn font(texels: &[u8], width: u32, palette: &Palette) -> Self {
        let pixels = texels.iter().map(|&index| {
            let [r, g, b] = palette.rgb(index);
            [r, g, b, 255 * (index != 0) as u8]
        });
        Self {
            size: [width, texels.len() as u32 / width],
            pixels: pixels.collect(),
        }
    }

    pub fn missing() -> Self {
        let pixels = (0..256).map(|i| {
            let dark = (i / 8 + i / 128) % 2 == 0;
            if dark { [0, 0, 0, 0] } else { [160, 0, 160, 0] }
        });
        Self {
            size: [16, 16],
            pixels: pixels.collect(),
        }
    }

    fn half_size(&self) -> Self {
        let [width, height] = self.size;
        let size = [(width / 2).max(1), (height / 2).max(1)];
        let pixel = |x: u32, y: u32| {
            let at = |dx: u32, dy: u32| {
                let (x, y) = ((2 * x + dx).min(width - 1), (2 * y + dy).min(height - 1));
                self.pixels[(y * width + x) as usize]
            };
            let block = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            std::array::from_fn(|c| (block.iter().map(|p| p[c] as u32).sum::<u32>() / 4) as u8)
        };
        let rows = 0..size[1];
        Self {
            size,
            pixels: rows
                .flat_map(|y| (0..size[0]).map(move |x| pixel(x, y)))
                .collect(),
        }
    }

    pub fn upload(self, gpu: &Gpu, mipmaps: bool) -> wgpu::TextureView {
        let levels = if mipmaps {
            self.size[0].max(self.size[1]).ilog2() + 1
        } else {
            1
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("map texture"),
            size: extent(self.size),
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let mut image = self;
        for level in 0..levels {
            if level > 0 {
                image = image.half_size();
            }
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level,
                    ..texture.as_image_copy()
                },
                bytemuck::cast_slice(&image.pixels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(image.size[0] * 4),
                    rows_per_image: None,
                },
                extent(image.size),
            );
        }
        texture.create_view(&Default::default())
    }
}
