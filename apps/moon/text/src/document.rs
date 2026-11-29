//! A document: text, cursors, history and file format, with every editing
//! command an editor binds to keys. All commands work on every cursor.

pub use crate::history::EditKind;
use crate::{
    encoding::{self, Decoded, Encoding, LineEnding},
    history::{Step, Transaction},
    map_offset, movement as mv,
    search::Query,
    Buffer, Edit, History, Selection, Selections,
};
use std::{ops::Range, rc::Rc};

/// One applied edit in the coordinates of the moment it was applied, with
/// (line, byte column) points: exactly what an incremental parser needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    pub start_point: (usize, usize),
    pub old_end_point: (usize, usize),
    pub new_end_point: (usize, usize),
}

/// Whole lines an edit (or a run of edits) replaced: lines
/// `start..old_end` before became lines `start..new_end` after. Exactly
/// what a per-line cache (soft wrap, long-line checks) needs to catch up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEdit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

impl LineEdit {
    fn of(c: &Change) -> Self {
        Self {
            start: c.start_point.0,
            old_end: c.old_end_point.0 + 1,
            new_end: c.new_end_point.0 + 1,
        }
    }

    /// This edit followed by `next` (given in the coordinates after this
    /// one), as one edit from the lines before both to the lines after.
    pub fn then(self, next: LineEdit) -> LineEdit {
        // Lines from `self.new_end` on are the old lines shifted by the
        // first edit; lines before `self.start` never moved.
        let end = self.new_end.max(next.old_end);
        LineEdit {
            start: self.start.min(next.start),
            old_end: end - self.new_end + self.old_end,
            new_end: end - next.old_end + next.new_end,
        }
    }
}

/// How many text versions of line edits a document remembers. A view that
/// falls further behind rebuilds from scratch.
const LINE_LOG: usize = 256;

#[derive(Clone, Debug)]
pub struct Document {
    buffer: Buffer,
    selections: Selections,
    history: History,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    /// The file mixed line endings; saving writes `line_ending` throughout.
    pub mixed_endings: bool,
    pub tab_size: usize,
    /// Indent with spaces.
    pub soft_tabs: bool,
    /// Continue Markdown lists and quotes on Enter.
    pub markdown: bool,
    version: u64,
    changes: Vec<Change>,
    /// Per text version (newest last): the lines that version's edits
    /// replaced, or None when it changed none. Read by any number of views
    /// at their own pace, unlike `changes`, which the parser drains.
    line_log: std::collections::VecDeque<(u64, Option<LineEdit>)>,
    text_cache: std::cell::RefCell<Option<(u64, Rc<str>)>>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new("")
    }
}

impl Document {
    pub fn new(text: &str) -> Self {
        Self {
            buffer: Buffer::new(text),
            selections: Selections::default(),
            history: History::new(),
            encoding: Encoding::Utf8,
            line_ending: LineEnding::native(),
            mixed_endings: false,
            tab_size: 4,
            soft_tabs: true,
            markdown: false,
            version: 0,
            changes: Vec::new(),
            line_log: Default::default(),
            text_cache: Default::default(),
        }
    }

