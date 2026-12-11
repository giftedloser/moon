//! The command palette: one fuzzy list over commands, documents, themes
//! and the headings of the current document. Themes preview live as you
//! move through them; Escape puts yours back.

use super::Workspace;
use crate::{actions::*, files::Kind, library::Library, state::AppState};
use gpui::{
    div, prelude::*, px, Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, StyledText, Window,
};
use std::path::PathBuf;
use univrs_ui::{
    self as ui, icon,
    input::{InputEvent, TextInput},
    Icon,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Everything.
    All,
    /// Documents first (Ctrl+P).
    Files,
    /// The open tabs, for the title bar's overflow button.
    Tabs,
    /// Headings in this document.
    Headings,
    /// Themes.
    Themes,
    /// A line number.
    Line,
    /// Text in every document in your folders.
    Search,
}

#[derive(Clone)]
pub enum Item {
    Command {
        label: &'static str,
        icon: Icon,
        binding: Option<&'static str>,
        make: fn() -> Box<dyn Action>,
    },
    File {
        path: PathBuf,
        detail: String,
    },
    Draft {
        id: String,
        title: String,
        kind: Kind,
    },
    Tab {
        id: u64,
        title: String,
        detail: String,
    },
    Theme {
        name: String,
    },
    Heading {
        line: usize,
        level: u8,
        text: String,
    },
    /// A find-in-files hit.
    Hit(super::search::Hit),
}

impl Item {
    fn label(&self) -> String {
        match self {
            Item::Command { label, .. } => label.to_string(),
            Item::File { path, .. } => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Item::Draft { title, .. } => title.clone(),
            Item::Tab { title, .. } => title.clone(),
            Item::Theme { name } => name.clone(),
            Item::Heading { text, .. } => text.clone(),
            Item::Hit(h) => h.preview.clone(),
        }
    }
}

pub enum PaletteEvent {
    Run(Item),
    Dismissed,
}

