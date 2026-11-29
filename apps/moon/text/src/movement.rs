//! Where a cursor goes: graphemes, words, lines and display columns.
//!
//! Grapheme steps walk the rope's chunks directly, so moving through a
//! 30 MB single-line file costs the same as through a short one.

use crate::Buffer;
use ropey::RopeSlice;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};
use unicode_width::UnicodeWidthChar;

/// The grapheme boundary before `offset` (0 at the start).
pub fn prev_grapheme(buf: &Buffer, offset: usize) -> usize {
    let slice = buf.rope().slice(..);
    if offset == 0 {
        return 0;
    }
    let (mut chunk, mut chunk_start, _, _) = slice.chunk_at_byte(offset);
    let mut gc = GraphemeCursor::new(offset, slice.len_bytes(), true);
    loop {
        match gc.prev_boundary(chunk, chunk_start) {
            Ok(None) => return 0,
            Ok(Some(n)) => return n,
            Err(GraphemeIncomplete::PrevChunk) => {
                let (c, s, _, _) = slice.chunk_at_byte(chunk_start - 1);
                chunk = c;
                chunk_start = s;
            }
            Err(GraphemeIncomplete::PreContext(n)) => {
                let (c, s, _, _) = slice.chunk_at_byte(n - 1);
                gc.provide_context(c, s);
            }
            Err(_) => return buf.clip(offset - 1),
        }
    }
}

/// The grapheme boundary after `offset` (the length at the end).
pub fn next_grapheme(buf: &Buffer, offset: usize) -> usize {
    let slice = buf.rope().slice(..);
    let len = slice.len_bytes();
    if offset >= len {
        return len;
    }
    let (mut chunk, mut chunk_start, _, _) = slice.chunk_at_byte(offset);
    let mut gc = GraphemeCursor::new(offset, len, true);
    loop {
        match gc.next_boundary(chunk, chunk_start) {
            Ok(None) => return len,
            Ok(Some(n)) => return n,
            Err(GraphemeIncomplete::NextChunk) => {
                chunk_start += chunk.len();
                let (c, s, _, _) = slice.chunk_at_byte(chunk_start);
                chunk = c;
                chunk_start = s;
            }
            Err(GraphemeIncomplete::PreContext(n)) => {
                let (c, s, _, _) = slice.chunk_at_byte(n - 1);
                gc.provide_context(c, s);
            }
            Err(_) => return next_char(slice, offset),
        }
    }
}

