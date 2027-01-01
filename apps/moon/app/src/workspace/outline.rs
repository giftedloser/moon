//! The outline: the document's headings beside the card, the one you're
//! reading marked, a click away from any of them.

use super::Workspace;
use crate::{files::Kind, render::markdown, settings::View};
use gpui::{div, prelude::*, px, AnyElement, Context, Window};
use regex::Regex;
use std::{rc::Rc, sync::OnceLock};
use univrs_ui::{self as ui, icon, Icon};

pub const WIDTH: f32 = 248.0;

/// (line, level, text) of every `<h1>`…`<h6>` in an HTML document.
pub fn html_headings(text: &str) -> Vec<(usize, u8, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    let re =
        RE.get_or_init(|| Regex::new(r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]\s*>").expect("regex"));
    let tag = TAG.get_or_init(|| Regex::new(r"(?s)<[^>]*>").expect("regex"));
    let (mut last, mut line) = (0, 0);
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
            line += text[last..at].matches('\n').count();
            last = at;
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

type Rows = Rc<Vec<(usize, u8, String)>>;
type Revision = (gpui::EntityId, u64, Kind);

#[derive(Default)]
pub(super) struct HeadingCache {
    ready: Option<(Revision, Rows)>,
    pending: Option<(Revision, gpui::Task<()>)>,
}

fn revision(ws: &Workspace, cx: &gpui::App) -> Option<Revision> {
    let doc = &ws.active_tab()?.doc;
    let d = doc.read(cx);
    Some((doc.entity_id(), d.text.version(), d.kind))
}

fn from_blocks(blocks: &[markdown::Block]) -> Vec<(usize, u8, String)> {
    markdown::headings(blocks)
        .into_iter()
        .map(|h| (h.line, h.level, h.text))
        .collect()
}

fn parse(kind: Kind, text: &str) -> Vec<(usize, u8, String)> {
    match kind {
        Kind::Markdown => from_blocks(&markdown::parse(text)),
        Kind::Html => html_headings(text),
        Kind::Text => vec![],
    }
}

// The palette needs an exact snapshot even if the sidebar is closed.
pub(super) fn headings(ws: &Workspace, cx: &gpui::App) -> Rows {
    let Some(key) = revision(ws, cx) else {
        return Rows::default();
    };
    if let Some((_, rows)) = ws.heading_cache.ready.as_ref().filter(|(k, _)| *k == key) {
        return rows.clone();
    }
    let Some(tab) = ws.active_tab() else {
        return Rows::default();
    };
    Rc::new(ready_rows(ws, key, cx).unwrap_or_else(|| parse(key.2, &tab.doc.read(cx).text.text())))
}

// A hidden preview can still hold an older document revision.
fn ready_rows(ws: &Workspace, key: Revision, cx: &gpui::App) -> Option<Vec<(usize, u8, String)>> {
    match key.2 {
        Kind::Text => Some(Vec::new()),
        Kind::Html => None,
        Kind::Markdown => ws
            .active_tab()?
            .render
            .as_ref()?
            .read(cx)
            .blocks_for(key.1)
            .map(from_blocks),
    }
}

fn sidebar_rows(ws: &mut Workspace, cx: &mut Context<Workspace>) -> Rows {
    let Some(key) = revision(ws, cx) else {
        return Rows::default();
    };
    if let Some((_, rows)) = ws.heading_cache.ready.as_ref().filter(|(k, _)| *k == key) {
        return rows.clone();
    }
    let Some(tab) = ws.active_tab() else {
        return Rows::default();
    };
    let buf = tab.doc.read(cx).text.buffer();
    let immediate = ready_rows(ws, key, cx)
        .or_else(|| (buf.len() <= 256 * 1024).then(|| parse(key.2, &tab.doc.read(cx).text.text())));
    if let Some(rows) = immediate {
        let rows = Rc::new(rows);
        ws.heading_cache.pending = None;
        ws.heading_cache.ready = Some((key, rows.clone()));
        return rows;
    }
    if ws
        .heading_cache
        .pending
        .as_ref()
        .is_none_or(|(k, _)| *k != key)
    {
        let rope = buf.rope().clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(220))
                .await;
            let rows = cx
                .background_executor()
                .spawn(async move { parse(key.2, &rope.to_string()) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.heading_cache.pending = None;
                if revision(ws, cx) == Some(key) {
                    ws.heading_cache.ready = Some((key, Rc::new(rows)));
                    cx.notify();
                }
            });
        });
        ws.heading_cache.pending = Some((key, task));
    }
    ws.heading_cache
        .ready
        .as_ref()
        .filter(|(k, _)| k.0 == key.0)
        .map(|(_, rows)| rows.clone())
        .unwrap_or_default()
}

pub fn render(ws: &mut Workspace, _window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let hs = sidebar_rows(ws, cx);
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
    let workspace = cx.entity().downgrade();
    let col = gpui::uniform_list("heading-rows", count, move |range, _, cx| {
        let p = ui::palette(cx);
        range
            .map(|i| {
                let (line, level, text) = hs[i].clone();
                let workspace = workspace.clone();
                let on = current == Some(i);
                div()
                    .id(("outline-row", i))
                    .w_full()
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
                    .when(on, |d| d.bg(p.accent.opacity(0.10)))
                    .when(!on, |d| d.hover(|s| s.bg(p.hover).text_color(p.fg_muted)))
                    .on_click(move |_, w, cx| {
                        let _ = workspace.update(cx, |ws, cx| ws.go_to_source_line(line, w, cx));
                    })
                    .child(div().w(px(2.)).h(px(12.)).rounded(px(1.)).bg(if on {
                        p.accent
                    } else {
                        gpui::transparent_black()
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(text))
            })
            .collect()
    })
    .size_full();
    let empty = count == 0;
    let placeholder = if ws.heading_cache.pending.is_some() {
        "Reading headings…"
    } else {
        "No headings"
    };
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
                .overflow_hidden()
                .px(px(8.))
                .py(px(8.))
                .when(!empty, |d| d.child(col))
                .when(empty, |d| {
                    d.child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(p.fg_faint)
                            .child(placeholder),
                    )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_outline_tracks_source_lines_and_skips_fences() {
        let rows = parse(Kind::Markdown, "# Intro\n\n```\n# sample\n```\n\n## End");
        assert_eq!(rows, vec![(0, 1, "Intro".into()), (6, 2, "End".into())]);
    }

    #[test]
    fn skipped_html_headings_preserve_offsets() {
        assert_eq!(
            html_headings("<h2> </h2>\n\n<h3>Here</h3><h4>Now</h4>"),
            vec![(2, 3, "Here".into()), (2, 4, "Now".into())]
        );
    }

    #[test]
    fn html_heading_text_and_lines() {
        let h = html_headings(
            "<html>\n<h1 class=x>Big <em>news</em></h1>\n<p>x</p>\n<H2>A &amp; B</H2>",
        );
        assert_eq!(h, vec![(1, 1, "Big news".into()), (3, 2, "A & B".into())]);
    }
}