pub struct Palette {
    pub input: Entity<TextInput>,
    mode: Mode,
    items: Vec<Item>,
    /// (item index, score, matched char indices)
    shown: Vec<(usize, i32, Vec<usize>)>,
    selected: usize,
    /// The first row in view, and how many rows fit.
    top: usize,
    rows_in_view: usize,
    focus: FocusHandle,
    /// Find in files: what to search, the search running, and its summary.
    source: Option<std::sync::Arc<super::search::Source>>,
    searching: Option<gpui::Task<()>>,
    summary: Option<String>,
    /// A theme is showing as a preview.
    previewing: bool,
    /// Find in files options.
    search_opts: super::search::Options,
    search_error: Option<String>,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Focusable for Palette {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

macro_rules! cmd {
    ($label:literal, $icon:ident, $binding:expr, $action:ident) => {
        Item::Command {
            label: $label,
            icon: Icon::$icon,
            binding: $binding,
            make: || Box::new($action),
        }
    };
}

pub fn commands() -> Vec<Item> {
    vec![
        cmd!("New Markdown", FileText, Some("new_markdown"), NewMarkdown),
        cmd!("New HTML page", FileCode, None, NewHtml),
        cmd!("New text file", Note, Some("new_text"), NewText),
        cmd!("Open Scratchpad", Note, None, OpenScratchpad),
        cmd!("Open file…", FolderOpen, Some("open_file"), OpenFile),
        cmd!("Open folder…", Folder, Some("open_folder"), OpenFolder),
        cmd!("Save", Save, Some("save"), Save),
        cmd!("Save as…", Save, Some("save_as"), SaveAs),
        cmd!("Save all", Save, Some("save_all"), SaveAll),
        cmd!("Revert to saved", Refresh, Some("reload"), Revert),
        cmd!("Close tab", Close, Some("close_tab"), CloseTab),
        cmd!(
            "Reopen closed tab",
            Refresh,
            Some("reopen_closed"),
            ReopenClosed
        ),
        cmd!("Toggle Code / Render", Eye, Some("toggle_view"), ToggleView),
        cmd!("Show code", Code, None, ShowCode),
        cmd!("Show render", Eye, None, ShowRender),
        cmd!(
            "Split code and render",
            Columns,
            Some("show_split"),
            ShowSplit
        ),
        cmd!(
            "Split right: new document",
            Columns,
            Some("split_right"),
            SplitRight
        ),
        cmd!(
            "Split down: new document",
            Columns,
            Some("split_down"),
            SplitDown
        ),
        cmd!(
            "Show the previous document beside",
            Columns,
            None,
            ShowBeside
        ),
        cmd!("Close this pane", Close, Some("close_pane"), ClosePane),
        cmd!(
            "Toggle sidebar",
            Sidebar,
            Some("toggle_sidebar"),
            ToggleSidebar
        ),
        cmd!(
            "Toggle outline",
            Outline,
            Some("toggle_outline"),
            ToggleOutline
        ),
        cmd!("Switch Docs / Text", Note, None, SwitchWorkspace),
        cmd!("Go to heading…", Hash, Some("go_to_heading"), GoToHeading),
        cmd!("Go to line…", Hash, Some("go_to_line"), GoToLine),
        cmd!("Find", Search, Some("find"), Find),
        cmd!("Find and replace", Search, Some("replace"), Replace),
        cmd!("Find in files…", Search, Some("find_in_files"), FindInFiles),
        cmd!("Sort lines", Wrap, Some("sort_lines"), SortLines),
        cmd!("Sort lines, descending", Wrap, None, SortLinesDescending),
        cmd!("Remove duplicate lines", Wrap, None, UniqueLines),
        cmd!("Reverse lines", Wrap, None, ReverseLines),
        cmd!("Join lines", Wrap, Some("join_lines"), JoinLines),
        cmd!(
            "Trim trailing whitespace",
            Wrap,
            None,
            TrimTrailingWhitespace
        ),
        cmd!("Upper case", Edit, Some("upper_case"), UpperCase),
        cmd!("Lower case", Edit, Some("lower_case"), LowerCase),
        cmd!("Title case", Edit, None, TitleCase),
        cmd!(
            "Toggle comment",
            Code,
            Some("toggle_comment"),
            ToggleComment
        ),
        cmd!(
            "Duplicate line",
            Copy,
            Some("duplicate_line"),
            DuplicateLine
        ),
        cmd!("Line endings: LF (macOS, Linux)", Wrap, None, LineEndingsLf),
        cmd!("Line endings: CRLF (Windows)", Wrap, None, LineEndingsCrlf),
        cmd!("Save as UTF-8", Save, None, SaveAsUtf8),
        cmd!("Pick a theme…", Palette, Some("pick_theme"), PickTheme),
        cmd!("Settings", Settings, Some("open_settings"), OpenSettings),
        cmd!("Toggle word wrap", Wrap, Some("toggle_wrap"), ToggleWrap),
        cmd!("Toggle minimap", Map, None, ToggleMinimap),
        cmd!("Toggle line numbers", Hash, None, ToggleLineNumbers),
        cmd!("Bigger text", Zoom, Some("zoom_in"), ZoomIn),
        cmd!("Smaller text", Zoom, Some("zoom_out"), ZoomOut),
        cmd!("Actual size", Zoom, Some("zoom_reset"), ZoomReset),
        cmd!("Pin / unpin this document", Pin, None, TogglePin),
        cmd!("Show in folder", External, None, RevealInFolder),
        cmd!("Copy path", Copy, None, CopyPath),
        cmd!("Export as HTML…", Download, None, ExportHtml),
        cmd!("Print…", Printer, None, PrintDocument),
        cmd!("Take the tour", Play, None, StartTour),
        cmd!(
            "Toggle full screen",
            Maximize,
            Some("toggle_full_screen"),
            ToggleFullScreen
        ),
        cmd!("Quit Moon", Close, Some("quit"), Quit),
    ]
}

impl Palette {
    pub fn new(mode: Mode, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = match mode {
            Mode::All => "Run a command, open a document or pick a theme…",
            Mode::Files => "Find a document…",
            Mode::Tabs => "Switch to an open tab…",
            Mode::Headings => "Go to a heading…",
            Mode::Themes => "Pick a theme…",
            Mode::Line => "Line number…",
            Mode::Search => "Search every document in your folders…",
        };
        let input = cx.new(|cx| TextInput::new(cx, placeholder));
        cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            if let InputEvent::Changed = ev {
                this.filter(cx);
            }
        })
        .detach();
        window.focus(&input.focus_handle(cx));
        let mut p = Self {
            input,
            mode,
            items,
            shown: Vec::new(),
            selected: 0,
            top: 0,
            rows_in_view: 12,
            focus: cx.focus_handle(),
            source: None,
            searching: None,
            summary: None,
            previewing: false,
            search_opts: Default::default(),
            search_error: None,
        };
        p.filter(cx);
        p
    }

