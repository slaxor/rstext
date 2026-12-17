// SPDX-License-Identifier: GPL-3.0-only
//! Zap commands implemented by the editor. Names follow Zap, so its keys
//! and menus files can be reused; anything not listed here is unknown and
//! shows up shaded in menus.

use std::rc::Rc;

use super::files::Purpose;
use super::minibuf::Prompt;
use super::modes::Mode;
use super::select::{lower, outdent, strip_trailing, swap_case, upper};
use super::{Action, Editor, TAB};
use crate::command::Call;

type Handler = fn(&mut Editor, &Call) -> Action;

/// A command: its Zap name, a one-line description for the help window
/// and menu hover help, and what it does.
pub(super) struct Command {
    pub(super) name: &'static str,
    pub(super) help: &'static str,
    run: Handler,
}

const fn cmd(name: &'static str, help: &'static str, run: Handler) -> Command {
    Command { name, help, run }
}

pub(super) const COMMANDS: &[Command] = &[
    cmd(
        "INFO",
        "Which zap this is: version, authors, license",
        |ed, _| {
            ed.popups.close();
            ed.info.open(&ed.config.about);
            Action::Redraw
        },
    ),
    cmd(
        "LEFT",
        "Move left one character (hex: one unit)",
        |ed, _| ed.move_to(ed.prev(ed.caret)),
    ),
    cmd(
        "RIGHT",
        "Move right one character (hex: one unit)",
        |ed, _| ed.move_to(ed.next(ed.caret)),
    ),
    cmd("UP", "Move up one line", |ed, _| ed.move_lines(-1)),
    cmd("DOWN", "Move down one line", |ed, _| ed.move_lines(1)),
    cmd("SLEFT", "Move to the previous word start", |ed, _| {
        ed.move_to(ed.word_left(ed.caret))
    }),
    cmd("SRIGHT", "Move to the next word start", |ed, _| {
        ed.move_to(ed.word_right(ed.caret))
    }),
    cmd("SUP", "Move up one page", |ed, _| {
        ed.move_lines(-(ed.rows() as isize))
    }),
    cmd("SDOWN", "Move down one page", |ed, _| {
        ed.move_lines(ed.rows() as isize)
    }),
    cmd("CLEFT", "Move to the start of the line", |ed, _| {
        ed.move_to(ed.row_start(ed.caret))
    }),
    cmd("CRIGHT", "Move to the end of the line", |ed, _| {
        ed.move_to(ed.row_end(ed.caret))
    }),
    cmd("CUP", "Move to the start of the file", |ed, _| {
        ed.move_to(0)
    }),
    cmd("CDOWN", "Move to the end of the file", |ed, _| {
        ed.move_to(ed.len())
    }),
    cmd(
        "RETURN",
        "Insert a line break, auto-indented if enabled",
        return_key,
    ),
    cmd(
        "TAB",
        "Insert a tab (hex modes: switch between hex and ASCII)",
        tab_key,
    ),
    cmd(
        "CHAR",
        "Insert the character with code n: CHAR 65",
        char_code,
    ),
    cmd(
        "DELETE",
        "Delete PREV, NEXT, WORD, LINE, LINESTART, LINEEND, FILESTART, FILEEND or FILE",
        |ed, call| delete(ed, call.str()),
    ),
    cmd(
        "DELETENEXT",
        "Delete the character after the caret",
        |ed, _| delete(ed, Some("NEXT")),
    ),
    cmd("DELLINE", "Delete the current line", |ed, _| {
        delete(ed, Some("LINE"))
    }),
    cmd("DELTOSTART", "Delete to the start of the line", |ed, _| {
        delete(ed, Some("LINESTART"))
    }),
    cmd("DELTOEND", "Delete to the end of the line", |ed, _| {
        delete(ed, Some("LINEEND"))
    }),
    cmd("JOINLINE", "Join the next line onto this one", join_line),
    cmd(
        "SPLITLINE",
        "Break the line at the caret, caret stays",
        split_line,
    ),
    cmd("FASTUNDO", "Undo the last change", |ed, _| ed.undo()),
    cmd("FULLUNDO", "Undo the last change", |ed, _| ed.undo()),
    cmd("REDO", "Redo the last undone change", |ed, _| ed.redo()),
    cmd(
        "SELREGION",
        "Start a selection that follows the caret",
        |ed, _| ed.start_region(),
    ),
    cmd("SELECTBUFFER", "Select the whole file", |ed, _| {
        ed.select(0..ed.len())
    }),
    cmd("SELECTWORD", "Select the word at the caret", |ed, _| {
        ed.select_word_at(ed.caret)
    }),
    cmd("SELECTLINE", "Select the line at the caret", |ed, _| {
        ed.select_line_at(ed.caret)
    }),
    cmd("CLEARSEL", "Clear the selection", |ed, _| {
        ed.clear_selection()
    }),
    cmd(
        "KEEPREGION",
        "Copy the selection to the clipboard",
        |ed, _| ed.copy_to_clipboard(),
    ),
    cmd("CUT", "Cut the selection to the clipboard", |ed, _| {
        ed.cut()
    }),
    cmd("PASTE", "Paste the clipboard at the caret", |ed, _| {
        ed.paste()
    }),
    cmd(
        "COPYSEL",
        "Copy the selection to the caret (RISC OS block copy)",
        |ed, _| ed.copy_selection_to_caret(),
    ),
    cmd(
        "MOVESEL",
        "Move the selection to the caret (RISC OS block move)",
        |ed, _| ed.move_selection_to_caret(),
    ),
    cmd(
        "UPPERCASE",
        "Convert the selection to upper case",
        |ed, _| ed.transform_selection(upper),
    ),
    cmd(
        "LOWERCASE",
        "Convert the selection to lower case",
        |ed, _| ed.transform_selection(lower),
    ),
    cmd("SWAPCASE", "Swap the case of the selection", |ed, _| {
        ed.transform_selection(swap_case)
    }),
    cmd(
        "INDENT",
        "Indent the selected lines (or this line)",
        |ed, _| {
            let unit = ed.indent_unit();
            ed.transform_lines(false, |l| {
                if l.is_empty() {
                    Vec::new()
                } else {
                    [unit.as_slice(), l].concat()
                }
            })
        },
    ),
    cmd(
        "OUTDENT",
        "Outdent the selected lines (or this line)",
        |ed, _| ed.transform_lines(false, outdent),
    ),
    cmd(
        "STRIPSPACES",
        "Strip trailing spaces (selection or whole file)",
        |ed, _| ed.transform_lines(true, strip_trailing),
    ),
    cmd(
        "SEARCHFORWARD",
        "Incremental search forwards; again for the next match",
        |ed, _| ed.start_search(false),
    ),
    cmd("SEARCHBUF", "Incremental search forwards", |ed, _| {
        ed.start_search(false)
    }),
    cmd(
        "SEARCHBACK",
        "Incremental search backwards; again for the previous match",
        |ed, _| ed.start_search(true),
    ),
    cmd(
        "SEARCHREGEX",
        "Toggle regular expressions in search and replace",
        |ed, _| toggle(&mut ed.regex_search),
    ),
    cmd(
        "SEARCHCASE",
        "Toggle case sensitive search and replace",
        |ed, _| toggle(&mut ed.case_sensitive),
    ),
    cmd(
        "NEXTMATCH",
        "Find the next match of the last search",
        |ed, _| ed.repeat_search(false),
    ),
    cmd(
        "LASTMATCH",
        "Find the previous match of the last search",
        |ed, _| ed.repeat_search(true),
    ),
    cmd(
        "REPLACE",
        "Replace from the caret on, asking at each match",
        |ed, _| ed.open_prompt(Prompt::Replace, ""),
    ),
    cmd(
        "GOTO",
        "Go to a line (hex modes: an address like &1F00)",
        |ed, _| {
            let prompt = if ed.hex().is_some() {
                Prompt::GotoAddress
            } else {
                Prompt::Goto
            };
            ed.open_prompt(prompt, "")
        },
    ),
    cmd(
        "MODEN",
        "Switch mode: Text, Byte, HalfWord, Word or DoubleWord",
        |ed, call| match call.str().and_then(Mode::by_name) {
            Some(mode) => ed.set_mode(mode),
            None => ed.say(format!("No mode {:?}", call.str().unwrap_or_default())),
        },
    ),
    cmd(
        "WFORMAT_TOGGLE",
        "WFORMAT_TOGGLE 17 toggles big endian in hex modes",
        |ed, call| match call.int() {
            Some(17) => toggle(&mut ed.big_endian),
            _ => Action::None,
        },
    ),
    cmd("COMMAND", "Type and run any command", |ed, _| {
        ed.open_prompt(Prompt::Command, "")
    }),
    cmd("HELP", "Open the help window", |ed, _| {
        ed.window(Editor::help(Rc::clone(&ed.config)))
    }),
    cmd("SAVE", "Save under a name you can change", |ed, _| {
        ed.pick(Purpose::SaveAs)
    }),
    cmd("QUICKSAVE", "Save under the current name", |ed, _| {
        ed.save()
    }),
    cmd("SAVESEL", "Save the selection to a file", |ed, _| {
        ed.pick(Purpose::SaveSelection)
    }),
    cmd("INSERTFILE", "Insert a file at the caret", |ed, _| {
        ed.pick(Purpose::Insert)
    }),
    cmd("FINDFILE", "Open a file in a new window", |ed, _| {
        ed.pick(Purpose::Open)
    }),
    cmd(
        "PIPE",
        "Show a shell command's output for the selection or file",
        |ed, call| match call.str() {
            Some(cmd) => ed.pipe(cmd),
            None => ed.open_prompt(Prompt::Pipe, ""),
        },
    ),
    cmd(
        "FILTER",
        "Replace the selection or file by a shell command's output",
        |ed, call| match call.str() {
            Some(cmd) => ed.filter(cmd),
            None => ed.open_prompt(Prompt::Filter, ""),
        },
    ),
    cmd("NEWFILE", "Open a new, empty window", |ed, _| {
        wimp::app::View::new_window(ed).map_or(Action::None, |e| Action::Open(Box::new(e)))
    }),
    cmd("NEWVIEW", "Open another window onto this file", |ed, _| {
        Action::Open(Box::new(ed.new_view()))
    }),
    cmd(
        "NEXTWINDOW",
        "Bring the next window to the front",
        |_, _| Action::NextWindow,
    ),
    cmd(
        "CLOSEWINDOW",
        "Close this window, asking if changes would be lost",
        |ed, _| ed.request_close(),
    ),
    cmd("TOGGLEWIND", "Toggle full screen", |_, _| {
        Action::ToggleSize
    }),
    cmd("ESCAPE", "Close menus and clear the selection", cancel),
    cmd("CANCEL", "Close menus and clear the selection", cancel),
    cmd("TOGGLEINSERT", "Toggle overwrite mode", |ed, _| {
        toggle(&mut ed.overwrite)
    }),
    cmd("READONLY", "Toggle read-only", |ed, _| {
        toggle(&mut ed.read_only)
    }),
    cmd("AUTOINDENT", "Toggle auto-indent on Return", |ed, _| {
        toggle(&mut ed.auto_indent)
    }),
    cmd(
        "TABSASSPACES",
        "Toggle inserting spaces for tabs",
        |ed, _| toggle(&mut ed.tabs_as_spaces),
    ),
    cmd(
        "LINENOS",
        "Line numbers: LINENOS 0 off, LINENOS 1 on",
        |ed, call| {
            ed.line_numbers = call.int().unwrap_or(1) != 0;
            Action::Redraw
        },
    ),
    cmd("TOGGLEMARK", "Set or clear a mark on this line", |ed, _| {
        ed.toggle_mark()
    }),
    cmd("DROPMARK", "Set or clear a mark on this line", |ed, _| {
        ed.toggle_mark()
    }),
    cmd("NEXTMARK", "Go to the next mark", |ed, _| {
        ed.jump_mark(true)
    }),
    cmd("LASTMARK", "Go to the previous mark", |ed, _| {
        ed.jump_mark(false)
    }),
    cmd("LEARN", "Start or stop recording keys", |ed, _| ed.learn()),
    cmd(
        "EXECUTE",
        "Replay the recorded keys (while recording: stop)",
        |ed, _| ed.execute(),
    ),
    cmd(
        "BINDTOKEY",
        "Bind the recorded keys to the next key pressed",
        |ed, _| ed.bind_to_key(),
    ),
    cmd(
        "UNIVERSALARG",
        "Repeat the next key: type a count, then the key",
        |ed, _| ed.start_repeat(),
    ),
    cmd("WC", "Count words, lines and bytes", |ed, _| {
        let all = ed.all_bytes();
        ed.say(count(&all))
    }),
    cmd(
        "WCSEL",
        "Count words, lines and bytes of the selection",
        |ed, _| match ed.sel.clone() {
            Some(r) => {
                let part = ed.bytes(r);
                ed.say(count(&part))
            }
            None => ed.say("No selection"),
        },
    ),
];

