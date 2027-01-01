//! HTML in a real browser engine: the system webview (WebView2 on Windows,
//! WKWebView on macOS) as a child of Moon's window, laid exactly over the
//! card. Pages load from the `moon` protocol, so relative stylesheets,
//! scripts, images and fonts work, and unsaved edits render as you type.
//!
//! The page can reach Moon in one way only: a message naming one of a few
//! app shortcuts (so Ctrl+E and friends work while the page has focus),
//! or its scroll position (for the split view). Anything else is dropped.
//! Links to the web open in your browser; dialogs and the engine's own
//! find bar are switched off.
//!
//! Pages are served sandboxed (see `serve`): no origin of their own, so a
//! page's scripts can't read the files beside it or use storage, and no
//! network for those scripts. When a page is refused one of those, a band
//! above it offers "Trust this page", which gives it all three; Moon
//! remembers your choice for that document.

use super::serve;
use crate::{
    actions::{CollapseCursors, Confirm, Dismiss, Find, FindNext, FindPrevious},
    doc::{Doc, DocEvent},
    library::{Library, Pin},
    state::AppState,
};
use futures::{channel::mpsc, StreamExt};
use gpui::{
    div, prelude::*, px, Action, AnyElement, Bounds, Context, Entity, FocusHandle, Focusable,
    Pixels, Task, Window,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use univrs_ui::{
    self as ui,
    input::{InputEvent, TextInput},
    Icon,
};
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    http::{header::CONTENT_TYPE, Response},
    Rect, WebView, WebViewBuilder,
};

/// Moon's window, by its raw handle, as the engine's parent.
struct Parent(raw_window_handle::RawWindowHandle);

impl raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: the handle is Moon's own window, which outlives every
        // engine it parents (the engine is a child window and goes with it).
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

pub enum HtmlEvent {
    /// The page scrolled to this fraction of its height.
    Scrolled(f32),
    /// You trusted the page or stopped trusting it (the library changed).
    TrustChanged,
}

impl gpui::EventEmitter<HtmlEvent> for HtmlView {}

enum Msg {
    /// A chord pressed in the page (normalised).
    Key(String),
    /// A page loaded and wants the current key list.
    Hello,
    Loaded,
    /// How many times the find bar's text is in the page.
    Found(usize),
    /// The page scrolled: the fraction of its height, and the pixel offset.
    Scroll(f32, Option<f64>),
    External(String),
    /// The untrusted page was refused the network, storage, a readable
    /// canvas, or a file in its folder.
    Blocked,
}

pub struct HtmlView {
    pub doc: Entity<Doc>,
    token: String,
    webview: Option<WebView>,
    failed: Option<String>,
    version: u64,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    applied: Option<(Bounds<Pixels>, f32)>,
    shown: bool,
    /// The engine is starting (on a task of its own).
    creating: bool,
    pub focus: FocusHandle,
    reload: Option<Task<()>>,
    scroll_fraction: f32,
    restore_scroll: Option<f32>,
    /// Where the page was scrolled, in pixels, and where to put it back
    /// after a live reload. (A sandboxed page has no storage of its own.)
    scroll_y: f64,
    restore_y: Option<f64>,
    /// You trust this document (off until you turn it on; remembered).
    trusted: bool,
    /// The untrusted page was refused something trust would give it.
    blocked: bool,
    tx: mpsc::UnboundedSender<Msg>,
    rx: Option<mpsc::UnboundedReceiver<Msg>>,
    /// The key list the page has, to send a new one when the keymap changes,
    /// and the shortcut overrides it was made from.
    keys_sent: String,
    keys_from: Option<std::collections::BTreeMap<String, String>>,
    /// The theme colours the page has (sent again when the theme changes).
    theme_sent: String,
    /// Find in the page.
    find: Option<HtmlFind>,
    _subs: Vec<gpui::Subscription>,
}

/// The find bar over an HTML page. The page's own search finds and
/// selects each match; the bar counts them.
struct HtmlFind {
    query: Entity<TextInput>,
    case: bool,
    found: Option<usize>,
    current: Option<usize>,
    focus: FocusHandle,
}

impl Focusable for HtmlView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for HtmlView {
    fn drop(&mut self) {
        serve::unpublish(&self.token);
        // A closed page leaves no see-through hole behind.
        if self.shown {
            crate::workspace::hole::set(None);
        }
    }
}

/// A document as the library knows it, for remembering trust.
fn doc_pin(doc: &Doc) -> Option<Pin> {
    match (&doc.path, &doc.draft_id) {
        (Some(p), _) => Some(Pin::File { path: p.clone() }),
        (None, Some(id)) => Some(Pin::Draft { id: id.clone() }),
        _ => None,
    }
}

