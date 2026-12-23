#![cfg_attr(windows, windows_subsystem = "windows")]
// SPDX-License-Identifier: GPL-3.0-only

mod settings;

use std::error::Error;
use std::rc::Rc;

use rstext::editor::{Editor, Restorer};
use settings::{Invocation, invocation, load_config};
use wimp::crash::{self, Destination};
use wimp::frontend;

const APP: &str = "rstext";
/// Where crash reports go: release builds get it from the CI (variables
/// CRASH_REPORTS_ENDPOINT, _BUCKET, _KEY_ID, secret _SECRET); others
/// keep reports on disk.
const CRASH_REPORTS: Option<Destination> = wimp::crash_destination!();
const WINDOW_SIZE: (u32, u32) = (640, 480);

fn main() -> Result<(), Box<dyn Error>> {
    let about = wimp::about!(APP);
    crash::init(about.name, about.version, CRASH_REPORTS);
    let config = Rc::new(load_config()?);
    let paths = match invocation() {
        Invocation::Help => {
            println!(
                "usage: rstext [--help] [file...]\n\n{}",
                Editor::help_text(&config)
            );
            return Ok(());
        }
        Invocation::Edit(paths) => paths,
    };
    let mut editors: Vec<Editor> = if paths.is_empty() {
        vec![Editor::new(Vec::new(), None, Rc::clone(&config))]
    } else {
        paths
            .into_iter()
            .map(|p| Editor::open(p, Rc::clone(&config)))
            .collect::<Result<_, _>>()?
    };
    let clipboard = frontend::system_clipboard();
    for editor in &mut editors {
        editor.set_clipboard(Rc::clone(&clipboard));
    }
    let mut restorer = Restorer::new(config, clipboard);
    frontend::run_restoring(APP, WINDOW_SIZE, editors, move |bytes| {
        restorer.restore(bytes)
    })
}
