// SPDX-License-Identifier: GPL-3.0-only
//! A document: bytes, line index, file name, undo history and marks,
//! shared by every view (window) showing it. Views catch up with edits
//! made elsewhere through the change log.

use std::io;
use std::ops::Range;
use std::path::PathBuf;

use crate::gap::GapBuffer;
use crate::undo::{Edit, History};

/// Where an edit happened: `removed` bytes at `pos` became `inserted` bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub pos: usize,
    pub removed: usize,
    pub inserted: usize,
}

impl Change {
    /// Where a position after the old text ends up after this change.
    pub fn map(&self, p: usize) -> usize {
        if p >= self.pos + self.removed {
            p - self.removed + self.inserted
        } else if p > self.pos {
            self.pos
        } else {
            p
        }
    }
}

/// Text or binary content with everything views share.
pub struct Document {
    buf: GapBuffer,
    lines: Vec<usize>,
    pub path: Option<PathBuf>,
    /// Shown instead of a path, e.g. for the help text.
    pub label: Option<String>,
    pub modified: bool,
    pub history: History,
    pub marks: Vec<usize>,
    changes: Vec<Change>,
}

impl Document {
    /// A document holding `bytes`, saved to `path`.
    pub fn new(bytes: Vec<u8>, path: Option<PathBuf>) -> Self {
        let mut doc = Self {
            buf: GapBuffer::from_bytes(bytes),
            lines: Vec::new(),
            path,
            label: None,
            modified: false,
            history: History::default(),
            marks: Vec::new(),
            changes: Vec::new(),
        };
        doc.reindex();
        doc
    }

    /// Reads `path`; a missing file gives an empty document that saves there.
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let bytes = match wimp::store::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            other => other?,
        };
        Ok(Self::new(bytes, Some(path)))
    }

    /// Title as Zap shows it: filename (or label), ` *` when modified.
    pub fn title(&self) -> String {
        let name = match (&self.path, &self.label) {
            (Some(p), _) => wimp::filetype::shown_path(p),
            (None, Some(label)) => label.clone(),
            (None, None) => "<Untitled>".into(),
        };
        if self.modified {
            format!("{name} *")
        } else {
            name
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn byte(&self, pos: usize) -> Option<u8> {
        self.buf.byte(pos)
    }

    /// A copy of the bytes in `r`.
    pub fn bytes(&self, r: Range<usize>) -> Vec<u8> {
        self.buf.range(r).into_owned()
    }

    /// A copy of all bytes.
    pub fn all(&self) -> Vec<u8> {
        self.buf.to_vec()
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.lines[line]
    }

    /// Line containing `pos`.
    pub fn line_of(&self, pos: usize) -> usize {
        self.lines.partition_point(|&s| s <= pos) - 1
    }

    /// Offset of the newline ending `line`, or the document end.
    pub fn line_end(&self, line: usize) -> usize {
        self.lines.get(line + 1).map_or(self.len(), |next| next - 1)
    }

    /// `line` including its newline.
    pub fn whole_line(&self, line: usize) -> Range<usize> {
        self.lines[line]..self.lines.get(line + 1).copied().unwrap_or(self.len())
    }

    /// Changes so far; a view remembers this to catch up later.
    pub fn version(&self) -> usize {
        self.changes.len()
    }

    /// Changes made after `version`.
    pub fn changes_since(&self, version: usize) -> &[Change] {
        &self.changes[version.min(self.changes.len())..]
    }

    /// Applies `edit` to the bytes, marks and line index and logs it.
    pub fn apply(&mut self, edit: &Edit) -> Change {
        let change = match edit {
            Edit::Insert { pos, bytes } => {
                self.buf.insert(*pos, bytes);
                Change {
                    pos: *pos,
                    removed: 0,
                    inserted: bytes.len(),
                }
            }
            Edit::Delete { pos, bytes } => {
                self.buf.delete(*pos..pos + bytes.len());
                Change {
                    pos: *pos,
                    removed: bytes.len(),
                    inserted: 0,
                }
            }
            Edit::Replace { pos, old, new } => {
                self.buf.delete(*pos..pos + old.len());
                self.buf.insert(*pos, new);
                Change {
                    pos: *pos,
                    removed: old.len(),
                    inserted: new.len(),
                }
            }
        };
        self.marks.iter_mut().for_each(|m| *m = change.map(*m));
        self.marks.dedup();
        self.modified = true;
        self.reindex();
        self.changes.push(change);
        change
    }

    /// Writes the bytes to the document's path.
    pub fn save(&mut self) -> io::Result<PathBuf> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| io::Error::other("no filename"))?;
        wimp::store::write(&path, self.buf.to_vec())?;
        self.modified = false;
        Ok(path)
    }

    fn reindex(&mut self) {
        self.lines = std::iter::once(0)
            .chain(
                self.buf
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| *b == b'\n')
                    .map(|(i, _)| i + 1),
            )
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_maps_positions() {
        let c = Change {
            pos: 4,
            removed: 2,
            inserted: 5,
        };
        let cases = [(0, 0), (4, 4), (5, 4), (6, 9), (10, 13)];
        for (p, want) in cases {
            assert_eq!(c.map(p), want, "position {p}");
        }
    }

    #[test]
    fn apply_logs_and_reindexes() {
        let mut doc = Document::new(b"ab\ncd".to_vec(), None);
        doc.marks = vec![4];
        doc.apply(&Edit::Insert {
            pos: 0,
            bytes: b"x\n".to_vec(),
        });
        assert_eq!(
            (doc.all(), doc.line_count(), doc.marks.clone()),
            (b"x\nab\ncd".to_vec(), 3, vec![6])
        );
        assert_eq!(
            doc.changes_since(0),
            [Change {
                pos: 0,
                removed: 0,
                inserted: 2
            }]
        );
        assert!(doc.changes_since(1).is_empty());
    }

    #[test]
    fn titles() {
        let mut doc = Document::new(Vec::new(), None);
        assert_eq!(doc.title(), "<Untitled>");
        doc.label = Some("<Help>".into());
        assert_eq!(doc.title(), "<Help>");
        doc.path = Some("/tmp/x".into());
        doc.modified = true;
        assert_eq!(doc.title(), "/tmp/x *");
        doc.path = Some("/tmp/notes,fff".into());
        assert_eq!(
            doc.title(),
            "/tmp/notes *",
            "the type stays out of the title"
        );
    }
}
