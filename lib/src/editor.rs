// SPDX-License-Identifier: GPL-3.0-only
//! A Zap window: one view onto a shared [`Document`] with its own caret,
//! selection, scrolling, mode, menus and minibuffer. Keys, menu entries and
//! the command prompt all run Zap commands, see [`commands`].

mod closing;
mod commands;
mod files;
mod help;
mod hex;
mod kept;
mod macros;
mod minibuf;
mod modes;
mod pipe;
mod popups;
mod search;
mod select;
#[cfg_attr(target_arch = "wasm32", path = "editor/shell_web.rs")]
mod shell;

use std::cell::RefCell;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::canvas::{Canvas, Rect};
use crate::clipboard::{Clipboard, Memory};
use crate::config::Config;
use crate::document::Document;
use crate::furniture::{self, Extent, Furniture, Layout, Part};
use crate::keymap::{Key, Keypress, Stroke};
use crate::palette::{BLACK, DARK_BLUE, GREY4, LIGHT_BLUE, RED, WHITE};
use crate::undo::Edit;
use closing::Closing;
use hex::Pane;
use minibuf::Mini;
use modes::Mode;
use wimp::about::InfoBox;
use wimp::dialog::Dialog;
use wimp::filepicker::FilePicker;
use wimp::popups::Popups;

const TAB: usize = 8;
const MARGIN: i32 = 4;
const WHEEL_LINES: i32 = 3;

pub use kept::Restorer;
pub use wimp::input::{Button, Input};

/// What the windows have to do after an input was handled.
pub type Action = wimp::app::Action<Editor>;

/// A slider being dragged; `grab` is where on the slider it was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SliderDrag {
    vertical: bool,
    grab: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Glyph {
    byte: usize,
    col: usize,
    width: usize,
    ch: char,
}

/// One Zap window onto one document.
pub struct Editor {
    config: Rc<Config>,
    clipboard: Rc<RefCell<dyn Clipboard>>,
    doc: Rc<RefCell<Document>>,
    seen: usize,
    caret: usize,
    goal_col: Option<usize>,
    sel: Option<Range<usize>>,
    anchor: Option<usize>,
    dragging: bool,
    slider_drag: Option<SliderDrag>,
    top: usize,
    left: usize,
    layout: Layout,
    focused: bool,
    overwrite: bool,
    read_only: bool,
    line_numbers: bool,
    auto_indent: bool,
    tabs_as_spaces: bool,
    learning: Option<Vec<Keypress>>,
    binding_key: bool,
    repeat: Option<usize>,
    replaying: u8,
    popups: Popups,
    /// The file picker and what its file is for, while it is shown.
    picker: Option<(FilePicker, files::Purpose)>,
    mini: Option<Mini>,
    closing: Option<Dialog<Closing>>,
    info: InfoBox,
    message: Option<String>,
    last_search: Option<String>,
    regex_search: bool,
    case_sensitive: bool,
    mode: Mode,
    big_endian: bool,
    pane: Pane,
    digit: usize,
}

impl Editor {
    /// Creates a window showing `bytes`, saved to `path`.
    pub fn new(bytes: Vec<u8>, path: Option<PathBuf>, config: Rc<Config>) -> Self {
        Self::view(Rc::new(RefCell::new(Document::new(bytes, path))), config)
    }

    /// Creates a window onto `doc`, which other windows may show too.
    /// Binary documents (a NUL in the first 8 KiB) start in Byte mode.
    pub fn view(doc: Rc<RefCell<Document>>, config: Rc<Config>) -> Self {
        let (binary, seen) = {
            let d = doc.borrow();
            (d.bytes(0..d.len().min(8192)).contains(&0), d.version())
        };
        let mut ed = Self {
            config,
            clipboard: Rc::new(RefCell::new(Memory::default())),
            doc,
            seen,
            caret: 0,
            goal_col: None,
            sel: None,
            anchor: None,
            dragging: false,
            slider_drag: None,
            top: 0,
            left: 0,
            layout: Layout { w: 640, h: 480 },
            focused: true,
            overwrite: false,
            read_only: false,
            line_numbers: false,
            auto_indent: true,
            tabs_as_spaces: false,
            learning: None,
            binding_key: false,
            repeat: None,
            replaying: 0,
            popups: Popups::default(),
            picker: None,
            mini: None,
            closing: None,
            info: InfoBox::default(),
            message: None,
            last_search: None,
            regex_search: false,
            case_sensitive: false,
            mode: Mode::Text,
            big_endian: false,
            pane: Pane::Hex,
            digit: 0,
        };
        if binary {
            ed.set_mode(Mode::Hex(1));
        }
        ed
    }

    /// Opens `path`; a missing file gives an empty document that saves there.
    pub fn open(path: PathBuf, config: Rc<Config>) -> io::Result<Self> {
        Ok(Self::view(
            Rc::new(RefCell::new(Document::open(path)?)),
            config,
        ))
    }

