//! Titlebar: the Moon mark, document tabs, the Code / Render / Split
//! switch, actions, and (on Windows and Linux) caption buttons.

use super::Workspace;
use crate::{actions::*, settings::View, state::AppState};
use gpui::{
    div, prelude::*, px, Context, FontWeight, MouseButton, SharedString, Window, WindowControlArea,
};
use std::path::Path;
use univrs_ui::{self as ui, icon, Icon};

pub const TITLEBAR_H: f32 = 34.0;
pub const TAB_COLUMN_W: f32 = 190.0;
const TAB_MIN_W: f32 = 96.0;

/// The buttons that can be hidden, in the order the bar shows them.
pub const BUTTONS: &[(&str, &str)] = &[
    ("view", "View switch"),
    ("sidebar", "Library"),
    ("outline", "Outline"),
    ("split", "Split"),
    ("palette", "Command palette"),
    ("settings", "Settings"),
    ("menu", "Menu"),
];

/// The space kept after the last button.
const ACTIONS_END: f32 = 8.0;

/// Where the app menu hangs from: the right corner of its button, which is
/// the last one before the caption buttons.
pub fn menu_corner(window: &Window) -> gpui::Point<gpui::Pixels> {
    let caption = if cfg!(target_os = "macos") {
        0.0
    } else {
        ui::chrome::CAPTION_W
    };
    let right = f32::from(window.viewport_size().width) - caption - ACTIONS_END;
    gpui::point(px(right), px(TITLEBAR_H - 2.0))
}

/// `~/…` for paths in the home folder.
pub fn short_path(p: &Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(rest) = p.strip_prefix(&home) {
            return format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display());
        }
    }
    p.display().to_string()
}