/// The command called `name`, if the editor implements it.
pub(super) fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// Whether the editor implements the command `name`.
pub(super) fn known(name: &str) -> bool {
    find(name).is_some()
}

pub(super) fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

impl Editor {
    /// Runs calls in order; unknown commands do nothing.
    pub(super) fn run(&mut self, calls: &[Call]) -> Action {
        calls.iter().fold(Action::None, |acc, call| {
            acc.and(find(&call.name).map_or(Action::None, |c| (c.run)(self, call)))
        })
    }

    /// Whether a menu entry running `calls` shows a tick.
    pub(super) fn ticked(&self, calls: &[Call]) -> bool {
        let Some(call) = calls.first() else {
            return false;
        };
        match call.name.as_str() {
            "TOGGLEINSERT" => self.overwrite,
            "READONLY" => self.read_only,
            "AUTOINDENT" => self.auto_indent,
            "TABSASSPACES" => self.tabs_as_spaces,
            "LINENOS" => (call.int().unwrap_or(1) != 0) == self.line_numbers,
            "LEARN" => self.learning.is_some(),
            "SEARCHREGEX" => self.regex_search,
            "SEARCHCASE" => self.case_sensitive,
            "MODEN" => call.str().is_some_and(|name| self.is_mode(name)),
            "WFORMAT_TOGGLE" => call.int() == Some(17) && self.big_endian,
            _ => false,
        }
    }

