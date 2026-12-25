use formats::Palette;
use formats::sprite::{Facing, Sprite};
use pmove::{Vec3, angle_vectors};
use wgpu::util::DeviceExt;

use crate::gpu::{Gpu, depth_test, multisample};
use crate::instance::Instance;
use crate::map::{INSTANCE_ATTRIBUTES, Pipelines};
use crate::textures::Image;
use crate::{Camera, Entity};

/// Corner position, then texel.
type Vertex = [f32; 4];

pub(crate) fn pipeline(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    maps: &Pipelines,
) -> wgpu::RenderPipeline {
    let device = &gpu.device;
    let source = concat!(include_str!("common.wgsl"), include_str!("sprite.wgsl"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sprite"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sprite"),
        layout: Some(maps.layout()),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTRIBUTES,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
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
    })
}

pub(crate) struct SpriteMesh {
    facing: Facing,
    /// Images and seconds per image of each frame. Images are numbered through
    /// all frames.
    frames: Vec<(std::ops::Range<usize>, f32)>,
    images: Vec<wgpu::BindGroup>,
    /// Four corners per image.
    vertices: wgpu::Buffer,
}

impl SpriteMesh {
    pub fn new(gpu: &Gpu, maps: &Pipelines, sprite: &Sprite, palette: &Palette) -> Self {
        let mut frames = Vec::new();
        let mut images = Vec::new();
        let mut vertices: Vec<Vertex> = Vec::new();
        for frame in &sprite.frames {
            let first = images.len();
            for image in &frame.images {
                let [width, height] = image.size.map(|n| n as f32);
                let [left, top] = image.origin.map(|n| n as f32);
                for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    let (u, v) = (x * width, y * height);
                    vertices.push([left + u, top - v, u, v]);
                }
                let view = Image::sprite(image.size, &image.pixels, palette).upload(gpu, false);
                images.push(maps.texture_group(gpu, [&view, &view]));
            }
            frames.push((first..images.len(), frame.interval));
        }
        let vertices = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sprite"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        Self {
            facing: sprite.facing,
            frames,
            images,
            vertices,
        }
    }

    pub fn instance(&self, entity: &Entity, camera: &Camera) -> Instance {
        let above = Vec3::new(0.0, 0.0, 1.0);
        let (right, up) = match self.facing {
            Facing::Screen => {
                let (forward, right) = angle_vectors(camera.angles);
                (right, right.cross(forward))
            }
            Facing::Upright => {
                let (_, right) = angle_vectors(Vec3::new(0.0, camera.angles[1], 0.0));
                (right, above)
            }
            Facing::Fixed => {
                let (forward, right) = angle_vectors(entity.angles);
                (right, right.cross(forward))
            }
        };
        let mut instance = Instance::at_origin();
        instance.rows = [0, 1, 2].map(|i| [right[i], up[i], 0.0, entity.origin[i]]);
        instance
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass, entity: &Entity, instance: u32, time: f64) {
        let (images, interval) = self.frames.get(entity.frame).unwrap_or(&self.frames[0]);
        let image = images.start + (time / f64::from(*interval)) as usize % images.len();
        pass.set_bind_group(1, &self.images[image], &[]);
        let size = 4 * size_of::<Vertex>() as u64;
        let start = image as u64 * size;
        pass.set_vertex_buffer(0, self.vertices.slice(start..start + size));
        pass.draw(0..4, instance..instance + 1);
    }
}
