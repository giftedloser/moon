//! The body of the window: the active document as a card floating over the
//! theme's picture, in Code, Render or Split view.

use super::{
    backdrop::{Backdrop, Want},
    extras::Axis,
    panes::Pane,
    Workspace,
};
use crate::{settings::View, state::AppState};
use gpui::{div, prelude::*, px, AnyElement, App, Context, Window};
use univrs_ui::{self as ui, chrome, icon, Icon};

/// Narrowest a document gets before panels give way.
const MIN_DOC: f32 = 300.0;
/// Narrowest the library gets before it steps aside.
const MIN_PANEL: f32 = 200.0;

/// The welcome card's slot in the backdrop cache (tabs use their ids).
const WELCOME: u64 = u64::MAX;

/// Orbit's card look: margins around the cards, their radius, and whether
/// they are cards at all (spacing 0 makes them flush).
#[derive(Clone, Copy)]
struct Look {
    cards: bool,
    gap: f32,
    radius: f32,
}

impl Look {
    fn new(cx: &App) -> Self {
        let gap = cx.global::<AppState>().settings.pane_gap;
        let cards = gap >= 0.5;
        Self {
            cards,
            gap,
            radius: chrome::Spacing::of(gap).radius,
        }
    }
}

pub(super) struct BodyLayout {
    look: Look,
    margin: f32,
    panel_margin: f32,
    panel_cost: f32,
    divider: f32,
    /// The grid fits as split; when it doesn't, its rows stack.
    grid_fits: bool,
    pub library: Option<f32>,
    pub outline: Option<f32>,
}

pub(super) fn layout(
    ws: &Workspace,
    window: &Window,
    cx: &App,
    [library, outline]: [bool; 2],
) -> BodyLayout {
    let look = Look::new(cx);
    let spacing = chrome::Spacing::of(look.gap);
    let margin = spacing.gap;
    let panel_margin = if look.cards { margin } else { 8.0 };
    let divider = if look.cards { look.gap } else { 1.0 };
    let s = &cx.global::<AppState>().settings;
    let vertical_tabs = s.tab_position == "left";
    let room = f32::from(window.viewport_size().width)
        - margin * 2.0
        - if vertical_tabs {
            super::titlebar::TAB_COLUMN_W
        } else {
            0.0
        };
    // Every pane keeps a readable width; a grid too wide for the window
    // stacks its rows instead, and goes back to them when the room returns.
    let grid_min = ws.split.as_ref().map(|t| t.min_width(MIN_DOC, divider));
    let grid_fits = grid_min.is_some_and(|m| room >= m);
    let min_body = match grid_min {
        Some(m) if grid_fits => m,
        _ => MIN_DOC,
    };
    let panel_cost = if look.cards {
        panel_margin
    } else {
        2.0 * panel_margin
    };
    let mut library = library.then_some(super::sidebar::WIDTH);
    let mut outline = (outline && ws.active_tab().is_some()).then_some(super::outline::WIDTH);
    let cost = |w: Option<f32>| w.map_or(0.0, |w| w + panel_cost);
    if room - cost(library) - cost(outline) < min_body {
        outline = None;
    }
    if let Some(w) = library {
        let fit = room - panel_cost - min_body;
        library = (fit >= MIN_PANEL).then_some(w.min(fit));
    }
    BodyLayout {
        look,
        margin,
        panel_margin,
        panel_cost,
        divider,
        grid_fits,
        library,
        outline,
    }
}

