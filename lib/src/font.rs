//! Fixed-pitch bitmap fonts loaded from BDF, drawn ZapRedraw-style.

use std::collections::HashMap;
use std::fmt;

use crate::canvas::Canvas;

/// A fixed-pitch bitmap font. Every glyph is normalised to a full
/// `width` x `height` cell, one `u32` per row, leftmost pixel in bit `width - 1`.
pub struct Font {
    pub width: i32,
    pub height: i32,
    glyphs: HashMap<char, Vec<u32>>,
    blank: Vec<u32>,
}

/// Why a BDF source could not be loaded.
#[derive(Debug, PartialEq, Eq)]
pub struct FontError(pub String);

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bdf: {}", self.0)
    }
}

impl std::error::Error for FontError {}

struct RawGlyph {
    code: Option<char>,
    rows: Vec<u32>,
}

struct Cell {
    width: i32,
    height: i32,
    ascent: i32,
}

impl Font {
    /// The bundled Spleen 8x16 font (BSD-2-Clause, see `assets/LICENSE.spleen`).
    pub fn spleen_8x16() -> Self {
        Self::parse_bdf(include_str!("../assets/spleen-8x16.bdf"))
            .expect("bundled font is valid BDF")
    }

    /// Parses a fixed-pitch BDF font, at most 32 pixels wide.
    pub fn parse_bdf(src: &str) -> Result<Self, FontError> {
        let mut lines = src.lines().map(str::trim);
        let cell = parse_header(&mut lines)?;
        let mut glyphs = HashMap::new();
        while let Some(raw) = next_glyph(&mut lines, &cell)? {
            if let Some(c) = raw.code {
                glyphs.insert(c, raw.rows);
            }
        }
        let blank = vec![0; cell.height as usize];
        Ok(Self {
            width: cell.width,
            height: cell.height,
            glyphs,
            blank,
        })
    }

    /// Rows of `c`, falling back to `?` and then to an empty cell.
    pub fn glyph(&self, c: char) -> &[u32] {
        self.glyphs
            .get(&c)
            .or_else(|| self.glyphs.get(&'?'))
            .unwrap_or(&self.blank)
    }

    /// Whether the font has its own glyph for `c`.
    pub fn has(&self, c: char) -> bool {
        self.glyphs.contains_key(&c)
    }

    /// Draws `c` with its cell's top-left at (`x`, `y`); background untouched.
    pub fn draw_char(&self, canvas: &mut Canvas, x: i32, y: i32, c: char, fg: u32) {
        for (dy, bits) in self.glyph(c).iter().enumerate() {
            for dx in (0..self.width).filter(|dx| bits >> (self.width - 1 - dx) & 1 == 1) {
                canvas.put(x + dx, y + dy as i32, fg);
            }
        }
    }

    /// Draws `s` left to right, returns the width used in pixels.
    pub fn draw_str(&self, canvas: &mut Canvas, x: i32, y: i32, s: &str, fg: u32) -> i32 {
        let mut cx = x;
        for c in s.chars() {
            self.draw_char(canvas, cx, y, c, fg);
            cx += self.width;
        }
        cx - x
    }

    /// Width of `s` in pixels.
    pub fn str_width(&self, s: &str) -> i32 {
        s.chars().count() as i32 * self.width
    }
}

fn parse_header<'a>(lines: &mut impl Iterator<Item = &'a str>) -> Result<Cell, FontError> {
    let (mut bbox, mut ascent, mut descent) = (None, None, None);
    for line in lines.by_ref() {
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "FONTBOUNDINGBOX" => bbox = Some(nums::<4>(rest)?),
            "FONT_ASCENT" => ascent = Some(nums::<1>(rest)?[0]),
            "FONT_DESCENT" => descent = Some(nums::<1>(rest)?[0]),
            "CHARS" => break,
            _ => {}
        }
    }
    let [width, bbox_h, _, bbox_y] = bbox.ok_or_else(|| FontError("no FONTBOUNDINGBOX".into()))?;
    if !(1..=32).contains(&width) {
        return Err(FontError(format!("unsupported width {width}")));
    }
    let ascent = ascent.unwrap_or(bbox_h + bbox_y);
    let height = ascent + descent.unwrap_or(-bbox_y);
    Ok(Cell {
        width,
        height,
        ascent,
    })
}