    fn toggle_mark(&mut self) -> Action {
        let line = self.caret_line();
        let found = self
            .doc
            .borrow()
            .marks
            .iter()
            .position(|m| self.line_of(*m) == line);
        let caret = self.caret;
        let mut doc = self.doc.borrow_mut();
        match found {
            Some(i) => {
                doc.marks.remove(i);
                drop(doc);
                self.say("Mark removed")
            }
            None => {
                doc.marks.push(caret);
                doc.marks.sort_unstable();
                drop(doc);
                self.say("Mark set")
            }
        }
    }

    fn jump_mark(&mut self, forward: bool) -> Action {
        let c = self.caret;
        let target = {
            let marks = &self.doc.borrow().marks;
            let found = if forward {
                marks.iter().find(|m| **m > c).or(marks.first())
            } else {
                marks.iter().rev().find(|m| **m < c).or(marks.last())
            };
            found.copied()
        };
        match target {
            Some(pos) => self.move_to(pos),
            None => self.say("No marks"),
        }
    }

    fn undo(&mut self) -> Action {
        if self.read_only {
            return Action::None;
        }
        let edit = self.doc.borrow_mut().history.undo();
        match edit {
            Some(edit) => self.apply(&edit.inverse()),
            None => self.say("Nothing to undo"),
        }
    }

