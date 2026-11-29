//! The sidebar: Pinned, In Progress, Recent and your folders, for either
//! documents (Markdown and HTML) or notes (text). Pins drag
//! into any order; removing anything only removes it from the sidebar.

use super::Workspace;
use crate::{
    actions::*,
    doc,
    files::{Entry, Kind},
    library::{Library, Pin, Space},
};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, Entity, MouseButton, MouseDownEvent,
    SharedString, Window,
};
use std::{collections::HashSet, path::PathBuf};
use univrs_ui::{
    self as ui, icon,
    input::{InputEvent, TextInput},
    menu::{self, Entry as MenuEntry},
    Icon,
};

pub const WIDTH: f32 = 288.0;

pub struct SidebarState {
    pub filter: Entity<TextInput>,
    /// Folders open in the tree.
    pub expanded: HashSet<PathBuf>,
}

impl SidebarState {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        let filter = cx.new(|cx| TextInput::new(cx, "Filter"));
        cx.subscribe(&filter, |_, _, ev: &InputEvent, cx| {
            if let InputEvent::Changed = ev {
                cx.notify();
            }
        })
        .detach();
        Self {
            filter,
            expanded: HashSet::new(),
        }
    }
}

/// A pin being dragged.
#[derive(Clone)]
struct PinDrag(Pin, SharedString);

struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ui::palette(cx);
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(p.panel_2)
            .border_1()
            .border_color(p.accent_line)
            .text_size(px(12.))
            .text_color(p.fg)
            .child(self.0.clone())
    }
}

fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Markdown => Icon::FileText,
        Kind::Html => Icon::FileCode,
        Kind::Text => Icon::Note,
    }
}