    /// Another window onto the same document, in the same mode, sharing
    /// the clipboard.
    pub fn new_view(&self) -> Editor {
        let mut ed = Self::view(Rc::clone(&self.doc), Rc::clone(&self.config));
        ed.clipboard = Rc::clone(&self.clipboard);
        ed.set_mode(self.mode);
        ed.big_endian = self.big_endian;
        ed.move_to(self.caret);
        ed
    }

    /// A read-only window showing help for the current configuration.
    pub fn help(config: Rc<Config>) -> Editor {
        let text = help::text(&config).into_bytes();
        Self::output("<Help>".into(), text, config)
    }

    /// A read-only window titled `title` showing `text`.
    pub fn output(title: String, text: Vec<u8>, config: Rc<Config>) -> Editor {
        let mut doc = Document::new(text, None);
        doc.label = Some(title);
        let mut ed = Self::view(Rc::new(RefCell::new(doc)), config);
        ed.read_only = true;
        ed
    }

    /// Uses `clipboard` instead of the process-private default.
    pub fn set_clipboard(&mut self, clipboard: Rc<RefCell<dyn Clipboard>>) {
        self.clipboard = clipboard;
    }

    /// Opens `editor` as another window, sharing this one's clipboard.
    fn window(&self, mut editor: Editor) -> Action {
        editor.clipboard = Rc::clone(&self.clipboard);
        Action::Open(Box::new(editor))
    }

    /// The file at `path` in another window, or in this one while it is
    /// untouched; else this one saying why it cannot be opened.
    fn open_window(&mut self, path: PathBuf) -> Action {
        match Editor::open(path.clone(), Rc::clone(&self.config)) {
            Ok(mut editor) if self.untouched() => {
                editor.clipboard = Rc::clone(&self.clipboard);
                Action::Replace(Box::new(editor))
            }
            Ok(editor) => self.window(editor),
            Err(e) => self.say(format!("{}: {e}", path.display())),
        }
    }

    /// Shows `msg` in the minibuffer line, e.g. a failure of the front end.
    pub fn report(&mut self, msg: impl Into<String>) -> Action {
        self.say(msg)
    }

    /// Help text for `config`: mouse, modes, keys and commands.
    pub fn help_text(config: &Config) -> String {
        help::text(config)
    }

    /// Catches up with edits made in other windows onto the same document.
    pub fn sync(&mut self) {
        let doc = Rc::clone(&self.doc);
        let d = doc.borrow();
        for c in d.changes_since(self.seen) {
            self.caret = c.map(self.caret);
            self.anchor = self.anchor.map(|a| c.map(a));
            self.sel = self
                .sel
                .take()
                .map(|s| c.map(s.start)..c.map(s.end))
                .filter(|s| !s.is_empty());
        }
        self.seen = d.version();
        drop(d);
        self.clamp_scroll();
    }

    /// Document content.
    pub fn text(&self) -> Vec<u8> {
        self.all_bytes()
    }

    /// Caret position as a byte offset.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Window title the way Zap shows it: filename, ` *` when modified.
    pub fn title(&self) -> String {
        self.doc.borrow().title()
    }

    /// Handles one input event.
    pub fn handle(&mut self, input: Input) -> Action {
        self.sync();
        self.record(input);
        let had_message =
            matches!(input, Input::Char(_) | Input::Key(_)) && self.message.take().is_some();
        let action = self.dispatch(input);
        if had_message {
            Action::Redraw.and(action)
        } else {
            action
        }
    }

    /// Draws the whole window; the canvas is the window's surface.
    pub fn draw(&self, canvas: &mut Canvas) {
        self.draw_text(canvas);
        self.draw_bar(canvas);
        let (vertical, horizontal) = self.extents();
        let f = Furniture {
            title: &self.title(),
            focused: self.focused,
            vertical,
            horizontal,
        };
        furniture::draw(canvas, &self.layout, &self.config.font, &f);
        if let Some(help) = self.hover_help() {
            self.draw_bar_line(canvas, &help);
        }
        self.popups.draw(canvas, &self.config.font);
        self.draw_picker(canvas);
        self.draw_closing(canvas);
        let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
        self.info.draw(canvas, bounds, &self.config.font);
    }

    fn dispatch(&mut self, input: Input) -> Action {
        let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
        if let Some(action) = self.info.handle(input, bounds, &self.config.font) {
            return action;
        }
        if !matches!(input, Input::Resize { .. } | Input::Focus(_))
            && let Some(action) = self
                .closing_input(input)
                .or_else(|| self.picker_input(input))
        {
            return action;
        }
        match self.repeat.take() {
            Some(n) if matches!(input, Input::Char(_) | Input::Key(_)) => {
                (0..n).fold(Action::None, |acc, _| acc.and(self.dispatch_once(input)))
            }
            pending => {
                self.repeat = pending;
                self.dispatch_once(input)
            }
        }
    }