pub fn render(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let p = ui::palette(cx);
    let mac = cfg!(target_os = "macos");
    let display = ui::display_font(cx);

    let settings = cx.global::<AppState>().settings.clone();
    // The panels as they are, and whether each would fit if it were opened
    // (for the buttons' tooltips). A closed panel needs a layout of its own.
    let dock = super::card::layout(ws, window, cx, [ws.sidebar_open, ws.outline_open]);
    let library_fits = if ws.sidebar_open {
        dock.library.is_some()
    } else {
        super::card::layout(ws, window, cx, [true, ws.outline_open])
            .library
            .is_some()
    };
    let library_button = if library_fits {
        "Library"
    } else {
        "Find a document"
    };
    let outline_fits = if ws.outline_open {
        dock.outline.is_some()
    } else {
        super::card::layout(ws, window, cx, [ws.sidebar_open, true])
            .outline
            .is_some()
    };
    let outline_button = if outline_fits {
        "Outline"
    } else {
        "Go to a heading"
    };
    // Tabs in a column (Settings, Layout) leave the title bar.
    let vertical_tabs = settings.tab_position == "left";
    let viewport = f32::from(window.viewport_size().width);
    let narrow = viewport < 720.0;
    let vis = |id: &str| univrs_core::buttons::shown(&settings.hidden_buttons, id);
    let menu_button = vis("menu");
    // No tip over an open menu.
    let tips = !ui::menu::is_open(ws);
    let leading = if mac && !window.is_fullscreen() {
        80.0
    } else {
        10.0
    };
    let panels_any = vis("sidebar") || vis("outline");
    let tools_any = vis("split") || vis("palette") || vis("settings") || menu_button;
    let switch = ws
        .active_tab()
        .filter(|_| vis("view"))
        .and_then(|t| t.doc.read(cx).kind.renders().then_some(t.view));
    // When the whole strip doesn't fit, always show the active document.
    let toolbar_buttons = ["sidebar", "outline", "split", "palette", "settings", "menu"]
        .into_iter()
        .filter(|id| vis(id))
        .count() as f32;
    let reserved = leading
        + if narrow || !settings.show_wordmark {
            23.0
        } else {
            70.0
        }
        + 26.0
        + if switch.is_some() { 89.0 } else { 0.0 }
        + toolbar_buttons * 26.0
        + if panels_any && tools_any { 13.0 } else { 0.0 }
        + 8.0
        + if mac { 0.0 } else { 138.0 };
    let overflow = !vertical_tabs
        && ws.tabs.len() > 1
        && ws.tabs.len() as f32 * (TAB_MIN_W + 4.0) > viewport - reserved;
    let mut tabs = div()
        .flex()
        .items_center()
        .h_full()
        .min_w_0()
        .overflow_hidden()
        .gap(px(4.));
    if !vertical_tabs {
        for i in 0..ws.tabs.len() {
            if !overflow || i == ws.active {
                tabs = tabs.child(tab_element(ws, i, false, cx));
            }
        }
    }
    let new_tab = div()
        .id("new-tab")
        .occlude()
        .size(px(22.))
        .ml(px(4.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(icon(Icon::Plus, 14., p.fg_dim))
        .tooltip(ui::tip_for("New Markdown", "new_markdown", cx))
        .on_click(|_, w, cx| w.dispatch_action(Box::new(NewMarkdown), cx));

    // Code / Render / Split as Orbit's titlebar does its tools: icon
    // buttons, the current one lit, then a hairline before the rest.
    let segmented = switch.map(|current| {
        let p = ui::palette(cx);
        let view_button = |id: &'static str,
                           icon: Icon,
                           view: View,
                           label: &'static str,
                           binding: &'static str,
                           make: fn() -> Box<dyn gpui::Action>,
                           cx: &mut Context<Workspace>| {
            ui::icon_button(id, icon, current == view, cx)
                .when(tips, |d| d.tooltip(ui::tip_for(label, binding, cx)))
                .on_click(move |_, w, cx| w.dispatch_action(make(), cx))
        };
        div()
            .occlude()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, ev: &gpui::MouseDownEvent, w, cx| {
                    ws.titlebar_menu(ev.position, w, cx);
                    cx.stop_propagation();
                }),
            )
            .flex()
            .items_center()
            .gap(px(2.))
            .child(view_button(
                "view-code",
                Icon::Code,
                View::Code,
                "Code",
                "toggle_view",
                || Box::new(ShowCode),
                cx,
            ))
            .child(view_button(
                "view-render",
                Icon::Eye,
                View::Render,
                "Render",
                "toggle_view",
                || Box::new(ShowRender),
                cx,
            ))
            .child(view_button(
                "view-split",
                Icon::Columns,
                View::Split,
                "Code and render side by side",
                "show_split",
                || Box::new(ShowSplit),
                cx,
            ))
            .child(div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(p.line_strong))
            .into_any_element()
    });
    // Every title-bar button can be hidden in Settings, Layout; a panel's
    // button is lit while it's open, as Orbit's are.
    let actions = div()
        .occlude()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|ws, ev: &gpui::MouseDownEvent, w, cx| {
                ws.titlebar_menu(ev.position, w, cx);
                cx.stop_propagation();
            }),
        )
        .flex()
        .items_center()
        .gap(px(2.))
        .pr(px(ACTIONS_END))
        .when(vis("sidebar"), |d| {
            d.child(
                ui::icon_button("tb-sidebar", Icon::Sidebar, dock.library.is_some(), cx)
                    .when(tips, |d| {
                        d.tooltip(ui::tip_for(library_button, "toggle_sidebar", cx))
                    })
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(ToggleSidebar), cx)),
            )
        })
        .when(vis("outline"), |d| {
            d.child(
                ui::icon_button("tb-outline", Icon::Outline, dock.outline.is_some(), cx)
                    .when(tips, |d| {
                        d.tooltip(ui::tip_for(outline_button, "toggle_outline", cx))
                    })
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(ToggleOutline), cx)),
            )
        })
        .when(panels_any && tools_any, |d| {
            d.child(div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(p.line_strong))
        })
        .when(vis("split"), |d| {
            d.child(
                ui::icon_button("tb-split", Icon::SplitRight, ws.split.is_some(), cx)
                    .when(tips, |d| {
                        d.tooltip(ui::tip_for(
                            "Split: a new document in a new pane",
                            "split",
                            cx,
                        ))
                    })
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(Split), cx)),
            )
        })
        .when(vis("palette"), |d| {
            d.child(
                ui::icon_button("tb-palette", Icon::Command, false, cx)
                    .when(tips, |d| {
                        d.tooltip(ui::tip_for("Command palette", "command_palette", cx))
                    })
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(CommandPalette), cx)),
            )
        })
        .when(vis("settings"), |d| {
            d.child(
                ui::icon_button("tb-settings", Icon::Settings, false, cx)
                    .when(tips, |d| {
                        d.tooltip(ui::tip_for("Settings", "open_settings", cx))
                    })
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenSettings), cx)),
            )
        })
        .when(menu_button, |d| {
            let open = ui::menu::is_app_open(ws);
            d.child(
                ui::icon_button("tb-menu", Icon::Menu, open, cx)
                    .when(!open, |b| b.tooltip(ui::tip_for("Menu", "app_menu", cx)))
                    .on_click(cx.listener(|ws, _, w, cx| ws.toggle_app_menu(w, cx))),
            )
        });

    let bar = div()
        .id("titlebar")
        .h(px(TITLEBAR_H))
        .flex_none()
        .flex()
        .items_center()
        .bg(p.bg)
        .window_control_area(WindowControlArea::Drag)
        .when(!cfg!(windows), |d| {
            d.on_click(|ev, w, _| {
                if ev.click_count() == 2 {
                    w.titlebar_double_click();
                }
            })
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|ws, ev: &gpui::MouseDownEvent, w, cx| {
                ws.titlebar_menu(ev.position, w, cx);
                cx.stop_propagation();
            }),
        )
        .child(div().w(px(leading)).flex_none())
        .child(
            div()
                .h_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .pr(px(10.))
                .flex_none()
                .child(icon(Icon::Moon, 13., p.accent))
                .when(!narrow && settings.show_wordmark, |d| {
                    d.child(
                        div()
                            .font_family(display)
                            .text_size(px(14.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(p.fg_muted)
                            .child("Moon"),
                    )
                }),
        )
        .child(tabs)
        .when(overflow, |d| {
            d.child(
                ui::icon_button("tab-overflow", Icon::ChevronDown, false, cx)
                    .occlude()
                    .tooltip(ui::tip("Open tabs", None))
                    .on_click(cx.listener(|ws, _, w, cx| {
                        ws.open_palette(super::palette::Mode::Tabs, w, cx);
                    })),
            )
        })
        .when(!vertical_tabs, |d| d.child(new_tab))
        .child(div().flex_1().h_full())
        .children(segmented)
        .child(div().h_full().flex().items_center().child(actions));
    if mac {
        return bar.into_any_element();
    }
    // The caption buttons sit beside the drag area, not inside it.
    let ws = cx.entity();
    div()
        .h(px(TITLEBAR_H))
        .flex_none()
        .flex()
        .bg(p.bg)
        .child(bar.flex_1().min_w(px(0.)))
        .child(ui::chrome::caption_buttons_with_close(
            window,
            cx,
            move |w, cx| {
                ws.update(cx, |ws, cx| ws.request_close(w, cx));
            },
        ))
        .into_any_element()
}

pub fn tab_element(
    ws: &Workspace,
    i: usize,
    vertical: bool,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let p = ui::palette(cx);
    let tab = &ws.tabs[i];
    let active = i == ws.active;
    let doc = tab.doc.read(cx);
    let title: SharedString = doc.display_title().into();
    let dirty = doc.is_dirty();
    let conflict = doc.conflict || doc.missing;
    let glyph = match doc.kind {
        crate::files::Kind::Markdown => Icon::FileText,
        crate::files::Kind::Html => Icon::FileCode,
        crate::files::Kind::Text => Icon::Note,
    };
    let tip = {
        let mut t = ui::Tip::new(title.clone());
        if let Some(path) = &doc.path {
            t = t.code(short_path(path));
        } else {
            t = t.line("Not saved yet");
        }
        if dirty {
            t = t.line("Unsaved changes");
        }
        t
    };
    let id = tab.id;
    div()
        .id(SharedString::from(format!("tab-{id}")))
        .occlude()
        .group("tab")
        .relative()
        .when(!vertical, |d| {
            d.h(px(24.))
                .min_w(px(TAB_MIN_W))
                .max_w(px(220.))
                .flex_shrink()
        })
        .when(vertical, |d| d.h(px(28.)).w_full())
        .pl(px(9.))
        .pr(px(5.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .border_1()
        .text_size(px(12.))
        .cursor_pointer()
        .when(active, |d| {
            d.bg(p.panel_2)
                .border_color(p.line_strong)
                .text_color(p.fg)
                .shadow(vec![gpui::BoxShadow {
                    color: p.shadow.opacity(0.45),
                    offset: gpui::point(px(0.), px(1.)),
                    blur_radius: px(4.),
                    spread_radius: px(0.),
                }])
        })
        .when(!active, |d| {
            d.border_color(gpui::transparent_black())
                .text_color(p.fg_dim)
                .hover(|s| s.bg(p.hover).text_color(p.fg_muted))
        })
        // No tip over an open menu.
        .when(!ui::menu::is_open(ws), |d| d.tooltip(tip.build()))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, w, cx| {
                if let Some(ix) = this.tabs.iter().position(|t| t.id == id) {
                    this.close_tab(ix, w, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, w, cx| {
                cx.stop_propagation();
                if let Some(ix) = this.tabs.iter().position(|t| t.id == id) {
                    this.tab_menu(ix, ev.position, w, cx);
                }
            }),
        )
        .on_click(cx.listener(move |this, _, w, cx| {
            if let Some(ix) = this.tabs.iter().position(|t| t.id == id) {
                this.activate(ix, w, cx);
            }
        }))
        .child(icon(
            glyph,
            12.,
            if conflict {
                p.err
            } else if active {
                p.accent
            } else {
                p.fg_faint
            },
        ))
        .child(div().flex_1().min_w_0().truncate().child(title))
        .child(
            div()
                .id(SharedString::from(format!("tab-close-{id}")))
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(p.hover))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    if let Some(ix) = this.tabs.iter().position(|t| t.id == id) {
                        this.close_tab(ix, w, cx);
                    }
                }))
                .child(if dirty {
                    // The unsaved dot turns into a close button on hover.
                    div()
                        .child(ui::status_dot(p.warn))
                        .group_hover("tab", |s| s.opacity(0.))
                        .into_any_element()
                } else {
                    icon(Icon::Close, 11., p.fg_faint).into_any_element()
                }),
        )
        .into_any_element()
}

