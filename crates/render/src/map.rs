use bytemuck::{Pod, Zeroable};
use formats::Palette;
use formats::bsp::{Bsp, Face};
use formats::entities::Entity;
use pmove::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::{Gpu, depth_test, multisample};
use crate::lightmap::LightAtlas;
use crate::textures::Image;
use crate::{Error, Frame, Uniforms};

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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Wall,
    Sky,
    /// Last, because it blends with what is behind.
    Liquid,
}

impl Kind {
    fn of(texture: &str) -> Self {
        if texture.starts_with('*') {
            Self::Liquid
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
    wall: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    liquid: wgpu::RenderPipeline,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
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
            ],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[entry(0, fragment, image), entry(1, fragment, image)],
        });

        let module = device.create_shader_module(wgpu::include_wgsl!("map.wgsl"));
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("map"),
            bind_group_layouts: &[Some(&frame_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point: &str, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &VERTEX_ATTRIBUTES,
                    })],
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
        let wall = pipeline("wall", None);
        let sky = pipeline("sky", None);
        let liquid = pipeline("liquid", Some(wgpu::BlendState::ALPHA_BLENDING));
        Self {
            wall,
            sky,
            liquid,
            frame_layout,
            texture_layout,
        }
    }
}

pub(crate) struct Fog {
    pub color: [f32; 3],
    pub density: f32,
    pub sky: f32,
}

impl Fog {
    /// `"fog" "density red green blue"`, as other engines read it.
    fn new(world: &Entity) -> Self {
        let mut values = world
            .get("fog")
            .or(world.get("_fog"))
            .unwrap_or("")
            .split_whitespace()
            .map(|n| n.parse::<f32>().unwrap_or(0.0));
        let density = values.next().unwrap_or(0.0).max(0.0);
        let color = std::array::from_fn(|_| values.next().unwrap_or(0.3));
        let sky = if density > 0.0 {
            world
                .number("skyfog")
                .or(world.number("_skyfog"))
                .unwrap_or(0.5)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            color,
            density: density / 64.0,
            sky,
        }
    }
}

/// Faces drawn with one texture.
struct Batch {
    kind: Kind,
    texture: usize,
    /// Triangles of faces that are always drawn.
    fixed: Vec<u32>,
    /// Part of the index buffer to draw at the moment.
    indices: std::ops::Range<u32>,
}

pub(crate) struct MapMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    texture_groups: Vec<wgpu::BindGroup>,
    /// Frames of each texture's animation, or just the texture itself.
    animations: Vec<Vec<usize>>,
    batches: Vec<Batch>,
    /// Batch and first vertex per world face.
    faces: Vec<Option<(usize, u32)>>,
    leaf: Option<usize>,
    fog: Fog,
}

impl MapMesh {
    pub fn new(
        gpu: &Gpu,
        pipelines: &Pipelines,
        bsp: &Bsp,
        palette: &Palette,
        models: &[(usize, Vec3)],
    ) -> Result<Self, Error> {
        let world = bsp.entities.first().cloned().unwrap_or_default();
        let atlas = LightAtlas::new(bsp)?;

        let mut builder = MeshBuilder {
            bsp,
            atlas: &atlas,
            world: &world,
            vertices: Vec::new(),
            batches: Vec::new(),
            batch_of_texture: vec![None; bsp.textures.len()],
        };
        let mut faces = vec![None; bsp.faces.len()];
        for i in bsp.models[0].faces.clone() {
            faces[i] = builder.add(i, Vec3::ZERO);
        }
        for &(model, origin) in models {
            for i in bsp.models[model].faces.clone() {
                if let Some((batch, first)) = builder.add(i, origin) {
                    let triangles = fan(first, bsp.faces[i].vertices.len());
                    builder.batches[batch].fixed.extend(triangles);
                }
            }
        }
        let MeshBuilder {
            vertices, batches, ..
        } = builder;
        if vertices.is_empty() {
            return Err(Error::new("the map has nothing to draw"));
        }

        let device = &gpu.device;
        let max_indices: usize = batches.iter().map(|b| b.fixed.len()).sum::<usize>()
            + bsp.models[0]
                .faces
                .clone()
                .map(|i| 3 * bsp.faces[i].vertices.len().saturating_sub(2))
                .sum::<usize>();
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
            ],
        });

        let texture_groups = bsp
            .textures
            .iter()
            .map(|texture| {
                let views = match texture {
                    Some(t) if Kind::of(&t.name) == Kind::Sky => {
                        Image::sky(t, palette).map(|layer| layer.upload(gpu, false))
                    }
                    texture => {
                        let image = texture
                            .as_ref()
                            .map_or_else(Image::missing, |t| Image::wall(t, palette));
                        let view = image.upload(gpu, true);
                        [view.clone(), view]
                    }
                };
                let entries = [0, 1].map(|i| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: wgpu::BindingResource::TextureView(&views[i]),
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("texture"),
                    layout: &pipelines.texture_layout,
                    entries: &entries,
                })
            })
            .collect();

        Ok(Self {
            vertices,
            indices,
            uniforms,
            frame_group,
            texture_groups,
            animations: animations(bsp),
            batches,
            faces,
            leaf: None,
            fog: Fog::new(&world),
        })
    }

    pub fn fog(&self) -> &Fog {
        &self.fog
    }

    pub fn prepare(&mut self, queue: &wgpu::Queue, bsp: &Bsp, frame: &Frame, uniforms: &Uniforms) {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(uniforms));

        // The visible set only changes when the camera enters another leaf.
        let leaf = bsp.leaf_at(frame.camera.position.0);
        if self.leaf == Some(leaf) {
            return;
        }
        self.leaf = Some(leaf);
        let indices = self.visible_triangles(bsp, leaf);
        queue.write_buffer(&self.indices, 0, bytemuck::cast_slice(&indices));
    }

    fn visible_triangles(&mut self, bsp: &Bsp, leaf: usize) -> Vec<u32> {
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

        let mut per_batch: Vec<Vec<u32>> = self.batches.iter().map(|b| b.fixed.clone()).collect();
        for (i, placed) in self.faces.iter().enumerate() {
            if let Some((batch, first)) = *placed
                && visible[i]
            {
                per_batch[batch].extend(fan(first, bsp.faces[i].vertices.len()));
            }
        }
        let mut indices = Vec::new();
        for (batch, triangles) in self.batches.iter_mut().zip(per_batch) {
            let start = indices.len() as u32;
            indices.extend(triangles);
            batch.indices = start..indices.len() as u32;
        }
        indices
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass, pipelines: &Pipelines, time: f64) {
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        let step = (time * ANIMATION_RATE) as usize;
        for (kind, pipeline) in [
            (Kind::Wall, &pipelines.wall),
            (Kind::Sky, &pipelines.sky),
            (Kind::Liquid, &pipelines.liquid),
        ] {
            pass.set_pipeline(pipeline);
            for batch in &self.batches {
                if batch.kind == kind && !batch.indices.is_empty() {
                    let frames = &self.animations[batch.texture];
                    let texture = frames[step % frames.len()];
                    pass.set_bind_group(1, &self.texture_groups[texture], &[]);
                    pass.draw_indexed(batch.indices.clone(), 0, 0..1);
                }
            }
        }
    }
}

