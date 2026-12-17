// SPDX-License-Identifier: GPL-3.0-only
//! Zap's learned key sequences and the universal argument: LEARN records
//! key presses (including those typed into the minibuffer), EXECUTE
//! replays them, BINDTOKEY puts them on a key for the session, and
//! UNIVERSALARG repeats the next key press.

use std::rc::Rc;

use super::minibuf::Prompt;
use super::{Action, Editor, Input};
use crate::keymap::{Key, Keypress, Stroke};

const CONTROL: [&str; 3] = ["LEARN", "EXECUTE", "BINDTOKEY"];
const MAX_NESTING: u8 = 8;
const MAX_REPEAT: usize = 100_000;

impl Editor {
    /// Appends a key press to the sequence being learned, if any.
    pub(super) fn record(&mut self, input: Input) {
        let press = match input {
            Input::Char(c) => Keypress::Char(c),
            Input::Key(stroke) if !self.controls_learning(stroke) => Keypress::Stroke(stroke),
            _ => return,
        };
        if let Some(keys) = &mut self.learning {
            keys.push(press);
        }
    }

    pub(super) fn learn(&mut self) -> Action {
        match self.learning.take() {
            Some(keys) => self.store_learned(keys),
            None => {
                self.learning = Some(Vec::new());
                Action::Redraw
            }
        }
    }

    pub(super) fn execute(&mut self) -> Action {
        if let Some(keys) = self.learning.take() {
            return self.store_learned(keys);
        }
        let keys = self.config.macros.borrow().learned.clone();
        if keys.is_empty() {
            return self.say("Nothing learned yet; ^L starts learning");
        }
        self.replay(&keys)
    }

    pub(super) fn bind_to_key(&mut self) -> Action {
        if self.config.macros.borrow().learned.is_empty() {
            return self.say("Nothing learned yet; ^L starts learning");
        }
        self.binding_key = true;
        self.say("Press the key to bind the learned keys to (Escape cancels)")
    }

    pub(super) fn finish_binding(&mut self, stroke: Stroke) -> Action {
        self.binding_key = false;
        if stroke.key == Key::Escape {
            return self.say("Nothing bound");
        }
        let mut macros = self.config.macros.borrow_mut();
        let keys = macros.learned.clone();
        let n = keys.len();
        macros.bound.insert(stroke, keys);
        drop(macros);
        self.say(format!(
            "{} now replays the {n} learned keys (this session)",
            stroke.label()
        ))
    }

    pub(super) fn replay(&mut self, keys: &[Keypress]) -> Action {
        if self.replaying >= MAX_NESTING {
            return self.say("Learned keys call themselves too deeply");
        }
        self.replaying += 1;
        let action = keys.iter().fold(Action::None, |acc, key| {
            acc.and(match key {
                Keypress::Char(c) => self.dispatch(Input::Char(*c)),
                Keypress::Stroke(s) => self.dispatch(Input::Key(*s)),
            })
        });
        self.replaying -= 1;
        action
    }

    pub(super) fn start_repeat(&mut self) -> Action {
        self.open_prompt(Prompt::Repeat, "")
    }

    /// Ends the count prompt; `then` is the key press that ended it, which
    /// runs `count` times (Return just ends the count).
    pub(super) fn finish_repeat(&mut self, digits: &str, then: Option<Input>) -> Action {
        let count = digits.parse::<usize>().unwrap_or(1).min(MAX_REPEAT);
        match then {
            Some(input) => {
                (0..count).fold(Action::None, |acc, _| acc.and(self.dispatch_once(input)))
            }
            None => {
                self.repeat = Some(count);
                self.say(format!("Next key runs {count} times"))
            }
        }
    }

    fn store_learned(&mut self, keys: Vec<Keypress>) -> Action {
        let n = keys.len();
        self.config.macros.borrow_mut().learned = keys;
        self.say(format!(
            "Learned {n} keys: F1 replays them, ^F8 binds them to a key"
        ))
    }

