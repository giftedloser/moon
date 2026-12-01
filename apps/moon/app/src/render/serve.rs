//! The `moon` protocol: how an HTML document and the files beside it reach
//! the browser engine.
//!
//! Each open HTML document gets a token. `moon://…/doc/<token>/<path>`
//! serves the document itself from its live text (so unsaved edits
//! render) and any other file from inside the document's folder, never
//! from above it: paths are made canonical and checked before reading,
//! so `..` and links can't step out. Nothing else on disk is reachable.
//!
//! Every page (the document, and any HTML or SVG beside it) is served
//! sandboxed: `Content-Security-Policy: sandbox allow-scripts` gives it an
//! opaque origin, so its scripts can't read the files beside it, not an
//! image drawn on a canvas, not a page loaded in a frame. Network requests
//! from scripts are refused too (`connect-src 'none'`) unless you allow
//! them for that document.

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
    /// The document's scripts may make network requests.
    allow_network: bool,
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
pub fn publish(
    token: &str,
    folder: Option<&Path>,
    name: &str,
    html: Arc<str>,
    allow_network: bool,
) -> String {
    let folder = folder.and_then(|f| crate::files::canonical(f).ok());
    let name = if name.is_empty() {
        "index.html".into()
    } else {
        name.to_string()
    };
    let url = format!("{}/doc/{token}/{}", origin(), encode(&name));
    if let Ok(mut s) = sites().lock() {
        s.insert(
            token.to_string(),
            Site {
                folder,
                name,
                html,
                allow_network,
            },
        );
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

/// The policy every page is served with: no origin of its own (so it can't
/// read the files beside it), and no network for its scripts unless the
/// document allows it.
pub fn page_policy(allow_network: bool) -> &'static str {
    if allow_network {
        "sandbox allow-scripts"
    } else {
        "sandbox allow-scripts; connect-src 'none'"
    }
}

/// What to send back for one request.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub mime: &'static str,
    pub body: Cow<'static, [u8]>,
    /// `Content-Security-Policy`, for pages (HTML and SVG).
    pub policy: Option<&'static str>,
    /// `Access-Control-Allow-Origin: *`. A sandboxed page has no origin,
    /// so the engine fetches module scripts and fonts with CORS; only those
    /// get it, never images or pages, which would make them readable again.
    pub cors: bool,
}

impl Reply {
    fn not_found() -> Reply {
        Reply {
            status: 404,
            mime: "text/plain",
            body: Cow::Borrowed(&b"Not found"[..]),
            policy: None,
            cors: false,
        }
    }
}

/// Answer a request path (`/doc/<token>/<file>`) for the view that owns
/// `owner`. Another view's token is refused, and so is a script's own
/// fetch of anything but the page (where the engine says which it is).
pub fn respond(owner: &str, path: &str, dest: Option<&str>) -> Reply {
    let not_found = Reply::not_found();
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
    let policy = page_policy(site.allow_network);
    if file == site.name || file.is_empty() {
        return Reply {
            status: 200,
            mime: "text/html; charset=utf-8",
            body: Cow::Owned(site.html.as_bytes().to_vec()),
            policy: Some(policy),
            cors: false,
        };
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
        Some(bytes) => Reply {
            status: 200,
            mime,
            body: Cow::Owned(bytes),
            policy: is_page(mime).then_some(policy),
            cors: needs_cors(mime),
        },
        None => not_found,
    }
}

/// Types that can run scripts when loaded as a page or in a frame.
fn is_page(mime: &str) -> bool {
    mime.starts_with("text/html") || mime == "image/svg+xml"
}

