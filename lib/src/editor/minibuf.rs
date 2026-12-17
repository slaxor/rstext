// SPDX-License-Identifier: GPL-3.0-only
//! Zap's minibuffer: a prompt line at the bottom of the window for
//! search, replace, goto, filenames, commands, counts and questions.
//! The same line shows messages until the next key press.

use std::ops::Range;
use std::path::Path;

use wimp::field::TextField;

use super::files::Purpose;
use super::{Action, Editor, Input};
use crate::canvas::{Canvas, Rect};
use crate::command;
use crate::keymap::{Key, Stroke};
use crate::palette::{BLACK, GREY1};

/// What the minibuffer is asking for.
pub(super) enum Prompt {
    Search {
        origin: usize,
        backwards: bool,
        failing: bool,
        bad: bool,
    },
    Goto,
    GotoAddress,
    Replace,
    ReplaceWith(String),
    /// Interactive replace, stopped at the match `at`.
    Query {
        needle: String,
        with: String,
        at: Range<usize>,
        count: usize,
    },
    Pipe,
    Filter,
    Command,
    Repeat,
}

pub(super) struct Mini {
    pub(super) prompt: Prompt,
    pub(super) text: TextField,
}

impl Editor {
    pub(super) fn open_prompt(&mut self, prompt: Prompt, initial: &str) -> Action {
        self.popups.close();
        self.mini = Some(Mini {
            prompt,
            text: TextField::new(initial),
        });
        Action::Redraw
    }

    pub(super) fn say(&mut self, msg: impl Into<String>) -> Action {
        self.message = Some(msg.into());
        Action::Redraw
    }

    pub(super) fn mini_char(&mut self, c: char) -> Action {
        let Some(mini) = &mut self.mini else {
            return Action::None;
        };
        match mini.prompt {
            Prompt::Query { .. } => self.query_key(c),
            Prompt::Repeat if !c.is_ascii_digit() => {
                let digits = mini.text.text().to_owned();
                self.mini = None;
                self.finish_repeat(&digits, Some(Input::Char(c)))
            }
            _ => {
                mini.text.insert(c);
                self.mini_changed()
            }
        }
    }

    pub(super) fn mini_key(&mut self, stroke: Stroke) -> Action {
        let repeating = matches!(
            self.mini,
            Some(Mini {
                prompt: Prompt::Repeat,
                ..
            })
        );
        match stroke.key {
            Key::Escape => self.mini_cancel(),
            Key::Return => self.mini_accept(),
            _ if repeating => {
                let digits = self.mini.take().map(|m| m.text).unwrap_or_default();
                self.finish_repeat(digits.text(), Some(Input::Key(stroke)))
            }
            Key::Backspace => self.mini_edit(stroke),
            _ if self.searching() => self.search_key(stroke),
            _ => self.mini_edit(stroke),
        }
    }

    /// Edits the minibuffer's text field; searches keep the caret at the
    /// end, the other keys there end the search instead.
    fn mini_edit(&mut self, stroke: Stroke) -> Action {
        let edited = self.mini.as_mut().is_some_and(|m| m.text.key(stroke));
        if edited {
            self.mini_changed()
        } else {
            Action::None
        }
    }

    pub(super) fn save(&mut self) -> Action {
        if self.doc.borrow().path.is_none() {
            return self.pick(Purpose::SaveAs);
        }
        let saved = self.doc.borrow_mut().save();
        match saved {
            Ok(path) => self.handed_out(&path, format!("Saved {}", path.display())),
            Err(e) => self.say(format!("{}: {e}", self.path_text())),
        }
    }

    /// Says `done` about the file at `path` once it is handed out (in the
    /// browser: downloaded).
    fn handed_out(&mut self, path: &Path, done: String) -> Action {
        match wimp::store::download(path) {
            Ok(()) => self.say(done),
            Err(e) => self.say(format!("{done}, not downloaded: {e}")),
        }
    }

    pub(super) fn path_text(&self) -> String {
        let doc = self.doc.borrow();
        doc.path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }

    pub(super) fn draw_bar(&self, canvas: &mut Canvas) {
        if !self.bar_visible() {
            return;
        }
        let text = match (&self.mini, &self.message) {
            (Some(mini), _) => self.label(&mini.prompt),
            (None, Some(msg)) => msg.clone(),
            (None, None) => "Learning: keys are being recorded, ^L again to stop".into(),
        };
        self.draw_bar_line(canvas, &text);
        if let (Some(mini), Some(field)) = (&self.mini, self.mini_field()) {
            mini.text.draw(canvas, field, &self.config.font, true);
        }
    }

    /// Draws `text` in the bottom line.
    pub(super) fn draw_bar_line(&self, canvas: &mut Canvas, text: &str) {
        let (font, bar) = (&self.config.font, self.bar_rect());
        canvas.fill(bar, GREY1);
        canvas.fill(Rect::new(bar.x, bar.y, bar.w, 1), BLACK);
        let (x, y) = (bar.x + 4, bar.y + 2);
        font.draw_str(canvas, x, y, text, BLACK);
    }