    fn dispatch_once(&mut self, input: Input) -> Action {
        match input {
            Input::Char(_) if self.popups.is_open() => Action::None,
            Input::Char(c) if self.mini.is_some() => self.mini_char(c),
            Input::Char(c) => self.type_char(c),
            Input::Key(stroke) => self.key(stroke),
            Input::Press { x, y, button } => self.press(x, y, button),
            Input::Repeat { x, y, count } => self.multi_click(x, y, count),
            Input::Release { .. } if self.slider_drag.is_some() => {
                self.slider_drag = None;
                Action::None
            }
            Input::Release { .. } => {
                self.dragging = false;
                self.anchor = None;
                Action::None
            }
            Input::Motion { x, y } if self.popups.is_open() => self.menu_motion(x, y),
            Input::Motion { x, y } if self.slider_drag.is_some() => self.drag_slider(x, y),
            Input::Motion { x, y } if self.dragging => self.move_to(self.pos_at(x, y)),
            Input::Motion { .. } => Action::None,
            Input::Wheel(dy) => self.scroll_by(-dy * WHEEL_LINES),
            Input::Resize { w, h } => {
                self.layout = Layout { w, h };
                self.popups.close();
                self.clamp_scroll();
                Action::Redraw
            }
            Input::Focus(f) => {
                self.focused = f;
                Action::Redraw
            }
            Input::CloseRequest => self.request_close(),
        }
    }

    fn key(&mut self, stroke: Stroke) -> Action {
        if self.popups.is_open() {
            if stroke.key != Key::Escape {
                return Action::None;
            }
            self.popups.close();
            return Action::Redraw;
        }
        if self.binding_key {
            return self.finish_binding(stroke);
        }
        if self.mini.is_some() {
            return self.mini_key(stroke);
        }
        let bound = self.config.macros.borrow().bound.get(&stroke).cloned();
        if let Some(keys) = bound {
            return self.replay(&keys);
        }
        let config = Rc::clone(&self.config);
        match config.keys.get(&stroke) {
            Some(calls) => self.run(calls),
            None => self.say(format!("{stroke} is not bound; ^H shows all keys")),
        }
    }

    fn type_char(&mut self, c: char) -> Action {
        if let Some(h) = self.hex() {
            return self.hex_type(c, h);
        }
        let bytes = c.encode_utf8(&mut [0; 4]).as_bytes().to_vec();
        if self.overwrite && self.caret < self.line_end(self.caret_line()) {
            let replaced = self.delete(self.caret..self.next(self.caret));
            return replaced.and(self.insert(&bytes));
        }
        self.insert(&bytes)
    }

    fn press(&mut self, x: i32, y: i32, button: Button) -> Action {
        if self.popups.is_open() {
            return self.menu_press(x, y, button);
        }
        if let Some(field) = self.mini_field()
            && field.contains(x, y)
            && button != Button::Menu
        {
            return self.mini_click(x, field);
        }
        if button == Button::Menu {
            return self.open_window_menu(x, y);
        }
        let reverse = if button == Button::Adjust { -1 } else { 1 };
        match self.layout.hit(x, y) {
            Some(Part::Close) => self.request_close(),
            Some(Part::Toggle) => Action::ToggleSize,
            Some(Part::Title) => Action::Move,
            Some(Part::Resize) => Action::ResizeDrag,
            Some(Part::Up) => self.scroll_by(-reverse),
            Some(Part::Down) => self.scroll_by(reverse),
            Some(Part::VWell) => self.well_press(true, x, y, reverse),
            Some(Part::Left) => self.scroll_cols(-reverse),
            Some(Part::Right) => self.scroll_cols(reverse),
            Some(Part::HWell) => self.well_press(false, x, y, reverse),
            Some(Part::Work) => self.click_text(x, y, button),
            Some(Part::Back) => Action::Back,
            None => Action::None,
        }
    }

    fn click_text(&mut self, x: i32, y: i32, button: Button) -> Action {
        let pos = self.pos_at(x, y);
        if let Some(pane) = self.pane_at(x) {
            self.pane = pane;
        }
        self.dragging = true;
        if button == Button::Adjust {
            return self.adjust_selection(pos);
        }
        self.sel = None;
        self.anchor = Some(pos);
        self.move_to(pos)
    }

    fn multi_click(&mut self, x: i32, y: i32, count: u8) -> Action {
        if self.popups.is_open() || self.layout.hit(x, y) != Some(Part::Work) {
            return Action::None;
        }
        self.dragging = false;
        let pos = self.pos_at(x, y);
        match (count, self.hex().is_some()) {
            (2, false) => self.select_word_at(pos),
            (3, false) => self.select_line_at(pos),
            (2, true) => self.select(pos..self.next(pos)),
            (3, true) => self.select(
                self.row_start(pos)..(self.row_start(pos) + hex::ROW_BYTES).min(self.len()),
            ),
            _ => Action::None,
        }
    }

