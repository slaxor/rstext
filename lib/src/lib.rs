// SPDX-License-Identifier: GPL-3.0-only
//! rstext: a text and hex editor core, toolkit independent.
//!
//! Everything renders into a plain `0x00RRGGBB` pixel buffer, so the
//! front end only has to deliver [`editor::Input`] and blit pixels. The
//! look and feel comes from [`wimp`], re-exported here under the
//! module names rstext always used.

pub use wimp::{canvas, clipboard, command, font, furniture, keymap, menu, menus, palette};

pub mod config;
pub mod document;
pub mod editor;
pub mod gap;
pub mod pattern;
pub mod undo;
