//! Saving and restoring the session. Every edit schedules a save half a
//! second after typing pauses, and never more than three seconds after the
//! first unsaved edit, so a crash loses at most that; closing the window
//! saves at once. The session is put together on the UI thread and written
//! off it. Unsaved text lives in Moon's folder, never in your files.

use super::{extras::Axis, panes::Pane, Workspace};
use crate::{
    library::{self, Library, OpenPane, OpenTab, Session},
    state::AppState,
};
use gpui::{Context, Window};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

/// A pause in edits this long saves the session.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// A save waiting this long is no longer pushed back by further edits.
const SAVE_MAX_WAIT: Duration = Duration::from_secs(3);

/// Each save's place in line, taken when it is put together.
static NEXT_SAVE: AtomicU64 = AtomicU64::new(1);
/// The newest save on disk. Writes take turns under this lock, and one
/// older than what is already written is skipped, so a slow background
/// save can never put older state back over a newer one (or over the
/// save made when the window closes).
static WRITTEN: Mutex<u64> = Mutex::new(0);

/// A save put together and ready to write.
struct Prepared {
    order: u64,
    /// Serialized on the writing thread: with a big unsaved document it is
    /// tens of megabytes of JSON.
    session: Session,
    library: std::io::Result<String>,
}

impl Prepared {
    /// Write it (any thread). Returns what went wrong, unsaved work first.
    fn write(self) -> Vec<String> {
        let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        if self.order < *written {
            return Vec::new();
        }
        let mut errors = Vec::new();
        if let Err(e) =
            Library::session_json(&self.session).and_then(|t| library::write_session(&t))
        {
            errors.push(format!("Couldn't save unsaved work: {e}"));
        }
        if let Err(e) = self.library.and_then(|t| library::write_library(&t)) {
            errors.push(format!("Couldn't save the library: {e}"));
        }
        *written = self.order;
        errors
    }
}

