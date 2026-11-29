//! One open document: its text (with cursors and history), where it lives,
//! what kind it is, and its syntax tree. Every view of the document (code,
//! render, a split, a second pane) reads the same `Doc`.

use crate::{
    editor::highlight::Syntax,
    files::{self, Kind},
};
use gpui::{Context, EventEmitter};
use moon_text::Document;
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub enum DocEvent {
    /// The text changed (typing, undo, reload).
    Edited,
    /// Saved, renamed, or its file changed: titles and dots need a repaint.
    Meta,
}

pub struct Doc {
    /// The file, or None for a draft that has never been saved.
    pub path: Option<PathBuf>,
    /// A draft's stable id (survives restarts in the session).
    pub draft_id: Option<String>,
    /// A name you gave a draft.
    pub title: Option<String>,
    pub kind: Kind,
    pub text: Document,
    /// The file's modified time when we last read or wrote it.
    pub disk_mtime: Option<SystemTime>,
    /// The file changed on disk while you had unsaved edits.
    pub conflict: bool,
    /// The file is gone from disk.
    pub missing: bool,
    pub syntax: Syntax,
    /// A note: saves as .txt with its title.
    pub note: bool,
    /// Closing drops its unsaved work (you chose Discard).
    pub discard_on_close: bool,
    counts: std::cell::Cell<Option<(u64, (usize, usize))>>,
}

impl EventEmitter<DocEvent> for Doc {}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Documents larger than this are shown without syntax colour, and the
/// status bar shows their size instead of counting words.
pub const HIGHLIGHT_LIMIT: usize = 4 * 1024 * 1024;

/// A starter HTML page for "New HTML".
pub const HTML_STARTER: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n  <title>Untitled</title>\n</head>\n<body>\n  \n</body>\n</html>\n";

impl Doc {
    pub fn from_file(path: PathBuf, bytes: &[u8], mtime: Option<SystemTime>) -> Self {
        let kind = Kind::of(&path).unwrap_or(Kind::Text);
        let mut text = Document::from_bytes(bytes);
        text.markdown = kind == Kind::Markdown;
        Self {
            path: Some(path),
            draft_id: None,
            title: None,
            kind,
            text,
            disk_mtime: mtime,
            conflict: false,
            missing: false,
            syntax: Syntax::new(kind),
            note: false,
            counts: Default::default(),
            discard_on_close: false,
        }
    }

    pub fn draft(kind: Kind, draft_id: String, content: &str) -> Self {
        let mut text = Document::new(content);
        text.markdown = kind == Kind::Markdown;
        // A draft with content is unsaved work.
        if !content.is_empty() && content != HTML_STARTER {
            text.history_mut().mark_unsaved();
        }
        if kind == Kind::Html && content == HTML_STARTER {
            // Cursor inside <body>.
            let at = HTML_STARTER.find("<body>\n  ").map(|i| i + 9).unwrap_or(0);
            text.set_cursor(at);
        }
        Self {
            path: None,
            draft_id: Some(draft_id),
            title: None,
            kind,
            text,
            disk_mtime: None,
            conflict: false,
            missing: false,
            syntax: Syntax::new(kind),
            note: false,
            counts: Default::default(),
            discard_on_close: false,
        }
    }

    /// (words, characters), cached until the next edit.
    pub fn counts(&self) -> (usize, usize) {
        let v = self.text.version();
        if let Some((cv, c)) = self.counts.get() {
            if cv == v {
                return c;
            }
        }
        let c = self.text.counts();
        self.counts.set(Some((v, c)));
        c
    }

    pub fn is_draft(&self) -> bool {
        self.path.is_none()
    }

    /// Unsaved: edited since the last save, or a draft with anything in it.
    pub fn is_dirty(&self) -> bool {
        // The tour's document is throwaway by design.
        if self.discard_on_close && self.is_draft() {
            return false;
        }
        if self.is_draft() {
            return !self.text.is_empty() && &*self.text.text() != HTML_STARTER
                || self.text.is_dirty();
        }
        self.text.is_dirty()
    }

