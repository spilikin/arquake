use bytemuck::{Pod, Zeroable};
use pmove::{Vec3, angle_vectors};

use crate::gpu::Gpu;

/// Where one copy of a model is drawn.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Instance {
    /// Rows of a matrix with the position in the last column.
    pub rows: [[f32; 4]; 3],
    pub light: [f32; 3],
    /// Progress from one pose to the next.
    pub blend: f32,
    /// In the model's own directions.
    pub light_direction: [f32; 3],
    /// 1 for the weapon that the player holds.
    pub in_hand: f32,
    pub opacity: f32,
}

impl Instance {
    pub fn at_origin() -> Self {
        Self::new(Vec3::ZERO, Vec3::ZERO)
    }

    /// Positive pitch turns the front up here, unlike in view angles.
    pub fn new(origin: Vec3, angles: Vec3) -> Self {
        let (x, right) = angle_vectors(Vec3::new(-angles[0], angles[1], angles[2]));
        let (y, z) = (right * -1.0, right.cross(x));
        Self {
            rows: [0, 1, 2].map(|i| [x[i], y[i], z[i], origin[i]]),
            light: [1.0; 3],
            blend: 0.0,
            light_direction: [0.0; 3],
            in_hand: 0.0,
            opacity: 1.0,
        }
    }

    /// Applies a scale and an offset before the model is turned and moved.
    pub fn with_local(mut self, scale: [f32; 3], offset: [f32; 3]) -> Self {
        for row in &mut self.rows {
            row[3] += (0..3).map(|i| row[i] * offset[i]).sum::<f32>();
            for i in 0..3 {
                row[i] *= scale[i];
            }
        }
        self
    }
}

pub(crate) struct InstanceBuffer {
    buffer: wgpu::Buffer,
    capacity: usize,
}

impl InstanceBuffer {
    pub fn new(gpu: &Gpu, capacity: usize) -> Self {
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (capacity * size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { buffer, capacity }
    }

    pub fn write(&mut self, gpu: &Gpu, instances: &[Instance]) {
        if instances.len() > self.capacity {
            *self = Self::new(gpu, instances.len().next_power_of_two());
        }
        let bytes = bytemuck::cast_slice(instances);
        gpu.queue.write_buffer(&self.buffer, 0, bytes);
    }

    pub fn slice(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(..)
    }
}
