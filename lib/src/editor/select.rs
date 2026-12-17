// SPDX-License-Identifier: GPL-3.0-only
//! Selection, clipboard and transformations of selected text. Bulk changes
//! go through [`Editor::replace`], so each is one undo step.

use std::ops::Range;

use super::commands::is_word;
use super::{Action, Editor, TAB};

impl Editor {
    pub(super) fn extend_region(&mut self) {
        if let Some(a) = self.anchor {
            self.sel = (a != self.caret).then(|| a.min(self.caret)..a.max(self.caret));
        }
    }

    pub(super) fn select(&mut self, r: Range<usize>) -> Action {
        self.sel = (!r.is_empty()).then_some(r);
        self.anchor = None;
        Action::Redraw
    }

    pub(super) fn clear_selection(&mut self) -> Action {
        self.sel = None;
        self.anchor = None;
        Action::Redraw
    }

    pub(super) fn start_region(&mut self) -> Action {
        self.sel = None;
        self.anchor = Some(self.caret);
        self.say("Selecting: move the caret, CLEARSEL to stop")
    }

    pub(super) fn adjust_selection(&mut self, pos: usize) -> Action {
        let keep = match &self.sel {
            Some(s) if pos < (s.start + s.end) / 2 => s.end,
            Some(s) => s.start,
            None => self.caret,
        };
        self.anchor = Some(keep);
        self.move_to(pos)
    }

    pub(super) fn select_word_at(&mut self, pos: usize) -> Action {
        let at = |p: usize| self.byte(p).is_some_and(is_word);
        let (mut start, mut end) = (pos, pos);
        while start > 0 && at(start - 1) {
            start -= 1;
        }
        while at(end) {
            end += 1;
        }
        if start == end {
            end = self.next(pos);
        }
        self.caret = end;
        self.select(start..end)
    }

    pub(super) fn select_line_at(&mut self, pos: usize) -> Action {
        let range = self.whole_line(self.line_of(pos));
        self.caret = range.end;
        self.select(range)
    }

    pub(super) fn whole_line(&self, line: usize) -> Range<usize> {
        self.doc.borrow().whole_line(line)
    }

    fn selected(&mut self) -> Option<(Range<usize>, Vec<u8>)> {
        let Some(r) = self.sel.clone() else {
            self.say("No selection");
            return None;
        };
        let bytes = self.bytes(r.clone());
        Some((r, bytes))
    }

    pub(super) fn copy_to_clipboard(&mut self) -> Action {
        let Some((_, bytes)) = self.selected() else {
            return Action::Redraw;
        };
        self.clipboard
            .borrow_mut()
            .set(String::from_utf8_lossy(&bytes).into_owned());
        self.say(format!("Copied {} bytes", bytes.len()))
    }

    pub(super) fn cut(&mut self) -> Action {
        let Some((r, bytes)) = self.selected() else {
            return Action::Redraw;
        };
        self.clipboard
            .borrow_mut()
            .set(String::from_utf8_lossy(&bytes).into_owned());
        self.delete(r)
    }

    pub(super) fn paste(&mut self) -> Action {
        let text = self.clipboard.borrow_mut().get();
        match text {
            Some(text) if !text.is_empty() => self.insert(text.as_bytes()),
            _ => self.say("Clipboard is empty"),
        }
    }

    pub(super) fn copy_selection_to_caret(&mut self) -> Action {
        let Some((_, bytes)) = self.selected() else {
            return Action::Redraw;
        };
        self.insert(&bytes)
    }

    pub(super) fn move_selection_to_caret(&mut self) -> Action {
        let Some((r, bytes)) = self.selected() else {
            return Action::Redraw;
        };
        let c = self.caret;
        if (r.start..=r.end).contains(&c) {
            return Action::None;
        }
        let (span, new) = if c < r.start {
            (
                c..r.end,
                [bytes.as_slice(), &self.bytes(c..r.start)].concat(),
            )
        } else {
            (
                r.start..c,
                [&*self.bytes(r.end..c), bytes.as_slice()].concat(),
            )
        };
        let landed = if c < r.start {
            c..c + bytes.len()
        } else {
            c - bytes.len()..c
        };
        let action = self.replace(span, new);
        self.caret = landed.end;
        action.and(self.select(landed))
    }

    pub(super) fn replace(&mut self, r: Range<usize>, new: Vec<u8>) -> Action {
        if self.read_only {
            return Action::None;
        }
        let old = self.bytes(r.clone());
        if old == new {
            return Action::None;
        }
        let edit = crate::undo::Edit::Replace {
            pos: r.start,
            old,
            new,
        };
        self.doc.borrow_mut().history.record(edit.clone());
        self.apply(&edit)
    }