fn next_char(slice: RopeSlice<'_>, offset: usize) -> usize {
    let ci = slice.byte_to_char(offset);
    slice.char_to_byte((ci + 1).min(slice.len_chars()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Word,
    Punct,
    Space,
    Newline,
}

fn class(c: char) -> Class {
    if c == '\n' {
        Class::Newline
    } else if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Start of the word before `offset`: skips spaces, then one run of word
/// or punctuation characters. A line break is a stop of its own.
pub fn prev_word(buf: &Buffer, offset: usize) -> usize {
    let rope = buf.rope();
    let mut ci = rope.byte_to_char(offset);
    let mut chars = rope.chars_at(ci);
    // Spaces first (not across a line break).
    let mut run: Option<Class> = None;
    while let Some(c) = chars.prev() {
        let k = class(c);
        match run {
            None if k == Class::Space => {}
            None if k == Class::Newline => {
                ci -= 1;
                break;
            }
            None => run = Some(k),
            Some(r) if r == k => {}
            Some(_) => break,
        }
        ci -= 1;
    }
    rope.char_to_byte(ci)
}

/// End of the word after `offset`, mirroring [`prev_word`].
pub fn next_word(buf: &Buffer, offset: usize) -> usize {
    let rope = buf.rope();
    let mut ci = rope.byte_to_char(offset);
    let chars = rope.chars_at(ci);
    let mut run: Option<Class> = None;
    for c in chars {
        let k = class(c);
        match run {
            None if k == Class::Space => {}
            None if k == Class::Newline => {
                ci += 1;
                break;
            }
            None => run = Some(k),
            Some(r) if r == k => {}
            Some(_) => break,
        }
        ci += 1;
    }
    rope.char_to_byte(ci)
}

/// The word (or run of punctuation, or of spaces) around `offset`, for a
/// double-click.
pub fn word_at(buf: &Buffer, offset: usize) -> Range<usize> {
    let rope = buf.rope();
    let ci = rope.byte_to_char(offset.min(buf.len()));
    let after = rope.get_char(ci);
    let before = if ci > 0 { rope.get_char(ci - 1) } else { None };
    // Prefer the word side when the click sits on a boundary.
    let k = match (before.map(class), after.map(class)) {
        (_, Some(Class::Word)) => Class::Word,
        (Some(Class::Word), _) => Class::Word,
        (_, Some(k)) if k != Class::Newline => k,
        (Some(k), _) if k != Class::Newline => k,
        _ => {
            // Nothing to select: an empty range on a char boundary, never
            // past the end.
            let at = rope.char_to_byte(ci);
            return at..at;
        }
    };
    let mut a = ci;
    let mut it = rope.chars_at(ci);
    while let Some(c) = it.prev() {
        if class(c) != k {
            break;
        }
        a -= 1;
    }
    let mut b = ci;
    for c in rope.chars_at(ci) {
        if class(c) != k {
            break;
        }
        b += 1;
    }
    rope.char_to_byte(a)..rope.char_to_byte(b)
}

/// Offset of the first non-blank character on `line`.
pub fn first_non_blank(buf: &Buffer, line: usize) -> usize {
    let start = buf.line_start(line);
    let text = buf.line(line);
    let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
    start + indent
}

/// Smart home: to the first non-blank character, or to column 0 when
/// already there.
pub fn smart_home(buf: &Buffer, offset: usize) -> usize {
    let line = buf.line_of(offset);
    let first = first_non_blank(buf, line);
    if offset == first {
        buf.line_start(line)
    } else {
        first
    }
}

/// Display width of a character at display column `col`.
pub fn char_width(c: char, col: usize, tab: usize) -> usize {
    if c == '\t' {
        tab - col % tab
    } else {
        c.width().unwrap_or(0)
    }
}

/// Display column of `offset` within its line.
pub fn column_of(buf: &Buffer, offset: usize, tab: usize) -> usize {
    let (line, _) = buf.point(offset);
    let start = buf.line_start(line);
    let mut col = 0;
    for c in buf.slice(start..offset).chars() {
        col += char_width(c, col, tab);
    }
    col
}

/// The offset on `line` closest to display column `goal` (never past it
/// mid-character).
pub fn offset_at_column(buf: &Buffer, line: usize, goal: usize, tab: usize) -> usize {
    let start = buf.line_start(line);
    let text = buf.line(line);
    let mut col = 0;
    for (i, c) in text.char_indices() {
        let w = char_width(c, col, tab);
        if col + w > goal {
            // Land on whichever edge of the character is nearer.
            return start
                + if goal - col > w / 2 && w > 1 {
                    i + c.len_utf8()
                } else {
                    i
                };
        }
        col += w;
    }
    start + text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphemes_step_over_clusters() {
        let b = Buffer::new("ae\u{301}🇬🇧x");
        assert_eq!(next_grapheme(&b, 0), 1);
        assert_eq!(next_grapheme(&b, 1), 4);
        assert_eq!(next_grapheme(&b, 4), 12);
        assert_eq!(prev_grapheme(&b, 12), 4);
        assert_eq!(prev_grapheme(&b, 4), 1);
        assert_eq!(prev_grapheme(&b, 0), 0);
    }

    #[test]
    fn words() {
        let b = Buffer::new("foo.bar  baz\nqux");
        assert_eq!(next_word(&b, 0), 3);
        assert_eq!(next_word(&b, 3), 4);
        assert_eq!(next_word(&b, 7), 12);
        assert_eq!(next_word(&b, 12), 13);
        assert_eq!(prev_word(&b, 12), 9);
        assert_eq!(prev_word(&b, 13), 12);
        assert_eq!(word_at(&b, 5), 4..7);
        assert_eq!(word_at(&b, 7), 4..7);
    }

    #[test]
    fn word_at_with_nothing_to_select_stays_in_the_text() {
        assert_eq!(word_at(&Buffer::new("a\n"), 99), 2..2);
        assert_eq!(word_at(&Buffer::new(""), 5), 0..0);
        assert_eq!(word_at(&Buffer::new("\n\n"), 1), 1..1);
    }

    #[test]
    fn columns_with_tabs_and_wide_chars() {
        let b = Buffer::new("\tab漢x");
        assert_eq!(column_of(&b, 1, 4), 4);
        assert_eq!(column_of(&b, 6, 4), 8);
        assert_eq!(offset_at_column(&b, 0, 7, 4), 3);
        assert_eq!(offset_at_column(&b, 0, 99, 4), 7);
        assert_eq!(smart_home(&Buffer::new("  x"), 3), 2);
        assert_eq!(smart_home(&Buffer::new("  x"), 2), 0);
    }
}