fn next_glyph<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    cell: &Cell,
) -> Result<Option<RawGlyph>, FontError> {
    if !lines.by_ref().any(|l| l.starts_with("STARTCHAR")) {
        return Ok(None);
    }
    let (mut code, mut bbx) = (None, [0; 4]);
    for line in lines.by_ref() {
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "ENCODING" => {
                code = u32::try_from(nums::<1>(rest)?[0])
                    .ok()
                    .and_then(char::from_u32)
            }
            "BBX" => bbx = nums::<4>(rest)?,
            "BITMAP" => {
                return Ok(Some(RawGlyph {
                    code,
                    rows: read_bitmap(lines, cell, bbx)?,
                }))
            }
            _ => {}
        }
    }
    Err(FontError("glyph without BITMAP".into()))
}

fn read_bitmap<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    cell: &Cell,
    [bw, bh, bx, by]: [i32; 4],
) -> Result<Vec<u32>, FontError> {
    let mut rows = vec![0u32; cell.height as usize];
    let top = cell.ascent - by - bh;
    for i in 0..bh {
        let hex = lines
            .next()
            .ok_or_else(|| FontError("truncated BITMAP".into()))?;
        let bits =
            u64::from_str_radix(hex, 16).map_err(|e| FontError(format!("row {hex:?}: {e}")))?;
        let y = top + i;
        if (0..cell.height).contains(&y) {
            rows[y as usize] = place_row(bits, hex.len() as i32 * 4, bw, bx, cell.width);
        }
    }
    Ok(rows)
}

fn place_row(bits: u64, nbits: i32, bw: i32, bx: i32, width: i32) -> u32 {
    (0..bw)
        .filter(|i| bits >> (nbits - 1 - i) & 1 == 1)
        .map(|i| bx + i)
        .filter(|x| (0..width).contains(x))
        .fold(0, |row, x| row | 1 << (width - 1 - x))
}

fn nums<const N: usize>(rest: &str) -> Result<[i32; N], FontError> {
    let mut out = [0; N];
    let mut parts = rest.split_whitespace();
    for slot in &mut out {
        let part = parts
            .next()
            .ok_or_else(|| FontError(format!("expected {N} numbers in {rest:?}")))?;
        *slot = part
            .parse()
            .map_err(|_| FontError(format!("bad number {part:?}")))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: &str = "STARTFONT 2.1
FONTBOUNDINGBOX 4 4 0 -1
STARTPROPERTIES 2
FONT_ASCENT 3
FONT_DESCENT 1
ENDPROPERTIES
CHARS 3
STARTCHAR full
ENCODING 65
BBX 4 4 0 -1
BITMAP
F0
90
90
F0
ENDCHAR
STARTCHAR dot
ENCODING 46
BBX 1 1 2 0
BITMAP
80
ENDCHAR
STARTCHAR unencoded
ENCODING -1
BBX 4 4 0 -1
BITMAP
F0
F0
F0
F0
ENDCHAR
ENDFONT
";

    #[test]
    fn parses_cell_size() {
        let font = Font::parse_bdf(TINY).expect("tiny font parses");
        assert_eq!((font.width, font.height), (4, 4));
    }

    #[test]
    fn glyphs_are_placed_in_cell() {
        let font = Font::parse_bdf(TINY).expect("tiny font parses");
        let cases: [(char, [u32; 4]); 3] = [
            ('A', [0b1111, 0b1001, 0b1001, 0b1111]),
            ('.', [0, 0, 0b0010, 0]),
            ('x', [0; 4]),
        ];
        for (c, want) in cases {
            assert_eq!(font.glyph(c), want, "glyph {c:?}");
        }
    }

    #[test]
    fn rejects_broken_sources() {
        let cases = [
            ("CHARS 0\n", "no FONTBOUNDINGBOX"),
            (
                "FONTBOUNDINGBOX 40 4 0 0\nCHARS 0\n",
                "unsupported width 40",
            ),
            (
                "FONTBOUNDINGBOX 4 1 0 0\nCHARS 1\nSTARTCHAR a\nBBX 4 1 0 0\nBITMAP\nZZ\n",
                "row \"ZZ\"",
            ),
        ];
        for (src, want) in cases {
            let err = Font::parse_bdf(src).err().expect("source must be rejected");
            assert!(err.0.contains(want), "{src:?}: got {err}");
        }
    }

    #[test]
    fn bundled_font_loads() {
        let font = Font::spleen_8x16();
        assert_eq!((font.width, font.height), (8, 16));
        assert!(font.has('Z') && font.has('ä'));
    }
}