    /// What Search mode looks through.
    pub fn set_source(&mut self, src: super::search::Source, cx: &mut Context<Self>) {
        self.source = Some(std::sync::Arc::new(src));
        self.filter(cx);
    }

    /// Search the folders for the field's text, off the UI thread, after a
    /// short pause in typing.
    fn search_files(&mut self, q: String, cx: &mut Context<Self>) {
        let Some(src) = self.source.clone() else {
            return;
        };
        self.items.clear();
        self.shown.clear();
        self.search_error = None;
        if q.chars().count() < 2 {
            self.searching = None;
            self.summary = None;
            cx.notify();
            return;
        }
        self.summary = Some("Searching…".into());
        let opts = self.search_opts;
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(140))
                .await;
            let found = cx
                .background_executor()
                .spawn(async move { super::search::search(&src, &q, opts) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let n = found.hits.len();
                this.search_error = found.error.clone();
                this.summary = Some(format!(
                    "{n}{} match{} in {} document{}",
                    if found.capped { "+" } else { "" },
                    if n == 1 { "" } else { "es" },
                    found.documents,
                    if found.documents == 1 { "" } else { "s" },
                ));
                this.shown = found
                    .hits
                    .iter()
                    .enumerate()
                    .map(|(i, h)| {
                        let a = h.preview[..h.in_preview.start].chars().count();
                        let b = a + h.preview[h.in_preview.clone()].chars().count();
                        (i, 0, (a..b).collect())
                    })
                    .collect();
                this.items = found.hits.into_iter().map(Item::Hit).collect();
                this.selected = 0;
                this.top = 0;
                this.searching = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let q = self.input.read(cx).text().trim().to_string();
        if self.mode == Mode::Search {
            self.search_files(q, cx);
            return;
        }
        if self.mode == Mode::Line {
            self.items = match q.parse::<usize>() {
                Ok(n) if n > 0 => vec![Item::Heading {
                    line: n - 1,
                    level: 1,
                    text: format!("Go to line {n}"),
                }],
                _ => vec![],
            };
            self.shown = (0..self.items.len()).map(|i| (i, 0, vec![])).collect();
            self.selected = 0;
            cx.notify();
            return;
        }
        let mut shown: Vec<(usize, i32, Vec<usize>)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                let text = match it {
                    Item::File { detail, .. } | Item::Tab { detail, .. } => {
                        format!("{} {detail}", it.label())
                    }
                    _ => it.label(),
                };
                let (score, idx) = univrs_core::fuzzy::score(&q, &text)?;
                // Matches in the name beat matches in the folder.
                let label_len = it.label().chars().count();
                let idx: Vec<usize> = idx.into_iter().filter(|&c| c < label_len).collect();
                Some((i, score, idx))
            })
            .collect();
        if !q.is_empty() {
            shown.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        self.shown = shown;
        self.selected = 0;
        self.top = 0;
        self.preview(cx);
        cx.notify();
    }

