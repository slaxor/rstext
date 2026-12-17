// SPDX-License-Identifier: GPL-3.0-only
//! The box that asks before closing a modified file: Discard closes,
//! Cancel keeps the window, Save saves (through the file picker when the
//! file has no name yet) and closes once the file is saved.

use wimp::dialog::{Dialog, DialogEvent};

use super::files::Purpose;
use super::{Action, Editor, Input};
use crate::canvas::{Canvas, Rect};

/// The answers of the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closing {
    Discard,
    Cancel,
    Save,
}

impl Editor {
    /// Closes the window, asking first if this is the last view of a
    /// modified file.
    pub(super) fn request_close(&mut self) -> Action {
        let last_view = std::rc::Rc::strong_count(&self.doc) == 1;
        if !(last_view && self.doc.borrow().modified) {
            return Action::Close;
        }
        self.popups.close();
        self.mini = None;
        self.closing = Some(
            Dialog::new("File modified", "Save the changes before closing?")
                .button("Discard", Closing::Discard)
                .button("Cancel", Closing::Cancel)
                .cancel()
                .button("Save", Closing::Save)
                .default(),
        );
        Action::Redraw
    }

    /// Input while the box is open; `None` when it is not.
    pub(super) fn closing_input(&mut self, input: Input) -> Option<Action> {
        let dialog = self.closing.as_mut()?;
        let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
        Some(match dialog.handle(input, bounds, &self.config.font) {
            DialogEvent::None => Action::None,
            DialogEvent::Redraw => Action::Redraw,
            DialogEvent::Chosen(answer) => {
                self.closing = None;
                Action::Redraw.and(self.answer_closing(answer))
            }
        })
    }

    fn answer_closing(&mut self, answer: Closing) -> Action {
        match answer {
            Closing::Discard => Action::Close,
            Closing::Cancel => Action::Redraw,
            Closing::Save if self.doc.borrow().path.is_none() => self.pick(Purpose::SaveAndClose),
            Closing::Save => self.save_and_close(),
        }
    }

    /// Saves, and closes when that worked.
    pub(super) fn save_and_close(&mut self) -> Action {
        let saved = self.save();
        if self.doc.borrow().modified {
            saved
        } else {
            Action::Close
        }
    }

    pub(super) fn draw_closing(&self, canvas: &mut Canvas) {
        if let Some(dialog) = &self.closing {
            let bounds = Rect::new(0, 0, self.layout.w, self.layout.h);
            dialog.draw(canvas, bounds, &self.config.font);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_editor;
    use super::*;
    use crate::keymap::{Key, Stroke};

    #[test]
    fn modified_files_ask_before_closing() {
        let cases = [
            (Input::Char('d'), Action::Close, false),
            (
                Input::Key(Stroke::plain(Key::Escape)),
                Action::Redraw,
                false,
            ),
            (Input::Char('c'), Action::Redraw, false),
            (Input::Key(Stroke::plain(Key::Return)), Action::Redraw, true),
        ];
        for (answer, want, picking) in cases {
            let mut ed = test_editor("abc", 0);
            ed.handle(Input::Char('x'));
            assert_eq!(ed.handle(Input::CloseRequest), Action::Redraw);
            assert!(ed.closing.is_some(), "the box is open");
            assert_eq!(ed.handle(answer), want, "{answer:?}");
            assert!(ed.closing.is_none(), "{answer:?} closes the box");
            assert_eq!(
                ed.picker.is_some(),
                picking,
                "{answer:?}: Save asks for a name"
            );
        }
    }

    #[test]
    fn unmodified_files_just_close() {
        assert_eq!(
            test_editor("abc", 0).handle(Input::CloseRequest),
            Action::Close
        );
    }

    #[test]
    fn info_shows_until_ok() {
        let mut ed = test_editor("", 0);
        let info = crate::command::parse("INFO").expect("a command");
        assert_eq!(ed.run(&info), Action::Redraw);
        assert!(ed.info.is_open());
        assert_eq!(
            ed.handle(Input::Key(Stroke::plain(Key::Return))),
            Action::Redraw
        );
        assert!(!ed.info.is_open());
    }
}