    fn insert(&mut self, bytes: &[u8]) -> Action {
        if self.read_only {
            return Action::None;
        }
        let edit = Edit::Insert {
            pos: self.caret,
            bytes: bytes.to_vec(),
        };
        self.doc.borrow_mut().history.record(edit.clone());
        self.apply(&edit)
    }

    fn delete(&mut self, r: Range<usize>) -> Action {
        if r.is_empty() || self.read_only {
            return Action::None;
        }
        let edit = Edit::Delete {
            pos: r.start,
            bytes: self.bytes(r),
        };
        self.doc.borrow_mut().history.record(edit.clone());
        self.apply(&edit)
    }

    fn apply(&mut self, edit: &Edit) -> Action {
        self.sync();
        let change = self.doc.borrow_mut().apply(edit);
        self.seen += 1;
        self.caret = change.pos + change.inserted;
        self.sel = None;
        self.anchor = None;
        self.goal_col = None;
        self.scroll_to_caret();
        Action::Redraw
    }

    fn move_to(&mut self, pos: usize) -> Action {
        let pos = pos.min(self.len());
        self.caret = pos - pos % self.step();
        self.digit = 0;
        self.goal_col = None;
        self.extend_region();
        self.scroll_to_caret();
        Action::Redraw
    }

    fn move_lines(&mut self, delta: isize) -> Action {
        if self.hex().is_some() {
            return self.move_to(
                self.caret
                    .saturating_add_signed(delta * hex::ROW_BYTES as isize),
            );
        }
        let line = self.caret_line();
        let goal = self
            .goal_col
            .unwrap_or_else(|| col_of(&self.glyphs(line), self.caret - self.line_start(line)));
        self.goal_col = Some(goal);
        let target = line.saturating_add_signed(delta).min(self.line_count() - 1);
        self.caret = self.line_start(target)
            + byte_at_col(&self.glyphs(target), goal, self.line_len(target));
        self.extend_region();
        self.scroll_to_caret();
        Action::Redraw
    }

    fn scroll_by(&mut self, lines: i32) -> Action {
        self.top = self.top.saturating_add_signed(lines as isize);
        self.clamp_scroll();
        Action::Redraw
    }

    fn scroll_cols(&mut self, cols: i32) -> Action {
        self.left = self.left.saturating_add_signed(cols as isize);
        Action::Redraw
    }

    /// A press in a scroll well: on the slider it starts a drag, beside it
    /// it pages towards the press (Adjust: away from it).
    fn well_press(&mut self, vertical: bool, x: i32, y: i32, reverse: i32) -> Action {
        let s = self.slider_rect(vertical);
        if s.contains(x, y) {
            let grab = if vertical { y - s.y } else { x - s.x };
            self.slider_drag = Some(SliderDrag { vertical, grab });
            return Action::None;
        }
        let before = if vertical { y < s.y } else { x < s.x };
        let dir = if before { -1 } else { 1 } * reverse;
        if vertical {
            self.scroll_by(dir * self.rows() as i32)
        } else {
            self.scroll_cols(dir * self.cols() as i32)
        }
    }

    fn drag_slider(&mut self, x: i32, y: i32) -> Action {
        let Some(SliderDrag { vertical, grab }) = self.slider_drag else {
            return Action::None;
        };
        let (well, extent) = self.well(vertical);
        let edge = if vertical { y } else { x } - grab;
        let offset = furniture::offset_at(well, extent, vertical, edge).max(0) as usize;
        let (old_top, old_left) = (self.top, self.left);
        if vertical {
            self.top = offset;
            self.clamp_scroll();
        } else {
            self.left = offset;
        }
        if (self.top, self.left) == (old_top, old_left) {
            Action::None
        } else {
            Action::Redraw
        }
    }

    fn well(&self, vertical: bool) -> (Rect, Extent) {
        let (v, h) = self.extents();
        if vertical {
            (self.layout.rect(Part::VWell), v)
        } else {
            (self.layout.rect(Part::HWell), h)
        }
    }

    fn slider_rect(&self, vertical: bool) -> Rect {
        let (well, extent) = self.well(vertical);
        furniture::slider(well, extent, vertical)
    }

    fn extents(&self) -> (Extent, Extent) {
        let vertical = Extent {
            total: self.row_count() as i32,
            visible: self.rows() as i32,
            offset: self.top as i32,
        };
        let horizontal = Extent {
            total: self.widest_visible().max(self.left + self.cols()) as i32,
            visible: self.cols() as i32,
            offset: self.left as i32,
        };
        (vertical, horizontal)
    }

    fn len(&self) -> usize {
        self.doc.borrow().len()
    }

    fn byte(&self, pos: usize) -> Option<u8> {
        self.doc.borrow().byte(pos)
    }

    fn bytes(&self, r: Range<usize>) -> Vec<u8> {
        self.doc.borrow().bytes(r)
    }

    fn all_bytes(&self) -> Vec<u8> {
        self.doc.borrow().all()
    }

    fn line_count(&self) -> usize {
        self.doc.borrow().line_count()
    }

