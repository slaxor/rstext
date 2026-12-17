// SPDX-License-Identifier: GPL-3.0-only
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

    /// Records an overtyping `Replace`, merging it into the previous step
    /// when it touches the same or an adjacent byte range, so typing the
    /// digits of a word in hex modes is one step whatever the byte order.
    pub fn record_overtype(&mut self, edit: Edit) {
        self.redo.clear();
        if let Some(last) = self.undo.last_mut()
            && merge_overtype(last, &edit)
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

fn merge_overtype(last: &mut Edit, next: &Edit) -> bool {
    let (
        Edit::Replace { pos, old, new },
        Edit::Replace {
            pos: at,
            old: o2,
            new: n2,
        },
    ) = (last, next)
    else {
        return false;
    };
    let (p1, p2) = (*pos, *at);
    if p2 >= p1 && p2 + o2.len() <= p1 + new.len() && o2.len() == n2.len() {
        new[p2 - p1..p2 - p1 + n2.len()].copy_from_slice(n2);
    } else if p2 == p1 + new.len() {
        old.extend_from_slice(o2);
        new.extend_from_slice(n2);
    } else if p2 + o2.len() == p1 && o2.len() == n2.len() {
        old.splice(0..0, o2.iter().copied());
        new.splice(0..0, n2.iter().copied());
        *pos = p2;
    } else {
        return false;
    }
    true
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

    fn rep(pos: usize, old: &[u8], new: &[u8]) -> Edit {
        Edit::Replace {
            pos,
            old: old.to_vec(),
            new: new.to_vec(),
        }
    }

    #[test]
    fn overtype_merges_adjacent_replaces() {
        let cases = [
            (
                vec![rep(3, b"\x00", b"\x10"), rep(3, b"\x10", b"\x12")],
                vec![rep(3, b"\x00", b"\x12")],
            ),
            (
                vec![rep(3, b"a", b"b"), rep(2, b"c", b"d")],
                vec![rep(2, b"ca", b"db")],
            ),
            (
                vec![rep(0, b"a", b"b"), rep(1, b"c", b"d")],
                vec![rep(0, b"ac", b"bd")],
            ),
            (
                vec![rep(5, b"", b"\x00\x00\x01"), rep(6, b"\x00", b"\x02")],
                vec![rep(5, b"", b"\x00\x02\x01")],
            ),
            (
                vec![rep(0, b"a", b"b"), rep(9, b"c", b"d")],
                vec![rep(0, b"a", b"b"), rep(9, b"c", b"d")],
            ),
            (
                vec![ins(0, "a"), rep(0, b"a", b"b")],
                vec![ins(0, "a"), rep(0, b"a", b"b")],
            ),
        ];
        for (edits, want) in cases {
            let mut h = History::default();
            edits.iter().cloned().for_each(|e| h.record_overtype(e));
            assert_eq!(h.undo, want, "{edits:?}");
        }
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