    fn bar_rect(&self) -> Rect {
        let (font, inner) = (&self.config.font, self.layout.work_inner());
        Rect::new(
            inner.x,
            inner.bottom() - font.height - 2,
            inner.w,
            font.height + 2,
        )
    }

    /// Where the minibuffer's text field is, while it takes typing (not
    /// while interactive replace waits for y/n).
    pub(super) fn mini_field(&self) -> Option<Rect> {
        let mini = self
            .mini
            .as_ref()
            .filter(|m| !matches!(m.prompt, Prompt::Query { .. }))?;
        let bar = self.bar_rect();
        let x = bar.x + 4 + self.config.font.str_width(&self.label(&mini.prompt));
        Some(Rect::new(
            x,
            bar.y + 1,
            (bar.right() - x - 2).max(0),
            bar.h - 1,
        ))
    }

    /// Puts the caret where the minibuffer's field was clicked.
    pub(super) fn mini_click(&mut self, x: i32, field: Rect) -> Action {
        let font = &self.config.font;
        if let Some(mini) = &mut self.mini {
            mini.text.click(x, field, font);
        }
        Action::Redraw
    }

    fn label(&self, prompt: &Prompt) -> String {
        let regex = if self.regex_search { " regex" } else { "" };
        match prompt {
            Prompt::Search { bad: true, .. } => format!("Incomplete{regex} pattern: "),
            Prompt::Search { failing: true, .. } => format!("Failing{regex} search: "),
            Prompt::Search {
                backwards: true, ..
            } => format!("Search{regex} backwards: "),
            Prompt::Search { .. } => format!("Search{regex}: "),
            Prompt::Goto => "Goto line: ".into(),
            Prompt::GotoAddress => "Goto address: ".into(),
            Prompt::Replace => format!("Replace{regex}: "),
            Prompt::ReplaceWith(s) => format!("Replace {s} with: "),
            Prompt::Query { count, .. } => {
                format!("Replace this? y: yes  n: no  l: last  a: all  q: quit   ({count} done)")
            }
            Prompt::Pipe => "Show output of: ".into(),
            Prompt::Filter => "Filter through: ".into(),
            Prompt::Command => "Command: ".into(),
            Prompt::Repeat => "Repeat count, then the key: ".into(),
        }
    }

    pub(super) fn searching(&self) -> bool {
        matches!(
            self.mini,
            Some(Mini {
                prompt: Prompt::Search { .. },
                ..
            })
        )
    }

    fn mini_changed(&mut self) -> Action {
        if self.searching() {
            return self.search_incremental();
        }
        Action::Redraw
    }

    fn mini_cancel(&mut self) -> Action {
        match self.mini.take().map(|m| m.prompt) {
            Some(Prompt::Search { origin, .. }) => {
                self.sel = None;
                self.move_to(origin)
            }
            Some(Prompt::Query { count, .. }) => self.say(format!("Replaced {count}")),
            _ => Action::Redraw,
        }
    }

    pub(super) fn mini_accept(&mut self) -> Action {
        let Some(Mini { prompt, text }) = self.mini.take() else {
            return Action::None;
        };
        let text = text.text().to_owned();
        match prompt {
            Prompt::Search { .. } => {
                if !text.is_empty() {
                    self.last_search = Some(text);
                }
                Action::Redraw
            }
            Prompt::Goto => self.goto_line(&text),
            Prompt::GotoAddress => self.goto_address(&text),
            Prompt::Replace if text.is_empty() => Action::Redraw,
            Prompt::Replace => self.open_prompt(Prompt::ReplaceWith(text), ""),
            Prompt::ReplaceWith(needle) => self.start_query(needle, text),
            Prompt::Query { count, .. } => self.say(format!("Replaced {count}")),
            Prompt::Pipe | Prompt::Filter if text.trim().is_empty() => Action::Redraw,
            Prompt::Pipe => self.pipe(&text),
            Prompt::Filter => self.filter(&text),
            Prompt::Command => match command::parse(&text) {
                Ok(calls) => self.run(&calls),
                Err(e) => self.say(e.to_string()),
            },
            Prompt::Repeat => self.finish_repeat(&text, None),
        }
    }

    fn goto_line(&mut self, text: &str) -> Action {
        match text.trim().parse::<usize>() {
            Ok(n) if n > 0 => self.move_to(self.line_start((n - 1).min(self.line_count() - 1))),
            _ => self.say(format!("{text:?} is not a line number")),
        }
    }

    pub(super) fn save_selection(&mut self, path: &Path) -> Action {
        let Some(r) = self.sel.clone() else {
            return self.say("No selection");
        };
        let bytes = self.bytes(r);
        match wimp::store::write(path, &bytes) {
            Ok(()) => self.handed_out(
                path,
                format!("Saved {} bytes to {}", bytes.len(), path.display()),
            ),
            Err(e) => self.say(format!("{}: {e}", path.display())),
        }
    }

