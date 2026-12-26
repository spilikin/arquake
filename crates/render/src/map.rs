use std::collections::BTreeMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use formats::Palette;
use formats::bsp::{Bsp, Face};
use formats::entities::Entity;
use pmove::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::{Gpu, depth_test, multisample};
use crate::instance::Instance;
use crate::lightmap::LightAtlas;
use crate::shadow::ShadowMap;
use crate::textures::Image;
use crate::{Camera, Error, SkyBox, Uniforms};

const NO_STYLE: u8 = 255;
/// Texture animation runs at five frames per second.
const ANIMATION_RATE: f64 = 5.0;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Vertex {
    position: [f32; 3],
    texel: [f32; 2],
    light: [f32; 2],
    /// Distance between light style layers, or plain brightness without any.
    light_step: f32,
    alpha: f32,
    styles: [u8; 4],
}

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x2, 2 => Float32x2, 3 => Float32, 4 => Float32, 5 => Uint8x4
];
pub(crate) const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 4] = {
    let [x, y, z] = wgpu::vertex_attr_array![6 => Float32x4, 7 => Float32x4, 8 => Float32x4];
    let opacity = wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32,
        offset: std::mem::offset_of!(Instance, opacity) as u64,
        shader_location: 9,
    };
    [x, y, z, opacity]
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Wall,
    /// With holes, like a grate.
    Fence,
    Sky,
    /// Has to come last, because it blends with what is behind.
    Liquid,
}

impl Kind {
    fn of(texture: &str) -> Self {
        if texture.starts_with('*') {
            Self::Liquid
        } else if texture.starts_with('{') {
            Self::Fence
        } else if texture.starts_with("sky") {
            Self::Sky
        } else {
            Self::Wall
        }
    }
}

pub(crate) struct Pipelines {
    frame_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pub shadows: ShadowMap,
    wall: wgpu::RenderPipeline,
    fence: wgpu::RenderPipeline,
    /// For parts of the map that can be seen through.
    clear_wall: wgpu::RenderPipeline,
    clear_fence: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    sky_box: wgpu::RenderPipeline,
    liquid: wgpu::RenderPipeline,
}

impl Pipelines {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let image = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let shadows = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let uniforms = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniforms),
                entry(1, fragment, image),
                entry(2, fragment, sampler),
                entry(3, fragment, sampler),
                entry(4, fragment, shadows),
            ],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[entry(0, fragment, image), entry(1, fragment, image)],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("map"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("common.wgsl"), include_str!("map.wgsl")).into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("map"),
            bind_group_layouts: &[Some(&frame_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point: &str, blend, multisample| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<Vertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &VERTEX_ATTRIBUTES,
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<Instance>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &INSTANCE_ATTRIBUTES,
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(depth_test()),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // Smooths the edges of holes.
        let by_coverage = wgpu::MultisampleState {
            alpha_to_coverage_enabled: true,
            ..multisample()
        };
        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        Self {
            wall: pipeline("wall", None, multisample()),
            fence: pipeline("fence", None, by_coverage),
            clear_wall: pipeline("wall", blend, multisample()),
            clear_fence: pipeline("fence", blend, multisample()),
            sky: pipeline("sky", None, multisample()),
            sky_box: pipeline("sky_box", None, multisample()),
            liquid: pipeline("liquid", blend, multisample()),
            frame_layout,
            texture_layout,
            layout,
            shadows: ShadowMap::new(gpu),
        }
    }

    pub fn layout(&self) -> &wgpu::PipelineLayout {
        &self.layout
    }

    pub fn of(&self, kind: Kind, has_sky_box: bool) -> &wgpu::RenderPipeline {
        match kind {
            Kind::Wall => &self.wall,
            Kind::Fence => &self.fence,
            Kind::Sky if has_sky_box => &self.sky_box,
            Kind::Sky => &self.sky,
            Kind::Liquid => &self.liquid,
        }
    }

    /// For things that can be seen through.
    pub fn clear(&self, kind: Kind) -> Option<&wgpu::RenderPipeline> {
        match kind {
            Kind::Wall => Some(&self.clear_wall),
            Kind::Fence => Some(&self.clear_fence),
            Kind::Liquid => Some(&self.liquid),
            Kind::Sky => None,
        }
    }

    /// Both images are the same for everything but the sky.
    pub fn texture_group(&self, gpu: &Gpu, views: [&wgpu::TextureView; 2]) -> wgpu::BindGroup {
        let entries = [0, 1].map(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: wgpu::BindingResource::TextureView(views[i]),
        });
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("texture"),
            layout: &self.texture_layout,
            entries: &entries,
        })
    }
}

