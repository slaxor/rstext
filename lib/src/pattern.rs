// SPDX-License-Identifier: GPL-3.0-only
//! Search patterns over the raw bytes of a document: literal text or
//! regular expressions. `regex` does the work; patterns it cannot handle
//! (back-references, look-around) fall back to the backtracking
//! `fancy-regex`, which needs the text to be UTF-8.

use std::ops::Range;

use regex::bytes::RegexBuilder;

/// How a search string is interpreted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub regex: bool,
    pub case_sensitive: bool,
}

/// A compiled search pattern.
#[derive(Debug)]
pub enum Pattern {
    Linear(regex::bytes::Regex, bool),
    Backtracking(fancy_regex::Regex),
}

/// A match and, if asked for, its replacement text.
#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
    pub range: Range<usize>,
    pub replacement: Vec<u8>,
}

const NEEDS_UTF8: &str = "back-references and look-around only work on UTF-8 text";

impl Pattern {
    /// Compiles `text`; `^` and `$` match at line boundaries.
    pub fn new(text: &str, opts: Options) -> Result<Pattern, String> {
        let source = if opts.regex {
            text.to_string()
        } else {
            regex::escape(text)
        };
        let linear = RegexBuilder::new(&source)
            .case_insensitive(!opts.case_sensitive)
            .multi_line(true)
            .build();
        match linear {
            Ok(re) => Ok(Pattern::Linear(re, opts.regex)),
            Err(e) if opts.regex && e.to_string().contains("not supported") => {
                let flags = if opts.case_sensitive { "(?m)" } else { "(?mi)" };
                fancy_regex::Regex::new(&format!("{flags}{source}"))
                    .map(Pattern::Backtracking)
                    .map_err(|e| e.to_string())
            }
            Err(e) => Err(first_line(&e.to_string())),
        }
    }

    /// First match starting at or after `start`.
    pub fn find_at(&self, hay: &[u8], start: usize) -> Result<Option<Range<usize>>, String> {
        Ok(self.expand_at(hay, start, None)?.map(|hit| hit.range))
    }

    /// Match nearest to `from` in the given direction, wrapping around:
    /// forwards it may start at `from`, backwards it must start before it.
    pub fn find(
        &self,
        hay: &[u8],
        from: usize,
        backwards: bool,
    ) -> Result<Option<Range<usize>>, String> {
        if !backwards {
            return Ok(self
                .find_at(hay, from.min(hay.len()))?
                .or(self.find_at(hay, 0)?));
        }
        let all = self.all(hay)?;
        Ok(all
            .iter()
            .rev()
            .find(|r| r.start < from)
            .or(all.last())
            .cloned())
    }

    /// The match at or after `start` and, if `with` is given, its
    /// replacement: `$1`, `${name}` and `\1` refer to groups, `\n` and `\t`
    /// are newline and tab. Literal patterns insert `with` unchanged.
    pub fn expand_at(
        &self,
        hay: &[u8],
        start: usize,
        with: Option<&str>,
    ) -> Result<Option<Hit>, String> {
        match self {
            Pattern::Linear(re, regex) => {
                let Some(caps) = re.captures_at(hay, start) else {
                    return Ok(None);
                };
                let whole = caps
                    .get(0)
                    .map(|m| m.range())
                    .ok_or("match without group 0")?;
                let mut out = Vec::new();
                match (with, regex) {
                    (Some(w), true) => caps.expand(template(w).as_bytes(), &mut out),
                    (Some(w), false) => out.extend_from_slice(w.as_bytes()),
                    (None, _) => {}
                }
                Ok(Some(Hit {
                    range: whole,
                    replacement: out,
                }))
            }
            Pattern::Backtracking(re) => {
                let text = std::str::from_utf8(hay).map_err(|_| NEEDS_UTF8.to_string())?;
                let start = (start..=text.len())
                    .find(|i| text.is_char_boundary(*i))
                    .unwrap_or(text.len());
                let Some(caps) = re
                    .captures_from_pos(text, start)
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(None);
                };
                let whole = caps
                    .get(0)
                    .map(|m| m.range())
                    .ok_or("match without group 0")?;
                let out =
                    with.map(|w| fancy_regex::Expander::default().expansion(&template(w), &caps));
                Ok(Some(Hit {
                    range: whole,
                    replacement: out.unwrap_or_default().into_bytes(),
                }))
            }
        }
    }

    /// All matches, in order.
    pub fn all(&self, hay: &[u8]) -> Result<Vec<Range<usize>>, String> {
        let mut found = Vec::new();
        let mut at = 0;
        while at <= hay.len() {
            let Some(r) = self.find_at(hay, at)? else {
                break;
            };
            at = if r.is_empty() { r.end + 1 } else { r.end };
            found.push(r);
        }
        Ok(found)
    }

    /// Replaces every match from `start` on; returns the new bytes for
    /// `start..` and the number of replacements.
    pub fn replace_from(
        &self,
        hay: &[u8],
        start: usize,
        with: &str,
    ) -> Result<(Vec<u8>, usize), String> {
        let (mut out, mut count, mut copied, mut at) = (Vec::new(), 0, start, start);
        while at <= hay.len() {
            let Some(Hit {
                range: r,
                replacement: rep,
            }) = self.expand_at(hay, at, Some(with))?
            else {
                break;
            };
            out.extend_from_slice(&hay[copied..r.start]);
            out.extend_from_slice(&rep);
            count += 1;
            copied = r.end;
            at = if r.is_empty() { r.end + 1 } else { r.end };
        }
        out.extend_from_slice(&hay[copied.min(hay.len())..]);
        Ok((out, count))
    }
}

