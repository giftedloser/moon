//! Cursors and selections.

use std::ops::Range;

/// One cursor. `anchor` stays put while `head` moves; they are equal for a
/// bare cursor. `goal` is the column a vertical move tries to return to, so
/// moving through a short line doesn't lose your place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub goal: Option<usize>,
}

impl Selection {
    pub fn cursor(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
            goal: None,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal: None,
        }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn reversed(&self) -> bool {
        self.head < self.anchor
    }

    /// Move the head, keeping the anchor when `extend`, else collapsing.
    pub fn moved(self, head: usize, extend: bool) -> Self {
        Self {
            anchor: if extend { self.anchor } else { head },
            head,
            goal: None,
        }
    }
}

/// Every cursor in a document: sorted, never overlapping, never empty.
/// `primary` is the one the view follows and the one a single-cursor action
/// keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    list: Vec<Selection>,
    primary: usize,
}

impl Default for Selections {
    fn default() -> Self {
        Self::single(Selection::cursor(0))
    }
}

impl Selections {
    pub fn single(s: Selection) -> Self {
        Self {
            list: vec![s],
            primary: 0,
        }
    }

    /// Build from any list; sorts and merges. `primary` indexes `list`.
    pub fn from_vec(list: Vec<Selection>, primary: usize) -> Self {
        let primary_sel = list.get(primary).copied();
        let mut s = Self { list, primary: 0 };
        s.normalize(primary_sel);
        s
    }

    pub fn iter(&self) -> impl Iterator<Item = &Selection> {
        self.list.iter()
    }

    pub fn as_slice(&self) -> &[Selection] {
        &self.list
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn primary(&self) -> Selection {
        self.list[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// Replace every selection through `f`, then sort and merge.
    pub fn map(&mut self, mut f: impl FnMut(Selection) -> Selection) {
        let primary = f(self.list[self.primary]);
        let mut list: Vec<Selection> = Vec::with_capacity(self.list.len());
        for (i, s) in self.list.iter().enumerate() {
            list.push(if i == self.primary { primary } else { f(*s) });
        }
        self.list = list;
        self.normalize(Some(primary));
    }

    /// Add a selection and make it primary.
    pub fn push(&mut self, s: Selection) {
        self.list.push(s);
        self.normalize(Some(s));
    }

    /// Keep only the primary selection.
    pub fn collapse_to_primary(&mut self) {
        let p = self.primary();
        self.list = vec![p];
        self.primary = 0;
    }

    /// Clamp every offset to `len` (after the text shrank under us).
    pub fn clamp(&mut self, len: usize) {
        self.map(|s| Selection {
            anchor: s.anchor.min(len),
            head: s.head.min(len),
            goal: s.goal,
        });
    }

    /// Sort, then merge overlapping (or touching, for cursors) selections.
    /// The primary follows whichever selection absorbed it.
    fn normalize(&mut self, primary: Option<Selection>) {
        if self.list.is_empty() {
            self.list.push(Selection::cursor(0));
        }
        let mut tagged: Vec<(Selection, bool)> = self
            .list
            .iter()
            .map(|s| (*s, Some(*s) == primary))
            .collect();
        tagged.sort_by_key(|(s, _)| (s.start(), s.end()));
        let mut out: Vec<(Selection, bool)> = Vec::with_capacity(tagged.len());
        for (s, is_p) in tagged {
            if let Some((last, last_p)) = out.last_mut() {
                let overlap = s.start() < last.end()
                    || s.start() == last.end() && (s.is_empty() || last.is_empty())
                    || s.range() == last.range();
                if overlap {
                    let start = last.start().min(s.start());
                    let end = last.end().max(s.end());
                    // Keep the direction of the one that reaches further.
                    let rev = if s.end() >= last.end() {
                        s.reversed()
                    } else {
                        last.reversed()
                    };
                    *last = if rev {
                        Selection::new(end, start)
                    } else {
                        Selection::new(start, end)
                    };
                    *last_p |= is_p;
                    continue;
                }
            }
            out.push((s, is_p));
        }
        self.primary = out.iter().position(|(_, p)| *p).unwrap_or(out.len() - 1);
        self.list = out.into_iter().map(|(s, _)| s).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_and_keeps_primary() {
        let s = Selections::from_vec(
            vec![
                Selection::new(10, 14),
                Selection::new(0, 3),
                Selection::new(12, 20),
            ],
            2,
        );
        assert_eq!(s.len(), 2);
        assert_eq!(s.as_slice()[1].range(), 10..20);
        assert_eq!(s.primary_index(), 1);
    }

    #[test]
    fn touching_ranges_stay_apart_but_cursors_merge() {
        let s = Selections::from_vec(vec![Selection::new(0, 3), Selection::new(3, 6)], 0);
        assert_eq!(s.len(), 2);
        let s = Selections::from_vec(vec![Selection::cursor(3), Selection::cursor(3)], 1);
        assert_eq!(s.len(), 1);
    }
}
