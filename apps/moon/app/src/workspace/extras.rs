//! Export and print; documents side by side and stacked (the pane grid);
//! and the tour.

use super::panes::{Dir, Pane};
use super::Workspace;
use crate::{
    actions::*, doc::Doc, export, files::Kind, library::Library, settings::View, state::AppState,
};
use gpui::{div, prelude::*, px, AnyElement, Bounds, Context, Pixels, SharedString, Task, Window};
use std::collections::HashMap;
use std::{path::PathBuf, time::Duration};
use univrs_ui::{self as ui, icon, Icon};

/// A split's direction: side by side (Right) or stacked (Down).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    Right,
    Down,
}

pub struct Tour {
    pub caption: SharedString,
    pub detail: SharedString,
    pub step: usize,
    pub steps: usize,
    _task: Task<()>,
}

/// The program that opens web pages: Windows may give `.html` files to
/// another app, Moon among them.
#[cfg(windows)]
fn browser() -> Option<PathBuf> {
    use windows_sys::Win32::UI::Shell::{AssocQueryStringW, ASSOCSTR_EXECUTABLE};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (scheme, verb) = (wide("https"), wide("open"));
    let mut exe = [0u16; 1024];
    let mut len = exe.len() as u32;
    // SAFETY: the strings end in a zero, and `len` is the buffer's length.
    let hr = unsafe {
        AssocQueryStringW(
            0,
            ASSOCSTR_EXECUTABLE,
            scheme.as_ptr(),
            verb.as_ptr(),
            exe.as_mut_ptr(),
            &mut len,
        )
    };
    let end = exe.iter().position(|c| *c == 0)?;
    let path = PathBuf::from(String::from_utf16_lossy(&exe[..end]));
    (hr == 0 && path.is_file()).then_some(path)
}

#[cfg(not(windows))]
fn browser() -> Option<PathBuf> {
    None
}

impl Workspace {
    // ---- export and print ------------------------------------------------

