// SPDX-License-Identifier: GPL-3.0-only
//! Byte gap buffer, the same split-buffer model Zap uses for file data.

use std::borrow::Cow;
use std::ops::Range;

const MIN_GAP: usize = 4096;

/// Bytes with a movable gap at the edit position, so typing is O(1).
#[derive(Default)]
pub struct GapBuffer {
    buf: Vec<u8>,
    gap: Range<usize>,
}

impl GapBuffer {
    /// Creates a buffer holding `bytes`, with the gap at the end.
    pub fn from_bytes(mut bytes: Vec<u8>) -> Self {
        let len = bytes.len();
        bytes.resize(len + MIN_GAP, 0);
        Self {
            buf: bytes,
            gap: len..len + MIN_GAP,
        }
    }

    /// Number of content bytes.
    pub fn len(&self) -> usize {
        self.buf.len() - self.gap.len()
    }

    /// Whether there is no content.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Byte at content offset `pos`.
    pub fn byte(&self, pos: usize) -> Option<u8> {
        let raw = if pos < self.gap.start {
            pos
        } else {
            pos + self.gap.len()
        };
        (pos < self.len()).then(|| self.buf[raw])
    }

    /// Iterates over all content bytes.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = u8> + '_ {
        let (front, back) = self.halves();
        front.iter().chain(back).copied()
    }

    /// Content bytes in `r`, borrowed unless the range spans the gap.
    pub fn range(&self, r: Range<usize>) -> Cow<'_, [u8]> {
        let (front, back) = self.halves();
        let split = front.len();
        if r.end <= split {
            Cow::Borrowed(&front[r])
        } else if r.start >= split {
            Cow::Borrowed(&back[r.start - split..r.end - split])
        } else {
            Cow::Owned([&front[r.start..], &back[..r.end - split]].concat())
        }
    }

    /// Inserts `bytes` before content offset `pos`.
    pub fn insert(&mut self, pos: usize, bytes: &[u8]) {
        self.move_gap(pos);
        self.reserve(bytes.len());
        self.buf[self.gap.start..self.gap.start + bytes.len()].copy_from_slice(bytes);
        self.gap.start += bytes.len();
    }

    /// Removes the content bytes in `r`.
    pub fn delete(&mut self, r: Range<usize>) {
        self.move_gap(r.start);
        self.gap.end += r.len().min(self.buf.len() - self.gap.end);
    }

    /// All content as one owned vector.
    pub fn to_vec(&self) -> Vec<u8> {
        self.iter().collect()
    }

    fn halves(&self) -> (&[u8], &[u8]) {
        (&self.buf[..self.gap.start], &self.buf[self.gap.end..])
    }

    fn move_gap(&mut self, pos: usize) {
        let pos = pos.min(self.len());
        if pos < self.gap.start {
            let n = self.gap.start - pos;
            self.buf.copy_within(pos..self.gap.start, self.gap.end - n);
            self.gap = pos..self.gap.end - n;
        } else if pos > self.gap.start {
            let n = pos - self.gap.start;
            self.buf
                .copy_within(self.gap.end..self.gap.end + n, self.gap.start);
            self.gap = pos..self.gap.end + n;
        }
    }

    fn reserve(&mut self, need: usize) {
        if self.gap.len() >= need {
            return;
        }
        let grow = need.max(MIN_GAP).max(self.buf.len() / 2);
        let tail = self.buf.len() - self.gap.end;
        self.buf.resize(self.buf.len() + grow, 0);
        let new_end = self.buf.len() - tail;
        self.buf
            .copy_within(self.gap.end..self.gap.end + tail, new_end);
        self.gap.end = new_end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Op {
        Ins(usize, &'static str),
        Del(Range<usize>),
    }

    #[test]
    fn edits() {
        use Op::*;
        let cases: &[(&str, &[Op], &str)] = &[
            ("", &[Ins(0, "zap")], "zap"),
            ("ac", &[Ins(1, "b")], "abc"),
            ("hello", &[Del(1..4)], "ho"),
            ("abc", &[Ins(3, "d"), Ins(0, "_"), Del(1..2)], "_bcd"),
            ("abc", &[Del(2..10)], "ab"),
            ("abc", &[Ins(99, "!")], "abc!"),
            (
                "ab",
                &[Ins(1, "x"), Ins(2, "y"), Del(0..1), Ins(3, "z")],
                "xybz",
            ),
        ];
        for (start, ops, want) in cases {
            let mut gb = GapBuffer::from_bytes(start.as_bytes().to_vec());
            for op in *ops {
                match op {
                    Ins(pos, s) => gb.insert(*pos, s.as_bytes()),
                    Del(r) => gb.delete(r.clone()),
                }
            }
            assert_eq!(
                String::from_utf8_lossy(&gb.to_vec()),
                *want,
                "start {start:?}"
            );
            assert_eq!(gb.len(), want.len());
        }
    }

    #[test]
    fn grows_beyond_initial_gap() {
        let mut gb = GapBuffer::from_bytes(b"<>".to_vec());
        let big = vec![b'x'; MIN_GAP * 3];
        gb.insert(1, &big);
        assert_eq!(gb.len(), big.len() + 2);
        assert_eq!(
            (gb.byte(0), gb.byte(1), gb.byte(gb.len() - 1)),
            (Some(b'<'), Some(b'x'), Some(b'>'))
        );
    }

    #[test]
    fn range_across_gap() {
        let mut gb = GapBuffer::from_bytes(b"abcdef".to_vec());
        gb.insert(3, b"-");
        let cases = [
            (0..3, "abc"),
            (4..7, "def"),
            (2..5, "c-d"),
            (0..7, "abc-def"),
        ];
        for (r, want) in cases {
            assert_eq!(&*gb.range(r.clone()), want.as_bytes(), "{r:?}");
        }
    }

    #[test]
    fn byte_lookup() {
        let mut gb = GapBuffer::from_bytes(b"ac".to_vec());
        gb.insert(1, b"b");
        let cases = [(0, Some(b'a')), (1, Some(b'b')), (2, Some(b'c')), (3, None)];
        for (pos, want) in cases {
            assert_eq!(gb.byte(pos), want, "pos {pos}");
        }
    }
}
