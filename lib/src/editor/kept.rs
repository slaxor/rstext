// SPDX-License-Identifier: GPL-3.0-only
//! Windows kept across page reloads (see [`wimp::app::View::snapshot`]):
//! the document of each window, unsaved changes included. Windows that
//! showed the same file come back onto one document.

use std::cell::RefCell;
use std::rc::Rc;

use wimp::snapshot;

use super::Editor;
use crate::clipboard::Clipboard;
use crate::config::Config;
use crate::document::Document;

impl Editor {
    /// The window's document as kept; none for read-only windows (help,
    /// command output).
    pub(super) fn kept(&self) -> Option<Vec<u8>> {
        if self.read_only {
            return None;
        }
        let doc = self.doc.borrow();
        let kept = snapshot::Document {
            path: doc.path.clone(),
            modified: doc.modified,
            bytes: doc.all(),
        };
        Some(kept.to_bytes())
    }

    /// The document changed elsewhere to what `snapshot` holds: the
    /// bytes that differ are replaced, as one edit, so the caret stays
    /// with the text around it. The window keeps its file.
    pub(super) fn take_in(&mut self, snapshot: &[u8]) -> bool {
        let Some(kept) = snapshot::Document::parse(snapshot) else {
            return false;
        };
        let old = self.doc.borrow().all();
        let new = kept.bytes;
        let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let tail = old[start..]
            .iter()
            .rev()
            .zip(new[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        self.replace(
            start..old.len() - tail,
            new[start..new.len() - tail].to_vec(),
        );
        true
    }

    /// New and empty: a file opened from here takes its place.
    pub(super) fn untouched(&self) -> bool {
        let doc = self.doc.borrow();
        !self.read_only
            && doc.path.is_none()
            && doc.label.is_none()
            && !doc.modified
            && doc.is_empty()
    }
}

/// Turns kept windows back into editors, all sharing one clipboard.
pub struct Restorer {
    config: Rc<Config>,
    clipboard: Rc<RefCell<dyn Clipboard>>,
    docs: Vec<Rc<RefCell<Document>>>,
}

impl Restorer {
    /// Restores with `config` and `clipboard`.
    pub fn new(config: Rc<Config>, clipboard: Rc<RefCell<dyn Clipboard>>) -> Restorer {
        Restorer {
            config,
            clipboard,
            docs: Vec::new(),
        }
    }

    /// The window [`Editor::kept`] wrote `bytes` for; onto the document
    /// of an earlier window on the same file, if there was one.
    pub fn restore(&mut self, bytes: &[u8]) -> Option<Editor> {
        let kept = snapshot::Document::parse(bytes)?;
        let shown = kept.path.as_ref().and_then(|path| {
            self.docs
                .iter()
                .find(|d| d.borrow().path.as_ref() == Some(path))
        });
        let doc = match shown {
            Some(doc) => Rc::clone(doc),
            None => {
                let mut doc = Document::new(kept.bytes, kept.path);
                doc.modified = kept.modified;
                let doc = Rc::new(RefCell::new(doc));
                self.docs.push(Rc::clone(&doc));
                doc
            }
        };
        let mut editor = Editor::view(doc, Rc::clone(&self.config));
        editor.clipboard = Rc::clone(&self.clipboard);
        Some(editor)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::clipboard::Memory;

    fn restorer() -> Restorer {
        Restorer::new(
            Rc::new(Config::builtin()),
            Rc::new(RefCell::new(Memory::default())),
        )
    }

    fn editor(text: &str, path: Option<&str>, modified: bool) -> Editor {
        let ed = Editor::new(
            text.into(),
            path.map(PathBuf::from),
            Rc::new(Config::builtin()),
        );
        ed.doc.borrow_mut().modified = modified;
        ed
    }

    #[test]
    fn windows_come_back_with_their_documents() {
        let cases = [
            ("", None, false),
            ("draft\n", None, true),
            ("saved\n", Some("/home/a"), false),
            ("\0binary\n", Some("/home/b"), true),
        ];
        for (text, path, modified) in cases {
            let ed = editor(text, path, modified);
            let back = restorer()
                .restore(&ed.kept().expect("kept"))
                .expect("restored");
            assert_eq!(back.text(), text.as_bytes(), "{text:?}");
            assert_eq!(
                back.doc.borrow().title(),
                ed.doc.borrow().title(),
                "{text:?}"
            );
            assert_eq!(back.mode, ed.mode, "{text:?}");
        }
    }

    #[test]
    fn windows_on_one_file_share_its_document() {
        let mut restorer = restorer();
        let kept = [
            editor("a", Some("/home/a"), true).kept(),
            editor("b", Some("/home/b"), false).kept(),
            editor("a", Some("/home/a"), true).kept(),
            editor("", None, false).kept(),
            editor("", None, false).kept(),
        ];
        let back: Vec<Editor> = kept
            .iter()
            .map(|k| {
                restorer
                    .restore(k.as_deref().expect("kept"))
                    .expect("restored")
            })
            .collect();
        let shared = |i: usize, j: usize| Rc::ptr_eq(&back[i].doc, &back[j].doc);
        let cases = [((0, 2), true), ((0, 1), false), ((3, 4), false)];
        for ((i, j), want) in cases {
            assert_eq!(shared(i, j), want, "windows {i} and {j}");
        }
    }

    #[test]
    fn taking_in_replaces_what_differs_and_keeps_the_caret() {
        let cases = [
            ("hello world", 6, "hello there world", 12),
            ("hello world", 6, "hello world", 6),
            ("abc", 3, "", 0),
            ("", 0, "new", 3),
            ("one two", 7, "one 2", 5),
        ];
        for (before, caret, after, want_caret) in cases {
            let mut ed = editor(before, Some("/home/mine"), false);
            ed.caret = caret;
            let theirs = editor(after, Some("/home/theirs"), true)
                .kept()
                .expect("kept");
            assert!(ed.take_in(&theirs), "{before:?}");
            assert_eq!(ed.text(), after.as_bytes(), "{before:?}");
            assert_eq!(ed.caret, want_caret, "{before:?} -> {after:?}");
            assert_eq!(ed.doc.borrow().path, Some(PathBuf::from("/home/mine")));
            assert_eq!(ed.doc.borrow().modified, before != after, "{before:?}");
        }
        assert!(!editor("", None, false).take_in(b"garbage"));
    }

    #[test]
    fn only_new_empty_windows_are_untouched() {
        let mut output = editor("", None, false);
        output.read_only = true;
        let cases = [
            (editor("", None, false), true),
            (editor("text", None, false), false),
            (editor("", Some("/home/a"), false), false),
            (editor("", None, true), false),
            (output, false),
        ];
        for (i, (ed, want)) in cases.into_iter().enumerate() {
            assert_eq!(ed.untouched(), want, "case {i}");
            assert_eq!(ed.kept().is_some(), !ed.read_only, "case {i}");
        }
    }
}
