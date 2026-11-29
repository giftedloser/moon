//! Undo and redo.
//!
//! A transaction is what one undo takes back. Typing a word, or a run of
//! deletes, coalesces into one transaction while it continues; pausing,
//! moving the cursor, or switching between typing and deleting starts the
//! next. Each step records its inverse when it is applied, so undo never
//! has to recompute anything from the text.

use crate::{Edit, Selections};
use std::time::{Duration, Instant};

/// How a change was made: decides what coalesces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Typing. Runs of it group into words.
    Insert,
    /// Backspace or delete. Runs of it group.
    Delete,
    /// Anything else (paste, replace, indent, a command): always its own.
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct Step {
    /// The edits as applied, in the text before the step.
    pub forward: Vec<Edit>,
    /// The edits that undo it, in the text after the step.
    pub inverse: Vec<Edit>,
}

#[derive(Clone, Debug)]
pub(crate) struct Transaction {
    pub id: u64,
    pub steps: Vec<Step>,
    pub before: Selections,
    pub after: Selections,
    kind: EditKind,
    last: Instant,
    sealed: bool,
}

/// How long a pause ends a run of typing.
const COALESCE: Duration = Duration::from_millis(1000);
/// Undo depth. Old history is dropped past this.
const LIMIT: usize = 2000;

#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    next_id: u64,
    saved: Option<u64>,
}

impl History {
    pub fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 1,
            saved: Some(0),
        }
    }

    /// Identifies the text as it is now: equal ids, equal text.
    pub fn state(&self) -> u64 {
        self.undo.last().map(|t| t.id).unwrap_or(0)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The text now is what is on disk.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.state());
        self.seal();
    }

    /// Whether the text differs from what was last saved.
    pub fn is_dirty(&self) -> bool {
        self.saved != Some(self.state())
    }

    /// Forget what is on disk (it changed underneath, or there is no file).
    pub fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    /// End the current run: the next edit starts a new transaction.
    pub fn seal(&mut self) {
        if let Some(t) = self.undo.last_mut() {
            t.sealed = true;
        }
    }

    pub(crate) fn record(
        &mut self,
        step: Step,
        kind: EditKind,
        before: &Selections,
        after: &Selections,
    ) {
        self.redo.clear();
        let now = Instant::now();
        let id = self.next_id;
        self.next_id += 1;
        if let Some(t) = self.undo.last_mut() {
            let continues = !t.sealed
                && kind != EditKind::Other
                && t.kind == kind
                && now.duration_since(t.last) < COALESCE
                && &t.after == before;
            if continues {
                t.steps.push(step);
                t.after = after.clone();
                t.last = now;
                // A new id: the text changed, so a save point on the old id
                // must no longer match.
                t.id = id;
                return;
            }
        }
        self.seal();
        self.undo.push(Transaction {
            id,
            steps: vec![step],
            before: before.clone(),
            after: after.clone(),
            kind,
            last: now,
            sealed: kind == EditKind::Other,
        });
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
            // The saved state may have just fallen off the end.
            if self
                .saved
                .is_some_and(|s| !self.undo.iter().any(|t| t.id == s))
            {
                self.saved = None;
            }
        }
    }

    pub(crate) fn pop_undo(&mut self) -> Option<Transaction> {
        let t = self.undo.pop()?;
        Some(t)
    }

    pub(crate) fn push_redo(&mut self, mut t: Transaction) {
        t.sealed = true;
        self.redo.push(t);
    }

    pub(crate) fn pop_redo(&mut self) -> Option<Transaction> {
        self.redo.pop()
    }

    pub(crate) fn push_undo(&mut self, mut t: Transaction) {
        t.sealed = true;
        self.undo.push(t);
    }
}