/// Turns `\1`, `\n`, `\t`, `\\` and `\$` into the `$` syntax the engines expand.
fn template(with: &str) -> String {
    let mut out = String::with_capacity(with.len());
    let mut chars = with.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek().copied()) {
            ('\\', Some(d)) if d.is_ascii_digit() => {
                chars.next();
                out.push_str(&format!("${{{d}}}"));
            }
            ('\\', Some(e @ ('n' | 't' | '\\' | '$'))) => {
                chars.next();
                out.push_str(match e {
                    'n' => "\n",
                    't' => "\t",
                    '\\' => "\\",
                    _ => "$$",
                });
            }
            _ => out.push(c),
        }
    }
    out
}

fn first_line(s: &str) -> String {
    s.lines()
        .rev()
        .find(|l| l.trim_start().starts_with("error:"))
        .unwrap_or(s)
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RE: Options = Options {
        regex: true,
        case_sensitive: false,
    };
    const LIT: Options = Options {
        regex: false,
        case_sensitive: false,
    };
    const CASE: Options = Options {
        regex: false,
        case_sensitive: true,
    };

    fn find(pat: &str, opts: Options, hay: &str, from: usize, back: bool) -> Option<Range<usize>> {
        Pattern::new(pat, opts)
            .expect("pattern compiles")
            .find(hay.as_bytes(), from, back)
            .expect("search runs")
    }

    #[test]
    fn finding() {
        let cases = [
            ("cat", LIT, "a Cat and a cat", 0, false, Some(2..5)),
            ("cat", CASE, "a Cat and a cat", 0, false, Some(12..15)),
            ("c.t", LIT, "cat c.t", 0, false, Some(4..7)),
            ("c.t", RE, "cat c.t", 1, false, Some(4..7)),
            ("c.t", RE, "cat c.t", 5, false, Some(0..3)),
            ("cat", LIT, "cat cat cat", 8, true, Some(4..7)),
            ("cat", LIT, "cat cat cat", 0, true, Some(8..11)),
            ("^b", RE, "ab\nbc", 0, false, Some(3..4)),
            (r"(\w+) \1", RE, "the the cat", 0, false, Some(0..7)),
            (r"foo(?=bar)", RE, "foobaz foobar", 0, false, Some(7..10)),
            ("dog", LIT, "cat", 0, false, None),
        ];
        for (pat, opts, hay, from, back, want) in cases {
            assert_eq!(
                find(pat, opts, hay, from, back),
                want,
                "{pat:?} in {hay:?} from {from}"
            );
        }
    }

    #[test]
    fn replacing() {
        let cases = [
            ("cat", LIT, "cat Cat", 0, "dog$1", "dog$1 dog$1", 2),
            (r"(\w+)=(\d+)", RE, "a=1, b=22", 0, "$2:$1", "1:a, 22:b", 2),
            (r"(\w+)=(\d+)", RE, "a=1, b=22", 0, r"\2:\1", "1:a, 22:b", 2),
            (
                r"(?P<k>\w+)=(?P<v>\d+)",
                RE,
                "a=1",
                0,
                "${v}<-${k}",
                "1<-a",
                1,
            ),
            ("x", RE, "x x", 1, r"\n", "x \n", 1),
            (r"(\w)\1", RE, "aa bb cd", 0, "<$1>", "<a> <b> cd", 2),
            ("^", RE, "a\nb", 0, "> ", "> a\n> b", 2),
            ("z", RE, "abc", 0, "y", "abc", 0),
        ];
        for (pat, opts, hay, start, with, want, n) in cases {
            let p = Pattern::new(pat, opts).expect("pattern compiles");
            let (out, count) = p
                .replace_from(hay.as_bytes(), start, with)
                .expect("replace runs");
            let full = [hay.as_bytes()[..start].to_vec(), out].concat();
            assert_eq!(
                (String::from_utf8_lossy(&full).as_ref(), count),
                (want, n),
                "{pat:?} -> {with:?}"
            );
        }
    }

    #[test]
    fn errors() {
        let cases = [("(unclosed", RE), ("(?<=a+)b(\\1", RE)];
        for (pat, opts) in cases {
            assert!(Pattern::new(pat, opts).is_err(), "{pat:?} must not compile");
        }
        let backtracking = Pattern::new(r"(a)\1", RE).expect("compiles");
        assert_eq!(
            backtracking.find(b"\xff aa", 0, false),
            Err(NEEDS_UTF8.to_string())
        );
        let linear = Pattern::new("a", RE).expect("compiles");
        assert_eq!(
            linear.find(b"\xff a", 0, false),
            Ok(Some(2..3)),
            "plain patterns work on any bytes"
        );
    }

    #[test]
    fn templates() {
        let cases = [
            (r"\1x", "${1}x"),
            (r"a\tb", "a\tb"),
            (r"\\1", r"\1"),
            (r"\$5", "$$5"),
            (r"\q", r"\q"),
        ];
        for (with, want) in cases {
            assert_eq!(template(with), want, "{with:?}");
        }
    }
}
