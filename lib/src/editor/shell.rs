// SPDX-License-Identifier: GPL-3.0-only
//! The shell behind `PIPE` and `FILTER`: the command reads the bytes on
//! stdin and also finds them in the file `$RSTEXT_FILE`; `$RSTEXT_OFFSET` is
//! where they start, as `0x` hex.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Runs `cmd` with `sh -c`, `input` on stdin and in `$RSTEXT_FILE`; its
/// stdout on success, otherwise the first line it wrote to stderr.
pub(super) fn run(cmd: &str, input: &[u8], offset: usize) -> Result<Vec<u8>, String> {
    let file = scratch_path();
    fs::write(&file, input).map_err(|e| format!("{}: {e}", file.display()))?;
    let result = spawn(cmd, &file, offset);
    if let Err(e) = fs::remove_file(&file) {
        eprintln!("rstext: {}: {e}", file.display());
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
    std::env::temp_dir().join(format!("rstext-{}-pipe-{run}", std::process::id()))
}

#[cfg(all(test, unix))]
mod tests {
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
            let got = run(cmd, input.as_bytes(), offset)
                .map(|b| String::from_utf8(b).expect("test output is UTF-8"));
            assert_eq!(got.as_deref().map_err(|e| e.as_str()), want, "{cmd}");
        }
    }
}
