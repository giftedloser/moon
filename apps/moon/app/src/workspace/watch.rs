//! Watching files: when an open document changes on disk, a clean copy
//! reloads in place (undoable) and an edited one is marked, so saving asks
//! before replacing the newer file. Folder trees refresh when a document
//! or folder in them changes (not hidden folders, `node_modules` or
//! `target`), at most once a second. Events from the watcher thread are
//! gathered for a quarter of a second, so a save that touches a file
//! several times is handled once.

use super::Workspace;
use crate::{doc::DocEvent, files, library::Library};
use futures::{channel::mpsc, StreamExt};
use gpui::Context;
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Watch {
    watcher: Option<RecommendedWatcher>,
    /// What is watched now, and how.
    watched: HashMap<PathBuf, RecursiveMode>,
}

impl Watch {
    pub fn start(cx: &mut Context<Workspace>) -> Self {
        let (tx, mut rx) = mpsc::unbounded::<Vec<PathBuf>>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if !ev.paths.is_empty() {
                    let _ = tx.unbounded_send(ev.paths);
                }
            }
        })
        .ok();
        cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut paths: HashSet<PathBuf> = first.into_iter().collect();
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                while let Ok(more) = rx.try_recv() {
                    paths.extend(more);
                }
                if this
                    .update(cx, |ws, cx| ws.files_changed(paths, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            watcher,
            watched: HashMap::new(),
        }
    }
}

impl Workspace {
    /// Watch the folders of open files and the folder roots; stop watching
    /// the rest.
    pub fn sync_watches(&mut self, cx: &mut Context<Self>) {
        let mut want: HashMap<PathBuf, RecursiveMode> = HashMap::new();
        for r in cx
            .global::<Library>()
            .roots
            .iter()
            .filter(|r| r.is_dir && !r.missing)
        {
            want.insert(r.path.clone(), RecursiveMode::Recursive);
        }
        for t in &self.tabs {
            if let Some(dir) = t.doc.read(cx).folder() {
                let covered = want
                    .iter()
                    .any(|(w, m)| *m == RecursiveMode::Recursive && dir.starts_with(w));
                if !covered {
                    want.entry(dir.to_path_buf())
                        .or_insert(RecursiveMode::NonRecursive);
                }
            }
        }
        let Some(w) = self.watch.watcher.as_mut() else {
            return;
        };
        let old: Vec<PathBuf> = self.watch.watched.keys().cloned().collect();
        for p in old {
            if want.get(&p) != self.watch.watched.get(&p) {
                let _ = w.unwatch(&p);
                self.watch.watched.remove(&p);
            }
        }
        for (p, mode) in want {
            if !self.watch.watched.contains_key(&p) && w.watch(&p, mode).is_ok() {
                self.watch.watched.insert(p, mode);
            }
        }
    }

    /// Rescan the folder roots soon, at most once a second: a burst of
    /// changes (a save, a checkout, a build) is one rescan.
    pub fn rescan_soon(&mut self, cx: &mut Context<Self>) {
        if self.rescan_task.is_some() {
            // One is already waiting, and will see these changes too.
            return;
        }
        let wait = self
            .last_rescan
            .map(|t| RESCAN_GAP.saturating_sub(t.elapsed()))
            .unwrap_or_default();
        self.rescan_task = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.rescan_task = None;
                this.rescan(cx);
            });
        }));
    }

    fn files_changed(&mut self, paths: HashSet<PathBuf>, cx: &mut Context<Self>) {
        // Folder trees.
        let roots: Vec<PathBuf> = cx
            .global::<Library>()
            .roots
            .iter()
            .filter(|r| r.is_dir)
            .map(|r| r.path.clone())
            .collect();
        if paths.iter().any(|p| touches_tree(&roots, p)) {
            self.rescan_soon(cx);
        }
        // Open documents: only events whose file name matches one are
        // resolved to compare with it.
        let docs: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|t| Some((t.doc.clone(), t.doc.read(cx).path.clone()?)))
            .collect();
        let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        let names: HashSet<String> = docs.iter().filter_map(|(_, p)| lower(p)).collect();
        let hits: HashSet<PathBuf> = paths
            .iter()
            .filter(|p| lower(p).is_some_and(|n| names.contains(&n)))
            .flat_map(|p| {
                [
                    p.clone(),
                    files::canonical(p).unwrap_or_else(|_| files::strip_verbatim(p)),
                ]
            })
            .collect();
        for (doc, path) in docs {
            if !hits.contains(&path) {
                continue;
            }
            if !path.exists() {
                doc.update(cx, |d, cx| {
                    if !d.missing {
                        d.missing = true;
                        cx.emit(DocEvent::Meta);
                    }
                });
                continue;
            }
            let disk = files::modified(&path);
            let (known, dirty, was_missing) = {
                let d = doc.read(cx);
                (d.disk_mtime, d.is_dirty(), d.missing)
            };
            let changed = was_missing || disk.map(files::millis) != known.map(files::millis);
            if !changed {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if dirty {
                doc.update(cx, |d, cx| {
                    d.conflict = true;
                    d.missing = false;
                    cx.emit(DocEvent::Meta);
                });
                self.notify_toast(
                    format!(
                        "{name} changed on disk; your edits are kept, and saving will ask first"
                    ),
                    true,
                    cx,
                );
            } else {
                self.reload_from_disk(&doc, &path, cx);
                self.notify_toast(format!("Reloaded {name}"), false, cx);
            }
        }
        cx.notify();
    }
}