fn in_space(kind: Option<Kind>, space: Space) -> bool {
    match kind {
        Some(k) => Space::of(k) == space,
        None => true,
    }
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

impl Workspace {
    pub fn toggle_section(&mut self, name: &str, cx: &mut Context<Self>) {
        let lib = cx.global_mut::<Library>();
        if let Some(i) = lib.collapsed.iter().position(|c| c == name) {
            lib.collapsed.remove(i);
        } else {
            lib.collapsed.push(name.to_string());
        }
        self.schedule_save(cx);
        cx.notify();
    }

    fn row_menu(
        &mut self,
        target: RowTarget,
        pos: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entries: Vec<MenuEntry<Workspace>> = Vec::new();
        match target.clone() {
            RowTarget::File { path, removable } => {
                let pin = Pin::File { path: path.clone() };
                let pinned = cx.global::<Library>().is_pinned(&pin);
                let p1 = path.clone();
                entries.push(it(
                    "Open",
                    Some(Icon::FolderOpen),
                    None,
                    cx,
                    move |ws, w, cx| ws.open_path(&p1, w, cx),
                ));
                let p2 = pin.clone();
                entries.push(it(
                    if pinned { "Unpin" } else { "Pin" },
                    Some(Icon::Pin),
                    None,
                    cx,
                    move |ws, _, cx| {
                        cx.global_mut::<Library>().toggle_pin(p2.clone());
                        ws.schedule_save(cx);
                        cx.notify();
                    },
                ));
                let p3 = path.clone();
                entries.push(it(
                    reveal_label(),
                    Some(Icon::External),
                    None,
                    cx,
                    move |_, _, cx| cx.reveal_path(&p3),
                ));
                let p4 = path.clone();
                entries.push(it(
                    "Copy path",
                    Some(Icon::Copy),
                    None,
                    cx,
                    move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            p4.display().to_string(),
                        ))
                    },
                ));
                if cx.global::<Library>().recovery(&path).is_some() && !self.is_open(&path, cx) {
                    entries.push(MenuEntry::Separator);
                    let p5 = path.clone();
                    entries.push(it(
                        "Discard unsaved changes",
                        Some(Icon::Trash),
                        None,
                        cx,
                        move |ws, w, cx| ws.discard_recovery(p5.clone(), w, cx),
                    ));
                }
                if removable {
                    entries.push(MenuEntry::Separator);
                    let p6 = path.clone();
                    entries.push(it(
                        "Remove from sidebar",
                        Some(Icon::Close),
                        None,
                        cx,
                        move |ws, _, cx| {
                            cx.global_mut::<Library>().remove(&p6);
                            ws.schedule_save(cx);
                            cx.notify();
                        },
                    ));
                }
            }
            RowTarget::Folder { path, root } => {
                let pin = Pin::File { path: path.clone() };
                let pinned = cx.global::<Library>().is_pinned(&pin);
                let p2 = pin.clone();
                entries.push(it(
                    if pinned { "Unpin" } else { "Pin" },
                    Some(Icon::Pin),
                    None,
                    cx,
                    move |ws, _, cx| {
                        cx.global_mut::<Library>().toggle_pin(p2.clone());
                        ws.schedule_save(cx);
                        cx.notify();
                    },
                ));
                let p3 = path.clone();
                entries.push(it(
                    reveal_label(),
                    Some(Icon::External),
                    None,
                    cx,
                    move |_, _, cx| cx.reveal_path(&p3),
                ));
                entries.push(it("Refresh", Some(Icon::Refresh), None, cx, |ws, _, cx| {
                    ws.rescan(cx)
                }));
                if root {
                    entries.push(MenuEntry::Separator);
                    let p6 = path.clone();
                    entries.push(it(
                        "Remove from sidebar",
                        Some(Icon::Close),
                        None,
                        cx,
                        move |ws, _, cx| {
                            cx.global_mut::<Library>().remove(&p6);
                            ws.schedule_save(cx);
                            cx.notify();
                        },
                    ));
                }
            }
            RowTarget::Draft { id } => {
                let pin = Pin::Draft { id: id.clone() };
                let pinned = cx.global::<Library>().is_pinned(&pin);
                let i1 = id.clone();
                entries.push(it(
                    "Open",
                    Some(Icon::FolderOpen),
                    None,
                    cx,
                    move |ws, w, cx| ws.open_draft(&i1, w, cx),
                ));
                let p2 = pin.clone();
                entries.push(it(
                    if pinned { "Unpin" } else { "Pin" },
                    Some(Icon::Pin),
                    None,
                    cx,
                    move |ws, _, cx| {
                        cx.global_mut::<Library>().toggle_pin(p2.clone());
                        ws.schedule_save(cx);
                        cx.notify();
                    },
                ));
                let i2 = id.clone();
                entries.push(it(
                    "Save as…",
                    Some(Icon::Save),
                    None,
                    cx,
                    move |ws, w, cx| {
                        ws.open_draft(&i2, w, cx);
                        ws.save(true, w, cx);
                    },
                ));
                entries.push(MenuEntry::Separator);
                let i3 = id.clone();
                entries.push(it(
                    "Delete draft",
                    Some(Icon::Trash),
                    None,
                    cx,
                    move |ws, w, cx| ws.delete_draft(i3.clone(), w, cx),
                ));
            }
        }
        menu::open(self, pos, entries, window, cx);
    }

    fn is_open(&self, path: &std::path::Path, cx: &App) -> bool {
        self.tabs
            .iter()
            .any(|t| t.doc.read(cx).path.as_deref() == Some(path))
    }

    fn add_menu(
        &mut self,
        pos: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = vec![
            it(
                "Open file…",
                Some(Icon::FolderOpen),
                Some("open_file"),
                cx,
                |ws, w, cx| ws.prompt_open(false, w, cx),
            ),
            it(
                "Open folder…",
                Some(Icon::Folder),
                Some("open_folder"),
                cx,
                |ws, w, cx| ws.prompt_open(true, w, cx),
            ),
            MenuEntry::Separator,
            it(
                "New Markdown",
                Some(Icon::FileText),
                Some("new_markdown"),
                cx,
                |ws, w, cx| ws.new_draft(Kind::Markdown, w, cx),
            ),
            it("New HTML", Some(Icon::FileCode), None, cx, |ws, w, cx| {
                ws.new_draft(Kind::Html, w, cx)
            }),
            it(
                "New text file",
                Some(Icon::Note),
                Some("new_text"),
                cx,
                |ws, w, cx| ws.new_draft(Kind::Text, w, cx),
            ),
        ];
        menu::open(self, pos, entries, window, cx);
    }
}