    fn line_start(&self, line: usize) -> usize {
        self.doc.borrow().line_start(line)
    }

    fn line_of(&self, pos: usize) -> usize {
        self.doc.borrow().line_of(pos)
    }

    fn caret_line(&self) -> usize {
        self.line_of(self.caret)
    }

    fn line_end(&self, line: usize) -> usize {
        self.doc.borrow().line_end(line)
    }

    fn line_len(&self, line: usize) -> usize {
        self.line_end(line) - self.line_start(line)
    }

    fn glyphs(&self, line: usize) -> Vec<Glyph> {
        layout_line(&self.bytes(self.line_start(line)..self.line_end(line)))
    }

    fn prev(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => pos.saturating_sub(self.step()),
            None => self.text_prev(pos),
        }
    }

    fn next(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => (pos + self.step()).min(self.len()),
            None => self.text_next(pos),
        }
    }

    fn text_prev(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let rel = pos - self.line_start(line);
        if rel == 0 {
            return pos.saturating_sub(1);
        }
        self.line_start(line)
            + self
                .glyphs(line)
                .iter()
                .rev()
                .find(|g| g.byte < rel)
                .map_or(0, |g| g.byte)
    }

    fn text_next(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let (rel, len) = (pos - self.line_start(line), self.line_len(line));
        if rel >= len {
            return (pos + 1).min(self.len());
        }
        self.line_start(line)
            + self
                .glyphs(line)
                .iter()
                .find(|g| g.byte > rel)
                .map_or(len, |g| g.byte)
    }

    fn bar_visible(&self) -> bool {
        self.mini.is_some() || self.message.is_some() || self.learning.is_some()
    }

    fn text_rect(&self) -> Rect {
        let inner = self.layout.work_inner();
        let bar = if self.bar_visible() {
            self.config.font.height + 2
        } else {
            0
        };
        Rect::new(inner.x, inner.y, inner.w, inner.h - bar)
    }

    fn gutter(&self) -> i32 {
        if !self.line_numbers || self.hex().is_some() {
            return 0;
        }
        let digits = self.line_count().to_string().len().max(3) as i32;
        (digits + 1) * self.config.font.width
    }

    fn text_x(&self) -> i32 {
        self.text_rect().x + MARGIN + self.gutter()
    }

    fn rows(&self) -> usize {
        (self.text_rect().h / self.config.font.height).max(1) as usize
    }

    fn cols(&self) -> usize {
        ((self.text_rect().w - MARGIN - self.gutter()) / self.config.font.width).max(1) as usize
    }

    fn widest_visible(&self) -> usize {
        if let Some(h) = self.hex() {
            return h.width();
        }
        (self.top..(self.top + self.rows()).min(self.line_count()))
            .map(|l| self.glyphs(l).last().map_or(0, |g| g.col + g.width))
            .max()
            .unwrap_or(0)
    }

    fn clamp_scroll(&mut self) {
        self.top = self.top.min(self.row_count().saturating_sub(self.rows()));
    }

    fn scroll_to_caret(&mut self) {
        let (line, col) = (self.row_of(self.caret), self.caret_col());
        let (rows, cols) = (self.rows(), self.cols());
        self.top = self.top.clamp(line.saturating_sub(rows - 1), line);
        self.left = self.left.clamp(col.saturating_sub(cols - 1), col);
    }

    fn pos_at(&self, x: i32, y: i32) -> usize {
        let (area, font) = (self.text_rect(), &self.config.font);
        let row = ((y - area.y) / font.height).clamp(0, self.rows() as i32 - 1) as usize;
        if let Some(h) = self.hex() {
            return self.hex_pos_at(h, self.top + row, self.col_at(x));
        }
        let line = (self.top + row).min(self.line_count() - 1);
        let col = ((x - self.text_x() + font.width / 2) / font.width).max(0) as usize + self.left;
        self.line_start(line) + byte_at_col(&self.glyphs(line), col, self.line_len(line))
    }

    fn draw_text(&self, canvas: &mut Canvas) {
        canvas.fill(self.layout.work_inner(), WHITE);
        if let Some(h) = self.hex() {
            return self.draw_hex(canvas, h);
        }
        let caret_line = self.caret_line();
        for row in 0..self.rows().min(self.line_count() - self.top) {
            let line = self.top + row;
            let y = self.text_rect().y + row as i32 * self.config.font.height;
            self.draw_line_furniture(canvas, line, y);
            let glyphs = self.glyphs(line);
            self.draw_selection(canvas, line, &glyphs, y);
            for g in glyphs.iter().filter(|g| g.ch != '\t') {
                self.draw_cell(canvas, y, g.col, g.ch, BLACK);
            }
            if line == caret_line {
                let rel = self.caret - self.line_start(line);
                let ch = glyphs.iter().find(|g| g.byte == rel).map_or(' ', |g| g.ch);
                self.draw_caret(canvas, y, col_of(&glyphs, rel), ch);
            }
        }
    }

    fn draw_line_furniture(&self, canvas: &mut Canvas, line: usize, y: i32) {
        let (font, area) = (&self.config.font, self.text_rect());
        if self
            .doc
            .borrow()
            .marks
            .iter()
            .any(|m| self.line_of(*m) == line)
        {
            canvas.fill(Rect::new(area.x, y, MARGIN - 1, font.height), DARK_BLUE);
        }
        if self.line_numbers {
            let number = (line + 1).to_string();
            let x = self.text_x() - font.width - font.str_width(&number);
            font.draw_str(canvas, x, y, &number, GREY4);
        }
    }

    fn draw_selection(&self, canvas: &mut Canvas, line: usize, glyphs: &[Glyph], y: i32) {
        let Some(sel) = &self.sel else { return };
        let start = self.line_start(line);
        let selected = glyphs
            .iter()
            .filter(|g| sel.contains(&(start + g.byte)))
            .map(|g| (g.col, g.width));
        let end = self.line_end(line);
        let newline =
            (sel.contains(&end) && end < self.len()).then(|| (col_of(glyphs, end - start), 1));
        for (col, width) in selected.chain(newline) {
            if let Some(x) = self.cell_x(col) {
                let font = &self.config.font;
                canvas.fill(
                    Rect::new(x, y, font.width * width as i32, font.height),
                    LIGHT_BLUE,
                );
            }
        }
    }

    fn cell_x(&self, col: usize) -> Option<i32> {
        let col = col.checked_sub(self.left).filter(|c| *c < self.cols())?;
        Some(self.text_x() + col as i32 * self.config.font.width)
    }

    fn draw_cell(&self, canvas: &mut Canvas, y: i32, col: usize, ch: char, fg: u32) {
        if let Some(x) = self.cell_x(col) {
            self.config.font.draw_char(canvas, x, y, ch, fg);
        }
    }

    fn draw_caret(&self, canvas: &mut Canvas, y: i32, col: usize, ch: char) {
        let Some(x) = self.cell_x(col) else { return };
        let font = &self.config.font;
        let cell = Rect::new(x, y, font.width, font.height);
        if !self.focused || self.mini.is_some() {
            canvas.frame(cell, RED);
            return;
        }
        let cell = if self.overwrite {
            cell
        } else {
            Rect::new(x, y, font.width / 4, font.height)
        };
        canvas.fill(cell, RED);
        if self.overwrite {
            font.draw_char(canvas, x, y, if ch == '\t' { ' ' } else { ch }, WHITE);
        }
    }
}

