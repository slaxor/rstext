// SPDX-License-Identifier: GPL-3.0-only
//! Saving, inserting and opening files through wimp's file picker, drawn
//! over the window.

use std::path::PathBuf;

use wimp::filepicker::{FilePicker, PickEvent};

use super::{Action, Editor, Input};
use crate::canvas::{Canvas, Rect};

/// What the chosen file is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    SaveAs,
    SaveSelection,
    Insert,
    Open,
    /// Save, then close the window: the answer to the closing box.
    SaveAndClose,
}

impl Editor {
    /// Shows the file picker for `purpose`, next to the current file.
    pub(super) fn pick(&mut self, purpose: Purpose) -> Action {
        let current = self.doc.borrow().path.clone();
        let picker = match purpose {
            Purpose::SaveAs | Purpose::SaveAndClose => FilePicker::save(current.as_deref()),
            Purpose::SaveSelection => FilePicker::save(
                current
                    .as_deref()
                    .and_then(|p| p.parent())
                    .map(|d| d.join("selection"))
                    .as_deref(),
            ),
            Purpose::Insert | Purpose::Open => FilePicker::open(current.as_deref()),
        };
        self.popups.close();
        self.mini = None;
        self.picker = Some((picker, purpose));
        Action::Redraw
    }

    /// Input while the picker is open; `None` when it is not.
    pub(super) fn picker_input(&mut self, input: Input) -> Option<Action> {
        let (picker, purpose) = self.picker.as_mut()?;
        let purpose = *purpose;
        let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
        Some(match picker.handle(input, bounds, &self.config.font) {
            PickEvent::None => Action::None,
            PickEvent::Redraw => Action::Redraw,
            PickEvent::Cancelled => {
                self.picker = None;
                Action::Redraw
            }
            PickEvent::Chosen(path) => {
                self.picker = None;
                Action::Redraw.and(self.picked(purpose, path))
            }
        })
    }

    fn picked(&mut self, purpose: Purpose, path: PathBuf) -> Action {
        match purpose {
            Purpose::SaveAs => {
                self.doc.borrow_mut().path = Some(path);
                self.save()
            }
            Purpose::SaveAndClose => {
                self.doc.borrow_mut().path = Some(path);
                self.save_and_close()
            }
            Purpose::SaveSelection => self.save_selection(&path),
            Purpose::Insert => self.insert_file(&path),
            Purpose::Open => self.open_window(path),
        }
    }

    pub(super) fn draw_picker(&self, canvas: &mut Canvas) {
        if let Some((picker, _)) = &self.picker {
            let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
            picker.draw(canvas, bounds, &self.config.font);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{run_str, test_editor};
    use super::*;
    use crate::keymap::{Key, Stroke};

    fn typed(ed: &mut Editor, s: &str) {
        s.chars().for_each(|c| {
            ed.handle(Input::Char(c));
        });
    }

    fn enter(ed: &mut Editor) -> Action {
        ed.handle(Input::Key(Stroke::plain(Key::Return)))
    }

    #[test]
    fn files_opened_from_untouched_windows_take_their_place() {
        let path = std::env::temp_dir().join(format!("zap-replace-{}", std::process::id()));
        std::fs::write(&path, "opened").expect("temp file");
        let mut ed = test_editor("", 0);
        run_str(&mut ed, "FINDFILE");
        typed(&mut ed, &path.display().to_string());
        let open = enter(&mut ed);
        std::fs::remove_file(&path).expect("cleanup");
        match open {
            Action::Replace(window) => assert_eq!(window.text(), b"opened"),
            other => panic!("this window, not {other:?}"),
        }
    }

    #[test]
    fn files_handed_over_take_untouched_windows() {
        let path = std::env::temp_dir().join(format!("zap-handed-{}", std::process::id()));
        std::fs::write(&path, "handed").expect("temp file");
        for touched in [false, true] {
            let mut ed = test_editor(if touched { "mine" } else { "" }, 0);
            if touched {
                typed(&mut ed, "!");
            }
            let window = match (touched, wimp::app::View::open_file(&mut ed, &path)) {
                (false, Action::Replace(window)) | (true, Action::Open(window)) => window,
                (_, other) => panic!("touched {touched}: {other:?}"),
            };
            assert_eq!(window.text(), b"handed");
        }
        std::fs::remove_file(&path).expect("cleanup");
    }

    #[test]
    fn insert_and_open_take_the_chosen_file() {
        let path = std::env::temp_dir().join(format!("zap-pick-{}", std::process::id()));
        std::fs::write(&path, "inserted ").expect("temp file");
        let mut ed = test_editor("text", 0);
        run_str(&mut ed, "INSERTFILE");
        typed(&mut ed, &path.display().to_string());
        enter(&mut ed);
        assert_eq!(ed.text(), b"inserted text");
        run_str(&mut ed, "FINDFILE");
        typed(&mut ed, &path.display().to_string());
        let open = enter(&mut ed);
        std::fs::remove_file(&path).expect("cleanup");
        match open {
            Action::Open(window) => assert_eq!(window.text(), b"inserted "),
            other => panic!("a new window, not {other:?}"),
        }
    }

    #[test]
    fn escape_cancels_and_keys_go_back_to_the_text() {
        let mut ed = test_editor("", 0);
        run_str(&mut ed, "FINDFILE");
        assert!(ed.picker.is_some());
        ed.handle(Input::Key(Stroke::plain(Key::Escape)));
        assert!(ed.picker.is_none());
        typed(&mut ed, "x");
        assert_eq!(ed.text(), b"x");
    }
}