    /// Open from a file's bytes.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let Decoded {
            text,
            encoding,
            line_ending,
            mixed,
        } = encoding::decode(bytes);
        let mut d = Self::new(&text);
        d.encoding = encoding;
        d.line_ending = line_ending;
        d.mixed_endings = mixed;
        d
    }

    /// The bytes to write, in the file's own encoding and line endings.
    pub fn to_bytes(&self) -> Vec<u8> {
        encoding::encode(&self.text(), self.encoding, self.line_ending)
    }

    /// Whether `to_bytes` keeps every character. False only for a
    /// Windows-1252 file holding a character that encoding has no byte for;
    /// such a file must be saved in another encoding.
    pub fn lossless(&self) -> bool {
        encoding::can_encode(&self.text(), self.encoding)
    }

    // ---- reading ---------------------------------------------------------

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// The whole text. Shared and cached until the next edit, so search,
    /// render and save in the same frame pay for one copy.
    pub fn text(&self) -> Rc<str> {
        let mut cache = self.text_cache.borrow_mut();
        if let Some((v, t)) = cache.as_ref() {
            if *v == self.version {
                return t.clone();
            }
        }
        let t: Rc<str> = self.buffer.to_string().into();
        *cache = Some((self.version, t.clone()));
        t
    }

    /// Bumps on every change to the text.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn selections(&self) -> &Selections {
        &self.selections
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    /// Edits since the last call, for incremental consumers (the parser).
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// The lines changed between text version `since` and now, as one
    /// edit. None when that is unknown (too long ago, or a version this
    /// document never had) or when no line changed: either way the caller
    /// rebuilds whatever it keeps per line, unless `since` is current.
    pub fn line_edit_since(&self, since: u64) -> Option<LineEdit> {
        if since >= self.version {
            return None;
        }
        // Versions since+1 ..= self.version must all be in the log.
        let first = self.line_log.front()?.0;
        if first > since + 1 {
            return None;
        }
        self.line_log
            .iter()
            .filter(|(v, _)| *v > since)
            .filter_map(|(_, e)| *e)
            .reduce(LineEdit::then)
    }

    /// Text of every selection, joined by newlines.
    pub fn selected_text(&self) -> String {
        self.selections
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| self.buffer.slice(s.range()).into_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ---- selections ------------------------------------------------------

    pub fn set_selections(&mut self, s: Selections) {
        let mut s = s;
        // On char boundaries, inside the text, whatever the caller passed.
        let buf = &self.buffer;
        s.map(|sel| Selection {
            anchor: buf.clip(sel.anchor),
            head: buf.clip(sel.head),
            goal: sel.goal,
        });
        if s != self.selections {
            self.history.seal();
        }
        self.selections = s;
    }

    pub fn set_cursor(&mut self, at: usize) {
        let at = self.buffer.clip(at);
        self.set_selections(Selections::single(Selection::cursor(at)));
    }

    pub fn select(&mut self, range: Range<usize>) {
        let a = self.buffer.clip(range.start);
        let b = self.buffer.clip(range.end);
        self.set_selections(Selections::single(Selection::new(a, b)));
    }

    /// Move every head through `f(head) -> new head`, extending or not.
    pub fn move_heads(&mut self, extend: bool, mut f: impl FnMut(&Buffer, Selection) -> usize) {
        let buf = &self.buffer;
        let mut s = self.selections.clone();
        s.map(|sel| sel.moved(f(buf, sel), extend));
        self.set_selections(s);
    }

    pub fn move_left(&mut self, extend: bool) {
        self.move_heads(extend, |b, s| {
            if !extend && !s.is_empty() {
                s.start()
            } else {
                mv::prev_grapheme(b, s.head)
            }
        });
    }

    pub fn move_right(&mut self, extend: bool) {
        self.move_heads(extend, |b, s| {
            if !extend && !s.is_empty() {
                s.end()
            } else {
                mv::next_grapheme(b, s.head)
            }
        });
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.move_heads(extend, |b, s| mv::prev_word(b, s.head));
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.move_heads(extend, |b, s| mv::next_word(b, s.head));
    }

    pub fn move_home(&mut self, extend: bool) {
        self.move_heads(extend, |b, s| mv::smart_home(b, s.head));
    }

    pub fn move_end(&mut self, extend: bool) {
        self.move_heads(extend, |b, s| b.line_end(b.line_of(s.head)));
    }

    pub fn move_to_start(&mut self, extend: bool) {
        self.move_heads(extend, |_, _| 0);
    }

    pub fn move_to_end(&mut self, extend: bool) {
        self.move_heads(extend, |b, _| b.len());
    }

    /// Up or down `delta` logical lines, holding the goal column.
    pub fn move_vertical(&mut self, delta: isize, extend: bool) {
        let tab = self.tab_size;
        let buf = &self.buffer;
        let last = buf.line_count() as isize - 1;
        let mut s = self.selections.clone();
        s.map(|sel| {
            let (line, _) = buf.point(sel.head);
            let goal = sel
                .goal
                .unwrap_or_else(|| mv::column_of(buf, sel.head, tab));
            let target = line as isize + delta;
            let head = if target < 0 {
                0
            } else if target > last {
                buf.len()
            } else {
                mv::offset_at_column(buf, target as usize, goal, tab)
            };
            let mut n = sel.moved(head, extend);
            if (0..=last).contains(&target) {
                n.goal = Some(goal);
            }
            n
        });
        self.set_selections(s);
    }

    pub fn select_all(&mut self) {
        self.set_selections(Selections::single(Selection::new(0, self.len())));
    }

    /// Grow each selection to whole lines (repeat to take the next line).
    pub fn select_line(&mut self) {
        let buf = &self.buffer;
        let mut s = self.selections.clone();
        s.map(|sel| {
            let a = buf.line_start(buf.line_of(sel.start()));
            let end_line = buf.line_of(sel.end());
            let at_line_start = sel.end() == buf.line_start(end_line) && !sel.is_empty();
            let b = if at_line_start {
                buf.line_start(end_line + 1)
            } else {
                buf.line_start(end_line + 1).max(buf.line_end(end_line))
            };
            Selection::new(a, b)
        });
        self.set_selections(s);
    }

    /// Select the word at `offset` (a double-click).
    pub fn select_word_at(&mut self, offset: usize, add: bool) {
        let r = mv::word_at(&self.buffer, offset);
        let sel = Selection::new(r.start, r.end);
        if add {
            let mut s = self.selections.clone();
            s.push(sel);
            self.set_selections(s);
        } else {
            self.set_selections(Selections::single(sel));
        }
    }

    /// Add a cursor (Alt+click).
    pub fn add_cursor(&mut self, at: usize) {
        let mut s = self.selections.clone();
        s.push(Selection::cursor(self.buffer.clip(at)));
        self.set_selections(s);
    }

    /// Add a cursor on the line above or below the primary one.
    pub fn add_cursor_vertical(&mut self, delta: isize) {
        let tab = self.tab_size;
        let buf = &self.buffer;
        let p = self.selections.primary();
        let (line, _) = buf.point(p.head);
        let target = line as isize + delta;
        if target < 0 || target >= buf.line_count() as isize {
            return;
        }
        let goal = p.goal.unwrap_or_else(|| mv::column_of(buf, p.head, tab));
        let at = mv::offset_at_column(buf, target as usize, goal, tab);
        let mut s = self.selections.clone();
        let mut c = Selection::cursor(at);
        c.goal = Some(goal);
        s.push(c);
        self.set_selections(s);
    }

    /// Ctrl+D: select the word under the cursor, then each next occurrence.
    pub fn select_next_occurrence(&mut self) {
        let p = self.selections.primary();
        if p.is_empty() {
            let r = mv::word_at(&self.buffer, p.head);
            if !r.is_empty() {
                let mut s = self.selections.clone();
                s.map(|sel| {
                    if sel == p {
                        Selection::new(r.start, r.end)
                    } else {
                        sel
                    }
                });
                self.set_selections(s);
            }
            return;
        }
        let needle = self.buffer.slice(p.range()).into_owned();
        let text = self.text();
        let after = self.selections.iter().map(|s| s.end()).max().unwrap_or(0);
        let hit = text[after..]
            .find(&needle)
            .map(|i| after + i)
            .or_else(|| text.find(&needle));
        if let Some(at) = hit {
            let sel = Selection::new(at, at + needle.len());
            if !self.selections.iter().any(|s| s.range() == sel.range()) {
                let mut s = self.selections.clone();
                s.push(sel);
                self.set_selections(s);
            }
        }
    }

    /// Select every occurrence of the primary selection (or word).
    pub fn select_all_occurrences(&mut self) {
        let p = self.selections.primary();
        let range = if p.is_empty() {
            mv::word_at(&self.buffer, p.head)
        } else {
            p.range()
        };
        if range.is_empty() {
            return;
        }
        let needle = self.buffer.slice(range.clone()).into_owned();
        let text = self.text();
        let list: Vec<Selection> = text
            .match_indices(&needle)
            .map(|(i, _)| Selection::new(i, i + needle.len()))
            .collect();
        let primary = list
            .iter()
            .position(|s| s.start() == range.start)
            .unwrap_or(0);
        self.set_selections(Selections::from_vec(list, primary));
    }

    pub fn collapse_selections(&mut self) {
        let mut s = self.selections.clone();
        s.collapse_to_primary();
        let p = s.primary();
        self.set_selections(Selections::single(Selection::cursor(p.head)));
    }

    // ---- editing ---------------------------------------------------------

    /// Apply edits as one undoable step. Selections follow the text unless
    /// `after` gives them explicitly.
    pub fn apply(&mut self, mut edits: Vec<Edit>, kind: EditKind, after: Option<Selections>) {
        edits.retain(|e| !(e.range.is_empty() && e.text.is_empty()));
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        // Overlapping deletes merge into one: two cursors backspacing,
        // deleting a word or to the line start can reach over each other.
        // Any other overlap is misuse, and the later edit is dropped.
        let mut clean: Vec<Edit> = Vec::with_capacity(edits.len());
        for mut e in edits {
            e.range.start = self.buffer.clip(e.range.start);
            e.range.end = self.buffer.clip(e.range.end.max(e.range.start));
            if let Some(l) = clean.last_mut() {
                if e.range.start < l.range.end {
                    if e.text.is_empty() && l.text.is_empty() {
                        l.range.end = l.range.end.max(e.range.end);
                    }
                    continue;
                }
            }
            clean.push(e);
        }
        if clean.is_empty() {
            if let Some(a) = after {
                self.set_selections(a);
            }
            return;
        }
        let before = self.selections.clone();
        let inverse = self.inverse_of(&clean);
        self.apply_raw(&clean);
        let after = after.unwrap_or_else(|| {
            let mut s = before.clone();
            s.map(|sel| {
                let start = map_start(&clean, sel.start());
                let end = if sel.is_empty() {
                    start
                } else {
                    map_offset(&clean, sel.end(), true)
                };
                if sel.reversed() {
                    Selection::new(end, start)
                } else {
                    Selection::new(start, end)
                }
            });
            s
        });
        let mut after = after;
        let buf = &self.buffer;
        after.map(|sel| Selection {
            anchor: buf.clip(sel.anchor),
            head: buf.clip(sel.head),
            goal: sel.goal,
        });
        self.selections = after.clone();
        self.history.record(
            Step {
                forward: clean,
                inverse,
            },
            kind,
            &before,
            &after,
        );
    }

    fn inverse_of(&self, edits: &[Edit]) -> Vec<Edit> {
        let mut delta: isize = 0;
        edits
            .iter()
            .map(|e| {
                let start = (e.range.start as isize + delta) as usize;
                delta += e.text.len() as isize - e.range.len() as isize;
                Edit::new(
                    start..start + e.text.len(),
                    self.buffer.slice(e.range.clone()).into_owned(),
                )
            })
            .collect()
    }

    /// Change the text, back to front, recording each change for parsers.
    fn apply_raw(&mut self, edits: &[Edit]) {
        let mut lines: Option<LineEdit> = None;
        for e in edits.iter().rev() {
            let start_point = self.buffer.point(e.range.start);
            let old_end_point = self.buffer.point(e.range.end);
            self.buffer.apply(std::slice::from_ref(e));
            let new_end = e.range.start + e.text.len();
            let change = Change {
                start: e.range.start,
                old_end: e.range.end,
                new_end,
                start_point,
                old_end_point,
                new_end_point: self.buffer.point(new_end),
            };
            let l = LineEdit::of(&change);
            lines = Some(match lines {
                Some(acc) => acc.then(l),
                None => l,
            });
            self.changes.push(change);
        }
        self.version += 1;
        if self.line_log.len() >= LINE_LOG {
            self.line_log.pop_front();
        }
        self.line_log.push_back((self.version, lines));
    }

    /// Type `text` at every cursor, replacing selections.
    pub fn insert(&mut self, text: &str) {
        let edits = self
            .selections
            .iter()
            .map(|s| Edit::new(s.range(), text))
            .collect();
        let kind = if text.contains('\n') || text.chars().count() > 1 {
            EditKind::Other
        } else {
            EditKind::Insert
        };
        self.apply(edits, kind, None);
    }

    /// Paste: one line per cursor when the counts match, else everywhere.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
        if self.selections.len() > 1 && lines.len() == self.selections.len() {
            let edits = self
                .selections
                .iter()
                .zip(lines)
                .map(|(s, l)| Edit::new(s.range(), l))
                .collect();
            self.apply(edits, EditKind::Other, None);
        } else {
            let edits = self
                .selections
                .iter()
                .map(|s| Edit::new(s.range(), text.as_str()))
                .collect();
            self.apply(edits, EditKind::Other, None);
        }
    }

    /// Replace the whole text (revert, reload from disk) as one undoable step.
    pub fn replace_all_text(&mut self, text: &str) {
        let head = self.selections.primary().head.min(text.len());
        let mut at = head;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        self.apply(
            vec![Edit::new(0..self.len(), text)],
            EditKind::Other,
            Some(Selections::single(Selection::cursor(at))),
        );
    }

    /// Delete selections, or the grapheme before each cursor. In leading
    /// whitespace with soft tabs, back to the previous tab stop.
    pub fn backspace(&mut self) {
        let tab = self.tab_size;
        let soft = self.soft_tabs;
        let buf = &self.buffer;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                if !s.is_empty() {
                    return Edit::delete(s.range());
                }
                let (line, col) = buf.point(s.head);
                let text = buf.line(line);
                let before = &text[..col];
                if soft && col > 0 && before.bytes().all(|b| b == b' ') {
                    let width = (col - 1) % tab + 1;
                    return Edit::delete(s.head - width..s.head);
                }
                Edit::delete(mv::prev_grapheme(buf, s.head)..s.head)
            })
            .collect();
        self.apply(edits, EditKind::Delete, None);
    }

    pub fn delete_forward(&mut self) {
        let buf = &self.buffer;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                if s.is_empty() {
                    Edit::delete(s.head..mv::next_grapheme(buf, s.head))
                } else {
                    Edit::delete(s.range())
                }
            })
            .collect();
        self.apply(edits, EditKind::Delete, None);
    }

    pub fn delete_word_left(&mut self) {
        let buf = &self.buffer;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                if s.is_empty() {
                    Edit::delete(mv::prev_word(buf, s.head)..s.head)
                } else {
                    Edit::delete(s.range())
                }
            })
            .collect();
        self.apply(edits, EditKind::Other, None);
    }

    pub fn delete_word_right(&mut self) {
        let buf = &self.buffer;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                if s.is_empty() {
                    Edit::delete(s.head..mv::next_word(buf, s.head))
                } else {
                    Edit::delete(s.range())
                }
            })
            .collect();
        self.apply(edits, EditKind::Other, None);
    }

    /// Delete from each cursor back to the start of its line.
    pub fn delete_to_line_start(&mut self) {
        let buf = &self.buffer;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                if s.is_empty() {
                    Edit::delete(buf.line_start(buf.line_of(s.head))..s.head)
                } else {
                    Edit::delete(s.range())
                }
            })
            .collect();
        self.apply(edits, EditKind::Other, None);
    }

    /// Lines covered by the selections, merged, as line ranges.
    fn selected_lines(&self) -> Vec<Range<usize>> {
        let buf = &self.buffer;
        let mut out: Vec<Range<usize>> = Vec::new();
        for s in self.selections.iter() {
            let a = buf.line_of(s.start());
            let mut b = buf.line_of(s.end());
            // A selection ending at a line start doesn't take that line.
            if b > a && s.end() == buf.line_start(b) {
                b -= 1;
            }
            match out.last_mut() {
                Some(last) if a <= last.end => last.end = last.end.max(b + 1),
                _ => out.push(a..b + 1),
            }
        }
        out
    }

    /// Delete whole lines under the cursors.
    pub fn delete_lines(&mut self) {
        let buf = &self.buffer;
        let edits = self
            .selected_lines()
            .into_iter()
            .map(|r| {
                let a = buf.line_start(r.start);
                let b = buf.line_start(r.end);
                // The last line has no newline after it: take the one before.
                if b == buf.len() && a > 0 && r.end >= buf.line_count() {
                    Edit::delete(a - 1..b)
                } else {
                    Edit::delete(a..b)
                }
            })
            .collect();
        self.apply(edits, EditKind::Other, None);
    }

    /// Enter: newline plus the current line's indent, continuing Markdown
    /// lists and quotes; an empty list item ends the list instead.
    pub fn newline(&mut self) {
        let buf = &self.buffer;
        let markdown = self.markdown;
        let unit = self.indent_unit();
        let mut after: Vec<Selection> = Vec::new();
        let mut edits: Vec<Edit> = Vec::new();
        let mut delta: isize = 0;
        for s in self.selections.iter() {
            let line = buf.line_of(s.start());
            let start = buf.line_start(line);
            let text = buf.line(line);
            let col = s.start() - start;
            let before = &text[..col];
            let indent: String = before
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let mut insert = format!("\n{indent}");
            let mut range = s.range();
            if markdown {
                if let Some(m) = list_marker(&text) {
                    if text.trim_end().len() == m.len.min(text.trim_end().len())
                        && col >= text.trim_end().len()
                    {
                        // Empty item: remove the marker, leave the line blank.
                        // Another cursor on the line may have cleared it
                        // already; start where that edit ends.
                        let from = edits.last().map_or(start, |e| e.range.end.max(start));
                        range = from..s.end().max(start + text.len());
                        insert = String::new();
                    } else if col >= m.len {
                        insert = format!("\n{}", m.next);
                    }
                }
            } else {
                let prev = before.trim_end().chars().last();
                if matches!(prev, Some('{' | '[' | '(')) {
                    let next = text[col..].trim_start().chars().next();
                    let closes = matches!(
                        (prev, next),
                        (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')'))
                    );
                    if closes {
                        let inner = format!("\n{indent}{unit}");
                        let new_head = (range.start as isize + delta) as usize + inner.len();
                        edits.push(Edit::new(range.clone(), format!("{inner}\n{indent}")));
                        delta += (inner.len() + 1 + indent.len()) as isize - range.len() as isize;
                        after.push(Selection::cursor(new_head));
                        continue;
                    }
                    insert = format!("\n{indent}{unit}");
                }
            }
            let new_head = (range.start as isize + delta) as usize + insert.len();
            delta += insert.len() as isize - range.len() as isize;
            edits.push(Edit::new(range, insert));
            after.push(Selection::cursor(new_head));
        }
        let primary = self.selections.primary_index();
        self.apply(
            edits,
            EditKind::Other,
            Some(Selections::from_vec(after, primary)),
        );
    }

    fn indent_unit(&self) -> String {
        if self.soft_tabs {
            " ".repeat(self.tab_size)
        } else {
            "\t".into()
        }
    }

    /// Tab: indent selected lines, or insert to the next tab stop.
    pub fn indent(&mut self) {
        let multi_line = self
            .selections
            .iter()
            .any(|s| self.buffer.line_of(s.start()) != self.buffer.line_of(s.end()));
        if multi_line {
            let unit = self.indent_unit();
            let edits = self
                .selected_lines()
                .into_iter()
                .flat_map(|r| r.into_iter())
                .filter(|&l| self.buffer.line_len(l) > 0)
                .map(|l| Edit::insert(self.buffer.line_start(l), unit.as_str()))
                .collect();
            self.apply_keeping_lines(edits);
            return;
        }
        let tab = self.tab_size;
        let soft = self.soft_tabs;
        let buf = &self.buffer;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                let text = if soft {
                    let col = mv::column_of(buf, s.start(), tab);
                    " ".repeat(tab - col % tab)
                } else {
                    "\t".into()
                };
                Edit::new(s.range(), text)
            })
            .collect();
        self.apply(edits, EditKind::Other, None);
    }

    /// Shift+Tab: remove one level of indent from selected lines.
    pub fn outdent(&mut self) {
        let tab = self.tab_size;
        let edits = self
            .selected_lines()
            .into_iter()
            .flat_map(|r| r.into_iter())
            .filter_map(|l| {
                let text = self.buffer.line(l);
                let n = if text.starts_with('\t') {
                    1
                } else {
                    text.bytes().take(tab).take_while(|&b| b == b' ').count()
                };
                (n > 0).then(|| {
                    let s = self.buffer.line_start(l);
                    Edit::delete(s..s + n)
                })
            })
            .collect();
        self.apply_keeping_lines(edits);
    }

    /// Apply line-prefix edits, keeping each selection on its lines (and a
    /// cursor at a line start where it was).
    fn apply_keeping_lines(&mut self, edits: Vec<Edit>) {
        let mut edits = edits;
        edits.sort_by_key(|e| e.range.start);
        let mut after = self.selections.clone();
        after.map(|sel| {
            let m = |o: usize| map_offset(&edits, o, false);
            let (a, h) = if sel.is_empty() {
                (
                    map_offset(&edits, sel.anchor, true),
                    map_offset(&edits, sel.head, true),
                )
            } else if sel.reversed() {
                (map_offset(&edits, sel.anchor, true), m(sel.head))
            } else {
                (m(sel.anchor), map_offset(&edits, sel.head, true))
            };
            Selection::new(a, h)
        });
        self.apply(edits, EditKind::Other, Some(after));
    }

    /// Alt+Up / Alt+Down: move selected lines.
    pub fn move_lines(&mut self, up: bool) {
        let blocks = self.selected_lines();
        let buf = &self.buffer;
        let last = buf.line_count();
        if (up && blocks.first().is_some_and(|b| b.start == 0))
            || (!up && blocks.last().is_some_and(|b| b.end >= last))
        {
            return;
        }
        let mut edits = Vec::new();
        let mut shift: Vec<(Range<usize>, isize)> = Vec::new();
        for b in &blocks {
            let block_text = (b.start..b.end)
                .map(|l| buf.line(l).into_owned())
                .collect::<Vec<_>>()
                .join("\n");
            if up {
                let other = buf.line(b.start - 1).into_owned();
                let a = buf.line_start(b.start - 1);
                let e = buf.line_end(b.end - 1);
                edits.push(Edit::new(a..e, format!("{block_text}\n{other}")));
                shift.push((buf.line_start(b.start)..e, -(other.len() as isize + 1)));
            } else {
                let other = buf.line(b.end).into_owned();
                let a = buf.line_start(b.start);
                let e = buf.line_end(b.end);
                edits.push(Edit::new(a..e, format!("{other}\n{block_text}")));
                shift.push((a..buf.line_end(b.end - 1), other.len() as isize + 1));
            }
        }
        let mut after = self.selections.clone();
        after.map(|sel| {
            let d = shift
                .iter()
                .find(|(r, _)| r.contains(&sel.start()) || r.end == sel.start())
                .map(|(_, d)| *d)
                .unwrap_or(0);
            Selection::new(
                (sel.anchor as isize + d) as usize,
                (sel.head as isize + d) as usize,
            )
        });
        self.apply(edits, EditKind::Other, Some(after));
    }

    /// Shift+Alt+Down: duplicate selected lines below.
    pub fn duplicate_lines(&mut self) {
        let buf = &self.buffer;
        let edits = self
            .selected_lines()
            .into_iter()
            .map(|b| {
                let text = (b.start..b.end)
                    .map(|l| buf.line(l).into_owned())
                    .collect::<Vec<_>>()
                    .join("\n");
                let e = buf.line_end(b.end - 1);
                Edit::insert(e, format!("\n{text}"))
            })
            .collect::<Vec<_>>();
        let mut after = self.selections.clone();
        let moved = edits.clone();
        after.map(|sel| {
            // Follow the copy: shift by every copy inserted before the
            // selection, plus its own block's (the first at or after its
            // start; a selection ending at a line start ends past it).
            let ins: isize = moved
                .iter()
                .filter(|e| e.range.start < sel.start())
                .map(|e| e.text.len() as isize)
                .sum();
            let own = moved
                .iter()
                .find(|e| e.range.start >= sel.start())
                .map(|e| e.text.len() as isize)
                .unwrap_or(0);
            Selection::new(
                (sel.anchor as isize + ins + own) as usize,
                (sel.head as isize + ins + own) as usize,
            )
        });
        self.apply(edits, EditKind::Other, Some(after));
    }

    // ---- line tools ------------------------------------------------------

    /// The line blocks a line tool works on: the selected lines, or the
    /// whole document when nothing is selected and there's one cursor.
    fn tool_blocks(&self) -> Vec<Range<usize>> {
        let one_cursor = self.selections.len() == 1 && self.selections.primary().is_empty();
        if one_cursor {
            std::iter::once(0..self.buffer.line_count()).collect()
        } else {
            self.selected_lines()
        }
    }

    /// Replace each block of lines with what `f` makes of them, selecting
    /// the result. One undo step.
    fn transform_lines(&mut self, f: impl Fn(Vec<String>) -> Vec<String>) -> bool {
        let buf = &self.buffer;
        let mut edits = Vec::new();
        let mut spans = Vec::new();
        let mut shift: isize = 0;
        for b in self.tool_blocks() {
            if b.is_empty() {
                continue;
            }
            let a = buf.line_start(b.start);
            let e = buf.line_end(b.end - 1);
            let lines: Vec<String> = (b.start..b.end).map(|l| buf.line(l).into_owned()).collect();
            let text = f(lines).join("\n");
            if text == buf.slice(a..e) {
                continue;
            }
            let start = (a as isize + shift) as usize;
            spans.push(Selection::new(start, start + text.len()));
            shift += text.len() as isize - (e - a) as isize;
            edits.push(Edit::new(a..e, text));
        }
        if edits.is_empty() {
            return false;
        }
        let primary = spans.len() - 1;
        self.apply(
            edits,
            EditKind::Other,
            Some(Selections::from_vec(spans, primary)),
        );
        true
    }

    /// Sort lines (the selected ones, or all), ignoring case, numbers in
    /// order (2 before 10).
    pub fn sort_lines(&mut self, descending: bool) -> bool {
        self.transform_lines(|mut v| {
            v.sort_by(|a, b| natural_cmp(a, b));
            if descending {
                v.reverse();
            }
            v
        })
    }

    /// Drop repeated lines, keeping each line's first appearance.
    pub fn unique_lines(&mut self) -> bool {
        self.transform_lines(|v| {
            let mut seen = std::collections::HashSet::new();
            v.into_iter().filter(|l| seen.insert(l.clone())).collect()
        })
    }

    /// Reverse the order of lines.
    pub fn reverse_lines(&mut self) -> bool {
        self.transform_lines(|mut v| {
            v.reverse();
            v
        })
    }

    /// Join each selection's lines (or the cursor's line with the next)
    /// into one, with single spaces.
    pub fn join_lines(&mut self) -> bool {
        let buf = &self.buffer;
        let last = buf.line_count();
        let mut edits = Vec::new();
        for b in self.selected_lines() {
            let end = if b.len() < 2 {
                (b.start + 2).min(last)
            } else {
                b.end
            };
            if end - b.start < 2 {
                continue;
            }
            let a = buf.line_start(b.start);
            let e = buf.line_end(end - 1);
            let mut joined = buf.line(b.start).trim_end().to_string();
            for l in b.start + 1..end {
                let next = buf.line(l);
                let next = next.trim();
                if next.is_empty() {
                    continue;
                }
                if !joined.is_empty() {
                    joined.push(' ');
                }
                joined.push_str(next);
            }
            edits.push(Edit::new(a..e, joined));
        }
        if edits.is_empty() {
            return false;
        }
        self.apply(edits, EditKind::Other, None);
        true
    }

    /// Remove spaces and tabs at the ends of lines (everywhere). Returns
    /// how many lines changed.
    pub fn trim_trailing_whitespace(&mut self) -> usize {
        let buf = &self.buffer;
        let mut edits = Vec::new();
        for l in 0..buf.line_count() {
            let line = buf.line(l);
            let kept = line.trim_end_matches([' ', '\t']).len();
            if kept < line.len() {
                let a = buf.line_start(l);
                edits.push(Edit::new(a + kept..a + line.len(), ""));
            }
        }
        let n = edits.len();
        if n > 0 {
            self.apply(edits, EditKind::Other, None);
        }
        n
    }

    /// Change the case of each selection, or of the word at each cursor.
    pub fn change_case(&mut self, case: Case) -> bool {
        let buf = &self.buffer;
        let mut edits = Vec::new();
        let mut spans = Vec::new();
        let mut shift: isize = 0;
        for s in self.selections.iter() {
            let r = if s.is_empty() {
                word_range(buf, s.head)
            } else {
                s.range()
            };
            if r.is_empty() {
                spans.push(Selection::new(
                    (s.anchor as isize + shift) as usize,
                    (s.head as isize + shift) as usize,
                ));
                continue;
            }
            let text = buf.slice(r.clone()).into_owned();
            let out = match case {
                Case::Upper => text.to_uppercase(),
                Case::Lower => text.to_lowercase(),
                Case::Title => title_case(&text),
            };
            let start = (r.start as isize + shift) as usize;
            spans.push(Selection::new(start, start + out.len()));
            shift += out.len() as isize - r.len() as isize;
            if out != text {
                edits.push(Edit::new(r, out));
            }
        }
        if edits.is_empty() {
            return false;
        }
        let primary = spans.len().saturating_sub(1);
        self.apply(
            edits,
            EditKind::Other,
            Some(Selections::from_vec(spans, primary)),
        );
        true
    }
    /// Wrap or unwrap selected lines in `<!-- -->` (Markdown and HTML).
    pub fn toggle_comment(&mut self) {
        let buf = &self.buffer;
        let mut edits = Vec::new();
        for b in self.selected_lines() {
            let a = mv::first_non_blank(buf, b.start);
            let e = buf.line_end(b.end - 1);
            let inner = buf.slice(a..e).into_owned();
            let t = inner.trim();
            if t.starts_with("<!--") && t.ends_with("-->") && t.len() >= 7 {
                let body = t["<!--".len()..t.len() - "-->".len()].trim();
                edits.push(Edit::new(a..e, body));
            } else if !t.is_empty() {
                edits.push(Edit::new(a..e, format!("<!-- {inner} -->")));
            }
        }
        self.apply(edits, EditKind::Other, None);
    }

    /// Wrap each selection in `left`/`right` (bold, italic, code). With no
    /// selection, inserts both and puts the cursor between.
    pub fn surround(&mut self, left: &str, right: &str) {
        let mut after = Vec::new();
        let mut edits = Vec::new();
        let mut delta: isize = 0;
        for s in self.selections.iter() {
            let inner = self.buffer.slice(s.range()).into_owned();
            let unwrap = inner.len() >= left.len() + right.len()
                && inner.starts_with(left)
                && inner.ends_with(right);
            let text = if unwrap {
                inner[left.len()..inner.len() - right.len()].to_string()
            } else {
                format!("{left}{inner}{right}")
            };
            let start = (s.start() as isize + delta) as usize;
            let sel = if s.is_empty() {
                Selection::cursor(start + left.len())
            } else if unwrap {
                Selection::new(start, start + text.len())
            } else {
                Selection::new(start + left.len(), start + left.len() + inner.len())
            };
            delta += text.len() as isize - s.range().len() as isize;
            edits.push(Edit::new(s.range(), text));
            after.push(sel);
        }
        let p = self.selections.primary_index();
        self.apply(edits, EditKind::Other, Some(Selections::from_vec(after, p)));
    }

    /// Flip a Markdown task box (`[ ]` / `[x]`) on `line`.
    pub fn toggle_task(&mut self, line: usize) -> bool {
        let text = self.buffer.line(line).into_owned();
        let Some(m) = list_marker(&text) else {
            return false;
        };
        let Some(at) = m.task else { return false };
        let start = self.buffer.line_start(line) + at;
        let checked = matches!(text.as_bytes().get(at + 1), Some(b'x' | b'X'));
        let keep = self.selections.clone();
        self.apply(
            vec![Edit::new(
                start + 1..start + 2,
                if checked { " " } else { "x" },
            )],
            EditKind::Other,
            Some(keep),
        );
        true
    }

    /// Replace every match of `query`.
    pub fn replace_all(&mut self, query: &Query, with: &str) -> Result<usize, String> {
        let text = self.text();
        let edits = query.replace_all(&text, with)?;
        let n = edits.len();
        if n > 0 {
            let head = self.selections.primary().head;
            self.apply(edits.clone(), EditKind::Other, None);
            self.set_cursor(map_offset(&edits, head, false));
        }
        Ok(n)
    }

    /// Replace the match exactly under the primary selection, if it is one.
    pub fn replace_selected(&mut self, query: &Query, with: &str) -> Result<bool, String> {
        let p = self.selections.primary();
        if p.is_empty() {
            return Ok(false);
        }
        let re = query.compile()?;
        let text = self.text();
        let Some(m) = re.find_at(&text, p.start()) else {
            return Ok(false);
        };
        if m.range() != p.range() {
            return Ok(false);
        }
        let hit = crate::search::Match { range: m.range() };
        let rep = query.replacement(&re, &text, &hit, with);
        let end = p.start() + rep.len();
        self.apply(
            vec![Edit::new(p.range(), rep)],
            EditKind::Other,
            Some(Selections::single(Selection::cursor(end))),
        );
        Ok(true)
    }

    // ---- history ---------------------------------------------------------

    pub fn undo(&mut self) -> bool {
        let Some(t) = self.history.pop_undo() else {
            return false;
        };
        for step in t.steps.iter().rev() {
            self.apply_raw(&step.inverse);
        }
        self.selections = t.before.clone();
        self.selections.clamp(self.len());
        self.history.push_redo(t);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(t) = self.history.pop_redo() else {
            return false;
        };
        for step in &t.steps {
            self.apply_raw(&step.forward);
        }
        self.selections = t.after.clone();
        self.selections.clamp(self.len());
        let t: Transaction = t;
        self.history.push_undo(t);
        true
    }

    // ---- counts ----------------------------------------------------------

    /// (words, characters) in the whole text.
    pub fn counts(&self) -> (usize, usize) {
        let text = self.text();
        (text.split_whitespace().count(), text.chars().count())
    }
}