impl Workspace {
    /// Save the session soon, coalescing bursts of edits: half a second
    /// after they pause, or three seconds after the first, whichever comes
    /// first, so typing without a break still saves.
    pub fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if crate::still() {
            return;
        }
        let since = *self.save_pending.get_or_insert_with(Instant::now);
        if self.save_task.is_some() && since.elapsed() >= SAVE_MAX_WAIT {
            // Waited long enough: let the save already scheduled run.
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |this, cx| this.save_soon(cx));
        }));
    }

    /// With autosave on, write edited files a second after typing pauses.
    pub fn schedule_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<AppState>().settings.autosave || crate::still() {
            return;
        }
        self.autosave_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1000))
                .await;
            let _ = this.update_in(cx, |this, window, cx| this.autosave_now(window, cx));
        }));
    }

    /// Write every edited file that can be written without asking: one
    /// with a path, not changed on disk meanwhile, not gone.
    fn autosave_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave_task = None;
        if !cx.global::<AppState>().settings.autosave {
            return;
        }
        let due: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let d = t.doc.read(cx);
                (d.is_dirty() && !d.conflict && !d.missing)
                    .then(|| d.path.clone().map(|p| (t.doc.clone(), p)))
                    .flatten()
            })
            .collect();
        for (doc, path) in due {
            self.autosaving = true;
            self.write(doc, path, false, window, cx);
            self.autosaving = false;
        }
    }

    /// Save the library and session, writing the files off the UI thread.
    pub fn save_soon(&mut self, cx: &mut Context<Self>) {
        if crate::still() {
            return;
        }
        let save = self.prepare_save(cx);
        let write = cx.background_executor().spawn(async move { save.write() });
        cx.spawn(async move |this, cx| {
            let errors = write.await;
            if !errors.is_empty() {
                let _ = this.update(cx, |this, cx| {
                    this.notify_toast(errors.join("; "), true, cx)
                });
            }
        })
        .detach();
    }

    /// Save the library and session now, before returning (closing the
    /// window, quitting).
    pub fn save_now(&mut self, cx: &mut Context<Self>) -> bool {
        if crate::still() {
            return true;
        }
        // A save still waiting has nothing left to do.
        self.save_task = None;
        let errors = self.prepare_save(cx).write();
        let saved = errors.is_empty();
        if !saved {
            self.notify_toast(errors.join("; "), true, cx);
        }
        saved
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.save_now(cx) {
            window.remove_window();
        }
    }

    /// Stash every tab's unsaved work and serialize the library and
    /// session as they are now.
    fn prepare_save(&mut self, cx: &mut Context<Self>) -> Prepared {
        self.save_pending = None;
        for i in 0..self.tabs.len() {
            self.stash(i, true, cx);
        }
        let session = self.snapshot(cx);
        Prepared {
            order: NEXT_SAVE.fetch_add(1, Ordering::Relaxed),
            session,
            library: cx.global::<Library>().to_json(),
        }
    }

    fn snapshot(&mut self, cx: &Context<Self>) -> Session {
        let panes = self.sync_panes().cloned().and_then(|t| self.save_pane(&t));
        let lib = cx.global::<Library>();
        let tabs = self
            .tabs
            .iter()
            .map(|t| {
                let d = t.doc.read(cx);
                OpenTab {
                    path: d.path.clone(),
                    draft: d.draft_id.clone(),
                    view: t.view,
                    cursor: d.text.selections().primary().head,
                    top_line: t.editor.read(cx).top_line(cx),
                    render_line: t.render.as_ref().map(|r| r.read(cx).top_line()),
                    html_scroll: t.html.as_ref().map(|h| h.read(cx).scroll_fraction()),
                }
            })
            .collect();
        Session {
            version: 1,
            tabs,
            active: self.active,
            split: None,
            panes,
            window: self.window,
            drafts: lib.drafts.clone(),
            recoveries: lib.recoveries.clone(),
        }
    }

    /// Reopen last time's tabs.
    pub fn restore(&mut self, session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<AppState>().settings.restore_session {
            // Something has to have the keyboard, or shortcuts on the
            // welcome card do nothing.
            self.focus_active(window, cx);
            return;
        }
        // The tab each saved one became, if it came back (a file can be
        // gone or a draft deleted). Tabs open beside the active one, so
        // indexes shift as they open: tabs are matched by id.
        let mut restored: Vec<Option<u64>> = Vec::with_capacity(session.tabs.len());
        for t in &session.tabs {
            let before = self.tabs.len();
            if let Some(p) = &t.path {
                if !p.exists() {
                    restored.push(None);
                    continue;
                }
                // It was open last time: you chose it then.
                if let Ok(c) = crate::files::canonical(p) {
                    let lib = cx.global_mut::<Library>();
                    if !lib.allowed.allows(&c) {
                        lib.allowed.allow(&c, false);
                    }
                }
                self.open_path(p, window, cx);
            } else if let Some(id) = &t.draft {
                self.open_draft(id, window, cx);
            }
            if self.tabs.len() <= before {
                // Listed twice: the earlier tab stands for both.
                let again = t.path.as_deref().and_then(|p| {
                    let c = crate::files::canonical(p).ok()?;
                    self.tabs
                        .iter()
                        .find(|x| x.doc.read(cx).path.as_deref() == Some(c.as_path()))
                        .map(|x| x.id)
                });
                restored.push(again);
                continue;
            }
            let tab = &mut self.tabs[self.active];
            restored.push(Some(tab.id));
            let kind = tab.doc.read(cx).kind;
            tab.view = if kind.renders() {
                t.view
            } else {
                crate::settings::View::Code
            };
            let cursor = t.cursor;
            let line = t.top_line;
            tab.doc.update(cx, |d, _| d.text.set_cursor(cursor));
            tab.editor.update(cx, |e, cx| {
                e.autoscroll = false;
                e.set_top_line(line, cx);
            });
            if let (Some(r), Some(line)) = (&tab.render, t.render_line) {
                r.update(cx, |r, cx| r.set_top_line(line, cx));
            }
            if let (Some(h), Some(fraction)) = (&tab.html, t.html_scroll) {
                h.update(cx, |h, _| h.resume_scroll(fraction));
            }
        }
        // The tab that was active, or the nearest one before it that came
        // back, or else the first.
        let want = session.active.min(restored.len());
        let active = restored
            .get(want)
            .copied()
            .flatten()
            .or_else(|| restored[..want].iter().rev().find_map(|id| *id))
            .or_else(|| restored.iter().find_map(|id| *id));
        if let Some(ix) = active.and_then(|id| self.tabs.iter().position(|t| t.id == id)) {
            self.active = ix;
        }
        // The pane grid, as saved (or an older session's pair of panes).
        let saved = session.panes.clone().or_else(|| {
            session.split.as_ref().map(|s| OpenPane::Split {
                down: s.down,
                children: vec![OpenPane::Tab(s.tabs[0]), OpenPane::Tab(s.tabs[1])],
                ratios: vec![0.5, 0.5],
            })
        });
        if let Some(tree) = saved.and_then(|s| restore_pane(&s, &restored)) {
            let leaves = tree.leaves();
            let unique = leaves.len()
                == leaves
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len();
            if unique && leaves.len() > 1 && active.is_some_and(|id| leaves.contains(&id)) {
                self.split = Some(tree);
            }
        }
        // Opening files toasted as it went; what matters now is what went
        // wrong loading Moon's own files, else what was imported.
        self.toast = None;
        let notice = cx.global_mut::<Library>().notice.take();
        if let Some((text, error)) = self.startup_toast.clone() {
            let text = match notice {
                Some(n) => format!("{n}. {text}"),
                None => text,
            };
            self.notify_toast(text, error, cx);
        } else if let Some(n) = notice {
            self.notify_toast(n, false, cx);
        }
        self.focus_active(window, cx);
    }
}

