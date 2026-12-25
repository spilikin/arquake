mod app;
mod entities;
mod game;
mod level;
mod messages;
mod options;
mod view;

use std::error::Error;
use std::fs::File;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Instant;

use formats::GameFiles;
use pmove::Vec3;

use game::{Game, Input};
use level::Library;
use options::Options;
use render::Renderer;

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
    let library = Library::new(files, options.skill, options.deathmatch)?;
    let game = Game::new(library, &options.map)?;
    if options.benchmark {
        return benchmark(game);
    }
    match &options.screenshot {
        Some(path) => screenshot(path, game, options),
        None => app::run(game, options),
    }
}

/// Measures drawing at native laptop resolution, from the positions of all
/// monsters and places to start.
fn benchmark(mut game: Game) -> Result<(), Box<dyn Error>> {
    const SIZE: [u32; 2] = [3456, 2234];
    const FRAMES: usize = 600;
    let mut renderer = Renderer::offscreen(SIZE)?;
    let start = Instant::now();
    game.library().show(game.server(), &mut renderer)?;
    renderer.wait()?;
    println!("loaded in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);

    let map = Rc::clone(game.server().map());
    let positions: Vec<Vec3> = map
        .entities
        .iter()
        .filter(|e| e.class().starts_with("info_") || e.class().starts_with("monster_"))
        .filter_map(|e| e.vector("origin").map(Vec3))
        .collect();
    let (mut game_times, mut draw_times) = (Vec::new(), Vec::new());
    for i in 0..FRAMES {
        let start = Instant::now();
        let mut frame = game.advance(1.0 / 60.0, Input::default())?;
        game_times.push(start.elapsed().as_secs_f64() * 1000.0);
        frame.camera.position = positions[i % positions.len()] + Vec3::new(0.0, 0.0, 22.0);
        frame.camera.angles = Vec3::new(0.0, i as f32 * 47.0, 0.0);
        let start = Instant::now();
        renderer.draw(&map, &frame)?;
        renderer.wait()?;
        draw_times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    for (name, mut times) in [("game", game_times), ("drawing", draw_times)] {
        times.sort_by(f64::total_cmp);
        let at = |share: f64| times[(share * (times.len() - 1) as f64) as usize];
        println!(
            "{name}: median {:.2} ms, 99% {:.2} ms, worst {:.2} ms",
            at(0.5),
            at(0.99),
            at(1.0)
        );
    }
    Ok(())
}

/// Shows the level as it looks one second after its start.
fn screenshot(path: &Path, mut game: Game, options: &Options) -> Result<(), Box<dyn Error>> {
    const SIZE: [u32; 2] = [1440, 900];
    const STEP: f64 = 0.05;
    const STEPS: usize = 20;
    let mut frame = game.advance(0.0, Input::default())?;
    for _ in 0..STEPS {
        frame = game.advance(STEP, Input::default())?;
    }
    options.place_camera(&mut frame.camera);
    if options.moves_camera() {
        frame.entities.retain(|entity| !entity.in_hand);
    }
    let mut renderer = Renderer::offscreen(SIZE)?;
    game.library().show(game.server(), &mut renderer)?;
    renderer.draw(game.server().map(), &frame)?;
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
