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
//! from scripts are refused too (`connect-src 'none'`).
//!
//! A page you trust gets an origin of its own (storage, cookies, canvas
//! and WebGL work), the network, and its scripts may fetch the files in
//! its folder, data and model types included. What stays the same either
//! way: only files inside the document's folder, only web file types, and
//! each document on its own host (`moon.<token>.localhost`), so one page
//! can't read another's files or storage.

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
    /// You trust this page: it gets an origin, the network and its files.
    trusted: bool,
}

fn sites() -> &'static Mutex<HashMap<String, Site>> {
    static S: OnceLock<Mutex<HashMap<String, Site>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// One document's origin as the engine sees it: a host of its own, so a
/// trusted page's storage and files are its alone.
pub fn origin(token: &str) -> String {
    // WebView2 serves custom protocols as http://<name>.<anything>.
    if cfg!(windows) {
        format!("http://moon.{token}.localhost")
    } else {
        format!("moon://{token}.localhost")
    }
}

/// Publish (or update) a document; returns its URL.
pub fn publish(
    token: &str,
    folder: Option<&Path>,
    name: &str,
    html: Arc<str>,
    trusted: bool,
) -> String {
    let folder = folder.and_then(|f| crate::files::canonical(f).ok());
    let name = if name.is_empty() {
        "index.html".into()
    } else {
        name.to_string()
    };
    let url = format!("{}/doc/{token}/{}", origin(token), encode(&name));
    if let Ok(mut s) = sites().lock() {
        s.insert(
            token.to_string(),
            Site {
                folder,
                name,
                html,
                trusted,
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

/// Is this URL the document's own (the one with this token)?
pub fn is_ours(token: &str, url: &str) -> bool {
    let origin = origin(token);
    url.starts_with(&format!("{origin}/")) || url == origin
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
/// don't send the header are judged by file type alone. A trusted page's
/// scripts may also fetch (`empty`).
pub fn dest_allowed(dest: Option<&str>, trusted: bool) -> bool {
    match dest {
        None => true,
        Some("empty") => trusted,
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

/// The policy a page is served with. Untrusted: no origin of its own (so it
/// can't read the files beside it) and no network for its scripts. Trusted:
/// an origin (its own host), forms, dialogs, popups and downloads, and the
/// network.
pub fn page_policy(trusted: bool) -> &'static str {
    if trusted {
        "sandbox allow-scripts allow-same-origin allow-forms allow-modals allow-popups allow-downloads"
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
    /// A trusted page's images, video and audio get it too, for canvas and
    /// WebGL.
    pub cors: bool,
    /// Refused only because the page isn't trusted: trusting it would
    /// serve this file (so Moon can offer to).
    pub blocked: bool,
}

impl Reply {
    fn not_found() -> Reply {
        Reply {
            status: 404,
            mime: "text/plain",
            body: Cow::Borrowed(&b"Not found"[..]),
            policy: None,
            cors: false,
            blocked: false,
        }
    }
}

/// Answer a request path (`/doc/<token>/<file>`) for the view that owns
/// `owner`. Another view's token is refused, and so is an untrusted page's
/// own fetch of anything but the page (where the engine says which it is).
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
    let reply = serve_file(&site, &file, dest, site.trusted);
    if reply.status == 404 && !site.trusted && serve_file(&site, &file, dest, true).status == 200 {
        return Reply {
            blocked: true,
            ..reply
        };
    }
    reply
}

/// One file of a site, as a page with or without trust would get it.
fn serve_file(site: &Site, file: &str, dest: Option<&str>, trusted: bool) -> Reply {
    let not_found = Reply::not_found();
    let policy = page_policy(trusted);
    if file == site.name || file.is_empty() {
        return Reply {
            status: 200,
            mime: "text/html; charset=utf-8",
            body: Cow::Owned(site.html.as_bytes().to_vec()),
            policy: Some(policy),
            cors: false,
            blocked: false,
        };
    }
    if !dest_allowed(dest, trusted) {
        return not_found;
    }
    let Some(folder) = &site.folder else {
        return not_found;
    };
    // Only the kinds of files a page uses: not a stray .env or key file.
    let Some(mime) = mime_of(file, trusted) else {
        return not_found;
    };
    match read_inside(folder, file) {
        Some(bytes) => Reply {
            status: 200,
            mime,
            body: Cow::Owned(bytes),
            policy: is_page(mime).then_some(policy),
            cors: needs_cors(mime) || (trusted && is_media(mime)),
            blocked: false,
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

/// Images, video and audio: a trusted page reads them on a canvas or as
/// WebGL textures.
fn is_media(mime: &str) -> bool {
    mime.starts_with("image/") || mime.starts_with("video/") || mime.starts_with("audio/")
}

/// The type a file is served as, or None when it isn't served at all.
/// Data, model and animation files only for a trusted page.
fn mime_of(file: &str, trusted: bool) -> Option<&'static str> {
    match mime_for(file) {
        "application/octet-stream" if trusted => trusted_mime(file),
        "application/octet-stream" => None,
        m => Some(m),
    }
}

/// What a trusted page's scripts load besides web files: data, WebAssembly,
/// 3D models and textures, and Lottie animations.
fn trusted_mime(file: &str) -> Option<&'static str> {
    let ext = file.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    Some(match ext.as_str() {
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "xml" => "application/xml",
        "md" => "text/markdown; charset=utf-8",
        "wasm" => "application/wasm",
        "gltf" => "model/gltf+json",
        "glb" => "model/gltf-binary",
        "bin" => "application/octet-stream",
        "hdr" => "image/vnd.radiance",
        "ktx2" => "image/ktx2",
        "lottie" => "application/zip",
        _ => return None,
    })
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

        unpublish("iso");
    }

    const TRUSTED: &str =
        "sandbox allow-scripts allow-same-origin allow-forms allow-modals allow-popups allow-downloads";
    const UNTRUSTED: &str = "sandbox allow-scripts; connect-src 'none'";

    /// A page beside data, an image, a .env, and a secret above its folder,
    /// published under `token` with or without trust.
    fn trust_site(token: &str, trusted: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("moon-trust-{}-{token}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = dir.join("site");
        std::fs::create_dir_all(site.join("data")).unwrap();
        std::fs::write(site.join("data").join("a.json"), r#"{"a":1}"#).unwrap();
        std::fs::write(site.join("pic.png"), b"png").unwrap();
        std::fs::write(site.join(".env"), "KEY=x").unwrap();
        std::fs::write(dir.join("outside.json"), "{}").unwrap();
        publish(token, Some(&site), "index.html", "<p>x</p>".into(), trusted);
        dir
    }

    #[test]
    fn untrusted_page_is_sandboxed_as_before() {
        let dir = trust_site("untr", false);
        let page = respond("untr", "/doc/untr/index.html", None);
        assert_eq!(page.policy, Some(UNTRUSTED));
        // A script's fetch of a .json inside the folder: refused, and
        // flagged so Moon can offer trust.
        let json = respond("untr", "/doc/untr/data/a.json", Some("empty"));
        assert_eq!(json.status, 404);
        assert!(json.blocked);
        // Even loaded some other way, a .json isn't a type it gets.
        assert_eq!(
            respond("untr", "/doc/untr/data/a.json", Some("image")).status,
            404
        );
        // Outside the folder, and a .env: refused, and trust wouldn't help.
        let out = respond("untr", "/doc/untr/../outside.json", Some("empty"));
        assert!(out.status == 404 && !out.blocked);
        let out = respond("untr", "/doc/untr/%2e%2e/outside.json", Some("empty"));
        assert!(out.status == 404 && !out.blocked);
        let env = respond("untr", "/doc/untr/.env", None);
        assert!(env.status == 404 && !env.blocked);
        // An image is shown but not readable: no CORS.
        let img = respond("untr", "/doc/untr/pic.png", Some("image"));
        assert_eq!((img.status, img.mime), (200, "image/png"));
        assert!(!img.cors && !img.blocked);
        unpublish("untr");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trusted_page_gets_origin_files_and_network() {
        let dir = trust_site("tr", true);
        let page = respond("tr", "/doc/tr/index.html", None);
        assert_eq!(page.policy, Some(TRUSTED));
        assert!(!page.cors);
        let json = respond("tr", "/doc/tr/data/a.json", Some("empty"));
        assert_eq!(
            (json.status, json.mime, json.body.as_ref()),
            (200, "application/json", &br#"{"a":1}"#[..])
        );
        assert!(json.policy.is_none());
        // Still only inside the folder, and still no .env.
        assert_eq!(
            respond("tr", "/doc/tr/../outside.json", Some("empty")).status,
            404
        );
        assert_eq!(
            respond("tr", "/doc/tr/%2e%2e/outside.json", Some("empty")).status,
            404
        );
        assert_eq!(
            respond("tr", "/doc/tr/%5C%5Chost%5Cshare%5Ca.json", Some("empty")).status,
            404
        );
        assert_eq!(respond("tr", "/doc/tr/.env", Some("empty")).status, 404);
        assert_eq!(respond("tr", "/doc/tr/.env", None).status, 404);
        // Images get CORS, for canvas and WebGL.
        let img = respond("tr", "/doc/tr/pic.png", Some("image"));
        assert_eq!((img.status, img.mime), (200, "image/png"));
        assert!(img.cors);
        // Its own token only: another view can't read it.
        assert_eq!(
            respond("other", "/doc/tr/data/a.json", Some("empty")).status,
            404
        );
        unpublish("tr");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_document_has_its_own_origin() {
        assert_ne!(origin("aa"), origin("bb"));
        assert!(is_ours("aa", &format!("{}/doc/aa/x.html", origin("aa"))));
        assert!(!is_ours("aa", &format!("{}/doc/bb/x.html", origin("bb"))));
        assert!(!is_ours("aa", "https://example.com/"));
    }

    #[test]
    fn trusted_types_and_cors() {
        for (file, mime) in [
            ("a.json", "application/json"),
            ("a.txt", "text/plain; charset=utf-8"),
            ("a.csv", "text/csv; charset=utf-8"),
            ("a.xml", "application/xml"),
            ("a.md", "text/markdown; charset=utf-8"),
            ("a.wasm", "application/wasm"),
            ("a.gltf", "model/gltf+json"),
            ("a.glb", "model/gltf-binary"),
            ("a.bin", "application/octet-stream"),
            ("a.hdr", "image/vnd.radiance"),
            ("a.ktx2", "image/ktx2"),
            ("a.lottie", "application/zip"),
        ] {
            assert_eq!(mime_of(file, true), Some(mime), "{file}");
            assert_eq!(mime_of(file, false), None, "{file}");
        }
        for file in [
            ".env", "keys.env", "id_rsa", "a.pem", "a.key", "a.exe", "a.ps1",
        ] {
            assert_eq!(mime_of(file, true), None, "{file}");
            assert_eq!(mime_of(file, false), None, "{file}");
        }
        for (mime, media) in [
            ("image/png", true),
            ("video/mp4", true),
            ("audio/mpeg", true),
            ("text/css; charset=utf-8", false),
            ("application/json", false),
        ] {
            assert_eq!(is_media(mime), media, "{mime}");
        }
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