pub fn render_body(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let tree = ws.sync_panes().cloned();
    let BodyLayout {
        look,
        margin,
        panel_margin,
        panel_cost,
        divider,
        grid_fits,
        library,
        outline,
    } = layout(ws, window, cx, [ws.sidebar_open, ws.outline_open]);
    let settings = &cx.global::<AppState>().settings;
    let on_right = settings.sidebar_side == "right";
    let vertical_tabs = settings.tab_position == "left";
    let main = match ws.active_tab() {
        Some(_) => {
            let active = ws.active;
            match tree {
                None => card(ws, active, None, look, window, cx),
                Some(tree) => {
                    let leaves = tree.leaves();
                    let mut probe = tree.clone();
                    ws.split_bounds
                        .retain(|path, _| matches!(probe.at_path(path), Some(Pane::Split { .. })));
                    let grid = Grid {
                        leaves: &leaves,
                        look,
                        divider,
                        keep_rows: grid_fits,
                    };
                    render_pane(ws, &tree, Vec::new(), &grid, window, cx)
                }
            }
        }
        None => welcome(ws, look, window, cx),
    };
    // Panels float as cards beside the documents, as Orbit's library does
    // (they sit beside, not over, so an HTML page never covers them).
    // The document always keeps a usable width: when the window is too
    // narrow for everything, the outline steps aside first, then the
    // library narrows, then it steps aside too. Nothing is switched off;
    // widen the window and they come back.
    let tab_column = vertical_tabs.then(|| super::titlebar::tab_column(ws, cx));
    let side = library.map(|w| (super::sidebar::render(ws, window, cx), w));
    let outline = outline.map(|w| (super::outline::render(ws, window, cx), w));
    // The library sits on its chosen side, the outline on the other.
    let panel = |(el, w): (AnyElement, f32), left: bool| {
        div()
            .flex_none()
            .w(px(w + panel_cost))
            .h_full()
            .pt(px(2.))
            .pb(px(panel_margin))
            .when(left, |d| d.pl(px(panel_margin)))
            .when(!left, |d| d.pr(px(panel_margin)))
            .when(!look.cards, |d| {
                d.when(left, |d| d.pr(px(panel_margin)))
                    .when(!left, |d| d.pl(px(panel_margin)))
            })
            .child(el)
    };
    let side = side.map(|s| panel(s, !on_right).into_any_element());
    let outline = outline.map(|o| panel(o, on_right).into_any_element());
    let (left_tabs, right_tabs) = if on_right {
        (None, tab_column)
    } else {
        (tab_column, None)
    };
    let (left_panel, right_panel) = if on_right {
        (outline, side)
    } else {
        (side, outline)
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .children(left_tabs)
        .children(left_panel)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(margin))
                .pb(px(margin))
                .pt(px(chrome::Spacing::of(look.gap).top))
                .child(main),
        )
        .children(right_panel)
        .children(right_tabs)
        .into_any_element()
}

/// What every pane in the grid is drawn with.
struct Grid<'a> {
    /// The tabs shown, in reading order (their numbers in pane headers).
    leaves: &'a [u64],
    look: Look,
    divider: f32,
    /// False when the window is too narrow: rows stack as columns.
    keep_rows: bool,
}

