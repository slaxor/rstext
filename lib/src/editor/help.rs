//! The help window's text, generated from the configuration in use, so it
//! always lists the keys actually bound.

use std::fmt::Write;

use super::commands::{COMMANDS, find};
use crate::command::{Call, render};
use crate::config::Config;

const INTRO: &str = "\
Zap help                                   close this window with ^F2

Mouse
  Select (left)    place the caret; drag to select; double click: word,
                   triple click: line
  Menu (middle)    the Zap menu; move onto an arrow to open a submenu,
                   the bottom line tells what the entry under the pointer does
  Adjust (right)   extend the selection; choose a menu entry and keep the
                   menu open; on scroll arrows: scroll the other way

Bottom line (minibuffer)
  Asks for search text, line numbers, file names and commands, and shows
  messages. Return accepts, Escape cancels. A key without a binding says so
  here, in the notation of the keys file.

Modes (Mode menu)
  Text, Byte, HalfWord, Word, DoubleWord. Hex modes show address, hex and
  ASCII; Tab switches between hex and ASCII, Goto takes an address (&1F00).
  Files containing NUL bytes open in Byte mode.

Windows
  Several windows can show the same file; edits show up in all of them.
  The file is only asked about when its last window closes.
";

const OUTRO: &str = "
Configuration
  ~/.config/zap/keys    key bindings, one per line: [s][c]Key COMMAND[:COMMAND]
                        e.g. \"cS SEARCHFORWARD\" or \"scD DELLINE:UP\"
  ~/.config/zap/menus   menus in the syntax of Zap's Menus source files
  ZAP_SCALE=n           pixel scale, normally taken from the display
";

/// The help text for `config`.
pub(super) fn text(config: &Config) -> String {
    let mut out = String::from(INTRO);
    out.push_str("\nKeys (^ = Ctrl, ↑ = Shift)\n");
    for (stroke, calls) in config.keys.bindings() {
        let _ = writeln!(
            out,
            "  {:<8} {:<24} {}",
            stroke.label(),
            render(calls),
            describe(calls)
        );
    }
    out.push_str("\nOther commands (^Escape lets you type any command)\n");
    let bound = |name: &str| {
        config
            .keys
            .bindings()
            .iter()
            .any(|(_, calls)| calls.iter().any(|c| c.name == name))
    };
    for c in COMMANDS.iter().filter(|c| !bound(c.name)) {
        let _ = writeln!(out, "  {:<16} {}", c.name, c.help);
    }
    out.push_str(OUTRO);
    out
}

fn describe(calls: &[Call]) -> &'static str {
    match calls {
        [one] => find(&one.name).map_or("(not available in this version)", |c| c.help),
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_bound_keys_with_descriptions() {
        let text = text(&Config::builtin());
        let cases = [
            "  F3       SAVE                     Save under a name you can change",
            "  ^S       SEARCHFORWARD            Incremental search forwards; again for the next match",
            "  ↑^F2     MODEN \"Byte\"             Switch mode: Text, Byte, HalfWord, Word or DoubleWord",
            "  WC               Count words, lines and bytes",
        ];
        for line in cases {
            assert!(text.lines().any(|l| l == line), "missing {line:?}");
        }
    }

    #[test]
    fn every_command_has_help() {
        for c in COMMANDS {
            assert!(
                !c.help.is_empty() && !c.help.ends_with('.'),
                "{}: {:?}",
                c.name,
                c.help
            );
        }
    }
}
