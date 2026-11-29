//! The `moon` protocol: how an HTML document and the files beside it reach
//! the browser engine.
//!
//! Each open HTML document gets a token. `moon://…/doc/<token>/<path>`
//! serves the document itself from its live text (so unsaved edits
//! render) and any other file from inside the document's folder, never
//! from above it: paths are made canonical and checked before reading,
//! so `..` and links can't step out. Nothing else on disk is reachable.

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone)]
struct Site {
    /// The document's folder (canonical), or None for a draft.
    folder: Option<PathBuf>,
    /// The document's file name, served from `html` below.
    name: String,
    html: Arc<str>,
}

fn sites() -> &'static Mutex<HashMap<String, Site>> {
    static S: OnceLock<Mutex<HashMap<String, Site>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// The URL scheme prefix as the engine sees it.
pub fn origin() -> &'static str {
    // WebView2 serves custom protocols as http://<name>.localhost.
    if cfg!(windows) {
        "http://moon.localhost"
    } else {
        "moon://localhost"
    }
}

/// Publish (or update) a document; returns its URL.
pub fn publish(token: &str, folder: Option<&Path>, name: &str, html: Arc<str>) -> String {
    let folder = folder.and_then(|f| crate::files::canonical(f).ok());
    let name = if name.is_empty() {
        "index.html".into()
    } else {
        name.to_string()
    };
    let url = format!("{}/doc/{token}/{}", origin(), encode(&name));
    if let Ok(mut s) = sites().lock() {
        s.insert(token.to_string(), Site { folder, name, html });
    }
    url
}

pub fn unpublish(token: &str) {
    if let Ok(mut s) = sites().lock() {
        s.remove(token);
    }
}

/// Is this URL one of ours?
pub fn is_ours(url: &str) -> bool {
    url.starts_with(&format!("{}/", origin())) || url == origin()
}

/// A fresh unguessable token: 128 bits from the operating system's
/// secure random generator.
pub fn token() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        // No secure randomness: refuse to hand out a guessable token.
        panic!("moon: the system's secure random generator is unavailable");
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Compare secrets without leaking where they differ.
pub fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// What a request is for (its `Sec-Fetch-Dest`) may load a file: things a
/// page displays or runs. `empty` (a script's own `fetch`/XHR) may not, so a
/// page can't read the files beside it and send them anywhere. Engines that
/// don't send the header are judged by file type alone.
pub fn dest_allowed(dest: Option<&str>) -> bool {
    match dest {
        None => true,
        Some(d) => matches!(
            d,
            "document"
                | "iframe"
                | "frame"
                | "image"
                | "script"
                | "style"
                | "font"
                | "audio"
                | "video"
                | "track"
        ),
    }
}

/// Answer a request path (`/doc/<token>/<file>`) for the view that owns
/// `owner`: (status, mime, body). Another view's token is refused, and so
/// is a script's own fetch of anything but the page.
pub fn respond(
    owner: &str,
    path: &str,
    dest: Option<&str>,
) -> (u16, &'static str, Cow<'static, [u8]>) {
    let not_found = (404, "text/plain", Cow::Borrowed(&b"Not found"[..]));
    let path = path.split(['?', '#']).next().unwrap_or("");
    let Some(rest) = path.strip_prefix("/doc/") else {
        return not_found;
    };
    let Some((token, file)) = rest.split_once('/') else {
        return not_found;
    };
    if !same_secret(token, owner) {
        return not_found;
    }
    let site = match sites().lock() {
        Ok(s) => s.get(token).cloned(),
        Err(_) => None,
    };
    let Some(site) = site else {
        return not_found;
    };
    let file = decode(file);
    if file == site.name || file.is_empty() {
        return (
            200,
            "text/html; charset=utf-8",
            Cow::Owned(site.html.as_bytes().to_vec()),
        );
    }
    if !dest_allowed(dest) {
        return not_found;
    }
    let Some(folder) = site.folder else {
        return not_found;
    };
    // Only the kinds of files a page uses: not a stray .env or key file.
    let mime = mime_for(&file);
    if mime == "application/octet-stream" {
        return not_found;
    }
    match read_inside(&folder, &file) {
        Some(bytes) => (200, mime, Cow::Owned(bytes)),
        None => not_found,
    }
}

/// Read `rel` under `folder`, refusing anything that resolves outside it.
pub fn read_inside(folder: &Path, rel: &str) -> Option<Vec<u8>> {
    // No drive, root, UNC share or stream: checked before touching disk.
    let joined = folder.join(crate::files::safe_relative(rel)?);
    let canon = crate::files::canonical(&joined).ok()?;
    if !canon.starts_with(folder) {
        return None;
    }
    let meta = std::fs::metadata(&canon).ok()?;
    if !meta.is_file() || meta.len() > crate::files::MAX_BYTES {
        return None;
    }
    std::fs::read(&canon).ok()
}

pub fn mime_for(file: &str) -> &'static str {
    let ext = file.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Percent-decode a URL path.
pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_live_html_and_only_files_inside() {
        let dir = std::env::temp_dir().join(format!("moon-serve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("site").join("css")).unwrap();
        std::fs::write(dir.join("site").join("css").join("a b.css"), "p{}").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let site = dir.join("site");
        let url = publish("t1", Some(&site), "page one.html", "<p>live</p>".into());
        assert!(url.ends_with("/doc/t1/page%20one.html"));
        let (s, m, b) = respond("t1", "/doc/t1/page%20one.html", None);
        assert_eq!(
            (s, m, &*b),
            (200, "text/html; charset=utf-8", &b"<p>live</p>"[..])
        );
        let (s, m, b) = respond("t1", "/doc/t1/css/a%20b.css?v=2", Some("style"));
        assert_eq!((s, m, &*b), (200, "text/css; charset=utf-8", &b"p{}"[..]));
        assert_eq!(respond("t1", "/doc/t1/../secret.txt", None).0, 404);
        assert_eq!(respond("t1", "/doc/t1/%2e%2e/secret.txt", None).0, 404);
        std::fs::write(site.join("keys.env"), "x").unwrap();
        assert_eq!(respond("t1", "/doc/t1/keys.env", None).0, 404);
        // A script's fetch can't read files beside the page.
        assert_eq!(respond("t1", "/doc/t1/css/a%20b.css", Some("empty")).0, 404);
        assert_eq!(
            respond("t1", "/doc/t1/%5C%5Chost%5Cshare%5Ca.css", Some("style")).0,
            404
        );
        assert_eq!(respond("other", "/doc/t1/page%20one.html", None).0, 404);
        assert_eq!(respond("nope", "/doc/nope/x.css", None).0, 404);
        unpublish("t1");
        assert_eq!(respond("t1", "/doc/t1/page%20one.html", None).0, 404);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
