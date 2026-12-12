//! Zap's minibuffer: a prompt line at the bottom of the window for
//! incremental search, replace, goto, filenames, commands and questions.
//! The same line shows messages until the next key press.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{Action, Editor};
use crate::canvas::{Canvas, Rect};
use crate::command;
use crate::keymap::{Key, Stroke};
use crate::palette::{BLACK, GREY1, RED};

/// What the minibuffer is asking for.
pub(super) enum Prompt {
    Search {
        origin: usize,
        backwards: bool,
        failing: bool,
    },
    Goto,
    GotoAddress,
    Replace,
    ReplaceWith(String),
    SaveAs,
    SaveSelection,
    InsertFile,
    FindFile,
    Command,
    ConfirmClose,
}

pub(super) struct Mini {
    prompt: Prompt,
    text: String,
}

impl Prompt {
    fn label(&self) -> String {
        match self {
            Prompt::Search { failing: true, .. } => "Failing search: ".into(),
            Prompt::Search {
                backwards: true, ..
            } => "Search backwards: ".into(),
            Prompt::Search { .. } => "Search: ".into(),
            Prompt::Goto => "Goto line: ".into(),
            Prompt::GotoAddress => "Goto address: ".into(),
            Prompt::Replace => "Replace: ".into(),
            Prompt::ReplaceWith(s) => format!("Replace {s} with: "),
            Prompt::SaveAs => "Save as: ".into(),
            Prompt::SaveSelection => "Save selection as: ".into(),
            Prompt::InsertFile => "Insert file: ".into(),
            Prompt::FindFile => "Open file: ".into(),
            Prompt::Command => "Command: ".into(),
            Prompt::ConfirmClose => "File modified, discard changes? (y/n) ".into(),
        }
    }
}

impl Editor {
    pub(super) fn open_prompt(&mut self, prompt: Prompt, initial: &str) -> Action {
        self.popups.close();
        self.mini = Some(Mini {
            prompt,
            text: initial.into(),
        });
        Action::Redraw
    }

    pub(super) fn start_search(&mut self, backwards: bool) -> Action {
        self.open_prompt(
            Prompt::Search {
                origin: self.caret,
                backwards,
                failing: false,
            },
            "",
        )
    }

    pub(super) fn say(&mut self, msg: impl Into<String>) -> Action {
        self.message = Some(msg.into());
        Action::Redraw
    }

    pub(super) fn mini_char(&mut self, c: char) -> Action {
        let Some(mini) = &mut self.mini else {
            return Action::None;
        };
        if let Prompt::ConfirmClose = mini.prompt {
            self.mini = None;
            return if c.eq_ignore_ascii_case(&'y') {
                Action::Close
            } else {
                Action::Redraw
            };
        }
        mini.text.push(c);
        self.mini_changed()
    }

    pub(super) fn mini_key(&mut self, stroke: Stroke) -> Action {
        match stroke.key {
            Key::Escape => self.mini_cancel(),
            Key::Return => self.mini_accept(),
            Key::Backspace => {
                if let Some(mini) = &mut self.mini {
                    mini.text.pop();
                }
                self.mini_changed()
            }
            _ if self.searching() => self.search_key(stroke),
            _ => Action::None,
        }
    }

    pub(super) fn repeat_search(&mut self, backwards: bool) -> Action {
        let Some(needle) = self.last_search.clone() else {
            return self.say("No previous search");
        };
        match self.find(&needle, self.search_from(backwards), backwards) {
            Some(at) => self.show_match(at, needle.len()),
            None => self.say(format!("{needle} not found")),
        }
    }

