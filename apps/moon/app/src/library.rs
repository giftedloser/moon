//! What Moon remembers between runs: the folders and files you've added
//! (and so may read), pins in your order, recent documents in the order you
//! used them, drafts that were never saved, unsaved edits to saved files,
//! and the tabs you had open. Kept in `library.json` and `session.json` in
//! Moon's folder, written atomically and never into your documents.
//!
//! Unsaved work is never lost: closing a tab, quitting, or a crash all
//! leave it here, and opening the file again brings it back.

use crate::{
    files::{self, Entry, Kind, Roots},
    settings::{config_dir, View},
};
use gpui::Global;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The two sides of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Space {
    /// Markdown and HTML.
    #[default]
    Documents,
    /// Plain text and notes.
    Notes,
}

impl Space {
    pub fn of(kind: Kind) -> Space {
        match kind {
            Kind::Text => Space::Notes,
            _ => Space::Documents,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Pin {
    File { path: PathBuf },
    Draft { id: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Root {
    pub path: PathBuf,
    pub is_dir: bool,
    #[serde(default)]
    pub space: Space,
    #[serde(skip)]
    pub tree: Option<Entry>,
    #[serde(skip)]
    pub warning: Option<String>,
    #[serde(skip)]
    pub missing: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    /// When you last opened or saved it (ms since 1970).
    pub used: u64,
}

/// A document that has never been saved.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Draft {
    pub id: String,
    pub kind: Kind,
    #[serde(default)]
    pub title: Option<String>,
    pub content: String,
    pub updated: u64,
    /// A note: saves as .txt named from its title.
    #[serde(default)]
    pub note: bool,
}

/// Unsaved edits to a saved file.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Recovery {
    pub path: PathBuf,
    pub content: String,
    /// The file's modified time when the edits began (ms).
    pub base_mtime: u64,
    pub updated: u64,
}

/// An open tab, for restoring the window.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OpenTab {
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default)]
    pub view: View,
    #[serde(default)]
    pub cursor: usize,
    #[serde(default)]
    pub top_line: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_line: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_scroll: Option<f32>,
}

/// The two tabs are saved by their positions in the session's tab list.
/// (Moon 0.3.8 and earlier; read so their sessions still restore.)
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSplit {
    pub tabs: [usize; 2],
    pub down: bool,
}

/// The pane grid, its tabs saved by their positions in the session's tab
/// list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenPane {
    Tab(usize),
    Split {
        down: bool,
        children: Vec<OpenPane>,
        ratios: Vec<f32>,
    },
}

/// Every field has a default, so an older or partly written file still
/// loads with what it has.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Session {
    pub version: u32,
    pub tabs: Vec<OpenTab>,
    pub active: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<OpenSplit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panes: Option<OpenPane>,
    pub drafts: Vec<Draft>,
    pub recoveries: Vec<Recovery>,
    /// Where the window was left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<SavedBounds>,
}

/// A window's place: x, y, width and height in points (restored, when it
/// was maximized).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedBounds {
    pub bounds: [f32; 4],
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
struct Stored {
    version: u32,
    roots: Vec<Root>,
    pins: Vec<Pin>,
    recent: Vec<Recent>,
    space: Space,
    collapsed: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trusted: Vec<Pin>,
}

#[derive(Default)]
pub struct Library {
    pub roots: Vec<Root>,
    pub pins: Vec<Pin>,
    pub recent: Vec<Recent>,
    pub space: Space,
    pub collapsed: Vec<String>,
    /// HTML documents you trust (full previews: storage, files, network).
    pub trusted: Vec<Pin>,
    pub drafts: Vec<Draft>,
    pub recoveries: Vec<Recovery>,
    /// What may be read: the roots, plus files you opened this run.
    pub allowed: Roots,
    pub problems: Vec<String>,
    /// A message for the first window (what was imported).
    pub notice: Option<String>,
}

impl Global for Library {}

pub const RECENT_MAX: usize = 300;

pub fn now_ms() -> u64 {
    files::millis(std::time::SystemTime::now())
}

fn library_file() -> PathBuf {
    config_dir().join("library.json")
}

fn session_file() -> PathBuf {
    config_dir().join("session.json")
}

impl Library {
    /// Load, keeping a broken file aside rather than losing it.
    pub fn load() -> (Self, Session) {
        let mut lib = Library::default();
        if let Ok(text) = std::fs::read_to_string(library_file()) {
            match serde_json::from_str::<Stored>(&text) {
                Ok(s) => {
                    lib.roots = s.roots;
                    lib.pins = s.pins;
                    lib.recent = s.recent;
                    lib.space = s.space;
                    lib.collapsed = s.collapsed;
                    lib.trusted = s.trusted;
                }
                Err(e) => {
                    keep_aside(&library_file());
                    lib.problems
                        .push(format!("library.json was unreadable ({e}); kept a copy"));
                }
            }
        }
        let session = match std::fs::read_to_string(session_file()) {
            Ok(text) => match serde_json::from_str::<Session>(&text) {
                Ok(s) => s,
                Err(e) => {
                    keep_aside(&session_file());
                    lib.problems
                        .push(format!("session.json was unreadable ({e}); kept a copy"));
                    Session::default()
                }
            },
            Err(_) => Session::default(),
        };
        lib.drafts = session.drafts.clone();
        lib.recoveries = session.recoveries.clone();
        for r in lib.roots.iter_mut() {
            match files::canonical(&r.path) {
                Ok(c) => {
                    r.path = c;
                    lib.allowed.allow(&r.path, r.is_dir);
                }
                Err(_) => r.missing = true,
            }
        }
        (lib, session)
    }