    /// The file name a save would use.
    pub fn file_name(&self) -> String {
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => {
                let base = self
                    .title
                    .clone()
                    .map(|t| files::safe_file_name(&t))
                    .filter(|t| !t.is_empty())
                    .or_else(|| {
                        let t = content_title(&self.text.text(), "");
                        let t = files::safe_file_name(&t);
                        (!t.is_empty()).then_some(t)
                    })
                    .unwrap_or_else(|| "Untitled".into());
                files::with_extension(&base, self.kind)
            }
        }
    }

    /// What the tab and sidebar call it.
    pub fn display_title(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => {
                let fallback = format!("Untitled.{}", self.kind.extension());
                if self.kind == Kind::Html {
                    // A page's <title> beats its first line (`<!doctype html>`).
                    html_title(&self.text.text())
                        .filter(|t| t != "Untitled")
                        .unwrap_or(fallback)
                } else {
                    content_title(&self.text.text(), &fallback)
                }
            }
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        self.path.as_deref().and_then(|p| p.parent())
    }

    /// Bring the syntax tree up to date. Small documents parse here and
    /// now; big ones start a background parse and return its job.
    pub fn refresh_syntax(&mut self, cx: &mut Context<Self>) {
        let changes = self.text.take_changes();
        if !changes.is_empty() {
            self.syntax.apply_changes(&changes);
        }
        let version = self.text.version();
        if self.text.len() > HIGHLIGHT_LIMIT {
            // Past this size colour costs more than it gives (tree-sitter's
            // Markdown keeps a tree per paragraph): plain text, kept fast.
            self.syntax.clear();
            self.syntax.version = version;
            return;
        }
        if self.syntax.version == version || self.syntax.is_running() {
            return;
        }
        let Some(job) = self.syntax.job(self.text.buffer().rope().clone()) else {
            return;
        };
        if !Syntax::background(self.text.len()) {
            match job.run() {
                Some(p) => self.syntax.land(p, version),
                None => self.syntax.failed(),
            }
            return;
        }
        cx.spawn(async move |this, cx| {
            // Let a burst of typing settle before parsing a big file.
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let parsed = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            let _ = this.update(cx, |doc, cx| {
                match parsed {
                    Some(p) => doc.syntax.land(p, version),
                    None => doc.syntax.failed(),
                }
                // Catch up with edits made while it ran.
                if doc.syntax.version != doc.text.version() {
                    doc.refresh_syntax(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// After any change to the text.
    pub fn edited(&mut self, cx: &mut Context<Self>) {
        self.refresh_syntax(cx);
        cx.emit(DocEvent::Edited);
        cx.notify();
    }
}

/// A document's title from its first non-empty line: up to 48 characters,
/// cut at a word with `…`.
pub fn content_title(text: &str, fallback: &str) -> String {
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return fallback.to_string();
    };
    // Markdown headings read better without their marks.
    let line = line.trim_start_matches('#').trim();
    if line.chars().count() <= 48 {
        return line.to_string();
    }
    let cut: String = line.chars().take(48).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i > 0 => cut[..i].trim_end().to_string(),
        _ => cut,
    };
    format!("{cut}…")
}

/// The text of an HTML document's `<title>`.
pub fn html_title(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let a = lower.find("<title")?;
    let a = a + lower[a..].find('>')? + 1;
    let b = a + lower[a..].find("</title")?;
    let t = text[a..b].trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(
            content_title("\n\n  # Hello world\nmore", "x"),
            "Hello world"
        );
        assert_eq!(content_title("   \n", "Untitled"), "Untitled");
        let long = "word ".repeat(20);
        let t = content_title(&long, "");
        assert!(t.ends_with('…') && t.chars().count() <= 49, "{t}");
        assert_eq!(html_title(HTML_STARTER).as_deref(), Some("Untitled"));
        assert_eq!(
            html_title("<TITLE> Report </TITLE>").as_deref(),
            Some("Report")
        );
    }

    #[test]
    fn drafts_name_themselves() {
        let d = Doc::draft(Kind::Html, "a".into(), HTML_STARTER);
        assert_eq!(d.display_title(), "Untitled.html");
        assert!(!d.is_dirty());
        let d = Doc::draft(Kind::Text, "b".into(), "Shopping list\nmilk");
        assert_eq!(d.display_title(), "Shopping list");
        assert_eq!(d.file_name(), "Shopping list.txt");
        assert!(d.is_dirty());
    }
}