/// Triangles drawn with one texture.
struct Surface {
    kind: Kind,
    texture: usize,
    /// Part of the index buffer.
    indices: Range<u32>,
}

/// A map or an item made like a map, with all its parts.
pub(crate) struct MapMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// Where the indices of the visible part of the world begin.
    world_start: u32,
    uniforms: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    texture_groups: Vec<wgpu::BindGroup>,
    /// Frames of each texture's animation, or just the texture itself. The
    /// second set is for the other state of buttons.
    animations: Vec<[Vec<usize>; 2]>,
    /// Per part of the map. Those of the world change with the camera.
    surfaces: Vec<Vec<Surface>>,
    /// First vertex per face, unless the face is invisible.
    faces: Vec<Option<u32>>,
    /// Middle of each part.
    middles: Vec<Vec3>,
    leaf: Option<usize>,
    pub has_sky_box: bool,
}

impl MapMesh {
    pub fn new(
        gpu: &Gpu,
        pipelines: &Pipelines,
        bsp: &Bsp,
        palette: &Palette,
        sky: Option<&SkyBox>,
    ) -> Result<Self, Error> {
        let world = bsp.entities.first().cloned().unwrap_or_default();
        let atlas = LightAtlas::new(bsp)?;
        let mut vertices = Vec::new();
        let faces: Vec<Option<u32>> = (0..bsp.faces.len())
            .map(|i| add_face(bsp, &atlas, &world, i, &mut vertices))
            .collect();
        if vertices.is_empty() {
            return Err(Error::new("the map has nothing to draw"));
        }

        let mut fixed_indices = Vec::new();
        let surfaces = bsp
            .models
            .iter()
            .enumerate()
            .map(|(i, model)| match i {
                0 => Vec::new(),
                _ => surfaces(bsp, &faces, model.faces.clone(), &mut fixed_indices),
            })
            .collect();
        let world_start = fixed_indices.len() as u32;
        let world_faces = bsp.models[0].faces.clone();
        let max_indices = fixed_indices.len()
            + bsp.faces[world_faces]
                .iter()
                .map(|face| 3 * face.vertices.len().saturating_sub(2))
                .sum::<usize>();

        let device = &gpu.device;
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("map vertices"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("map indices"),
            size: 4 * max_indices.max(1) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&indices, 0, bytemuck::cast_slice(&fixed_indices));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let light_view = Image {
            size: atlas.size,
            pixels: atlas.pixels,
        }
        .upload(gpu, false);
        let light_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("light"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let wall_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wall"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &pipelines.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&light_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&light_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&wall_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&pipelines.shadows.view),
                },
            ],
        });

        let sky_box = sky.map(|sides| Image::sky_box(sides).upload(gpu, false));
        let texture_groups = bsp
            .textures
            .iter()
            .map(|texture| {
                let kind = texture.as_ref().map(|t| Kind::of(&t.name));
                let views = match texture {
                    Some(_) if let (Some(Kind::Sky), Some(view)) = (kind, &sky_box) => {
                        [view.clone(), view.clone()]
                    }
                    Some(t) if kind == Some(Kind::Sky) => {
                        Image::sky(t, palette).map(|layer| layer.upload(gpu, false))
                    }
                    texture => {
                        let image = match texture {
                            Some(t) if kind == Some(Kind::Fence) => Image::fence(t, palette),
                            Some(t) => Image::wall(t, palette),
                            None => Image::missing(),
                        };
                        let view = image.upload(gpu, true);
                        [view.clone(), view]
                    }
                };
                pipelines.texture_group(gpu, [&views[0], &views[1]])
            })
            .collect();

        Ok(Self {
            vertices,
            indices,
            world_start,
            uniforms,
            frame_group,
            texture_groups,
            animations: animations(bsp),
            surfaces,
            faces,
            middles: bsp
                .models
                .iter()
                .map(|model| (Vec3(model.mins) + Vec3(model.maxs)) * 0.5)
                .collect(),
            leaf: None,
            has_sky_box: sky_box.is_some(),
        })
    }

    pub fn middle(&self, part: usize) -> Vec3 {
        self.middles.get(part).copied().unwrap_or(Vec3::ZERO)
    }

    pub fn set_uniforms(&self, queue: &wgpu::Queue, uniforms: &Uniforms) {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(uniforms));
    }

    /// Selects the part of the world that can be seen.
    pub fn prepare(&mut self, queue: &wgpu::Queue, bsp: &Bsp, camera: &Camera) {
        // The visible set only changes when the camera enters another leaf.
        let leaf = bsp.leaf_at(camera.position.0);
        if self.leaf == Some(leaf) {
            return;
        }
        self.leaf = Some(leaf);
        let mut visible = vec![false; self.faces.len()];
        match bsp.visible_leafs(leaf) {
            Some(leafs) => {
                for leaf in leafs {
                    for &face in &bsp.leaf_faces[bsp.leafs[leaf].faces.clone()] {
                        visible[face as usize] = true;
                    }
                }
            }
            None => visible.fill(true),
        }
        let world = bsp.models[0].faces.clone();
        self.set_world(queue, bsp, world.filter(|&face| visible[face]));
    }

    /// Selects everything, for items made like maps.
    pub fn show_all(&mut self, queue: &wgpu::Queue, bsp: &Bsp) {
        self.set_world(queue, bsp, bsp.models[0].faces.clone());
    }

    fn set_world(&mut self, queue: &wgpu::Queue, bsp: &Bsp, faces: impl Iterator<Item = usize>) {
        let mut indices = Vec::new();
        let mut world = surfaces(bsp, &self.faces, faces, &mut indices);
        for surface in &mut world {
            surface.indices.start += self.world_start;
            surface.indices.end += self.world_start;
        }
        self.surfaces[0] = world;
        let offset = 4 * u64::from(self.world_start);
        queue.write_buffer(&self.indices, offset, bytemuck::cast_slice(&indices));
    }

    /// Prepares drawing any number of parts.
    pub fn bind(&self, pass: &mut wgpu::RenderPass) {
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
    }

    /// Draws the surfaces of one kind. `pressed` shows the other state of
    /// buttons.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        model: usize,
        kind: Kind,
        instance: u32,
        pressed: bool,
        time: f64,
    ) {
        let step = (time * ANIMATION_RATE) as usize;
        for surface in &self.surfaces[model] {
            if surface.kind == kind {
                let frames = &self.animations[surface.texture][pressed as usize];
                let texture = frames[step % frames.len()];
                pass.set_bind_group(1, &self.texture_groups[texture], &[]);
                pass.draw_indexed(surface.indices.clone(), 0, instance..instance + 1);
            }
        }
    }
}

