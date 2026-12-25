//! Measures frame times at native laptop resolution, from every monster and
//! spawn position of a map.
//!
//! cargo run --release -p render --example frame_time -- gamedata/rerelease/id1 e1m1

use std::error::Error;
use std::time::Instant;

use formats::{Bsp, GameFiles, Palette};
use pmove::Vec3;
use render::{Camera, Frame, Renderer};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let files = GameFiles::open(args.next().ok_or("expected a game directory")?)?;
    let palette = Palette::parse(&files.read("gfx/palette.lmp")?)?;
    let mut renderer = Renderer::offscreen([3456, 2234])?;

    for map in args {
        let lit = files.read(&format!("maps/{map}.lit")).ok();
        let bsp = Bsp::parse(&files.read(&format!("maps/{map}.bsp"))?, lit.as_deref())?;
        let start = Instant::now();
        renderer.load_map(&bsp, &palette, &[])?;
        renderer.wait()?;
        let load = start.elapsed();

        let positions: Vec<Vec3> = bsp
            .entities
            .iter()
            .filter(|e| {
                ["info_", "monster_"]
                    .iter()
                    .any(|p| e.class().starts_with(p))
            })
            .filter_map(|e| e.vector("origin").map(Vec3))
            .collect();
        let mut times = Vec::new();
        for i in 0..600 {
            let frame = Frame {
                camera: Camera {
                    position: positions[i % positions.len()] + Vec3::new(0.0, 0.0, 22.0),
                    angles: Vec3::new(0.0, i as f32 * 47.0, 0.0),
                },
                time: i as f64 / 60.0,
                light_styles: [1.0; render::NUM_LIGHT_STYLES],
                text: String::new(),
            };
            let start = Instant::now();
            renderer.draw(&bsp, &frame)?;
            renderer.wait()?;
            times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        let at = |share: f64| times[(share * (times.len() - 1) as f64) as usize];
        println!(
            "{map}: median {:.2} ms, 99% {:.2} ms, worst {:.2} ms, loaded in {:.0} ms",
            at(0.5),
            at(0.99),
            at(1.0),
            load.as_secs_f64() * 1000.0
        );
    }
    Ok(())
}