/// Where the browser engine keeps its files: `%LOCALAPPDATA%\Moon\WebView2`
/// (beside Moon's own folder when `MOON_CONFIG_DIR` points elsewhere).
fn engine_data_dir() -> std::path::PathBuf {
    if std::env::var_os("MOON_CONFIG_DIR").is_some() {
        return crate::settings::config_dir().join("WebView2");
    }
    dirs::data_local_dir()
        .unwrap_or_else(crate::settings::config_dir)
        .join("Moon")
        .join("WebView2")
}

/// A shortcut written the one way the page writes it: modifiers in the
/// order ctrl, alt, shift, cmd, then the key (`ctrl-shift-p`, `ctrl-f9`).
/// `None` for keys a page should keep (plain letters, Enter): only chords
/// with Ctrl, Alt or Cmd, and function keys, are Moon's.
pub fn normalize(keys: &str) -> Option<String> {
    let keys = keys.trim().to_lowercase();
    if keys.is_empty() || keys.contains(' ') {
        // Chord sequences ("ctrl-k ctrl-s") aren't handled inside pages.
        return None;
    }
    let (mods, key) = match keys.strip_suffix("--") {
        Some(m) => (m.to_string(), "-".to_string()),
        None => match keys.rsplit_once('-') {
            Some((m, k)) => (m.to_string(), k.to_string()),
            None => (String::new(), keys.clone()),
        },
    };
    let (mut ctrl, mut alt, mut shift, mut cmd) = (false, false, false, false);
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        match m {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "cmd" | "super" | "win" | "platform" | "meta" => cmd = true,
            "fn" => {}
            _ => return None,
        }
    }
    let function_key =
        key.len() > 1 && key.starts_with('f') && key[1..].chars().all(|c| c.is_ascii_digit());
    if !(ctrl || alt || cmd || function_key) {
        return None;
    }
    let mut out = String::new();
    for (on, name) in [
        (ctrl, "ctrl-"),
        (alt, "alt-"),
        (shift, "shift-"),
        (cmd, "cmd-"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

/// The keys a page hands back to Moon: every app-wide shortcut as you have
/// it now, your changes included, with the command each one runs.
fn page_keys(cx: &gpui::App) -> Vec<(String, &'static str)> {
    let overrides = &cx.global::<AppState>().settings.keybindings;
    let mac = cfg!(target_os = "macos");
    crate::actions::defaults()
        .into_iter()
        // Editor-only keys (bold, indent) mean nothing in a page; find
        // does (the page has its own find bar).
        .filter(|(name, .., ctx)| {
            ctx.is_none()
                || (*ctx == Some("Document")
                    && matches!(*name, "find" | "find_next" | "find_previous" | "replace"))
        })
        .filter_map(|(name, _, m, w, _)| {
            let keys = overrides
                .get(name)
                .cloned()
                .unwrap_or_else(|| (if mac { m } else { w }).to_string());
            normalize(&keys).map(|k| (k, name))
        })
        .collect()
}

/// The theme's colours for a page with none of its own, as JSON for the
/// page's bridge (or `{"on":false}` when the setting is off).
fn page_theme_json(cx: &gpui::App) -> String {
    let state = cx.global::<AppState>();
    if !state.settings.theme_plain_pages {
        return r#"{"on":false}"#.into();
    }
    let p = &state.palette;
    let css = |c: gpui::Hsla| {
        let c = c.to_rgb();
        format!(
            "rgb({},{},{})",
            (c.r * 255.0).round(),
            (c.g * 255.0).round(),
            (c.b * 255.0).round()
        )
    };
    let bg = p.terminal;
    serde_json::json!({
        "on": true,
        "scheme": if bg.l < 0.5 { "dark" } else { "light" },
        "bg": css(bg),
        "fg": css(ui::hsla(p.term_fg)),
        "accent": css(p.accent),
    })
    .to_string()
}

/// `page_keys` as the JSON list the page is given.
fn page_keys_json(cx: &gpui::App) -> String {
    let mut keys: Vec<String> = page_keys(cx).into_iter().map(|(k, _)| k).collect();
    keys.sort();
    keys.dedup();
    serde_json::to_string(&keys).unwrap_or_else(|_| "[]".into())
}

/// The command for a key pressed in a page, by the keymap as it is now.
fn action_for_key(key: &str, cx: &gpui::App) -> Option<Box<dyn Action>> {
    let name = page_keys(cx).into_iter().find(|(k, _)| k == key)?.1;
    crate::actions::defaults()
        .into_iter()
        .find(|(n, ..)| *n == name)
        .map(|(_, make, ..)| make())
}
/// Runs in every page before its own scripts. The nonce lives only in
/// this closure, so the page's own scripts can't forge a shortcut; and only
/// real key presses (`isTrusted`) are forwarded.
const BRIDGE: &str = r#"(() => {
  const NONCE = '__MOON_NONCE__';
  // Bound now, before the page's own scripts can replace it.
  const hub = (window.chrome && window.chrome.webview) ? window.chrome.webview : window.ipc;
  const send = hub.postMessage.bind(hub);
  const post = (m) => { try { send(m); } catch (_) {} };
  // A real click or key press lets a link open your browser for a moment.
  const gesture = (e) => { if (e.isTrusted) post('{"gesture":"' + NONCE + '"}'); };
  addEventListener('pointerdown', gesture, true);
  // The chords that are Moon's, as the keymap has them now. Moon replaces
  // the list when you change a shortcut; the page can't change the setter.
  const KEYS = new Set(__MOON_KEYS__);
  Object.defineProperty(window, '__moonKeys', {
    value: (list) => { KEYS.clear(); for (const k of list) KEYS.add(String(k)); },
    writable: false, configurable: false, enumerable: false,
  });
  const json = JSON.stringify;
  // Find in the page, for Moon's find bar. Bound now, so a page's own
  // `window.find` can't stand in for it.
  const pageFind = window.find ? window.find.bind(window) : null;
  Object.defineProperty(window, '__moonFind', {
    value: (q, cs, back, restart) => {
      q = String(q);
      const sel = window.getSelection();
      if (restart || !q) { try { sel.removeAllRanges(); } catch (_) {} }
      let n = 0;
      if (q && document.body) {
        const hay = cs ? document.body.innerText : document.body.innerText.toLowerCase();
        const needle = cs ? q : q.toLowerCase();
        for (let i = hay.indexOf(needle); i >= 0 && n < 10000; i = hay.indexOf(needle, i + needle.length)) n++;
        if (n && pageFind) pageFind(q, !!cs, !!back, true, false, false, false);
      }
      post('{"found":' + n + ',"nonce":"' + NONCE + '"}');
    },
    writable: false, configurable: false, enumerable: false,
  });
  // A page loaded after a shortcut changed asks for the list as it is now.
  post('{"hello":"' + NONCE + '"}');
  // A page with no colours of its own (no background anywhere, default
  // black text) takes the theme's, so it sits in its card like the rest
  // of Moon. A page that sets any colour is left exactly as written.
  let THEME = __MOON_THEME__;
  let plain = null;
  const paint = () => {
    let el = document.getElementById('__moon_theme');
    if (!el) {
      el = document.createElement('style');
      el.id = '__moon_theme';
      (document.head || document.documentElement).appendChild(el);
    }
    el.textContent = THEME && THEME.on
      ? `:root{color-scheme:${THEME.scheme};background:${THEME.bg};color:${THEME.fg}}a{color:${THEME.accent}}`
      : '';
  };
  const decide = () => {
    if (plain !== null || !document.body) return;
    const clear = (c) => c === 'rgba(0, 0, 0, 0)' || c === 'transparent';
    const root = getComputedStyle(document.documentElement);
    const body = getComputedStyle(document.body);
    plain = clear(root.backgroundColor) && clear(body.backgroundColor) && body.color === 'rgb(0, 0, 0)';
    if (plain) paint();
  };
  if (document.readyState === 'loading') addEventListener('DOMContentLoaded', decide); else decide();
  Object.defineProperty(window, '__moonTheme', {
    value: (t) => { THEME = t; if (plain) paint(); },
    writable: false, configurable: false, enumerable: false,
  });
  const CODES = { Comma: ',', Period: '.', Slash: '/', Backslash: '\\', BracketLeft: '[',
    BracketRight: ']', Semicolon: ';', Quote: "'", Minus: '-', Equal: '=', Backquote: '`',
    Space: 'space', Tab: 'tab', Enter: 'enter', Escape: 'escape', Backspace: 'backspace',
    Delete: 'delete', ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left',
    ArrowRight: 'right', PageUp: 'pageup', PageDown: 'pagedown', Home: 'home', End: 'end',
    Insert: 'insert' };
  const keyName = (e) => {
    const c = e.code || '';
    if (c.startsWith('Key')) return c.slice(3).toLowerCase();
    if (c.startsWith('Digit')) return c.slice(5);
    if (/^F\d+$/.test(c)) return c.toLowerCase();
    return CODES[c] || (e.key || '').toLowerCase();
  };
  addEventListener('keydown', (e) => {
    if (!e.isTrusted) return;
    gesture(e);
    const mod = e.ctrlKey || e.metaKey;
    const k = (e.key || '').toLowerCase();
    if (k === 'f3' || (mod && (k === 'f' || k === 'g'))) { e.preventDefault(); }
    const combo = (e.ctrlKey ? 'ctrl-' : '') + (e.altKey ? 'alt-' : '') +
      (e.shiftKey ? 'shift-' : '') + (e.metaKey ? 'cmd-' : '') + keyName(e);
    if (KEYS.has(combo)) {
      e.preventDefault(); e.stopPropagation();
      post('{"key":' + json(combo) + ',"nonce":"' + NONCE + '"}');
    }
  }, true);
  window.alert = () => {};
  window.confirm = () => false;
  window.prompt = () => null;
  let raf = 0;
  addEventListener('scroll', () => {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      const max = document.documentElement.scrollHeight - innerHeight;
      post('{"scroll":' + (max > 0 ? scrollY / max : 0) + ',"y":' + scrollY + '}');
    });
  }, { passive: true });
  // An untrusted page has no network, storage, cookies or readable canvas:
  // say (once) when a script was refused one, so Moon can offer trust.
  let told = false;
  const blocked = () => { if (!told) { told = true; post('{"blocked":"' + NONCE + '"}'); } };
  document.addEventListener('securitypolicyviolation', (e) => {
    if (e.effectiveDirective === 'connect-src') blocked();
  }, true);
  const watch = (obj, name) => {
    try {
      const d = obj && Object.getOwnPropertyDescriptor(obj, name);
      if (!d || !d.configurable) return;
      const w = {};
      for (const k of ['get', 'set', 'value']) {
        const f = d[k];
        if (typeof f !== 'function') continue;
        w[k] = function (...a) {
          try { return f.apply(this, a); }
          catch (e) { if (e && e.name === 'SecurityError') blocked(); throw e; }
        };
      }
      Object.defineProperty(obj, name, Object.assign({}, d, w));
    } catch (_) {}
  };
  watch(window, 'localStorage');
  watch(window, 'sessionStorage');
  watch(window.Document && Document.prototype, 'cookie');
  watch(window.IDBFactory && IDBFactory.prototype, 'open');
  watch(window.CanvasRenderingContext2D && CanvasRenderingContext2D.prototype, 'getImageData');
  watch(window.HTMLCanvasElement && HTMLCanvasElement.prototype, 'toDataURL');
  watch(window.HTMLCanvasElement && HTMLCanvasElement.prototype, 'toBlob');
  watch(window.WebGLRenderingContext && WebGLRenderingContext.prototype, 'texImage2D');
  watch(window.WebGL2RenderingContext && WebGL2RenderingContext.prototype, 'texImage2D');
  // Moon puts the scroll back after a reload (the page has no storage).
  addEventListener('load', () => post('{"loaded":"' + NONCE + '"}'));
})();"#;