/// Groups faces by texture and appends their triangles to the indices.
fn surfaces(
    bsp: &Bsp,
    first_vertices: &[Option<u32>],
    faces: impl Iterator<Item = usize>,
    indices: &mut Vec<u32>,
) -> Vec<Surface> {
    let mut by_texture: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for i in faces {
        if let Some(first) = first_vertices[i] {
            let face = &bsp.faces[i];
            let triangles = by_texture.entry(face.texture).or_default();
            triangles.extend(fan(first, face.vertices.len()));
        }
    }
    by_texture
        .into_iter()
        .map(|(texture, triangles)| {
            let start = indices.len() as u32;
            indices.extend(triangles);
            Surface {
                kind: Kind::of(texture_name(bsp, texture)),
                texture,
                indices: start..indices.len() as u32,
            }
        })
        .collect()
}

fn texture_name(bsp: &Bsp, texture: usize) -> &str {
    bsp.textures[texture]
        .as_ref()
        .map_or("", |t| t.name.as_str())
}

/// Triangles of a convex outline.
fn fan(first: u32, len: usize) -> impl Iterator<Item = u32> {
    (2..len as u32).flat_map(move |i| [first, first + i - 1, first + i])
}

/// Returns the first vertex, or `None` for invisible faces.
fn add_face(
    bsp: &Bsp,
    atlas: &LightAtlas,
    world: &Entity,
    index: usize,
    vertices: &mut Vec<Vertex>,
) -> Option<u32> {
    let face = &bsp.faces[index];
    let name = texture_name(bsp, face.texture);
    if ["clip", "skip", "hint", "trigger"].contains(&name) {
        return None;
    }
    let alpha = match Kind::of(name) {
        Kind::Liquid => liquid_alpha(world, name),
        _ => 1.0,
    };
    let unlit = if bsp.lighting.is_empty() { 1.0 } else { 0.0 };
    let position = atlas.positions[index];
    let first = vertices.len() as u32;
    vertices.extend(face.vertices.iter().map(|&v| {
        let texel = texel(face, v);
        let mut vertex = Vertex {
            position: v,
            texel,
            light: [0.0; 2],
            light_step: unlit,
            alpha,
            styles: [NO_STYLE; 4],
        };
        if let (Some(corner), Some(light)) = (position, &face.light) {
            vertex.light = [0, 1].map(|i| {
                // Half a sample in, because samples sit at texel centers.
                corner[i] as f32 + (texel[i] - light.origin[i] as f32) / 16.0 + 0.5
            });
            vertex.light_step = light.size[0] as f32;
            vertex.styles = light.styles;
        }
        vertex
    }));
    Some(first)
}

