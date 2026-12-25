//! Flat pictures on top of the scene: status bar, menus and text.

use bytemuck::{Pod, Zeroable};

use crate::Error;
use crate::gpu::{Gpu, multisample, no_depth_test};
use crate::textures::Image;

const ATLAS_WIDTH: u32 = 1024;
const MAX_ATLAS_HEIGHT: u32 = 8192;
const MAX_QUADS: usize = 8192;

/// A picture for [`Quad`]s, as rows of red, green, blue and opacity.
pub struct PictureData {
    pub size: [u32; 2],
    pub pixels: Vec<[u8; 4]>,
}

/// A rectangle on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    /// Number of the picture, or `None` for a plain color.
    pub picture: Option<usize>,
    /// Part of the picture: left, top, width and height.
    pub source: [f32; 4],
    /// Place on the screen in pixels: left, top, width and height.
    pub target: [f32; 4],
    /// Multiplied with the picture. The last one is opacity.
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct QuadInstance {
    target: [f32; 4],
    source: [f32; 4],
    color: [f32; 4],
}

pub(crate) struct Overlay {
    pipeline: wgpu::RenderPipeline,
    atlas: wgpu::BindGroup,
    /// Top left corners of the pictures.
    positions: Vec<[u32; 2]>,
    instances: wgpu::Buffer,
    count: u32,
}

/// Places pictures in rows. Returns their corners and the height needed.
fn arrange(sizes: &[[u32; 2]]) -> (Vec<[u32; 2]>, u32) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i][1]));
    let mut positions = vec![[0; 2]; sizes.len()];
    // The first texels are white, for plain colors.
    let (mut x, mut y, mut row) = (2, 0, 2);
    for i in order {
        let [width, height] = sizes[i];
        if x + width > ATLAS_WIDTH {
            (x, y, row) = (0, y + row, 0);
        }
        positions[i] = [x, y];
        x += width;
        row = row.max(height);
    }
    (positions, y + row)
}

impl Overlay {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        pictures: &[PictureData],
    ) -> Result<Self, Error> {
        let sizes: Vec<[u32; 2]> = pictures.iter().map(|p| p.size).collect();
        let (positions, height) = arrange(&sizes);
        if height > MAX_ATLAS_HEIGHT || sizes.iter().any(|size| size[0] > ATLAS_WIDTH) {
            return Err(Error::new("too many pictures"));
        }
        let mut pixels = vec![[0; 4]; (ATLAS_WIDTH * height) as usize];
        for corner in [0, 1, ATLAS_WIDTH, ATLAS_WIDTH + 1] {
            pixels[corner as usize] = [255; 4];
        }
        for (picture, &[x, y]) in pictures.iter().zip(&positions) {
            let width = picture.size[0] as usize;
            for (row, source) in picture.pixels.chunks_exact(width).enumerate() {
                let start = (y as usize + row) * ATLAS_WIDTH as usize + x as usize;
                pixels[start..start + width].copy_from_slice(source);
            }
        }
        let image = Image {
            size: [ATLAS_WIDTH, height],
            pixels,
        };

        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::include_wgsl!("overlay.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<QuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(no_depth_test()),
            multisample: multisample(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let atlas = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atlas"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&image.upload(gpu, false)),
            }],
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("overlay"),
            size: (MAX_QUADS * size_of::<QuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            pipeline,
            atlas,
            positions,
            instances,
            count: 0,
        })
    }

    pub fn prepare(&mut self, queue: &wgpu::Queue, quads: &[Quad], screen: [u32; 2]) {
        let [screen_width, screen_height] = screen.map(|n| n as f32);
        let edges = |[x, y, width, height]: [f32; 4]| [x, y, x + width, y + height];
        let instance = |quad: &Quad| {
            let source = match quad.picture {
                Some(picture) => {
                    let [x, y] = *self.positions.get(picture)?;
                    let [dx, dy, width, height] = quad.source;
                    edges([x as f32 + dx, y as f32 + dy, width, height])
                }
                None => [1.0; 4],
            };
            let [left, top, right, bottom] = edges(quad.target);
            Some(QuadInstance {
                target: [
                    left / screen_width * 2.0 - 1.0,
                    1.0 - top / screen_height * 2.0,
                    right / screen_width * 2.0 - 1.0,
                    1.0 - bottom / screen_height * 2.0,
                ],
                source,
                color: quad.color,
            })
        };
        let instances: Vec<QuadInstance> =
            quads.iter().filter_map(instance).take(MAX_QUADS).collect();
        self.count = instances.len() as u32;
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if self.count > 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.atlas, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..4, 0..self.count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_do_not_overlap() {
        let sizes: Vec<[u32; 2]> = (0..200)
            .map(|i| [1 + i * 37 % 400, 1 + i * 13 % 200])
            .collect();
        let (positions, height) = arrange(&sizes);
        let rects: Vec<_> = positions.iter().zip(&sizes).collect();
        for (i, (a, a_size)) in rects.iter().enumerate() {
            assert!(a[0] + a_size[0] <= ATLAS_WIDTH && a[1] + a_size[1] <= height);
            assert!(a[0] >= 2 || a[1] >= 2);
            for (b, b_size) in &rects[i + 1..] {
                let apart = (0..2).any(|k| a[k] + a_size[k] <= b[k] || b[k] + b_size[k] <= a[k]);
                assert!(apart);
            }
        }
    }
}