impl HtmlView {
    pub fn new(doc: Entity<Doc>, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = mpsc::unbounded();
        let subs = vec![cx.subscribe(&doc, |this, _, ev: &DocEvent, cx| {
            if matches!(ev, DocEvent::Edited | DocEvent::Meta) {
                this.schedule_reload(cx);
            }
        })];
        let token = serve::token();
        let trusted = doc_pin(doc.read(cx)).is_some_and(|p| cx.global::<Library>().is_trusted(&p));
        Self {
            doc,
            token,
            webview: None,
            failed: None,
            version: u64::MAX,
            bounds: Rc::new(Cell::new(None)),
            applied: None,
            shown: false,
            creating: false,
            scroll_fraction: 0.0,
            restore_scroll: None,
            scroll_y: 0.0,
            restore_y: None,
            trusted,
            blocked: false,
            focus: cx.focus_handle(),
            reload: None,
            tx,
            rx: Some(rx),
            keys_sent: String::new(),
            keys_from: None,
            theme_sent: String::new(),
            find: None,
            _subs: subs,
        }
    }

    fn publish(&mut self, cx: &gpui::App) -> String {
        let doc = self.doc.read(cx);
        self.version = doc.text.version();
        let name = doc.file_name();
        serve::publish(
            &self.token,
            doc.folder(),
            &name,
            Arc::from(&*doc.text.text()),
            self.trusted,
        )
    }

