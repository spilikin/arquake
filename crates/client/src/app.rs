use std::error::Error;
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use render::Renderer;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

#[cfg(target_os = "macos")]
use crate::campaign::Campaigns;
use crate::client::Client;
#[cfg(target_os = "macos")]
use crate::gamedata::{Imported, Progress};
use crate::options::Options;
use crate::settings::Button;
use crate::update::Updater;

/// A hidden window is not drawn. After this time without drawing, a game with
/// others goes on anyway.
const MAX_PAUSE: Duration = Duration::from_millis(40);
/// Trackpads report pixels. This many are one step of a wheel.
const PIXELS_PER_STEP: f64 = 30.0;

#[cfg(target_os = "macos")]
type Import = std::sync::mpsc::Receiver<Result<Option<Imported>, String>>;

pub fn run(client: Client, options: &Options) -> Result<(), Box<dyn Error>> {
    let mut app = App::new(client, options);
    event_loop()?.run_app(&mut app)?;
    app.finish()
}

fn event_loop() -> Result<EventLoop<()>, Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    #[cfg(target_os = "macos")]
    crate::macos::receive_events();
    Ok(event_loop)
}

/// Gets Quake to `place` first. The files that somebody has opened to start the
/// app arrive only in the event loop, so that has to run already.
#[cfg(target_os = "macos")]
pub fn run_without_game(place: PathBuf, options: &Options) -> Result<(), Box<dyn Error>> {
    let mut first = FirstStart {
        place,
        options,
        since: None,
        app: None,
        error: None,
    };
    event_loop()?.run_app(&mut first)?;
    if let Some(e) = first.error {
        return Err(e);
    }
    first.app.map_or(Ok(()), App::finish)
}

#[cfg(target_os = "macos")]
struct FirstStart<'a> {
    place: PathBuf,
    options: &'a Options,
    /// When launching was done.
    since: Option<Instant>,
    /// Once there is a game.
    app: Option<App<'a>>,
    error: Option<Box<dyn Error>>,
}

