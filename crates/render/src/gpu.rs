use std::fmt;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    fn from_gpu(e: impl fmt::Display) -> Self {
        Self(e.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "graphics: {}", self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub fn for_window(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
    ) -> Result<(Self, Target), Error> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window).map_err(Error::from_gpu)?;
        let (gpu, adapter) = Self::open(&instance, Some(&surface))?;
        let [width, height] = size.map(|n| n.max(1));
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| Error::new("the window cannot be drawn to"))?;
        config.format = config.format.remove_srgb_suffix();
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let target = Target::new(&gpu, [width, height], Output::Window { surface, config });
        Ok((gpu, target))
    }

    pub fn offscreen(size: [u32; 2]) -> Result<(Self, Target), Error> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let (gpu, _) = Self::open(&instance, None)?;
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let target = Target::new(&gpu, size, Output::Memory(texture));
        Ok((gpu, target))
    }

    pub fn wait(&self) -> Result<(), Error> {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(Error::from_gpu)?;
        Ok(())
    }

    fn open(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'static>>,
    ) -> Result<(Self, wgpu::Adapter), Error> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))
        .map_err(Error::from_gpu)?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(Error::from_gpu)?;
        Ok((Self { device, queue }, adapter))
    }
}

pub(crate) fn extent(size: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: 1,
    }
}

enum Output {
    Window {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    Memory(wgpu::Texture),
}

/// What gets drawn to, with its multisampled color and depth buffers.
pub(crate) struct Target {
    output: Output,
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

pub(crate) struct Acquired {
    view: wgpu::TextureView,
    surface_texture: Option<wgpu::SurfaceTexture>,
}

impl Acquired {
    pub fn present(self, queue: &wgpu::Queue) {
        if let Some(texture) = self.surface_texture {
            queue.present(texture);
        }
    }
}

impl Target {
    fn new(gpu: &Gpu, size: [u32; 2], output: Output) -> Self {
        let format = output.format();
        Self {
            output,
            size,
            color: attachment(gpu, size, format),
            depth: attachment(gpu, size, DEPTH_FORMAT),
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.output.format()
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn resize(&mut self, gpu: &Gpu, size: [u32; 2]) {
        let Output::Window { surface, config } = &mut self.output else {
            return;
        };
        if size.contains(&0) || size == self.size {
            return;
        }
        [config.width, config.height] = size;
        surface.configure(&gpu.device, config);
        self.size = size;
        self.color = attachment(gpu, size, config.format);
        self.depth = attachment(gpu, size, DEPTH_FORMAT);
    }

    /// Returns `None` when there is nothing to draw to, such as while hidden.
    pub fn acquire(&self, gpu: &Gpu) -> Result<Option<Acquired>, Error> {
        use wgpu::CurrentSurfaceTexture as Current;
        let (surface, config) = match &self.output {
            Output::Window { surface, config } => (surface, config),
            Output::Memory(texture) => {
                return Ok(Some(Acquired {
                    view: texture.create_view(&Default::default()),
                    surface_texture: None,
                }));
            }
        };
        match surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => Ok(Some(Acquired {
                view: texture.texture.create_view(&Default::default()),
                surface_texture: Some(texture),
            })),
            Current::Timeout | Current::Occluded => Ok(None),
            Current::Outdated => {
                surface.configure(&gpu.device, config);
                Ok(None)
            }
            Current::Lost => Err(Error::new("the window surface was lost")),
            Current::Validation => Err(Error::new("the window surface is misconfigured")),
        }
    }

    pub fn begin<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        output: &Acquired,
    ) -> wgpu::RenderPass<'e> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frame"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.color,
                depth_slice: None,
                resolve_target: Some(&output.view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }

    pub fn read_pixels(&self, gpu: &Gpu) -> Result<Vec<u8>, Error> {
        let Output::Memory(texture) = &self.output else {
            return Err(Error::new("only offscreen images can be read"));
        };
        let row = self.size[0] * 4;
        let padded_row = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screenshot"),
            size: u64::from(padded_row) * u64::from(self.size[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            extent(self.size),
        );
        gpu.queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = sender.send(result);
        });
        gpu.wait()?;
        receiver
            .recv()
            .map_err(Error::from_gpu)?
            .map_err(Error::from_gpu)?;
        let data = buffer.get_mapped_range(..).map_err(Error::from_gpu)?;
        Ok(data
            .chunks_exact(padded_row as usize)
            .flat_map(|padded| &padded[..row as usize])
            .copied()
            .collect())
    }
}

impl Output {
    fn format(&self) -> wgpu::TextureFormat {
        match self {
            Self::Window { config, .. } => config.format,
            Self::Memory(texture) => texture.format(),
        }
    }
}

fn attachment(gpu: &Gpu, size: [u32; 2], format: wgpu::TextureFormat) -> wgpu::TextureView {
    attachment_with(gpu, size, format, SAMPLES, wgpu::TextureUsages::empty())
}

pub(crate) fn attachment_with(
    gpu: &Gpu,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
    gpu.device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("attachment"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

pub(crate) fn multisample() -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count: SAMPLES,
        ..Default::default()
    }
}

pub(crate) fn no_depth_test() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::Always),
        ..depth_test()
    }
}

/// Depth is reversed: 1 at the near plane and 0 at infinity.
pub(crate) fn depth_test() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: Default::default(),
        bias: Default::default(),
    }
}