/// A pane, or a split of panes with Orbit's dividers between them (drag one
/// to share the room differently).
fn render_pane(
    ws: &mut Workspace,
    node: &Pane,
    path: Vec<usize>,
    grid: &Grid,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    match node {
        Pane::Leaf(id) => {
            let Some(ix) = ws.tabs.iter().position(|t| t.id == *id) else {
                return div().size_full().into_any_element();
            };
            let number = grid.leaves.iter().position(|l| l == id).map(|i| i + 1);
            card(ws, ix, number, grid.look, window, cx)
        }
        Pane::Split {
            axis,
            children,
            ratios,
        } => {
            let p = ui::palette(cx);
            let row = *axis == Axis::Right && grid.keep_rows;
            // Dividers drag along the direction they're drawn in.
            let draggable = row == (*axis == Axis::Right);
            let cell = ws.split_bounds.entry(path.clone()).or_default().clone();
            let mut container = div()
                .size_full()
                .relative()
                .flex()
                .when(!row, |d| d.flex_col())
                .child(
                    gpui::canvas(move |b, _, _| cell.set(b), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                );
            let n = children.len();
            for (i, child) in children.iter().enumerate() {
                let mut child_path = path.clone();
                child_path.push(i);
                let ratio = ratios.get(i).copied().unwrap_or(1.0 / n as f32);
                container = container.child(
                    div()
                        .flex_basis(gpui::relative(ratio))
                        .flex_grow()
                        .flex_shrink()
                        .min_w(px(40.))
                        .min_h(px(30.))
                        .child(render_pane(ws, child, child_path, grid, window, cx)),
                );
                if i + 1 == n {
                    continue;
                }
                let dragging = ws
                    .divider_drag
                    .as_ref()
                    .is_some_and(|(dp, di)| *dp == path && *di == i);
                let group = gpui::SharedString::from(format!("divider-{}-{i}", path_key(&path)));
                let size = grid.divider;
                let look = grid.look;
                let drag_path = path.clone();
                container = container.child(
                    div()
                        .id(group.clone())
                        .group(group.clone())
                        .flex_none()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(row, |d| d.w(px(size)).h_full())
                        .when(!row, |d| d.h(px(size)).w_full())
                        .when(draggable && row, |d| d.cursor_col_resize())
                        .when(draggable && !row, |d| d.cursor_row_resize())
                        .when(!look.cards, |d| {
                            d.bg(if dragging { p.accent_line } else { p.line })
                                .when(draggable, |d| d.hover(|s| s.bg(p.accent_line)))
                        })
                        // Cards: a short grip that lights up on hover and drag.
                        .when(look.cards && draggable, |d| {
                            d.child(
                                div()
                                    .rounded(px(1.5))
                                    .when(row, |d| d.w(px(3.)).h(px(36.)))
                                    .when(!row, |d| d.h(px(3.)).w(px(36.)))
                                    .bg(if dragging {
                                        p.accent
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .group_hover(group.clone(), |s| s.bg(p.accent_line)),
                            )
                        })
                        .when(draggable, |d| {
                            d
                                // A wider, invisible grab area.
                                .child(
                                    div()
                                        .absolute()
                                        .when(row, |d| {
                                            d.top_0().bottom_0().left(px(-3.)).right(px(-3.))
                                        })
                                        .when(!row, |d| {
                                            d.left_0().right_0().top(px(-3.)).bottom(px(-3.))
                                        }),
                                )
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |ws, _, _, cx| {
                                        cx.stop_propagation();
                                        ws.start_divider_drag(drag_path.clone(), i);
                                        cx.notify();
                                    }),
                                )
                        }),
                );
            }
            container.into_any_element()
        }
    }
}

fn path_key(path: &[usize]) -> String {
    path.iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

fn card(
    ws: &mut Workspace,
    ix: usize,
    // Its place in the grid (1, 2, 3, in reading order), which never
    // changes with focus.
    number: Option<usize>,
    look: Look,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let p = ui::palette(cx);
    let multi = number.is_some();
    let tab = &ws.tabs[ix];
    let tab_id = tab.id;
    let view = tab.view;
    let editor = tab.editor.clone();
    let rendered = tab.render.clone();
    let html = tab.html.clone();
    let doc = tab.doc.read(cx);
    let title = doc.display_title();
    let folder = doc
        .folder()
        .map(crate::workspace::titlebar::short_path)
        .unwrap_or_else(|| "not saved yet".into());
    let dirty = doc.is_dirty();
    let radius = look.radius;
    let backdrop = backdrop_layer(ws, tab_id, radius, window, cx);
    let focused = editor.read(cx).focus.contains_focused(window, cx)
        || rendered
            .as_ref()
            .is_some_and(|r| r.read(cx).focus.contains_focused(window, cx))
        || html
            .as_ref()
            .is_some_and(|h| h.read(cx).focus.contains_focused(window, cx));
    // Orbit rings the pane with the keyboard only when there are several.
    let ring = (multi && focused).then_some(p.accent_line);
    let headers = cx.global::<AppState>().settings.pane_headers.clone();
    let show_header = match headers.as_str() {
        "always" => true,
        "never" => false,
        _ => multi,
    };

    // Only one page can show at a time (the engine draws through a single
    // hole in the window), and it belongs to the focused card. The
    // companion card in a split shows a stand-in for its page instead:
    // drawing it too would have both pages fight over the hole, each paint
    // showing one and hiding the other, frame after frame.
    let companion = ix != ws.active;
    // Under a palette, menu or dialog the page is hidden, and so is its
    // view: drawn, it would show the page again every frame while the
    // workspace hides it, a loop that eats a core.
    let covered = ws.overlay_open();
    let rendered_el = |cx: &mut Context<Workspace>| -> AnyElement {
        match (&rendered, &html) {
            (Some(r), _) => r.clone().into_any_element(),
            (None, Some(_)) if companion || covered => html_placeholder(covered, cx),
            (None, Some(h)) => h.clone().into_any_element(),
            (None, None) => render_placeholder(cx),
        }
    };
    let content: AnyElement = match view {
        View::Code => editor.clone().into_any_element(),
        View::Render if rendered.is_some() => div()
            .size_full()
            .bg(p.terminal.alpha(0.38))
            .child(rendered_el(cx))
            .into_any_element(),
        View::Render => rendered_el(cx),
        View::Split => div()
            .size_full()
            .flex()
            .child(div().flex_1().min_w_0().h_full().child(editor.clone()))
            .child(div().w(px(1.)).h_full().bg(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(rendered.is_some(), |d| d.bg(p.terminal.alpha(0.58)))
                    .child(rendered_el(cx)),
            )
            .into_any_element(),
    };
    let header = show_header.then(|| {
        let group = gpui::SharedString::from(format!("card-head-{tab_id}"));
        div()
            .id(("card-header", tab_id))
            .group(group.clone())
            .h(px(26.))
            .flex_none()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .border_b_1()
            .when(focused, |d| d.bg(p.accent.opacity(0.055)))
            .border_color(if focused {
                p.accent.opacity(0.20)
            } else {
                p.line.opacity(0.7)
            })
            .text_size(px(11.5))
            .when_some(number, |d, n| {
                d.child(
                    div()
                        .flex_none()
                        .min_w(px(16.))
                        .h(px(16.))
                        .rounded(px(4.))
                        .flex()
                        .px(px(3.))
                        .items_center()
                        .justify_center()
                        .bg(if focused {
                            p.accent.opacity(0.16)
                        } else {
                            p.hover
                        })
                        .font_family(ui::mono_font(cx))
                        .text_size(px(10.5))
                        .text_color(if focused { p.accent } else { p.fg_faint })
                        .child(n.to_string()),
                )
            })
            .when(dirty, |d| {
                d.child(div().size(px(6.)).rounded(px(3.)).bg(p.warn))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_shrink()
                    .max_w(px(220.))
                    .truncate()
                    .text_color(if focused { p.fg } else { p.fg_dim })
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(p.fg_faint)
                    .child(folder),
            )
            .when(multi, |d| {
                d.child(
                    div()
                        .id(("card-close", tab_id))
                        .flex_none()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .hover(|s| s.bg(p.hover))
                        .child(icon(Icon::Close, 11., p.fg_dim))
                        .tooltip(ui::tip_for("Close pane", "close_pane", cx))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |ws, _, w, cx| ws.close_pane_of(tab_id, w, cx))),
                )
            })
    });

    let bounds_cell = ws.backdrops.entry(tab_id).or_default().bounds.clone();
    let view_cell = ws.backdrops.entry(tab_id).or_default().painted_in.clone();
    div()
        .id(("card", tab_id))
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .rounded(px(radius))
        .when(look.cards || ring.is_some(), |d| {
            d.border_1().border_color(ring.unwrap_or(p.line))
        })
        .when(look.cards && ring.is_some(), |d| {
            // Soft accent glow around the card that has the keyboard.
            d.shadow(vec![gpui::BoxShadow {
                color: p.accent.opacity(0.14),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
            }])
        })
        .overflow_hidden()
        // A click in the other card gives it the keyboard; it stays put.
        .when(companion, |d| {
            d.on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ws, _, w, cx| {
                    if let Some(i) = ws.tabs.iter().position(|t| t.id == tab_id) {
                        ws.activate(i, w, cx);
                    }
                }),
            )
        })
        .child(
            gpui::canvas(
                move |b, w, _| {
                    bounds_cell.set(Some(b));
                    view_cell.set(Some(w.viewport_size()));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(card_fill(radius, cx))
        .children(backdrop)
        .children(header)
        .child(div().flex_1().min_h_0().relative().child(content))
        .when(
            multi && !focused && cx.global::<AppState>().settings.dim_inactive_panes,
            |d| {
                // Orbit's dim: the card's own colour laid over it.
                let mut c = p.terminal;
                c.a = if p.light { 0.28 } else { 0.38 };
                d.child(div().absolute().inset_0().rounded(px(radius)).bg(c))
            },
        )
        .child({
            // Over everything: the HTML page's corners, rounded to the card.
            let fill = p.terminal;
            let inner = (radius - 1.0).max(0.0);
            gpui::canvas(
                |_, _, _| (),
                move |b, _, window, _| super::hole::round_corners(b, inner, fill, window),
            )
            .absolute()
            .inset_0()
        })
        .into_any_element()
}

/// The card's own colour, painted around the HTML page's hole.
fn card_fill(radius: f32, cx: &App) -> AnyElement {
    let bg = ui::palette(cx).terminal;
    gpui::canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            super::hole::paint_around(b, window, |w| {
                w.paint_quad(gpui::fill(b, bg).corner_radii(px(radius)))
            });
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

fn render_placeholder(cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(p.fg_dim)
        .child("Rendering…")
        .into_any_element()
}

/// What a companion card shows where its HTML page would be.
fn html_placeholder(covered: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    if covered {
        // Just the card: the page comes back when the overlay closes.
        return div().size_full().into_any_element();
    }
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(p.fg_dim)
        .child(icon(Icon::FileCode, 18., p.fg_faint))
        .child("HTML shows in the focused pane")
        .into_any_element()
}

/// The card's picture: its slice of the window-wide scene.
fn backdrop_layer(
    ws: &mut Workspace,
    tab_id: u64,
    radius: f32,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let state = cx.global::<AppState>();
    let motion = state.settings.backdrop_motion
        && univrs_ui::backdrop::moves(&state.settings.backdrop, &state.theme.name);
    // The ring prints without its glint when it moves, so its key differs.
    let look = univrs_ui::backdrop::Look::new(&state.settings.backdrop, &state.theme)
        .map(|l| l.live(motion));
    let strength = state.settings.backdrop_strength;
    for old in std::mem::take(&mut ws.orphaned_images) {
        super::backdrop::release(old, window);
    }
    let b = ws.backdrops.entry(tab_id).or_default();
    b.drop_retired(window);
    // Bounds come from painting; a card laid out anew since this render
    // (a split, a panel opening) looks again on the next frame, as
    // Orbit's panes do.
    let painted = b.bounds.get();
    let cell = b.bounds.clone();
    let stale = b.stale(window);
    cx.on_next_frame(window, move |_, _, cx| {
        if stale || cell.get() != painted {
            cx.notify();
        }
    });
    let Some(look) = look else {
        b.clear();
        let all = ws.pictures.take_all();
        ws.orphaned_images.extend(all);
        return None;
    };
    let slice = b.slice(window)?;
    let (img, want) = if stale {
        (b.current(), Want::Nothing)
    } else {
        b.want(look, slice)
    };
    // Another card already made this picture: use it, no render.
    let shared = match &want {
        Want::Start(l, s, _) => ws.pictures.get(*l, *s).map(|i| (*l, *s, i)),
        _ => None,
    };
    let from_cache = shared.is_some();
    let img = match shared {
        Some((l, s, pic)) => {
            if let Some(b) = ws.backdrops.get_mut(&tab_id) {
                b.land(l, s, Some(pic.clone()));
            }
            Some((s, pic))
        }
        None => img,
    };
    match want {
        Want::Start(look, slice, ticket) if !from_cache => {
            cx.spawn(async move |this, cx| {
                let job = ticket.clone();
                let img = cx
                    .background_executor()
                    .spawn(async move {
                        // A newer size was asked for while this one waited.
                        if !job.current() {
                            return None;
                        }
                        if crate::editor::element::trace() {
                            eprintln!("moon-backdrop-render card={tab_id}");
                        }
                        Backdrop::render(look, slice)
                    })
                    .await;
                let _ = this.update(cx, |ws, cx| {
                    // Kept for other cards only if it's still wanted here;
                    // a passing size from a drag would push out good ones.
                    if let (Some(img), true) = (&img, ticket.current()) {
                        let freed = ws.pictures.put(look, slice, img.clone());
                        ws.orphaned_images.extend(freed);
                    }
                    if let Some(b) = ws.backdrops.get_mut(&tab_id) {
                        b.land(look, slice, img);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        Want::Settling => {
            // A new look settling: look again once it has.
            let wait = ws
                .backdrops
                .get(&tab_id)
                .map(|b| b.settle_left())
                .unwrap_or_default();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        _ => {}
    }
    let img = img?;
    let motion = motion
        && ws
            .backdrops
            .get(&tab_id)
            .is_some_and(|b| b.matches(look, slice));
    let (hidden, moving) = ws
        .backdrops
        .get_mut(&tab_id)
        .map(|b| b.hidden())
        .unwrap_or((0.0, false));
    if moving {
        window.request_animation_frame();
    }
    let cover = cx
        .global::<AppState>()
        .palette
        .terminal
        .alpha(1.0 - strength * (1.0 - hidden));
    let r = px(radius);
    let (made_for, img) = img;
    Some(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let s = window.scale_factor();
                let dev = |v: gpui::Pixels| (f32::from(v) * s).round().max(0.0) as u32;
                let here = (
                    (dev(bounds.origin.x), dev(bounds.origin.y)),
                    (dev(bounds.size.width), dev(bounds.size.height)),
                );
                let fits = here == (made_for.origin, made_for.size);
                let view = window.viewport_size();
                let resized = (dev(view.width), dev(view.height)) != made_for.window;
                super::hole::paint_around(bounds, window, |window| {
                    // The window itself is being resized: the whole scene
                    // changes, so stretch the last picture over the card
                    // until the new one lands a frame or two later, as
                    // Orbit does.
                    if fits || resized {
                        let _ = window.paint_image(
                            bounds,
                            gpui::Corners::all(r),
                            img.clone(),
                            0,
                            false,
                        );
                    } else {
                        // Same window, other bounds (a split dragged, a
                        // panel opening) while its replacement is made: the
                        // scene hasn't moved, so show the picture where it
                        // was made, cut to this card.
                        let at = |v: u32| px(v as f32 / s);
                        let rect = gpui::Bounds::new(
                            gpui::point(at(made_for.origin.0), at(made_for.origin.1)),
                            gpui::size(at(made_for.size.0), at(made_for.size.1)),
                        );
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |w| {
                            let _ = w.paint_image(
                                rect,
                                gpui::Corners::default(),
                                img.clone(),
                                0,
                                false,
                            );
                        });
                    }
                    if motion && fits && !resized && (look.moving_ring || !moving) {
                        // Moon prints one window-wide scene; each card shows its slice.
                        let frame = gpui::Bounds::new(gpui::point(px(0.), px(0.)), view);
                        univrs_ui::backdrop::paint_live(
                            look,
                            &img,
                            frame,
                            bounds,
                            made_for.window,
                            window,
                            cx,
                        );
                    }
                    window.paint_quad(gpui::fill(bounds, cover).corner_radii(r));
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

fn welcome(
    ws: &mut Workspace,
    look: Look,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let backdrop = backdrop_layer(ws, WELCOME, look.radius, window, cx);
    let bounds_cell = ws.backdrops.entry(WELCOME).or_default().bounds.clone();
    let view_cell = ws.backdrops.entry(WELCOME).or_default().painted_in.clone();
    let p = ui::palette(cx);
    let display = ui::display_font(cx);
    let row = |id: &'static str,
               label: &'static str,
               binding: &'static str,
               ic: Icon,
               cx: &mut Context<Workspace>| {
        let keys = ui::host::shortcut(cx, binding);
        div()
            .id(id)
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(icon(ic, 14., p.fg_dim))
            .child(div().flex_1().text_color(p.fg_muted).child(label))
            .when_some(keys, |d, k| d.child(ui::kbd(k, cx)))
    };
    div()
        .id("welcome")
        .size_full()
        .relative()
        .rounded(px(look.radius))
        .when(look.cards, |d| d.border_1().border_color(p.line))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::canvas(
                move |b, w, _| {
                    bounds_cell.set(Some(b));
                    view_cell.set(Some(w.viewport_size()));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(card_fill(look.radius, cx))
        .children(backdrop)
        .child(
            div()
                .w(px(340.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .mb(px(18.))
                        .child(icon(Icon::Moon, 26., p.accent))
                        .child(
                            div()
                                .font_family(display)
                                .text_size(px(30.))
                                .text_color(p.fg)
                                .child("Moon"),
                        ),
                )
                .child(
                    row(
                        "w-scratchpad",
                        "Open Scratchpad",
                        "open_scratchpad",
                        Icon::Note,
                        cx,
                    )
                    .on_click(|_, w, cx| {
                        w.dispatch_action(Box::new(crate::actions::OpenScratchpad), cx)
                    }),
                )
                .child(
                    row("w-open", "Open a file", "open_file", Icon::FolderOpen, cx).on_click(
                        |_, w, cx| w.dispatch_action(Box::new(crate::actions::OpenFile), cx),
                    ),
                )
                .child(
                    row("w-folder", "Open a folder", "open_folder", Icon::Folder, cx).on_click(
                        |_, w, cx| w.dispatch_action(Box::new(crate::actions::OpenFolder), cx),
                    ),
                )
                .child(
                    row("w-md", "New Markdown", "new_markdown", Icon::FileText, cx).on_click(
                        |_, w, cx| w.dispatch_action(Box::new(crate::actions::NewMarkdown), cx),
                    ),
                )
                .child(
                    row("w-txt", "New text file", "new_text", Icon::Note, cx).on_click(
                        |_, w, cx| w.dispatch_action(Box::new(crate::actions::NewText), cx),
                    ),
                )
                .child(
                    row(
                        "w-palette",
                        "Everything else",
                        "command_palette",
                        Icon::Command,
                        cx,
                    )
                    .on_click(|_, w, cx| {
                        w.dispatch_action(Box::new(crate::actions::CommandPalette), cx)
                    }),
                ),
        )
        .into_any_element()
}