    /// `library.json`'s text.
    pub fn to_json(&self) -> std::io::Result<String> {
        let stored = Stored {
            version: 1,
            roots: self.roots.clone(),
            pins: self.pins.clone(),
            recent: self.recent.clone(),
            space: self.space,
            collapsed: self.collapsed.clone(),
            trusted: self.trusted.clone(),
        };
        serde_json::to_string_pretty(&stored).map_err(std::io::Error::other)
    }

    /// `session.json`'s text.
    pub fn session_json(session: &Session) -> std::io::Result<String> {
        serde_json::to_string(session).map_err(std::io::Error::other)
    }

    // ---- roots -----------------------------------------------------------

    /// Add a folder or file (already canonical) as a root.
    pub fn add_root(&mut self, path: &Path, is_dir: bool, space: Space) {
        self.allowed.allow(path, is_dir);
        if let Some(r) = self.roots.iter_mut().find(|r| r.path == path) {
            r.space = space;
            r.missing = false;
            return;
        }
        // A file inside a folder root needs no root of its own.
        if !is_dir
            && self
                .roots
                .iter()
                .any(|r| r.is_dir && path.starts_with(&r.path))
        {
            return;
        }
        self.roots.push(Root {
            path: path.to_path_buf(),
            is_dir,
            space,
            tree: None,
            warning: None,
            missing: false,
        });
    }

    /// Remove from the sidebar only: the folder or file stays on disk.
    pub fn remove(&mut self, path: &Path) {
        self.roots.retain(|r| r.path != path);
        self.recent.retain(|r| r.path != path);
        self.pins
            .retain(|p| !matches!(p, Pin::File { path: q } if q == path));
    }

    /// Scan every folder root (off the UI thread: call from a background task).
    pub fn scan_all(roots: &[Root]) -> Vec<(PathBuf, Entry, Option<String>)> {
        roots
            .iter()
            .filter(|r| r.is_dir && !r.missing)
            .map(|r| {
                let (tree, warn) = files::scan(&r.path);
                (r.path.clone(), tree, warn)
            })
            .collect()
    }

    pub fn install_scan(&mut self, scans: Vec<(PathBuf, Entry, Option<String>)>) {
        for (path, tree, warn) in scans {
            if let Some(r) = self.roots.iter_mut().find(|r| r.path == path) {
                r.tree = Some(tree);
                r.warning = warn;
            }
        }
    }

    // ---- recent and pins -------------------------------------------------

    /// You used this file: it moves to the top of Recent.
    pub fn touch(&mut self, path: &Path) {
        self.recent.retain(|r| r.path != path);
        self.recent.insert(
            0,
            Recent {
                path: path.to_path_buf(),
                used: now_ms(),
            },
        );
        self.recent.truncate(RECENT_MAX);
    }

    pub fn is_pinned(&self, pin: &Pin) -> bool {
        self.pins.contains(pin)
    }

    pub fn toggle_pin(&mut self, pin: Pin) {
        if let Some(i) = self.pins.iter().position(|p| *p == pin) {
            self.pins.remove(i);
        } else {
            self.pins.push(pin);
        }
    }

    /// Move a pin to sit before (or after) another.
    pub fn move_pin(&mut self, from: &Pin, to: &Pin, after: bool) {
        let Some(i) = self.pins.iter().position(|p| p == from) else {
            return;
        };
        let p = self.pins.remove(i);
        let j = self
            .pins
            .iter()
            .position(|q| q == to)
            .map(|j| if after { j + 1 } else { j })
            .unwrap_or(self.pins.len());
        self.pins.insert(j.min(self.pins.len()), p);
    }

    pub fn is_trusted(&self, doc: &Pin) -> bool {
        self.trusted.contains(doc)
    }

    /// Trust an HTML document's preview, or stop trusting it.
    pub fn set_trusted(&mut self, doc: Pin, on: bool) {
        self.trusted.retain(|p| *p != doc);
        if on {
            self.trusted.push(doc);
        }
    }

    /// A file moved (saved under a new name): pins and trust follow.
    pub fn renamed(&mut self, from: &Pin, to: Pin) {
        for p in self.trusted.iter_mut() {
            if p == from {
                *p = to.clone();
            }
        }
        for p in self.pins.iter_mut() {
            if p == from {
                *p = to.clone();
            }
        }
    }

    // ---- unsaved work ----------------------------------------------------