    /// Show the selected theme; moving off themes puts yours back.
    fn preview(&mut self, cx: &mut Context<Self>) {
        if let Some(Item::Theme { name }) = self.current() {
            let name = name.clone();
            AppState::preview_theme(cx, Some(&name));
            self.previewing = true;
        } else if std::mem::take(&mut self.previewing) {
            AppState::preview_theme(cx, None);
        }
    }

    fn current(&self) -> Option<&Item> {
        self.shown.get(self.selected).map(|(i, ..)| &self.items[*i])
    }

    fn step(&mut self, d: isize, cx: &mut Context<Self>) {
        let n = self.shown.len() as isize;
        if n == 0 {
            return;
        }
        self.selected = (self.selected as isize + d).rem_euclid(n) as usize;
        self.preview(cx);
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(it) = self.current().cloned() {
            cx.emit(PaletteEvent::Run(it));
        }
    }

    fn row(&self, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = ui::palette(cx);
        let (item_ix, _, matched) = &self.shown[ix];
        let item = &self.items[*item_ix];
        let selected = ix == self.selected;
        let label = item.label();
        // Highlight matched characters.
        let mut hl = Vec::new();
        for (ci, (bi, ch)) in label.char_indices().enumerate() {
            if matched.contains(&ci) {
                hl.push((
                    bi..bi + ch.len_utf8(),
                    HighlightStyle {
                        color: Some(p.accent),
                        ..Default::default()
                    },
                ));
            }
        }
        let (ic, detail, keys): (Icon, Option<String>, Option<String>) = match item {
            Item::Command { icon, binding, .. } => {
                (*icon, None, binding.and_then(|b| ui::host::shortcut(cx, b)))
            }
            Item::File { detail, path } => (
                match Kind::of(path) {
                    Some(Kind::Html) => Icon::FileCode,
                    Some(Kind::Text) => Icon::Note,
                    _ => Icon::FileText,
                },
                Some(detail.clone()),
                None,
            ),
            Item::Draft { kind, .. } => (
                match kind {
                    Kind::Html => Icon::FileCode,
                    Kind::Text => Icon::Note,
                    _ => Icon::FileText,
                },
                Some("not saved yet".into()),
                None,
            ),
            Item::Tab { detail, .. } => (Icon::FileText, Some(detail.clone()), None),
            Item::Theme { name } => (
                Icon::Palette,
                (cx.global::<AppState>().settings.theme == *name).then(|| "current".into()),
                None,
            ),
            Item::Heading { level, line, .. } => (
                Icon::Hash,
                Some(format!("h{level} · line {}", line + 1)),
                None,
            ),
            Item::Hit(h) => (
                match Kind::of(&h.path) {
                    Some(Kind::Html) => Icon::FileCode,
                    Some(Kind::Text) => Icon::Note,
                    _ => Icon::FileText,
                },
                Some(format!(
                    "{}:{}",
                    h.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    h.line + 1
                )),
                None,
            ),
        };
        let indent = match item {
            Item::Heading { level, .. } => (*level as f32 - 1.0) * 12.0,
            _ => 0.0,
        };
        let is_hit = matches!(item, Item::Hit(_));
        let swatch = match item {
            Item::Theme { name } => Some(swatch(&cx.global::<AppState>().themes.get(name))),
            _ => None,
        };
        // In the mixed list, say what each row is, except commands: most
        // of the list.
        let tag = (self.mode == Mode::All)
            .then_some(match item {
                Item::Command { .. } => None,
                Item::File { .. } => Some("Document"),
                Item::Draft { .. } => Some("Draft"),
                Item::Tab { .. } => Some("Tab"),
                Item::Theme { .. } => Some("Theme"),
                Item::Heading { .. } => Some("Heading"),
                Item::Hit(_) => None,
            })
            .flatten();
        div()
            .id(("pal-row", ix))
            .w_full()
            .h(px(30.))
            .px(px(10.))
            .pl(px(10. + indent))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |d| d.bg(p.accent_soft))
            .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != ix {
                    this.selected = ix;
                    this.preview(cx);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
            .child(icon(ic, 14., if selected { p.accent } else { p.fg_dim }))
            // A search hit's line gets the room; its file:line stays short.
            .child(
                div()
                    .when(!is_hit, |d| d.flex_none().max_w(px(260.)))
                    .when(is_hit, |d| d.flex_1().min_w_0())
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(p.fg)
                    .child(StyledText::new(label).with_highlights(hl)),
            )
            .child(
                div()
                    .when(!is_hit, |d| d.flex_1().min_w_0())
                    .when(is_hit, |d| d.flex_none().max_w(px(180.)))
                    .truncate()
                    .text_size(px(11.5))
                    .font_family(ui::mono_font(cx))
                    .text_color(p.fg_faint)
                    .children(detail),
            )
            .children(swatch)
            .when_some(keys, |d, k| d.child(ui::kbd(k, cx)))
            .when_some(tag, |d, t| {
                d.child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_right()
                        .text_size(px(11.))
                        .text_color(p.fg_faint)
                        .child(t),
                )
            })
            .into_any_element()
    }
}

