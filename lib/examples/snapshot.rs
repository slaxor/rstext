// SPDX-License-Identifier: GPL-3.0-only
//! Renders a sample window headless and writes it as a PPM image.
//!
//! usage: cargo run -p rstext --example snapshot -- out.ppm [file] [scale]

use std::io::Write;
use std::rc::Rc;

use rstext::canvas::Canvas;
use rstext::config::Config;
use rstext::editor::{Button, Editor, Input};

const W: u32 = 640;
const H: u32 = 400;

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "snapshot.ppm".into());
    let src = args.next().unwrap_or_else(|| "lib/src/gap.rs".into());
    let scale: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut ed = Editor::open(src.into(), Rc::new(Config::builtin()))?;
    for input in [
        Input::Resize {
            w: W as i32,
            h: H as i32,
        },
        Input::Char('/'),
        Input::Press {
            x: 330,
            y: 120,
            button: Button::Menu,
        },
        Input::Motion { x: 340, y: 200 },
    ] {
        ed.handle(input);
    }
    let (w, h) = (W * scale, H * scale);
    let mut px = vec![0u32; (w * h) as usize];
    ed.draw(&mut Canvas::scaled(&mut px, w, h, scale));
    write_ppm(&out, w, h, &px)
}

fn write_ppm(path: &str, w: u32, h: u32, px: &[u32]) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(f, "P6 {w} {h} 255")?;
    for p in px {
        f.write_all(&p.to_be_bytes()[1..])?;
    }
    f.flush()
}
