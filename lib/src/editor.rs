//! A Zap text window: document, caret, scrolling, furniture and menus.

use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use crate::canvas::{Canvas, Rect};
use crate::font::Font;
use crate::furniture::{self, Extent, Furniture, Layout, Part};
use crate::gap::GapBuffer;
use crate::menu::{Item, Menu, Open};
use crate::palette::{BLACK, RED, WHITE};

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

/// Non-text keys the editor understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Return,
    Tab,
    Escape,
    F3,
}

/// Toolkit-independent input event, coordinates in window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Char(char),
    Key(Key),
    Press { x: i32, y: i32, button: Button },
    Motion { x: i32, y: i32 },
    Wheel(i32),
    Resize { w: i32, h: i32 },
    Focus(bool),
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
    Save,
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
    font: Rc<Font>,
    doc: GapBuffer,
    path: Option<PathBuf>,
    modified: bool,
    lines: Vec<usize>,
    caret: usize,
    goal_col: Option<usize>,
    top: usize,
    left: usize,
    layout: Layout,
    focused: bool,
    menu: Option<Open>,
}

impl Editor {
    /// Creates a window showing `bytes`, saved to `path` on F3.
    pub fn new(bytes: Vec<u8>, path: Option<PathBuf>, font: Rc<Font>) -> Self {
        let mut ed = Self {
            font,
            doc: GapBuffer::from_bytes(bytes),
            path,
            modified: false,
            lines: Vec::new(),
            caret: 0,
            goal_col: None,
            top: 0,
            left: 0,
            layout: Layout { w: 640, h: 480 },
            focused: true,
            menu: None,
        };
        ed.reindex();
        ed
    }