/// A theme's colours in a strip, as Orbit's palette shows them.
fn swatch(t: &univrs_core::theme::Theme) -> gpui::Div {
    let c = |r: univrs_core::Rgb| ui::hsla(r);
    div()
        .flex()
        .flex_none()
        .h(px(14.))
        .rounded(px(3.))
        .overflow_hidden()
        .border_1()
        .border_color(c(t.ui.line_strong))
        .child(div().w(px(12.)).h_full().bg(c(t.terminal.background)))
        .child(div().w(px(8.)).h_full().bg(c(t.ui.accent)))
        .children(
            t.terminal.normal[1..7]
                .iter()
                .map(|col| div().w(px(5.)).h_full().bg(c(*col))),
        )
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ui::palette(cx);
        let count = self.shown.len();
        // As many rows as fit under the palette's place 60px from the top,
        // above its 44px search field and 28px footer, so the footer and
        // the selected row never fall off a short window.
        let fit = ((f32::from(window.viewport_size().height) - 60.0 - 44.0 - 28.0 - 8.0 - 24.0)
            / 30.0)
            .floor()
            .clamp(1.0, 12.0) as usize;
        self.rows_in_view = fit;
        self.top = self.top.min(count.saturating_sub(fit));
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + fit {
            self.top = self.selected + 1 - fit;
        }
        let start = self.top;
        let rows: Vec<_> = (start..(start + fit).min(count))
            .map(|i| self.row(i, cx))
            .collect();
        let title = match self.mode {
            Mode::All => None,
            Mode::Files => Some("Open"),
            Mode::Tabs => Some("Tabs"),
            Mode::Headings => Some("Headings"),
            Mode::Themes => Some("Themes"),
            Mode::Line => Some("Line"),
            Mode::Search => Some("Search"),
        };
        let verb = match self.current() {
            Some(Item::Command { .. }) | None => "run",
            Some(Item::File { .. }) | Some(Item::Draft { .. }) => "open",
            Some(Item::Tab { .. }) => "switch",
            Some(Item::Theme { .. }) => "apply",
            Some(Item::Heading { .. }) | Some(Item::Hit(_)) => "go",
        };
        let body = if count == 0 {
            let q = self.input.read(cx).text().trim().to_string();
            let (head, tip) = match self.mode {
                Mode::Line => (
                    "Type a line number".to_string(),
                    "Enter jumps there in whatever view the document shows.",
                ),
                Mode::Headings => (
                    if q.is_empty() {
                        "No headings here".to_string()
                    } else {
                        format!("Nothing matches “{q}”")
                    },
                    "Headings come from Markdown # lines and HTML h1 to h6.",
                ),
                Mode::Search if q.chars().count() < 2 => (
                    "Type to search your folders".to_string(),
                    "Every document in your folders and open tabs, unsaved edits included.",
                ),
                Mode::Search if self.searching.is_some() => (
                    "Searching…".to_string(),
                    "Every document in your folders and open tabs.",
                ),
                Mode::Search if self.search_error.is_some() => (
                    self.search_error.clone().unwrap_or_default(),
                    "The pattern isn't a valid regular expression.",
                ),
                Mode::Search => (
                    format!("Nothing matches “{q}”"),
                    "A capital letter makes the search match case, unless it's a regex.",
                ),
                Mode::Themes => (
                    format!("Nothing matches “{q}”"),
                    "Import Ghostty, iTerm2 or Alacritty themes in Settings, Themes.",
                ),
                _ => (
                    format!("Nothing matches “{q}”"),
                    "Open a folder to search everything in it.",
                ),
            };
            div()
                .h(px(118.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    ui::dot_matrix("palette-empty", ui::DotPattern::Ripple, 5, 22., p.fg_faint)
                        .active(false),
                )
                .child(div().text_size(px(12.5)).text_color(p.fg_muted).child(head))
                .child(div().text_size(px(11.5)).text_color(p.fg_faint).child(tip))
                .into_any_element()
        } else {
            div()
                .id("palette-rows")
                .py(px(4.))
                .flex()
                .flex_col()
                .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                    let dy = f32::from(ev.delta.pixel_delta(px(30.)).y);
                    let steps = (dy / 30.0).round() as isize;
                    if steps != 0 {
                        let max = this.shown.len().saturating_sub(this.rows_in_view);
                        this.top = (this.top as isize - steps).clamp(0, max as isize) as usize;
                        // The selection moves with the view, as in a list.
                        this.selected = this
                            .selected
                            .clamp(this.top, this.top + this.rows_in_view.saturating_sub(1));
                        this.preview(cx);
                        cx.notify();
                    }
                }))
                .children(rows)
                .into_any_element()
        };
        let hint = |k: &'static str, label: &'static str, cx: &App| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(ui::kbd(k, cx))
                .child(label)
        };
        let card = ui::modal_card(560., cx)
            .child(
                div()
                    .key_context("TextInput")
                    .h(px(44.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(p.line)
                    // The palette search icon is the largest icon in the app.
                    .child(icon(Icon::Search, 16., p.fg_dim))
                    .when_some(title, |d, t| {
                        d.child(
                            div()
                                .font_family(ui::display_font(cx))
                                .text_size(px(17.))
                                .text_color(p.fg_muted)
                                .child(t),
                        )
                    })
                    .child(div().flex_1().text_size(px(13.5)).child(self.input.clone()))
                    .when(self.mode == Mode::Search, |d| {
                        use crate::editor::find::chip;
                        let o = self.search_opts;
                        let toggle = |id: &'static str,
                                      label: &'static str,
                                      on: bool,
                                      tip: &'static str,
                                      which: u8,
                                      cx: &mut Context<Self>| {
                            chip(id, label, on, tip, cx).on_click(cx.listener(
                                move |this, _, w, cx| {
                                    w.focus(&this.input.focus_handle(cx));
                                    let o = &mut this.search_opts;
                                    match which {
                                        0 => o.case = !o.case,
                                        1 => o.word = !o.word,
                                        _ => o.regex = !o.regex,
                                    }
                                    this.filter(cx);
                                },
                            ))
                        };
                        d.child(toggle("fif-case", "Aa", o.case, "Match case", 0, cx))
                            .child(toggle("fif-word", "W", o.word, "Whole word", 1, cx))
                            .child(toggle(
                                "fif-regex",
                                ".*",
                                o.regex,
                                "Regular expression",
                                2,
                                cx,
                            ))
                    }),
            )
            .child(body)
            .child(
                div()
                    .h(px(28.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .border_t_1()
                    .border_color(p.line)
                    .bg(p.bg)
                    .text_size(px(11.))
                    .text_color(p.fg_faint)
                    .child(hint("↑↓", "navigate", cx))
                    .child(hint("↵", verb, cx))
                    .child(hint("esc", "close", cx))
                    .child(div().flex_1())
                    .child(self.summary.clone().unwrap_or_else(|| {
                        format!("{count} result{}", if count == 1 { "" } else { "s" })
                    })),
            );
        div()
            .id("palette-scrim")
            .key_context("Overlay Palette")
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .pt(px(60.))
            .bg(p.backdrop)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismissed)),
            )
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(PaletteEvent::Dismissed)))
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .child(ui::animate_in(
                div()
                    .id("palette-content")
                    .relative()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(card),
                "palette-in",
                160,
                |d, t| d.opacity(t).top(px(10.0 * (1.0 - t))),
            ))
    }
}

