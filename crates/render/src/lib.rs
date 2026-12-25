//! Draws Quake maps with wgpu.
//!
//! Colors are blended without gamma correction, like the original did. The
//! textures and lightmaps were authored for that.

mod gpu;
mod instance;
mod lightmap;
mod map;
mod model;
mod normals;
mod text;
mod textures;

use bytemuck::{Pod, Zeroable};
use formats::{Bsp, Mdl, Palette};
use pmove::{Vec3, angle_vectors};

pub use gpu::Error;
use gpu::{Gpu, Target};
use instance::{Instance, InstanceBuffer};
use map::{Kind, MapMesh, Pipelines};
use model::ModelMesh;
use text::TextLayer;
pub use text::{Place, Text};

pub const NUM_LIGHT_STYLES: usize = 64;

pub struct Camera {
    pub position: Vec3,
    /// Pitch, yaw and roll in degrees.
    pub angles: Vec3,
}

pub struct Frame {
    pub camera: Camera,
    /// Seconds, drives all animation.
    pub time: f64,
    /// Brightness per light style, 1 is normal.
    pub light_styles: [f32; NUM_LIGHT_STYLES],
    /// Everything besides the world itself.
    pub entities: Vec<Entity>,
    pub texts: Vec<Text>,
}

/// Something that can be placed in the world.
pub enum Model<'a> {
    /// Not drawn.
    None,
    /// A part of the map, such as a door.
    Map(usize),
    /// An item made like a map, such as a box of ammo.
    Bsp(&'a Bsp),
    Mdl(&'a Mdl),
}

#[derive(Clone, Debug)]
pub struct Entity {
    /// Index into the models given to [`Renderer::load_map`].
    pub model: usize,
    pub origin: Vec3,
    pub angles: Vec3,
    pub frame: usize,
    pub previous_frame: usize,
    /// Progress from the previous frame, from 0 to 1.
    pub blend: f32,
    pub skin: usize,
    /// The weapon that the player holds.
    pub in_hand: bool,
}

enum Mesh {
    None,
    Map(usize),
    Bsp(Box<MapMesh>),
    Mdl(ModelMesh),
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Uniforms {
    position: [f32; 3],
    time: f32,
    forward: [f32; 3],
    fog_density: f32,
    /// Scaled so that the projection only has to divide by depth.
    right: [f32; 3],
    sky_fog: f32,
    up: [f32; 3],
    padding: f32,
    fog_color: [f32; 4],
    light_styles: [f32; NUM_LIGHT_STYLES],
}

pub struct Renderer {
    gpu: Gpu,
    target: Target,
    pipelines: Pipelines,
    model_pipeline: wgpu::RenderPipeline,
    instances: InstanceBuffer,
    map: Option<MapMesh>,
    models: Vec<Mesh>,
    text: Option<TextLayer>,
}

impl Renderer {
    pub fn for_window(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
    ) -> Result<Self, Error> {
        let (gpu, target) = Gpu::for_window(window, size)?;
        Ok(Self::new(gpu, target))
    }

    /// Renders to memory, see [`Renderer::read_pixels`].
    pub fn offscreen(size: [u32; 2]) -> Result<Self, Error> {
        let (gpu, target) = Gpu::offscreen(size)?;
        Ok(Self::new(gpu, target))
    }

    fn new(gpu: Gpu, target: Target) -> Self {
        let pipelines = Pipelines::new(&gpu.device, target.format());
        Self {
            model_pipeline: model::pipeline(&gpu, target.format(), &pipelines),
            instances: InstanceBuffer::new(&gpu, 256),
            gpu,
            target,
            pipelines,
            models: Vec::new(),
            map: None,
            text: None,
        }
    }

    /// Replaces the map and all models. Models come with their names.
    pub fn load_map(
        &mut self,
        bsp: &Bsp,
        palette: &Palette,
        models: &[(&str, Model)],
    ) -> Result<(), Error> {
        let map_mesh = |bsp| MapMesh::new(&self.gpu, &self.pipelines, bsp, palette);
        self.map = Some(map_mesh(bsp)?);
        self.models = models
            .iter()
            .map(|(name, model)| {
                Ok(match model {
                    Model::None => Mesh::None,
                    Model::Map(part) => Mesh::Map(*part),
                    Model::Bsp(bsp) => {
                        let mut mesh = map_mesh(bsp)?;
                        mesh.show_all(&self.gpu.queue, bsp);
                        Mesh::Bsp(Box::new(mesh))
                    }
                    Model::Mdl(mdl) => Mesh::Mdl(ModelMesh::new(
                        &self.gpu,
                        &self.pipelines,
                        name,
                        mdl,
                        palette,
                    )),
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(())
    }

    /// `font` is the `conchars` lump of `gfx.wad`. Without it, no text shows.
    pub fn load_font(&mut self, font: &[u8], palette: &Palette) -> Result<(), Error> {
        self.text = Some(TextLayer::new(
            &self.gpu,
            self.target.format(),
            font,
            palette,
        )?);
        Ok(())
    }

    pub fn resize(&mut self, size: [u32; 2]) {
        self.target.resize(&self.gpu, size);
    }

    pub fn draw(&mut self, bsp: &Bsp, frame: &Frame) -> Result<(), Error> {
        let Some(output) = self.target.acquire(&self.gpu)? else {
            return Ok(());
        };
        self.prepare(bsp, frame);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = self.target.begin(&mut encoder, &output);
            if let Some(map) = &self.map {
                self.draw_scene(&mut pass, map, frame);
            }
            if let Some(text) = &self.text {
                text.draw(&mut pass);
            }
        }
        self.gpu.queue.submit([encoder.finish()]);
        output.present(&self.gpu.queue);
        Ok(())
    }

    fn mesh(&self, entity: &Entity) -> &Mesh {
        self.models.get(entity.model).unwrap_or(&Mesh::None)
    }

    fn prepare(&mut self, bsp: &Bsp, frame: &Frame) {
        let queue = &self.gpu.queue;
        if let Some(map) = &mut self.map {
            let uniforms = uniforms(frame, map, self.target.size());
            map.prepare(queue, bsp, &frame.camera);
            map.set_uniforms(queue, &uniforms);
            for model in &self.models {
                if let Mesh::Bsp(mesh) = model {
                    mesh.set_uniforms(queue, &uniforms);
                }
            }
        }
        if let Some(text) = &mut self.text {
            text.prepare(queue, &frame.texts, self.target.size());
        }

        // The world is the first instance, entities follow in their order.
        let mut instances = vec![Instance::at_origin()];
        instances.extend(frame.entities.iter().map(|entity| match self.mesh(entity) {
            Mesh::Mdl(mesh) => mesh.instance(entity, bsp, &frame.light_styles, frame.time),
            _ => {
                // Map parts pitch the other way than models.
                let mut angles = entity.angles;
                angles[0] = -angles[0];
                Instance::new(entity.origin, angles)
            }
        }));
        self.instances.write(&self.gpu, &instances);
    }

    fn draw_scene(&self, pass: &mut wgpu::RenderPass, map: &MapMesh, frame: &Frame) {
        let time = frame.time;
        let entities = || (1..).zip(&frame.entities);
        for kind in [Kind::Wall, Kind::Sky, Kind::Liquid] {
            pass.set_pipeline(self.pipelines.of(kind));
            pass.set_vertex_buffer(1, self.instances.slice());
            map.bind(pass);
            map.draw(pass, 0, kind, 0, false, time);
            for (instance, entity) in entities() {
                if let Mesh::Map(part) = self.mesh(entity) {
                    map.draw(pass, *part, kind, instance, entity.frame != 0, time);
                }
            }
            for (instance, entity) in entities() {
                if let Mesh::Bsp(mesh) = self.mesh(entity) {
                    mesh.bind(pass);
                    mesh.draw(pass, 0, kind, instance, false, time);
                }
            }
            if kind == Kind::Sky {
                pass.set_pipeline(&self.model_pipeline);
                map.bind(pass);
                pass.set_vertex_buffer(3, self.instances.slice());
                for (instance, entity) in entities() {
                    if let Mesh::Mdl(mesh) = self.mesh(entity) {
                        mesh.draw(pass, entity, instance, time);
                    }
                }
            }
        }
    }

    /// Blocks until the GPU has finished all submitted frames.
    pub fn wait(&self) -> Result<(), Error> {
        self.gpu.wait()
    }

    /// Waits for the GPU and returns the last offscreen image as RGBA rows.
    pub fn read_pixels(&self) -> Result<Vec<u8>, Error> {
        self.target.read_pixels(&self.gpu)
    }
}

/// 90 degrees across a 4:3 screen, extended sideways on wider ones.
const FOCAL_LENGTH: f32 = 4.0 / 3.0;

fn uniforms(frame: &Frame, map: &MapMesh, size: [u32; 2]) -> Uniforms {
    let (forward, right) = angle_vectors(frame.camera.angles);
    let up = right.cross(forward);
    let aspect = size[0] as f32 / size[1] as f32;
    let fog = map.fog();
    Uniforms {
        position: frame.camera.position.0,
        time: frame.time as f32,
        forward: forward.0,
        fog_density: fog.density,
        right: (right * (FOCAL_LENGTH / aspect)).0,
        sky_fog: fog.sky,
        up: (up * FOCAL_LENGTH).0,
        padding: 0.0,
        fog_color: [fog.color[0], fog.color[1], fog.color[2], 1.0],
        light_styles: frame.light_styles,
    }
}
