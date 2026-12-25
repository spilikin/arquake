use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use render::Renderer;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::game::{Game, Input};
use crate::options::Options;

/// What the game code understands as "next weapon" and "previous weapon".
const NEXT_WEAPON: u8 = 10;
const PREVIOUS_WEAPON: u8 = 12;

pub fn run(game: Game, options: &Options) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        game,
        title: format!("arquake: {}", options.map),
        fullscreen: options.fullscreen,
        screen: None,
        input: Input::default(),
        captured: false,
        last_frame: Instant::now(),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct Screen {
    window: Arc<Window>,
    renderer: Renderer,
}

struct App {
    game: Game,
    title: String,
    fullscreen: bool,
    screen: Option<Screen>,
    input: Input,
    /// Whether the mouse steers the view.
    captured: bool,
    last_frame: Instant,
    error: Option<Box<dyn Error>>,
}

impl App {
    fn open(&self, event_loop: &ActiveEventLoop) -> Result<Screen, Box<dyn Error>> {
        let attributes = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(LogicalSize::new(1280, 800))
            .with_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        let window = Arc::new(event_loop.create_window(attributes)?);
        let mut renderer = Renderer::for_window(window.clone(), window.inner_size().into())?;
        self.game
            .library()
            .show(self.game.server(), &mut renderer)?;
        Ok(Screen { window, renderer })
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: Box<dyn Error>) {
        self.error = Some(error);
        event_loop.exit();
    }

    fn capture_mouse(&mut self, capture: bool) {
        let Some(screen) = &self.screen else {
            return;
        };
        let mode = if capture {
            CursorGrabMode::Locked
        } else {
            CursorGrabMode::None
        };
        // A refused grab is not fatal, the next click tries again.
        self.captured = screen.window.set_cursor_grab(mode).is_ok() && capture;
        screen.window.set_cursor_visible(!self.captured);
    }

    fn press(&mut self, event_loop: &ActiveEventLoop, key: KeyCode, down: bool, repeat: bool) {
        match key {
            KeyCode::KeyW | KeyCode::ArrowUp => self.input.forward = down,
            KeyCode::KeyS | KeyCode::ArrowDown => self.input.back = down,
            KeyCode::KeyA | KeyCode::ArrowLeft => self.input.left = down,
            KeyCode::KeyD | KeyCode::ArrowRight => self.input.right = down,
            KeyCode::Space => self.input.jump = down,
            KeyCode::KeyC => self.input.sink = down,
            _ if !down || repeat => {}
            KeyCode::KeyF => self.game.toggle_flying(),
            KeyCode::KeyV => self.game.show_speed = !self.game.show_speed,
            KeyCode::KeyR => {
                if let Err(e) = self.game.restart() {
                    self.fail(event_loop, e);
                }
            }
            KeyCode::Digit1 => self.game.select(1),
            KeyCode::Digit2 => self.game.select(2),
            KeyCode::Digit3 => self.game.select(3),
            KeyCode::Digit4 => self.game.select(4),
            KeyCode::Digit5 => self.game.select(5),
            KeyCode::Digit6 => self.game.select(6),
            KeyCode::Digit7 => self.game.select(7),
            KeyCode::Digit8 => self.game.select(8),
            KeyCode::Escape => event_loop.exit(),
            KeyCode::F11 => {
                if let Some(Screen { window, .. }) = &self.screen {
                    let next = match window.fullscreen() {
                        Some(_) => None,
                        None => Some(Fullscreen::Borderless(None)),
                    };
                    window.set_fullscreen(next);
                }
            }
            _ => {}
        }
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let frame_time = (now - self.last_frame).as_secs_f64();
        self.last_frame = now;
        if let Err(e) = self.try_draw(frame_time) {
            self.fail(event_loop, e);
        }
    }

    fn try_draw(&mut self, frame_time: f64) -> Result<(), Box<dyn Error>> {
        let frame = self.game.advance(frame_time, self.input)?;
        let level_changed = self.game.take_level_change();
        let Some(screen) = &mut self.screen else {
            return Ok(());
        };
        let server = self.game.server();
        if level_changed {
            self.game.library().show(server, &mut screen.renderer)?;
            // Loading does not count as play time.
            self.last_frame = Instant::now();
        }
        Ok(screen.renderer.draw(server.map(), &frame)?)
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screen.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(screen) => {
                self.screen = Some(screen);
                self.game.take_level_change();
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
                // Key releases are not reported while another window has focus.
                self.input = Input::default();
                self.capture_mouse(focused);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                // The first click only takes hold of the mouse.
                if self.captured {
                    self.input.attack = state == ElementState::Pressed;
                } else {
                    self.capture_mouse(true);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.captured => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(by) => by.y,
                };
                if lines != 0.0 {
                    let up = lines > 0.0;
                    let impulse = if up { NEXT_WEAPON } else { PREVIOUS_WEAPON };
                    self.game.select(impulse);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    self.press(event_loop, key, event.state.is_pressed(), event.repeat);
                }
            }
            WindowEvent::RedrawRequested => self.draw(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.captured
        {
            self.game.turn(dx, dy);
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(screen) = &self.screen {
            screen.window.request_redraw();
        }
    }
}