    /// Re-render after edits settle, keeping the scroll position.
    fn schedule_reload(&mut self, cx: &mut Context<Self>) {
        self.reload = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(280))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.doc.read(cx).text.version() == this.version {
                    return;
                }
                this.reload_page(cx);
            });
        }));
    }

    /// Load the page again from its current text, at the same scroll.
    fn reload_page(&mut self, cx: &gpui::App) {
        let url = self.publish(cx);
        if let Some(w) = &self.webview {
            self.restore_y = Some(self.scroll_y);
            let _ = w.evaluate_script(&format!("location.replace({url:?});"));
        }
    }

    /// Trust this document, or stop trusting it: remembered in the library,
    /// and the page loads again with or without storage, files and network.
    pub fn set_trusted(&mut self, on: bool, cx: &mut Context<Self>) {
        self.trusted = on;
        self.blocked = false;
        if let Some(pin) = doc_pin(self.doc.read(cx)) {
            cx.global_mut::<Library>().set_trusted(pin, on);
            cx.emit(HtmlEvent::TrustChanged);
        }
        self.reload_page(cx);
        cx.notify();
    }

    /// Hide the engine's window (another tab, Code view, or an overlay).
    pub fn hide(&mut self) {
        if self.shown {
            if let Some(w) = &self.webview {
                // A hidden page must not keep the keyboard: Moon would look
                // frozen, every key going to a window you can't see.
                let _ = w.focus_parent();
                let _ = w.set_visible(false);
            }
            self.shown = false;
            crate::workspace::hole::set(None);
        }
    }

    pub fn print(&self) {
        if let Some(w) = &self.webview {
            let _ = w.print();
        }
    }

    /// Scroll the page to a fraction of its height (split view).
    pub fn scroll_to_fraction(&self, f: f32) {
        if let Some(w) = &self.webview {
            let _ = w.evaluate_script(&format!(
                "scrollTo(0, ({:.5}) * (document.documentElement.scrollHeight - innerHeight));",
                f.clamp(0.0, 1.0)
            ));
        }
    }

    pub fn scroll_fraction(&self) -> f32 {
        self.restore_scroll.unwrap_or(self.scroll_fraction)
    }

    pub fn resume_scroll(&mut self, fraction: f32) {
        self.restore_scroll = Some(fraction.clamp(0.0, 1.0));
    }

    // ---- find in the page --------------------------------------------------

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let query = cx.new(|cx| TextInput::new(cx, "Find in page"));
            cx.subscribe(&query, |this: &mut Self, _, ev: &InputEvent, cx| {
                if let InputEvent::Changed = ev {
                    this.run_find(false, true, cx);
                }
            })
            .detach();
            self.find = Some(HtmlFind {
                query,
                case: false,
                found: None,
                current: None,
                focus: cx.focus_handle(),
            });
        }
        // Keys pressed in the page go to the engine's own window: hand the
        // keyboard back to Moon's so typing reaches the find field.
        if let Some(w) = &self.webview {
            let _ = w.focus_parent();
        }
        if let Some(f) = &self.find {
            let q = f.query.clone();
            q.update(cx, |q, cx| q.select_all_text(cx));
            window.focus(&q.focus_handle(cx));
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            if let Some(w) = &self.webview {
                let _ = w.evaluate_script("window.__moonFind('', false, false, true);");
            }
            window.focus(&self.focus);
            cx.notify();
        }
    }

    /// Ask the page to find (from the top when `restart`).
    fn run_find(&mut self, back: bool, restart: bool, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        let q = f.query.read(cx).text().to_string();
        if restart {
            f.current = None;
        } else if let (Some(n), Some(i)) = (f.found.filter(|n| *n > 0), f.current) {
            f.current = Some(if back { (i + n - 1) % n } else { (i + 1) % n });
        }
        let js = format!(
            "window.__moonFind({}, {}, {}, {});",
            serde_json::to_string(&q).unwrap_or_else(|_| "''".into()),
            f.case,
            back,
            restart
        );
        if let Some(w) = &self.webview {
            let _ = w.evaluate_script(&js);
        }
        cx.notify();
    }

    /// A band above the page, only when there is something to say: the page
    /// was refused storage, its files or the network, or you trust it (so
    /// you can stop).
    fn trust_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.blocked && !self.trusted {
            return None;
        }
        let p = ui::palette(cx);
        let trusted = self.trusted;
        let text = if trusted {
            "Trusted: this page can use storage, the files in its folder and the network."
        } else {
            "Moon blocked this page from storage, local files or the network."
        };
        // A band of its own above the page: the engine draws over anything
        // laid on top of it.
        Some(
            div()
                .flex_none()
                .h(px(36.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(p.line)
                .text_size(px(12.5))
                .text_color(p.fg_muted)
                .child(ui::icon(Icon::Lock, 13., p.fg_dim))
                .child(div().flex_1().min_w_0().truncate().child(text))
                .child(
                    div()
                        .id("html-trust")
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .text_color(p.fg)
                        .child("Trust this page")
                        .child(ui::switch("html-trust-switch", trusted, cx))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.set_trusted(!trusted, cx)),
                        ),
                )
                .into_any_element(),
        )
    }

    fn find_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::editor::find::{bar_frame, chip, count_label, field};
        let f = self.find.as_ref()?;
        let p = ui::palette(cx);
        let count = count_label(
            f.query.read(cx).text().is_empty(),
            f.found.unwrap_or(0),
            f.current,
            None,
            cx,
        );
        // A band of its own above the page: the engine draws over anything
        // laid on top of it.
        Some(
            div()
                .flex_none()
                .h(px(46.))
                .relative()
                .border_b_1()
                .border_color(p.line)
                .child(
                    bar_frame(cx)
                        .id("html-find")
                        .key_context("FindBar")
                        .track_focus(&f.focus)
                        .top(px(5.))
                        .right(px(12.))
                        // Its shadow would fall on the page below.
                        .shadow(Vec::new())
                        .on_action(
                            cx.listener(|this, _: &FindNext, _, cx| {
                                this.run_find(false, false, cx)
                            }),
                        )
                        .on_action(cx.listener(|this, _: &FindPrevious, _, cx| {
                            this.run_find(true, false, cx)
                        }))
                        .on_action(
                            cx.listener(|this, _: &Confirm, _, cx| this.run_find(false, false, cx)),
                        )
                        .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.close_find(w, cx)))
                        .child(
                            div()
                                .key_context("Overlay")
                                .h(px(34.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(ui::icon(Icon::Search, 14., ui::palette(cx).fg_dim))
                                .child(field(&f.query, "FindField", cx))
                                .child(chip("hfind-case", "Aa", f.case, "Match case", cx).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(f) = &mut this.find {
                                            f.case = !f.case;
                                        }
                                        this.run_find(false, true, cx)
                                    }),
                                ))
                                .child(count)
                                .child(
                                    ui::icon_button("hfind-prev", Icon::ArrowUp, false, cx)
                                        .tooltip(ui::tip("Previous match", Some("Shift+↵".into())))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_find(true, false, cx)
                                        })),
                                )
                                .child(
                                    ui::icon_button("hfind-next", Icon::ArrowDown, false, cx)
                                        .tooltip(ui::tip("Next match", Some("↵".into())))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_find(false, false, cx)
                                        })),
                                )
                                .child(
                                    ui::icon_button("hfind-close", Icon::Close, false, cx)
                                        .tooltip(ui::tip("Close", Some("Esc".into())))
                                        .on_click(
                                            cx.listener(|this, _, w, cx| this.close_find(w, cx)),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn ensure_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.webview.is_some() || self.failed.is_some() || self.creating {
            return;
        }
        let url = self.publish(cx);
        let tx = self.tx.clone();
        let tx_nav = self.tx.clone();
        let tx_new = self.tx.clone();
        let tx_serve = self.tx.clone();
        let owner = self.token.clone();
        let (owner_ipc, owner_nav) = (self.token.clone(), self.token.clone());
        let nonce = serve::token();
        let nonce_ipc = nonce.clone();
        let keys = page_keys_json(cx);
        self.keys_sent = keys.clone();
        let theme = page_theme_json(cx);
        self.theme_sent = theme.clone();
        // When you last clicked or typed in the page: only then may it open
        // something outside Moon, and not more than once a second.
        let gesture: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let (g_ipc, g_nav, g_new) = (gesture.clone(), gesture.clone(), gesture);
        let last_out: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let out_new = last_out.clone();
        let allow_out = |g: &Cell<Option<Instant>>, last: &Cell<Option<Instant>>| -> bool {
            let recent = g
                .get()
                .is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
            let spaced = last
                .get()
                .is_none_or(|t| t.elapsed() > Duration::from_secs(1));
            if recent && spaced {
                last.set(Some(Instant::now()));
                g.set(None);
                true
            } else {
                false
            }
        };
        // The engine's own files (its cache, even for a private profile)
        // go in Moon's local folder, not beside Moon.exe: an install under
        // Program Files can't write there, and an uninstall would leave
        // them behind. The builder outlives this call (it is built from a
        // task), so its context lives for the app: a few hundred bytes per
        // page view.
        let context: &'static mut wry::WebContext =
            Box::leak(Box::new(wry::WebContext::new(Some(engine_data_dir()))));
        let builder = WebViewBuilder::new_with_web_context(context)
            .with_url(url)
            .with_visible(false)
            .with_devtools(cfg!(debug_assertions))
            .with_hotkeys_zoom(false)
            // A private profile: pages don't share storage across runs.
            .with_incognito(true)
            .with_initialization_script(
                BRIDGE
                    .replace("__MOON_NONCE__", &nonce)
                    .replace("__MOON_KEYS__", &keys)
                    .replace("__MOON_THEME__", &theme),
            )
            .with_custom_protocol("moon".into(), move |_, req| {
                let dest = req
                    .headers()
                    .get("sec-fetch-dest")
                    .and_then(|v| v.to_str().ok());
                let reply = serve::respond(&owner, req.uri().path(), dest);
                if reply.blocked {
                    let _ = tx_serve.unbounded_send(Msg::Blocked);
                }
                let mut r = Response::builder()
                    .status(reply.status)
                    .header(CONTENT_TYPE, reply.mime)
                    .header("Cache-Control", "no-store")
                    .header("X-Content-Type-Options", "nosniff")
                    .header("Referrer-Policy", "no-referrer");
                if let Some(policy) = reply.policy {
                    r = r.header("Content-Security-Policy", policy);
                }
                if reply.cors {
                    r = r.header("Access-Control-Allow-Origin", "*");
                }
                r.body(reply.body)
                    .unwrap_or_else(|_| Response::new(Vec::new().into()))
            })
            .with_ipc_handler(move |req| {
                // Only Moon's own pages, not a frame from elsewhere.
                if !serve::is_ours(&owner_ipc, &req.uri().to_string()) {
                    return;
                }
                let body = req.body();
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
                    if let Some(key) = v.get("key").and_then(|a| a.as_str()) {
                        if !v
                            .get("nonce")
                            .and_then(|n| n.as_str())
                            .is_some_and(|n| serve::same_secret(n, &nonce_ipc))
                        {
                            return;
                        }
                        // Short and plain; what it runs is looked up in the
                        // keymap on Moon's side, so nothing else gets through.
                        if key.len() <= 40 && key.is_ascii() {
                            let _ = tx.unbounded_send(Msg::Key(key.to_string()));
                        }
                    } else if let Some(n) = v.get("found").and_then(|n| n.as_u64()) {
                        if v.get("nonce")
                            .and_then(|n| n.as_str())
                            .is_some_and(|n| serve::same_secret(n, &nonce_ipc))
                        {
                            let _ = tx.unbounded_send(Msg::Found(n.min(10_000) as usize));
                        }
                    } else if v
                        .get("hello")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| serve::same_secret(n, &nonce_ipc))
                    {
                        let _ = tx.unbounded_send(Msg::Hello);
                    } else if v
                        .get("loaded")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| serve::same_secret(n, &nonce_ipc))
                    {
                        let _ = tx.unbounded_send(Msg::Loaded);
                    } else if let Some(f) = v.get("scroll").and_then(|s| s.as_f64()) {
                        let y = v.get("y").and_then(|y| y.as_f64());
                        let _ = tx.unbounded_send(Msg::Scroll(f as f32, y));
                    } else if v
                        .get("blocked")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| serve::same_secret(n, &nonce_ipc))
                    {
                        let _ = tx.unbounded_send(Msg::Blocked);
                    } else if v
                        .get("gesture")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| serve::same_secret(n, &nonce_ipc))
                    {
                        g_ipc.set(Some(Instant::now()));
                    }
                }
            })
            .with_navigation_handler(move |url| {
                if serve::is_ours(&owner_nav, &url) || url == "about:blank" {
                    return true;
                }
                if (url.starts_with("http://")
                    || url.starts_with("https://")
                    || url.starts_with("mailto:"))
                    && allow_out(&g_nav, &last_out)
                {
                    let _ = tx_nav.unbounded_send(Msg::External(url));
                }
                false
            })
            .with_new_window_req_handler(move |url, _| {
                if (url.starts_with("http://") || url.starts_with("https://"))
                    && allow_out(&g_new, &out_new)
                {
                    let _ = tx_new.unbounded_send(Msg::External(url));
                }
                wry::NewWindowResponse::Deny
            });
        // WebView2 runs a nested message loop while it starts, and GPUI's
        // other tasks run inside it. Starting it here, during render, would
        // let them touch app state that render is holding. So: take the
        // window's handle now, and start the engine from a task of its own.
        let handle = match raw_window_handle::HasWindowHandle::window_handle(&*window) {
            Ok(h) => h.as_raw(),
            Err(e) => {
                self.failed = Some(e.to_string());
                return;
            }
        };
        self.creating = true;
        cx.spawn(async move |this, cx| {
            let built = builder.build_as_child(&Parent(handle));
            let _ = this.update(cx, |this, cx| {
                this.creating = false;
                match built {
                    Ok(w) => this.webview = Some(w),
                    Err(e) => this.failed = Some(e.to_string()),
                }
                this.applied = None;
                cx.notify();
            });
        })
        .detach();
        // Messages from the page, on the UI thread.
        if let Some(mut rx) = self.rx.take() {
            cx.spawn_in(window, async move |this, cx| {
                while let Some(msg) = rx.next().await {
                    let r = this.update_in(cx, |this, window, cx| match msg {
                        Msg::Key(key) => {
                            if let Some(a) = action_for_key(&key, cx) {
                                // The shortcut may open something of Moon's
                                // (palette, settings): the keyboard follows.
                                if let Some(w) = &this.webview {
                                    let _ = w.focus_parent();
                                }
                                window.focus(&this.focus);
                                window.dispatch_action(a, cx);
                            }
                        }
                        Msg::Hello => {
                            let keys = page_keys_json(cx);
                            let theme = page_theme_json(cx);
                            if let Some(w) = &this.webview {
                                let _ = w.evaluate_script(&format!(
                                    "window.__moonKeys({keys}); window.__moonTheme({theme});"
                                ));
                            }
                            this.keys_sent = keys;
                            this.theme_sent = theme;
                        }
                        Msg::Found(n) => {
                            if let Some(f) = &mut this.find {
                                f.found = Some(n);
                                f.current = match f.current {
                                    Some(i) if i < n => Some(i),
                                    _ => (n > 0).then_some(0),
                                };
                                cx.notify();
                            }
                        }
                        Msg::Loaded => {
                            let y = this.restore_y.take();
                            if let Some(f) = this.restore_scroll.take() {
                                this.scroll_fraction = f;
                                this.scroll_to_fraction(f);
                            } else if let (Some(y), Some(w)) = (y, &this.webview) {
                                let _ = w.evaluate_script(&format!("scrollTo(0, {y:.1});"));
                            }
                        }
                        Msg::Scroll(f, y) if f.is_finite() => {
                            this.scroll_fraction = f.clamp(0.0, 1.0);
                            if let Some(y) = y.filter(|y| y.is_finite()) {
                                this.scroll_y = y.max(0.0);
                            }
                            cx.emit(HtmlEvent::Scrolled(this.scroll_fraction));
                        }
                        Msg::Scroll(..) => {}
                        Msg::Blocked => {
                            if !this.trusted && !this.blocked {
                                this.blocked = true;
                                cx.notify();
                            }
                        }
                        Msg::External(url) => cx.open_url(&url),
                    });
                    if r.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// Lay the engine's window over the card (called from paint).
    /// Returns true when the hole moved (the window must repaint around it).
    fn place(&mut self, b: Bounds<Pixels>, zoom: f32) -> bool {
        let Some(w) = &self.webview else { return false };
        let moved = crate::workspace::hole::set(Some(b));
        if self
            .applied
            .map(|(ab, az)| ab != b || az != zoom)
            .unwrap_or(true)
        {
            let _ = w.set_bounds(Rect {
                position: LogicalPosition::new(
                    f32::from(b.origin.x) as f64,
                    f32::from(b.origin.y) as f64,
                )
                .into(),
                size: LogicalSize::new(
                    f32::from(b.size.width).max(1.0) as f64,
                    f32::from(b.size.height).max(1.0) as f64,
                )
                .into(),
            });
            if self.applied.is_none_or(|(_, az)| az != zoom) {
                let _ = w.zoom(zoom as f64);
            }
            self.applied = Some((b, zoom));
        }
        if !self.shown {
            let _ = w.set_visible(true);
            self.shown = true;
        }
        moved
    }
}

impl Render for HtmlView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_webview(window, cx);
        // The theme changed (or is easing to a new one): repaint a plain page.
        if let Some(w) = &self.webview {
            let theme = page_theme_json(cx);
            if theme != self.theme_sent {
                let _ = w.evaluate_script(&format!("window.__moonTheme({theme});"));
                self.theme_sent = theme;
            }
        }
        // A shortcut changed in Settings: give the page the new list. (Only
        // rebuilt when the overrides change, not every frame.)
        let overrides = &cx.global::<AppState>().settings.keybindings;
        if self.webview.is_some() && self.keys_from.as_ref() != Some(overrides) {
            self.keys_from = Some(overrides.clone());
            let keys = page_keys_json(cx);
            if keys != self.keys_sent {
                if let Some(w) = &self.webview {
                    let _ = w.evaluate_script(&format!("window.__moonKeys({keys});"));
                }
                self.keys_sent = keys;
            }
        }
        let p = ui::palette(cx);
        let zoom = cx.global::<AppState>().settings.html_zoom;
        let weak = cx.entity().downgrade();
        let failed = self.failed.clone();
        let band = self.find_band(cx);
        let network = self.trust_band(cx);
        let page = div()
            .flex_1()
            .min_h_0()
            .relative()
            .when_some(failed, |d, e| {
                d.flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.err)
                    .child(format!("The browser engine didn't start: {e}"))
            })
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |b, _, window, cx| {
                        if let Some(v) = weak.upgrade() {
                            let moved = v.update(cx, |v, _| {
                                v.bounds.set(Some(b));
                                v.place(b, zoom)
                            });
                            if moved {
                                // A refresh asked for while painting is lost when
                                // the frame ends: ask for the next one instead.
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        }
                    },
                )
                // Flush with the card's edge, as a terminal fills its pane;
                // the card rounds the page's corners.
                .absolute()
                .inset_0(),
            );
        div()
            .id("html")
            .key_context("Rendered Document")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CollapseCursors, w, cx| {
                if this.find.is_some() {
                    this.close_find(w, cx)
                } else {
                    cx.propagate()
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &Find, w, cx| this.open_find(w, cx)))
            .on_action(cx.listener(|this, _: &FindNext, w, cx| {
                if this.find.is_some() {
                    this.run_find(false, false, cx)
                } else {
                    this.open_find(w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FindPrevious, w, cx| {
                if this.find.is_some() {
                    this.run_find(true, false, cx)
                } else {
                    this.open_find(w, cx)
                }
            }))
            .children(network)
            .children(band)
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn shortcuts_normalise_the_way_pages_write_them() {
        assert_eq!(normalize("ctrl-shift-p").as_deref(), Some("ctrl-shift-p"));
        assert_eq!(normalize("shift-ctrl-P").as_deref(), Some("ctrl-shift-p"));
        assert_eq!(normalize("ctrl-f9").as_deref(), Some("ctrl-f9"));
        assert_eq!(normalize("f5").as_deref(), Some("f5"));
        assert_eq!(normalize("cmd-,").as_deref(), Some("cmd-,"));
        assert_eq!(normalize("win-alt-n").as_deref(), Some("alt-cmd-n"));
        assert_eq!(normalize("ctrl--").as_deref(), Some("ctrl--"));
        assert_eq!(normalize("ctrl-\\").as_deref(), Some("ctrl-\\"));
        // The page keeps plain keys and chord sequences.
        assert_eq!(normalize("a"), None);
        assert_eq!(normalize("shift-a"), None);
        assert_eq!(normalize("enter"), None);
        assert_eq!(normalize("ctrl-k ctrl-s"), None);
    }
}
