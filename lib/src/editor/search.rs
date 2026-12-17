// SPDX-License-Identifier: GPL-3.0-only
//! Searching and replacing with literal or regex patterns: incremental
//! search in the minibuffer, repeat search, and Zap-style interactive
//! replace that stops at each match.

use std::ops::Range;
use std::rc::Rc;
use wimp::field::TextField;

use super::minibuf::{Mini, Prompt};
use super::{Action, Editor};
use crate::keymap::Stroke;
use crate::pattern::{Options, Pattern};

impl Editor {
    pub(super) fn start_search(&mut self, backwards: bool) -> Action {
        let prompt = Prompt::Search {
            origin: self.caret,
            backwards,
            failing: false,
            bad: false,
        };
        self.open_prompt(prompt, "")
    }

    pub(super) fn repeat_search(&mut self, backwards: bool) -> Action {
        let Some(needle) = self.last_search.clone() else {
            return self.say("No previous search");
        };
        match self.find(&needle, self.search_from(backwards), backwards) {
            Ok(Some(r)) => self.show_match(r),
            Ok(None) => self.say(format!("{needle} not found")),
            Err(e) => self.say(e),
        }
    }

    pub(super) fn search_incremental(&mut self) -> Action {
        let Some(Mini {
            prompt: Prompt::Search {
                origin, backwards, ..
            },
            text,
        }) = &self.mini
        else {
            return Action::None;
        };
        let (needle, origin, backwards) = (text.text().to_owned(), *origin, *backwards);
        if needle.is_empty() {
            self.set_search_state(false, false);
            self.sel = None;
            return self.move_to(origin);
        }
        self.search_and_show(&needle, origin, backwards)
    }

    pub(super) fn search_key(&mut self, stroke: Stroke) -> Action {
        let config = Rc::clone(&self.config);
        let first = config
            .keys
            .get(&stroke)
            .and_then(|calls| calls.first())
            .map(|c| c.name.as_str());
        match first {
            Some("SEARCHFORWARD" | "SEARCHBUF" | "NEXTMATCH") => self.search_again(false),
            Some("SEARCHBACK" | "LASTMATCH") => self.search_again(true),
            _ => {
                let accepted = self.mini_accept();
                accepted.and(self.key(stroke))
            }
        }
    }

    pub(super) fn start_query(&mut self, needle: String, with: String) -> Action {
        match self.next_match(&needle, self.caret) {
            Ok(Some(at)) => {
                self.show_match(at.clone());
                self.open_prompt(
                    Prompt::Query {
                        needle,
                        with,
                        at,
                        count: 0,
                    },
                    "",
                )
            }
            Ok(None) => self.say(format!("{needle} not found")),
            Err(e) => self.say(e),
        }
    }

    /// Handles a key press while interactive replace waits at a match.
    pub(super) fn query_key(&mut self, c: char) -> Action {
        let Some(Mini {
            prompt:
                Prompt::Query {
                    needle,
                    with,
                    at,
                    count,
                },
            ..
        }) = &self.mini
        else {
            return Action::None;
        };
        let (needle, with, at, count) = (needle.clone(), with.clone(), at.clone(), *count);
        let result = match c {
            'y' | 'Y' | ' ' => self
                .replace_match(&needle, &with, &at)
                .map(|end| (Some(end), 1)),
            'n' | 'N' => Ok((Some(if at.is_empty() { at.end + 1 } else { at.end }), 0)),
            'l' | 'L' | '.' => self.replace_match(&needle, &with, &at).map(|_| (None, 1)),
            'a' | 'A' | '!' => self
                .replace_rest(&needle, &with, at.start)
                .map(|n| (None, n)),
            'q' | 'Q' => Ok((None, 0)),
            _ => return Action::None,
        };
        match result {
            Ok((Some(from), done)) => self.query_continue(needle, with, from, count + done),
            Ok((None, done)) => {
                self.mini = None;
                self.say(format!("Replaced {}", count + done))
            }
            Err(e) => {
                self.mini = None;
                self.say(e)
            }
        }
    }

    pub(super) fn compile(&self, text: &str) -> Result<Pattern, String> {
        Pattern::new(
            text,
            Options {
                regex: self.regex_search,
                case_sensitive: self.case_sensitive,
            },
        )
    }

