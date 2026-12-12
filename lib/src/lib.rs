//! zap: a Zap-style text editor core, toolkit independent.
//!
//! Everything renders into a plain `0x00RRGGBB` pixel buffer, so the
//! front end only has to deliver [`editor::Input`] and blit pixels.

pub mod canvas;
pub mod editor;
pub mod font;
pub mod furniture;
pub mod gap;
pub mod menu;
pub mod palette;