/// Folder trees are rescanned at most this often.
const RESCAN_GAP: Duration = Duration::from_secs(1);

/// Whether a change at `path` can change what a folder root's tree shows:
/// a document or a folder inside a root, and not inside a hidden folder or
/// a heavy one (dependencies, build output) that the tree never shows.
fn touches_tree(roots: &[PathBuf], path: &Path) -> bool {
    let plain = files::strip_verbatim(path);
    let inside = |p: &Path| {
        roots
            .iter()
            .find_map(|r| p.strip_prefix(r).ok().map(Path::to_path_buf))
    };
    let (full, rel) = match inside(&plain) {
        Some(rel) => (plain, rel),
        None => {
            // Spelled differently from the root (letter case, a link):
            // resolve it, or its folder when it is gone.
            let resolved = files::canonical(&plain).ok().or_else(|| {
                let parent = files::canonical(plain.parent()?).ok()?;
                Some(parent.join(plain.file_name()?))
            });
            let Some(full) = resolved else { return false };
            let Some(rel) = inside(&full) else {
                return false;
            };
            (full, rel)
        }
    };
    if rel.components().any(|c| ignored_dir(c.as_os_str())) {
        return false;
    }
    // A path that's gone with no extension may have been a folder.
    files::supported(&full) || full.is_dir() || (full.extension().is_none() && !full.exists())
}

/// Folders whose changes never reach the sidebar: hidden ones (the scan
/// skips them, and `.git` churns on every commit) and heavy ones.
fn ignored_dir(name: &OsStr) -> bool {
    let n = name.to_string_lossy();
    n.starts_with('.') || n == "node_modules" || n == "target"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documents_and_folders_outside_hidden_and_heavy_ones_rescan() {
        let root = std::env::temp_dir().join(format!("moon-watch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).unwrap();
        let root = files::canonical(&root).unwrap();
        let roots = vec![root.clone()];
        assert!(touches_tree(&roots, &root.join("a.md")));
        assert!(touches_tree(&roots, &root.join("notes")));
        assert!(touches_tree(&roots, &root.join("notes").join("b.txt")));
        // Gone, with no extension: maybe a folder.
        assert!(touches_tree(&roots, &root.join("old-folder")));
        assert!(!touches_tree(&roots, &root.join("image.png")));
        assert!(!touches_tree(&roots, &root.join(".git").join("index")));
        assert!(!touches_tree(&roots, &root.join(".git").join("x.md")));
        assert!(!touches_tree(
            &roots,
            &root.join("node_modules").join("a").join("README.md")
        ));
        assert!(!touches_tree(
            &roots,
            &root.join("target").join("doc").join("x.html")
        ));
        assert!(!touches_tree(&roots, &root.join(".moon-write-1-2.tmp")));
        // Outside every root.
        assert!(!touches_tree(
            &roots,
            &std::env::temp_dir().join("elsewhere.md")
        ));
        let _ = std::fs::remove_dir_all(&root);
    }
}
