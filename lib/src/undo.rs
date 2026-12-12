//! Undo/redo history of buffer edits. Consecutive typing and consecutive
//! deletions merge into one step; a newline ends a typing step. Bulk
//! changes (indenting lines, replace all) are one `Replace` step.

/// One reversible change to the buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Insert {
        pos: usize,
        bytes: Vec<u8>,
    },
    Delete {
        pos: usize,
        bytes: Vec<u8>,
    },
    Replace {
        pos: usize,
        old: Vec<u8>,
        new: Vec<u8>,
    },
}

impl Edit {
    /// The edit that reverts this one.
    pub fn inverse(&self) -> Edit {
        match self {
            Edit::Insert { pos, bytes } => Edit::Delete {
                pos: *pos,
                bytes: bytes.clone(),
            },
            Edit::Delete { pos, bytes } => Edit::Insert {
                pos: *pos,
                bytes: bytes.clone(),
            },
            Edit::Replace { pos, old, new } => Edit::Replace {
                pos: *pos,
                old: new.clone(),
                new: old.clone(),
            },
        }
    }
}

/// Undo and redo stacks.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

impl History {
    /// Records a fresh edit, merging it into the previous step where
    /// possible; clears the redo stack.
    pub fn record(&mut self, edit: Edit) {
        self.redo.clear();
        if let Some(last) = self.undo.last_mut()
            && merge(last, &edit)
        {
            return;
        }
        self.undo.push(edit);
    }

    /// Takes the latest step for undoing; the caller applies its inverse.
    pub fn undo(&mut self) -> Option<Edit> {
        let edit = self.undo.pop()?;
        self.redo.push(edit.clone());
        Some(edit)
    }

    /// Takes the latest undone step for reapplying.
    pub fn redo(&mut self) -> Option<Edit> {
        let edit = self.redo.pop()?;
        self.undo.push(edit.clone());
        Some(edit)
    }
}

fn merge(last: &mut Edit, next: &Edit) -> bool {
    match (last, next) {
        (
            Edit::Insert { pos, bytes },
            Edit::Insert {
                pos: at,
                bytes: more,
            },
        ) if *pos + bytes.len() == *at && !bytes.ends_with(b"\n") => {
            bytes.extend_from_slice(more);
            true
        }
        (
            Edit::Delete { pos, bytes },
            Edit::Delete {
                pos: at,
                bytes: more,
            },
        ) if *at + more.len() == *pos => {
            *pos = *at;
            bytes.splice(0..0, more.iter().copied());
            true
        }
        (
            Edit::Delete { pos, bytes },
            Edit::Delete {
                pos: at,
                bytes: more,
            },
        ) if *at == *pos => {
            bytes.extend_from_slice(more);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ins(pos: usize, s: &str) -> Edit {
        Edit::Insert {
            pos,
            bytes: s.into(),
        }
    }

    fn del(pos: usize, s: &str) -> Edit {
        Edit::Delete {
            pos,
            bytes: s.into(),
        }
    }

    #[test]
    fn merges_runs() {
        let cases = [
            (
                vec![ins(0, "a"), ins(1, "b"), ins(2, "c")],
                vec![ins(0, "abc")],
            ),
            (
                vec![ins(0, "a\n"), ins(2, "b")],
                vec![ins(0, "a\n"), ins(2, "b")],
            ),
            (
                vec![ins(0, "a"), ins(5, "b")],
                vec![ins(0, "a"), ins(5, "b")],
            ),
            (
                vec![del(2, "c"), del(1, "b"), del(0, "a")],
                vec![del(0, "abc")],
            ),
            (vec![del(0, "a"), del(0, "b")], vec![del(0, "ab")]),
            (
                vec![ins(0, "a"), del(0, "a")],
                vec![ins(0, "a"), del(0, "a")],
            ),
        ];
        for (edits, want) in cases {
            let mut h = History::default();
            edits.iter().cloned().for_each(|e| h.record(e));
            assert_eq!(h.undo, want, "{edits:?}");
        }
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut h = History::default();
        h.record(ins(0, "a"));
        h.record(del(0, "a"));
        assert_eq!(h.undo(), Some(del(0, "a")));
        assert_eq!(h.undo(), Some(ins(0, "a")));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo(), Some(ins(0, "a")));
        h.record(ins(1, "x"));
        assert_eq!(h.redo(), None, "a fresh edit drops the redo stack");
    }

    #[test]
    fn inverse_swaps_kind() {
        assert_eq!(ins(3, "ab").inverse(), del(3, "ab"));
        assert_eq!(del(3, "ab").inverse(), ins(3, "ab"));
        let replace = |old: &str, new: &str| Edit::Replace {
            pos: 1,
            old: old.into(),
            new: new.into(),
        };
        assert_eq!(replace("a", "bc").inverse(), replace("bc", "a"));
    }
}