#[cfg(target_os = "macos")]
impl FirstStart<'_> {
    /// Returns nothing if the user gave up.
    fn get_client(&self, opened: Vec<PathBuf>) -> Result<Option<Client>, Box<dyn Error>> {
        match crate::macos::get_first_game(opened, &self.place) {
            Ok(true) => crate::open_client(self.options, &self.place).map(Some),
            Ok(false) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(target_os = "macos")]
impl ApplicationHandler for FirstStart<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        match &mut self.app {
            Some(app) => app.resumed(event_loop),
            None => self.since = Some(Instant::now()),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(app) = &mut self.app {
            app.window_event(event_loop, id, event);
        }
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if let Some(app) = &mut self.app {
            app.device_event(event_loop, id, event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        /// Opened files arrive right after launching, if at all.
        const PATIENCE: Duration = Duration::from_millis(300);
        if let Some(app) = &mut self.app {
            return app.about_to_wait(event_loop);
        }
        let opened = crate::macos::take_files();
        let is_late = self.since.is_some_and(|since| since.elapsed() > PATIENCE);
        if opened.is_empty() && !is_late {
            std::thread::sleep(Duration::from_millis(5));
            return;
        }
        match self.get_client(opened) {
            Ok(Some(client)) => {
                let app = self.app.insert(App::new(client, self.options));
                app.resumed(event_loop);
            }
            Ok(None) => event_loop.exit(),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }
}

struct Screen {
    window: Arc<Window>,
    renderer: Renderer,
}

struct App<'a> {
    client: Client,
    options: &'a Options,
    /// Quake or an expansion that is being chosen or copied.
    #[cfg(target_os = "macos")]
    import: Option<Import>,
    screen: Option<Screen>,
    modifiers: ModifiersState,
    is_focused: bool,
    /// Whether the mouse is held in the window.
    is_captured: bool,
    /// Part of a wheel step.
    scrolled: f64,
    last_frame: Instant,
    error: Option<Box<dyn Error>>,
}

fn fullscreen(on: bool) -> Option<Fullscreen> {
    on.then_some(Fullscreen::Borderless(None))
}

impl<'a> App<'a> {
    fn new(mut client: Client, options: &'a Options) -> Self {
        client.settings.fullscreen |= options.fullscreen;
        client.updater = Updater::for_this_app();
        if client.settings.check_updates {
            client.check_updates();
        }
        Self {
            client,
            options,
            #[cfg(target_os = "macos")]
            import: None,
            screen: None,
            modifiers: ModifiersState::empty(),
            is_focused: false,
            is_captured: false,
            scrolled: 0.0,
            last_frame: Instant::now(),
            error: None,
        }
    }

    /// To be called when the event loop has ended.
    fn finish(mut self) -> Result<(), Box<dyn Error>> {
        self.client.close();
        #[cfg(target_os = "macos")]
        if let Some(updater) = self.client.updater.filter(|_| self.client.wants_restart) {
            crate::install::open_again(updater.app())?;
        }
        self.error.map_or(Ok(()), Err)
    }

    fn open(&self, event_loop: &ActiveEventLoop) -> Result<Screen, Box<dyn Error>> {
        let attributes = Window::default_attributes()
            .with_title("ARQuake")
            .with_inner_size(LogicalSize::new(1280, 800))
            .with_fullscreen(fullscreen(self.client.settings.fullscreen));
        let window = Arc::new(event_loop.create_window(attributes)?);
        let mut renderer = Renderer::for_window(window.clone(), window.inner_size().into())?;
        renderer.load_pictures(self.client.pictures())?;
        Ok(Screen { window, renderer })
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: Box<dyn Error>) {
        self.error = Some(error);
        event_loop.exit();
    }

    /// Brings the window in line with what the client wants.
    fn update_window(&mut self) {
        let Some(Screen { window, .. }) = &self.screen else {
            return;
        };
        let is_wanted = self.is_focused && self.client.wants_mouse();
        if is_wanted != self.is_captured {
            let mode = if is_wanted {
                CursorGrabMode::Locked
            } else {
                CursorGrabMode::None
            };
            // A refused grab is not fatal, the next frame tries again.
            if window.set_cursor_grab(mode).is_ok() {
                self.is_captured = is_wanted;
                window.set_cursor_visible(!is_wanted);
            }
        }
        let is_fullscreen = self.client.settings.fullscreen;
        if window.fullscreen().is_some() != is_fullscreen {
            window.set_fullscreen(fullscreen(is_fullscreen));
        }
    }

    fn press(&mut self, button: Button, is_down: bool) {
        self.client.press(button, is_down, false, None);
    }

    fn press_key(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(key) = event.physical_key else {
            return;
        };
        let is_down = event.state.is_pressed();
        if key == KeyCode::F11 {
            if is_down && !event.repeat {
                self.client.settings.fullscreen = !self.client.settings.fullscreen;
            }
            return;
        }
        let is_shortcut = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        if is_shortcut && is_down && key == KeyCode::KeyV {
            self.client.paste();
            return;
        }
        // On macOS, the item in the menu bar has this shortcut.
        if is_shortcut && key == KeyCode::Comma {
            if is_down && !cfg!(target_os = "macos") {
                self.client.open_settings();
            }
            return;
        }
        let text = event.text.as_deref();
        self.client
            .press(Button::Key(key), is_down, event.repeat, text);
    }

    fn scroll(&mut self, delta: MouseScrollDelta) {
        self.scrolled += match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(by) => by.y / PIXELS_PER_STEP,
        };
        while self.scrolled.abs() >= 1.0 {
            let button = if self.scrolled > 0.0 {
                Button::WheelUp
            } else {
                Button::WheelDown
            };
            self.scrolled -= self.scrolled.signum();
            self.press(button, true);
            self.press(button, false);
        }
    }

    /// Lets people choose Quake or an expansion, or takes the files that they have
    /// opened. That happens in a thread, so
    /// that a game with others goes on.
    #[cfg(target_os = "macos")]
    fn import_data(&mut self) {
        let Ok(place) = self.client.game_data() else {
            return;
        };
        let wanted = self.client.wants_data.take();
        // Opened files wait until the import before them is done.
        let files = match self.import.is_none() && wanted.is_none() {
            true => crate::macos::take_files(),
            false => Vec::new(),
        };
        if self.import.is_none() && (wanted.is_some() || !files.is_empty()) {
            let (sender, receiver) = std::sync::mpsc::channel();
            self.import = Some(receiver);
            let place = place.clone();
            let progress = Arc::new(Progress::default());
            self.client.progress = Some(Arc::clone(&progress));
            std::thread::spawn(move || {
                let result = match wanted {
                    Some(wanted) => crate::macos::choose_data(wanted, &place, &progress),
                    None => crate::macos::open_data(&files, &place, &progress),
                };
                // Nobody listens any more if the app was closed.
                let _ = sender.send(result.map_err(|e| e.to_string()));
            });
        }
        let Some(Ok(result)) = self.import.as_ref().map(|import| import.try_recv()) else {
            return;
        };
        self.import = None;
        self.client.progress = None;
        let opened = match result {
            Ok(None) => return,
            Ok(Some(imported)) => {
                let dirs = self.options.game_dirs(&place);
                let campaigns = Campaigns::open(&dirs, &place);
                campaigns
                    .map(|campaigns| (campaigns, imported))
                    .map_err(|e| e.to_string())
            }
            Err(e) => Err(e),
        };
        match opened {
            Ok((campaigns, imported)) => self.client.change_data(campaigns, imported),
            Err(e) => self.client.show_notice(&e),
        }
    }

    fn elapsed(&mut self) -> f64 {
        let now = Instant::now();
        let elapsed = (now - self.last_frame).as_secs_f64();
        self.last_frame = now;
        elapsed
    }

    fn draw(&mut self) -> Result<(), Box<dyn Error>> {
        let frame_time = self.elapsed();
        self.client.advance(frame_time);
        let Some(screen) = &mut self.screen else {
            return Ok(());
        };
        if self.client.update(&mut screen.renderer)? {
            // Loading does not count as play time.
            self.last_frame = Instant::now();
        }
        self.client.draw(&mut screen.renderer, frame_time)?;
        Ok(())
    }
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screen.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(screen) => {
                #[cfg(target_os = "macos")]
                {
                    crate::macos::show_in_dock();
                    crate::macos::add_menu_items();
                }
                self.screen = Some(screen);
                self.last_frame = Instant::now();
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(screen) = &mut self.screen {
                    screen.renderer.resize(size.into());
                }
            }
            WindowEvent::Focused(focused) => {
                self.is_focused = focused;
                self.client.release_all();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(button) = Button::of_mouse(button) {
                    self.press(button, state.is_pressed());
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.scroll(delta),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } => self.press_key(&event),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    self.fail(event_loop, e);
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.is_captured
        {
            self.client.turn(dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.client.is_over {
            event_loop.exit();
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(link) = crate::macos::take_link() {
            self.client.open_invitation(&link);
        }
        #[cfg(target_os = "macos")]
        {
            if crate::macos::take_settings_request() {
                self.client.open_settings();
            }
            if crate::macos::take_update_request() {
                self.client.open_updates();
            }
            self.import_data();
        }
        self.update_window();
        if self.last_frame.elapsed() > MAX_PAUSE && self.client.is_shared() {
            let elapsed = self.elapsed();
            self.client.advance(elapsed);
        }
        if let Some(screen) = &self.screen {
            screen.window.request_redraw();
        }
    }
}
