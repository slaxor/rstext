//! Key bindings in the spirit of Zap's Keys file, one per line:
//! `[s][c]Key  COMMAND[:COMMAND...]`, `s` = Shift, `c` = Ctrl, `|` comments.

use std::collections::HashMap;
use std::fmt;

use crate::command::{self, Call};

/// A key independent of modifiers. Letters and digits only reach the
/// keymap together with Ctrl; plain typing is inserted directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    Insert,
    Return,
    Tab,
    Escape,
    Space,
    F(u8),
    Char(char),
}

/// A key with the modifiers held while pressing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Stroke {
    pub key: Key,
    pub shift: bool,
    pub ctrl: bool,
}

const NAMED: [(&str, Key); 15] = [
    ("Left", Key::Left),
    ("Right", Key::Right),
    ("Up", Key::Up),
    ("Down", Key::Down),
    ("Home", Key::Home),
    ("End", Key::End),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("Backspace", Key::Backspace),
    ("Delete", Key::Delete),
    ("Insert", Key::Insert),
    ("Return", Key::Return),
    ("Tab", Key::Tab),
    ("Escape", Key::Escape),
    ("Space", Key::Space),
];

impl Stroke {
    /// `key` without modifiers.
    pub const fn plain(key: Key) -> Self {
        Self {
            key,
            shift: false,
            ctrl: false,
        }
    }

    /// Parses Zap-style names like `F3`, `sLeft`, `cK`, `scF2`.
    pub fn parse(token: &str) -> Option<Self> {
        let split = token.find(|c: char| c != 's' && c != 'c')?;
        let (mods, name) = token.split_at(split);
        let (shift, ctrl) = (mods.contains('s'), mods.contains('c'));
        if mods.len() != usize::from(shift) + usize::from(ctrl) {
            return None;
        }
        Some(Self {
            key: parse_key(name)?,
            shift,
            ctrl,
        })
    }
}

fn parse_key(name: &str) -> Option<Key> {
    if let Some((_, key)) = NAMED.iter().find(|(n, _)| *n == name) {
        return Some(*key);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        return (1..=12).contains(&n).then_some(Key::F(n));
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_uppercase() || c.is_ascii_digit() => {
            Some(Key::Char(c.to_ascii_lowercase()))
        }
        _ => None,
    }
}

/// A parse error with its 1-based line number.
#[derive(Debug, PartialEq, Eq)]
pub struct KeymapError {
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "keys line {}: {}", self.line, self.msg)
    }
}

impl std::error::Error for KeymapError {}

/// Strokes bound to command sequences.
#[derive(Debug, Default)]
pub struct Keymap {
    bindings: HashMap<Stroke, Vec<Call>>,
}

impl Keymap {
    /// Parses a keys source; later lines override earlier ones.
    pub fn parse(src: &str) -> Result<Self, KeymapError> {
        let mut bindings = HashMap::new();
        for (i, raw) in src.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('|') {
                continue;
            }
            let err = |msg: String| KeymapError { line: i + 1, msg };
            let (token, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let stroke =
                Stroke::parse(token).ok_or_else(|| err(format!("unknown key {token:?}")))?;
            let calls = command::parse(rest).map_err(|e| err(e.0))?;
            bindings.insert(stroke, calls);
        }
        Ok(Self { bindings })
    }

    /// Commands bound to `stroke`.
    pub fn get(&self, stroke: &Stroke) -> Option<&[Call]> {
        self.bindings.get(stroke).map(Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(key: Key, shift: bool, ctrl: bool) -> Stroke {
        Stroke { key, shift, ctrl }
    }

    #[test]
    fn parses_stroke_names() {
        let cases = [
            ("F3", Some(stroke(Key::F(3), false, false))),
            ("sLeft", Some(stroke(Key::Left, true, false))),
            ("cK", Some(stroke(Key::Char('k'), false, true))),
            ("scF12", Some(stroke(Key::F(12), true, true))),
            ("csUp", Some(stroke(Key::Up, true, true))),
            ("PageDown", Some(stroke(Key::PageDown, false, false))),
            ("F13", None),
            ("ssLeft", None),
            ("cfoo", None),
            ("sc", None),
        ];
        for (token, want) in cases {
            assert_eq!(Stroke::parse(token), want, "{token:?}");
        }
    }

    #[test]
    fn binds_command_sequences() {
        let km =
            Keymap::parse("| comment\nF3 SAVE\ncD DELLINE:UP\ncD DELLINE\n").expect("keys parse");
        let names = |s: Stroke| {
            km.get(&s)
                .map(|calls| calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>())
        };
        let cases = [
            (Stroke::plain(Key::F(3)), Some(vec!["SAVE"])),
            (stroke(Key::Char('d'), false, true), Some(vec!["DELLINE"])),
            (Stroke::plain(Key::F(4)), None),
        ];
        for (s, want) in cases {
            assert_eq!(names(s), want, "{s:?}");
        }
    }

    #[test]
    fn reports_line_of_error() {
        let cases = [
            ("F3 SAVE\nBogus SAVE\n", 2, "unknown key"),
            ("F3 DELETE \"PREV\n", 1, "unterminated"),
        ];
        for (src, line, msg) in cases {
            let err = Keymap::parse(src).expect_err("must be rejected");
            assert_eq!(err.line, line, "{src:?}");
            assert!(err.msg.contains(msg), "{src:?}: {err}");
        }
    }

    #[test]
    fn bundled_keys_parse() {
        Keymap::parse(include_str!("../assets/keys")).expect("bundled keys are valid");
    }
}
