mod app;
mod game;
mod level;
mod options;
mod view;

use std::error::Error;
use std::fs::File;
use std::path::Path;
use std::process::ExitCode;

use formats::{Bsp, GameFiles, Palette};

use game::Game;
use level::Level;
use options::Options;
use render::Renderer;

/// Everything the renderer needs besides the map.
struct Assets {
    palette: Palette,
    font: Vec<u8>,
}

impl Assets {
    fn load(&self, renderer: &mut Renderer, level: &Level) -> Result<(), render::Error> {
        renderer.load_font(&self.font, &self.palette)?;
        renderer.load_map(&level.bsp, &self.palette, &level.visible_models())
    }
}

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{}", options::USAGE);
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{message}\n\n{}", options::USAGE);
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("arquake: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let dir = options.game_dir();
    let files = GameFiles::open(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let palette = Palette::parse(&files.read("gfx/palette.lmp")?)?;
    let bsp = load_map(&files, &options.map)?;
    let level = Level::new(bsp);
    let wad = files.read("gfx.wad")?;
    let assets = Assets {
        palette,
        font: formats::wad_lump(&wad, "conchars")?.to_vec(),
    };

    match &options.screenshot {
        Some(path) => screenshot(path, &level, &assets, options),
        None => app::run(Game::new(level), assets, options),
    }
}

fn load_map(files: &GameFiles, map: &str) -> Result<Bsp, Box<dyn Error>> {
    let data = files.read(&format!("maps/{map}.bsp"))?;
    let lit = files.read(&format!("maps/{map}.lit")).ok();
    let bsp = Bsp::parse(&data, lit.as_deref()).or_else(|e| {
        // Colored light is optional, so a stale file should not block the map.
        let plain = Bsp::parse(&data, None)?;
        eprintln!("ignoring colored light: {e}");
        Ok::<_, formats::Error>(plain)
    });
    Ok(bsp.map_err(|e| format!("{map}: {e}"))?)
}

fn screenshot(
    path: &Path,
    level: &Level,
    assets: &Assets,
    options: &Options,
) -> Result<(), Box<dyn Error>> {
    const SIZE: [u32; 2] = [1440, 900];
    let mut renderer = Renderer::offscreen(SIZE)?;
    assets.load(&mut renderer, level)?;
    let time = 1.0;
    renderer.draw(
        &level.bsp,
        &render::Frame {
            camera: options.camera(level),
            time,
            light_styles: level.light_styles(time),
            text: level.title().into(),
        },
    )?;
    let mut encoder = png::Encoder::new(File::create(path)?, SIZE[0], SIZE[1]);
    encoder.set_color(png::ColorType::Rgb);
    let pixels = renderer.read_pixels()?;
    let rgb: Vec<u8> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
