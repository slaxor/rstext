// SPDX-License-Identifier: GPL-3.0-only
//! No shell in the browser: `PIPE` and `FILTER` say so.

pub(super) fn run(_cmd: &str, _input: &[u8], _offset: usize) -> Result<Vec<u8>, String> {
    Err("No shell in the browser".into())
}