    fn query_continue(
        &mut self,
        needle: String,
        with: String,
        from: usize,
        count: usize,
    ) -> Action {
        match self.next_match(&needle, from) {
            Ok(Some(at)) => {
                self.show_match(at.clone());
                self.mini = Some(Mini {
                    prompt: Prompt::Query {
                        needle,
                        with,
                        at,
                        count,
                    },
                    text: TextField::default(),
                });
                Action::Redraw
            }
            Ok(None) => {
                self.mini = None;
                self.say(format!("Replaced {count}"))
            }
            Err(e) => {
                self.mini = None;
                self.say(e)
            }
        }
    }

    fn next_match(&self, needle: &str, from: usize) -> Result<Option<Range<usize>>, String> {
        let hay = self.all_bytes();
        if from > hay.len() {
            return Ok(None);
        }
        self.compile(needle)?.find_at(&hay, from)
    }

    /// Replaces the match at `at`; returns where to look for the next one.
    fn replace_match(
        &mut self,
        needle: &str,
        with: &str,
        at: &Range<usize>,
    ) -> Result<usize, String> {
        let hay = self.all_bytes();
        let hit = self
            .compile(needle)?
            .expand_at(&hay, at.start, Some(with))?
            .ok_or("match vanished")?;
        let (r, new) = (hit.range, hit.replacement);
        let end = r.start + new.len();
        let empty = r.is_empty();
        self.replace(r, new);
        Ok(if empty { end + 1 } else { end })
    }

    fn replace_rest(&mut self, needle: &str, with: &str, start: usize) -> Result<usize, String> {
        let hay = self.all_bytes();
        let (new, count) = self.compile(needle)?.replace_from(&hay, start, with)?;
        self.replace(start..hay.len(), new);
        self.caret = start;
        Ok(count)
    }

    fn search_again(&mut self, backwards: bool) -> Action {
        let Some(Mini { text, .. }) = &self.mini else {
            return Action::None;
        };
        let needle = if text.is_empty() {
            self.last_search.clone().unwrap_or_default()
        } else {
            text.text().to_owned()
        };
        if needle.is_empty() {
            return Action::None;
        }
        if let Some(Mini {
            prompt: Prompt::Search { backwards: b, .. },
            text,
        }) = &mut self.mini
        {
            text.set(&needle);
            *b = backwards;
        }
        self.search_and_show(&needle, self.search_from(backwards), backwards)
    }

    fn search_and_show(&mut self, needle: &str, from: usize, backwards: bool) -> Action {
        match self.find(needle, from, backwards) {
            Ok(Some(r)) => {
                self.set_search_state(false, false);
                self.show_match(r)
            }
            Ok(None) => {
                self.set_search_state(true, false);
                Action::Redraw
            }
            Err(_) => {
                self.set_search_state(false, true);
                Action::Redraw
            }
        }
    }

    fn find(
        &self,
        needle: &str,
        from: usize,
        backwards: bool,
    ) -> Result<Option<Range<usize>>, String> {
        self.compile(needle)?
            .find(&self.all_bytes(), from, backwards)
    }

    /// Where "again" continues: after the current match, so a regex does
    /// not match inside its own previous match.
    fn search_from(&self, backwards: bool) -> usize {
        match (&self.sel, backwards) {
            (_, true) => self.caret,
            (Some(s), false) if s.start == self.caret && !s.is_empty() => s.end,
            _ => self.caret + 1,
        }
    }

    fn set_search_state(&mut self, failing_now: bool, bad_now: bool) {
        if let Some(Mini {
            prompt: Prompt::Search { failing, bad, .. },
            ..
        }) = &mut self.mini
        {
            (*failing, *bad) = (failing_now, bad_now);
        }
    }

    fn show_match(&mut self, r: Range<usize>) -> Action {
        self.anchor = None;
        self.move_to(r.start);
        self.select(r)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Input, run_str, test_editor};
    use super::*;
    use crate::keymap::Key;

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
    fn regex_incremental_search_flags_incomplete_patterns() {
        let mut ed = test_editor("id = 42; x = 7", 0);
        run_str(&mut ed, "SEARCHREGEX");
        feed(&mut ed, vec![ctrl('s')]);
        feed(&mut ed, typing("(\\d"));
        assert!(matches!(
            &ed.mini,
            Some(Mini {
                prompt: Prompt::Search { bad: true, .. },
                ..
            })
        ));
        feed(&mut ed, typing("+)"));
        assert_eq!(ed.sel, Some(5..7));
        feed(&mut ed, vec![ctrl('s')]);
        assert_eq!(ed.sel, Some(13..14));
    }