    pub fn draft(&self, id: &str) -> Option<&Draft> {
        self.drafts.iter().find(|d| d.id == id)
    }

    pub fn upsert_draft(&mut self, d: Draft) {
        match self.drafts.iter_mut().find(|x| x.id == d.id) {
            Some(x) => *x = d,
            None => self.drafts.insert(0, d),
        }
    }

    pub fn remove_draft(&mut self, id: &str) {
        self.drafts.retain(|d| d.id != id);
        self.pins
            .retain(|p| !matches!(p, Pin::Draft { id: q } if q == id));
    }

    pub fn recovery(&self, path: &Path) -> Option<&Recovery> {
        self.recoveries.iter().find(|r| r.path == path)
    }

    /// Keep (or, when the text matches disk again, drop) a file's unsaved edits.
    pub fn set_recovery(&mut self, path: &Path, content: Option<String>, base_mtime: u64) {
        match content {
            Some(content) => {
                let r = Recovery {
                    path: path.to_path_buf(),
                    content,
                    base_mtime,
                    updated: now_ms(),
                };
                match self.recoveries.iter_mut().find(|x| x.path == path) {
                    Some(x) => *x = r,
                    None => self.recoveries.insert(0, r),
                }
            }
            None => self.recoveries.retain(|x| x.path != path),
        }
    }
}

/// Write `library.json` (text from [`Library::to_json`]). Safe off the UI
/// thread.
pub fn write_library(text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir())?;
    files::write_private(&library_file(), text.as_bytes())
}

/// Write `session.json` (text from [`Library::session_json`]). Safe off
/// the UI thread.
pub fn write_session(text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir())?;
    files::write_private(&session_file(), text.as_bytes())
}

/// Keep a damaged file beside the original, so nothing is overwritten.
fn keep_aside(path: &Path) {
    let aside = path.with_extension(format!("broken-{}.json", now_ms()));
    let _ = std::fs::copy(path, aside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_move_and_recent_is_activity_order() {
        let mut l = Library::default();
        let a = Pin::File { path: "a".into() };
        let b = Pin::File { path: "b".into() };
        let c = Pin::Draft { id: "c".into() };
        for p in [&a, &b, &c] {
            l.toggle_pin(p.clone());
        }
        l.move_pin(&c, &a, false);
        assert_eq!(l.pins, vec![c.clone(), a.clone(), b.clone()]);
        l.move_pin(&c, &b, true);
        assert_eq!(l.pins, vec![a.clone(), b.clone(), c.clone()]);
        l.touch(Path::new("x"));
        l.touch(Path::new("y"));
        l.touch(Path::new("x"));
        assert_eq!(l.recent[0].path, PathBuf::from("x"));
        assert_eq!(l.recent.len(), 2);
    }

    #[test]
    fn removing_never_deletes_and_drops_pins() {
        let mut l = Library::default();
        l.roots.push(Root {
            path: "d".into(),
            is_dir: true,
            space: Space::Documents,
            tree: None,
            warning: None,
            missing: false,
        });
        l.toggle_pin(Pin::File { path: "d".into() });
        l.remove(Path::new("d"));
        assert!(l.roots.is_empty() && l.pins.is_empty());
    }

    #[test]
    fn session_round_trips() {
        let s = Session {
            version: 1,
            tabs: vec![OpenTab {
                path: Some("a.md".into()),
                draft: None,
                view: View::Split,
                cursor: 3,
                top_line: 2.5,
                render_line: Some(4.0),
                html_scroll: None,
            }],
            active: 0,
            window: Some(SavedBounds {
                bounds: [10., 20., 1240., 800.],
                maximized: true,
            }),
            split: Some(OpenSplit {
                tabs: [0, 1],
                down: true,
            }),
            panes: Some(OpenPane::Split {
                down: false,
                children: vec![OpenPane::Tab(0), OpenPane::Tab(1)],
                ratios: vec![0.4, 0.6],
            }),
            drafts: vec![Draft {
                id: "d".into(),
                kind: Kind::Markdown,
                title: Some("T".into()),
                content: "x".into(),
                updated: 1,
                note: false,
            }],
            recoveries: vec![],
        };
        let back: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.tabs, s.tabs);
        assert_eq!(back.split, s.split);
        assert_eq!(back.panes, s.panes);
        assert_eq!(back.drafts, s.drafts);
        assert_eq!(back.window, s.window);
    }

    #[test]
    fn older_and_partial_files_still_load() {
        let s: Session = serde_json::from_str(r#"{"tabs":[{"path":"a.md"}]}"#).unwrap();
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.tabs[0].view, View::Render);
        assert_eq!(s.active, 0);
        assert!(s.split.is_none());
        assert!(s.drafts.is_empty() && s.recoveries.is_empty());
        let s: Session = serde_json::from_str("{}").unwrap();
        assert!(s.tabs.is_empty());
        let l: Stored = serde_json::from_str(r#"{"version":1,"pins":[]}"#).unwrap();
        assert!(l.roots.is_empty() && l.recent.is_empty());
        assert_eq!(l.space, Space::Documents);
    }
}