    fn redo(&mut self) -> Action {
        if self.read_only {
            return Action::None;
        }
        let edit = self.doc.borrow_mut().history.redo();
        match edit {
            Some(edit) => self.apply(&edit),
            None => self.say("Nothing to redo"),
        }
    }

    fn word_right(&self, pos: usize) -> usize {
        let at = |p: usize| self.byte(p).is_some_and(is_word);
        let mut p = pos;
        while at(p) {
            p += 1;
        }
        while p < self.len() && !at(p) {
            p += 1;
        }
        p
    }

    fn word_left(&self, pos: usize) -> usize {
        let before = |p: usize| p > 0 && self.byte(p - 1).is_some_and(is_word);
        let mut p = pos;
        while p > 0 && !before(p) {
            p -= 1;
        }
        while before(p) {
            p -= 1;
        }
        p
    }
}

fn toggle(flag: &mut bool) -> Action {
    *flag = !*flag;
    Action::Redraw
}

fn cancel(ed: &mut Editor, _: &Call) -> Action {
    ed.popups.close();
    ed.clear_selection()
}

fn count(bytes: &[u8]) -> String {
    let words = bytes
        .split(u8::is_ascii_whitespace)
        .filter(|w| !w.is_empty())
        .count();
    let lines = bytes.iter().filter(|b| **b == b'\n').count();
    format!("{words} words, {lines} lines, {} bytes", bytes.len())
}