fn layout_line(line: &[u8]) -> Vec<Glyph> {
    let mut out = Vec::new();
    let (mut byte, mut col) = (0, 0);
    let mut push = |ch: char, len: usize| {
        let width = if ch == '\t' { TAB - col % TAB } else { 1 };
        out.push(Glyph {
            byte,
            col,
            width,
            ch,
        });
        byte += len;
        col += width;
    };
    for chunk in line.utf8_chunks() {
        chunk.valid().chars().for_each(|c| push(c, c.len_utf8()));
        chunk.invalid().iter().for_each(|b| push(char::from(*b), 1));
    }
    out
}

fn col_of(glyphs: &[Glyph], byte: usize) -> usize {
    glyphs
        .iter()
        .find(|g| g.byte >= byte)
        .map_or_else(|| glyphs.last().map_or(0, |g| g.col + g.width), |g| g.col)
}

fn byte_at_col(glyphs: &[Glyph], col: usize, line_len: usize) -> usize {
    glyphs
        .iter()
        .find(|g| g.col + g.width > col)
        .map_or(line_len, |g| g.byte)
}

#[cfg(test)]
fn test_editor(text: &str, caret: usize) -> Editor {
    let mut ed = Editor::new(text.as_bytes().to_vec(), None, Rc::new(Config::builtin()));
    ed.caret = caret;
    ed
}

#[cfg(test)]
fn test_bytes(bytes: &[u8]) -> Editor {
    Editor::new(bytes.to_vec(), None, Rc::new(Config::builtin()))
}

#[cfg(test)]
fn run_str(ed: &mut Editor, src: &str) -> Action {
    ed.run(&crate::command::parse(src).expect("valid command"))
}

/// The editor as one of the windows [`wimp::frontend::run`] shows.
impl wimp::app::View for Editor {
    fn handle(&mut self, input: Input) -> Action {
        Editor::handle(self, input)
    }

    fn draw(&self, canvas: &mut Canvas) {
        Editor::draw(self, canvas);
    }

    fn title(&self) -> String {
        Editor::title(self)
    }

    fn report(&mut self, message: String) {
        self.say(message);
    }

    fn new_window(&mut self) -> Option<Editor> {
        let mut editor = Editor::new(Vec::new(), None, Rc::clone(&self.config));
        editor.clipboard = Rc::clone(&self.clipboard);
        Some(editor)
    }