/// Where a selection's start goes when the text under it changes: like
/// `map_offset(.., true)`, except that an offset shared by the end of one
/// edit and the start of the next belongs to the next. Two touching
/// selections each become a cursor after their own replacement rather than
/// the second stretching back over the first one's.
fn map_start(edits: &[Edit], offset: usize) -> usize {
    let mut delta: isize = 0;
    for e in edits {
        if e.range.start > offset {
            break;
        }
        if e.range.start == offset && !e.range.is_empty() {
            return (offset as isize + delta) as usize + e.text.len();
        }
        delta += e.text.len() as isize - e.range.len() as isize;
    }
    map_offset(edits, offset, true)
}

/// A Markdown list or quote marker at the start of a line.
struct Marker {
    /// Bytes the marker (with indent and following space) takes.
    len: usize,
    /// What the next line starts with.
    next: String,
    /// Byte offset of a task box's `[`.
    task: Option<usize>,
}

fn list_marker(line: &str) -> Option<Marker> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];
    let (marker, next_marker) = if let Some(r) = rest.strip_prefix("> ") {
        let _ = r;
        ("> ".to_string(), "> ".to_string())
    } else if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
        (rest[..2].to_string(), rest[..2].to_string())
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let after = &rest[digits..];
        let sep = after.chars().next()?;
        if !(sep == '.' || sep == ')') || !after[1..].starts_with(' ') {
            return None;
        }
        let n: u64 = rest[..digits].parse().ok()?;
        (
            format!("{}{sep} ", &rest[..digits]),
            format!("{}{sep} ", n + 1),
        )
    };
    let mut len = indent_len + marker.len();
    let mut next = format!("{indent}{next_marker}");
    let mut task = None;
    let tail = &line[len..];
    if tail.starts_with("[ ] ")
        || tail.starts_with("[x] ")
        || tail.starts_with("[X] ")
        || tail == "[ ]"
        || tail == "[x]"
        || tail == "[X]"
    {
        task = Some(len);
        len += tail.len().min(4);
        next.push_str("[ ] ");
    }
    Some(Marker { len, next, task })
}