fn texel(face: &Face, v: [f32; 3]) -> [f32; 2] {
    face.tex_vecs
        .map(|t| v[0] * t[0] + v[1] * t[1] + v[2] * t[2] + t[3])
}

fn liquid_alpha(world: &Entity, texture: &str) -> f32 {
    let key = if texture.starts_with("*lava") {
        "lavaalpha"
    } else if texture.starts_with("*slime") {
        "slimealpha"
    } else if texture.starts_with("*tele") {
        "telealpha"
    } else {
        "wateralpha"
    };
    world
        .number(key)
        .or_else(|| world.number(&format!("_{key}")))
        .map_or(1.0, |alpha| alpha.clamp(0.0, 1.0))
}

/// Textures named `+0name`, `+1name` and so on play in a loop. Those from
/// `+aname` on show a button that has been pressed.
fn animations(bsp: &Bsp) -> Vec<[Vec<usize>; 2]> {
    let split = |i: usize| {
        let mut chars = texture_name(bsp, i).strip_prefix('+')?.chars();
        let frame = chars.next()?;
        Some((frame, chars.as_str()))
    };
    (0..bsp.textures.len())
        .map(|i| {
            let Some((frame, base)) = split(i) else {
                return [vec![i], vec![i]];
            };
            let frames = |digits: bool| {
                let mut frames: Vec<(char, usize)> = (0..bsp.textures.len())
                    .filter_map(|j| Some((split(j)?, j)))
                    .filter(|((f, b), _)| *b == base && f.is_ascii_digit() == digits)
                    .map(|((f, _), j)| (f, j))
                    .collect();
                frames.sort_unstable();
                frames.into_iter().map(|(_, j)| j).collect::<Vec<_>>()
            };
            let own = frames(frame.is_ascii_digit());
            let other = frames(!frame.is_ascii_digit());
            let other = if other.is_empty() { own.clone() } else { other };
            [own, other]
        })
        .collect()
}
