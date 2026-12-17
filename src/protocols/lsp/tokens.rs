use serde_json::{json, Value};
use std::ops::Range;
use vitrifi::model::Location;

pub(super) type Point = (usize, usize);

pub(super) fn range(source: &str, span: Range<usize>) -> Value {
    let position = |offset| {
        let prefix: &str = &source[..offset];
        let line = prefix.bytes().filter(|&b| b == b'\n').count();
        let character = prefix.rsplit('\n').next().unwrap().encode_utf16().count();
        json!({"line":line,"character":character})
    };
    json!({"start":position(span.start),"end":position(span.end)})
}

// Both architecture parsers expose locations but not token end positions.
// Recover spans on parsed input only, keeping quoted strings opaque and
// skipping comments even between a declaration keyword and its name.
pub(super) struct Tokens<'a> {
    pub source: &'a str,
    spans: Vec<Range<usize>>,
    lines: Vec<usize>,
    locations: Vec<Point>,
}

impl<'a> Tokens<'a> {
    pub fn new(source: &'a str) -> Self {
        let lines = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut spans = vec![];
        let mut i = 0;
        while i < source.len() {
            let tail = &source[i..];
            let first = tail.chars().next().unwrap();
            if first.is_whitespace() {
                i += first.len_utf8();
                continue;
            }
            if tail.starts_with("//") {
                i += tail.find('\n').unwrap_or(tail.len());
                continue;
            }
            if let Some(comment) = tail.strip_prefix("/*") {
                i += comment.find("*/").map_or(tail.len(), |end| end + 4);
                continue;
            }
            let start = i;
            if first == '"' {
                let mut chars = tail[1..].char_indices();
                i = source.len();
                while let Some((offset, c)) = chars.next() {
                    if c == '\\' {
                        chars.next();
                    }
                    if c == '"' {
                        i = start + offset + 2;
                        break;
                    }
                }
            } else if first.is_ascii_alphanumeric() || first == '_' {
                i += tail
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
            } else {
                i += first.len_utf8();
            }
            spans.push(start..i);
        }
        // Index scalar offsets once so a long single-line document does not
        // require rescanning its entire prefix for every parser location.
        let mut prev = 0;
        let (mut line, mut column) = (1, 1);
        let locations = spans
            .iter()
            .map(|span| {
                for c in source[prev..span.start].chars() {
                    if c == '\n' {
                        line += 1;
                        column = 1;
                    } else {
                        column += 1;
                    }
                }
                prev = span.start;
                (line, column)
            })
            .collect();
        Self {
            locations,
            source,
            spans,
            lines,
        }
    }

    pub fn text(&self, i: usize) -> &'a str {
        self.spans
            .get(i)
            .map_or("", |span| &self.source[span.clone()])
    }

    pub fn range(&self, i: usize) -> Value {
        range(self.source, self.spans[i].clone())
    }

    pub fn cursor(&self, (line, character): Point) -> Option<usize> {
        let start = *self.lines.get(line)?;
        let mut units = 0;
        for (offset, c) in self.source[start..].split('\n').next()?.char_indices() {
            if units == character {
                let byte = start + offset;
                let i = self.spans.partition_point(|s| s.end <= byte);
                return self.spans.get(i)?.contains(&byte).then_some(i);
            }
            units += c.len_utf16();
            if units > character {
                break;
            }
        }
        None
    }

    pub fn at(&self, loc: &Location) -> Option<usize> {
        self.locations.binary_search(&(loc.line, loc.column)).ok()
    }

    pub fn find(&self, from: usize, needle: &str) -> Option<usize> {
        (from..self.spans.len()).find(|&i| self.text(i) == needle)
    }
}