fn return_key(ed: &mut Editor, _: &Call) -> Action {
    if ed.hex().is_some() {
        return Action::None;
    }
    let indent: Vec<u8> = if ed.auto_indent {
        let start = ed.line_start(ed.caret_line());
        let line = ed.bytes(start..ed.caret);
        line.iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .copied()
            .collect()
    } else {
        Vec::new()
    };
    ed.insert(&[b"\n".as_slice(), &indent].concat())
}

fn tab_key(ed: &mut Editor, _: &Call) -> Action {
    if ed.hex().is_some() {
        return ed.toggle_pane();
    }
    if !ed.tabs_as_spaces {
        return ed.insert(b"\t");
    }
    let line = ed.caret_line();
    let col = super::col_of(&ed.glyphs(line), ed.caret - ed.line_start(line));
    ed.insert(&vec![b' '; TAB - col % TAB])
}

fn char_code(ed: &mut Editor, call: &Call) -> Action {
    let c = call
        .int()
        .and_then(|n| u32::try_from(n).ok())
        .and_then(char::from_u32);
    c.map_or(Action::None, |c| ed.type_char(c))
}

fn delete(ed: &mut Editor, what: Option<&str>) -> Action {
    let (c, line) = (ed.caret, ed.caret_line());
    let range = match what {
        None | Some("PREV") => ed.prev(c)..c,
        Some("NEXT") => c..ed.next(c),
        Some("WORD") => c..ed.word_right(c),
        Some("LINE") => ed.whole_line(line),
        Some("LINESTART") => ed.line_start(line)..c,
        Some("LINEEND") => c..ed.line_end(line),
        Some("FILESTART") => 0..c,
        Some("FILEEND") => c..ed.len(),
        Some("FILE") => 0..ed.len(),
        Some(_) => return Action::None,
    };
    ed.delete(range)
}

fn join_line(ed: &mut Editor, _: &Call) -> Action {
    let line = ed.caret_line();
    if line + 1 >= ed.line_count() {
        return Action::None;
    }
    let end = ed.line_end(line);
    ed.delete(end..end + 1)
}

fn split_line(ed: &mut Editor, _: &Call) -> Action {
    let at = ed.caret;
    let action = ed.insert(b"\n");
    ed.move_to(at).and(action)
}

#[cfg(test)]
mod tests {
    use super::super::{Input, run_str, test_editor};
    use crate::keymap::{Key, Stroke};

    fn run(text: &str, caret: usize, src: &str) -> (String, usize) {
        let mut ed = test_editor(text, caret);
        run_str(&mut ed, src);
        (String::from_utf8_lossy(&ed.text()).into_owned(), ed.caret())
    }

    #[test]
    fn movement_commands() {
        let text = "foo bar_baz, qux\nline two\n";
        let cases = [
            (0, "SRIGHT", 4),
            (4, "SRIGHT", 13),
            (13, "SRIGHT", 17),
            (13, "SLEFT", 4),
            (6, "SLEFT", 4),
            (0, "SLEFT", 0),
            (6, "CLEFT", 0),
            (6, "CRIGHT", 16),
            (20, "CUP", 0),
            (3, "CDOWN", 26),
            (2, "DOWN:CRIGHT", 25),
        ];
        for (caret, src, want) in cases {
            assert_eq!(run(text, caret, src).1, want, "{src} from {caret}");
        }
    }

    #[test]
    fn editing_commands() {
        let cases = [
            ("ab\ncd\nef", 4, "DELLINE", "ab\nef", 3),
            ("ab\ncd", 4, "DELLINE", "ab\n", 3),
            ("abcd", 2, "DELTOEND", "ab", 2),
            ("abcd", 2, "DELTOSTART", "cd", 0),
            ("ab\ncd", 1, "JOINLINE", "abcd", 2),
            ("ab\ncd", 4, "JOINLINE", "ab\ncd", 4),
            ("abcd", 2, "SPLITLINE", "ab\ncd", 2),
            ("abc", 1, "DELETE", "bc", 0),
            ("abc", 1, "DELETE \"PREV\"", "bc", 0),
            ("abc", 1, "DELETE \"NEXT\"", "ac", 1),
            ("one two", 0, "DELETE \"WORD\"", "two", 0),
            ("ab\ncd", 4, "DELETE \"FILESTART\"", "d", 0),
            ("ab\ncd", 1, "DELETE \"FILEEND\"", "a", 1),
            ("abc", 1, "DELETE \"BOGUS\"", "abc", 1),
            ("ab", 1, "CHAR 65", "aAb", 2),
            ("ab", 1, "CHAR 228", "aäb", 3),
            ("x", 0, "DELLINE:DELLINE", "", 0),
            ("\tx", 2, "RETURN", "\tx\n\t", 4),
            ("\tx", 2, "AUTOINDENT:RETURN", "\tx\n", 3),
            ("ab", 2, "TABSASSPACES:TAB", "ab      ", 8),
        ];
        for (text, caret, src, want, want_caret) in cases {
            assert_eq!(
                run(text, caret, src),
                (want.to_string(), want_caret),
                "{src} on {text:?}@{caret}"
            );
        }
    }

