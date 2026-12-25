use bytemuck::{Pod, Zeroable};

use crate::gpu::{Gpu, depth_test, multisample};
use crate::map::Pipelines;

const MAX_PARTICLES: usize = 16384;

/// A dot in the world.
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct Particle {
    pub position: [f32; 3],
    /// Red, green and blue. The last one has no meaning.
    pub color: [u8; 4],
}

pub(crate) struct ParticleLayer {
    pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    count: u32,
}

impl ParticleLayer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, maps: &Pipelines) -> Self {
        let device = &gpu.device;
        let source = concat!(include_str!("common.wgsl"), include_str!("particle.wgsl"));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles"),
            layout: Some(maps.layout()),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Particle>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Unorm8x4],
                })],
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
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size: (MAX_PARTICLES * size_of::<Particle>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            instances,
            count: 0,
        }
    }

    pub fn prepare(&mut self, queue: &wgpu::Queue, particles: &[Particle]) {
        let particles = &particles[..particles.len().min(MAX_PARTICLES)];
        self.count = particles.len() as u32;
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(particles));
    }

    /// Needs the map's bindings.
    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if self.count > 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..4, 0..self.count);
        }
    }
}