    pub(super) fn transform_selection(&mut self, f: fn(&[u8]) -> Vec<u8>) -> Action {
        let Some((r, bytes)) = self.selected() else {
            return Action::Redraw;
        };
        let new = f(&bytes);
        let len = new.len();
        let action = self.replace(r.clone(), new);
        if action == Action::None {
            return action;
        }
        self.caret = r.start;
        action.and(self.select(r.start..r.start + len))
    }

    pub(super) fn transform_lines(
        &mut self,
        whole_buffer: bool,
        f: impl Fn(&[u8]) -> Vec<u8>,
    ) -> Action {
        let had_selection = self.sel.is_some();
        let span = match (&self.sel, whole_buffer) {
            (Some(s), _) => {
                let last = self.line_of(s.end.saturating_sub(1).max(s.start));
                self.line_start(self.line_of(s.start))..self.line_end(last)
            }
            (None, true) => 0..self.len(),
            (None, false) => self.line_start(self.caret_line())..self.line_end(self.caret_line()),
        };
        let old = self.bytes(span.clone());
        let new: Vec<u8> = old
            .split(|b| *b == b'\n')
            .map(&f)
            .collect::<Vec<_>>()
            .join(&b'\n');
        let (caret, len) = (self.caret, new.len());
        let action = self.replace(span.clone(), new);
        if action == Action::None {
            return action;
        }
        let shift = len as isize - (span.end - span.start) as isize;
        self.caret = caret
            .saturating_add_signed(shift)
            .clamp(span.start, span.start + len);
        if had_selection {
            return action.and(self.select(span.start..span.start + len));
        }
        action
    }

    pub(super) fn indent_unit(&self) -> Vec<u8> {
        if self.tabs_as_spaces {
            vec![b' '; TAB]
        } else {
            b"\t".to_vec()
        }
    }
}

pub(super) fn upper(b: &[u8]) -> Vec<u8> {
    map_text(b, str::to_uppercase, <[u8]>::to_ascii_uppercase)
}

pub(super) fn lower(b: &[u8]) -> Vec<u8> {
    map_text(b, str::to_lowercase, <[u8]>::to_ascii_lowercase)
}

pub(super) fn swap_case(b: &[u8]) -> Vec<u8> {
    let swap = |s: &str| {
        s.chars()
            .flat_map(|c| {
                if c.is_uppercase() {
                    c.to_lowercase().collect::<Vec<_>>()
                } else {
                    c.to_uppercase().collect()
                }
            })
            .collect::<String>()
    };
    let swap_ascii = |b: &[u8]| {
        b.iter()
            .map(|c| {
                if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else {
                    c.to_ascii_uppercase()
                }
            })
            .collect()
    };
    map_text(b, swap, swap_ascii)
}

fn map_text(b: &[u8], text: impl Fn(&str) -> String, bytes: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    match std::str::from_utf8(b) {
        Ok(s) => text(s).into_bytes(),
        Err(_) => bytes(b),
    }
}

pub(super) fn outdent(line: &[u8]) -> Vec<u8> {
    let cut = match line.first() {
        Some(b'\t') => 1,
        _ => line.iter().take(TAB).take_while(|b| **b == b' ').count(),
    };
    line[cut..].to_vec()
}

pub(super) fn strip_trailing(line: &[u8]) -> Vec<u8> {
    let keep = line
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t'))
        .map_or(0, |i| i + 1);
    line[..keep].to_vec()
}

#[cfg(test)]
mod tests {
    use super::super::{Button, Input, run_str, test_editor};
    use super::*;
    use crate::clipboard::Memory;

    fn after(
        text: &str,
        caret: usize,
        sel: Option<Range<usize>>,
        src: &str,
    ) -> (String, usize, Option<Range<usize>>) {
        let mut ed = test_editor(text, caret);
        if let Some(s) = sel {
            ed.select(s);
        }
        run_str(&mut ed, src);
        (
            String::from_utf8_lossy(&ed.text()).into_owned(),
            ed.caret(),
            ed.sel.clone(),
        )
    }

    #[test]
    fn selection_commands() {
        let cases = [
            ("one two", 5, None, "SELECTWORD", Some(4..7)),
            ("one two", 3, None, "SELECTWORD", Some(0..3)),
            ("a  b", 2, None, "SELECTWORD", Some(2..3)),
            ("a\nbc\nd", 3, None, "SELECTLINE", Some(2..5)),
            ("abc", 1, None, "SELECTBUFFER", Some(0..3)),
            ("abc", 1, Some(0..2), "CLEARSEL", None),
            ("abc def", 0, None, "SELREGION:SRIGHT", Some(0..4)),
            ("abc def", 0, None, "SELREGION:SRIGHT:CLEARSEL:RIGHT", None),
        ];
        for (text, caret, sel, src, want) in cases {
            assert_eq!(
                after(text, caret, sel, src).2,
                want,
                "{src} on {text:?}@{caret}"
            );
        }
    }

