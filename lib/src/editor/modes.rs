//! Display modes: Text, and Zap's hex modes Byte, HalfWord, Word and
//! DoubleWord. Everything that depends on how bytes map to rows and
//! columns asks here; text mode answers from the line index.

use super::hex::{HexLayout, Hit, Pane, ROW_BYTES, parse_address, printable};
use super::{Action, Editor, col_of};
use crate::canvas::{Canvas, Rect};
use crate::palette::{BLACK, DARK_BLUE, GREY4, LIGHT_BLUE, RED, WHITE};
use crate::undo::Edit;

/// How the document is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Text,
    /// Hex units of 1, 2, 4 or 8 bytes.
    Hex(usize),
}

const NAMES: [(&str, Mode); 5] = [
    ("Text", Mode::Text),
    ("Byte", Mode::Hex(1)),
    ("HalfWord", Mode::Hex(2)),
    ("Word", Mode::Hex(4)),
    ("DoubleWord", Mode::Hex(8)),
];

impl Mode {
    /// Mode called `name` as in Zap's `MODEN "Byte"`, any case.
    pub(super) fn by_name(name: &str) -> Option<Mode> {
        NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, m)| *m)
    }
}

impl Editor {
    pub(super) fn set_mode(&mut self, mode: Mode) -> Action {
        self.mode = mode;
        self.overwrite = mode != Mode::Text;
        self.pane = Pane::Hex;
        self.left = 0;
        let caret = self.caret;
        self.move_to(caret)
    }

    pub(super) fn is_mode(&self, name: &str) -> bool {
        Mode::by_name(name) == Some(self.mode)
    }

    pub(super) fn hex(&self) -> Option<HexLayout> {
        match self.mode {
            Mode::Hex(unit) => Some(HexLayout {
                unit,
                big_endian: self.big_endian,
                len: self.doc.len(),
            }),
            Mode::Text => None,
        }
    }

    /// Bytes the caret moves per step: one unit in the hex pane, else one.
    pub(super) fn step(&self) -> usize {
        match (self.mode, self.pane) {
            (Mode::Hex(unit), Pane::Hex) => unit,
            _ => 1,
        }
    }

    pub(super) fn toggle_pane(&mut self) -> Action {
        self.pane = match self.pane {
            Pane::Hex => Pane::Ascii,
            Pane::Ascii => Pane::Hex,
        };
        let caret = self.caret;
        self.move_to(caret)
    }

    pub(super) fn row_count(&self) -> usize {
        self.hex().map_or(self.lines.len(), |h| h.rows())
    }

