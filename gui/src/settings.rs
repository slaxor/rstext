//! Configuration files and the command line.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use zap::config::{self, Config};

/// What the command line asks for.
pub enum Invocation {
    Help,
    Edit(Vec<PathBuf>),
}

/// Parses `zap [--help] [file...]`.
pub fn invocation() -> Invocation {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return Invocation::Help;
    }
    Invocation::Edit(args.into_iter().map(PathBuf::from).collect())
}

/// Keys and menus from `~/.config/zap/` (Windows: `%APPDATA%\zap\`), each
/// falling back to the bundled one.
pub fn load_config() -> Result<Config, Box<dyn Error>> {
    let dir = config_dir();
    let keys = read_or(dir.as_deref(), "keys", config::DEFAULT_KEYS)?;
    let menus = read_or(dir.as_deref(), "menus", config::DEFAULT_MENUS)?;
    Ok(Config::from_sources(&keys, &menus)?)
}

/// Pixel scale: `ZAP_SCALE` or the display's factor rounded.
pub fn integer_scale(factor: f64) -> u32 {
    env::var("ZAP_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| factor.round().max(1.0) as u32)
}

fn config_dir() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
        .or_else(|| env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("zap"))
}

fn read_or(dir: Option<&Path>, name: &str, default: &str) -> io::Result<String> {
    let Some(path) = dir.map(|d| d.join(name)) else {
        return Ok(default.into());
    };
    match fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(default.into()),
        Err(e) => Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
        ok => ok,
    }
}