    pub(super) fn save(&mut self) -> Action {
        if self.doc.borrow().path.is_none() {
            return self.open_prompt(Prompt::SaveAs, "");
        }
        let saved = self.doc.borrow_mut().save();
        match saved {
            Ok(path) => self.say(format!("Saved {}", path.display())),
            Err(e) => self.say(format!("{}: {e}", self.path_text())),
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
        let text = match (&self.mini, &self.message, &self.learning) {
            (Some(mini), _, _) => format!("{}{}", mini.prompt.label(), mini.text),
            (None, Some(msg), _) => msg.clone(),
            (None, None, _) => "Learning: keys are being recorded, LEARN again to stop".into(),
        };
        self.draw_bar_line(canvas, &text, self.mini.is_some());
    }

    /// Draws `text` in the bottom line, with a text caret after it if asked.
    pub(super) fn draw_bar_line(&self, canvas: &mut Canvas, text: &str, caret: bool) {
        let (font, inner) = (&self.config.font, self.layout.work_inner());
        let bar = Rect::new(
            inner.x,
            inner.bottom() - font.height - 2,
            inner.w,
            font.height + 2,
        );
        canvas.fill(bar, GREY1);
        canvas.fill(Rect::new(bar.x, bar.y, bar.w, 1), BLACK);
        let (x, y) = (bar.x + 4, bar.y + 2);
        let width = font.draw_str(canvas, x, y, text, BLACK);
        if caret {
            canvas.fill(Rect::new(x + width, y, font.width / 4, font.height), RED);
        }
    }

    fn searching(&self) -> bool {
        matches!(
            self.mini,
            Some(Mini {
                prompt: Prompt::Search { .. },
                ..
            })
        )
    }

    fn search_key(&mut self, stroke: Stroke) -> Action {
        let config = Rc::clone(&self.config);
        let repeat = match config
            .keys
            .get(&stroke)
            .and_then(|calls| calls.first())
            .map(|c| c.name.as_str())
        {
            Some("SEARCHFORWARD" | "SEARCHBUF" | "NEXTMATCH") => Some(false),
            Some("SEARCHBACK" | "LASTMATCH") => Some(true),
            _ => None,
        };
        match repeat {
            Some(backwards) => self.search_again(backwards),
            None => {
                let accepted = self.mini_accept();
                accepted.and(self.key(stroke))
            }
        }
    }

    fn mini_changed(&mut self) -> Action {
        if let Some(Mini {
            prompt: Prompt::Search {
                origin, backwards, ..
            },
            text,
        }) = &self.mini
        {
            let (needle, origin, backwards) = (text.clone(), *origin, *backwards);
            if needle.is_empty() {
                self.caret = origin;
                self.sel = None;
                self.set_failing(false);
                return Action::Redraw;
            }
            let found = self.find(&needle, origin, backwards);
            self.set_failing(found.is_none());
            if let Some(at) = found {
                return self.show_match(at, needle.len());
            }
        }
        Action::Redraw
    }

    fn search_again(&mut self, backwards: bool) -> Action {
        let Some(Mini { text, .. }) = &self.mini else {
            return Action::None;
        };
        let needle = if text.is_empty() {
            self.last_search.clone().unwrap_or_default()
        } else {
            text.clone()
        };
        if needle.is_empty() {
            return Action::None;
        }
        if let Some(mini) = &mut self.mini {
            mini.text = needle.clone();
            if let Prompt::Search { backwards: b, .. } = &mut mini.prompt {
                *b = backwards;
            }
        }
        let found = self.find(&needle, self.search_from(backwards), backwards);
        self.set_failing(found.is_none());
        found.map_or(Action::Redraw, |at| self.show_match(at, needle.len()))
    }

    fn search_from(&self, backwards: bool) -> usize {
        if backwards {
            self.caret
        } else {
            self.caret + 1
        }
    }

    fn set_failing(&mut self, value: bool) {
        if let Some(Mini {
            prompt: Prompt::Search { failing, .. },
            ..
        }) = &mut self.mini
        {
            *failing = value;
        }
    }

    fn show_match(&mut self, at: usize, len: usize) -> Action {
        self.anchor = None;
        self.move_to(at);
        self.select(at..at + len)
    }

    fn mini_cancel(&mut self) -> Action {
        if let Some(Mini {
            prompt: Prompt::Search { origin, .. },
            ..
        }) = self.mini.take()
        {
            self.sel = None;
            return self.move_to(origin);
        }
        Action::Redraw
    }

    fn mini_accept(&mut self) -> Action {
        let Some(Mini { prompt, text }) = self.mini.take() else {
            return Action::None;
        };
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
            Prompt::ReplaceWith(needle) => self.replace_all(&needle, &text),
            Prompt::SaveAs => {
                self.doc.borrow_mut().path = Some(expand(&text));
                self.save()
            }
            Prompt::SaveSelection => self.save_selection(&expand(&text)),
            Prompt::InsertFile => self.insert_file(&expand(&text)),
            Prompt::FindFile if text.trim().is_empty() => Action::Redraw,
            Prompt::FindFile => Action::Open(expand(&text)),
            Prompt::Command => match command::parse(&text) {
                Ok(calls) => self.run(&calls),
                Err(e) => self.say(e.to_string()),
            },
            Prompt::ConfirmClose => Action::Redraw,
        }
    }