/// A menu item on the workspace.
fn it(
    label: &'static str,
    icon: Option<Icon>,
    binding: Option<&str>,
    cx: &App,
    run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> MenuEntry<Workspace> {
    menu::item(label, icon, binding, cx, run)
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Show in Explorer"
    }
}

#[derive(Clone)]
enum RowTarget {
    File { path: PathBuf, removable: bool },
    Folder { path: PathBuf, root: bool },
    Draft { id: String },
}

struct Row {
    key: SharedString,
    label: SharedString,
    icon: Icon,
    depth: usize,
    unsaved: bool,
    active: bool,
    pin: Option<Pin>,
    target: RowTarget,
    open_folder: Option<bool>,
}

pub fn render(ws: &mut Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let filter = ws.sidebar.filter.read(cx).text().to_lowercase();
    let lib = cx.global::<Library>();
    let space = lib.space;
    let collapsed = lib.collapsed.clone();
    let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);

    // What's open and unsaved right now.
    let mut open_dirty: HashSet<PathBuf> = HashSet::new();
    let mut open_drafts: Vec<(String, String, Kind, bool)> = Vec::new();
    let active_path = ws.active_tab().and_then(|t| t.doc.read(cx).path.clone());
    let active_draft = ws
        .active_tab()
        .and_then(|t| t.doc.read(cx).draft_id.clone());
    for t in &ws.tabs {
        let d = t.doc.read(cx);
        if let Some(path) = &d.path {
            if d.is_dirty() {
                open_dirty.insert(path.clone());
            }
        }
        if let Some(id) = &d.draft_id {
            open_drafts.push((id.clone(), d.display_title(), d.kind, d.is_dirty()));
        }
    }

    let file_row = |path: &PathBuf, depth: usize, removable: bool| -> Row {
        let kind = crate::files::Kind::of(path).unwrap_or(Kind::Text);
        Row {
            key: SharedString::from(format!("f:{}", path.display())),
            label: file_name(path).into(),
            icon: kind_icon(kind),
            depth,
            unsaved: open_dirty.contains(path) || lib.recovery(path).is_some(),
            active: active_path.as_ref() == Some(path),
            pin: Some(Pin::File { path: path.clone() }),
            target: RowTarget::File {
                path: path.clone(),
                removable,
            },
            open_folder: None,
        }
    };
    let draft_row = |id: &str, title: String, kind: Kind| -> Row {
        Row {
            key: SharedString::from(format!("d:{id}")),
            label: title.into(),
            icon: kind_icon(kind),
            depth: 0,
            unsaved: true,
            active: active_draft.as_deref() == Some(id),
            pin: Some(Pin::Draft { id: id.to_string() }),
            target: RowTarget::Draft { id: id.to_string() },
            open_folder: None,
        }
    };

    // Pinned.
    let mut pinned: Vec<Row> = Vec::new();
    for pin in &lib.pins {
        match pin {
            Pin::File { path } => {
                let is_dir = path.is_dir();
                let kind = crate::files::Kind::of(path);
                if !is_dir && !in_space(kind, space) {
                    continue;
                }
                if is_dir {
                    let root_space = lib.roots.iter().find(|r| &r.path == path).map(|r| r.space);
                    if root_space.is_some_and(|s| s != space) {
                        continue;
                    }
                }
                if !matches(&file_name(path)) {
                    continue;
                }
                let mut r = file_row(path, 0, false);
                if is_dir {
                    r.icon = Icon::Folder;
                    r.target = RowTarget::Folder {
                        path: path.clone(),
                        root: false,
                    };
                    r.unsaved = false;
                }
                pinned.push(r);
            }
            Pin::Draft { id } => {
                let found = open_drafts
                    .iter()
                    .find(|d| &d.0 == id)
                    .map(|d| (d.1.clone(), d.2))
                    .or_else(|| {
                        lib.draft(id).map(|d| {
                            (
                                d.title.clone().unwrap_or_else(|| {
                                    doc::content_title(
                                        &d.content,
                                        &format!("Untitled.{}", d.kind.extension()),
                                    )
                                }),
                                d.kind,
                            )
                        })
                    });
                if let Some((title, kind)) = found {
                    if Space::of(kind) == space && matches(&title) {
                        pinned.push(draft_row(id, title, kind));
                    }
                }
            }
        }
    }

    // In Progress: drafts and files with unsaved edits.
    let mut progress: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (id, title, kind, _) in &open_drafts {
        if Space::of(*kind) == space && matches(title) && seen.insert(id.clone()) {
            progress.push(draft_row(id, title.clone(), *kind));
        }
    }
    for d in &lib.drafts {
        if seen.contains(&d.id) || Space::of(d.kind) != space {
            continue;
        }
        let title = d.title.clone().unwrap_or_else(|| {
            doc::content_title(&d.content, &format!("Untitled.{}", d.kind.extension()))
        });
        if matches(&title) {
            seen.insert(d.id.clone());
            progress.push(draft_row(&d.id, title, d.kind));
        }
    }
    let mut dirty_paths: Vec<PathBuf> = open_dirty.iter().cloned().collect();
    for r in &lib.recoveries {
        if !dirty_paths.contains(&r.path) {
            dirty_paths.push(r.path.clone());
        }
    }
    dirty_paths.sort();
    for path in &dirty_paths {
        if in_space(crate::files::Kind::of(path), space) && matches(&file_name(path)) {
            progress.push(file_row(path, 0, false));
        }
    }

    // Recent, in the order you used them.
    let mut recent: Vec<Row> = Vec::new();
    for r in lib.recent.iter() {
        if recent.len() >= 30 {
            break;
        }
        let path = &r.path;
        if path.is_dir() || !path.exists() {
            continue;
        }
        if !in_space(crate::files::Kind::of(path), space) || !matches(&file_name(path)) {
            continue;
        }
        recent.push(file_row(path, 0, true));
    }

    // Folders.
    let mut folders: Vec<Row> = Vec::new();
    for root in lib.roots.iter().filter(|r| r.is_dir && r.space == space) {
        let open = ws.sidebar.expanded.contains(&root.path) || !filter.is_empty();
        folders.push(Row {
            key: SharedString::from(format!("r:{}", root.path.display())),
            label: file_name(&root.path).into(),
            icon: if root.missing {
                Icon::Warning
            } else {
                Icon::Folder
            },
            depth: 0,
            unsaved: false,
            active: false,
            pin: Some(Pin::File {
                path: root.path.clone(),
            }),
            target: RowTarget::Folder {
                path: root.path.clone(),
                root: true,
            },
            open_folder: Some(open),
        });
        if let (true, Some(tree)) = (open, &root.tree) {
            walk(
                tree,
                1,
                &ws.sidebar.expanded,
                &filter,
                space,
                &mut folders,
                &file_row,
            );
        }
    }

    let total = pinned.len() + progress.len() + recent.len() + folders.len();
    let section =
        |ws_cx: &mut Context<Workspace>, name: &'static str, rows: Vec<Row>| -> AnyElement {
            let closed = collapsed.iter().any(|c| c == name);
            let mut col = div().flex().flex_col();
            col = col.child(
                ui::panel_section(
                    SharedString::from(format!("sec-{name}")),
                    name,
                    (!rows.is_empty()).then_some(rows.len()),
                    closed,
                    ws_cx,
                )
                .on_click(ws_cx.listener(move |ws, _, _, cx| ws.toggle_section(name, cx))),
            );
            if !closed {
                if rows.is_empty() {
                    col = col.child(
                        div()
                            .px(px(6.))
                            .py(px(3.))
                            .text_size(px(11.5))
                            .text_color(p.fg_faint)
                            .child(match name {
                                "Pinned" => "Pin a document to keep it here",
                                "In Progress" => "Drafts and unsaved edits",
                                "Recent" => "Nothing opened yet",
                                _ => "Open a folder to browse it",
                            }),
                    );
                }
                for r in rows {
                    col = col.child(row_el(r, name == "Pinned", ws_cx));
                }
            }
            col.into_any_element()
        };

    let pinned_el = section(cx, "Pinned", pinned);
    let progress_el = section(cx, "In Progress", progress);
    let recent_el = section(cx, "Recent", recent);
    let folders_el = section(cx, "Folders", folders);
    // Orbit's library switch: two full-width segments with icons.
    let segment = |id: &'static str, target: Space, i: Icon, label: &'static str| {
        let active = space == target;
        div()
            .id(id)
            .flex_1()
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(12.))
            .when(active, |d| {
                d.bg(p.panel_2)
                    .border_1()
                    .border_color(p.line_strong)
                    .text_color(p.fg)
                    .shadow(vec![gpui::BoxShadow {
                        color: p.shadow.opacity(0.5),
                        offset: gpui::point(px(0.), px(1.)),
                        blur_radius: px(3.),
                        spread_radius: px(0.),
                    }])
            })
            .when(!active, |d| {
                d.text_color(p.fg_dim).hover(|s| s.text_color(p.fg_muted))
            })
            .child(icon(i, 13., if active { p.accent } else { p.fg_dim }))
            .child(label)
            .on_click(move |_, _, cx| {
                cx.global_mut::<Library>().space = target;
                cx.refresh_windows();
            })
    };
    ui::panel_card(cx)
        .id("sidebar")
        .w_full()
        .h_full()
        .flex_none()
        .child(
            div()
                .px(px(12.))
                .pt(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .p(px(3.))
                        .flex()
                        .gap(px(3.))
                        .rounded(px(10.))
                        .bg(p.bg)
                        .child(segment(
                            "space-docs",
                            Space::Documents,
                            Icon::FileText,
                            "Docs",
                        ))
                        .child(segment("space-text", Space::Notes, Icon::Note, "Text")),
                )
                .child(
                    ui::icon_button("sb-add", Icon::Plus, false, cx)
                        .size(px(30.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.line)
                        .tooltip(ui::tip("Open or create", None))
                        .on_click(cx.listener(|ws, ev: &ClickEvent, w, cx| {
                            ws.add_menu(ev.position(), w, cx)
                        })),
                ),
        )
        .child(
            div().px(px(12.)).pt(px(10.)).pb(px(6.)).child(
                div()
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(9.))
                    .bg(p.bg)
                    .border_1()
                    .border_color(p.line)
                    .text_size(px(12.5))
                    .child(icon(Icon::Search, 13., p.fg_faint))
                    .child(div().flex_1().child(ws.sidebar.filter.clone()))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_family(ui::mono_font(cx))
                            .text_color(p.fg_faint)
                            .child(total.to_string()),
                    ),
            ),
        )
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .pb(px(10.))
                .child(pinned_el)
                .child(progress_el)
                .child(recent_el)
                .child(folders_el),
        )
        .into_any_element()
}

