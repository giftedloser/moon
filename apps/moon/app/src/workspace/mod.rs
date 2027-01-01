//! The window: titlebar with tabs, documents floating as cards over the
//! theme's backdrop, the sidebar, the status bar, and the overlays (command
//! palette, settings, dialogs, menus).

pub mod app_menu;
pub mod backdrop;
pub mod card;
pub mod dialog;
pub mod docs;
pub mod extras;
pub mod hole;
pub mod outline;
pub mod palette;
pub mod panes;
pub mod persist;
pub mod search;
pub mod settings_view;
pub mod sidebar;
pub mod statusbar;
pub mod titlebar;
pub mod watch;

use crate::{
    actions::*,
    doc::{self, Doc, DocEvent},
    editor::{EditorEvent, EditorView},
    files::{self, Kind},
    render::{
        html::{HtmlEvent, HtmlView},
        view::{RenderEvent, RenderView},
    },
    settings::View,
    state::AppState,
};
use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, Subscription, Window,
};
use std::path::{Path, PathBuf};
use univrs_ui::{
    self as ui,
    menu::{ContextMenu, MenuHost},
};

/// One open document in a tab.
pub struct Tab {
    pub id: u64,
    pub doc: Entity<Doc>,
    pub view: View,
    pub editor: Entity<EditorView>,
    pub render: Option<Entity<RenderView>>,
    pub html: Option<Entity<HtmlView>>,
    /// The document's own events (saving the session after edits).
    _subs: Vec<Subscription>,
    /// The views' events (split-view scroll sync, links), rebuilt with them.
    _view_subs: Vec<Subscription>,
}

pub struct Workspace {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub focus: FocusHandle,
    pub context_menu: Option<ContextMenu<Workspace>>,
    /// Alt went down here and nothing else has happened since.
    alt_alone: bool,
    /// A short message at the bottom (saved, errors).
    pub toast: Option<(String, bool, std::time::Instant)>,
    /// Recently closed files, newest last (Ctrl+Shift+T).
    pub(crate) closed: Vec<PathBuf>,
    pub dialog: Option<dialog::Dialog>,
    pub sidebar_open: bool,
    pub outline_open: bool,
    heading_cache: outline::HeadingCache,
    pub settings: settings_view::SettingsState,
    pub settings_focus: FocusHandle,
    /// The pane grid, when two documents or more are on screen.
    pub split: Option<panes::Pane>,
    /// A divider being dragged: its split's path and its index there.
    pub divider_drag: Option<(Vec<usize>, usize)>,
    /// Where each split (by path) was last drawn, for dragging dividers.
    pub split_bounds: std::collections::HashMap<
        Vec<usize>,
        std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    >,
    pub previous_tab: Option<u64>,
    pub tour: Option<extras::Tour>,
    pub palette: Option<Entity<palette::Palette>>,
    pub sidebar: sidebar::SidebarState,
    save_task: Option<gpui::Task<()>>,
    /// When the session save now waiting was first asked for.
    save_pending: Option<std::time::Instant>,
    /// Where the window is, for the session.
    window: Option<crate::library::SavedBounds>,
    /// Startup problems (unreadable library, bad settings), shown again
    /// after the session restore clears its own messages.
    startup_toast: Option<(String, bool)>,
    watch: watch::Watch,
    /// The folder rescan waiting to run, and when the last one ran.
    rescan_task: Option<gpui::Task<()>>,
    last_rescan: Option<std::time::Instant>,
    pub backdrops: std::collections::HashMap<u64, backdrop::Backdrop>,
    /// Backdrop pictures shared by every card.
    pub pictures: backdrop::Pictures,
    /// Pictures of closed cards, freed from the GPU atlas on the next frame.
    pub orphaned_images: Vec<std::sync::Arc<gpui::RenderImage>>,
    /// The autosave waiting for typing to pause, and whether one is writing.
    autosave_task: Option<gpui::Task<()>>,
    pub(crate) autosaving: bool,
    /// The window's background as last set (translucency, blur).
    background: Option<gpui::WindowBackgroundAppearance>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl MenuHost for Workspace {
    fn menu_slot(&mut self) -> &mut Option<ContextMenu<Self>> {
        &mut self.context_menu
    }
    fn menu_ref(&self) -> Option<&ContextMenu<Self>> {
        self.context_menu.as_ref()
    }
    fn menu_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active(window, cx);
    }
}

