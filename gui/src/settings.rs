// SPDX-License-Identifier: GPL-3.0-only
//! Configuration files and the command line.

use std::env;
use std::error::Error;
use std::path::PathBuf;

use rstext::config::{self, Config};
use wimp::frontend;

/// What the command line asks for.
pub enum Invocation {
    Help,
    Edit(Vec<PathBuf>),
}

/// Parses `rstext [--help] [file...]`.
pub fn invocation() -> Invocation {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return Invocation::Help;
    }
    Invocation::Edit(args.into_iter().map(PathBuf::from).collect())
}

/// Keys and menus from `~/.config/rstext/` (Windows: `%APPDATA%\rstext\`), each
/// falling back to the bundled one.
pub fn load_config() -> Result<Config, Box<dyn Error>> {
    let keys = frontend::read_config(super::APP, "keys", config::DEFAULT_KEYS)?;
    let menus = frontend::read_config(super::APP, "menus", config::DEFAULT_MENUS)?;
    Ok(Config::from_sources(&keys, &menus)?)
}
