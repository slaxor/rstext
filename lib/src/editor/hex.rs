// SPDX-License-Identifier: GPL-3.0-only
//! Layout of Zap's Byte, HalfWord, Word and DoubleWord modes: each row
//! shows 16 bytes as `address  units  ascii`. Pure arithmetic, no editor
//! state, so it is tested on its own.

pub(super) const ROW_BYTES: usize = 16;

/// Which half of a hex row the caret edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Hex,
    Ascii,
}

/// What a column of a hex row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Address,
    Unit { index: usize, digit: usize },
    Ascii { byte: usize },
}

/// Column geometry for a unit size and a document length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HexLayout {
    pub(super) unit: usize,
    pub(super) big_endian: bool,
    pub(super) len: usize,
}

impl HexLayout {
    /// Rows needed, including the row holding the append position.
    pub(super) fn rows(&self) -> usize {
        self.len / ROW_BYTES + 1
    }

    pub(super) fn address_digits(&self) -> usize {
        format!("{:x}", self.len).len().max(8)
    }

    fn units(&self) -> usize {
        ROW_BYTES / self.unit
    }

    /// First column of unit `i`; a gap splits the row in two halves.
    pub(super) fn unit_col(&self, i: usize) -> usize {
        self.address_digits() + 2 + i * (2 * self.unit + 1) + usize::from(i >= self.units() / 2)
    }

    pub(super) fn ascii_col(&self, byte: usize) -> usize {
        self.unit_col(self.units() - 1) + 2 * self.unit + 2 + byte
    }

    /// Total row width in columns.
    pub(super) fn width(&self) -> usize {
        self.ascii_col(ROW_BYTES)
    }

    /// What column `col` of a row shows; gaps snap to the unit before them.
    pub(super) fn hit(&self, col: usize) -> Hit {
        if col < self.unit_col(0) {
            return Hit::Address;
        }
        if col >= self.ascii_col(0) {
            return Hit::Ascii {
                byte: (col - self.ascii_col(0)).min(ROW_BYTES - 1),
            };
        }
        let index = (0..self.units())
            .rev()
            .find(|i| self.unit_col(*i) <= col)
            .unwrap_or(0);
        let digit = (col - self.unit_col(index)).min(2 * self.unit - 1);
        Hit::Unit { index, digit }
    }

    /// Byte offset within a unit and nibble (true = high) edited by `digit`,
    /// counted left to right as displayed.
    pub(super) fn digit_byte(&self, digit: usize) -> (usize, bool) {
        let pair = digit / 2;
        let byte = if self.big_endian {
            pair
        } else {
            self.unit - 1 - pair
        };
        (byte, digit.is_multiple_of(2))
    }

    /// Hex digits of one unit as displayed; bytes past the end are blank.
    pub(super) fn unit_text(&self, bytes: &[u8]) -> String {
        (0..self.unit)
            .map(|pair| {
                let (byte, _) = self.digit_byte(pair * 2);
                bytes
                    .get(byte)
                    .map_or_else(|| "  ".to_string(), |b| format!("{b:02X}"))
            })
            .collect()
    }
}

/// Character shown in the ASCII column for a byte.
pub(super) fn printable(b: u8) -> char {
    match b {
        0x20..=0x7e | 0xa0..=0xff => char::from(b),
        _ => '.',
    }
}

/// Parses an address as typed into Goto: `&1F`, `0x1f` or decimal.
pub(super) fn parse_address(text: &str) -> Option<usize> {
    let t = text.trim();
    match t
        .strip_prefix('&')
        .or_else(|| t.strip_prefix("0x"))
        .or_else(|| t.strip_prefix("0X"))
    {
        Some(hex) => usize::from_str_radix(hex, 16).ok(),
        None => t.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(unit: usize, big_endian: bool) -> HexLayout {
        HexLayout {
            unit,
            big_endian,
            len: 100,
        }
    }

    #[test]
    fn columns() {
        let cases = [
            (1, 0, 10, 0, 60, 76),
            (1, 7, 31, 0, 60, 76),
            (1, 8, 35, 0, 60, 76),
            (4, 1, 19, 0, 48, 64),
            (4, 2, 29, 0, 48, 64),
            (8, 1, 28, 0, 46, 62),
        ];
        for (unit, i, want_unit, byte, want_ascii, want_width) in cases {
            let l = layout(unit, false);
            assert_eq!(
                (l.unit_col(i), l.ascii_col(byte), l.width()),
                (want_unit, want_ascii, want_width),
                "unit {unit} index {i}"
            );
        }
    }

    #[test]
    fn hits() {
        let l = layout(4, false);
        let cases = [
            (0, Hit::Address),
            (9, Hit::Address),
            (10, Hit::Unit { index: 0, digit: 0 }),
            (17, Hit::Unit { index: 0, digit: 7 }),
            (18, Hit::Unit { index: 0, digit: 7 }),
            (19, Hit::Unit { index: 1, digit: 0 }),
            (28, Hit::Unit { index: 1, digit: 7 }),
            (48, Hit::Ascii { byte: 0 }),
            (50, Hit::Ascii { byte: 2 }),
            (80, Hit::Ascii { byte: 15 }),
        ];
        for (col, want) in cases {
            assert_eq!(l.hit(col), want, "col {col}");
        }
    }

    #[test]
    fn digits_map_to_bytes_by_endianness() {
        let cases = [
            (4, false, 0, (3, true)),
            (4, false, 1, (3, false)),
            (4, false, 7, (0, false)),
            (4, true, 0, (0, true)),
            (4, true, 6, (3, true)),
            (1, false, 1, (0, false)),
        ];
        for (unit, be, digit, want) in cases {
            assert_eq!(
                layout(unit, be).digit_byte(digit),
                want,
                "unit {unit} be {be} digit {digit}"
            );
        }
    }

    #[test]
    fn unit_text_by_endianness() {
        let cases = [
            (4, false, &[0x78, 0x56, 0x34, 0x12][..], "12345678"),
            (4, true, &[0x78, 0x56, 0x34, 0x12][..], "78563412"),
            (4, false, &[0xAB][..], "      AB"),
            (2, true, &[0x01][..], "01  "),
            (1, false, &[0x0f][..], "0F"),
        ];
        for (unit, be, bytes, want) in cases {
            assert_eq!(layout(unit, be).unit_text(bytes), want, "{bytes:?}");
        }
    }

    #[test]
    fn rows_include_append_position() {
        let cases = [(0, 1), (15, 1), (16, 2), (33, 3)];
        for (len, want) in cases {
            assert_eq!(
                HexLayout {
                    unit: 1,
                    big_endian: false,
                    len
                }
                .rows(),
                want,
                "len {len}"
            );
        }
    }

    #[test]
    fn addresses() {
        let cases = [
            ("&1F", Some(31)),
            ("0x1f", Some(31)),
            ("42", Some(42)),
            (" 10 ", Some(10)),
            ("zz", None),
        ];
        for (text, want) in cases {
            assert_eq!(parse_address(text), want, "{text:?}");
        }
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn addresses_past_4_gib_get_a_ninth_digit() {
        let layout = HexLayout {
            unit: 1,
            big_endian: false,
            len: 0x1_0000_0000,
        };
        assert_eq!(layout.address_digits(), 9);
    }

    #[test]
    fn printable_bytes() {
        let cases = [(b'A', 'A'), (0, '.'), (0x7f, '.'), (0xe4, 'ä')];
        for (b, want) in cases {
            assert_eq!(printable(b), want, "{b:#x}");
        }
    }
}