/// Letter case for [`Document::change_case`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Upper,
    Lower,
    Title,
}

/// Compare lines the way people sort them: ignoring case, with runs of
/// digits compared as numbers.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// The word around `at` (letters, digits, `_`), or an empty range.
fn word_range(buf: &Buffer, at: usize) -> Range<usize> {
    let line = buf.line_of(at);
    let ls = buf.line_start(line);
    let text = buf.line(line);
    let i = (at - ls).min(text.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut a = i;
    while let Some(c) = text[..a].chars().next_back().filter(|c| is_word(*c)) {
        a -= c.len_utf8();
    }
    let mut b = i;
    while let Some(c) = text[b..].chars().next().filter(|c| is_word(*c)) {
        b += c.len_utf8();
    }
    ls + a..ls + b
}

/// First letter of each word upper case, the rest lower.
fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = true;
    for c in s.chars() {
        if c.is_alphanumeric() || c == '\'' {
            if start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            start = false;
        } else {
            out.push(c);
            start = true;
        }
    }
    out
}

#[cfg(test)]
mod line_tools {
    use super::*;

    fn doc(t: &str) -> Document {
        Document::new(t)
    }

    #[test]
    fn sorts_the_whole_document_naturally_with_one_cursor() {
        let mut d = doc("b10\nB2\na\nb1");
        assert!(d.sort_lines(false));
        assert_eq!(&*d.text(), "a\nb1\nB2\nb10");
        assert!(d.sort_lines(true));
        assert_eq!(&*d.text(), "b10\nB2\nb1\na");
        assert!(d.undo());
        assert_eq!(&*d.text(), "a\nb1\nB2\nb10");
    }

