// SPDX-License-Identifier: GPL-3.0-only
//! Everything windows share: font, key bindings and menu definitions.

use std::cell::RefCell;

use crate::font::Font;
use crate::keymap::{Keymap, KeymapError, Macros};
use crate::menus::{MenuSet, MenusError};

/// Bundled keys source, overridable by the user.
pub const DEFAULT_KEYS: &str = include_str!("../assets/keys");
/// Bundled menus source, overridable by the user.
pub const DEFAULT_MENUS: &str = include_str!("../assets/menus");

/// Shared editor configuration.
pub struct Config {
    pub font: Font,
    /// What the Info box says.
    pub about: wimp::about::About,
    pub keys: Keymap,
    pub menus: MenuSet,
    /// Learned and bound key sequences of this session.
    pub macros: RefCell<Macros>,
}

/// A configuration source that failed to parse.
#[derive(Debug)]
pub enum ConfigError {
    Keys(KeymapError),
    Menus(MenusError),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Keys(e) => e.fmt(f),
            ConfigError::Menus(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// The bundled configuration.
    pub fn builtin() -> Self {
        Self::from_sources(DEFAULT_KEYS, DEFAULT_MENUS).expect("bundled config is valid")
    }

    /// Builds a configuration from keys and menus sources.
    pub fn from_sources(keys: &str, menus: &str) -> Result<Self, ConfigError> {
        Ok(Self {
            font: Font::spleen(),
            about: wimp::about!("rstext"),
            keys: Keymap::parse(keys).map_err(ConfigError::Keys)?,
            menus: MenuSet::parse(menus, &[]).map_err(ConfigError::Menus)?,
            macros: RefCell::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_has_window_menu() {
        let config = Config::builtin();
        assert!(config.menus.get("Text.Window").is_some());
    }

    #[test]
    fn reports_which_source_failed() {
        let cases = [
            ("Bogus X", DEFAULT_MENUS, "keys line 1"),
            (DEFAULT_KEYS, "\tbogus", "menus line 1"),
        ];
        for (keys, menus, want) in cases {
            let err = Config::from_sources(keys, menus).err().expect("must fail");
            assert!(err.to_string().starts_with(want), "{err}");
        }
    }
}
