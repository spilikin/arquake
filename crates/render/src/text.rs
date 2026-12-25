use formats::Palette;

use crate::Error;
use crate::gpu::{Gpu, depth_test, multisample};
use crate::textures::Image;

/// The font holds 16 by 16 characters of 8 by 8 texels.
const FONT_SIZE: usize = 128;
const CHARACTER: f32 = 8.0;
const MAX_CHARACTERS: usize = 256;
/// Text scales in whole steps, one per this many screen rows.
const ROWS_PER_SCALE: u32 = 400;

type Vertex = [f32; 4];

/// Draws one centered line of text near the bottom of the screen.
pub(crate) struct TextLayer {
    pipeline: wgpu::RenderPipeline,
    font: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    count: u32,
}

impl TextLayer {
    /// `font` is the `conchars` lump of `gfx.wad`.
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        font: &[u8],
        palette: &Palette,
    ) -> Result<Self, Error> {
        let font = font
            .get(..FONT_SIZE * FONT_SIZE)
            .ok_or_else(|| Error::new("the font is too small"))?;
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::include_wgsl!("text.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("text"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(depth_test()),
            multisample: multisample(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let image = Image::font(font, FONT_SIZE as u32, palette).upload(gpu, false);
        let font = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("font"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&image),
            }],
        });
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text"),
            size: (MAX_CHARACTERS * 6 * size_of::<Vertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            pipeline,
            font,
            vertices,
            count: 0,
        })
    }

    pub fn prepare(&mut self, queue: &wgpu::Queue, text: &str, screen: [u32; 2]) {
        let vertices = layout(text, screen);
        self.count = vertices.len() as u32;
        queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&vertices));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if self.count > 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.font, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..self.count, 0..1);
        }
    }
}

/// Two triangles per character: clip position, then font texel.
fn layout(text: &str, screen: [u32; 2]) -> Vec<Vertex> {
    let characters = text.bytes().take(MAX_CHARACTERS);
    let size = CHARACTER * (screen[1] / ROWS_PER_SCALE).max(1) as f32;
    let [width, height] = screen.map(|n| n as f32);
    let left = ((width - characters.len() as f32 * size) / 2.0).floor();
    let top = height - 4.0 * size;
    characters
        .enumerate()
        .flat_map(|(i, c)| {
            let x = left + i as f32 * size;
            let (column, row) = (f32::from(c % 16), f32::from(c / 16));
            [(0, 0), (1, 0), (0, 1), (0, 1), (1, 0), (1, 1)].map(|(dx, dy)| {
                let (dx, dy) = (dx as f32, dy as f32);
                [
                    (x + dx * size) / width * 2.0 - 1.0,
                    1.0 - (top + dy * size) / height * 2.0,
                    (column + dx) * CHARACTER,
                    (row + dy) * CHARACTER,
                ]
            })
        })
        .collect()
}
