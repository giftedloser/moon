//! The outline: the document's headings beside the card, the one you're
//! reading marked, a click away from any of them.

use super::Workspace;
use crate::{files::Kind, render::markdown, settings::View};
use gpui::{div, prelude::*, px, AnyElement, Context, SharedString, Window};
use regex::Regex;
use std::sync::OnceLock;
use univrs_ui::{self as ui, icon, Icon};

pub const WIDTH: f32 = 248.0;

/// (line, level, text) of every `<h1>`…`<h6>` in an HTML document.
pub fn html_headings(text: &str) -> Vec<(usize, u8, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    let re =
        RE.get_or_init(|| Regex::new(r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]\s*>").expect("regex"));
    let tag = TAG.get_or_init(|| Regex::new(r"(?s)<[^>]*>").expect("regex"));
    re.captures_iter(text)
        .filter_map(|c| {
            let level: u8 = c[1].parse().ok()?;
            let inner = tag.replace_all(&c[2], "");
            let t = decode_entities(
                inner
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .trim(),
            );
            if t.is_empty() {
                return None;
            }
            let at = c.get(0)?.start();
            let line = text[..at].matches('\n').count();
            Some((line, level, t))
        })
        .collect()
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// Headings of the active document, as (line, level, text).
pub fn headings(ws: &Workspace, cx: &gpui::App) -> Vec<(usize, u8, String)> {
    let Some(t) = ws.active_tab() else {
        return vec![];
    };
    let d = t.doc.read(cx);
    match d.kind {
        Kind::Markdown => match t.render.as_ref() {
            // The render view has already parsed it.
            Some(r) => markdown::headings(r.read(cx).blocks())
                .into_iter()
                .map(|h| (h.line, h.level, h.text))
                .collect(),
            None => markdown::headings(&markdown::parse(&d.text.text()))
                .into_iter()
                .map(|h| (h.line, h.level, h.text))
                .collect(),
        },
        Kind::Html => html_headings(&d.text.text()),
        Kind::Text => vec![],
    }
}

pub fn render(ws: &mut Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let hs = headings(ws, cx);
    // The heading you're reading: the last one above the top of the view.
    let top = ws
        .active_tab()
        .map(|t| match (t.view, &t.render) {
            (View::Render, Some(r)) => r.read(cx).top_line(),
            _ => t.editor.read(cx).top_line(cx),
        })
        .unwrap_or(0.0);
    let current = hs
        .iter()
        .rposition(|(l, ..)| (*l as f32) <= top + 0.5)
        .or((!hs.is_empty()).then_some(0));
    let min_level = hs.iter().map(|h| h.1).min().unwrap_or(1);
    let count = hs.len();
    let mut col = div().flex().flex_col().gap(px(1.));
    for (i, (line, level, text)) in hs.into_iter().enumerate() {
        let on = current == Some(i);
        col = col.child(
            div()
                .id(SharedString::from(format!("ol-{i}")))
                .h(px(25.))
                .pl(px(10. + (level - min_level) as f32 * 12.))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(if on { p.fg } else { p.fg_dim })
                .when(on, |d| d.bg(p.panel_2))
                .when(!on, |d| d.hover(|s| s.bg(p.hover).text_color(p.fg_muted)))
                .on_click(cx.listener(move |ws, _, w, cx| ws.go_to_source_line(line, w, cx)))
                .child(div().w(px(2.)).h(px(12.)).rounded(px(1.)).bg(if on {
                    p.accent
                } else {
                    gpui::transparent_black()
                }))
                .child(div().flex_1().min_w_0().truncate().child(text)),
        );
    }
    let empty = current.is_none() && col_is_empty(ws, cx);
    ui::panel_card(cx)
        .id("outline")
        .w_full()
        .h_full()
        .flex_none()
        .child(
            div()
                .h(px(40.))
                .flex_none()
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(p.line)
                .child(icon(Icon::Outline, 13., p.fg_dim))
                .child(
                    div()
                        .flex_1()
                        .font_family(ui::display_font(cx))
                        .text_size(px(15.))
                        .text_color(p.fg_muted)
                        .child("Outline"),
                )
                .when(count > 0, |d| {
                    d.child(
                        div()
                            .text_size(px(10.5))
                            .font_family(ui::mono_font(cx))
                            .text_color(p.fg_faint)
                            .child(count.to_string()),
                    )
                }),
        )
        .child(
            div()
                .id("outline-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .py(px(8.))
                .child(col)
                .when(empty, |d| {
                    d.child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(p.fg_faint)
                            .child("No headings"),
                    )
                }),
        )
        .into_any_element()
}

fn col_is_empty(ws: &Workspace, cx: &gpui::App) -> bool {
    headings(ws, cx).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_heading_text_and_lines() {
        let h = html_headings(
            "<html>\n<h1 class=x>Big <em>news</em></h1>\n<p>x</p>\n<H2>A &amp; B</H2>",
        );
        assert_eq!(h, vec![(1, 1, "Big news".into()), (3, 2, "A & B".into())]);
    }
}