fn walk(
    e: &Entry,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    filter: &str,
    space: Space,
    out: &mut Vec<Row>,
    file_row: &dyn Fn(&PathBuf, usize, bool) -> Row,
) {
    let Some(children) = &e.children else { return };
    for c in children {
        if c.is_dir() {
            let has = c.files().iter().any(|f| {
                in_space(crate::files::Kind::of(&f.path), space)
                    && (filter.is_empty() || f.name.to_lowercase().contains(filter))
            });
            if !has {
                continue;
            }
            let open = expanded.contains(&c.path) || !filter.is_empty();
            out.push(Row {
                key: SharedString::from(format!("t:{}", c.path.display())),
                label: c.name.clone().into(),
                icon: Icon::Folder,
                depth,
                unsaved: false,
                active: false,
                pin: Some(Pin::File {
                    path: c.path.clone(),
                }),
                target: RowTarget::Folder {
                    path: c.path.clone(),
                    root: false,
                },
                open_folder: Some(open),
            });
            if open {
                walk(c, depth + 1, expanded, filter, space, out, file_row);
            }
        } else if in_space(crate::files::Kind::of(&c.path), space)
            && (filter.is_empty() || c.name.to_lowercase().contains(filter))
        {
            out.push(file_row(&c.path, depth, false));
        }
    }
}