impl Workspace {
    /// The grid with its tabs as positions in the tab list (as saved).
    fn save_pane(&self, node: &Pane) -> Option<OpenPane> {
        Some(match node {
            Pane::Leaf(id) => OpenPane::Tab(self.tabs.iter().position(|t| t.id == *id)?),
            Pane::Split {
                axis,
                children,
                ratios,
            } => OpenPane::Split {
                down: *axis == Axis::Down,
                children: children
                    .iter()
                    .map(|c| self.save_pane(c))
                    .collect::<Option<Vec<_>>>()?,
                ratios: ratios.clone(),
            },
        })
    }
}

/// A saved grid back as tab ids. Panes whose tab didn't come back are left
/// out, and their room goes to their neighbours; None when no pane is left.
fn restore_pane(saved: &OpenPane, restored: &[Option<u64>]) -> Option<Pane> {
    match saved {
        OpenPane::Tab(i) => restored.get(*i).copied().flatten().map(Pane::Leaf),
        OpenPane::Split {
            down,
            children,
            ratios,
        } => {
            let mut kept = Vec::new();
            let mut shares = Vec::new();
            for (i, c) in children.iter().enumerate() {
                if let Some(p) = restore_pane(c, restored) {
                    kept.push(p);
                    shares.push(ratios.get(i).copied().unwrap_or(1.0).max(0.05));
                }
            }
            match kept.len() {
                0 => None,
                1 => kept.pop(),
                n => {
                    let total: f32 = shares.iter().sum();
                    let ratios = if total > 0.0 {
                        shares.iter().map(|r| r / total).collect()
                    } else {
                        vec![1.0 / n as f32; n]
                    };
                    Some(Pane::Split {
                        axis: if *down { Axis::Down } else { Axis::Right },
                        children: kept,
                        ratios,
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    #[test]
    fn a_saved_grid_comes_back_without_tabs_that_did_not() {
        let saved = OpenPane::Split {
            down: false,
            children: vec![
                OpenPane::Tab(0),
                OpenPane::Split {
                    down: true,
                    children: vec![OpenPane::Tab(1), OpenPane::Tab(2)],
                    ratios: vec![0.5, 0.5],
                },
            ],
            ratios: vec![0.6, 0.4],
        };
        let all = restore_pane(&saved, &[Some(10), Some(11), Some(12)]).unwrap();
        assert_eq!(all.leaves(), vec![10, 11, 12]);
        assert_eq!(all.share(10), Some((0.6, 1.0)));
        // Tab 1 didn't come back: its column is just tab 2 now.
        let some = restore_pane(&saved, &[Some(10), None, Some(12)]).unwrap();
        assert_eq!(some.leaves(), vec![10, 12]);
        assert!(restore_pane(&saved, &[None, None, None]).is_none());
    }
}