impl Workspace {
    /// Demo hook: type into whatever field is open (palette or find).
    pub fn demo_type(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.palette {
            let input = p.read(cx).input.clone();
            input.update(cx, |i, cx| i.set_text(text.to_string(), cx));
            return;
        }
        if let Some(r) = self
            .active_tab()
            .filter(|t| t.view == crate::settings::View::Render)
            .and_then(|t| t.render.clone())
        {
            if r.update(cx, |r, cx| r.demo_query(text, cx)) {
                return;
            }
        }
        if let Some(t) = self.active_tab() {
            let ed = t.editor.clone();
            ed.update(cx, |e, cx| e.edit(cx, |d| d.insert(text)));
        }
        let _ = window;
    }

    pub fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.palette_items(mode, cx);
        let pal = cx.new(|cx| Palette::new(mode, items, window, cx));
        cx.subscribe_in(
            &pal,
            window,
            |this, _, ev: &PaletteEvent, window, cx| match ev {
                PaletteEvent::Dismissed => {
                    AppState::preview_theme(cx, None);
                    this.palette = None;
                    this.focus_active(window, cx);
                    cx.notify();
                }
                PaletteEvent::Run(item) => {
                    // A theme previewed on the way here isn't what you chose.
                    if !matches!(item, Item::Theme { .. }) {
                        AppState::preview_theme(cx, None);
                    }
                    this.palette = None;
                    this.focus_active(window, cx);
                    this.run_item(item.clone(), window, cx);
                    cx.notify();
                }
            },
        )
        .detach();
        if mode == Mode::Search {
            let src = self.search_source(cx);
            pal.update(cx, |p, cx| p.set_source(src, cx));
        }
        self.palette = Some(pal);
        cx.notify();
    }

    /// Every document in the library's folders, and the open tabs' text.
    fn search_source(&self, cx: &App) -> super::search::Source {
        let lib = cx.global::<Library>();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for root in &lib.roots {
            if let Some(tree) = &root.tree {
                for f in tree.files() {
                    if crate::files::supported(&f.path) && seen.insert(f.path.clone()) {
                        files.push(f.path.clone());
                    }
                }
            }
        }
        for r in &lib.recent {
            if crate::files::supported(&r.path) && seen.insert(r.path.clone()) {
                files.push(r.path.clone());
            }
        }
        let open = self
            .tabs
            .iter()
            .filter_map(|t| {
                let d = t.doc.read(cx);
                d.path.clone().map(|p| (p, d.text.text().to_string()))
            })
            .collect();
        super::search::Source { files, open }
    }

    /// Open a find-in-files hit with the match selected.
    fn open_hit(&mut self, h: super::search::Hit, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path(&h.path, window, cx);
        let Some(t) = self.active_tab() else { return };
        if t.doc.read(cx).path.as_deref() != Some(h.path.as_path()) {
            return;
        }
        let editor = t.editor.clone();
        let buf = t.doc.read(cx).text.buffer();
        if h.line >= buf.line_count() {
            return;
        }
        let line_start = buf.line_start(h.line);
        let line = buf.slice(line_start..buf.line_end(h.line));
        let range = h.col..h.col + h.len;
        let matched = line.get(range.clone()) == h.preview.get(h.in_preview);
        let range = (line_start + range.start)..(line_start + range.end);
        // Results refer to source text, including Markdown or HTML markup.
        // A preview alone can't represent every match.
        if t.view == crate::settings::View::Render {
            self.set_view(crate::settings::View::Code, window, cx);
        }
        editor.update(cx, |e, cx| {
            if matched {
                e.show_match(range, cx);
            } else {
                e.go_to_line(h.line, cx);
            }
            e.reveal_line(h.line, cx);
        });
    }

    fn palette_items(&self, mode: Mode, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        let headings = || -> Vec<Item> {
            let Some(t) = self.active_tab() else {
                return vec![];
            };
            let text = t.doc.read(cx).text.text();
            let kind = t.doc.read(cx).kind;
            match kind {
                Kind::Markdown => {
                    crate::render::markdown::headings(&crate::render::markdown::parse(&text))
                        .into_iter()
                        .map(|h| Item::Heading {
                            line: h.line,
                            level: h.level,
                            text: h.text,
                        })
                        .collect()
                }
                Kind::Html => crate::workspace::outline::html_headings(&text)
                    .into_iter()
                    .map(|(line, level, text)| Item::Heading { line, level, text })
                    .collect(),
                Kind::Text => vec![],
            }
        };
        let files = || -> Vec<Item> {
            let lib = cx.global::<Library>();
            let mut seen = std::collections::HashSet::new();
            let mut v = Vec::new();
            let mut push = |path: &PathBuf, v: &mut Vec<Item>| {
                if seen.insert(path.clone()) && crate::files::supported(path) {
                    let detail = path
                        .parent()
                        .map(crate::workspace::titlebar::short_path)
                        .unwrap_or_default();
                    v.push(Item::File {
                        path: path.clone(),
                        detail,
                    });
                }
            };
            for r in &lib.recent {
                push(&r.path, &mut v);
            }
            for root in &lib.roots {
                if let Some(tree) = &root.tree {
                    for f in tree.files() {
                        push(&f.path, &mut v);
                    }
                }
            }
            for d in &lib.drafts {
                v.push(Item::Draft {
                    id: d.id.clone(),
                    title: d
                        .title
                        .clone()
                        .unwrap_or_else(|| crate::doc::content_title(&d.content, "Untitled")),
                    kind: d.kind,
                });
            }
            v
        };
        let themes = || -> Vec<Item> {
            cx.global::<AppState>()
                .themes
                .names()
                .into_iter()
                .map(|name| Item::Theme { name })
                .collect()
        };
        match mode {
            Mode::All => {
                items.extend(commands());
                items.extend(files());
                items.extend(themes());
            }
            Mode::Files => items.extend(files()),
            Mode::Tabs => items.extend(self.tabs.iter().map(|tab| {
                let doc = tab.doc.read(cx);
                Item::Tab {
                    id: tab.id,
                    title: doc.display_title(),
                    detail: doc
                        .folder()
                        .map(super::titlebar::short_path)
                        .unwrap_or_default(),
                }
            })),
            Mode::Headings => items.extend(headings()),
            Mode::Themes => items.extend(themes()),
            Mode::Line | Mode::Search => {}
        }
        items
    }

    fn run_item(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            Item::Command { make, .. } => window.dispatch_action(make(), cx),
            Item::File { path, .. } => self.open_path(&path, window, cx),
            Item::Draft { id, .. } => self.open_draft(&id, window, cx),
            Item::Tab { id, .. } => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.activate(i, window, cx);
                }
            }
            Item::Theme { name } => AppState::update_settings(cx, |s| {
                s.theme = name;
            }),
            Item::Heading { line, .. } => self.go_to_source_line(line, window, cx),
            Item::Hit(h) => self.open_hit(h, window, cx),
        }
    }

    /// Jump the active document to a line in whatever view it shows.
    pub fn go_to_source_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab() else { return };
        let (editor, render) = (t.editor.clone(), t.render.clone());
        editor.update(cx, |e, cx| {
            e.go_to_line(line, cx);
            e.reveal_line(line, cx);
        });
        if let Some(r) = render {
            r.update(cx, |r, cx| r.set_top_line(line as f32, cx));
        }
        self.focus_active(window, cx);
    }
}