fn row_el(r: Row, draggable: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let target = r.target.clone();
    let t_click = r.target.clone();
    let t_menu = r.target.clone();
    let pinned = r
        .pin
        .as_ref()
        .is_some_and(|pin| cx.global::<Library>().is_pinned(pin));
    let pin_for_button = r.pin.clone();
    let mut el = div()
        .id(r.key.clone())
        .group("row")
        .h(px(26.))
        .pl(px(10. + r.depth as f32 * 14.))
        .pr(px(6.))
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(12.5))
        .text_color(if r.active { p.fg } else { p.fg_muted })
        .when(r.active, |d| d.bg(p.accent_soft))
        .when(!r.active, |d| d.hover(|s| s.bg(p.hover)))
        .on_click(cx.listener(move |ws, _, w, cx| match &t_click {
            RowTarget::File { path, .. } => ws.open_path(path, w, cx),
            RowTarget::Draft { id } => ws.open_draft(id, w, cx),
            RowTarget::Folder { path, .. } => {
                if !ws.sidebar.expanded.remove(path) {
                    ws.sidebar.expanded.insert(path.clone());
                }
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ws, ev: &MouseDownEvent, w, cx| {
                ws.row_menu(t_menu.clone(), ev.position, w, cx)
            }),
        )
        .when_some(r.open_folder, |d, open| {
            d.child(icon(
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                10.,
                p.fg_faint,
            ))
        })
        .child(icon(
            r.icon,
            12.,
            if r.active { p.accent } else { p.fg_dim },
        ))
        .child(div().flex_1().min_w_0().truncate().child(r.label.clone()))
        .child(
            div()
                .flex_none()
                .w(px(18.))
                .h(px(18.))
                .relative()
                .items_center()
                .flex()
                .justify_center()
                .when(r.unsaved, |d| {
                    d.child(
                        div()
                            .group_hover("row", |s| s.opacity(0.))
                            .child(ui::status_dot(p.warn)),
                    )
                })
                .when_some(pin_for_button, |d, pin| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("pin-{}", r.key)))
                            .absolute()
                            .top_0()
                            .left_0()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .opacity(if pinned && !r.unsaved { 0.6 } else { 0. })
                            .group_hover("row", |s| s.opacity(1.))
                            .hover(|s| s.bg(p.hover))
                            .tooltip(ui::tip(if pinned { "Unpin" } else { "Pin" }, None))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                cx.stop_propagation();
                                cx.global_mut::<Library>().toggle_pin(pin.clone());
                                ws.schedule_save(cx);
                                cx.notify();
                            }))
                            .child(icon(
                                Icon::Pin,
                                11.,
                                if pinned { p.accent } else { p.fg_dim },
                            )),
                    )
                }),
        );
    if draggable {
        if let Some(pin) = r.pin.clone() {
            let label = r.label.clone();
            let me = pin.clone();
            el = el
                .on_drag(PinDrag(pin, label), |drag: &PinDrag, _, _, cx| {
                    let l = drag.1.clone();
                    cx.new(|_| Ghost(l))
                })
                .drag_over::<PinDrag>(move |s, _, _, _| s.border_t_2().border_color(p.accent))
                .on_drop(cx.listener(move |ws, drag: &PinDrag, _, cx| {
                    cx.global_mut::<Library>().move_pin(&drag.0, &me, false);
                    ws.schedule_save(cx);
                    cx.notify();
                }));
        }
    }
    let _ = target;
    el.into_any_element()
}

/// Dispatch-friendly helpers for the palette and menus.
pub fn toggle(
    ws: &mut Workspace,
    _: &ToggleSidebar,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if super::card::layout(ws, window, cx, [true, ws.outline_open])
        .library
        .is_none()
    {
        ws.open_palette(super::palette::Mode::Files, window, cx);
        return;
    }
    ws.sidebar_open = !ws.sidebar_open;
    if ws.sidebar_open {
        window.focus(&ws.sidebar.filter.focus_handle(cx));
    } else {
        ws.focus_active(window, cx);
    }
    crate::state::AppState::update_settings(cx, |s| s.sidebar_open = ws.sidebar_open);
    cx.notify();
}

use gpui::Focusable;
