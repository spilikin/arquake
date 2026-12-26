mod app;
mod audio;
mod campaign;
mod client;
mod effects;
mod entities;
mod game;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod gamedata;
mod hud;
#[cfg(target_os = "macos")]
mod install;
mod library;
#[cfg(target_os = "macos")]
mod macos;
mod menu;
mod messages;
mod options;
mod pack;
mod pictures;
mod predict;
mod routes;
mod settings;
mod transport;
mod update;
mod view;

use std::error::Error;
use std::fs::File;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pmove::Vec3;
use protocol::TICK;
use render::Renderer;
use server::Host;

use audio::Audio;
use campaign::Campaigns;
use client::{Client, NewGame, Reach};
use library::Library;
use options::Options;
use settings::{Button, Storage};
use transport::Transport;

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
            #[cfg(target_os = "macos")]
            if macos::needs_dialogs() {
                macos::show_error(&e.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let own_data = Storage::new(Storage::default_dir()).game_data().ok();
    let basedir = options.basedir(own_data.clone());
    let dirs = options.game_dirs(&basedir);
    if let Some(target) = &options.pack {
        let dir = match options.expansion {
            Some(expansion) => expansion
                .place_in(&basedir)
                .ok_or_else(|| format!("no {} in {}", expansion.title, basedir.display()))?,
            None => dirs.0,
        };
        return pack::pack(&dir, target);
    }
    if options.dedicated {
        let campaigns = Campaigns::open(&dirs, &basedir)?;
        let library = campaigns.library(options.campaign())?;
        let storage = Storage::new(Storage::default_dir());
        return serve(&library, options, &open_transport(options, &storage)?);
    }
    #[cfg(target_os = "macos")]
    if macos::needs_dialogs()
        && !options.has_basedir()
        && !dirs.0.exists()
        && let Some(own_data) = own_data
    {
        // Only the app's own folder may be replaced, whatever lies here.
        return app::run_without_game(own_data, options);
    }
    let client = open_client(options, &basedir)?;
    if options.benchmark {
        return benchmark(client);
    }
    match &options.screenshot {
        Some(path) => screenshot(path, client, options),
        None => app::run(client, options),
    }
}

fn open_transport(options: &Options, storage: &Storage) -> Result<Transport, Box<dyn Error>> {
    let relay = options.relay.clone();
    let relay = relay.or_else(|| Some(storage.load_settings().relay).filter(|r| !r.is_empty()));
    let identity = storage.load_identity();
    Ok(Transport::new(identity, relay.as_deref(), options.port)?)
}

/// Loads the game in `basedir` and begins what the options say.
fn open_client(options: &Options, basedir: &Path) -> Result<Client, Box<dyn Error>> {
    let campaigns = Rc::new(Campaigns::open(&options.game_dirs(basedir), basedir)?);
    let library = campaigns.library(options.campaign())?;
    let is_measured = options.benchmark || options.screenshot.is_some();
    let audio = Rc::new(if options.silent || is_measured {
        Audio::silent(Rc::clone(&library))
    } else {
        Audio::open(Rc::clone(&library))
    });
    // Tests of the picture should not depend on personal settings.
    let storage = Storage::new(Storage::default_dir().filter(|_| !is_measured));
    let transport = open_transport(options, &storage)?;
    let mut client = Client::new(campaigns, audio, storage, transport);
    client.settings.modern_light &= !options.classic_light;
    if let Some(address) = &options.join {
        client.join(address)?;
    } else if let Some(map) = options.map() {
        client.start(&NewGame {
            campaign: options.campaign(),
            map,
            rules: options.rules(library.is_registered),
            reach: match (options.host, options.local) {
                (false, _) => Reach::Nobody,
                (true, true) => Reach::LocalNetwork,
                (true, false) => Reach::Internet,
            },
        })?;
    }
    Ok(client)
}

/// Runs a game for others.
fn serve(
    library: &Rc<Library>,
    options: &Options,
    transport: &Transport,
) -> Result<(), Box<dyn Error>> {
    let rules = options.rules(library.is_registered);
    let map = options.map().unwrap_or_default();
    let mut host = Host::new(library.source(rules.mode)?, rules, &map)?;
    let entrance = transport.listen(!options.local)?;
    entrance.listeners.into_iter().for_each(|l| host.listen(l));
    if let Some(door) = &entrance.door {
        println!("invitation: {}", door.invitation());
    }
    let mut state = (String::new(), usize::MAX);
    let mut next = Instant::now();
    loop {
        host.tick()?;
        let now = (host.map().to_string(), host.num_players());
        if now != state {
            println!("{}: {} players", now.0, now.1);
            state = now;
        }
        next += Duration::from_secs_f64(TICK);
        match next.checked_duration_since(Instant::now()) {
            Some(rest) => std::thread::sleep(rest),
            // After a long pause, do not rush through the lost time.
            None => next = Instant::now(),
        }
    }
}

/// Measures drawing at native laptop resolution, from the positions of all
/// monsters and places to start.
fn benchmark(mut client: Client) -> Result<(), Box<dyn Error>> {
    const SIZE: [u32; 2] = [3456, 2234];
    const FRAMES: usize = 600;
    const FRAME_TIME: f64 = 1.0 / 60.0;
    let mut renderer = Renderer::offscreen(SIZE)?;
    renderer.load_pictures(client.pictures())?;
    let start = Instant::now();
    // The first steps connect to the server.
    for _ in 0..5 {
        client.advance(FRAME_TIME);
        client.update(&mut renderer)?;
    }
    renderer.wait()?;
    println!("loaded in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);

    let game = client.game().ok_or("the game did not start")?;
    let (_, map) = game.level().ok_or("the game did not start")?;
    let map = Rc::clone(map);
    let positions: Vec<Vec3> = map
        .entities
        .iter()
        .filter(|e| e.class().starts_with("info_") || e.class().starts_with("monster_"))
        .filter_map(|e| e.vector("origin").map(Vec3))
        .collect();
    let (mut game_times, mut draw_times) = (Vec::new(), Vec::new());
    for i in 0..FRAMES {
        let start = Instant::now();
        client.advance(FRAME_TIME);
        client.update(&mut renderer)?;
        let mut frame = client.frame(FRAME_TIME, SIZE);
        game_times.push(start.elapsed().as_secs_f64() * 1000.0);
        frame.camera.position = positions[i % positions.len()] + Vec3::new(0.0, 0.0, 22.0);
        frame.camera.angles = Vec3::new(0.0, i as f32 * 47.0, 0.0);
        let start = Instant::now();
        renderer.draw(Some(&map), &frame)?;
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

fn screenshot(path: &Path, mut client: Client, options: &Options) -> Result<(), Box<dyn Error>> {
    const SIZE: [u32; 2] = [1440, 900];
    const STEP: f64 = 0.02;
    /// Time between two buttons.
    const PAUSE: usize = 10;
    let mut renderer = Renderer::offscreen(SIZE)?;
    renderer.load_pictures(client.pictures())?;
    let mut play = |client: &mut Client, steps: usize| -> Result<(), render::Error> {
        for _ in 0..steps {
            client.advance(STEP);
            client.update(&mut renderer)?;
            client.frame(STEP, SIZE);
            // A server elsewhere does not run faster than time.
            if options.join.is_some() {
                std::thread::sleep(Duration::from_secs_f64(STEP));
            }
        }
        Ok(())
    };
    play(&mut client, PAUSE)?;
    for name in &options.press {
        let button = Button::from_name(name).ok_or_else(|| format!("no button {name}"))?;
        client.press(button, true, false, None);
        play(&mut client, PAUSE)?;
    }
    play(&mut client, (options.wait / STEP) as usize)?;
    let mut frame = client.frame(0.0, SIZE);
    options.place_camera(&mut frame.camera);
    if options.moves_camera() {
        frame.entities.retain(|entity| !entity.in_hand);
    }
    let map = client.game().and_then(|game| game.level());
    renderer.draw(map.map(|(_, map)| &**map), &frame)?;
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