/// Where a window is: its restored place, and whether it is maximized.
fn saved_bounds(window: &Window) -> crate::library::SavedBounds {
    let state = window.window_bounds();
    let b = state.get_bounds();
    crate::library::SavedBounds {
        bounds: [
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height),
        ],
        maximized: matches!(state, gpui::WindowBounds::Maximized(_)),
    }
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Remembered with the session, so Moon reopens where it was left.
        cx.observe_window_bounds(window, |ws, window, cx| {
            ws.window = Some(saved_bounds(window));
            ws.schedule_save(cx);
        })
        .detach();
        // Alt held while switching windows isn't a press of Alt.
        cx.observe_window_activation(window, |ws, _, _| ws.alt_alone = false)
            .detach();
        univrs_ui::keys::intercept(window, cx, Self::record_key).detach();
        let mut ws = Self {
            window: Some(saved_bounds(window)),
            tabs: Vec::new(),
            active: 0,
            focus: cx.focus_handle(),
            context_menu: None,
            alt_alone: false,
            toast: None,
            closed: Vec::new(),
            dialog: None,
            sidebar_open: cx.global::<AppState>().settings.sidebar_open,
            heading_cache: Default::default(),
            outline_open: cx.global::<AppState>().settings.outline_open,
            settings: Default::default(),
            settings_focus: cx.focus_handle(),
            split: None,
            divider_drag: None,
            split_bounds: Default::default(),
            previous_tab: None,
            tour: None,
            palette: None,
            sidebar: sidebar::SidebarState::new(cx),
            save_task: None,
            save_pending: None,
            startup_toast: None,
            watch: watch::Watch::start(cx),
            rescan_task: None,
            last_rescan: None,
            backdrops: Default::default(),
            pictures: Default::default(),
            orphaned_images: Vec::new(),
            autosave_task: None,
            autosaving: false,
            background: None,
        };
        ws.show_startup_problems(cx);
        ws
    }

    /// Something drawn over the cards (menus, palette, dialogs).
    pub fn overlay_open(&self) -> bool {
        self.context_menu.is_some()
            || self.dialog.is_some()
            || self.palette.is_some()
            || self.settings.open
    }

    /// Open Moon's settings file as a text document.
    pub fn open_toml(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match std::fs::read(path) {
            Ok(bytes) => {
                let canon = files::canonical(path).unwrap_or(path.to_path_buf());
                let mtime = files::modified(&canon);
                let doc = cx.new(|_| {
                    let mut d = Doc::from_file(canon.clone(), &bytes, mtime);
                    d.kind = Kind::Text;
                    d.syntax.set_kind(Kind::Text);
                    d
                });
                self.add_tab(doc, window, cx);
            }
            Err(e) => self.notify_toast(e.to_string(), true, cx),
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn active_doc(&self) -> Option<Entity<Doc>> {
        self.active_tab().map(|t| t.doc.clone())
    }

    /// Focus what the active card shows: the editor in Code and Split,
    /// the rendered view in Render.
    pub fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab() else {
            window.focus(&self.focus);
            return;
        };
        let handle = match t.view {
            View::Render => t
                .render
                .as_ref()
                .map(|r| r.read(cx).focus.clone())
                .or_else(|| t.html.as_ref().map(|h| h.read(cx).focus.clone()))
                .unwrap_or_else(|| t.editor.read(cx).focus.clone()),
            _ => t.editor.read(cx).focus.clone(),
        };
        window.focus(&handle);
    }

    pub fn notify_toast(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        let at = std::time::Instant::now();
        self.toast = Some((text.into(), error, at));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(statusbar::toast_ms(error)))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.2 == at) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- opening ---------------------------------------------------------

    fn add_tab(&mut self, doc: Entity<Doc>, window: &mut Window, cx: &mut Context<Self>) {
        let kind = doc.read(cx).kind;
        let editor = cx.new(|cx| EditorView::new(doc.clone(), cx));
        let id = doc::next_id();
        let (render, html, view_subs) = Self::kind_views(id, &doc, &editor, window, cx);
        let menu_sub = cx.subscribe_in(&editor, window, |this, _, ev: &EditorEvent, w, cx| {
            if let EditorEvent::ContextMenu(pos, hit) = ev {
                this.editor_menu(*pos, hit.clone(), w, cx);
            }
        });
        let subs = vec![
            cx.subscribe_in(
                &doc,
                window,
                |this, _, ev: &DocEvent, window, cx| match ev {
                    DocEvent::Edited => {
                        this.schedule_save(cx);
                        this.schedule_autosave(window, cx);
                        cx.notify()
                    }
                    DocEvent::Meta => cx.notify(),
                },
            ),
            menu_sub,
        ];
        let default_view = cx.global::<AppState>().settings.default_view;
        // Text opens in the editor; its reading view is a click away.
        let view = if kind == Kind::Text {
            View::Code
        } else {
            default_view
        };
        let at = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(
            at,
            Tab {
                id,
                doc,
                view,
                editor,
                render,
                html,
                _subs: subs,
                _view_subs: view_subs,
            },
        );
        self.active = at;
        self.focus_active(window, cx);
        self.sync_watches(cx);
        cx.notify();
    }

    /// A document's kind changed (Save As under another extension): give
    /// its tabs the rendered view the new kind needs.
    pub fn rebuild_kind_views(
        &mut self,
        doc: &Entity<Doc>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_html = doc.read(cx).kind == Kind::Html;
        for ix in 0..self.tabs.len() {
            let t = &self.tabs[ix];
            if t.doc != *doc || t.html.is_some() == is_html {
                continue;
            }
            let (id, editor) = (t.id, t.editor.clone());
            // The old page leaves the window before it goes.
            if let Some(h) = &t.html {
                h.update(cx, |h, _| h.hide());
            }
            let (render, html, subs) = Self::kind_views(id, doc, &editor, window, cx);
            let t = &mut self.tabs[ix];
            t.render = render;
            t.html = html;
            t._view_subs = subs;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// The views a document's kind needs beside its editor (a rendered
    /// view, or the HTML page), and the subscriptions that keep them in
    /// step with the editor and the workspace.
    #[allow(clippy::type_complexity)]
    fn kind_views(
        id: u64,
        doc: &Entity<Doc>,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Option<Entity<RenderView>>,
        Option<Entity<HtmlView>>,
        Vec<Subscription>,
    ) {
        let kind = doc.read(cx).kind;
        let render = (kind != Kind::Html).then(|| cx.new(|cx| RenderView::new(doc.clone(), cx)));
        let html = (kind == Kind::Html).then(|| cx.new(|cx| HtmlView::new(doc.clone(), cx)));
        let editor = editor.clone();
        let mut subs = Vec::new();
        // Split view: code and render scroll together, whichever you move.
        if let Some(r) = render.clone() {
            subs.push(
                cx.subscribe(&editor, move |this, ed, ev: &EditorEvent, cx| {
                    if !matches!(ev, EditorEvent::Scrolled) {
                        return;
                    }
                    if this
                        .tabs
                        .iter()
                        .any(|t| t.id == id && t.view == View::Split)
                    {
                        let line = ed.read(cx).top_line(cx);
                        r.update(cx, |r, cx| r.set_top_line(line, cx));
                    }
                }),
            );
        }
        if let Some(r) = render.clone() {
            let ed = editor.clone();
            subs.push(
                cx.subscribe_in(
                    &r,
                    window,
                    move |this, _, ev: &RenderEvent, window, cx| match ev {
                        RenderEvent::Scrolled(line) => {
                            if this
                                .tabs
                                .iter()
                                .any(|t| t.id == id && t.view == View::Split)
                            {
                                ed.update(cx, |e, cx| e.set_top_line(*line, cx));
                            }
                        }
                        RenderEvent::OpenLink(url) => this.open_link(id, url, window, cx),
                        RenderEvent::ContextMenu(pos, hit) => {
                            this.render_menu(*pos, hit.clone(), window, cx)
                        }
                    },
                ),
            );
        }
        if let Some(h) = html.clone() {
            let ed = editor.clone();
            subs.push(cx.subscribe(&h, move |this, _, ev: &HtmlEvent, cx| {
                let HtmlEvent::Scrolled(f) = ev else {
                    // Trust changed: the library remembers it.
                    this.schedule_save(cx);
                    return;
                };
                if this
                    .tabs
                    .iter()
                    .any(|t| t.id == id && t.view == View::Split)
                {
                    ed.update(cx, |e, cx| e.set_fraction(*f, cx));
                }
            }));
            let h2 = h.clone();
            subs.push(
                cx.subscribe(&editor, move |this, ed, ev: &EditorEvent, cx| {
                    if !matches!(ev, EditorEvent::Scrolled) {
                        return;
                    }
                    if this
                        .tabs
                        .iter()
                        .any(|t| t.id == id && t.view == View::Split)
                    {
                        let f = ed.read(cx).fraction();
                        h2.read(cx).scroll_to_fraction(f);
                    }
                }),
            );
        }
        (render, html, subs)
    }

    /// Show what went wrong loading Moon's files and settings, once.
    fn show_startup_problems(&mut self, cx: &mut Context<Self>) {
        if crate::still() {
            return;
        }
        let mut problems = std::mem::take(&mut cx.global_mut::<crate::library::Library>().problems);
        problems.append(&mut cx.global_mut::<AppState>().problems);
        if !problems.is_empty() {
            let text = problems.join("; ");
            self.startup_toast = Some((text.clone(), true));
            self.notify_toast(text, true, cx);
        }
    }

    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            if ix != self.active {
                self.previous_tab = self.active_tab().map(|t| t.id);
            }
            self.active = ix;
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// A link clicked in a rendered document.
    pub fn open_link(
        &mut self,
        tab_id: u64,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:")
        {
            cx.open_url(url);
            return;
        }
        let folder = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.doc.read(cx).folder().map(|f| f.to_path_buf()));
        let Some(folder) = folder else { return };
        let (path, anchor) = match url.split_once('#') {
            Some((p, a)) => (p, Some(a.to_string())),
            None => (url, None),
        };
        // A document's links reach other documents beside it or below it,
        // never anything above its folder, and never a program: a link is
        // content, and content doesn't get to run things.
        let rel = crate::render::serve::decode(path);
        let rel_path = Path::new(&rel);
        if rel.is_empty()
            || rel_path.is_absolute()
            || rel.starts_with("\\\\")
            || rel.contains(':')
            || rel_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            self.notify_toast(
                "Moon only follows links to documents beside this one",
                true,
                cx,
            );
            return;
        }
        let (Ok(canon_folder), Ok(target)) = (
            files::canonical(&folder),
            files::canonical(&folder.join(rel_path)),
        ) else {
            self.notify_toast(format!("Can't find {rel}"), true, cx);
            return;
        };
        if !target.starts_with(&canon_folder) || !target.is_file() || !files::supported(&target) {
            self.notify_toast("Moon opens linked .md, .html and .txt documents", true, cx);
            return;
        }
        self.open_path(&target, window, cx);
        if let (Some(a), Some(t)) = (anchor, self.active_tab()) {
            if let Some(r) = t.render.clone() {
                r.update(cx, |r, cx| {
                    r.go_to_anchor(&a, cx);
                });
            }
        }
    }

    pub fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        let kind = t.doc.read(cx).kind;
        t.view = if kind.renders() { view } else { View::Code };
        self.focus_active(window, cx);
        cx.notify();
    }

    fn cycle_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab() else { return };
        let next = match t.view {
            View::Code => View::Render,
            View::Render => View::Code,
            View::Split => View::Render,
        };
        self.set_view(next, window, cx);
    }

    fn step_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        if n == 0 {
            return;
        }
        let ix = (self.active as isize + delta).rem_euclid(n) as usize;
        self.activate(ix, window, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::editor::element::trace() {
            eprintln!("moon-ws-render {:?}", std::time::Instant::now());
        }
        // The browser engine is a window of its own and draws over
        // everything: hide it whenever its card isn't what you see.
        let overlay = self.overlay_open();
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(h) = &t.html {
                if i != self.active || t.view == View::Code || overlay {
                    h.update(cx, |h, _| h.hide());
                }
            }
        }
        // The window is see-through where a page shows. With no page to
        // show this frame (its tab closed, another tab active, an
        // overlay), nothing may stay see-through: the page paints its
        // hole again when it is drawn.
        // Translucent and blurred, as Settings, Layout asks. The window is
        // always see-through underneath (the HTML page shows through it), so
        // translucency is in the colours; blur is the window's.
        let want_bg = {
            let s = &cx.global::<AppState>().settings;
            if s.background_opacity < 0.999 && s.background_blur {
                gpui::WindowBackgroundAppearance::Blurred
            } else {
                gpui::WindowBackgroundAppearance::Transparent
            }
        };
        if self.background != Some(want_bg) {
            window.set_background_appearance(want_bg);
            self.background = Some(want_bg);
        }
        let page_showing = !overlay
            && self
                .active_tab()
                .is_some_and(|t| t.html.is_some() && t.view != View::Code);
        if !page_showing {
            hole::set(None);
        }
        let p = ui::palette(cx);
        let body = card::render_body(self, window, cx);
        let titlebar = titlebar::render(self, window, cx);
        let status = statusbar::render(self, window, cx);
        let toast = statusbar::render_toast(self, window, cx);
        let menu = univrs_ui::menu::render(self, window, cx);
        let dialog = self.render_dialog(cx);
        let settings = settings_view::render(self, window, cx);
        let tour = self.render_tour(cx);
        div()
            .id("workspace")
            .key_context("Workspace")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .text_color(p.fg)
            .font_family(ui::ui_font(cx))
            .text_size(px(cx.global::<AppState>().settings.ui_font_size))
            .on_action(cx.listener(|this, _: &Quit, w, cx| this.request_close(w, cx)))
            .on_action(cx.listener(|this, _: &OpenFile, w, cx| this.prompt_open(false, w, cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, w, cx| this.prompt_open(true, w, cx)))
            .on_action(cx.listener(|this, _: &NewText, w, cx| this.new_draft(Kind::Text, w, cx)))
            .on_action(cx.listener(|this, _: &OpenScratchpad, w, cx| this.open_scratchpad(w, cx)))
            .on_action(
                cx.listener(|this, _: &NewMarkdown, w, cx| this.new_draft(Kind::Markdown, w, cx)),
            )
            .on_action(cx.listener(|this, _: &NewHtml, w, cx| this.new_draft(Kind::Html, w, cx)))
            .on_action(cx.listener(|this, _: &Save, w, cx| this.save(false, w, cx)))
            .on_action(cx.listener(|this, _: &SaveAs, w, cx| this.save(true, w, cx)))
            .on_action(cx.listener(|this, _: &SaveAll, w, cx| this.save_all(w, cx)))
            .on_action(cx.listener(|this, _: &AppMenu, w, cx| this.app_menu_key(w, cx)))
            .on_action(cx.listener(|this, _: &AppMenuAlt, w, cx| {
                if std::mem::take(&mut this.alt_alone) {
                    this.app_menu_key(w, cx)
                }
            }))
            .on_modifiers_changed(cx.listener(|this, ev: &gpui::ModifiersChangedEvent, _, _| {
                this.alt_alone = ev.modifiers.alt && ev.modifiers.number_of_modifiers() == 1;
            }))
            // Alt with a click is the editor's.
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.alt_alone = false))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                let a = this.active;
                this.close_tab(a, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ReopenClosed, w, cx| {
                if let Some(p) = this.closed.pop() {
                    this.open_path(&p, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, w, cx| this.step_tab(1, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, w, cx| this.step_tab(-1, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab1, w, cx| this.activate(0, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, w, cx| this.activate(1, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, w, cx| this.activate(2, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, w, cx| this.activate(3, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, w, cx| this.activate(4, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, w, cx| this.activate(5, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, w, cx| this.activate(6, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, w, cx| this.activate(7, w, cx)))
            .on_action(cx.listener(|this, _: &SelectLastTab, w, cx| {
                let n = this.tabs.len();
                this.activate(n.saturating_sub(1), w, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleView, w, cx| this.cycle_view(w, cx)))
            .on_action(cx.listener(|this, _: &ShowCode, w, cx| this.set_view(View::Code, w, cx)))
            .on_action(
                cx.listener(|this, _: &ShowRender, w, cx| this.set_view(View::Render, w, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowSplit, w, cx| {
                let split = this.active_tab().is_some_and(|t| t.view == View::Split);
                this.set_view(if split { View::Render } else { View::Split }, w, cx)
            }))
            .on_action(cx.listener(|_, _: &ToggleWrap, _, cx| {
                AppState::update_settings(cx, |s| s.wrap = !s.wrap)
            }))
            .on_action(cx.listener(|_, _: &ToggleMinimap, _, cx| {
                AppState::update_settings(cx, |s| s.minimap = !s.minimap)
            }))
            .on_action(cx.listener(|_, _: &ToggleLineNumbers, _, cx| {
                AppState::update_settings(cx, |s| s.line_numbers = !s.line_numbers)
            }))
            .on_action(cx.listener(|_, _: &ZoomIn, _, cx| {
                AppState::update_settings(cx, |s| s.editor_font_size += 1.0)
            }))
            .on_action(cx.listener(|_, _: &ZoomOut, _, cx| {
                AppState::update_settings(cx, |s| s.editor_font_size -= 1.0)
            }))
            .on_action(cx.listener(|_, _: &ZoomReset, _, cx| {
                AppState::update_settings(cx, |s| s.editor_font_size = 14.0)
            }))
            .on_action(cx.listener(sidebar::toggle))
            .on_action(cx.listener(|this, _: &ExportHtml, w, cx| this.export_html(w, cx)))
            .on_action(cx.listener(|this, _: &PrintDocument, w, cx| this.print(w, cx)))
            .on_action(
                cx.listener(|this, _: &SplitRight, w, cx| this.split(extras::Axis::Right, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SplitDown, w, cx| this.split(extras::Axis::Down, w, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowBeside, w, cx| this.show_beside(w, cx)))
            .on_action(cx.listener(|this, _: &Split, w, cx| this.split_smart(w, cx)))
            .on_action(
                cx.listener(|this, _: &FocusNextPane, w, cx| this.focus_other_pane(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusPreviousPane, w, cx| this.focus_other_pane(-1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusLeft, w, cx| this.focus_dir(panes::Dir::Left, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusRight, w, cx| this.focus_dir(panes::Dir::Right, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusUp, w, cx| this.focus_dir(panes::Dir::Up, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusDown, w, cx| this.focus_dir(panes::Dir::Down, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResizeLeft, _, cx| this.resize_pane(panes::Dir::Left, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResizeRight, _, cx| this.resize_pane(panes::Dir::Right, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResizeUp, _, cx| this.resize_pane(panes::Dir::Up, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResizeDown, _, cx| this.resize_pane(panes::Dir::Down, cx)),
            )
            .on_action(cx.listener(|this, _: &ClosePane, w, cx| this.close_pane(w, cx)))
            .on_action(cx.listener(|this, _: &StartTour, w, cx| this.start_tour(w, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, w, cx| this.open_settings(w, cx)))
            .on_action(cx.listener(|this, _: &CommandPalette, w, cx| {
                this.open_palette(palette::Mode::All, w, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickOpen, w, cx| {
                this.open_palette(palette::Mode::Files, w, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToHeading, w, cx| {
                this.open_palette(palette::Mode::Headings, w, cx)
            }))
            .on_action(cx.listener(|this, _: &Replace, w, cx| {
                if this.active_tab().is_some_and(|t| t.view == View::Render) {
                    this.set_view(View::Code, w, cx);
                }
                if let Some(editor) = this.active_tab().map(|t| t.editor.clone()) {
                    editor.update(cx, |e, cx| e.open_find(true, w, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &LineEndingsLf, _, cx| {
                this.set_line_ending(moon_text::LineEnding::Lf, cx)
            }))
            .on_action(cx.listener(|this, _: &LineEndingsCrlf, _, cx| {
                this.set_line_ending(moon_text::LineEnding::Crlf, cx)
            }))
            .on_action(cx.listener(|this, _: &SaveAsUtf8, _, cx| this.save_as_utf8(cx)))
            .on_action(cx.listener(|this, _: &FindInFiles, w, cx| {
                this.open_palette(palette::Mode::Search, w, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToLine, w, cx| {
                this.open_palette(palette::Mode::Line, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PickTheme, w, cx| {
                this.open_palette(palette::Mode::Themes, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleOutline, w, cx| {
                if card::layout(this, w, cx, [this.sidebar_open, true])
                    .outline
                    .is_none()
                {
                    this.open_palette(palette::Mode::Headings, w, cx);
                    return;
                }
                this.outline_open = !this.outline_open;

                let open = this.outline_open;

                AppState::update_settings(cx, |s| s.outline_open = open);

                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Revert, w, cx| this.revert(w, cx)))
            .on_action(cx.listener(|this, _: &Reload, w, cx| this.revert(w, cx)))
            .on_action(cx.listener(|this, _: &SwitchWorkspace, _, cx| {
                let lib = cx.global_mut::<crate::library::Library>();

                lib.space = match lib.space {
                    crate::library::Space::Documents => crate::library::Space::Notes,

                    crate::library::Space::Notes => crate::library::Space::Documents,
                };

                this.schedule_save(cx);

                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &TogglePin, _, cx| {
                if let Some(d) = this.active_doc() {
                    let d = d.read(cx);

                    let pin = match (&d.path, &d.draft_id) {
                        (Some(p), _) => Some(crate::library::Pin::File { path: p.clone() }),

                        (None, Some(id)) => Some(crate::library::Pin::Draft { id: id.clone() }),

                        _ => None,
                    };

                    if let Some(pin) = pin {
                        cx.global_mut::<crate::library::Library>().toggle_pin(pin);

                        this.schedule_save(cx);

                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &RevealInFolder, _, cx| {
                if let Some(p) = this.active_doc().and_then(|d| d.read(cx).path.clone()) {
                    cx.reveal_path(&p);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| {
                if let Some(p) = this.active_doc().and_then(|d| d.read(cx).path.clone()) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(p.display().to_string()));
                }
            }))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, w, _| w.toggle_fullscreen()))
            // Files and folders dropped on the window open: files as tabs,
            // folders in the library.
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, w, cx| {
                for p in paths.paths() {
                    if p.is_dir() {
                        this.open_folder(p, w, cx);
                    } else {
                        this.open_path(p, w, cx);
                    }
                }
            }))
            .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(p.accent_soft))
            // Dragging a divider between panes.
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if this.divider_drag.is_some() {
                    if ev.pressed_button == Some(gpui::MouseButton::Left) {
                        this.drag_divider(ev.position, cx);
                    } else {
                        this.divider_drag = None;
                        this.schedule_save(cx);
                    }
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.divider_drag.take().is_some() {
                        this.schedule_save(cx);
                        cx.notify();
                    }
                }),
            )
            .on_action(cx.listener(|_, _: &Minimize, w, _| w.minimize_window()))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |b, _, window, _| {
                        hole::paint_around(b, window, |w| w.paint_quad(gpui::fill(b, p.bg)));
                    },
                )
                .absolute()
                .size_full(),
            )
            // The workspace's focus lives on an empty element, as Orbit's
            // does. On the root it would take every click, including one on
            // the title bar, and a click taken that way never starts a
            // window drag on Windows.
            .child(div().absolute().size_0().track_focus(&self.focus))
            .child(titlebar)
            .child(body)
            .children(status)
            .children(toast)
            .children(menu)
            .children(self.palette.clone())
            .children(tour)
            .children(settings)
            .children(dialog)
    }
}

/// Orbit's overlay frame: the window dimmed, the card centred (or near the
/// top), fading and sliding in. Clicking outside the card closes it.
pub fn overlay_frame(
    id: &'static str,
    top: bool,
    content: impl IntoElement,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let p = ui::palette(cx);
    div()
        .id(gpui::SharedString::from(format!("{id}-backdrop")))
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .when(top, |d| d.pt(px(60.)))
        .when(!top, |d| d.items_center())
        .bg(p.backdrop)
        .occlude()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|ws, _, w, cx| {
                if ws.settings.open {
                    ws.close_settings(w, cx);
                }
            }),
        )
        .child(ui::animate_in(
            div()
                .id(gpui::SharedString::from(format!("{id}-content")))
                .relative()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(content),
            gpui::SharedString::from(format!("{id}-in")),
            160,
            |d, t| d.opacity(t).top(px(10.0 * (1.0 - t))),
        ))
        .into_any_element()
}
