//! Running the selection (or the whole file) through a shell command:
//! `PIPE` shows the output in a new read-only window, `FILTER` replaces
//! the input with it. The command reads the bytes on stdin and also finds
//! them in the file `$ZAP_FILE`; `$ZAP_OFFSET` is where they start, as
//! `0x` hex. That is enough to drive a disassembler, e.g.
//! `objdump -D -b binary -m i386:x86-64 --adjust-vma=$ZAP_OFFSET $ZAP_FILE`.

use std::fs::{self, File};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Action, Editor};

impl Editor {
    pub(super) fn pipe(&mut self, cmd: &str) -> Action {
        let (r, input) = self.pipe_input();
        match run_shell(cmd, &input, r.start) {
            Ok(text) => Action::Output {
                title: format!("<{cmd}>"),
                text,
            },
            Err(e) => self.say(e),
        }
    }

    pub(super) fn filter(&mut self, cmd: &str) -> Action {
        if self.read_only {
            return self.say("Read only");
        }
        let (r, input) = self.pipe_input();
        match run_shell(cmd, &input, r.start) {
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

/// Runs `cmd` with `sh -c`, `input` on stdin and in `$ZAP_FILE`; its
/// stdout on success, otherwise the first line it wrote to stderr.
pub(super) fn run_shell(cmd: &str, input: &[u8], offset: usize) -> Result<Vec<u8>, String> {
    let file = scratch_path();
    fs::write(&file, input).map_err(|e| format!("{}: {e}", file.display()))?;
    let result = spawn(cmd, &file, offset);
    if let Err(e) = fs::remove_file(&file) {
        eprintln!("zap: {}: {e}", file.display());
    }
    result
}

fn spawn(cmd: &str, file: &Path, offset: usize) -> Result<Vec<u8>, String> {
    let stdin = File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let out = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .env("ZAP_FILE", file)
        .env("ZAP_OFFSET", format!("{offset:#x}"))
        .stdin(stdin)
        .output()
        .map_err(|e| format!("sh: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(match stderr.lines().find(|l| !l.trim().is_empty()) {
        Some(line) => line.trim().to_string(),
        None => format!("{cmd}: {}", out.status),
    })
}

fn scratch_path() -> PathBuf {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("zap-{}-pipe-{run}", std::process::id()))
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::{run_str, test_editor};
    use super::*;

    #[test]
    fn shell_commands_see_the_input() {
        let cases = [
            ("tr a-z A-Z", "abc", 0, Ok("ABC")),
            ("cat \"$ZAP_FILE\"", "from file", 0, Ok("from file")),
            ("printf %s \"$ZAP_OFFSET\"", "", 0x1f00, Ok("0x1f00")),
            ("echo boom >&2; exit 3", "", 0, Err("boom")),
            ("exit 4", "", 0, Err("exit 4: exit status: 4")),
        ];
        for (cmd, input, offset, want) in cases {
            let got = run_shell(cmd, input.as_bytes(), offset)
                .map(|b| String::from_utf8(b).expect("test output is UTF-8"));
            assert_eq!(got.as_deref().map_err(|e| e.as_str()), want, "{cmd}");
        }
    }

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
        let want = Action::Output {
            title: "<cat; printf %s $ZAP_OFFSET>".into(),
            text: b"el0x1".to_vec(),
        };
        assert_eq!(
            run_str(&mut ed, "PIPE \"cat; printf %s $ZAP_OFFSET\""),
            want
        );
    }
}
