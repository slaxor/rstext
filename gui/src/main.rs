use std::error::Error;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{Fullscreen, ResizeDirection, Window, WindowId};
use zap::canvas::Canvas;
use zap::editor::{Action, Button, Editor, Input, Key};
use zap::font::Font;
use zap::palette::BLACK;

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct View {
    window: Rc<Window>,
    surface: Surface,
    title: String,
}

struct App {
    editor: Editor,
    view: Option<View>,
    cursor: (i32, i32),
    scale: u32,
    ctrl: bool,
    error: Option<Box<dyn Error>>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let font = Rc::new(Font::spleen());
    let editor = match std::env::args_os().nth(1) {
        Some(path) => Editor::open(PathBuf::from(path), font)?,
        None => Editor::new(Vec::new(), None, font),
    };
    let mut app = App {
        editor,
        view: None,
        cursor: (0, 0),
        scale: 1,
        ctrl: false,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_none() {
            match create_view(event_loop, &self.editor.title()) {
                Ok(view) => {
                    self.scale = integer_scale(view.window.scale_factor());
                    self.view = Some(view);
                }
                Err(e) => self.fail(event_loop, e),
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let input = match event {
            WindowEvent::CloseRequested => return event_loop.exit(),
            WindowEvent::RedrawRequested => return self.redraw(event_loop),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = integer_scale(scale_factor);
                return;
            }
            WindowEvent::Resized(size) => {
                let (s, w, h) = (self.scale, size.width, size.height);
                Input::Resize {
                    w: (w / s) as i32,
                    h: (h / s) as i32,
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.ctrl = m.state().control_key();
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let s = f64::from(self.scale);
                self.cursor = ((position.x / s) as i32, (position.y / s) as i32);
                Input::Motion {
                    x: self.cursor.0,
                    y: self.cursor.1,
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                let Some(button) = map_button(button) else {
                    return;
                };
                Input::Press {
                    x: self.cursor.0,
                    y: self.cursor.1,
                    button,
                }
            }
            WindowEvent::MouseWheel { delta, .. } => Input::Wheel(wheel_lines(delta)),
            WindowEvent::Focused(f) => Input::Focus(f),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                for input in map_key(&event, self.ctrl) {
                    let action = self.editor.handle(input);
                    self.apply(event_loop, action);
                }
                return;
            }
            _ => return,
        };
        let action = self.editor.handle(input);
        self.apply(event_loop, action);
    }
}

impl App {
    fn apply(&mut self, event_loop: &ActiveEventLoop, action: Action) {
        let Some(view) = &self.view else { return };
        let window = &view.window;
        let result: Result<(), Box<dyn Error>> = match action {
            Action::None => Ok(()),
            Action::Redraw => {
                window.request_redraw();
                Ok(())
            }
            Action::Close => {
                event_loop.exit();
                Ok(())
            }
            Action::ToggleSize => {
                let fullscreen = window
                    .fullscreen()
                    .is_none()
                    .then_some(Fullscreen::Borderless(None));
                window.set_fullscreen(fullscreen);
                Ok(())
            }
            Action::Move => window.drag_window().map_err(Into::into),
            Action::ResizeDrag => window
                .drag_resize_window(ResizeDirection::SouthEast)
                .map_err(Into::into),
            Action::Save => {
                window.request_redraw();
                self.editor.save().map_err(Into::into)
            }
        };
        if let Err(e) = result {
            eprintln!("zap: {action:?}: {e}");
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(e) = self.present() {
            self.fail(event_loop, e);
        }
    }

    fn present(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(view) = &mut self.view else {
            return Ok(());
        };
        let size = view.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        view.surface.resize(w, h)?;
        let mut buffer = view.surface.buffer_mut()?;
        buffer.fill(BLACK);
        let mut canvas = Canvas::scaled(&mut buffer, size.width, size.height, self.scale);
        self.editor.draw(&mut canvas);
        buffer.present()?;
        let title = self.editor.title();
        if title != view.title {
            view.window.set_title(&title);
            view.title = title;
        }
        Ok(())
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, e: Box<dyn Error>) {
        self.error = Some(e);
        event_loop.exit();
    }
}

fn create_view(event_loop: &ActiveEventLoop, title: &str) -> Result<View, Box<dyn Error>> {
    let attrs = Window::default_attributes()
        .with_title(title)
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(640, 480));
    let window = Rc::new(event_loop.create_window(attrs)?);
    let context = softbuffer::Context::new(window.clone())?;
    let surface = Surface::new(&context, window.clone())?;
    Ok(View {
        window,
        surface,
        title: title.into(),
    })
}

fn integer_scale(factor: f64) -> u32 {
    std::env::var("ZAP_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| factor.round().max(1.0) as u32)
}

fn map_button(button: MouseButton) -> Option<Button> {
    match button {
        MouseButton::Left => Some(Button::Select),
        MouseButton::Middle => Some(Button::Menu),
        MouseButton::Right => Some(Button::Adjust),
        _ => None,
    }
}

fn wheel_lines(delta: MouseScrollDelta) -> i32 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y.round() as i32,
        MouseScrollDelta::PixelDelta(p) => (p.y / 16.0).round() as i32,
    }
}

fn map_key(event: &KeyEvent, ctrl: bool) -> Vec<Input> {
    if let WKey::Named(named) = &event.logical_key
        && let Some(key) = map_named(*named)
    {
        return vec![Input::Key(key)];
    }
    if ctrl {
        return Vec::new();
    }
    let text = event.text.as_deref().unwrap_or_default();
    text.chars()
        .filter(|c| !c.is_control())
        .map(Input::Char)
        .collect()
}

fn map_named(key: NamedKey) -> Option<Key> {
    Some(match key {
        NamedKey::ArrowLeft => Key::Left,
        NamedKey::ArrowRight => Key::Right,
        NamedKey::ArrowUp => Key::Up,
        NamedKey::ArrowDown => Key::Down,
        NamedKey::Home => Key::Home,
        NamedKey::End => Key::End,
        NamedKey::PageUp => Key::PageUp,
        NamedKey::PageDown => Key::PageDown,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Delete => Key::Delete,
        NamedKey::Enter => Key::Return,
        NamedKey::Tab => Key::Tab,
        NamedKey::Escape => Key::Escape,
        NamedKey::F3 => Key::F3,
        _ => return None,
    })
}