    /// A file another application hands over, a file manager's double
    /// click: in this window while it is untouched, else in a new one.
    fn open_file(&mut self, path: &Path) -> Action {
        self.open_window(path.to_owned())
    }

    /// The open file picker lists `dir` once a shared session's host
    /// lent its files.
    fn files_arrived(&mut self, dir: &Path) -> Action {
        if let Some((picker, _)) = &mut self.picker {
            picker.files_arrived(dir);
        }
        Action::None
    }

    fn snapshot(&self) -> Option<Vec<u8>> {
        self.kept()
    }

    fn absorb(&mut self, snapshot: &[u8]) -> bool {
        self.take_in(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(ks: &[Key]) -> Vec<Input> {
        ks.iter().map(|k| Input::Key(Stroke::plain(*k))).collect()
    }

    #[test]
    fn editing() {
        let typed: Vec<Input> = "zap".chars().map(Input::Char).collect();
        let cases: Vec<(&str, usize, Vec<Input>, &str, usize)> = vec![
            ("", 0, typed, "zap", 3),
            ("ab", 1, keys(&[Key::Return]), "a\nb", 2),
            ("  ab", 4, keys(&[Key::Return]), "  ab\n  ", 7),
            ("ab", 2, keys(&[Key::Backspace]), "a", 1),
            ("ab", 0, keys(&[Key::Backspace]), "ab", 0),
            ("ab", 0, keys(&[Key::Delete]), "b", 0),
            ("a\nb", 1, keys(&[Key::Delete]), "ab", 1),
            ("aäb", 3, keys(&[Key::Backspace]), "ab", 1),
            ("aäb", 1, keys(&[Key::Delete]), "ab", 1),
            ("x", 0, keys(&[Key::Tab]), "\tx", 1),
            (
                "ab",
                1,
                vec![Input::Key(Stroke::plain(Key::Insert)), Input::Char('X')],
                "aX",
                2,
            ),
            (
                "a\n",
                1,
                vec![Input::Key(Stroke::plain(Key::Insert)), Input::Char('X')],
                "aX\n",
                2,
            ),
        ];
        for (start, caret, inputs, want, want_caret) in cases {
            let mut ed = test_editor(start, caret);
            for i in inputs {
                ed.handle(i);
            }
            assert_eq!(
                String::from_utf8_lossy(&ed.text()),
                want,
                "from {start:?}@{caret}"
            );
            assert_eq!(ed.caret(), want_caret, "caret, from {start:?}@{caret}");
        }
    }

    #[test]
    fn movement() {
        let text = "hello\nhi\nworld\n\tx";
        let cases = [
            (0, vec![Key::Right, Key::Right], 2),
            (6, vec![Key::Left], 5),
            (4, vec![Key::Down], 8),
            (4, vec![Key::Down, Key::Down], 13),
            (13, vec![Key::Up, Key::Up], 4),
            (2, vec![Key::End], 5),
            (8, vec![Key::Home], 6),
            (13, vec![Key::Down], 15),
            (16, vec![Key::Up], 14),
            (0, vec![Key::Up], 0),
            (17, vec![Key::Right], 17),
        ];
        for (caret, ks, want) in cases {
            let mut ed = test_editor(text, caret);
            for i in keys(&ks) {
                ed.handle(i);
            }
            assert_eq!(ed.caret(), want, "{ks:?} from {caret}");
        }
    }

    type ByteColWidth = (usize, usize, usize);

    #[test]
    fn line_layout() {
        let cases: [(&[u8], &[ByteColWidth]); 3] = [
            (b"ab", &[(0, 0, 1), (1, 1, 1)]),
            (b"a\tb", &[(0, 0, 1), (1, 1, 7), (2, 8, 1)]),
            (b"\xe4\xc3\xa4", &[(0, 0, 1), (1, 1, 1)]),
        ];
        for (line, want) in cases {
            let got: Vec<_> = layout_line(line)
                .iter()
                .map(|g| (g.byte, g.col, g.width))
                .collect();
            assert_eq!(got, want, "{line:?}");
        }
        assert_eq!(
            layout_line(b"\xe4")[0].ch,
            'ä',
            "invalid UTF-8 shows as Latin-1"
        );
    }

    #[test]
    fn furniture_clicks() {
        let press = |x, y, button| Input::Press { x, y, button };
        let cases = [
            (press(5, 5, Button::Select), Action::Back),
            (press(30, 5, Button::Select), Action::Close),
            (press(630, 5, Button::Select), Action::ToggleSize),
            (press(300, 10, Button::Select), Action::Move),
            (press(630, 470, Button::Select), Action::ResizeDrag),
            (press(300, 200, Button::Menu), Action::Redraw),
            (Input::CloseRequest, Action::Close),
        ];
        for (input, want) in cases {
            assert_eq!(test_editor("", 0).handle(input), want, "{input:?}");
        }
    }

    #[test]
    fn adjust_reverses_scroll_arrows() {
        let text = "x\n".repeat(200);
        let cases = [
            (Button::Select, 630, 470 - 30, 1),
            (Button::Adjust, 630, 30, 1),
            (Button::Adjust, 630, 470 - 30, 0),
        ];
        for (button, x, y, want_top) in cases {
            let mut ed = test_editor(&text, 0);
            ed.handle(Input::Press { x, y, button });
            assert_eq!(ed.top, want_top, "{button:?} at y={y}");
        }
    }

    #[test]
    fn dragging_the_sliders_scrolls() {
        let mut ed = test_editor(&format!("{}\n", "x".repeat(300)).repeat(200), 0);
        let v = ed.slider_rect(true);
        let (x, y) = (v.x + v.w / 2, v.y + 2);
        ed.handle(Input::Press {
            x,
            y,
            button: Button::Select,
        });
        assert_eq!(ed.top, 0, "grabbing does not page");
        ed.handle(Input::Motion { x, y: y + 100 });
        let dragged = ed.top;
        assert!(dragged > 30, "top follows the pointer: {dragged}");
        ed.handle(Input::Motion { x, y: 10_000 });
        assert_eq!(ed.top, ed.row_count() - ed.rows(), "clamped at the end");
        ed.handle(Input::Motion { x, y });
        assert_eq!(ed.top, 0, "and back");
        ed.handle(Input::Release {
            button: Button::Select,
        });
        ed.handle(Input::Motion { x, y: y + 100 });
        assert_eq!(ed.top, 0, "released");

        let h = ed.slider_rect(false);
        let (x, y) = (h.x + 2, h.y + h.h / 2);
        ed.handle(Input::Press {
            x,
            y,
            button: Button::Select,
        });
        ed.handle(Input::Motion { x: x + 150, y });
        assert!(ed.left > 0, "horizontal slider drags too");
    }

    #[test]
    fn clicking_beside_the_slider_pages() {
        let mut ed = test_editor(&"x\n".repeat(200), 0);
        let v = ed.slider_rect(true);
        ed.handle(Input::Press {
            x: v.x + v.w / 2,
            y: v.bottom() + 20,
            button: Button::Select,
        });
        assert_eq!(ed.top, ed.rows());
    }

    #[test]
    fn click_places_caret() {
        let mut ed = test_editor("hello\nworld", 0);
        let inner = ed.layout.work_inner();
        ed.handle(Input::Press {
            x: inner.x + MARGIN + 2 * 8 + 1,
            y: inner.y + 16 + 3,
            button: Button::Select,
        });
        assert_eq!(ed.caret(), 8);
    }

    #[test]
    fn line_numbers_shift_text() {
        let mut ed = test_editor("hello\nworld", 0);
        run_str(&mut ed, "LINENOS 1");
        let inner = ed.layout.work_inner();
        let x = inner.x + MARGIN + 4 * 8 + 2 * 8 + 1;
        ed.handle(Input::Press {
            x,
            y: inner.y + 3,
            button: Button::Select,
        });
        assert_eq!(ed.caret(), 2, "gutter of 3 digits plus a space");
    }

    #[test]
    fn title_marks_modified() {
        let mut ed = Editor::new(
            Vec::new(),
            Some("/tmp/a".into()),
            Rc::new(Config::builtin()),
        );
        assert_eq!(ed.title(), "/tmp/a");
        ed.handle(Input::Char('x'));
        assert_eq!(ed.title(), "/tmp/a *");
    }

    #[test]
    fn unbound_keys_say_so_in_keys_file_notation() {
        let mut ed = test_editor("", 0);
        ed.handle(Input::Key(Stroke {
            key: Key::F(12),
            shift: true,
            ctrl: true,
        }));
        assert_eq!(
            ed.message.as_deref(),
            Some("scF12 is not bound; ^H shows all keys")
        );
    }

    #[test]
    fn views_follow_each_others_edits() {
        let mut a = test_editor("hello world", 6);
        let mut b = a.new_view();
        b.handle(Input::Key(Stroke::plain(Key::End)));
        assert_eq!(b.caret(), 11);
        for c in "big ".chars() {
            a.handle(Input::Char(c));
        }
        b.sync();
        assert_eq!(
            (b.text(), b.caret()),
            (b"hello big world".to_vec(), 15),
            "B's caret moved along"
        );
        run_str(&mut b, "FASTUNDO");
        a.sync();
        assert_eq!(
            (a.text(), a.caret()),
            (b"hello world".to_vec(), 6),
            "undo is shared"
        );
    }

    #[test]
    fn only_the_last_view_asks_before_closing() {
        let mut a = test_editor("", 0);
        a.handle(Input::Char('x'));
        let mut b = a.new_view();
        assert_eq!(
            b.handle(Input::CloseRequest),
            Action::Close,
            "another view remains"
        );
        drop(b);
        assert_eq!(
            a.handle(Input::CloseRequest),
            Action::Redraw,
            "last view asks"
        );
    }
}
