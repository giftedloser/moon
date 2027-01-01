//! Export a document as one standalone HTML file, styled in the active
//! theme's colours (no scripts, no outside requests: it opens anywhere and
//! prints cleanly).

use crate::files::Kind;
use pulldown_cmark::{html, Parser};
use std::path::Path;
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

/// An address as a browser reads it: it drops tabs and line breaks, and the
/// spaces around it.
fn plain(url: &str) -> String {
    let url: String = url.chars().filter(|c| !c.is_control()).collect();
    url.trim().to_string()
}

/// A link worth keeping in an exported page.
fn safe_link(url: &str) -> bool {
    let l = plain(url).to_ascii_lowercase();
    l.starts_with("http://")
        || l.starts_with("https://")
        || l.starts_with("mailto:")
        || l.starts_with('#')
        || crate::files::safe_relative(&l).is_some()
}

/// A complete HTML page for a Markdown or text document. Its pictures stay
/// beside it.
pub fn page(title: &str, kind: Kind, source: &str, p: &Palette, reading_width: f32) -> String {
    // Only from beside the document: a page that opens anywhere shouldn't
    // call out to the network, or to a `\\host` share.
    let beside = |url: &str| {
        let url = plain(url);
        crate::files::safe_relative(&url).map(|_| url)
    };
    build(title, kind, source, p, reading_width, &beside)
}

/// `picture` gives the address to show each picture from, or none.
fn build(
    title: &str,
    kind: Kind,
    source: &str,
    p: &Palette,
    reading_width: f32,
    picture: &dyn Fn(&str) -> Option<String>,
) -> String {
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
                    pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image {
                        link_type,
                        dest_url,
                        title,
                        id,
                    }) => pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image {
                        link_type,
                        dest_url: picture(&dest_url).unwrap_or_default().into(),
                        title,
                        id,
                    }),
                    other => other,
                });
            html::push_html(&mut out, events);
            out
        }
        // Printed from its code.
        Kind::Html => format!("<pre><code>{}</code></pre>", escape(source)),
        Kind::Text => source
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
@media print {{
  :root {{ color-scheme: light; }}
  body {{ background: #fff; color: #111; font-size: 11.5pt; line-height: 1.55; }}
  main {{ max-width: none; margin: 0; padding: 0; }}
  a, blockquote {{ color: #111; }}
  h1, h2, th, td, pre {{ border-color: #bbb; }}
  h1, h2, h3, h4, h5, h6 {{ break-after: avoid; }}
  code, pre, th {{ background: #f3f3f3; }}
  pre {{ white-space: pre-wrap; overflow-wrap: anywhere; }}
  tr, img {{ break-inside: avoid; }}
}}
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

/// A path as a `file:` address.
pub fn file_url(path: &Path) -> String {
    let mut url = String::from("file:///");
    for b in path.to_string_lossy().trim_start_matches('/').bytes() {
        match b {
            b'\\' => url.push('/'),
            b'/' | b':' | b'-' | b'_' | b'.' | b'~' => url.push(b as char),
            b if b.is_ascii_alphanumeric() => url.push(b as char),
            b => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

/// A picture beside the document in `folder`, as an address that holds it.
fn embedded(folder: &Path, url: &str) -> Option<String> {
    use base64::Engine;
    let file = url.split(['?', '#']).next()?;
    let file = crate::render::view::percent_decode(file);
    let mime = crate::render::serve::mime_for(&file);
    if !mime.starts_with("image/") {
        return None;
    }
    let bytes = crate::render::serve::read_inside(folder, &file)?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{data}"))
}

/// `page` for the printer: it carries the pictures beside the document in
/// `folder`, so it needs nothing else from disk or network, and opens the
/// print dialog itself. `nonce` lets only that one script run.
pub fn print_page(
    title: &str,
    kind: Kind,
    source: &str,
    p: &Palette,
    folder: Option<&Path>,
    nonce: &str,
) -> String {
    let folder = folder.and_then(|f| crate::files::canonical(f).ok());
    let picture = |url: &str| embedded(folder.as_ref()?, url);
    // The first of each is the page's own: its text comes after, escaped.
    build(title, kind, source, p, 760.0, &picture)
        .replacen(
            "img-src 'self' data:",
            &format!("img-src data:; script-src 'nonce-{nonce}'"),
            1,
        )
        .replacen(
            "</head>",
            &format!(
                "<script nonce=\"{nonce}\">addEventListener(\"load\", () => print());</script>\n</head>"
            ),
            1,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printing_carries_pictures_and_runs_only_its_own_script() {
        let p = Palette::from_theme(&univrs_core::theme::builtin()[0], 1.0);
        let root = std::env::temp_dir().join(format!("moon-pictures-{}", std::process::id()));
        let folder = root.join("my notes");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a b.png"), b"abc").unwrap();
        std::fs::write(folder.join("key.txt"), b"abc").unwrap();
        std::fs::write(root.join("out.png"), b"abc").unwrap();
        let print =
            |kind, source: &str| print_page("</head>", kind, source, &p, Some(&folder), "n0");
        let md = print(Kind::Markdown, "![x](a%20b.png)\n\n<script>x()</script>");
        assert!(md.contains("src=\"data:image/png;base64,YWJj\""));
        assert!(!md.contains("file:"));
        // Nothing outside the folder, that isn't a picture, or elsewhere.
        for bad in [
            "../out.png",
            "key.txt",
            "\\\\\\\\host\\share\\a.png",
            "//host/a.png",
            "&#9;\\\\\\\\host\\a.png",
            "/&#10;/host/a.png",
            "file:///C:/a.png",
            "https://t.example/a.png",
        ] {
            for page in [
                print(Kind::Markdown, &format!("![x](<{bad}>)")),
                page("t", Kind::Markdown, &format!("![x](<{bad}>)"), &p, 760.0),
            ] {
                assert!(!page.contains("data:image"), "{bad}");
                assert!(!page.contains("host"), "{bad}");
                assert!(!page.contains("t.example"), "{bad}");
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
        assert!(md.contains("script-src 'nonce-n0'"));
        assert_eq!(md.matches("<script").count(), 1);
        assert_eq!(md.matches("</head>").count(), 1);
        // HTML prints as its code, and exports still run nothing.
        let html = print(Kind::Html, "<p>\n  hi</p>");
        assert!(html.contains("<pre><code>&lt;p&gt;\n  hi&lt;/p&gt;</code></pre>"));
        assert!(!page("t", Kind::Text, "a", &p, 760.0).contains("<script"));
    }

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