    #[test]
    fn undo_and_redo() {
        let cases = [
            ("", 0, "CHAR 97:CHAR 98:FASTUNDO", "", 0),
            ("", 0, "CHAR 97:RETURN:CHAR 98:FASTUNDO", "a\n", 2),
            ("", 0, "CHAR 97:RETURN:CHAR 98:FASTUNDO:FASTUNDO", "", 0),
            ("abc", 3, "DELETE:DELETE:FULLUNDO", "abc", 3),
            ("ab\ncd", 4, "DELLINE:FASTUNDO", "ab\ncd", 5),
            ("abc", 3, "DELETE:FASTUNDO:REDO", "ab", 2),
            ("abc", 0, "FASTUNDO:REDO", "abc", 0),
        ];
        for (text, caret, src, want, want_caret) in cases {
            assert_eq!(
                run(text, caret, src),
                (want.to_string(), want_caret),
                "{src} on {text:?}@{caret}"
            );
        }
    }

    #[test]
    fn read_only_blocks_changes() {
        let cases = [
            "CHAR 97",
            "DELETE",
            "DELLINE",
            "RETURN",
            "FASTUNDO",
            "SELECTBUFFER:INDENT",
        ];
        for src in cases {
            assert_eq!(
                run("ab", 1, &format!("READONLY:{src}")),
                ("ab".into(), 1),
                "{src}"
            );
        }
    }

    #[test]
    fn marks_follow_edits() {
        let cases = [
            ("a\nb\nc\n", 4, "TOGGLEMARK:CUP:NEXTMARK", 4),
            (
                "a\nb\nc\n",
                4,
                "TOGGLEMARK:CUP:CHAR 120:CHAR 120:NEXTMARK",
                6,
            ),
            ("a\nb\nc\n", 4, "TOGGLEMARK:CUP:DELLINE:NEXTMARK", 2),
            ("a\nb\nc\n", 0, "TOGGLEMARK:CDOWN:TOGGLEMARK:LASTMARK", 0),
            ("a\nb\n", 0, "TOGGLEMARK:TOGGLEMARK:CDOWN:NEXTMARK", 4),
        ];
        for (text, caret, src, want) in cases {
            assert_eq!(run(text, caret, src).1, want, "{src}");
        }
    }

    #[test]
    fn learn_and_execute() {
        let mut ed = test_editor("a\nb\nc", 0);
        let ctrl_l = Input::Key(Stroke {
            key: Key::Char('l'),
            shift: false,
            ctrl: true,
        });
        let f1 = Input::Key(Stroke::plain(Key::F(1)));
        let key = |k| Input::Key(Stroke::plain(k));
        for input in [
            ctrl_l,
            key(Key::Home),
            Input::Char('-'),
            key(Key::Down),
            ctrl_l,
            f1,
            f1,
        ] {
            ed.handle(input);
        }
        assert_eq!(ed.text(), b"-a\n-b\n-c");
    }

    #[test]
    fn word_count() {
        let mut ed = test_editor("one two\nthree", 0);
        run_str(&mut ed, "WC");
        assert_eq!(ed.message.as_deref(), Some("3 words, 1 lines, 13 bytes"));
    }

    #[test]
    fn known_commands() {
        let cases = [
            ("DELLINE", true),
            ("REDO", true),
            ("SPELL", false),
            ("dellline", false),
        ];
        for (name, want) in cases {
            assert_eq!(super::known(name), want, "{name}");
        }
    }
}