    #[test]
    fn sorts_only_selected_lines() {
        let mut d = doc("z\nc\nb\na");
        d.select(2..7); // "c\nb\na" from line 1
        assert!(d.sort_lines(false));
        assert_eq!(&*d.text(), "z\na\nb\nc");
    }

    #[test]
    fn unique_reverse_join_trim() {
        let mut d = doc("a\nb\na\nc\nb");
        assert!(d.unique_lines());
        assert_eq!(&*d.text(), "a\nb\nc");
        assert!(d.reverse_lines());
        assert_eq!(&*d.text(), "c\nb\na");
        let mut d = doc("one  \n   two\nthree");
        d.set_cursor(0);
        assert!(d.join_lines());
        assert_eq!(&*d.text(), "one two\nthree");
        let mut d = doc("x  \ny\t\nz");
        assert_eq!(d.trim_trailing_whitespace(), 2);
        assert_eq!(&*d.text(), "x\ny\nz");
    }

    #[test]
    fn changes_case_of_selection_or_word() {
        let mut d = doc("hello world");
        d.set_cursor(2);
        assert!(d.change_case(Case::Upper));
        assert_eq!(&*d.text(), "HELLO world");
        d.select(0..11);
        assert!(d.change_case(Case::Title));
        assert_eq!(&*d.text(), "Hello World");
        assert!(d.change_case(Case::Lower));
        assert_eq!(&*d.text(), "hello world");
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str, at: usize) -> Document {
        let mut d = Document::new(text);
        d.set_cursor(at);
        d
    }

