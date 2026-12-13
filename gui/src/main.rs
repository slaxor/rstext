#![cfg_attr(windows, windows_subsystem = "windows")]

mod settings;

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;

use settings::{Invocation, invocation, load_config};
use wimp::frontend::{
    self, Click, ResizeDrag, Surface, Sway, map_button, map_key, wheel_lines, window_below,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;
use winit::window::{Fullscreen, ResizeDirection, Window, WindowId};
use zap::clipboard::Clipboard;
use zap::config::Config;
use zap::editor::{Action, Button, Editor, Input};

const APP: &str = "zap";
const WINDOW_SIZE: (u32, u32) = (640, 480);

/// One open window and the editor view it shows.
struct Win {
    number: u64,
    window: Rc<Window>,
    surface: Surface,
    title: String,
    editor: Editor,
    scale: u32,
    cursor: (i32, i32),
    pointer: PhysicalPosition<f64>,
    resizing: Option<ResizeDrag>,
    focused_at: u64,
}

struct App {
    config: Rc<Config>,
    clipboard: Rc<RefCell<dyn Clipboard>>,
    pending: Vec<Editor>,
    wins: Vec<Win>,
    opened: u64,
    focus_clock: u64,
    sway: Option<Sway>,
    mods: ModifiersState,
    last_click: Option<Click>,
    failed: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let config = Rc::new(load_config()?);
    let paths = match invocation() {
        Invocation::Help => {
            println!(
                "usage: zap [--help] [file...]\n\n{}",
                Editor::help_text(&config)
            );
            return Ok(());
        }
        Invocation::Edit(paths) => paths,
    };
    let pending = if paths.is_empty() {
        vec![Editor::new(Vec::new(), None, Rc::clone(&config))]
    } else {
        paths
            .into_iter()
            .map(|p| Editor::open(p, Rc::clone(&config)))
            .collect::<Result<_, _>>()?
    };
    let app = App {
        config,
        clipboard: frontend::system_clipboard(),
        pending,
        wins: Vec::new(),
        opened: 0,
        focus_clock: 0,
        sway: Sway::from_env(APP),
        mods: ModifiersState::empty(),
        last_click: None,
        failed: false,
    };
    if frontend::run(app)?.is_some_and(|app| app.failed) {
        std::process::exit(1);
    }
    Ok(())
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        for editor in std::mem::take(&mut self.pending) {
            self.open(event_loop, editor);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(i) = self.wins.iter().position(|w| w.window.id() == id) else {
            return;
        };
        let win = &mut self.wins[i];
        let input = match event {
            WindowEvent::CloseRequested => Input::CloseRequest,
            WindowEvent::RedrawRequested => return self.redraw(event_loop, i),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                win.scale = frontend::integer_scale(scale_factor);
                return;
            }
            WindowEvent::Resized(size) => {
                let s = win.scale;
                Input::Resize {
                    w: (size.width / s) as i32,
                    h: (size.height / s) as i32,
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                win.pointer = position;
                if let Some(drag) = win.resizing {
                    let _ = win
                        .window
                        .request_inner_size(drag.size_at(position, win.scale));
                }
                let s = f64::from(win.scale);
                win.cursor = ((position.x / s) as i32, (position.y / s) as i32);
                Input::Motion {
                    x: win.cursor.0,
                    y: win.cursor.1,
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let Some(button) = map_button(button) else {
                    return;
                };
                if state == ElementState::Released {
                    win.resizing = None;
                    Input::Release { button }
                } else {
                    return self.press(event_loop, i, button);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => Input::Wheel(wheel_lines(delta)),
            WindowEvent::Focused(f) => {
                if f {
                    self.focus_clock += 1;
                    win.focused_at = self.focus_clock;
                }
                if let (true, Some(sway)) = (f, &self.sway)
                    && let Err(e) = sway.mark_focused(win.number)
                {
                    frontend::report(&format!("{APP}: {e}"));
                }
                Input::Focus(f)
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                for input in map_key(&event, self.mods) {
                    self.handle(event_loop, id, input);
                }
                return;
            }
            _ => return,
        };
        self.handle(event_loop, id, input);
    }
}

impl App {
    fn handle(&mut self, event_loop: &ActiveEventLoop, id: WindowId, input: Input) {
        if let Some(i) = self.wins.iter().position(|w| w.window.id() == id) {
            let action = self.wins[i].editor.handle(input);
            self.apply(event_loop, i, action);
        }
    }

    fn apply(&mut self, event_loop: &ActiveEventLoop, i: usize, action: Action) {
        let config = Rc::clone(&self.config);
        let window = Rc::clone(&self.wins[i].window);
        let result: Result<(), Box<dyn Error>> = match action {
            Action::None => Ok(()),
            Action::Redraw => {
                self.wins.iter().for_each(|w| w.window.request_redraw());
                Ok(())
            }
            Action::Close => {
                self.wins.remove(i);
                if self.wins.is_empty() {
                    event_loop.exit();
                }
                Ok(())
            }
            Action::ToggleSize => {
                window.set_fullscreen(
                    window
                        .fullscreen()
                        .is_none()
                        .then_some(Fullscreen::Borderless(None)),
                );
                Ok(())
            }
            Action::Move => window.drag_window().map_err(Into::into),
            Action::ResizeDrag => {
                if window
                    .drag_resize_window(ResizeDirection::SouthEast)
                    .is_err()
                {
                    let win = &mut self.wins[i];
                    win.resizing = Some(ResizeDrag {
                        from: win.pointer,
                        size: window.inner_size(),
                    });
                }
                Ok(())
            }
            Action::NewView => {
                let view = self.wins[i].editor.new_view();
                self.open(event_loop, view);
                Ok(())
            }
            Action::NextWindow => self.focus((i + 1) % self.wins.len()),
            Action::Back => {
                self.wins[i].focused_at = 0;
                let stamps: Vec<u64> = self.wins.iter().map(|w| w.focused_at).collect();
                match window_below(&stamps, i) {
                    Some(j) => self.focus(j),
                    None => Err("No other Zap window to bring forward".into()),
                }
            }
            Action::Open(path) => match Editor::open(path.clone(), config) {
                Ok(editor) => {
                    self.open(event_loop, editor);
                    Ok(())
                }
                Err(e) => Err(format!("{}: {e}", path.display()).into()),
            },
            Action::NewFile => {
                self.open(event_loop, Editor::new(Vec::new(), None, config));
                Ok(())
            }
            Action::Help => {
                self.open(event_loop, Editor::help(config));
                Ok(())
            }
            Action::Output { title, text } => {
                self.open(event_loop, Editor::output(title, text, config));
                Ok(())
            }
        };
        if let Err(e) = result
            && let Some(win) = self.wins.get_mut(i)
        {
            win.editor.report(e.to_string());
            win.window.request_redraw();
        }
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, mut editor: Editor) {
        editor.set_clipboard(Rc::clone(&self.clipboard));
        let title = editor.title();
        match frontend::create_window(event_loop, APP, &title, WINDOW_SIZE) {
            Ok((window, surface)) => {
                let scale = frontend::integer_scale(window.scale_factor());
                self.opened += 1;
                self.wins.push(Win {
                    number: self.opened,
                    window,
                    surface,
                    title,
                    editor,
                    scale,
                    cursor: (0, 0),
                    pointer: PhysicalPosition::default(),
                    resizing: None,
                    focused_at: 0,
                });
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn focus(&self, j: usize) -> Result<(), Box<dyn Error>> {
        let win = &self.wins[j];
        match &self.sway {
            Some(sway) => sway.focus(win.number).map_err(Into::into),
            None => {
                win.window.focus_window();
                Ok(())
            }
        }
    }

    fn press(&mut self, event_loop: &ActiveEventLoop, i: usize, button: Button) {
        let (id, (x, y)) = (self.wins[i].window.id(), self.wins[i].cursor);
        let click = Click::after(self.last_click.as_ref(), id, (x, y), button);
        let count = click.count;
        self.last_click = Some(click);
        self.handle(event_loop, id, Input::Press { x, y, button });
        if count > 1 {
            self.handle(event_loop, id, Input::Repeat { x, y, count });
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        if let Err(e) = present(&mut self.wins[i]) {
            self.fail(event_loop, e);
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, e: Box<dyn Error>) {
        frontend::report(&format!("{APP}: {e}"));
        self.failed = true;
        event_loop.exit();
    }
}

fn present(win: &mut Win) -> Result<(), Box<dyn Error>> {
    win.editor.sync();
    let editor = &win.editor;
    frontend::present(&win.window, &mut win.surface, win.scale, |canvas| {
        editor.draw(canvas);
    })?;
    let title = win.editor.title();
    if title != win.title {
        win.window.set_title(&title);
        win.title = title;
    }
    Ok(())
}