    /// Opens `path`; a missing file gives an empty document that saves there.
    pub fn open(path: PathBuf, font: Rc<Font>) -> io::Result<Self> {
        let bytes = match std::fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            other => other?,
        };
        Ok(Self::new(bytes, Some(path), font))
    }

    /// Writes the document to its path.
    pub fn save(&mut self) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("no filename"))?;
        std::fs::write(path, self.doc.to_vec())?;
        self.modified = false;
        Ok(())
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
        match input {
            Input::Char(c) => self.insert(c.encode_utf8(&mut [0; 4]).as_bytes()),
            Input::Key(k) => self.key(k),
            Input::Press { x, y, button } => self.press(x, y, button),
            Input::Motion { x, y } => self.motion(x, y),
            Input::Wheel(dy) => self.scroll_by(-dy * WHEEL_LINES),
            Input::Resize { w, h } => {
                self.layout = Layout { w, h };
                self.menu = None;
                self.clamp_scroll();
                Action::Redraw
            }
            Input::Focus(f) => {
                self.focused = f;
                Action::Redraw
            }
        }
    }

    /// Draws the whole window; the canvas is the window's surface.
    pub fn draw(&self, canvas: &mut Canvas) {
        self.draw_text(canvas);
        let (vertical, horizontal) = self.extents();
        let f = Furniture {
            title: &self.title(),
            focused: self.focused,
            vertical,
            horizontal,
        };
        furniture::draw(canvas, &self.layout, &self.font, &f);
        if let Some(menu) = &self.menu {
            menu.draw(canvas, &self.font);
        }
    }

    fn key(&mut self, k: Key) -> Action {
        if self.menu.is_some() {
            if k == Key::Escape {
                self.menu = None;
            }
            return Action::Redraw;
        }
        match k {
            Key::Left => self.move_to(self.prev(self.caret)),
            Key::Right => self.move_to(self.next(self.caret)),
            Key::Up => self.move_lines(-1),
            Key::Down => self.move_lines(1),
            Key::PageUp => self.move_lines(-(self.rows() as isize)),
            Key::PageDown => self.move_lines(self.rows() as isize),
            Key::Home => self.move_to(self.lines[self.caret_line()]),
            Key::End => self.move_to(self.line_end(self.caret_line())),
            Key::Backspace => self.delete(self.prev(self.caret)..self.caret),
            Key::Delete => self.delete(self.caret..self.next(self.caret)),
            Key::Return => self.insert(b"\n"),
            Key::Tab => self.insert(b"\t"),
            Key::Escape => Action::None,
            Key::F3 => Action::Save,
        }
    }

    fn press(&mut self, x: i32, y: i32, button: Button) -> Action {
        if let Some(menu) = self.menu.take() {
            return self.menu_press(menu, x, y, button);
        }
        if button == Button::Menu {
            let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
            self.menu = Some(Open::new(window_menu(), x, y, bounds, &self.font));
            return Action::Redraw;
        }
        let reverse = if button == Button::Adjust { -1 } else { 1 };
        match self.layout.hit(x, y) {
            Some(Part::Close) => Action::Close,
            Some(Part::Toggle) => Action::ToggleSize,
            Some(Part::Title) => Action::Move,
            Some(Part::Resize) => Action::ResizeDrag,
            Some(Part::Up) => self.scroll_by(-reverse),
            Some(Part::Down) => self.scroll_by(reverse),
            Some(Part::VWell) => self.page_vertical(y, reverse),
            Some(Part::Left) => self.scroll_cols(-reverse),
            Some(Part::Right) => self.scroll_cols(reverse),
            Some(Part::HWell) => self.page_horizontal(x, reverse),
            Some(Part::Work) => self.move_to(self.pos_at(x, y)),
            Some(Part::Back) | None => Action::None,
        }
    }

    fn menu_press(&mut self, menu: Open, x: i32, y: i32, button: Button) -> Action {
        let keep_open = match menu.hit(x, y) {
            Some(i) => menu.menu.items[i].submenu || button == Button::Adjust,
            None => menu.frame.contains(x, y),
        };
        if keep_open {
            self.menu = Some(menu);
        }
        Action::Redraw
    }

    fn motion(&mut self, x: i32, y: i32) -> Action {
        let Some(menu) = &mut self.menu else {
            return Action::None;
        };
        let lit = menu.hit(x, y);
        if lit == menu.highlight {
            return Action::None;
        }
        menu.highlight = lit;
        Action::Redraw
    }

    fn insert(&mut self, bytes: &[u8]) -> Action {
        self.doc.insert(self.caret, bytes);
        self.caret += bytes.len();
        self.edited()
    }

    fn delete(&mut self, r: std::ops::Range<usize>) -> Action {
        if r.is_empty() {
            return Action::None;
        }
        self.caret = r.start;
        self.doc.delete(r);
        self.edited()
    }

    fn edited(&mut self) -> Action {
        self.modified = true;
        self.goal_col = None;
        self.reindex();
        self.scroll_to_caret();
        Action::Redraw
    }

    fn move_to(&mut self, pos: usize) -> Action {
        self.caret = pos.min(self.doc.len());
        self.goal_col = None;
        self.scroll_to_caret();
        Action::Redraw
    }

    fn move_lines(&mut self, delta: isize) -> Action {
        let line = self.caret_line();
        let goal = self
            .goal_col
            .unwrap_or_else(|| col_of(&self.glyphs(line), self.caret - self.lines[line]));
        self.goal_col = Some(goal);
        let target = line.saturating_add_signed(delta).min(self.lines.len() - 1);
        self.caret =
            self.lines[target] + byte_at_col(&self.glyphs(target), goal, self.line_len(target));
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
            total: self.lines.len() as i32,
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

    fn caret_line(&self) -> usize {
        self.lines.partition_point(|&s| s <= self.caret) - 1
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
        let line = self.lines.partition_point(|&s| s <= pos) - 1;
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

    fn next(&self, pos: usize) -> usize {
        let line = self.lines.partition_point(|&s| s <= pos) - 1;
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

    fn rows(&self) -> usize {
        (self.layout.work_inner().h / self.font.height).max(1) as usize
    }

    fn cols(&self) -> usize {
        ((self.layout.work_inner().w - MARGIN) / self.font.width).max(1) as usize
    }

    fn widest_visible(&self) -> usize {
        (self.top..(self.top + self.rows()).min(self.lines.len()))
            .map(|l| self.glyphs(l).last().map_or(0, |g| g.col + g.width))
            .max()
            .unwrap_or(0)
    }

    fn clamp_scroll(&mut self) {
        self.top = self.top.min(self.lines.len().saturating_sub(self.rows()));
    }

    fn scroll_to_caret(&mut self) {
        let line = self.caret_line();
        let col = col_of(&self.glyphs(line), self.caret - self.lines[line]);
        let (rows, cols) = (self.rows(), self.cols());
        self.top = self.top.clamp(line.saturating_sub(rows - 1), line);
        self.left = self.left.clamp(col.saturating_sub(cols - 1), col);
    }

    fn pos_at(&self, x: i32, y: i32) -> usize {
        let inner = self.layout.work_inner();
        let row = ((y - inner.y) / self.font.height).max(0) as usize;
        let line = (self.top + row).min(self.lines.len() - 1);
        let col = ((x - inner.x - MARGIN + self.font.width / 2) / self.font.width).max(0) as usize
            + self.left;
        self.lines[line] + byte_at_col(&self.glyphs(line), col, self.line_len(line))
    }

    fn draw_text(&self, canvas: &mut Canvas) {
        let inner = self.layout.work_inner();
        canvas.fill(inner, WHITE);
        let caret_line = self.caret_line();
        for row in 0..self.rows().min(self.lines.len() - self.top) {
            let line = self.top + row;
            let y = inner.y + row as i32 * self.font.height;
            let glyphs = self.glyphs(line);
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

    fn cell_x(&self, col: usize) -> Option<i32> {
        let col = col.checked_sub(self.left).filter(|c| *c < self.cols())?;
        Some(self.layout.work_inner().x + MARGIN + col as i32 * self.font.width)
    }

    fn draw_cell(&self, canvas: &mut Canvas, y: i32, col: usize, ch: char, fg: u32) {
        if let Some(x) = self.cell_x(col) {
            self.font.draw_char(canvas, x, y, ch, fg);
        }
    }

    fn draw_caret(&self, canvas: &mut Canvas, y: i32, col: usize, ch: char) {
        let Some(x) = self.cell_x(col) else { return };
        let cell = Rect::new(x, y, self.font.width, self.font.height);
        if self.focused {
            canvas.fill(cell, RED);
            self.font
                .draw_char(canvas, x, y, if ch == '\t' { ' ' } else { ch }, WHITE);
        } else {
            canvas.frame(cell, RED);
        }
    }
}

/// The Zap window menu (middle click), per Zap's default `Menus` file.
fn window_menu() -> Menu {
    Menu {
        title: "Zap".into(),
        items: vec![
            Item::sub("File..."),
            Item::sub("Selection"),
            Item::sub("Mode"),
            Item::sub("Edit"),
            Item::sub("Display"),
            Item::sub("Misc").then_separator(),
            Item::sub("Learn"),
            Item::sub("Search"),
            Item::sub("Programming"),
        ],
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
mod tests {
    use super::*;

    fn editor(text: &str, caret: usize) -> Editor {
        let mut ed = Editor::new(text.as_bytes().to_vec(), None, Rc::new(Font::spleen_8x16()));
        ed.caret = caret;
        ed
    }

    fn keys(ks: &[Key]) -> Vec<Input> {
        ks.iter().map(|k| Input::Key(*k)).collect()
    }

    #[test]
    fn editing() {
        let typed: Vec<Input> = "zap".chars().map(Input::Char).collect();
        let cases: Vec<(&str, usize, Vec<Input>, &str, usize)> = vec![
            ("", 0, typed, "zap", 3),
            ("ab", 1, keys(&[Key::Return]), "a\nb", 2),
            ("ab", 2, keys(&[Key::Backspace]), "a", 1),
            ("ab", 0, keys(&[Key::Backspace]), "ab", 0),
            ("ab", 0, keys(&[Key::Delete]), "b", 0),
            ("a\nb", 1, keys(&[Key::Delete]), "ab", 1),
            ("aäb", 3, keys(&[Key::Backspace]), "ab", 1),
            ("aäb", 1, keys(&[Key::Delete]), "ab", 1),
            ("x", 0, keys(&[Key::Tab]), "\tx", 1),
        ];
        for (start, caret, inputs, want, want_caret) in cases {
            let mut ed = editor(start, caret);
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
            let mut ed = editor(text, caret);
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
            (Input::Key(Key::F3), Action::Save),
        ];
        for (input, want) in cases {
            assert_eq!(editor("", 0).handle(input), want, "{input:?}");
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
            let mut ed = editor(&text, 0);
            ed.handle(Input::Press { x, y, button });
            assert_eq!(ed.top, want_top, "{button:?} at y={y}");
        }
    }

    #[test]
    fn click_places_caret() {
        let mut ed = editor("hello\nworld", 0);
        let inner = ed.layout.work_inner();
        ed.handle(Input::Press {
            x: inner.x + MARGIN + 2 * 8 + 1,
            y: inner.y + 16 + 3,
            button: Button::Select,
        });
        assert_eq!(ed.caret(), 8);
    }

    #[test]
    fn menu_opens_and_closes() {
        let mut ed = editor("", 0);
        ed.handle(Input::Press {
            x: 300,
            y: 200,
            button: Button::Menu,
        });
        assert!(ed.menu.is_some());
        ed.handle(Input::Key(Key::Escape));
        assert!(ed.menu.is_none());
    }

    #[test]
    fn title_marks_modified() {
        let mut ed = Editor::new(
            Vec::new(),
            Some("/tmp/a".into()),
            Rc::new(Font::spleen_8x16()),
        );
        assert_eq!(ed.title(), "/tmp/a");
        ed.handle(Input::Char('x'));
        assert_eq!(ed.title(), "/tmp/a *");
    }
}