    #[test]
    fn typing_coalesces_and_undoes_as_one() {
        let mut d = doc("", 0);
        for c in "hello".chars() {
            d.insert(&c.to_string());
        }
        d.insert(" ");
        assert_eq!(&*d.text(), "hello ");
        assert!(d.undo());
        assert_eq!(&*d.text(), "");
        assert!(d.redo());
        assert_eq!(&*d.text(), "hello ");
        assert_eq!(d.selections().primary().head, 6);
    }

    #[test]
    fn dirty_tracks_save_point() {
        let mut d = doc("a", 1);
        assert!(!d.is_dirty());
        d.insert("b");
        assert!(d.is_dirty());
        d.history_mut().mark_saved();
        assert!(!d.is_dirty());
        d.insert("c");
        assert!(d.is_dirty());
        d.undo();
        assert!(!d.is_dirty());
    }

    #[test]
    fn multi_cursor_insert_and_backspace() {
        let mut d = doc("ab\ncd\n", 1);
        d.add_cursor(4);
        d.insert("X");
        assert_eq!(&*d.text(), "aXb\ncXd\n");
        d.backspace();
        assert_eq!(&*d.text(), "ab\ncd\n");
    }

    #[test]
    fn markdown_lists_continue_and_end() {
        let mut d = doc("- item", 6);
        d.markdown = true;
        d.newline();
        assert_eq!(&*d.text(), "- item\n- ");
        d.newline();
        assert_eq!(&*d.text(), "- item\n");
        let mut d = doc("9. x", 4);
        d.markdown = true;
        d.newline();
        assert_eq!(&*d.text(), "9. x\n10. ");
        let mut d = doc("- [x] done", 10);
        d.markdown = true;
        d.newline();
        assert_eq!(&*d.text(), "- [x] done\n- [ ] ");
    }

