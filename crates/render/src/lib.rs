//! Draws Quake maps with wgpu.
//!
//! Colors are blended without gamma correction, like the original did. The
//! textures and lightmaps were authored for that.

mod fog;
mod gpu;
mod instance;
mod lightmap;
mod map;
mod model;
mod normals;
mod overlay;
mod particles;
mod shadow;
mod sprite;
mod textures;

use bytemuck::{Pod, Zeroable};
use formats::{Bsp, ColorImage, Md5, Mdl, Palette, Sprite};
use pmove::{Vec3, angle_vectors};

pub use fog::Fog;
pub use gpu::Error;
use gpu::{Gpu, Target};
use instance::{Instance, InstanceBuffer};
use map::{Kind, MapMesh, Pipelines};
use model::{ModelMesh, Shape};
use overlay::Overlay;
pub use overlay::{PictureData, Quad};
pub use particles::Particle;
use particles::ParticleLayer;
use shadow::Area;
use sprite::SpriteMesh;

pub const NUM_LIGHT_STYLES: usize = 64;
/// Moving lights in one frame. The rest is left out.
pub const MAX_LIGHTS: usize = 32;

/// The surroundings of a map: right, left, back, front, up and down, all of the
/// same size.
pub type SkyBox = [ColorImage; 6];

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
    pub fog: Fog,
    /// Everything besides the world itself.
    pub entities: Vec<Entity>,
    pub lights: Vec<Light>,
    pub particles: Vec<Particle>,
    /// Pictures on top, the last one in front.
    pub overlay: Vec<Quad>,
    /// Horizontal field of view in degrees on a 4:3 screen. Wider screens show
    /// more at the sides.
    pub fov: f32,
    /// 1 is unchanged, less is brighter.
    pub gamma: f32,
    /// Shadows, relief and highlights that the original does not have.
    pub modern_light: bool,
}

/// A light that comes and goes, such as an explosion.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub position: Vec3,
    /// Its strength falls evenly to zero over this distance.
    pub radius: f32,
    pub color: [f32; 3],
}

/// Palette rows of a player's clothes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colors {
    pub shirt: u8,
    pub pants: u8,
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
    Md5 {
        model: &'a Md5,
        /// Turns around, like a weapon waiting to be picked up.
        rotates: bool,
    },
    Sprite(&'a Sprite),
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
    /// For player models.
    pub colors: Option<Colors>,
    /// The weapon that the player holds.
    pub in_hand: bool,
    /// 1 is solid, less lets things behind shine through.
    pub opacity: f32,
}

enum Mesh {
    None,
    Map(usize),
    Bsp(Box<MapMesh>),
    Mdl(ModelMesh),
    Sprite(SpriteMesh),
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
    gamma: f32,
    fog_color: [f32; 4],
    light_styles: [f32; NUM_LIGHT_STYLES],
    /// Position and radius.
    lights: [[f32; 4]; MAX_LIGHTS],
    light_colors: [[f32; 4]; MAX_LIGHTS],
    light_count: u32,
    modern_light: u32,
    padding: [u32; 2],
    shadow_area: Area,
}

pub struct Renderer {
    gpu: Gpu,
    target: Target,
    pipelines: Pipelines,
    model_pipeline: wgpu::RenderPipeline,
    clear_model_pipeline: wgpu::RenderPipeline,
    instances: InstanceBuffer,
    map: Option<MapMesh>,
    models: Vec<Mesh>,
    sprite_pipeline: wgpu::RenderPipeline,
    particles: ParticleLayer,
    overlay: Option<Overlay>,
    /// For skins that are made while playing.
    palette: Option<Palette>,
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
        let pipelines = Pipelines::new(&gpu, target.format());
        Self {
            model_pipeline: model::pipeline(&gpu, target.format(), &pipelines, None),
            clear_model_pipeline: model::pipeline(
                &gpu,
                target.format(),
                &pipelines,
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            sprite_pipeline: sprite::pipeline(&gpu, target.format(), &pipelines),
            particles: ParticleLayer::new(&gpu, target.format(), &pipelines),
            instances: InstanceBuffer::new(&gpu, 256),
            gpu,
            target,
            pipelines,
            models: Vec::new(),
            map: None,
            overlay: None,
            palette: None,
        }
    }

    /// Replaces the map and all models. Models come with their names. Without a
    /// sky box, clouds move over the sky.
    pub fn load_map(
        &mut self,
        bsp: &Bsp,
        palette: &Palette,
        models: &[(&str, Model)],
        sky: Option<&SkyBox>,
    ) -> Result<(), Error> {
        self.map = Some(MapMesh::new(&self.gpu, &self.pipelines, bsp, palette, sky)?);
        self.models = models
            .iter()
            .map(|(name, model)| self.mesh_of(name, model, palette))
            .collect::<Result<_, _>>()?;
        self.palette = Some(palette.clone());
        Ok(())
    }

