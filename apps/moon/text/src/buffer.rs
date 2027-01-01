//! The text: a rope addressed by UTF-8 byte offsets.

use crate::Edit;
use ropey::{Rope, RopeSlice};
use std::{borrow::Cow, ops::Range};

/// Text in a rope. Cloning is cheap (ropes share their nodes), which is how
/// renders and searches take a snapshot without copying the document.
#[derive(Clone, Debug, Default)]
pub struct Buffer {
    rope: Rope,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Lines, counting the empty line after a final `\n`.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Byte offset where line `line` starts. Past the end gives the length.
    pub fn line_start(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return self.len();
        }
        self.rope.line_to_byte(line)
    }

    /// Byte offset where line `line` ends, before its `\n`.
    pub fn line_end(&self, line: usize) -> usize {
        let start = self.line_start(line);
        start + self.line_len(line)
    }

    /// Length of line `line` in bytes, without its `\n`.
    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let l = self.rope.line(line);
        let n = l.len_bytes();
        if n > 0 && l.byte(n - 1) == b'\n' {
            n - 1
        } else {
            n
        }
    }

    /// Line `line` without its `\n`. Borrowed when it sits in one chunk.
    pub fn line(&self, line: usize) -> Cow<'_, str> {
        if line >= self.rope.len_lines() {
            return Cow::Borrowed("");
        }
        let slice = self.rope.line(line);
        let len = self.line_len(line);
        let slice = slice.byte_slice(..len);
        slice_cow(slice)
    }

    /// The line holding byte `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        self.rope.byte_to_line(offset.min(self.len()))
    }

    /// (line, byte column) of `offset`.
    pub fn point(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.len());
        let line = self.line_of(offset);
        (line, offset - self.line_start(line))
    }

    /// Byte offset of (line, byte column), clamped to the line.
    pub fn offset(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        let start = self.line_start(line);
        self.clip(start + col.min(self.line_len(line)))
    }

    /// Text in `range` (clamped).
    pub fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        let end = range.end.min(self.len());
        let start = range.start.min(end);
        slice_cow(self.rope.byte_slice(start..end))
    }

    /// Count Unicode scalars without joining chunks of a long selection.
    pub fn char_count(&self, range: Range<usize>) -> usize {
        let end = range.end.min(self.len());
        self.rope.byte_to_char(end) - self.rope.byte_to_char(range.start.min(end))
    }

    pub fn char_at(&self, offset: usize) -> Option<char> {
        if offset >= self.len() {
            return None;
        }
        let ci = self.rope.byte_to_char(offset);
        Some(self.rope.char(ci))
    }

    pub fn char_before(&self, offset: usize) -> Option<char> {
        if offset == 0 || offset > self.len() {
            return None;
        }
        let ci = self.rope.byte_to_char(offset);
        Some(self.rope.char(ci - 1))
    }

    /// Round `offset` down to the nearest `char` boundary.
    pub fn clip(&self, offset: usize) -> usize {
        let offset = offset.min(self.len());
        let ci = self.rope.byte_to_char(offset);
        self.rope.char_to_byte(ci)
    }

    /// Apply `edits` (sorted, non-overlapping, on `char` boundaries).
    /// Applied back to front so earlier offsets stay valid.
    pub fn apply(&mut self, edits: &[Edit]) {
        for e in edits.iter().rev() {
            let a = self.rope.byte_to_char(e.range.start);
            let b = self.rope.byte_to_char(e.range.end);
            if a < b {
                self.rope.remove(a..b);
            }
            if !e.text.is_empty() {
                self.rope.insert(a, &e.text);
            }
        }
    }

    /// Lines touched by a byte range, as a line range.
    pub fn lines_in(&self, range: Range<usize>) -> Range<usize> {
        let a = self.line_of(range.start);
        let b = self.line_of(range.end);
        a..b + 1
    }
}

impl std::fmt::Display for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for chunk in self.rope.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

fn slice_cow(slice: RopeSlice<'_>) -> Cow<'_, str> {
    match slice.as_str() {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Owned(slice.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_points() {
        let b = Buffer::new("ab\ncdé\n");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.line(1), "cdé");
        assert_eq!(b.line(2), "");
        assert_eq!(b.line_start(1), 3);
        assert_eq!(b.line_end(1), 7);
        assert_eq!(b.point(5), (1, 2));
        assert_eq!(b.offset(1, 99), 7);
        assert_eq!(b.clip(6), 5);
    }

    #[test]
    fn only_newline_ends_a_line() {
        // Ropey's unicode_lines would break at each of these.
        let b = Buffer::new("a\rb\u{2028}c\u{85}d\x0Be\x0Cf\u{2029}g\r\nh");
        assert_eq!(b.line_count(), 2);
        assert_eq!(b.line(0), "a\rb\u{2028}c\u{85}d\x0Be\x0Cf\u{2029}g\r");
        assert_eq!(b.point(b.len()), (1, 1));
        assert_eq!(b.line_of(2), 0);
    }

    #[test]
    fn apply_back_to_front() {
        let mut b = Buffer::new("hello world");
        b.apply(&[Edit::new(0..5, "HELLO"), Edit::insert(11, "!")]);
        assert_eq!(b.to_string(), "HELLO world!");
    }

    #[test]
    fn counts_across_chunks_and_clamps_ranges() {
        let b = Buffer::new(&"a🌙é".repeat(4096));
        assert_eq!(b.char_count(1..usize::MAX), 12287);
        assert_eq!(b.char_count(1..5), 1);
        assert_eq!(b.char_count(5..5), 0);
    }
}
