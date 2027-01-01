//! The status bar (Orbit's: hidden until you turn it on in Settings,
//! Layout) and the toast that floats at the bottom right for saves and
//! problems.

use super::Workspace;
use crate::{actions::PickTheme, state::AppState};
use gpui::{div, prelude::*, px, AnyElement, App, Context, SharedString, Window};
use std::time::Duration;
use univrs_ui::{self as ui, icon, Icon};

/// How long a toast stays.
pub const fn toast_ms(error: bool) -> u64 {
    if error {
        7000
    } else {
        2600
    }
}

fn sep(cx: &App) -> impl IntoElement {
    let p = ui::palette(cx);
    div().px(px(10.)).text_color(p.fg_faint).child("│")
}

pub fn render(
    ws: &mut Workspace,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let state = cx.global::<AppState>();
    if !state.settings.show_status_bar {
        return None;
    }
    let theme_name = state.theme.name.clone();
    let p = ui::palette(cx);
    let mono = ui::mono_font(cx);
    let mut left = div().flex().items_center().min_w_0().overflow_hidden();
    let mut right = div().flex().items_center().flex_none();
    if let Some(tab) = ws.active_tab() {
        let doc = tab.doc.read(cx);
        let t = &doc.text;
        let buf = t.buffer();
        let sel = t.selections().primary();
        let (line, _) = buf.point(sel.head);
        let col = buf.char_count(buf.line_start(line)..sel.head);
        let kind_icon = match doc.kind {
            crate::files::Kind::Markdown => Icon::FileText,
            crate::files::Kind::Html => Icon::FileCode,
            crate::files::Kind::Text => Icon::Note,
        };
        left = left
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon(kind_icon, 12., p.fg_dim))
                    .child(doc.kind.label().to_lowercase()),
            )
            .child(sep(cx))
            .child(div().child(format!("Ln {}, Col {}", line + 1, col + 1)));
        let cursors = t.selections().len();
        if cursors > 1 {
            left = left.child(sep(cx)).child(
                div()
                    .text_color(p.accent)
                    .child(format!("{cursors} cursors")),
            );
        }
        let selected: usize = t
            .selections()
            .iter()
            .map(|s| buf.char_count(s.range()))
            .sum();
        if selected > 0 {
            left = left.child(sep(cx)).child(
                div()
                    .text_color(p.fg_muted)
                    .child(format!("{selected} selected")),
            );
        }
        if doc.is_dirty() {
            left = left.child(sep(cx)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(p.warn)
                    .child(ui::status_dot(p.warn))
                    .child("unsaved"),
            );
        }
        let counts: SharedString = if t.len() > crate::doc::HIGHLIGHT_LIMIT {
            // Counting words in 30 MB on every edit isn't worth a frame.
            format!("{:.1} MB · plain", t.len() as f64 / 1_048_576.0).into()
        } else {
            let (words, chars) = doc.counts();
            let word = if words == 1 { "word" } else { "words" };
            let unit = if chars == 1 { "char" } else { "chars" };
            format!("{words} {word} · {chars} {unit}").into()
        };
        right = right
            .child(div().child(counts))
            .child(sep(cx))
            .child(div().child(tab.view.label().to_lowercase()))
            .child(sep(cx));
        let encoding = t.encoding.label();
        let ending = t.line_ending.label();
        right = right
            .child(
                div()
                    .id("status-theme")
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.fg))
                    .child(icon(Icon::Palette, 12., p.fg_dim))
                    .child(theme_name)
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(PickTheme), cx)),
            )
            .child(sep(cx))
            .child(div().text_color(p.fg_faint).child(encoding))
            .child(sep(cx))
            .child(
                div()
                    .id("status-eol")
                    .text_color(p.fg_faint)
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.fg))
                    .tooltip(ui::tip("Switch line endings", None))
                    .child(ending)
                    .on_click(move |_, w, cx| {
                        let next: Box<dyn gpui::Action> = if ending == "LF" {
                            Box::new(crate::actions::LineEndingsCrlf)
                        } else {
                            Box::new(crate::actions::LineEndingsLf)
                        };
                        w.dispatch_action(next, cx)
                    }),
            );
    } else {
        right = right.child(
            div()
                .id("status-theme")
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .hover(|s| s.text_color(p.fg))
                .child(icon(Icon::Palette, 12., p.fg_dim))
                .child(theme_name)
                .on_click(|_, w, cx| w.dispatch_action(Box::new(PickTheme), cx)),
        );
    }
    Some(
        div()
            .id("statusbar")
            .h(px(24.))
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .bg(p.bg)
            .text_size(px(11.))
            .font_family(mono)
            .text_color(p.fg_dim)
            .child(left)
            .child(right)
            .into_any_element(),
    )
}

/// The toast, as Orbit draws its own: a card at the bottom right with a
/// hairline that drains while it waits.
pub fn render_toast(ws: &Workspace, window: &Window, cx: &App) -> Option<AnyElement> {
    let (message, error, at) = ws.toast.clone()?;
    let p = ui::palette(cx);
    let max_width = px((f32::from(window.viewport_size().width) - 40.0).clamp(0.0, 420.0));
    let done = [
        "Copied", "Opened", "Added", "Saved", "Exported", "Imported", "Reloaded", "Pinned",
    ]
    .iter()
    .any(|w| message.starts_with(w));
    let tone = if error { p.err } else { p.accent };
    let key = SharedString::from(format!("toast-{:?}", at));
    let countdown = (!ui::still()).then(|| {
        use gpui::AnimationExt;
        div()
            .absolute()
            .bottom_0()
            .left(px(10.))
            .right(px(10.))
            .h(px(1.5))
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(tone.opacity(0.55))
                    .with_animation(
                        SharedString::from(format!("toast-life-{:?}", at)),
                        gpui::Animation::new(Duration::from_millis(toast_ms(error))),
                        |d, t| d.w(gpui::relative(1.0 - t)),
                    ),
            )
    });
    let toast = div()
        .id(key)
        .relative()
        .overflow_hidden()
        .max_w(max_width)
        .px(px(12.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(10.))
        .bg(p.panel_2)
        .border_1()
        .border_color(if error {
            p.err.opacity(0.5)
        } else {
            p.line_strong
        })
        .text_size(px(12.))
        .text_color(p.fg)
        .shadow(vec![gpui::BoxShadow {
            color: p.shadow,
            offset: gpui::point(px(0.), px(6.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
        }])
        .when(error, |d| {
            d.child(icon(Icon::Warning, 14., p.err).flex_none())
        })
        .when(done && !error, |d| {
            d.child(icon(Icon::Check, 13., p.ok).flex_none())
        })
        .child(
            div()
                .flex_initial()
                .min_w_0()
                .whitespace_normal()
                .child(message),
        )
        .children(countdown);
    Some(
        div()
            .absolute()
            .bottom(px(22.))
            .right(px(20.))
            .flex()
            .flex_col()
            .items_end()
            .child(ui::animate_in(
                toast,
                SharedString::from(format!("toast-in-{:?}", at)),
                180,
                |d, t| d.opacity(t).mt(px(8. * (1. - t))),
            ))
            .into_any_element(),
    )
}