    #[test]
    fn transforms() {
        let cases = [
            ("abc def", 0, Some(0..3), "UPPERCASE", "ABC def", Some(0..3)),
            ("ÄbC", 0, Some(0..4), "LOWERCASE", "äbc", Some(0..4)),
            ("aBc", 0, Some(0..3), "SWAPCASE", "AbC", Some(0..3)),
            (
                "a\nb\nc",
                0,
                Some(0..3),
                "INDENT",
                "\ta\n\tb\nc",
                Some(0..5),
            ),
            ("a\nb", 1, None, "INDENT", "\ta\nb", None),
            (
                "\ta\n    b\n  c",
                0,
                Some(0..12),
                "OUTDENT",
                "a\nb\nc",
                Some(0..5),
            ),
            ("a  \nb\t\nc", 0, None, "STRIPSPACES", "a\nb\nc", None),
            ("x", 0, None, "TABSASSPACES:INDENT", "        x", None),
            ("abc", 0, None, "UPPERCASE", "abc", None),
        ];
        for (text, caret, sel, src, want, want_sel) in cases {
            let (got, _, got_sel) = after(text, caret, sel, src);
            assert_eq!(
                (got.as_str(), got_sel),
                (want, want_sel),
                "{src} on {text:?}"
            );
        }
    }

    #[test]
    fn transform_is_one_undo_step() {
        let mut ed = test_editor("a\nb\nc", 0);
        run_str(&mut ed, "SELECTBUFFER:INDENT:FASTUNDO");
        assert_eq!(ed.text(), b"a\nb\nc");
    }

    #[test]
    fn clipboard_round_trip() {
        let cases = [
            ("abc", 3, Some(0..1), "KEEPREGION:PASTE", "abca", None),
            ("abc", 3, Some(0..1), "CUT:CDOWN:PASTE", "bca", None),
            ("abc", 0, None, "PASTE", "abc", None),
        ];
        for (text, caret, sel, src, want, clip) in cases {
            let mut ed = test_editor(text, caret);
            ed.set_clipboard(std::rc::Rc::new(std::cell::RefCell::new(Memory(clip))));
            if let Some(s) = sel {
                ed.select(s);
            }
            run_str(&mut ed, src);
            assert_eq!(String::from_utf8_lossy(&ed.text()), want, "{src}");
        }
    }

    #[test]
    fn block_copy_and_move_to_caret() {
        let cases = [
            ("abcXY", 5, Some(0..2), "COPYSEL", "abcXYab", 7, None),
            ("abcXY", 5, Some(0..2), "MOVESEL", "cXYab", 5, Some(3..5)),
            ("XYabc", 0, Some(3..5), "MOVESEL", "bcXYa", 2, Some(0..2)),
            ("abc", 1, Some(0..2), "MOVESEL", "abc", 1, Some(0..2)),
        ];
        for (text, caret, sel, src, want, want_caret, want_sel) in cases {
            assert_eq!(
                after(text, caret, sel, src),
                (want.to_string(), want_caret, want_sel),
                "{src} on {text:?}@{caret}"
            );
        }
    }

    #[test]
    fn mouse_selection() {
        let mut ed = test_editor("hello world\nsecond line", 0);
        let inner = ed.layout.work_inner();
        let at = |col: i32, row: i32| {
            (
                inner.x + super::super::MARGIN + col * 8 + 1,
                inner.y + row * 16 + 3,
            )
        };
        let (x0, y0) = at(0, 0);
        let (x1, y1) = at(5, 0);
        ed.handle(Input::Press {
            x: x0,
            y: y0,
            button: Button::Select,
        });
        ed.handle(Input::Motion { x: x1, y: y1 });
        ed.handle(Input::Release {
            button: Button::Select,
        });
        assert_eq!(ed.sel, Some(0..5), "drag");
        let (x2, y2) = at(3, 1);
        ed.handle(Input::Press {
            x: x2,
            y: y2,
            button: Button::Adjust,
        });
        ed.handle(Input::Release {
            button: Button::Adjust,
        });
        assert_eq!(ed.sel, Some(0..15), "adjust extends the far end");
        let (x3, y3) = at(8, 0);
        ed.handle(Input::Press {
            x: x3,
            y: y3,
            button: Button::Select,
        });
        ed.handle(Input::Repeat {
            x: x3,
            y: y3,
            count: 2,
        });
        assert_eq!(ed.sel, Some(6..11), "double click selects word");
        ed.handle(Input::Repeat {
            x: x3,
            y: y3,
            count: 3,
        });
        assert_eq!(ed.sel, Some(0..12), "triple click selects line");
    }
}
