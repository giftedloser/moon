//! Export a document as one standalone HTML file, styled in the active
//! theme's colours (no scripts, no outside requests: it opens anywhere and
//! prints cleanly).

use crate::files::Kind;
use pulldown_cmark::{html, Parser};
use univrs_ui::Palette;

fn css_color(c: gpui::Hsla) -> String {
    let rgba = gpui::Rgba::from(c);
    format!(
        "rgba({},{},{},{:.3})",
        (rgba.r * 255.0).round(),
        (rgba.g * 255.0).round(),
        (rgba.b * 255.0).round(),
        rgba.a
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A link worth keeping in an exported page.
fn safe_link(url: &str) -> bool {
    let l = url.trim().to_ascii_lowercase();
    l.starts_with("http://")
        || l.starts_with("https://")
        || l.starts_with("mailto:")
        || l.starts_with('#')
        || (!l.contains(':') && !l.starts_with("//"))
}

/// A complete HTML page for a Markdown or text document.
pub fn page(title: &str, kind: Kind, source: &str, p: &Palette, reading_width: f32) -> String {
    let body = match kind {
        Kind::Markdown => {
            let mut out = String::new();
            // Raw HTML in the source is escaped, never passed through.
            let events =
                Parser::new_ext(source, crate::render::markdown::options()).map(|e| match e {
                    pulldown_cmark::Event::Html(h) | pulldown_cmark::Event::InlineHtml(h) => {
                        pulldown_cmark::Event::Text(h)
                    }
                    // Links only to the web, mail, anchors and relative
                    // paths: no javascript: or data: to click on.
                    pulldown_cmark::Event::Start(pulldown_cmark::Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        id,
                    }) => pulldown_cmark::Event::Start(pulldown_cmark::Tag::Link {
                        link_type,
                        dest_url: if safe_link(&dest_url) {
                            dest_url
                        } else {
                            "".into()
                        },
                        title,
                        id,
                    }),
                    // Images only from beside the document: a page that opens
                    // anywhere shouldn't call out to the network.
                    pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image {
                        link_type,
                        dest_url,
                        title,
                        id,
                    }) => pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image {
                        link_type,
                        dest_url: if !dest_url.contains(':') && !dest_url.starts_with("//") {
                            dest_url
                        } else {
                            "".into()
                        },
                        title,
                        id,
                    }),
                    other => other,
                });
            html::push_html(&mut out, events);
            out
        }
        _ => source
            .split("\n\n")
            .map(|para| format!("<p>{}</p>", escape(para).replace('\n', "<br>")))
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let (bg, fg, muted, line, accent, code_bg) = (
        css_color(univrs_ui::hsla(p.term_bg)),
        css_color(univrs_ui::hsla(p.term_fg)),
        css_color(p.fg_muted),
        css_color(p.line),
        css_color(p.accent),
        css_color(p.panel_2),
    );
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="generator" content="Moon">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:">
<title>{title}</title>
<style>
:root {{ color-scheme: {scheme}; }}
body {{ margin: 0; background: {bg}; color: {fg}; font: 17px/1.7 Georgia, "Iowan Old Style", "Times New Roman", serif; }}
main {{ max-width: {width}px; margin: 56px auto 120px; padding: 0 28px; }}
h1, h2 {{ font-weight: 400; line-height: 1.25; border-bottom: 1px solid {line}; padding-bottom: 8px; }}
h1 {{ font-size: 2em; }} h2 {{ font-size: 1.45em; margin-top: 1.8em; }}
h3, h4, h5, h6 {{ font-family: system-ui, sans-serif; }}
a {{ color: {accent}; text-decoration-color: {accent}66; }}
code, pre {{ font-family: ui-monospace, "Cascadia Mono", Consolas, monospace; font-size: .86em; }}
code {{ background: {code_bg}; padding: .1em .35em; border-radius: 4px; }}
pre {{ background: {code_bg}; padding: 14px 16px; border-radius: 8px; border: 1px solid {line}; overflow-x: auto; }}
pre code {{ background: none; padding: 0; }}
blockquote {{ margin: 0; padding-left: 16px; border-left: 2px solid {accent}; color: {muted}; }}
table {{ border-collapse: collapse; width: 100%; }}
th, td {{ border: 1px solid {line}; padding: 7px 12px; text-align: left; }}
th {{ background: {code_bg}; }}
img {{ max-width: 100%; border-radius: 8px; }}
hr {{ border: 0; border-top: 1px solid {line}; margin: 2em 0; }}
input[type=checkbox] {{ accent-color: {accent}; }}
@media print {{ body {{ background: #fff; color: #111; }} main {{ margin: 0 auto; }} a {{ color: #111; }} }}
</style>
</head>
<body>
<main>
{body}
</main>
</body>
</html>
"#,
        title = escape(title),
        scheme = if p.light { "light" } else { "dark" },
        width = reading_width.round() as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_exports_without_raw_html() {
        let p = Palette::from_theme(&univrs_core::theme::builtin()[0], 1.0);
        let page = page(
            "Notes <1>",
            Kind::Markdown,
            "# Hi\n\n<script>x()</script>\n\n- [x] done\n",
            &p,
            760.0,
        );
        assert!(page.contains("<h1>Hi</h1>"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(!page.contains("<script>"));
        assert!(page.contains("<title>Notes &lt;1&gt;</title>"));
        let p2 = super::page(
            "x",
            Kind::Markdown,
            "[a](javascript:alert(1)) ![i](https://t.example/p.png) [b](https://ok.example)",
            &p,
            760.0,
        );
        assert!(!p2.contains("javascript:"));
        assert!(!p2.contains("t.example"));
        assert!(p2.contains("https://ok.example"));
        assert!(p2.contains("Content-Security-Policy"));
        let t = super::page("t", Kind::Text, "a\nb\n\nc", &p, 760.0);
        assert!(t.contains("<p>a<br>b</p>"));
    }
}