    /// Adds a model with the next number.
    pub fn add_model(&mut self, name: &str, model: &Model) -> Result<(), Error> {
        let mesh = match &self.palette {
            Some(palette) => self.mesh_of(name, model, palette)?,
            None => Mesh::None,
        };
        self.models.push(mesh);
        Ok(())
    }

    fn mesh_of(&self, name: &str, model: &Model, palette: &Palette) -> Result<Mesh, Error> {
        let (gpu, pipelines) = (&self.gpu, &self.pipelines);
        Ok(match model {
            Model::None => Mesh::None,
            Model::Map(part) => Mesh::Map(*part),
            Model::Bsp(bsp) => {
                let mut mesh = MapMesh::new(gpu, pipelines, bsp, palette, None)?;
                mesh.show_all(&gpu.queue, bsp);
                Mesh::Bsp(Box::new(mesh))
            }
            Model::Mdl(mdl) => Mesh::Mdl(ModelMesh::new(
                gpu,
                pipelines,
                name,
                Shape::mdl(mdl),
                palette,
            )),
            Model::Md5 { model, rotates } => {
                let shape = Shape::md5(model, *rotates);
                Mesh::Mdl(ModelMesh::new(gpu, pipelines, name, shape, palette))
            }
            Model::Sprite(sprite) => Mesh::Sprite(SpriteMesh::new(gpu, pipelines, sprite, palette)),
        })
    }

    /// Removes the map, so that only pictures are drawn.
    pub fn unload_map(&mut self) {
        self.map = None;
        self.models.clear();
    }

    /// Sets the pictures that [`Quad`]s refer to.
    pub fn load_pictures(&mut self, pictures: &[PictureData]) -> Result<(), Error> {
        self.overlay = Some(Overlay::new(&self.gpu, self.target.format(), pictures)?);
        Ok(())
    }

    pub fn size(&self) -> [u32; 2] {
        self.target.size()
    }

    pub fn resize(&mut self, size: [u32; 2]) {
        self.target.resize(&self.gpu, size);
    }

    /// `bsp` is the map from [`Renderer::load_map`]. Without it, only the
    /// overlay is drawn.
    pub fn draw(&mut self, bsp: Option<&Bsp>, frame: &Frame) -> Result<(), Error> {
        let Some(output) = self.target.acquire(&self.gpu)? else {
            return Ok(());
        };
        if let Some(bsp) = bsp {
            self.prepare(bsp, frame);
        }
        if let Some(overlay) = &mut self.overlay {
            overlay.prepare(&self.gpu.queue, &frame.overlay, self.target.size());
        }
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if bsp.is_some() && frame.modern_light {
            self.draw_shadows(&mut encoder, frame);
        }
        {
            let mut pass = self.target.begin(&mut encoder, &output);
            if let (Some(map), Some(_)) = (&self.map, bsp) {
                self.draw_scene(&mut pass, map, frame);
            }
            if let Some(overlay) = &self.overlay {
                overlay.draw(&mut pass);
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
            let uniforms = uniforms(frame, self.target.size());
            map.prepare(queue, bsp, &frame.camera);
            map.set_uniforms(queue, &uniforms);
            self.pipelines.shadows.prepare(queue, uniforms.shadow_area);
            for model in &self.models {
                if let Mesh::Bsp(mesh) = model {
                    mesh.set_uniforms(queue, &uniforms);
                }
            }
        }
        self.particles.prepare(queue, &frame.particles);
        if let Some(palette) = &self.palette {
            for entity in &frame.entities {
                if let Some(Mesh::Mdl(mesh)) = self.models.get_mut(entity.model) {
                    mesh.prepare(&self.gpu, &self.pipelines, entity, palette);
                }
            }
        }

        // The world is the first instance, entities follow in their order.
        let mut instances = vec![Instance::at_origin()];
        instances.extend(frame.entities.iter().map(|entity| match self.mesh(entity) {
            Mesh::Mdl(mesh) => mesh.instance(entity, bsp, frame),
            Mesh::Sprite(mesh) => mesh.instance(entity, &frame.camera),
            _ => {
                // Map parts pitch the other way than models.
                let mut angles = entity.angles;
                angles[0] = -angles[0];
                Instance {
                    opacity: entity.opacity,
                    ..Instance::new(entity.origin, angles)
                }
            }
        }));
        self.instances.write(&self.gpu, &instances);
    }

    fn draw_shadows(&self, encoder: &mut wgpu::CommandEncoder, frame: &Frame) {
        let shadows = &self.pipelines.shadows;
        let mut pass = shadows.begin(encoder, self.instances.slice());
        for (instance, entity) in (1..).zip(&frame.entities) {
            if let Mesh::Mdl(mesh) = self.mesh(entity)
                && mesh.has_shadow()
                && !entity.in_hand
                && entity.opacity == 1.0
            {
                mesh.draw_shape(&mut pass, entity, instance, frame.time);
            }
        }
    }

    fn draw_scene(&self, pass: &mut wgpu::RenderPass, map: &MapMesh, frame: &Frame) {
        let time = frame.time;
        let entities = || {
            let all = (1..).zip(&frame.entities);
            all.filter(|(_, entity)| entity.opacity == 1.0)
        };
        for kind in [Kind::Wall, Kind::Fence, Kind::Sky, Kind::Liquid] {
            pass.set_pipeline(self.pipelines.of(kind, map.has_sky_box));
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
                pass.set_pipeline(&self.sprite_pipeline);
                pass.set_vertex_buffer(1, self.instances.slice());
                for (instance, entity) in entities() {
                    if let Mesh::Sprite(mesh) = self.mesh(entity) {
                        mesh.draw(pass, entity, instance, time);
                    }
                }
                self.particles.draw(pass);
            }
        }
        self.draw_clear(pass, map, frame);
    }