    #[test]
    fn indent_outdent_and_brackets() {
        let mut d = doc("a\nb", 0);
        d.select(0..3);
        d.indent();
        assert_eq!(&*d.text(), "    a\n    b");
        d.outdent();
        assert_eq!(&*d.text(), "a\nb");
        let mut d = doc("f{}", 2);
        d.newline();
        assert_eq!(&*d.text(), "f{\n    \n}");
        assert_eq!(d.selections().primary().head, 7);
    }

    #[test]
    fn a_windows_1252_file_knows_when_it_cant_hold_its_text() {
        let mut d = Document::from_bytes(b"caf\xe9 \x80\n");
        assert_eq!(d.encoding, Encoding::Windows1252);
        assert!(d.lossless());
        assert_eq!(d.to_bytes(), b"caf\xe9 \x80\n");
        d.set_cursor(d.len());
        d.insert("\u{201c}ok\u{201d}");
        assert!(d.lossless(), "curly quotes are in Windows-1252");
        d.insert(" 日本");
        assert!(!d.lossless());
        d.encoding = Encoding::Utf8;
        assert!(d.lossless());
        assert!(String::from_utf8(d.to_bytes()).unwrap().ends_with("日本"));
    }

    #[test]
    fn line_edits_compose() {
        let mut d = Document::new("a\nb\nc\nd");
        let v = d.version();
        // Split line 1 into two, then join lines 2 and 3 (of the new text).
        d.set_cursor(3);
        d.insert("\n");
        let e = d.line_edit_since(v).unwrap();
        assert_eq!((e.start, e.old_end, e.new_end), (1, 2, 3));
        let at = d.buffer().line_end(3);
        d.select(at..at + 1);
        d.insert("");
        let e = d.line_edit_since(v).unwrap();
        assert_eq!(&*d.text(), "a\nb\n\ncd");
        // Old lines 1..4 (b, c, d) became new lines 1..4 (b, "", cd).
        assert_eq!((e.start, e.old_end, e.new_end), (1, 4, 4));
    }