    pub(super) fn row_of(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => pos / ROW_BYTES,
            None => self.line_of(pos),
        }
    }

    pub(super) fn row_start(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => pos - pos % ROW_BYTES,
            None => self.lines[self.line_of(pos)],
        }
    }

    pub(super) fn row_end(&self, pos: usize) -> usize {
        match self.hex() {
            Some(_) => (self.row_start(pos) + ROW_BYTES - self.step()).min(self.doc.len()),
            None => self.line_end(self.line_of(pos)),
        }
    }

    pub(super) fn caret_col(&self) -> usize {
        let rel = self.caret % ROW_BYTES;
        match (self.hex(), self.pane) {
            (Some(h), Pane::Hex) => h.unit_col(rel / h.unit) + self.digit,
            (Some(h), Pane::Ascii) => h.ascii_col(rel),
            (None, _) => {
                let line = self.caret_line();
                col_of(&self.glyphs(line), self.caret - self.lines[line])
            }
        }
    }

    pub(super) fn col_at(&self, x: i32) -> usize {
        ((x - self.text_x()) / self.config.font.width).max(0) as usize + self.left
    }

    /// The hex pane a click at `x` lands in, if in a hex mode.
    pub(super) fn pane_at(&self, x: i32) -> Option<Pane> {
        match self.hex()?.hit(self.col_at(x)) {
            Hit::Unit { .. } => Some(Pane::Hex),
            Hit::Ascii { .. } => Some(Pane::Ascii),
            Hit::Address => None,
        }
    }

    pub(super) fn hex_pos_at(&self, h: HexLayout, row: usize, col: usize) -> usize {
        let start = row.min(h.rows() - 1) * ROW_BYTES;
        let rel = match h.hit(col) {
            Hit::Address => 0,
            Hit::Unit { index, .. } => index * h.unit,
            Hit::Ascii { byte } => byte,
        };
        (start + rel).min(self.doc.len())
    }

    pub(super) fn goto_address(&mut self, text: &str) -> Action {
        match parse_address(text) {
            Some(addr) => self.move_to(addr),
            None => self.say(format!("{text:?} is not an address")),
        }
    }

    pub(super) fn hex_type(&mut self, c: char, h: HexLayout) -> Action {
        match self.pane {
            Pane::Ascii => self.type_byte(c),
            Pane::Hex => self.type_digit(c, h),
        }
    }

    fn type_byte(&mut self, c: char) -> Action {
        let Ok(b) = u8::try_from(u32::from(c)) else {
            return self.say(format!("{c:?} is not a Latin-1 byte"));
        };
        let pos = self.caret;
        let action = if self.overwrite {
            self.put_byte(pos, |_| b)
        } else {
            self.insert(&[b])
        };
        self.caret = (pos + 1).min(self.doc.len());
        self.scroll_to_caret();
        action
    }

    fn type_digit(&mut self, c: char, h: HexLayout) -> Action {
        let Some(value) = c.to_digit(16).and_then(|v| u8::try_from(v).ok()) else {
            return self.say("Type hex digits here; Tab switches to the ASCII column");
        };
        let start = self.caret;
        let mut action = Action::None;
        if self.digit == 0 && !self.overwrite {
            action = self.insert(&vec![0; h.unit]);
        }
        let (offset, high) = h.digit_byte(self.digit);
        let put = |old: u8| {
            if high {
                old & 0x0f | value << 4
            } else {
                old & 0xf0 | value
            }
        };
        action = action.and(self.put_byte(start + offset, put));
        self.digit += 1;
        self.caret = start;
        if self.digit == 2 * h.unit {
            self.digit = 0;
            self.caret = (start + h.unit).min(self.doc.len());
        }
        self.scroll_to_caret();
        action
    }

    fn put_byte(&mut self, pos: usize, f: impl Fn(u8) -> u8) -> Action {
        if self.read_only {
            return Action::None;
        }
        let len = self.doc.len();
        let edit = match self.doc.byte(pos) {
            Some(old) => Edit::Replace {
                pos,
                old: vec![old],
                new: vec![f(old)],
            },
            None => {
                let mut new = vec![0; pos - len];
                new.push(f(0));
                Edit::Replace {
                    pos: len,
                    old: Vec::new(),
                    new,
                }
            }
        };
        self.history.record_overtype(edit.clone());
        let (caret, digit) = (self.caret, self.digit);
        let action = self.apply(&edit);
        (self.caret, self.digit) = (caret, digit);
        action
    }

    pub(super) fn draw_hex(&self, canvas: &mut Canvas, h: HexLayout) {
        let (font, area) = (&self.config.font, self.text_rect());
        let rows = self.rows().min(h.rows() - self.top);
        for row in self.top..self.top + rows {
            let y = area.y + (row - self.top) as i32 * font.height;
            let start = row * ROW_BYTES;
            let bytes = self
                .doc
                .range(start.min(self.doc.len())..(start + ROW_BYTES).min(self.doc.len()));
            let address = format!("{:0w$X}", start, w = h.address_digits());
            self.draw_run(canvas, y, 0, &address, GREY4);
            for (i, unit) in (0..ROW_BYTES / h.unit).map(|i| (i, i * h.unit)) {
                let selected = |b: usize| {
                    self.sel
                        .as_ref()
                        .is_some_and(|s| s.contains(&(start + unit + b)))
                };
                for b in (0..h.unit).filter(|b| selected(*b)) {
                    let pair = if h.big_endian { b } else { h.unit - 1 - b };
                    self.fill_cells(canvas, y, h.unit_col(i) + 2 * pair, 2, LIGHT_BLUE);
                }
                let text = h.unit_text(bytes.get(unit..).unwrap_or_default());
                self.draw_run(canvas, y, h.unit_col(i), &text, BLACK);
            }
            for (j, b) in bytes.iter().enumerate() {
                if self.sel.as_ref().is_some_and(|s| s.contains(&(start + j))) {
                    self.fill_cells(canvas, y, h.ascii_col(j), 1, LIGHT_BLUE);
                }
                self.draw_cell(canvas, y, h.ascii_col(j), printable(*b), DARK_BLUE);
            }
            if self.row_of(self.caret) == row {
                self.draw_hex_caret(canvas, h, y, &bytes);
            }
        }
    }

    fn draw_hex_caret(&self, canvas: &mut Canvas, h: HexLayout, y: i32, bytes: &[u8]) {
        let rel = self.caret % ROW_BYTES;
        let unit = rel - rel % h.unit;
        let hex_cells = (h.unit_col(unit / h.unit), 2 * h.unit);
        let ascii_cells = match self.pane {
            Pane::Hex => (h.ascii_col(unit), h.unit),
            Pane::Ascii => (h.ascii_col(rel), 1),
        };
        let (active, ghost) = match self.pane {
            Pane::Hex => (hex_cells, ascii_cells),
            Pane::Ascii => (ascii_cells, hex_cells),
        };
        self.frame_cells(canvas, y, ghost.0, ghost.1);
        if !self.focused || self.mini.is_some() {
            self.frame_cells(canvas, y, active.0, active.1);
            return;
        }
        self.fill_cells(canvas, y, active.0, active.1, RED);
        match self.pane {
            Pane::Hex => {
                let text = h.unit_text(bytes.get(unit..).unwrap_or_default());
                self.draw_run(canvas, y, active.0, &text, WHITE);
                self.fill_cells(canvas, y, active.0 + self.digit, 1, DARK_BLUE);
                let digit = text.chars().nth(self.digit).unwrap_or(' ');
                self.draw_cell(canvas, y, active.0 + self.digit, digit, WHITE);
            }
            Pane::Ascii => {
                let ch = bytes.get(rel).copied().map_or(' ', printable);
                self.draw_cell(canvas, y, active.0, ch, WHITE);
            }
        }
    }

    fn draw_run(&self, canvas: &mut Canvas, y: i32, col: usize, text: &str, fg: u32) {
        for (i, ch) in text.chars().enumerate() {
            self.draw_cell(canvas, y, col + i, ch, fg);
        }
    }

    fn cells_rect(&self, y: i32, col: usize, n: usize) -> Option<Rect> {
        let font = &self.config.font;
        let x = self.cell_x(col)?;
        Some(Rect::new(x, y, font.width * n as i32, font.height))
    }

    fn fill_cells(&self, canvas: &mut Canvas, y: i32, col: usize, n: usize, colour: u32) {
        if let Some(r) = self.cells_rect(y, col, n) {
            canvas.fill(r, colour);
        }
    }

    fn frame_cells(&self, canvas: &mut Canvas, y: i32, col: usize, n: usize) {
        if let Some(r) = self.cells_rect(y, col, n) {
            canvas.frame(r, RED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Input, run_str, test_editor};
    use super::*;
    use crate::keymap::{Key, Stroke};

    fn typed(start: &[u8], mode: &str, caret: usize, keys: &str) -> (Vec<u8>, usize) {
        let mut ed = test_editor("", 0);
        ed.doc = crate::gap::GapBuffer::from_bytes(start.to_vec());
        ed.reindex();
        run_str(&mut ed, &format!("MODEN \"{mode}\""));
        ed.caret = caret;
        for c in keys.chars() {
            let input = if c == '\t' {
                Input::Key(Stroke::plain(Key::Tab))
            } else {
                Input::Char(c)
            };
            ed.handle(input);
        }
        (ed.text(), ed.caret)
    }

    struct Typing {
        start: &'static [u8],
        mode: &'static str,
        keys: &'static str,
        want: &'static [u8],
        caret: usize,
    }

    #[test]
    fn hex_typing() {
        let t = |start, mode, keys, want, caret| Typing {
            start,
            mode,
            keys,
            want,
            caret,
        };
        let cases = [
            t(b"\x00\x00", "Byte", "a5", b"\xa5\x00", 1),
            t(b"\x00\x00", "Byte", "a", b"\xa0\x00", 0),
            t(b"", "Byte", "1f2", b"\x1f\x20", 1),
            t(
                b"\x00\x00\x00\x00",
                "Word",
                "12345678",
                b"\x78\x56\x34\x12",
                4,
            ),
            t(b"", "Word", "dead", b"\x00\x00\xad\xde", 0),
            t(b"ab", "Byte", "\tZ", b"Zb", 1),
            t(b"ab", "Byte", "xz", b"ab", 0),
            t(b"\x00", "HalfWord", "BEEF", b"\xef\xbe", 2),
        ];
        for c in cases {
            let got = typed(c.start, c.mode, 0, c.keys);
            assert_eq!(
                got,
                (c.want.to_vec(), c.caret),
                "{} {:?} on {:?}",
                c.mode,
                c.keys,
                c.start
            );
        }
    }

    #[test]
    fn big_endian_words() {
        let mut ed = test_editor("", 0);
        run_str(&mut ed, "MODEN \"Word\":WFORMAT_TOGGLE 17");
        "12345678".chars().for_each(|c| {
            ed.handle(Input::Char(c));
        });
        assert_eq!(ed.text(), b"\x12\x34\x56\x78");
    }

    #[test]
    fn typing_a_word_is_one_undo_step() {
        let mut ed = test_editor("", 0);
        run_str(&mut ed, "MODEN \"Word\"");
        "cafebabe".chars().for_each(|c| {
            ed.handle(Input::Char(c));
        });
        run_str(&mut ed, "FASTUNDO");
        assert_eq!(ed.text(), b"");
    }

    #[test]
    fn insert_mode_inserts_units() {
        let (text, _) = {
            let mut ed = test_editor("", 0);
            ed.doc = crate::gap::GapBuffer::from_bytes(b"\x11\x22".to_vec());
            ed.reindex();
            run_str(&mut ed, "MODEN \"Byte\":TOGGLEINSERT:RIGHT");
            ed.handle(Input::Char('f'));
            ed.handle(Input::Char('f'));
            (ed.text(), ed.caret)
        };
        assert_eq!(text, b"\x11\xff\x22");
    }

    #[test]
    fn hex_movement() {
        let data: Vec<u8> = (0..40).collect();
        let cases = [
            ("Byte", 0, "RIGHT", 1),
            ("Word", 0, "RIGHT", 4),
            ("Word", 6, "RIGHT", 8),
            ("Byte", 3, "DOWN", 19),
            ("Byte", 35, "DOWN", 40),
            ("Byte", 20, "CLEFT", 16),
            ("Byte", 20, "CRIGHT", 31),
            ("Word", 20, "CRIGHT", 28),
            ("Byte", 0, "GOTO", 31),
        ];
        for (mode, caret, src, want) in cases {
            let mut ed = test_editor("", 0);
            ed.doc = crate::gap::GapBuffer::from_bytes(data.clone());
            ed.reindex();
            run_str(&mut ed, &format!("MODEN \"{mode}\""));
            ed.caret = caret;
            run_str(&mut ed, src);
            if src == "GOTO" {
                "&1F".chars().for_each(|c| {
                    ed.handle(Input::Char(c));
                });
                ed.handle(Input::Key(Stroke::plain(Key::Return)));
            }
            assert_eq!(ed.caret, want, "{mode} {src} from {caret}");
        }
    }

    #[test]
    fn binary_files_open_in_byte_mode() {
        let cases: [(&[u8], Mode); 3] = [
            (b"plain text\n", Mode::Text),
            (b"ELF\x00\x01", Mode::Hex(1)),
            (b"", Mode::Text),
        ];
        for (bytes, want) in cases {
            let ed = super::super::Editor::new(
                bytes.to_vec(),
                None,
                std::rc::Rc::new(crate::config::Config::builtin()),
            );
            assert_eq!(ed.mode, want, "{bytes:?}");
        }
    }

    #[test]
    fn modes_by_name() {
        let cases = [
            ("byte", Some(Mode::Hex(1))),
            ("WORD", Some(Mode::Hex(4))),
            ("Text", Some(Mode::Text)),
            ("Code", None),
        ];
        for (name, want) in cases {
            assert_eq!(Mode::by_name(name), want, "{name}");
        }
    }
}