/// Triangles of a convex outline.
fn fan(first: u32, len: usize) -> impl Iterator<Item = u32> {
    (2..len as u32).flat_map(move |i| [first, first + i - 1, first + i])
}

struct MeshBuilder<'a> {
    bsp: &'a Bsp,
    atlas: &'a LightAtlas,
    world: &'a Entity,
    vertices: Vec<Vertex>,
    batches: Vec<Batch>,
    batch_of_texture: Vec<Option<usize>>,
}

impl MeshBuilder<'_> {
    /// Returns the batch and first vertex, or `None` for invisible faces.
    fn add(&mut self, index: usize, origin: Vec3) -> Option<(usize, u32)> {
        let face = &self.bsp.faces[index];
        let name = self.bsp.textures[face.texture]
            .as_ref()
            .map_or("", |t| t.name.as_str());
        if ["clip", "skip", "hint", "trigger"].contains(&name) {
            return None;
        }
        let kind = Kind::of(name);
        let alpha = match kind {
            Kind::Liquid => liquid_alpha(self.world, name),
            _ => 1.0,
        };

        let batch = *self.batch_of_texture[face.texture].get_or_insert_with(|| {
            self.batches.push(Batch {
                kind,
                texture: face.texture,
                fixed: Vec::new(),
                indices: 0..0,
            });
            self.batches.len() - 1
        });
        let first = self.vertices.len() as u32;
        let unlit = self.unlit_brightness();
        let position = self.atlas.positions[index];
        self.vertices.extend(face.vertices.iter().map(|&v| {
            let texel = texel(face, v);
            let mut vertex = Vertex {
                position: (Vec3(v) + origin).0,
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
        Some((batch, first))
    }

    fn unlit_brightness(&self) -> f32 {
        if self.bsp.lighting.is_empty() {
            1.0
        } else {
            0.0
        }
    }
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

/// Textures named `+0name`, `+1name` and so on play in a loop.
fn animations(bsp: &Bsp) -> Vec<Vec<usize>> {
    let name = |i: usize| bsp.textures[i].as_ref().map_or("", |t| t.name.as_str());
    (0..bsp.textures.len())
        .map(|i| {
            let split = |name: &str| {
                let mut chars = name.strip_prefix('+')?.chars();
                let frame = chars.next()?;
                Some((frame, chars.as_str().to_owned()))
            };
            let Some((frame, base)) = split(name(i)) else {
                return vec![i];
            };
            // Frames a to j are the second state of buttons.
            let mut frames: Vec<(char, usize)> = (0..bsp.textures.len())
                .filter_map(|j| Some((split(name(j))?, j)))
                .filter(|((f, b), _)| *b == base && f.is_ascii_digit() == frame.is_ascii_digit())
                .map(|((f, _), j)| (f, j))
                .collect();
            frames.sort_unstable();
            frames.into_iter().map(|(_, j)| j).collect()
        })
        .collect()
}