/// Tabs in a column on the library's side (Settings, Layout), as Orbit
/// shows them.
pub fn tab_column(ws: &Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    let p = ui::palette(cx);
    let s = cx.global::<AppState>().settings.clone();
    let margin = if s.pane_gap >= 0.5 {
        s.pane_gap + 2.0
    } else {
        0.0
    };
    let on_right = s.sidebar_side == "right";
    let mut list = div().flex().flex_col().gap(px(2.));
    for i in 0..ws.tabs.len() {
        list = list.child(tab_element(ws, i, true, cx));
    }
    div()
        .id("tab-column")
        .w(px(TAB_COLUMN_W))
        .flex_none()
        .h_full()
        .pl(px(if on_right && margin > 0.0 {
            0.0
        } else if on_right {
            6.0
        } else {
            margin.max(6.)
        }))
        .pr(px(if on_right {
            margin.max(6.)
        } else if margin > 0.0 {
            0.0
        } else {
            6.0
        }))
        .pt(px(2.))
        .pb(px(margin.max(6.)))
        .flex()
        .flex_col()
        .gap(px(4.))
        .when(margin <= 0.0 && !on_right, |d| {
            d.border_r_1().border_color(p.line)
        })
        .when(margin <= 0.0 && on_right, |d| {
            d.border_l_1().border_color(p.line)
        })
        .child(
            div()
                .id("tab-column-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(list),
        )
        .child(
            div()
                .id("tab-column-new")
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(7.))
                .text_size(px(12.))
                .text_color(p.fg_dim)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover).text_color(p.fg))
                .child(icon(Icon::Plus, 12., p.fg_dim))
                .child("New Markdown")
                .on_click(|_, w, cx| w.dispatch_action(Box::new(NewMarkdown), cx)),
        )
        .into_any_element()
}