    fn goto_line(&mut self, text: &str) -> Action {
        match text.trim().parse::<usize>() {
            Ok(n) if n > 0 => self.move_to(self.line_start((n - 1).min(self.line_count() - 1))),
            _ => self.say(format!("{text:?} is not a line number")),
        }
    }

    fn replace_all(&mut self, needle: &str, with: &str) -> Action {
        let tail = self.bytes(self.caret..self.len());
        let (new, count) = replace_bytes(&tail, needle.as_bytes(), with.as_bytes());
        if count == 0 {
            return self.say(format!("{needle} not found"));
        }
        let caret = self.caret;
        let action = self.replace(caret..self.len(), new);
        self.caret = caret;
        action.and(self.say(format!("Replaced {count} occurrences")))
    }

    fn save_selection(&mut self, path: &Path) -> Action {
        let Some(r) = self.sel.clone() else {
            return self.say("No selection");
        };
        let bytes = self.bytes(r);
        match std::fs::write(path, &bytes) {
            Ok(()) => self.say(format!("Saved {} bytes to {}", bytes.len(), path.display())),
            Err(e) => self.say(format!("{}: {e}", path.display())),
        }
    }

    fn insert_file(&mut self, path: &Path) -> Action {
        match std::fs::read(path) {
            Ok(bytes) => self.insert(&bytes),
            Err(e) => self.say(format!("{}: {e}", path.display())),
        }
    }

    fn find(&self, needle: &str, from: usize, backwards: bool) -> Option<usize> {
        let (hay, n) = (self.all_bytes(), needle.as_bytes());
        if n.is_empty() || n.len() > hay.len() {
            return None;
        }
        let last = hay.len() - n.len();
        let hit = |i: &usize| hay[*i..*i + n.len()].eq_ignore_ascii_case(n);
        let split = from.min(last + 1);
        if backwards {
            (0..split)
                .rev()
                .find(hit)
                .or_else(|| (split..=last).rev().find(hit))
        } else {
            (split..=last).find(hit).or_else(|| (0..split).find(hit))
        }
    }
}