    pub(super) fn insert_file(&mut self, path: &Path) -> Action {
        match wimp::store::read(path) {
            Ok(bytes) => self.insert(&bytes),
            Err(e) => self.say(format!("{}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{run_str, test_editor};
    use super::*;

    fn typing(s: &str) -> Vec<Input> {
        s.chars().map(Input::Char).collect()
    }

    fn key(k: Key) -> Input {
        Input::Key(Stroke::plain(k))
    }

    fn feed(ed: &mut Editor, inputs: Vec<Input>) {
        inputs.into_iter().for_each(|i| {
            ed.handle(i);
        });
    }

    #[test]
    fn prompts() {
        let cases = [
            ("a\nb\nc\nd", 0, "GOTO", "3", "a\nb\nc\nd", 4),
            ("a\nb", 0, "GOTO", "99", "a\nb", 2),
            ("a\nb", 0, "GOTO", "x", "a\nb", 0),
            ("abc", 0, "COMMAND", "CDOWN:CHAR 33", "abc!", 4),
        ];
        for (text, caret, src, answers, want, want_caret) in cases {
            let mut ed = test_editor(text, caret);
            run_str(&mut ed, src);
            for answer in answers.split('\n') {
                feed(&mut ed, typing(answer));
                feed(&mut ed, vec![key(Key::Return)]);
            }
            let got = (String::from_utf8_lossy(&ed.text()).into_owned(), ed.caret);
            assert_eq!(got, (want.to_string(), want_caret), "{src} {answers:?}");
            assert!(ed.mini.is_none());
        }
    }

    #[test]
    fn answers_are_edited_in_the_middle() {
        let mut ed = test_editor("a\nb\nc\nd", 0);
        run_str(&mut ed, "GOTO");
        feed(&mut ed, typing("13"));
        feed(&mut ed, vec![key(Key::Home), key(Key::Delete)]);
        assert_eq!(ed.mini.as_ref().map(|m| m.text.text()), Some("3"));
        feed(&mut ed, vec![key(Key::Return)]);
        assert_eq!(ed.caret, 4, "on line 3");
    }

    #[test]
    fn clicks_put_the_caret_into_the_answer() {
        let mut ed = test_editor("abc", 0);
        run_str(&mut ed, "COMMAND");
        feed(&mut ed, typing("XCHAR 33"));
        let field = ed.mini_field().expect("the minibuffer takes typing");
        let press = Input::Press {
            x: field.x + 2,
            y: field.y + field.h / 2,
            button: wimp::input::Button::Select,
        };
        feed(&mut ed, vec![press, key(Key::Delete), key(Key::Return)]);
        assert_eq!(ed.text(), b"!abc");
    }

    #[test]
    fn save_as_writes_and_clears_modified() {
        let path = std::env::temp_dir().join(format!("zap-save-test-{}", std::process::id()));
        let mut ed = test_editor("", 0);
        feed(&mut ed, typing("hi"));
        run_str(&mut ed, "SAVE");
        feed(&mut ed, typing(&path.display().to_string()));
        feed(&mut ed, vec![key(Key::Return)]);
        let written = std::fs::read(&path).expect("file was written");
        std::fs::remove_file(&path).expect("cleanup");
        assert_eq!(
            (written.as_slice(), ed.doc.borrow().modified),
            (b"hi".as_slice(), false)
        );
        assert!(
            ed.message
                .as_deref()
                .is_some_and(|m| m.starts_with("Saved"))
        );
    }

    #[test]
    fn labels() {
        let ed = test_editor("", 0);
        let search = |backwards, failing, bad| Prompt::Search {
            origin: 0,
            backwards,
            failing,
            bad,
        };
        let cases = [
            (search(false, false, false), "Search: "),
            (search(true, false, false), "Search backwards: "),
            (search(false, true, false), "Failing search: "),
            (Prompt::Replace, "Replace: "),
            (Prompt::ReplaceWith("a".into()), "Replace a with: "),
        ];
        for (prompt, want) in cases {
            assert_eq!(ed.label(&prompt), want);
        }
        let mut ed = test_editor("", 0);
        ed.regex_search = true;
        let cases = [
            (search(false, false, false), "Search regex: "),
            (search(true, false, false), "Search regex backwards: "),
            (search(false, false, true), "Incomplete regex pattern: "),
            (Prompt::Replace, "Replace regex: "),
        ];
        for (prompt, want) in cases {
            assert_eq!(ed.label(&prompt), want);
        }
    }

    #[test]
    fn messages_clear_on_next_key() {
        let mut ed = test_editor("", 0);
        ed.say("hello");
        assert!(ed.bar_visible());
        ed.handle(key(Key::Left));
        assert!(!ed.bar_visible());
    }
}
