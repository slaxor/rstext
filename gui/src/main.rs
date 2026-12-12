use std::error::Error;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use std::{env, fs, io};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};
use winit::window::{Fullscreen, ResizeDirection, Window, WindowId};
use zap::canvas::Canvas;
use zap::clipboard::Clipboard;
use zap::config::{self, Config};
use zap::editor::{Action, Button, Editor, Input};
use zap::keymap::{Key, Stroke};
use zap::palette::BLACK;

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

const MULTI_CLICK_TIME: Duration = Duration::from_millis(400);
const MULTI_CLICK_SLOP: i32 = 4;

struct SystemClipboard(arboard::Clipboard);

impl Clipboard for SystemClipboard {
    fn get(&mut self) -> Option<String> {
        self.0.get_text().ok()
    }

    fn set(&mut self, text: String) {
        if let Err(e) = self.0.set_text(text) {
            eprintln!("zap: clipboard: {e}");
        }
    }
}

struct Click {
    at: Instant,
    pos: (i32, i32),
    button: Button,
    count: u8,
}

impl Click {
    fn follows(&self, pos: (i32, i32), button: Button) -> bool {
        let near = (self.pos.0 - pos.0).abs() <= MULTI_CLICK_SLOP
            && (self.pos.1 - pos.1).abs() <= MULTI_CLICK_SLOP;
        near && button == self.button && self.at.elapsed() <= MULTI_CLICK_TIME
    }
}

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
    mods: ModifiersState,
    last_click: Option<Click>,
    error: Option<Box<dyn Error>>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let config = Rc::new(load_config()?);
    let mut editor = match env::args_os().nth(1) {
        Some(path) => Editor::open(PathBuf::from(path), config)?,
        None => Editor::new(Vec::new(), None, config),
    };
    match arboard::Clipboard::new() {
        Ok(clipboard) => editor.set_clipboard(Box::new(SystemClipboard(clipboard))),
        Err(e) => eprintln!("zap: no system clipboard ({e}), using a private one"),
    }
    let mut app = App {
        editor,
        view: None,
        cursor: (0, 0),
        scale: 1,
        mods: ModifiersState::empty(),
        last_click: None,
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
            WindowEvent::CloseRequested => Input::CloseRequest,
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
                self.mods = m.state();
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
            WindowEvent::MouseInput { state, button, .. } => {
                let Some(button) = map_button(button) else {
                    return;
                };
                if state == ElementState::Released {
                    Input::Release { button }
                } else {
                    return self.press(event_loop, button);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => Input::Wheel(wheel_lines(delta)),
            WindowEvent::Focused(f) => Input::Focus(f),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                for input in map_key(&event, self.mods) {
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
        };
        if let Err(e) = result {
            eprintln!("zap: {action:?}: {e}");
        }
    }

    fn press(&mut self, event_loop: &ActiveEventLoop, button: Button) {
        let (x, y) = self.cursor;
        let count = match &self.last_click {
            Some(click) if click.follows((x, y), button) => (click.count % 3) + 1,
            _ => 1,
        };
        self.last_click = Some(Click {
            at: Instant::now(),
            pos: (x, y),
            button,
            count,
        });
        let action = self.editor.handle(Input::Press { x, y, button });
        self.apply(event_loop, action);
        if count > 1 {
            let action = self.editor.handle(Input::Repeat { x, y, count });
            self.apply(event_loop, action);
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
    env::var("ZAP_SCALE")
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

fn map_key(event: &KeyEvent, mods: ModifiersState) -> Vec<Input> {
    let (shift, ctrl) = (mods.shift_key(), mods.control_key());
    let stroke = |key| vec![Input::Key(Stroke { key, shift, ctrl })];
    match &event.logical_key {
        WKey::Named(NamedKey::Space) if ctrl => stroke(Key::Space),
        WKey::Named(named) => match map_named(*named) {
            Some(key) => stroke(key),
            None if ctrl => Vec::new(),
            None => text_input(event),
        },
        WKey::Character(s) if ctrl => match s.chars().next() {
            Some(c) if c.is_ascii_alphanumeric() => stroke(Key::Char(c.to_ascii_lowercase())),
            _ => Vec::new(),
        },
        _ if ctrl => Vec::new(),
        _ => text_input(event),
    }
}

fn text_input(event: &KeyEvent) -> Vec<Input> {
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
        NamedKey::Insert => Key::Insert,
        NamedKey::Enter => Key::Return,
        NamedKey::Tab => Key::Tab,
        NamedKey::Escape => Key::Escape,
        NamedKey::F1 => Key::F(1),
        NamedKey::F2 => Key::F(2),
        NamedKey::F3 => Key::F(3),
        NamedKey::F4 => Key::F(4),
        NamedKey::F5 => Key::F(5),
        NamedKey::F6 => Key::F(6),
        NamedKey::F7 => Key::F(7),
        NamedKey::F8 => Key::F(8),
        NamedKey::F9 => Key::F(9),
        NamedKey::F10 => Key::F(10),
        NamedKey::F11 => Key::F(11),
        NamedKey::F12 => Key::F(12),
        _ => return None,
    })
}

fn load_config() -> Result<Config, Box<dyn Error>> {
    let dir = config_dir();
    let keys = read_or(dir.as_deref(), "keys", config::DEFAULT_KEYS)?;
    let menus = read_or(dir.as_deref(), "menus", config::DEFAULT_MENUS)?;
    Ok(Config::from_sources(&keys, &menus)?)
}

fn config_dir() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))?;
    Some(base.join("zap"))
}

fn read_or(dir: Option<&Path>, name: &str, default: &str) -> io::Result<String> {
    let Some(path) = dir.map(|d| d.join(name)) else {
        return Ok(default.into());
    };
    match fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(default.into()),
        Err(e) => Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
        ok => ok,
    }
}
