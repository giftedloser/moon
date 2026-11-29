//! Soft wrap by display column.
//!
//! The code view uses a monospace face, so a line's width is its column
//! count and wrapping needs no font. The map keeps, per line, where its
//! extra rows start, plus a running total of rows so a scroll position
//! turns into a line with one binary search.

use crate::{movement::char_width, Buffer};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WrapMap {
    /// Columns per row; 0 turns wrapping off.
    width: usize,
    tab: usize,
    /// Per line: byte offsets (within the line) where rows 2.. begin.
    breaks: Vec<Vec<u32>>,
    /// `first_row[i]` is line i's first display row; one extra at the end
    /// holds the total.
    first_row: Vec<usize>,
}

impl WrapMap {
    pub fn new(buf: &Buffer, width: usize, tab: usize) -> Self {
        let mut m = Self {
            width,
            tab: tab.max(1),
            breaks: Vec::new(),
            first_row: Vec::new(),
        };
        m.rebuild(buf);
        m
    }

    pub fn width(&self) -> usize {
        self.width
    }

    /// Re-wrap everything at a new width (window resized, wrap toggled).
    pub fn set_width(&mut self, buf: &Buffer, width: usize, tab: usize) {
        if width == self.width && tab.max(1) == self.tab && self.breaks.len() == buf.line_count() {
            return;
        }
        self.width = width;
        self.tab = tab.max(1);
        self.rebuild(buf);
    }

    fn rebuild(&mut self, buf: &Buffer) {
        let n = buf.line_count();
        if self.width == 0 {
            self.breaks = vec![Vec::new(); n];
        } else {
            // One pass over the rope. Most lines are short plain text that
            // can't wrap: those are settled by a byte scan, with no copy and
            // no width measuring (a 32 MB file wraps in a fraction of the
            // time it took line by line).
            let mut breaks = Vec::with_capacity(n);
            for line in buf.rope().lines().take(n) {
                breaks.push(self.wrap_slice(line));
            }
            breaks.resize(n, Vec::new());
            self.breaks = breaks;
        }
        self.recount(0);
    }

    /// Wrap one rope line (with its `\n`, if any).
    fn wrap_slice(&self, line: ropey::RopeSlice) -> Vec<u32> {
        let mut len = line.len_bytes();
        if len > 0 && line.byte(len - 1) == b'\n' {
            len -= 1;
        }
        // Plain ASCII with no tabs is one column per byte.
        if len <= self.width
            && line
                .byte_slice(..len)
                .chunks()
                .all(|c| c.bytes().all(|b| b.is_ascii() && b != b'\t'))
        {
            return Vec::new();
        }
        let slice = line.byte_slice(..len);
        match slice.as_str() {
            Some(s) => self.wrap(s),
            None => self.wrap(&slice.to_string()),
        }
    }

    /// Lines `old` were replaced by `new_count` lines starting at the same
    /// line; re-wrap just those.
    pub fn update(&mut self, buf: &Buffer, old: Range<usize>, new_count: usize) {
        let start = old.start.min(self.breaks.len());
        let end = old.end.min(self.breaks.len());
        let fresh: Vec<Vec<u32>> = (start..start + new_count)
            .map(|l| self.wrap(&buf.line(l)))
            .collect();
        self.breaks.splice(start..end, fresh);
        if self.breaks.len() != buf.line_count() {
            // Out of step (shouldn't happen): start over rather than lie.
            self.rebuild(buf);
            return;
        }
        self.recount(start);
    }

    fn recount(&mut self, from: usize) {
        self.first_row.truncate(from + 1);
        if self.first_row.is_empty() {
            self.first_row.push(0);
        }
        let mut row = self.first_row[from.min(self.first_row.len() - 1)];
        self.first_row.truncate(from);
        for b in &self.breaks[from..] {
            self.first_row.push(row);
            row += 1 + b.len();
        }
        self.first_row.push(row);
    }

    fn wrap(&self, text: &str) -> Vec<u32> {
        if self.width == 0 {
            return Vec::new();
        }
        wrap_line(text, self.width, self.tab)
    }

    /// Display rows in total.
    pub fn row_count(&self) -> usize {
        *self.first_row.last().unwrap_or(&1)
    }

    /// Rows that line `line` occupies.
    pub fn line_rows(&self, line: usize) -> Range<usize> {
        let line = line.min(self.breaks.len().saturating_sub(1));
        self.first_row[line]..self.first_row[line + 1]
    }

    /// (line, row within the line) for a display row.
    pub fn row_to_line(&self, row: usize) -> (usize, usize) {
        let lines = self.breaks.len();
        if lines == 0 {
            return (0, 0);
        }
        let i = match self.first_row[..lines].binary_search(&row) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        (i, row - self.first_row[i])
    }