/// Types a sandboxed page can only load with CORS: module scripts and fonts.
fn needs_cors(mime: &str) -> bool {
    mime.starts_with("text/javascript") || mime.starts_with("font/")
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

    fn get(owner: &str, path: &str, dest: Option<&str>) -> (u16, &'static str, Vec<u8>) {
        let r = respond(owner, path, dest);
        (r.status, r.mime, r.body.into_owned())
    }

    #[test]
    fn serves_live_html_and_only_files_inside() {
        let dir = std::env::temp_dir().join(format!("moon-serve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("site").join("css")).unwrap();
        std::fs::write(dir.join("site").join("css").join("a b.css"), "p{}").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let site = dir.join("site");
        let url = publish(
            "t1",
            Some(&site),
            "page one.html",
            "<p>live</p>".into(),
            false,
        );
        assert!(url.ends_with("/doc/t1/page%20one.html"));
        assert_eq!(
            get("t1", "/doc/t1/page%20one.html", None),
            (200, "text/html; charset=utf-8", b"<p>live</p>".to_vec())
        );
        assert_eq!(
            get("t1", "/doc/t1/css/a%20b.css?v=2", Some("style")),
            (200, "text/css; charset=utf-8", b"p{}".to_vec())
        );
        assert_eq!(get("t1", "/doc/t1/../secret.txt", None).0, 404);
        assert_eq!(get("t1", "/doc/t1/%2e%2e/secret.txt", None).0, 404);
        std::fs::write(site.join("keys.env"), "x").unwrap();
        assert_eq!(get("t1", "/doc/t1/keys.env", None).0, 404);
        // A script's fetch can't read files beside the page.
        assert_eq!(get("t1", "/doc/t1/css/a%20b.css", Some("empty")).0, 404);
        assert_eq!(
            get("t1", "/doc/t1/%5C%5Chost%5Cshare%5Ca.css", Some("style")).0,
            404
        );
        assert_eq!(get("other", "/doc/t1/page%20one.html", None).0, 404);
        assert_eq!(get("nope", "/doc/nope/x.css", None).0, 404);
        unpublish("t1");
        assert_eq!(get("t1", "/doc/t1/page%20one.html", None).0, 404);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The test page in `apps/moon/app/tests/preview-isolation` as Moon
    /// serves it: every page sandboxed with no network, the image and the
    /// page beside it without CORS (so a sandboxed script can't read them),
    /// and nothing but scripts and fonts given CORS.
    #[test]
    fn pages_are_sandboxed_and_siblings_stay_unreadable() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("preview-isolation");
        let html = std::fs::read_to_string(folder.join("index.html")).unwrap();
        publish("iso", Some(&folder), "index.html", html.into(), false);
        let page = respond("iso", "/doc/iso/index.html", None);
        assert_eq!(page.status, 200);
        assert_eq!(
            page.policy,
            Some("sandbox allow-scripts; connect-src 'none'")
        );
        assert!(!page.cors);
        let image = respond("iso", "/doc/iso/sibling.png", Some("image"));
        assert_eq!((image.status, image.mime), (200, "image/png"));
        assert!(!image.cors && image.policy.is_none());
        let sibling = respond("iso", "/doc/iso/sibling.html", Some("iframe"));
        assert_eq!(sibling.status, 200);
        assert!(!sibling.cors);
        // Loaded on its own, the page beside it is sandboxed too.
        assert_eq!(sibling.policy, page.policy);
        let script = respond("iso", "/doc/iso/module.js", Some("script"));
        assert_eq!(script.status, 200);
        assert!(script.cors && script.policy.is_none());

        // "Allow network" drops only the network rule.
        let html = std::fs::read_to_string(folder.join("index.html")).unwrap();
        publish("iso", Some(&folder), "index.html", html.into(), true);
        assert_eq!(
            respond("iso", "/doc/iso/index.html", None).policy,
            Some("sandbox allow-scripts")
        );
        assert_eq!(
            respond("iso", "/doc/iso/sibling.html", None).policy,
            Some("sandbox allow-scripts")
        );
        unpublish("iso");
    }

    #[test]
    fn only_scripts_and_fonts_get_cors() {
        for (file, cors, page) in [
            ("a.js", true, false),
            ("a.mjs", true, false),
            ("a.woff2", true, false),
            ("a.ttf", true, false),
            ("a.png", false, false),
            ("a.svg", false, true),
            ("a.html", false, true),
            ("a.css", false, false),
            ("a.mp4", false, false),
        ] {
            let mime = mime_for(file);
            assert_eq!(needs_cors(mime), cors, "{file}");
            assert_eq!(is_page(mime), page, "{file}");
        }
    }
}
