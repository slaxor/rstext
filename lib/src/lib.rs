//! zap: a Zap-style text editor core, toolkit independent.
//!
//! Everything renders into a plain `0x00RRGGBB` pixel buffer, so the
//! front end only has to deliver [`editor::Input`] and blit pixels.

pub mod canvas;
pub mod clipboard;
pub mod command;
pub mod config;
pub mod document;
pub mod editor;
pub mod font;
pub mod furniture;
pub mod gap;
pub mod keymap;
pub mod menu;
pub mod menus;
pub mod palette;
pub mod pattern;
pub mod undo;
