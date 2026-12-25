use std::collections::HashMap;
use std::ops::Range;

use formats::mdl::{Corner, Mdl, flags};
use formats::{Bsp, Palette};
use pmove::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::{Gpu, depth_test, multisample};
use crate::instance::Instance;
use crate::map::Pipelines;
use crate::normals::NORMALS;
use crate::textures::Image;
use crate::{Colors, Entity, Frame};

/// Position and normal of a vertex in one pose.
const POSE_VERTEX_SIZE: u64 = 8;
/// Map light of this strength shows the skin's own colors.
const NORMAL_LIGHT: f32 = 200.0;
const MAX_LIGHT: f32 = 255.0;
/// The weapon in hand stays visible in the dark.
const MIN_WEAPON_LIGHT: f32 = 24.0;
/// Degrees per second of items that turn around.
const ROTATION_SPEED: f64 = 100.0;

pub(crate) fn pipeline(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    maps: &Pipelines,
) -> wgpu::RenderPipeline {
    let device = &gpu.device;
    let source = concat!(include_str!("common.wgsl"), include_str!("model.wgsl"));
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("model"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let texels = wgpu::vertex_attr_array![0 => Float32x2];
    let pose = wgpu::vertex_attr_array![1 => Unorm8x4, 2 => Snorm8x4];
    let next_pose = wgpu::vertex_attr_array![3 => Unorm8x4, 4 => Snorm8x4];
    let instance = wgpu::vertex_attr_array![
        5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
        8 => Float32x3, 9 => Float32, 10 => Float32x3, 11 => Float32
    ];
    let buffer = |array_stride, step_mode, attributes| {
        Some(wgpu::VertexBufferLayout {
            array_stride,
            step_mode,
            attributes,
        })
    };
    let per_vertex = wgpu::VertexStepMode::Vertex;
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("model"),
        layout: Some(maps.layout()),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[
                buffer(8, per_vertex, &texels),
                buffer(POSE_VERTEX_SIZE, per_vertex, &pose),
                buffer(POSE_VERTEX_SIZE, per_vertex, &next_pose),
                buffer(
                    size_of::<Instance>() as u64,
                    wgpu::VertexStepMode::Instance,
                    &instance,
                ),
            ],
        },
        primitive: wgpu::PrimitiveState {
            front_face: wgpu::FrontFace::Cw,
            cull_mode: Some(wgpu::Face::Back),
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

/// Skins use two rows of the palette for shirt and pants. They get replaced by
/// the rows that the player has chosen.
fn recolor(pixel: u8, colors: Colors) -> u8 {
    const SHIRT_ROW: u8 = 1;
    const PANTS_ROW: u8 = 6;
    let row = match pixel >> 4 {
        SHIRT_ROW => colors.shirt,
        PANTS_ROW => colors.pants,
        _ => return pixel,
    };
    // The upper half of the palette runs from bright to dark.
    let shade = pixel & 15;
    let shade = if row < 8 { shade } else { 15 - shade };
    (row & 15) << 4 | shade
}

pub(crate) struct ModelMesh {
    texels: wgpu::Buffer,
    /// All poses, one after the other.
    poses: wgpu::Buffer,
    pose_size: u64,
    indices: wgpu::Buffer,
    num_indices: u32,
    skins: Vec<wgpu::BindGroup>,
    /// What it takes to make skins in the colors of a player.
    skin_size: [u32; 2],
    skin_pixels: Vec<Vec<u8>>,
    colored_skins: HashMap<(usize, Colors), wgpu::BindGroup>,
    /// Poses and seconds per pose of each frame.
    frames: Vec<(Range<usize>, f32)>,
    scale: [f32; 3],
    origin: [f32; 3],
    rotates: bool,
    glows: bool,
}

impl ModelMesh {
    pub fn new(gpu: &Gpu, maps: &Pipelines, name: &str, mdl: &Mdl, palette: &Palette) -> Self {
        let mut numbers: HashMap<Corner, u32> = HashMap::new();
        let mut corners: Vec<Corner> = Vec::new();
        let indices: Vec<u32> = mdl
            .triangles
            .iter()
            .flatten()
            .map(|&corner| {
                *numbers.entry(corner).or_insert_with(|| {
                    corners.push(corner);
                    corners.len() as u32 - 1
                })
            })
            .collect();
        let texels: Vec<[f32; 2]> = corners
            .iter()
            .map(|corner| corner.texel.map(|t| t as f32 + 0.5))
            .collect();
        let poses: Vec<[u8; POSE_VERTEX_SIZE as usize]> = mdl
            .poses
            .iter()
            .flat_map(|pose| corners.iter().map(|corner| pose[corner.vertex]))
            .map(|[x, y, z, normal]| {
                let [nx, ny, nz] = NORMALS.get(normal as usize).copied().unwrap_or_default();
                [x, y, z, 0, nx as u8, ny as u8, nz as u8, 0]
            })
            .collect();

        let buffer = |label, contents: &[u8], usage| {
            let descriptor = wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            };
            gpu.device.create_buffer_init(&descriptor)
        };
        let vertex = wgpu::BufferUsages::VERTEX;
        let skins = mdl.skins.iter().map(|skin| {
            let view = Image::indexed(mdl.skin_size, skin, palette).upload(gpu, true);
            maps.texture_group(gpu, [&view, &view])
        });
        Self {
            texels: buffer("model texels", bytemuck::cast_slice(&texels), vertex),
            poses: buffer("model poses", bytemuck::cast_slice(&poses), vertex),
            pose_size: corners.len() as u64 * POSE_VERTEX_SIZE,
            indices: buffer(
                "model indices",
                bytemuck::cast_slice(&indices),
                wgpu::BufferUsages::INDEX,
            ),
            num_indices: indices.len() as u32,
            skins: skins.collect(),
            skin_size: mdl.skin_size,
            // Only players have colors of their own.
            skin_pixels: if name.ends_with("player.mdl") {
                mdl.skins.clone()
            } else {
                Vec::new()
            },
            colored_skins: HashMap::new(),
            frames: mdl
                .frames
                .iter()
                .map(|frame| (frame.poses.clone(), frame.interval))
                .collect(),
            scale: mdl.scale.map(|s| s * 255.0),
            origin: mdl.origin,
            rotates: mdl.flags & flags::ROTATES != 0,
            glows: ["flame", "bolt", "laser"].iter().any(|n| name.contains(n)),
        }
    }

    /// Makes sure that the skin for an entity exists.
    pub fn prepare(&mut self, gpu: &Gpu, maps: &Pipelines, entity: &Entity, palette: &Palette) {
        let Some(colors) = entity.colors else {
            return;
        };
        let key = (entity.skin, colors);
        let Some(pixels) = self.skin_pixels.get(entity.skin) else {
            return;
        };
        if !self.colored_skins.contains_key(&key) {
            let pixels: Vec<u8> = pixels.iter().map(|&p| recolor(p, colors)).collect();
            let view = Image::indexed(self.skin_size, &pixels, palette).upload(gpu, true);
            self.colored_skins
                .insert(key, maps.texture_group(gpu, [&view, &view]));
        }
    }

    pub fn instance(&self, entity: &Entity, bsp: &Bsp, frame: &Frame) -> Instance {
        let mut angles = entity.angles;
        if self.rotates {
            angles[1] = (frame.time * ROTATION_SPEED % 360.0) as f32;
        }
        let light = if self.glows {
            [1.0; 3]
        } else {
            // A bit up, because feet can be slightly below the floor.
            let p = entity.origin + Vec3::new(0.0, 0.0, 8.0);
            let min = if entity.in_hand {
                MIN_WEAPON_LIGHT
            } else {
                0.0
            };
            let light = bsp.light_below(p.0, &frame.light_styles);
            let moving = |i: usize| -> f32 {
                let lights = frame.lights.iter().map(|light| {
                    let distance = (light.position - entity.origin).length();
                    (light.radius - distance).max(0.0) * light.color[i]
                });
                lights.sum()
            };
            [0, 1, 2].map(|i| (light[i].max(min) + moving(i)).min(MAX_LIGHT) / NORMAL_LIGHT)
        };
        // Light comes from the front and above, wherever the model looks.
        let (sin, cos) = (-angles[1]).to_radians().sin_cos();
        let (direction, _) = Vec3::new(cos, sin, 1.0).normalize();
        Instance {
            light,
            blend: entity.blend,
            light_direction: if self.glows { [0.0; 3] } else { direction.0 },
            in_hand: f32::from(entity.in_hand),
            ..Instance::new(entity.origin, angles).with_local(self.scale, self.origin)
        }
    }

    fn pose(&self, frame: usize, time: f64) -> wgpu::BufferSlice<'_> {
        let (poses, interval) = self.frames.get(frame).unwrap_or(&self.frames[0]);
        let step = (time / f64::from(*interval)) as usize % poses.len();
        let start = (poses.start + step) as u64 * self.pose_size;
        self.poses.slice(start..start + self.pose_size)
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass, entity: &Entity, instance: u32, time: f64) {
        let colored = entity
            .colors
            .and_then(|colors| self.colored_skins.get(&(entity.skin, colors)));
        let skin = colored
            .or(self.skins.get(entity.skin))
            .unwrap_or(&self.skins[0]);
        pass.set_bind_group(1, skin, &[]);
        pass.set_vertex_buffer(0, self.texels.slice(..));
        pass.set_vertex_buffer(1, self.pose(entity.previous_frame, time));
        pass.set_vertex_buffer(2, self.pose(entity.frame, time));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.num_indices, 0, instance..instance + 1);
    }
}
