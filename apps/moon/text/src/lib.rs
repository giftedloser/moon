//! Moon's text engine.
//!
//! Everything an editor needs that is not drawing: the text itself (a rope,
//! so a 32 MB file edits as fast as a short one), any number of cursors and
//! selections, edits that keep those selections in place, undo and redo that
//! group typing the way people expect, search and replace, soft-wrap layout
//! by column, and file encodings that round-trip byte for byte.
//!
//! Offsets are UTF-8 byte offsets into the text throughout, always on a
//! `char` boundary. Lines end in `\n` inside the engine; the file's own line
//! ending is remembered and restored on save.
//!
//! Like `orbit-vt`, it has no UI dependency and is checked by a differential
//! test against a plain `String` and by invariant tests.

mod buffer;
mod document;
pub mod encoding;
mod history;
pub mod movement;
pub mod search;
mod selection;
pub mod wrap;

pub use buffer::Buffer;
pub use document::{Case, Change, Document, EditKind, LineEdit};
pub use encoding::{Encoding, LineEnding};
pub use history::History;
pub use search::{Match, Query};
pub use selection::{Selection, Selections};
pub use wrap::WrapMap;

/// One replacement: the bytes in `range` become `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: std::ops::Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn new(range: std::ops::Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }

    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self::new(at..at, text)
    }

    pub fn delete(range: std::ops::Range<usize>) -> Self {
        Self::new(range, String::new())
    }
}

/// Where an offset lands after a set of sorted, non-overlapping edits.
/// An offset inside a replaced range moves to the end of the new text when
/// `after` is true (a cursor that typed), else to its start.
pub fn map_offset(edits: &[Edit], offset: usize, after: bool) -> usize {
    let mut delta: isize = 0;
    for e in edits {
        if offset < e.range.start || (offset == e.range.start && !after && e.range.is_empty()) {
            break;
        }
        if offset <= e.range.end {
            let base = (e.range.start as isize + delta) as usize;
            return if after || offset == e.range.end && !e.range.is_empty() {
                base + e.text.len()
            } else {
                base
            };
        }
        delta += e.text.len() as isize - e.range.len() as isize;
    }
    (offset as isize + delta) as usize
}