    /// Entities that can be seen through, the farthest first.
    fn draw_clear(&self, pass: &mut wgpu::RenderPass, map: &MapMesh, frame: &Frame) {
        let time = frame.time;
        let all = (1..).zip(&frame.entities);
        let mut clear: Vec<_> = all
            .filter(|(_, entity)| entity.opacity > 0.0 && entity.opacity < 1.0)
            .map(|(instance, entity)| (self.distance(map, entity, frame), instance, entity))
            .collect();
        clear.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, instance, entity) in clear {
            match self.mesh(entity) {
                Mesh::Mdl(mesh) => {
                    pass.set_pipeline(&self.clear_model_pipeline);
                    map.bind(pass);
                    pass.set_vertex_buffer(3, self.instances.slice());
                    mesh.draw(pass, entity, instance, time);
                }
                Mesh::Map(part) => {
                    for kind in [Kind::Wall, Kind::Fence, Kind::Liquid] {
                        let Some(pipeline) = self.pipelines.clear(kind) else {
                            continue;
                        };
                        pass.set_pipeline(pipeline);
                        map.bind(pass);
                        pass.set_vertex_buffer(1, self.instances.slice());
                        map.draw(pass, *part, kind, instance, entity.frame != 0, time);
                    }
                }
                Mesh::Bsp(mesh) => {
                    if let Some(pipeline) = self.pipelines.clear(Kind::Wall) {
                        pass.set_pipeline(pipeline);
                        mesh.bind(pass);
                        pass.set_vertex_buffer(1, self.instances.slice());
                        mesh.draw(pass, 0, Kind::Wall, instance, false, time);
                    }
                }
                Mesh::None | Mesh::Sprite(_) => {}
            }
        }
    }

    fn distance(&self, map: &MapMesh, entity: &Entity, frame: &Frame) -> f32 {
        // Parts of the map keep their place in it, so their origin is zero.
        let middle = match self.mesh(entity) {
            Mesh::Map(part) => map.middle(*part),
            _ => Vec3::ZERO,
        };
        (entity.origin + middle - frame.camera.position).length()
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

fn uniforms(frame: &Frame, size: [u32; 2]) -> Uniforms {
    let (forward, right) = angle_vectors(frame.camera.angles);
    let up = right.cross(forward);
    let aspect = size[0] as f32 / size[1] as f32;
    let focal_length = 4.0 / 3.0 / (frame.fov.clamp(10.0, 170.0) / 2.0).to_radians().tan();
    let fog = &frame.fog;
    let mut lights = [[0.0; 4]; MAX_LIGHTS];
    let mut light_colors = lights;
    for (i, light) in frame.lights.iter().take(MAX_LIGHTS).enumerate() {
        let ([x, y, z], [r, g, b]) = (light.position.0, light.color);
        lights[i] = [x, y, z, light.radius];
        light_colors[i] = [r, g, b, 0.0];
    }
    Uniforms {
        position: frame.camera.position.0,
        time: frame.time as f32,
        forward: forward.0,
        fog_density: fog.density / 64.0,
        right: (right * (focal_length / aspect)).0,
        sky_fog: if fog.density > 0.0 { fog.sky } else { 0.0 },
        up: (up * focal_length).0,
        gamma: frame.gamma,
        fog_color: [fog.color[0], fog.color[1], fog.color[2], 1.0],
        light_styles: frame.light_styles,
        lights,
        light_colors,
        light_count: frame.lights.len().min(MAX_LIGHTS) as u32,
        modern_light: frame.modern_light.into(),
        padding: [0; 2],
        shadow_area: Area::around(frame.camera.position),
    }
}