fn replace_bytes(hay: &[u8], needle: &[u8], with: &[u8]) -> (Vec<u8>, usize) {
    let (mut out, mut count, mut i) = (Vec::with_capacity(hay.len()), 0, 0);
    while i < hay.len() {
        if hay[i..].starts_with(needle) {
            out.extend_from_slice(with);
            i += needle.len();
            count += 1;
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    (out, count)
}

fn expand(text: &str) -> PathBuf {
    let text = text.trim();
    match (text.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(text),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Input, run_str, test_editor};
    use super::*;

    fn typing(s: &str) -> Vec<Input> {
        s.chars().map(Input::Char).collect()
    }

    fn key(k: Key) -> Input {
        Input::Key(Stroke::plain(k))
    }

    fn ctrl(c: char) -> Input {
        Input::Key(Stroke {
            key: Key::Char(c),
            shift: false,
            ctrl: true,
        })
    }

    fn feed(ed: &mut Editor, inputs: Vec<Input>) {
        inputs.into_iter().for_each(|i| {
            ed.handle(i);
        });
    }

    #[test]
    fn incremental_search() {
        let mut ed = test_editor("Foo bar foo baz foo", 0);
        let steps = [
            (vec![ctrl('s')], 0, None),
            (typing("foo"), 0, Some(0..3)),
            (vec![ctrl('s')], 8, Some(8..11)),
            (vec![ctrl('s')], 16, Some(16..19)),
            (vec![ctrl('s')], 0, Some(0..3)),
            (vec![ctrl('r')], 16, Some(16..19)),
            (vec![key(Key::Escape)], 0, None),
        ];
        for (i, (inputs, want_caret, want_sel)) in steps.into_iter().enumerate() {
            feed(&mut ed, inputs);
            assert_eq!(
                (ed.caret, ed.sel.clone()),
                (want_caret, want_sel),
                "step {i}"
            );
        }
    }

    #[test]
    fn search_ignores_ascii_case() {
        let mut ed = test_editor("Foo bar foo", 5);
        feed(&mut ed, vec![ctrl('s')]);
        feed(&mut ed, typing("FOO"));
        assert_eq!(ed.sel, Some(8..11));
    }

    #[test]
    fn search_accepts_on_other_keys_and_remembers() {
        let mut ed = test_editor("one two two", 0);
        feed(&mut ed, vec![ctrl('s')]);
        feed(&mut ed, typing("two"));
        feed(&mut ed, vec![key(Key::Right)]);
        assert!(ed.mini.is_none(), "cursor key accepts the search");
        assert_eq!(ed.caret, 5, "and then moves");
        run_str(&mut ed, "NEXTMATCH");
        assert_eq!(ed.sel, Some(8..11));
    }

    #[test]
    fn failing_search_is_flagged() {
        let mut ed = test_editor("abc", 0);
        feed(&mut ed, vec![ctrl('s')]);
        feed(&mut ed, typing("zz"));
        assert!(matches!(
            &ed.mini,
            Some(Mini {
                prompt: Prompt::Search { failing: true, .. },
                ..
            })
        ));
        feed(&mut ed, vec![key(Key::Backspace), key(Key::Backspace)]);
        assert!(matches!(
            &ed.mini,
            Some(Mini {
                prompt: Prompt::Search { failing: false, .. },
                ..
            })
        ));
    }

    #[test]
    fn prompts() {
        let cases = [
            ("a\nb\nc\nd", 0, "GOTO", "3", "a\nb\nc\nd", 4),
            ("a\nb", 0, "GOTO", "99", "a\nb", 2),
            ("a\nb", 0, "GOTO", "x", "a\nb", 0),
            (
                "cat cat dog cat",
                4,
                "REPLACE",
                "cat\nbird",
                "cat bird dog bird",
                4,
            ),
            ("abc", 0, "COMMAND", "CDOWN:CHAR 33", "abc!", 4),
        ];
        for (text, caret, src, answers, want, want_caret) in cases {
            let mut ed = test_editor(text, caret);
            run_str(&mut ed, src);
            for answer in answers.split('\n') {
                feed(&mut ed, typing(answer));
                feed(&mut ed, vec![key(Key::Return)]);
            }
            assert_eq!(
                (String::from_utf8_lossy(&ed.text()).as_ref(), ed.caret),
                (want, want_caret),
                "{src} {answers:?}"
            );
            assert!(ed.mini.is_none());
        }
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
    fn replace_counts() {
        let cases = [
            ("aXbXc", "X", "--", "a--b--c", 2),
            ("abc", "z", "y", "abc", 0),
            ("aaa", "aa", "b", "ba", 1),
        ];
        for (hay, needle, with, want, n) in cases {
            let (out, count) = replace_bytes(hay.as_bytes(), needle.as_bytes(), with.as_bytes());
            assert_eq!(
                (String::from_utf8_lossy(&out).as_ref(), count),
                (want, n),
                "{hay} {needle}->{with}"
            );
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