    #[test]
    fn case_option() {
        let cases = [
            ("", "Foo foo", Some(0..3)),
            ("SEARCHCASE", "Foo foo", Some(4..7)),
        ];
        for (option, text, want) in cases {
            let mut ed = test_editor(text, 0);
            run_str(&mut ed, option);
            feed(&mut ed, vec![ctrl('s')]);
            feed(&mut ed, typing("foo"));
            assert_eq!(ed.sel, want, "{option:?}");
        }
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

    struct Replace {
        text: &'static str,
        regex: bool,
        needle: &'static str,
        with: &'static str,
        answers: &'static str,
        want: &'static str,
    }

    #[test]
    fn interactive_replace() {
        let r = |text, regex, needle, with, answers, want| Replace {
            text,
            regex,
            needle,
            with,
            answers,
            want,
        };
        let cases = [
            r("cat cat cat", false, "cat", "dog", "yny", "dog cat dog"),
            r("cat cat cat", false, "cat", "dog", "a", "dog dog dog"),
            r("cat cat cat", false, "cat", "dog", "nl", "cat dog cat"),
            r("cat cat cat", false, "cat", "dog", "yq", "dog cat cat"),
            r(
                "a=1, b=22",
                true,
                r"(\w+)=(\d+)",
                r"\2:\1",
                "a",
                "1:a, 22:b",
            ),
            r(
                "x = foo(bar)",
                true,
                r"(?P<f>\w+)\((?P<a>\w+)\)",
                "${a}.${f}()",
                "y",
                "x = bar.foo()",
            ),
            r(
                "the the cat sat sat",
                true,
                r"\b(\w+) \1\b",
                "$1",
                "a",
                "the cat sat",
            ),
            r("a\nb\n", true, "^", "> ", "a", "> a\n> b\n> "),
            r("aaa", false, "a", "aa", "yyy", "aaaaaa"),
        ];
        for c in cases {
            let mut ed = test_editor(c.text, 0);
            if c.regex {
                run_str(&mut ed, "SEARCHREGEX");
            }
            run_str(&mut ed, "REPLACE");
            feed(&mut ed, typing(c.needle));
            feed(&mut ed, vec![key(Key::Return)]);
            feed(&mut ed, typing(c.with));
            feed(&mut ed, vec![key(Key::Return)]);
            feed(&mut ed, typing(c.answers));
            assert_eq!(
                String::from_utf8_lossy(&ed.text()),
                c.want,
                "{:?} -> {:?} ({})",
                c.needle,
                c.with,
                c.answers
            );
            assert!(ed.mini.is_none(), "replace finished for {:?}", c.answers);
        }
    }

    #[test]
    fn replace_all_is_one_undo_step() {
        let mut ed = test_editor("a1 b2 c3", 0);
        run_str(&mut ed, "SEARCHREGEX:REPLACE");
        feed(&mut ed, typing(r"\d"));
        feed(&mut ed, vec![key(Key::Return)]);
        feed(&mut ed, typing("#"));
        feed(&mut ed, vec![key(Key::Return)]);
        feed(&mut ed, typing("a"));
        assert_eq!(ed.text(), b"a# b# c#");
        assert_eq!(ed.message.as_deref(), Some("Replaced 3"));
        run_str(&mut ed, "FASTUNDO");
        assert_eq!(ed.text(), b"a1 b2 c3");
    }

    #[test]
    fn bad_replace_pattern_is_reported() {
        let mut ed = test_editor("abc", 0);
        run_str(&mut ed, "SEARCHREGEX:REPLACE");
        feed(&mut ed, typing("(b"));
        feed(&mut ed, vec![key(Key::Return)]);
        feed(&mut ed, typing("x"));
        feed(&mut ed, vec![key(Key::Return)]);
        assert!(
            ed.message
                .as_deref()
                .is_some_and(|m| m.contains("unclosed")),
            "{:?}",
            ed.message
        );
        assert_eq!(ed.text(), b"abc");
    }
}
