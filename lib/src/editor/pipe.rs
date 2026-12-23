// SPDX-License-Identifier: GPL-3.0-only
//! Running the selection (or the whole file) through a shell command:
//! `PIPE` shows the output in a new read-only window, `FILTER` replaces
//! the input with it. The command reads the bytes on stdin and also finds
//! them in the file `$RSTEXT_FILE`; `$RSTEXT_OFFSET` is where they start, as
//! `0x` hex. That is enough to drive a disassembler, e.g.
//! `objdump -D -b binary -m i386:x86-64 --adjust-vma=$RSTEXT_OFFSET $RSTEXT_FILE`.

use std::ops::Range;
use std::rc::Rc;

use super::{Action, Editor, shell};

impl Editor {
    pub(super) fn pipe(&mut self, cmd: &str) -> Action {
        let (r, input) = self.pipe_input();
        match shell::run(cmd, &input, r.start) {
            Ok(text) => {
                let output = Editor::output(format!("<{cmd}>"), text, Rc::clone(&self.config));
                self.window(output)
            }
            Err(e) => self.say(e),
        }
    }

    pub(super) fn filter(&mut self, cmd: &str) -> Action {
        if self.read_only {
            return self.say("Read only");
        }
        let (r, input) = self.pipe_input();
        match shell::run(cmd, &input, r.start) {
            Ok(text) => {
                let landed = r.start..r.start + text.len();
                let action = self.replace(r, text);
                self.caret = landed.end;
                action.and(self.select(landed))
            }
            Err(e) => self.say(e),
        }
    }

    fn pipe_input(&self) -> (Range<usize>, Vec<u8>) {
        let r = self.sel.clone().unwrap_or(0..self.len());
        let bytes = self.bytes(r.clone());
        (r, bytes)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::{run_str, test_editor};
    use super::*;

    #[test]
    fn filter_replaces_the_selection_or_everything() {
        let cases = [
            ("abc def", Some(4..7), "abc DEF"),
            ("abc def", None, "ABC DEF"),
        ];
        for (text, sel, want) in cases {
            let mut ed = test_editor(text, 0);
            if let Some(r) = sel {
                ed.select(r);
            }
            run_str(&mut ed, "FILTER \"tr a-z A-Z\"");
            assert_eq!(ed.all_bytes(), want.as_bytes(), "{text} {:?}", ed.sel);
        }
    }

    #[test]
    fn pipe_opens_an_output_window() {
        let mut ed = test_editor("hello", 0);
        ed.select(1..3);
        match run_str(&mut ed, "PIPE \"cat; printf %s $ZAP_OFFSET\"") {
            Action::Open(output) => {
                assert_eq!(output.title(), "<cat; printf %s $ZAP_OFFSET>");
                assert_eq!(output.text(), b"el0x1");
            }
            other => panic!("an output window, not {other:?}"),
        }
    }
}