    fn controls_learning(&self, stroke: Stroke) -> bool {
        let config = Rc::clone(&self.config);
        let calls = config.keys.get(&stroke).unwrap_or_default();
        calls.iter().any(|c| CONTROL.contains(&c.name.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_editor;
    use super::*;

    fn ctrl(c: char) -> Input {
        Input::Key(Stroke {
            key: Key::Char(c),
            shift: false,
            ctrl: true,
        })
    }

    fn key(k: Key) -> Input {
        Input::Key(Stroke::plain(k))
    }

    fn typing(s: &str) -> Vec<Input> {
        s.chars().map(Input::Char).collect()
    }

    fn feed(ed: &mut Editor, inputs: impl IntoIterator<Item = Input>) {
        inputs.into_iter().for_each(|i| {
            ed.handle(i);
        });
    }

    #[test]
    fn learn_and_execute() {
        let mut ed = test_editor("a\nb\nc", 0);
        feed(
            &mut ed,
            [
                ctrl('l'),
                key(Key::Home),
                Input::Char('-'),
                key(Key::Down),
                ctrl('l'),
            ],
        );
        feed(&mut ed, [key(Key::F(1)), key(Key::F(1))]);
        assert_eq!(ed.text(), b"-a\n-b\n-c");
    }

    #[test]
    fn learned_keys_include_minibuffer_input() {
        let mut ed = test_editor("x foo y foo z", 0);
        feed(&mut ed, [ctrl('l'), ctrl('s')]);
        feed(&mut ed, typing("foo"));
        feed(&mut ed, [key(Key::Return), key(Key::Delete), ctrl('l')]);
        assert_eq!(ed.text(), b"x oo y foo z");
        feed(&mut ed, [key(Key::F(1))]);
        assert_eq!(ed.text(), b"x oo y oo z");
    }

    #[test]
    fn execute_ends_learning() {
        let mut ed = test_editor("", 0);
        feed(&mut ed, [ctrl('l'), Input::Char('a'), key(Key::F(1))]);
        assert!(ed.learning.is_none());
        feed(&mut ed, [key(Key::F(1))]);
        assert_eq!(ed.text(), b"aa");
    }

    #[test]
    fn bind_to_key_and_share_between_windows() {
        let mut ed = test_editor("", 0);
        let ctrl_f8 = Input::Key(Stroke {
            key: Key::F(8),
            shift: false,
            ctrl: true,
        });
        let target = Input::Key(Stroke {
            key: Key::F(12),
            shift: true,
            ctrl: false,
        });
        feed(
            &mut ed,
            [
                ctrl('l'),
                Input::Char('<'),
                Input::Char('>'),
                ctrl('l'),
                ctrl_f8,
                target,
            ],
        );
        assert_eq!(
            ed.message.as_deref(),
            Some("↑F12 now replays the 2 learned keys (this session)")
        );
        let mut other = ed.new_view();
        other.handle(target);
        ed.sync();
        assert_eq!(
            ed.text(),
            b"<><>",
            "typed once while learning, once replayed in the other window"
        );
    }

    #[test]
    fn universal_argument() {
        let cases: Vec<(&str, Vec<Input>, &str)> = vec![
            ("", [vec![ctrl('u')], typing("3x")].concat(), "xxx"),
            (
                "",
                [
                    vec![ctrl('u')],
                    typing("12"),
                    vec![key(Key::Return)],
                    typing("-"),
                ]
                .concat(),
                "------------",
            ),
            (
                "abcdef",
                [vec![ctrl('u')], typing("2"), vec![key(Key::Delete)]].concat(),
                "cdef",
            ),
            (
                "",
                [vec![ctrl('u'), key(Key::Return)], typing("y")].concat(),
                "y",
            ),
        ];
        for (text, inputs, want) in cases {
            let mut ed = test_editor(text, 0);
            feed(&mut ed, inputs);
            assert_eq!(String::from_utf8_lossy(&ed.text()), want, "{text:?}");
        }
    }
}
