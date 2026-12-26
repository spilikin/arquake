//! Soft shadows that models throw straight down.
//!
//! A picture from below holds the height of the lowest part of a model at each
//! place around the viewer. Floors look up how far above them that is.

use bytemuck::{Pod, Zeroable};
use pmove::Vec3;

use crate::gpu::{Gpu, attachment_with};
use crate::model::pose_layouts;

const SIZE: u32 = 1024;
/// Half the width of the area with shadows, and half its height.
const RADIUS: f32 = 1024.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// As the shaders see it: middle, then radius.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Area(pub [f32; 4]);

impl Area {
    pub fn around(viewer: Vec3) -> Self {
        // Whole texels, or edges would flicker when the viewer moves.
        let texel = 2.0 * RADIUS / SIZE as f32;
        let [x, y, z] = viewer.0;
        let snap = |v: f32| (v / texel).round() * texel;
        Self([snap(x), snap(y), z, RADIUS])
    }
}

pub(crate) struct ShadowMap {
    pub view: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl ShadowMap {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shadow.wgsl").into()),
        });
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow"),
            bind_group_layouts: &[Some(&group_layout)],
            immediate_size: 0,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow"),
            size: size_of::<Area>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow"),
            layout: &group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &pose_layouts(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        Self {
            view: attachment_with(
                gpu,
                [SIZE; 2],
                FORMAT,
                1,
                wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            uniforms,
            group,
            pipeline,
        }
    }

    pub fn prepare(&self, queue: &wgpu::Queue, area: Area) {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&area));
    }

    /// The pass that models are drawn into.
    pub fn begin<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        instances: wgpu::BufferSlice,
    ) -> wgpu::RenderPass<'e> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_vertex_buffer(3, instances);
        pass
    }
}
