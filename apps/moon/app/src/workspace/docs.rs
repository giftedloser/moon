//! Opening, saving and closing documents, with the library keeping track:
//! recents in the order you used them, unsaved work that survives closing,
//! and the overwrite check before replacing a file that changed on disk.

use super::{
    dialog::{button, Button},
    Workspace,
};
use crate::{
    doc::{self, Doc, DocEvent},
    files::{self, Kind},
    library::{now_ms, Draft, Library, Pin, Space},
    settings::View,
};
use gpui::{prelude::*, Context, Entity, PathPromptOptions, Window};
use moon_text::Encoding;
use std::path::{Path, PathBuf};
use univrs_ui::ButtonKind;

impl Workspace {
    /// Open a file, or switch to its tab. Files you pick become roots in
    /// the sidebar; unsaved edits from before (a closed tab, a crash) come
    /// back.
    pub fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(canon) = files::canonical(path) else {
            self.notify_toast(format!("Couldn't find {}", path.display()), true, cx);
            return;
        };
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.doc.read(cx).path.as_deref() == Some(canon.as_path()))
        {
            self.activate(i, window, cx);
            return;
        }
        let kind = Kind::of(&canon).unwrap_or(Kind::Text);
        {
            let lib = cx.global_mut::<Library>();
            if !lib.allowed.allows(&canon) {
                lib.add_root(&canon, false, Space::of(kind));
            }
        }
        let read = files::read(&cx.global::<Library>().allowed, &canon);
        let (bytes, mtime) = match read {
            Ok(r) => r,
            Err(e) => {
                self.notify_toast(e.to_string(), true, cx);
                return;
            }
        };
        let doc = cx.new(|_| Doc::from_file(canon.clone(), &bytes, mtime));
        if let Some(r) = cx.global::<Library>().recovery(&canon).cloned() {
            let disk = mtime.map(files::millis).unwrap_or(0);
            let restored = doc.update(cx, |d, cx| {
                if *d.text.text() == *r.content {
                    return false;
                }
                d.text.replace_all_text(&r.content);
                d.text.set_cursor(0);
                // The file changed since these edits began: saving asks first.
                d.conflict = disk > r.base_mtime + 1000;
                d.edited(cx);
                true
            });
            if restored {
                self.notify_toast("Restored your unsaved changes", false, cx);
            } else {
                cx.global_mut::<Library>().set_recovery(&canon, None, 0);
            }
        }
        {
            let lib = cx.global_mut::<Library>();
            lib.touch(&canon);
            lib.space = Space::of(kind);
        }
        self.add_tab(doc, window, cx);
        self.schedule_save(cx);
    }

    /// Open a draft (never saved) from the library.
    pub fn open_draft(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.doc.read(cx).draft_id.as_deref() == Some(id))
        {
            self.activate(i, window, cx);
            return;
        }
        let Some(d) = cx.global::<Library>().draft(id).cloned() else {
            return;
        };
        let doc = cx.new(|_| {
            let mut doc = Doc::draft(d.kind, d.id.clone(), &d.content);
            doc.title = d.title.clone();
            doc.note = d.note;
            doc
        });
        cx.global_mut::<Library>().space = Space::of(d.kind);
        self.add_tab(doc, window, cx);
        self.schedule_save(cx);
    }

    /// The scratchpad is a reusable plain-text draft in the library.
    pub fn open_scratchpad(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const ID: &str = "scratchpad";
        let lib = cx.global_mut::<Library>();
        if lib.draft(ID).is_none() {
            lib.upsert_draft(Draft {
                id: ID.into(),
                kind: Kind::Text,
                title: Some("Scratchpad".into()),
                content: String::new(),
                updated: now_ms(),
                note: false,
            });
        }
        self.open_draft(ID, window, cx);
    }

    pub fn new_draft(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let content = if kind == Kind::Html {
            doc::HTML_STARTER
        } else {
            ""
        };
        let id = format!("{:x}{:04x}", now_ms(), doc::next_id() & 0xffff);
        cx.global_mut::<Library>().upsert_draft(Draft {
            id: id.clone(),
            kind,
            title: None,
            content: content.into(),
            updated: now_ms(),
            note: false,
        });
        cx.global_mut::<Library>().space = Space::of(kind);
        let doc = cx.new(|_| Doc::draft(kind, id, content));
        self.add_tab(doc, window, cx);
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.view = match kind {
                Kind::Text => View::Code,
                _ => View::Split,
            };
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn prompt_open(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: !folders,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                for p in paths {
                    if folders || p.is_dir() {
                        this.open_folder(&p, window, cx);
                    } else {
                        this.open_path(&p, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Add a folder to the sidebar (it stays where it is on disk).
    pub fn open_folder(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let c = match files::canonical(path) {
            Ok(c) => c,
            Err(e) => {
                self.notify_toast(e.to_string(), true, cx);
                return;
            }
        };
        let space = cx.global::<Library>().space;
        cx.global_mut::<Library>().add_root(&c, true, space);
        cx.global_mut::<Library>().touch(&c);
        self.sidebar_open = true;
        self.rescan(cx);
        self.schedule_save(cx);
        let _ = window;
        cx.notify();
    }

    /// Scan folder roots off the UI thread.
    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        self.last_rescan = Some(std::time::Instant::now());
        let roots = cx.global::<Library>().roots.clone();
        cx.spawn(async move |this, cx| {
            let scans = cx
                .background_executor()
                .spawn(async move { Library::scan_all(&roots) })
                .await;
            let _ = this.update(cx, |this, cx| {
                cx.global_mut::<Library>().install_scan(scans);
                this.sync_watches(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- saving ----------------------------------------------------------

    pub fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_doc() else {
            return;
        };
        self.save_doc(doc, save_as, window, cx);
    }

    pub fn save_doc(
        &mut self,
        doc: Entity<Doc>,
        save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (path, name, folder) = {
            let d = doc.read(cx);
            (
                d.path.clone(),
                d.file_name(),
                d.folder().map(|p| p.to_path_buf()),
            )
        };
        match path {
            Some(p) if !save_as => self.write(doc, p, false, window, cx),
            _ => {
                let dir = folder
                    .or_else(|| {
                        cx.global::<Library>()
                            .roots
                            .iter()
                            .find(|r| r.is_dir)
                            .map(|r| r.path.clone())
                    })
                    .or_else(dirs::document_dir)
                    .unwrap_or_else(|| PathBuf::from("."));
                let rx = cx.prompt_for_new_path(&dir, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(path))) = rx.await else {
                        return;
                    };
                    let _ = this.update_in(cx, |this, window, cx| {
                        let kind = doc.read(cx).kind;
                        let path = if files::supported(&path) {
                            path
                        } else {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            path.with_file_name(files::with_extension(&name, kind))
                        };
                        // The save dialog already asked about replacing.
                        this.write(doc, path, true, window, cx);
                    });
                })
                .detach();
            }
        }
    }

    /// Write a document. Unless `force`, a file that changed on disk since
    /// it was opened asks before being replaced.
    pub fn write(
        &mut self,
        doc: Entity<Doc>,
        path: PathBuf,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !force {
            let (known, conflict) = {
                let d = doc.read(cx);
                (d.disk_mtime, d.conflict)
            };
            let now = files::modified(&path);
            let newer = match (known, now) {
                (Some(k), Some(n)) => files::millis(n) > files::millis(k) + 1000,
                _ => false,
            };
            if newer || conflict {
                let d2 = doc.clone();
                let p2 = path.clone();
                self.show_dialog(
                    "Overwrite newer file?",
                    "This file changed outside Moon since you opened it. Saving replaces the newer version on disk.",
                    vec![button("Overwrite", ButtonKind::Danger, move |this, w, cx| {
                        this.write(d2.clone(), p2.clone(), true, w, cx)
                    })],
                    window,
                    cx,
                );
                return;
            }
        }
        // A Windows-1252 file that now holds characters that encoding has
        // no byte for is saved as UTF-8: never as `?` in their place.
        let (bytes, to_utf8) = {
            let t = &doc.read(cx).text;
            if t.lossless() {
                (t.to_bytes(), false)
            } else {
                let b = moon_text::encoding::encode(&t.text(), Encoding::Utf8, t.line_ending);
                (b, true)
            }
        };
        if let Err(e) = files::write_atomic(&path, &bytes) {
            self.notify_toast(format!("Couldn't save: {e}"), true, cx);
            return;
        }
        let canon = files::canonical(&path).unwrap_or(path.clone());
        let old_draft = doc.read(cx).draft_id.clone();
        let old_kind = doc.read(cx).kind;
        doc.update(cx, |d, cx| {
            let kind = Kind::of(&canon).unwrap_or(d.kind);
            if to_utf8 {
                d.text.encoding = Encoding::Utf8;
            }
            d.path = Some(canon.clone());
            d.draft_id = None;
            d.title = None;
            d.note = false;
            d.kind = kind;
            d.text.markdown = kind == Kind::Markdown;
            d.syntax.set_kind(kind);
            d.disk_mtime = files::modified(&canon);
            d.conflict = false;
            d.missing = false;
            d.text.history_mut().mark_saved();
            cx.emit(DocEvent::Meta);
            cx.notify();
        });
        {
            let lib = cx.global_mut::<Library>();
            if !lib.allowed.allows(&canon) {
                let kind = Kind::of(&canon).unwrap_or(Kind::Text);
                lib.add_root(&canon, false, Space::of(kind));
            }
            lib.touch(&canon);
            let new_pin = Pin::File {
                path: canon.clone(),
            };
            if let Some(id) = &old_draft {
                lib.renamed(&Pin::Draft { id: id.clone() }, new_pin.clone());
                lib.drafts.retain(|d| &d.id != id);
            }
            // Saved under a new name, the old file keeps its own unsaved
            // edits; the file just written has none.
            lib.set_recovery(&canon, None, 0);
        }
        if doc.read(cx).kind != old_kind {
            self.rebuild_kind_views(&doc, window, cx);
        }
        let name = canon
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if to_utf8 {
            self.notify_toast(
                format!("Saved {name} as UTF-8: it has characters Windows-1252 can't hold"),
                false,
                cx,
            );
        } else if !self.autosaving {
            self.notify_toast(format!("Saved {name}"), false, cx);
        }
        // The watcher sees the write too; this one is coalesced with it.
        self.rescan_soon(cx);
        self.schedule_save(cx);
    }

    /// Put the file's text back as it is on disk (undoable).
    pub fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_doc() else { return };
        let Some(path) = doc.read(cx).path.clone() else {
            return;
        };
        let dirty = doc.read(cx).is_dirty();
        let go = move |this: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>| {
            this.reload_from_disk(&doc, &path, cx);
        };
        if dirty {
            self.show_dialog(
                "Discard unsaved changes?",
                "Reloading replaces what you have here with the version saved on disk. You can undo it.",
                vec![button("Discard and reload", ButtonKind::Danger, go)],
                window,
                cx,
            );
        } else {
            go(self, window, cx);
        }
    }

    pub fn reload_from_disk(&mut self, doc: &Entity<Doc>, path: &Path, cx: &mut Context<Self>) {
        match files::read(&cx.global::<Library>().allowed, path) {
            Ok((bytes, mtime)) => {
                let fresh = moon_text::Document::from_bytes(&bytes);
                let text = fresh.text().to_string();
                doc.update(cx, |d, cx| {
                    if *d.text.text() != *text {
                        d.text.replace_all_text(&text);
                    }
                    d.text.encoding = fresh.encoding;
                    d.text.line_ending = fresh.line_ending;
                    d.text.history_mut().mark_saved();
                    d.disk_mtime = mtime;
                    d.conflict = false;
                    d.missing = false;
                    d.edited(cx);
                    cx.emit(DocEvent::Meta);
                });
                cx.global_mut::<Library>().set_recovery(path, None, 0);
                self.schedule_save(cx);
            }
            Err(e) => self.notify_toast(e.to_string(), true, cx),
        }
    }

    // ---- closing ---------------------------------------------------------

    /// Close a tab. A draft keeps its text in In Progress; a file with
    /// unsaved edits asks whether to save, keep them for later, or discard.
    pub fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let doc = tab.doc.clone();
        let (dirty, draft, name) = {
            let d = doc.read(cx);
            (d.is_dirty(), d.is_draft(), d.display_title())
        };
        if dirty && !draft {
            let id = tab.id;
            let d_save = doc.clone();
            let buttons: Vec<Button> = vec![
                button("Keep for later", ButtonKind::Primary, move |this, w, cx| {
                    this.remove_tab_id(id, w, cx);
                }),
                button("Save", ButtonKind::Normal, move |this, w, cx| {
                    this.save_doc(d_save.clone(), false, w, cx);
                    if !d_save.read(cx).is_dirty() {
                        this.remove_tab_id(id, w, cx);
                    }
                }),
                button("Discard", ButtonKind::Danger, move |this, w, cx| {
                    if let Some(t) = this.tabs.iter().find(|t| t.id == id) {
                        if let Some(p) = t.doc.read(cx).path.clone() {
                            cx.global_mut::<Library>().set_recovery(&p, None, 0);
                        }
                        t.doc.update(cx, |d, _| d.discard_on_close = true);
                    }
                    this.remove_tab_id(id, w, cx);
                }),
            ];
            self.show_dialog(
                format!("Close {name}?"),
                "Keep for later leaves your edits in In Progress, ready when you open the file again.",
                buttons,
                window,
                cx,
            );
            return;
        }
        let id = tab.id;
        self.remove_tab_id(id, window, cx);
    }

    /// Take a tab away, keeping its unsaved work in the library.
    pub fn remove_tab_id(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.stash(ix, false, cx);
        // Its page goes first, and with it the see-through hole it drew.
        if let Some(h) = &self.tabs[ix].html {
            h.update(cx, |h, _| h.hide());
        }
        // Its pane goes too; the pane before it takes the keyboard.
        let next_pane = self.forget_pane(id);
        let tab = self.tabs.remove(ix);
        if let Some(p) = tab.doc.read(cx).path.clone() {
            self.closed.push(p);
        }
        if let Some(mut b) = self.backdrops.remove(&tab.id) {
            // Freed from the GPU atlas on the next frame.
            self.orphaned_images.extend(b.take_images());
        }
        self.sync_watches(cx);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        } else if ix < self.active {
            self.active -= 1;
        }
        if let Some(n) = next_pane.and_then(|n| self.tabs.iter().position(|t| t.id == n)) {
            self.active = n;
        }
        self.focus_active(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Copy a tab's unsaved work into the library.
    pub fn stash(&mut self, ix: usize, keep_open: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let d = tab.doc.read(cx);
        if d.discard_on_close {
            return;
        }
        let content = d.text.text().to_string();
        let (draft_id, title, kind, note, path, disk_mtime, dirty) = (
            d.draft_id.clone(),
            d.title.clone(),
            d.kind,
            d.note,
            d.path.clone(),
            d.disk_mtime,
            d.is_dirty(),
        );
        if let Some(id) = draft_id {
            let empty = content.is_empty() || (kind == Kind::Html && content == doc::HTML_STARTER);
            let lib = cx.global_mut::<Library>();
            if !keep_open && empty && title.is_none() {
                lib.remove_draft(&id);
            } else {
                let prev = lib.draft(&id).cloned();
                if prev.as_ref().map(|p| &p.content) != Some(&content)
                    || prev.as_ref().map(|p| &p.title) != Some(&title)
                {
                    lib.upsert_draft(Draft {
                        id,
                        kind,
                        title,
                        content,
                        updated: now_ms(),
                        note,
                    });
                }
            }
        } else if let Some(p) = path {
            let base = disk_mtime.map(files::millis).unwrap_or(0);
            let lib = cx.global_mut::<Library>();
            if dirty {
                let same = lib.recovery(&p).is_some_and(|r| r.content == content);
                if !same {
                    lib.set_recovery(&p, Some(content), base);
                }
            } else {
                lib.set_recovery(&p, None, 0);
            }
        }
    }

    /// Delete a draft for good (asks first).
    pub fn delete_draft(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = cx
            .global::<Library>()
            .draft(&id)
            .map(|d| {
                d.title
                    .clone()
                    .unwrap_or_else(|| doc::content_title(&d.content, "Untitled"))
            })
            .unwrap_or_else(|| "Untitled".into());
        self.show_dialog(
            "Delete this draft?",
            format!("\u{201c}{title}\u{201d} has never been saved to a file. Deleting it can't be undone."),
            vec![button("Delete", ButtonKind::Danger, move |this, w, cx| {
                if let Some(t) = this.tabs.iter().find(|t| t.doc.read(cx).draft_id.as_deref() == Some(&id)) {
                    let tid = t.id;
                    t.doc.update(cx, |d, _| d.discard_on_close = true);
                    this.remove_tab_id(tid, w, cx);
                }
                cx.global_mut::<Library>().remove_draft(&id);
                this.schedule_save(cx);
                cx.notify();
            })],
            window,
            cx,
        );
    }

    /// Unsaved edits to a closed file: drop them (asks first).
    pub fn discard_recovery(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.show_dialog(
            "Discard unsaved changes?",
            format!("Your edits to {name} haven't been saved. The file on disk stays as it is."),
            vec![button("Discard", ButtonKind::Danger, move |this, _, cx| {
                cx.global_mut::<Library>().set_recovery(&path, None, 0);
                this.schedule_save(cx);
                cx.notify();
            })],
            window,
            cx,
        );
    }
}
