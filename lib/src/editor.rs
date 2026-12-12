//! A Zap text window: document, caret, selection, scrolling, furniture,
//! menus and the minibuffer. Keys, menu entries and the command prompt all
//! run Zap commands, see [`commands`].

mod commands;
mod hex;
mod minibuf;
mod modes;
mod popups;
mod select;

use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use crate::canvas::{Canvas, Rect};
use crate::clipboard::{Clipboard, Memory};
use crate::config::Config;
use crate::furniture::{self, Extent, Furniture, Layout, Part};
use crate::gap::GapBuffer;
use crate::keymap::{Key, Stroke};
use crate::palette::{BLACK, DARK_BLUE, GREY4, LIGHT_BLUE, RED, WHITE};
use crate::undo::{Edit, History};
use commands::Recorded;
use hex::Pane;
use minibuf::Mini;
use modes::Mode;
use popups::Popups;

const TAB: usize = 8;
const MARGIN: i32 = 4;
const WHEEL_LINES: i32 = 3;

/// Mouse buttons by their RISC OS names (left, middle, right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Select,
    Menu,
    Adjust,
}

/// Toolkit-independent input event, coordinates in logical window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Char(char),
    Key(Stroke),
    Press {
        x: i32,
        y: i32,
        button: Button,
    },
    /// Follows a `Press` when it was the `count`th click in quick succession.
    Repeat {
        x: i32,
        y: i32,
        count: u8,
    },
    Release {
        button: Button,
    },
    Motion {
        x: i32,
        y: i32,
    },
    Wheel(i32),
    Resize {
        w: i32,
        h: i32,
    },
    Focus(bool),
    /// The window manager asks to close the window.
    CloseRequest,
}

/// What the front end has to do after an input was handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Redraw,
    Close,
    ToggleSize,
    Move,
    ResizeDrag,
}

impl Action {
    /// Keeps the more significant of two actions: anything the front end
    /// must do beats a redraw, which beats nothing.
    fn and(self, next: Action) -> Action {
        match (self, next) {
            (a, Action::None) => a,
            (Action::None | Action::Redraw, b) => b,
            (a, _) => a,
        }
    }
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
    clipboard: Box<dyn Clipboard>,
    doc: GapBuffer,
    path: Option<PathBuf>,
    modified: bool,
    lines: Vec<usize>,
    caret: usize,
    goal_col: Option<usize>,
    sel: Option<Range<usize>>,
    anchor: Option<usize>,
    dragging: bool,
    top: usize,
    left: usize,
    layout: Layout,
    focused: bool,
    history: History,
    overwrite: bool,
    read_only: bool,
    line_numbers: bool,
    auto_indent: bool,
    tabs_as_spaces: bool,
    marks: Vec<usize>,
    learning: Option<Vec<Recorded>>,
    learned: Vec<Recorded>,
    popups: Popups,
    mini: Option<Mini>,
    message: Option<String>,
    last_search: Option<String>,
    mode: Mode,
    big_endian: bool,
    pane: Pane,
    digit: usize,
}

impl Editor {
    /// Creates a window showing `bytes`, saved to `path`.
    pub fn new(bytes: Vec<u8>, path: Option<PathBuf>, config: Rc<Config>) -> Self {
        let binary = bytes.iter().take(8192).any(|b| *b == 0);
        let mut ed = Self {
            config,
            clipboard: Box::new(Memory::default()),
            doc: GapBuffer::from_bytes(bytes),
            path,
            modified: false,
            lines: Vec::new(),
            caret: 0,
            goal_col: None,
            sel: None,
            anchor: None,
            dragging: false,
            top: 0,
            left: 0,
            layout: Layout { w: 640, h: 480 },
            focused: true,
            history: History::default(),
            overwrite: false,
            read_only: false,
            line_numbers: false,
            auto_indent: true,
            tabs_as_spaces: false,
            marks: Vec::new(),
            learning: None,
            learned: Vec::new(),
            popups: Popups::default(),
            mini: None,
            message: None,
            last_search: None,
            mode: Mode::Text,
            big_endian: false,
            pane: Pane::Hex,
            digit: 0,
        };
        ed.reindex();
        if binary {
            ed.set_mode(Mode::Hex(1));
        }
        ed
    }