    /// Byte span of row `sub` of line `line`, relative to the line start.
    pub fn row_span(&self, line: usize, sub: usize, line_len: usize) -> Range<usize> {
        let b = self.breaks.get(line).map(|v| v.as_slice()).unwrap_or(&[]);
        let start = if sub == 0 { 0 } else { b[sub - 1] as usize };
        let end = b.get(sub).map(|&x| x as usize).unwrap_or(line_len);
        start..end
    }

    /// Where line-relative byte `col` sits: (row within the line, the
    /// row's start). A break offset belongs to the row it starts.
    pub fn locate(&self, line: usize, col: usize) -> (usize, usize) {
        let b = self.breaks.get(line).map(|v| v.as_slice()).unwrap_or(&[]);
        let sub = b.partition_point(|&x| x as usize <= col);
        (sub, if sub == 0 { 0 } else { b[sub - 1] as usize })
    }

    /// Display row of a byte offset.
    pub fn row_of(&self, buf: &Buffer, offset: usize) -> usize {
        let (line, col) = buf.point(offset);
        let (sub, _) = self.locate(line, col);
        self.first_row.get(line).copied().unwrap_or(0) + sub
    }
}

/// Where a line's rows break at `width` columns: after the last space that
/// fits, or mid-word when a word alone is too long.
pub fn wrap_line(text: &str, width: usize, tab: usize) -> Vec<u32> {
    let mut out = Vec::new();
    if width == 0 {
        return out;
    }
    let mut col = 0;
    let mut row_start = 0usize;
    // Byte offset just after the last space on this row.
    let mut soft: Option<usize> = None;
    for (i, c) in text.char_indices() {
        let w = char_width(c, col, tab);
        if col + w > width && i > row_start {
            let at = match soft {
                Some(s) if s > row_start && s <= i => s,
                _ => i,
            };
            out.push(at as u32);
            row_start = at;
            soft = None;
            // Column of `i` on the new row.
            col = 0;
            for ch in text[at..i].chars() {
                col += char_width(ch, col, tab);
            }
            // The word carried down and this character can still be too
            // wide together: break again, mid-word, before the character.
            if col + char_width(c, col, tab) > width && i > row_start {
                out.push(i as u32);
                row_start = i;
                col = 0;
            }
        }
        col += char_width(c, col, tab);
        if c == ' ' || c == '\t' {
            soft = Some(i + c.len_utf8());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_after_spaces() {
        assert_eq!(wrap_line("aaa bbb ccc", 6, 4), vec![4, 8]);
        assert_eq!(wrap_line("aaa bbb ccc", 8, 4), vec![8]);
        assert_eq!(wrap_line("aaaaaaaaaa", 4, 4), vec![4, 8]);
        assert_eq!(wrap_line("short", 10, 4), Vec::<u32>::new());
    }

    #[test]
    fn a_carried_word_too_wide_for_its_new_row_breaks_again() {
        // "abc" moves down after the space, but "abc漢" is 5 wide.
        assert_eq!(wrap_line(" abc漢", 4, 4), vec![1, 4]);
        // A tab stop wider than the row: "abc" and the tab still don't fit.
        assert_eq!(wrap_line("x abc\t", 5, 8), vec![2, 5]);
    }

    #[test]
    fn rows_and_updates() {
        let mut buf = Buffer::new("aaa bbb ccc\nx\n");
        let mut m = WrapMap::new(&buf, 6, 4);
        assert_eq!(m.row_count(), 5);
        assert_eq!(m.row_to_line(3), (1, 0));
        assert_eq!(m.row_to_line(2), (0, 2));
        assert_eq!(m.row_span(0, 1, 11), 4..8);
        assert_eq!(m.locate(0, 4), (1, 4));
        buf.apply(&[crate::Edit::insert(12, "y\nz")]);
        m.update(&buf, 1..2, 2);
        assert_eq!(m.row_count(), 6);
        m.set_width(&buf, 0, 4);
        assert_eq!(m.row_count(), buf.line_count());
    }

    #[test]
    fn fast_rebuild_matches_line_by_line() {
        let mut text = String::new();
        let samples = [
            "",
            "short",
            "a line exactly twenty",
            "\ttabbed line that is long enough to wrap at twenty columns",
            "ünïcödé wörds that run past the width of twenty",
            "日本語の行はとても長いのでここで折り返すはずです",
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            "words words words words words words words",
        ];
        for i in 0..400 {
            text.push_str(samples[i % samples.len()]);
            text.push('\n');
        }
        text.push_str("no newline at the end, and longer than twenty");
        let buf = Buffer::new(&text);
        for width in [0, 1, 7, 20, 64] {
            let fast = WrapMap::new(&buf, width, 4);
            let slow: Vec<Vec<u32>> = (0..buf.line_count())
                .map(|l| {
                    if width == 0 {
                        Vec::new()
                    } else {
                        wrap_line(&buf.line(l), width, 4)
                    }
                })
                .collect();
            assert_eq!(fast.breaks, slow, "width {width}");
        }
    }
}