    #[test]
    fn move_and_duplicate_lines() {
        let mut d = doc("one\ntwo\nthree", 5);
        d.move_lines(true);
        assert_eq!(&*d.text(), "two\none\nthree");
        assert_eq!(d.selections().primary().head, 1);
        d.move_lines(false);
        assert_eq!(&*d.text(), "one\ntwo\nthree");
        d.duplicate_lines();
        assert_eq!(&*d.text(), "one\ntwo\ntwo\nthree");
    }

    #[test]
    fn tasks_comments_and_surround() {
        let mut d = doc("- [ ] a", 0);
        assert!(d.toggle_task(0));
        assert_eq!(&*d.text(), "- [x] a");
        let mut d = doc("text", 0);
        d.toggle_comment();
        assert_eq!(&*d.text(), "<!-- text -->");
        d.toggle_comment();
        assert_eq!(&*d.text(), "text");
        d.select(0..4);
        d.surround("**", "**");
        assert_eq!(&*d.text(), "**text**");
    }

    #[test]
    fn crlf_round_trips_through_edits() {
        let mut d = Document::from_bytes(b"a\r\nb\r\n");
        assert_eq!(&*d.text(), "a\nb\n");
        d.set_cursor(1);
        d.insert("!");
        assert_eq!(d.to_bytes(), b"a!\r\nb\r\n");
    }

    fn cursors(d: &Document) -> Vec<(usize, usize)> {
        d.selections().iter().map(|s| (s.anchor, s.head)).collect()
    }

    #[test]
    fn set_selections_keeps_offsets_on_char_boundaries() {
        let mut d = doc("é漢", 0);
        d.set_selections(Selections::single(Selection::new(1, 99)));
        assert_eq!(cursors(&d), [(0, 5)]);
        d.select_word_at(99, false);
        assert_eq!(cursors(&d), [(0, 5)]);
    }

    #[test]
    fn overlapping_deletes_from_several_cursors_merge() {
        let mut d = doc("abcdefg", 3);
        d.add_cursor(6);
        d.delete_word_left();
        assert_eq!(&*d.text(), "g");
        assert_eq!(cursors(&d), [(0, 0)]);
        // Soft-tab backspace from two cursors inside one indent stop.
        let mut d = doc("    x", 2);
        d.add_cursor(3);
        d.backspace();
        assert_eq!(&*d.text(), " x");
        d.undo();
        assert_eq!(&*d.text(), "    x");
        assert_eq!(cursors(&d), [(2, 2), (3, 3)]);
    }

    #[test]
    fn typing_over_touching_selections_leaves_a_cursor_after_each() {
        let mut d = doc("abcd", 0);
        d.set_selections(Selections::from_vec(
            vec![Selection::new(0, 2), Selection::new(2, 4)],
            1,
        ));
        d.insert("x");
        assert_eq!(&*d.text(), "xx");
        assert_eq!(cursors(&d), [(1, 1), (2, 2)]);
        assert_eq!(d.selections().primary_index(), 1);
    }

    #[test]
    fn duplicated_selection_ending_at_a_line_start_follows_the_copy() {
        let mut d = doc("one\ntwo", 0);
        d.select(0..4);
        d.duplicate_lines();
        assert_eq!(&*d.text(), "one\none\ntwo");
        assert_eq!(cursors(&d), [(4, 8)]);
        // Two blocks: the first selection must not take the second's shift.
        let mut d = doc("one\ntwo\nthree\nfour", 0);
        d.select(0..4);
        d.add_cursor(10);
        d.duplicate_lines();
        assert_eq!(&*d.text(), "one\none\ntwo\nthree\nthree\nfour");
        assert_eq!(d.buffer().slice(4..8), "one\n");
        assert_eq!(cursors(&d)[0], (4, 8));
    }

    #[test]
    fn enter_with_two_cursors_on_an_empty_list_item_clears_it_once() {
        let mut d = doc("- \nabc", 1);
        d.markdown = true;
        d.add_cursor(2);
        d.newline();
        assert_eq!(&*d.text(), "\nabc");
        assert_eq!(cursors(&d), [(0, 0)]);
    }

    #[test]
    fn select_next_occurrence_adds_cursors() {
        let mut d = doc("foo bar foo foo", 1);
        d.select_next_occurrence();
        d.select_next_occurrence();
        d.select_next_occurrence();
        assert_eq!(d.selections().len(), 3);
        d.insert("x");
        assert_eq!(&*d.text(), "x bar x x");
    }
}