    /// Opens `path`; a missing file gives an empty document that saves there.
    pub fn open(path: PathBuf, config: Rc<Config>) -> io::Result<Self> {
        let bytes = match std::fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            other => other?,
        };
        Ok(Self::new(bytes, Some(path), config))
    }

    /// Uses `clipboard` instead of the process-private default.
    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        self.clipboard = clipboard;
    }

    /// Document content.
    pub fn text(&self) -> Vec<u8> {
        self.doc.to_vec()
    }

    /// Caret position as a byte offset.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Window title the way Zap shows it: filename, ` *` when modified.
    pub fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .map_or("<Untitled>".into(), |p| p.display().to_string());
        if self.modified {
            format!("{name} *")
        } else {
            name
        }
    }

    /// Handles one input event.
    pub fn handle(&mut self, input: Input) -> Action {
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
        self.popups.draw(canvas, &self.config.font);
    }

    fn dispatch(&mut self, input: Input) -> Action {
        match input {
            Input::Char(_) if self.popups.is_open() => Action::None,
            Input::Char(c) if self.mini.is_some() => self.mini_char(c),
            Input::Char(c) => {
                self.record(Recorded::Char(c));
                self.type_char(c)
            }
            Input::Key(stroke) => self.key(stroke),
            Input::Press { x, y, button } => self.press(x, y, button),
            Input::Repeat { x, y, count } => self.multi_click(x, y, count),
            Input::Release { .. } => {
                self.dragging = false;
                self.anchor = None;
                Action::None
            }
            Input::Motion { x, y } if self.popups.is_open() => self.menu_motion(x, y),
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
        if self.mini.is_some() {
            return self.mini_key(stroke);
        }
        let config = Rc::clone(&self.config);
        match config.keys.get(&stroke) {
            Some(calls) => {
                self.record(Recorded::Calls(calls.to_vec()));
                self.run(calls)
            }
            None => Action::None,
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
            Some(Part::VWell) => self.page_vertical(y, reverse),
            Some(Part::Left) => self.scroll_cols(-reverse),
            Some(Part::Right) => self.scroll_cols(reverse),
            Some(Part::HWell) => self.page_horizontal(x, reverse),
            Some(Part::Work) => self.click_text(x, y, button),
            Some(Part::Back) | None => Action::None,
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
                self.row_start(pos)..(self.row_start(pos) + hex::ROW_BYTES).min(self.doc.len()),
            ),
            _ => Action::None,
        }
    }

    fn request_close(&mut self) -> Action {
        if self.modified {
            return self.open_prompt(minibuf::Prompt::ConfirmClose, "");
        }
        Action::Close
    }

    fn insert(&mut self, bytes: &[u8]) -> Action {
        if self.read_only {
            return Action::None;
        }
        let edit = Edit::Insert {
            pos: self.caret,
            bytes: bytes.to_vec(),
        };
        self.history.record(edit.clone());
        self.apply(&edit)
    }

    fn delete(&mut self, r: Range<usize>) -> Action {
        if r.is_empty() || self.read_only {
            return Action::None;
        }
        let edit = Edit::Delete {
            pos: r.start,
            bytes: self.doc.range(r).into_owned(),
        };
        self.history.record(edit.clone());
        self.apply(&edit)
    }

    fn apply(&mut self, edit: &Edit) -> Action {
        let (pos, removed, inserted) = match edit {
            Edit::Insert { pos, bytes } => {
                self.doc.insert(*pos, bytes);
                (*pos, 0, bytes.len())
            }
            Edit::Delete { pos, bytes } => {
                self.doc.delete(*pos..pos + bytes.len());
                (*pos, bytes.len(), 0)
            }
            Edit::Replace { pos, old, new } => {
                self.doc.delete(*pos..pos + old.len());
                self.doc.insert(*pos, new);
                (*pos, old.len(), new.len())
            }
        };
        self.caret = pos + inserted;
        self.shift_marks(pos, removed, inserted);
        self.sel = None;
        self.anchor = None;
        self.modified = true;
        self.goal_col = None;
        self.reindex();
        self.scroll_to_caret();
        Action::Redraw
    }

    fn move_to(&mut self, pos: usize) -> Action {
        let pos = pos.min(self.doc.len());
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
            .unwrap_or_else(|| col_of(&self.glyphs(line), self.caret - self.lines[line]));
        self.goal_col = Some(goal);
        let target = line.saturating_add_signed(delta).min(self.lines.len() - 1);
        self.caret =
            self.lines[target] + byte_at_col(&self.glyphs(target), goal, self.line_len(target));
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

    fn page_vertical(&mut self, y: i32, reverse: i32) -> Action {
        let s = furniture::slider(self.layout.rect(Part::VWell), self.extents().0, true);
        let dir = if y < s.y { -1 } else { 1 };
        self.scroll_by(dir * reverse * self.rows() as i32)
    }

    fn page_horizontal(&mut self, x: i32, reverse: i32) -> Action {
        let s = furniture::slider(self.layout.rect(Part::HWell), self.extents().1, false);
        let dir = if x < s.x { -1 } else { 1 };
        self.scroll_cols(dir * reverse * self.cols() as i32)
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

    fn reindex(&mut self) {
        self.lines = std::iter::once(0)
            .chain(
                self.doc
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| *b == b'\n')
                    .map(|(i, _)| i + 1),
            )
            .collect();
    }

    fn line_of(&self, pos: usize) -> usize {
        self.lines.partition_point(|&s| s <= pos) - 1
    }

    fn caret_line(&self) -> usize {
        self.line_of(self.caret)
    }

    fn line_end(&self, line: usize) -> usize {
        self.lines
            .get(line + 1)
            .map_or(self.doc.len(), |next| next - 1)
    }

    fn line_len(&self, line: usize) -> usize {
        self.line_end(line) - self.lines[line]
    }

    fn glyphs(&self, line: usize) -> Vec<Glyph> {
        layout_line(&self.doc.range(self.lines[line]..self.line_end(line)))
    }

    fn prev(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => pos.saturating_sub(self.step()),
            None => self.text_prev(pos),
        }
    }

    fn next(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => (pos + self.step()).min(self.doc.len()),
            None => self.text_next(pos),
        }
    }

    fn text_prev(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let rel = pos - self.lines[line];
        if rel == 0 {
            return pos.saturating_sub(1);
        }
        self.lines[line]
            + self
                .glyphs(line)
                .iter()
                .rev()
                .find(|g| g.byte < rel)
                .map_or(0, |g| g.byte)
    }

    fn text_next(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let (rel, len) = (pos - self.lines[line], self.line_len(line));
        if rel >= len {
            return (pos + 1).min(self.doc.len());
        }
        self.lines[line]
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
        let digits = self.lines.len().to_string().len().max(3) as i32;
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
        (self.top..(self.top + self.rows()).min(self.lines.len()))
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
        let line = (self.top + row).min(self.lines.len() - 1);
        let col = ((x - self.text_x() + font.width / 2) / font.width).max(0) as usize + self.left;
        self.lines[line] + byte_at_col(&self.glyphs(line), col, self.line_len(line))
    }

    fn draw_text(&self, canvas: &mut Canvas) {
        canvas.fill(self.layout.work_inner(), WHITE);
        if let Some(h) = self.hex() {
            return self.draw_hex(canvas, h);
        }
        let caret_line = self.caret_line();
        for row in 0..self.rows().min(self.lines.len() - self.top) {
            let line = self.top + row;
            let y = self.text_rect().y + row as i32 * self.config.font.height;
            self.draw_line_furniture(canvas, line, y);
            let glyphs = self.glyphs(line);
            self.draw_selection(canvas, line, &glyphs, y);
            for g in glyphs.iter().filter(|g| g.ch != '\t') {
                self.draw_cell(canvas, y, g.col, g.ch, BLACK);
            }
            if line == caret_line {
                let rel = self.caret - self.lines[line];
                let ch = glyphs.iter().find(|g| g.byte == rel).map_or(' ', |g| g.ch);
                self.draw_caret(canvas, y, col_of(&glyphs, rel), ch);
            }
        }
    }

    fn draw_line_furniture(&self, canvas: &mut Canvas, line: usize, y: i32) {
        let (font, area) = (&self.config.font, self.text_rect());
        if self.marks.iter().any(|m| self.line_of(*m) == line) {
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
        let start = self.lines[line];
        let selected = glyphs
            .iter()
            .filter(|g| sel.contains(&(start + g.byte)))
            .map(|g| (g.col, g.width));
        let end = self.line_end(line);
        let newline =
            (sel.contains(&end) && end < self.doc.len()).then(|| (col_of(glyphs, end - start), 1));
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
fn run_str(ed: &mut Editor, src: &str) -> Action {
    ed.run(&crate::command::parse(src).expect("valid command"))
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
    fn closing_modified_asks_first() {
        let cases = [('y', Action::Close), ('n', Action::Redraw)];
        for (answer, want) in cases {
            let mut ed = test_editor("", 0);
            ed.handle(Input::Char('x'));
            assert_eq!(
                ed.handle(Input::CloseRequest),
                Action::Redraw,
                "prompt instead of closing"
            );
            assert_eq!(ed.handle(Input::Char(answer)), want, "answer {answer}");
            assert!(ed.mini.is_none());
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
    fn actions_combine_by_significance() {
        let cases = [
            (Action::None, Action::Redraw, Action::Redraw),
            (Action::Redraw, Action::None, Action::Redraw),
            (Action::Redraw, Action::Close, Action::Close),
            (Action::Close, Action::Redraw, Action::Close),
        ];
        for (a, b, want) in cases {
            assert_eq!(a.and(b), want, "{a:?} and {b:?}");
        }
    }
}
