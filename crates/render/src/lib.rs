//! Draws Quake maps with wgpu.
//!
//! Colors are blended without gamma correction, like the original did. The
//! textures and lightmaps were authored for that.

mod gpu;
mod lightmap;
mod map;
mod text;
mod textures;

use bytemuck::{Pod, Zeroable};
use pmove::{Vec3, angle_vectors};

pub use gpu::Error;
use gpu::{Gpu, Target};
use map::{MapMesh, Pipelines};
use text::TextLayer;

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
    /// A line shown near the bottom of the screen.
    pub text: String,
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
    map: Option<MapMesh>,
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
            gpu,
            target,
            pipelines,
            map: None,
            text: None,
        }
    }

    /// `models` lists the brush models to draw besides the world, with their
    /// positions.
    pub fn load_map(
        &mut self,
        bsp: &formats::Bsp,
        palette: &formats::Palette,
        models: &[(usize, Vec3)],
    ) -> Result<(), Error> {
        self.map = Some(MapMesh::new(
            &self.gpu,
            &self.pipelines,
            bsp,
            palette,
            models,
        )?);
        Ok(())
    }

    /// `font` is the `conchars` lump of `gfx.wad`. Without it, no text shows.
    pub fn load_font(&mut self, font: &[u8], palette: &formats::Palette) -> Result<(), Error> {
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

    pub fn draw(&mut self, bsp: &formats::Bsp, frame: &Frame) -> Result<(), Error> {
        let Some(output) = self.target.acquire(&self.gpu)? else {
            return Ok(());
        };
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = self.target.begin(&mut encoder, &output);
            if let Some(map) = &mut self.map {
                let uniforms = uniforms(frame, map, self.target.size());
                map.prepare(&self.gpu.queue, bsp, frame, &uniforms);
                map.draw(&mut pass, &self.pipelines, frame.time);
            }
            if let Some(text) = &mut self.text {
                text.prepare(&self.gpu.queue, &frame.text, self.target.size());
                text.draw(&mut pass);
            }
        }
        self.gpu.queue.submit([encoder.finish()]);
        output.present(&self.gpu.queue);
        Ok(())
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
