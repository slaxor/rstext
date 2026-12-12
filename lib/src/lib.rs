//! zap core library.

pub mod canvas;
pub mod editor;
pub mod font;
pub mod furniture;
pub mod gap;
pub mod menu;
pub mod palette;

/// Returns a greeting for `name`.
pub fn greet(name: &str) -> String {
    format!("hello, {name}")
}