    pub fn export_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_doc() else { return };
        let d = doc.read(cx);
        let title = d.display_title();
        let base = title
            .trim_end_matches(".md")
            .trim_end_matches(".txt")
            .to_string();
        let page = if d.kind == Kind::Html {
            d.text.text().to_string()
        } else {
            let s = cx.global::<AppState>();
            export::page(
                &title,
                d.kind,
                &d.text.text(),
                &s.palette,
                s.settings.reading_width,
            )
        };
        let dir = d
            .folder()
            .map(|f| f.to_path_buf())
            .or_else(dirs::document_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let name = format!("{}.html", crate::files::safe_file_name(&base));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let _ = this.update(cx, |this, cx| {
                match crate::files::write_atomic(&path, page.as_bytes()) {
                    Ok(()) => {
                        let n = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        this.notify_toast(format!("Exported {n}"), false, cx)
                    }
                    Err(e) => this.notify_toast(format!("Couldn't export: {e}"), true, cx),
                }
            });
        })
        .detach();
    }

    /// HTML prints from its own engine (and its dialog saves PDFs). Markdown,
    /// text and code are written as a page in a private temporary folder,
    /// which your browser opens at its print dialog.
    pub fn print(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab() else { return };
        if let Some(h) = t.html.as_ref().filter(|_| t.view != View::Code) {
            h.read(cx).print();
            return;
        }
        let d = t.doc.read(cx);
        let s = cx.global::<AppState>();
        let page = export::print_page(
            &d.display_title(),
            d.kind,
            &d.text.text(),
            &s.palette,
            d.folder(),
            &crate::render::serve::token(),
        );
        let dir =
            std::env::temp_dir().join(format!("moon-print-{}", crate::render::serve::token()));
        let path = dir.join("print.html");
        let written = std::fs::create_dir(&dir)
            .and_then(|_| crate::files::write_private(&path, page.as_bytes()));
        match written {
            Ok(()) => {
                let url = export::file_url(&path);
                let opened = browser()
                    .is_some_and(|b| std::process::Command::new(b).arg(&url).spawn().is_ok());
                if !opened {
                    cx.open_url(&url);
                }
            }
            Err(e) => self.notify_toast(format!("Couldn't prepare the page: {e}"), true, cx),
        }
    }

    // ---- panes -------------------------------------------------------------

    /// Split as Orbit does: the pane with the keyboard splits along its
    /// longer side, so pressing it again and again builds a grid.
    pub fn split_smart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = window.viewport_size();
        let (w, h) = match (&self.split, self.active_tab()) {
            (Some(tree), Some(t)) => tree.share(t.id).unwrap_or((1.0, 1.0)),
            _ => (1.0, 1.0),
        };
        let axis = if f32::from(view.width) * w >= f32::from(view.height) * h {
            Axis::Right
        } else {
            Axis::Down
        };
        self.split(axis, window, cx);
    }

    /// Split the pane with the keyboard along `axis`: a new, empty document
    /// of the same kind (Markdown beside Markdown, text beside text) opens
    /// in the new pane and takes the keyboard, as a new shell does in Orbit.
    pub fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_panes();
        let Some((active, kind)) = self.active_tab().map(|t| (t.id, t.doc.read(cx).kind)) else {
            self.new_draft(crate::files::Kind::Markdown, window, cx);
            return;
        };
        let mut tree = self
            .split
            .take()
            .filter(|t| t.contains(active))
            .unwrap_or(Pane::Leaf(active));
        self.new_draft(kind, window, cx);
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.id == active {
            return;
        }
        // A narrow card has no room for code and render side by side;
        // start in Code, where a new document is written.
        tab.view = View::Code;
        let new = tab.id;
        tree.split(active, axis, new);
        self.split = Some(tree);
        self.previous_tab = Some(active);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Show the tab you were on before (else the next one not on screen)
    /// beside this one; you stay where you were.
    pub fn show_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_panes();
        let Some(active) = self.active_tab().map(|t| t.id) else {
            return;
        };
        let mut tree = self
            .split
            .take()
            .filter(|t| t.contains(active))
            .unwrap_or(Pane::Leaf(active));
        let shown = |id: &u64| tree.contains(*id);
        let other = self
            .previous_tab
            .filter(|id| !shown(id) && self.tabs.iter().any(|t| t.id == *id))
            .or_else(|| self.tabs.iter().map(|t| t.id).find(|id| !shown(id)));
        match other {
            Some(other) => {
                tree.split(active, Axis::Right, other);
                cx.notify();
            }
            None => self.notify_toast(
                "Open another document to show it beside this one",
                false,
                cx,
            ),
        }
        self.split = (!matches!(tree, Pane::Leaf(_))).then_some(tree);
        let _ = window;
    }

    /// Keep the grid in step with the tabs: a pane whose tab is gone goes,
    /// and a tab opened from the tab bar takes the place of the pane you
    /// were in. Returns the grid when there are two panes or more.
    pub fn sync_panes(&mut self) -> Option<&Pane> {
        let active = self.active_tab().map(|t| t.id)?;
        let mut tree = self.split.take()?;
        for id in tree.leaves() {
            if !self.tabs.iter().any(|t| t.id == id) && !tree.remove(id) {
                return None;
            }
        }
        if !tree.contains(active) {
            // The pane you were in: the one showing the tab you came from,
            // else the first.
            let leaves = tree.leaves();
            let old = self
                .previous_tab
                .filter(|id| leaves.contains(id))
                .unwrap_or(leaves[0]);
            tree.replace(old, active);
        }
        if matches!(tree, Pane::Leaf(_)) {
            return None;
        }
        self.split = Some(tree);
        self.split.as_ref()
    }

    /// Give the keyboard to the pane showing `id`. The panes stay put.
    fn focus_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.previous_tab = self.active_tab().map(|t| t.id);
        self.active = ix;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Move the keyboard to the next pane (`by` = 1) or the previous one
    /// (-1), in reading order, wrapping round.
    pub fn focus_other_pane(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_tab().map(|t| t.id) else {
            return;
        };
        let Some(leaves) = self.sync_panes().map(|t| t.leaves()) else {
            return;
        };
        let at = leaves.iter().position(|id| *id == active).unwrap_or(0) as isize;
        let next = leaves[(at + by).rem_euclid(leaves.len() as isize) as usize];
        self.focus_pane(next, window, cx);
    }

    /// Move the keyboard to the pane beside this one in `dir`, by where the
    /// panes are on screen.
    pub fn focus_dir(&mut self, dir: Dir, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_tab().map(|t| t.id) else {
            return;
        };
        let Some(leaves) = self.sync_panes().map(|t| t.leaves()) else {
            return;
        };
        let bounds: HashMap<u64, Bounds<Pixels>> = leaves
            .iter()
            .filter_map(|id| Some((*id, self.backdrops.get(id)?.bounds.get()?)))
            .collect();
        if let Some(next) = super::panes::neighbor(&leaves, active, dir, &bounds) {
            self.focus_pane(next, window, cx);
        }
    }

    /// Move the divider beside the pane with the keyboard, as Orbit's
    /// Alt+Shift+arrows do.
    pub fn resize_pane(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let Some(active) = self.active_tab().map(|t| t.id) else {
            return;
        };
        if self.sync_panes().is_none() {
            return;
        }
        if let Some(tree) = &mut self.split {
            if tree.nudge(active, dir.axis(), dir.sign(), 0.05) {
                cx.notify();
            }
        }
    }

    /// Close the pane with the keyboard (its tab stays open).
    pub fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_tab().map(|t| t.id) {
            self.close_pane_of(id, window, cx);
        }
    }

    /// Close the pane showing `id` (its tab stays open); the pane before it
    /// takes the keyboard, and the rest share its space.
    pub fn close_pane_of(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut tree) = self.split.take() else {
            return;
        };
        let leaves = tree.leaves();
        let Some(at) = leaves.iter().position(|x| *x == id) else {
            self.split = Some(tree);
            return;
        };
        let rest: Vec<u64> = leaves.into_iter().filter(|x| *x != id).collect();
        let next = rest[at.saturating_sub(1).min(rest.len() - 1)];
        if tree.remove(id) && !matches!(tree, Pane::Leaf(_)) {
            self.split = Some(tree);
        }
        self.focus_pane(next, window, cx);
        self.previous_tab = Some(id);
    }

    /// A tab is closing: drop its pane and say which pane gets the
    /// keyboard (the one before it).
    pub fn forget_pane(&mut self, id: u64) -> Option<u64> {
        let tree = self.split.as_mut()?;
        let leaves = tree.leaves();
        let at = leaves.iter().position(|x| *x == id)?;
        let rest: Vec<u64> = leaves.into_iter().filter(|x| *x != id).collect();
        let next = rest.get(at.saturating_sub(1)).copied();
        if !tree.remove(id) || matches!(tree, Pane::Leaf(_)) {
            self.split = None;
        }
        next
    }

    /// Drag a divider: `path` is the split, `index` the divider within it.
    pub fn start_divider_drag(&mut self, path: Vec<usize>, index: usize) {
        self.divider_drag = Some((path, index));
    }

    /// The pointer moved while dragging a divider.
    pub fn drag_divider(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some((path, i)) = self.divider_drag.clone() else {
            return;
        };
        let Some(Pane::Split { axis, ratios, .. }) =
            self.split.as_mut().and_then(|t| t.at_path(&path))
        else {
            return;
        };
        let Some(b) = self.split_bounds.get(&path).map(|c| c.get()) else {
            return;
        };
        let (pos, start, len) = match axis {
            Axis::Right => (position.x, b.left(), b.size.width),
            Axis::Down => (position.y, b.top(), b.size.height),
        };
        if len <= gpui::px(1.) || i + 1 >= ratios.len() {
            return;
        }
        let frac = ((pos - start) / len).clamp(0.05, 0.95);
        let before: f32 = ratios[..i].iter().sum();
        let pair = ratios[i] + ratios[i + 1];
        let new = (frac - before).clamp(0.05, pair - 0.05);
        ratios[i] = new;
        ratios[i + 1] = pair - new;
        cx.notify();
    }
    // ---- file format -------------------------------------------------------

    /// Write this document with other line endings (from the next save).
    pub fn set_line_ending(&mut self, ending: moon_text::LineEnding, cx: &mut Context<Self>) {
        let Some(doc) = self.active_doc() else { return };
        let changed = doc.update(cx, |d, cx| {
            if d.text.line_ending == ending && !d.text.mixed_endings {
                return false;
            }
            d.text.line_ending = ending;
            d.text.mixed_endings = false;
            d.text.history_mut().mark_unsaved();
            cx.emit(crate::doc::DocEvent::Meta);
            true
        });
        if changed {
            self.notify_toast(
                format!("Line endings will be {} when you save", ending.label()),
                false,
                cx,
            );
        }
    }

    /// Write this document as UTF-8 (from the next save).
    pub fn save_as_utf8(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.active_doc() else { return };
        let changed = doc.update(cx, |d, cx| {
            if d.text.encoding == moon_text::Encoding::Utf8 {
                return false;
            }
            d.text.encoding = moon_text::Encoding::Utf8;
            d.text.history_mut().mark_unsaved();
            cx.emit(crate::doc::DocEvent::Meta);
            true
        });
        if changed {
            self.notify_toast("It will be saved as UTF-8", false, cx);
        }
    }

    // ---- right-click menus ---------------------------------------------------

    /// The Code view's menu: clipboard, find, Markdown marks and line tools.
    pub fn editor_menu(
        &mut self,
        pos: gpui::Point<gpui::Pixels>,
        hit: Option<crate::spell::Hit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use univrs_ui::menu::{self, Entry};
        let markdown = self
            .active_tab()
            .is_some_and(|t| t.doc.read(cx).kind == Kind::Markdown);
        let has_selection = self.active_tab().is_some_and(|t| {
            t.doc
                .read(cx)
                .text
                .selections()
                .iter()
                .any(|s| !s.is_empty())
        });
        // Each item gives the keyboard back to the document, then acts.
        fn act<A: gpui::Action + Clone + Default>(
            label: &'static str,
            icon: Option<univrs_ui::Icon>,
            binding: Option<&str>,
            cx: &gpui::App,
        ) -> Entry<Workspace> {
            menu::item(label, icon, binding, cx, |ws: &mut Workspace, w, cx| {
                ws.focus_active(w, cx);
                w.dispatch_action(Box::new(A::default()), cx);
            })
        }
        use univrs_ui::Icon;
        let mut entries = self.spell_entries(hit, cx);
        if has_selection {
            entries.push(act::<Cut>("Cut", None, Some("cut"), cx));
            entries.push(act::<Copy>("Copy", Some(Icon::Copy), Some("copy"), cx));
        }
        entries.push(act::<Paste>("Paste", None, Some("paste"), cx));
        entries.push(act::<SelectAll>("Select all", None, Some("select_all"), cx));
        entries.push(Entry::Separator);
        entries.push(act::<Find>("Find…", Some(Icon::Search), Some("find"), cx));
        entries.push(act::<Replace>("Replace…", None, Some("replace"), cx));
        if markdown {
            entries.push(Entry::Separator);
            entries.push(act::<Bold>("Bold", None, Some("bold"), cx));
            entries.push(act::<Italic>("Italic", None, Some("italic"), cx));
            entries.push(act::<InlineCode>(
                "Inline code",
                Some(Icon::Code),
                Some("inline_code"),
                cx,
            ));
            entries.push(act::<InsertLink>(
                "Link",
                Some(Icon::Link),
                Some("insert_link"),
                cx,
            ));
        }
        entries.push(Entry::Separator);
        entries.push(act::<SortLines>("Sort lines", None, Some("sort_lines"), cx));
        entries.push(act::<JoinLines>("Join lines", None, Some("join_lines"), cx));
        entries.push(act::<UpperCase>("Upper case", None, Some("upper_case"), cx));
        entries.push(act::<LowerCase>("Lower case", None, Some("lower_case"), cx));
        entries.push(act::<ToggleComment>(
            "Toggle comment",
            None,
            Some("toggle_comment"),
            cx,
        ));
        menu::open(self, pos, entries, window, cx);
    }

    /// A misspelled word's suggestions, then Add to dictionary and Ignore.
    fn spell_entries(
        &mut self,
        hit: Option<crate::spell::Hit>,
        cx: &mut Context<Self>,
    ) -> Vec<univrs_ui::menu::Entry<Workspace>> {
        use univrs_ui::menu::{self, Entry};
        let Some(hit) = hit else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let fixes = crate::spell::with(|s| s.suggestions(&hit.word, 5)).unwrap_or_default();
        if fixes.is_empty() {
            out.push(menu::item("No suggestions", None, None, cx, |_, _, _| {}));
        }
        for fix in fixes {
            let range = hit.range.clone();
            let label = fix.clone();
            out.push(menu::item(
                label,
                None,
                None,
                cx,
                move |ws: &mut Workspace, w, cx| {
                    ws.focus_active(w, cx);
                    if let Some(t) = ws.active_tab() {
                        let ed = t.editor.clone();
                        let (range, fix) = (range.clone(), fix.clone());
                        ed.update(cx, |e, cx| e.replace_range(range, &fix, cx));
                    }
                },
            ));
        }
        let word = hit.word.clone();
        out.push(Entry::Separator);
        out.push(menu::item(
            "Add to dictionary",
            None,
            None,
            cx,
            move |ws: &mut Workspace, _, cx| {
                crate::spell::with(|s| s.add(&word));
                ws.notify_toast(
                    format!("Added \u{201c}{word}\u{201d} to your dictionary"),
                    false,
                    cx,
                );
                cx.refresh_windows();
            },
        ));
        let word = hit.word.clone();
        out.push(menu::item("Ignore", None, None, cx, move |_, _, cx| {
            crate::spell::with(|s| s.ignore(&word));
            cx.refresh_windows();
        }));
        out.push(Entry::Separator);
        out
    }

    /// The Render view's menu: copy, find, and the way back to the source.
    pub fn render_menu(
        &mut self,
        pos: gpui::Point<gpui::Pixels>,
        hit: Option<crate::spell::Hit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spelling = self.spell_entries(hit, cx);
        use univrs_ui::{
            menu::{self, Entry},
            Icon,
        };
        let go = |label: &'static str,
                  icon: Option<Icon>,
                  binding: Option<&str>,
                  make: fn() -> Box<dyn gpui::Action>,
                  cx: &gpui::App| {
            menu::item(
                label,
                icon,
                binding,
                cx,
                move |ws: &mut Workspace, w, cx| {
                    ws.focus_active(w, cx);
                    w.dispatch_action(make(), cx);
                },
            )
        };
        let mut entries = spelling;
        entries.extend([
            go(
                "Copy",
                Some(Icon::Copy),
                Some("render_copy"),
                || Box::new(Copy),
                cx,
            ),
            go(
                "Select all",
                None,
                Some("select_all"),
                || Box::new(SelectAll),
                cx,
            ),
            Entry::Separator,
            go(
                "Find…",
                Some(Icon::Search),
                Some("find"),
                || Box::new(Find),
                cx,
            ),
            Entry::Separator,
            go(
                "Show code",
                Some(Icon::Code),
                None,
                || Box::new(ShowCode),
                cx,
            ),
            go(
                "Split code and render",
                Some(Icon::Columns),
                Some("show_split"),
                || Box::new(ShowSplit),
                cx,
            ),
            go(
                "Export as HTML…",
                Some(Icon::Download),
                None,
                || Box::new(ExportHtml),
                cx,
            ),
            go(
                "Print…",
                Some(Icon::Printer),
                Some("print"),
                || Box::new(PrintDocument),
                cx,
            ),
        ]);
        menu::open(self, pos, entries, window, cx);
    }

    // ---- the tour --------------------------------------------------------

    pub fn start_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A made-up document in a tab of its own: nothing of yours is touched.
        let doc = cx.new(|_| {
            let mut d = Doc::draft(Kind::Markdown, "moon-tour".into(), TOUR_DOC);
            d.title = Some("Moon tour".into());
            d.discard_on_close = true;
            d.text.history_mut().mark_saved();
            d
        });
        self.add_tab(doc, window, cx);
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.view = View::Render;
        }
        let steps: Vec<(&'static str, &'static str, Option<&'static str>, u64)> = vec![
            (
                "This is Moon",
                "Markdown, HTML and text, as cards over your theme's picture.",
                None,
                3200,
            ),
            (
                "Code view",
                "The source, with colour, cursors and wrap.",
                Some("toggle_view"),
                2800,
            ),
            (
                "Split view",
                "Code and render side by side, scrolling together.",
                Some("show_split"),
                3200,
            ),
            (
                "The outline",
                "Every heading, the one you're reading marked.",
                Some("toggle_outline"),
                2800,
            ),
            (
                "Everything else",
                "Commands, documents and themes, one keystroke away.",
                Some("command_palette"),
                3200,
            ),
            (
                "Your library",
                "Pins, drafts in progress, recent files and folders.",
                Some("toggle_sidebar"),
                3200,
            ),
            (
                "That's it",
                "Close this tab when you're done; it was never saved.",
                None,
                3000,
            ),
        ];
        let n = steps.len();
        let task = cx.spawn_in(window, async move |this, cx| {
            for (i, (title, detail, action, ms)) in steps.into_iter().enumerate() {
                let ok = this.update_in(cx, |this, window, cx| {
                    if this.palette.is_some() {
                        this.palette = None;
                    }
                    if let Some(t) = this.tour.as_mut() {
                        t.caption = title.into();
                        t.detail = detail.into();
                        t.step = i;
                    }
                    let a: Option<Box<dyn gpui::Action>> = match action {
                        Some("toggle_view") => Some(Box::new(ShowCode)),
                        Some("show_split") => Some(Box::new(ShowSplit)),
                        Some("toggle_outline") => (!this.outline_open)
                            .then(|| Box::new(ToggleOutline) as Box<dyn gpui::Action>),
                        Some("command_palette") => Some(Box::new(CommandPalette)),
                        Some("toggle_sidebar") => (!this.sidebar_open)
                            .then(|| Box::new(ToggleSidebar) as Box<dyn gpui::Action>),
                        _ => None,
                    };
                    if let Some(a) = a {
                        window.dispatch_action(a, cx);
                    }
                    cx.notify();
                    this.tour.is_some()
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                this.tour = None;
                AppState::update_settings(cx, |s| s.tour_seen = true);
                cx.notify();
            });
        });
        self.tour = Some(Tour {
            caption: "".into(),
            detail: "".into(),
            step: 0,
            steps: n,
            _task: task,
        });
        cx.notify();
    }

    pub fn render_tour(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.tour.as_ref()?;
        let p = ui::palette(cx);
        let dots = (0..t.steps).map(|i| {
            div().size(px(5.)).rounded(px(3.)).bg(if i <= t.step {
                p.accent
            } else {
                p.line_strong
            })
        });
        Some(
            div()
                .absolute()
                .bottom(px(44.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("tour-card")
                        .w(px(440.))
                        .p(px(14.))
                        .flex()
                        .gap(px(12.))
                        .rounded(px(12.))
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.accent_line)
                        .shadow(vec![gpui::BoxShadow {
                            color: p.shadow,
                            offset: gpui::point(px(0.), px(12.)),
                            blur_radius: px(32.),
                            spread_radius: px(0.),
                        }])
                        .child(icon(Icon::Moon, 18., p.accent))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .font_family(ui::display_font(cx))
                                        .text_size(px(17.))
                                        .text_color(p.fg)
                                        .child(t.caption.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(p.fg_muted)
                                        .child(t.detail.clone()),
                                )
                                .child(div().mt(px(6.)).flex().gap(px(5.)).children(dots)),
                        )
                        .child(
                            ui::button("tour-stop", "Stop", ui::ButtonKind::Ghost, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.tour = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }
}

const TOUR_DOC: &str = "---\ntitle: Moon tour\n---\n\n# Welcome to Moon\n\nMoon is the Univrs editor for **Markdown**, *HTML* and plain text. It draws your writing the way Orbit draws a terminal: a card floating over the theme's own picture.\n\n## What it does\n\n- [x] Code, render, or both side by side\n- [x] Real HTML, in your system's browser engine\n- [ ] Everything else, from the command palette\n\n> Unsaved work is never lost: drafts and edits wait in **In Progress**.\n\n```js\n// Code blocks are coloured too.\nconst moon = { orbit: true };\n```\n\n| Key | Does |\n|---|---|\n| Ctrl+E | Code or render |\n| Ctrl+\\\\ | Split |\n| Ctrl+Shift+P | Everything |\n";

#[allow(dead_code)]
fn _unused(_: &Library) {}
