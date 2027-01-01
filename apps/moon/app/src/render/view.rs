//! The rendered view of Markdown (and the reading view of plain text),
//! drawn natively: the card's picture shows through, and nothing runs at
//! idle. Blocks are a virtual list, so a long document scrolls as fast as a
//! short one. Text is selectable and copyable; task boxes tick in the
//! source; links open in Moon (documents), in the view (anchors) or in your
//! browser (the web).

use super::markdown::{self, Block, BlockKind, Inline, Item};
use crate::{
    actions::*,
    doc::{Doc, DocEvent},
    editor::highlight,
    files::Kind,
    state::AppState,
};
use gpui::{
    canvas, div, img, list, prelude::*, px, AnyElement, App, Bounds, ClipboardItem, Context,
    Entity, FocusHandle, Focusable, FontStyle, FontWeight, InteractiveText, ListAlignment,
    ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, SharedString,
    StrikethroughStyle, StyledText, Task, TextRun, UnderlineStyle, Window,
};
use std::{
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use univrs_ui::{
    self as ui, hsla, icon,
    input::{InputEvent, TextInput},
    Icon, Palette,
};

/// How far an arrow key, or a step of a drag past an edge, scrolls.
const LINE: f32 = 24.;

/// A text piece's place in reading order: (block, piece within block).
type Key = (usize, u32);
/// A point in the rendered text.
type Pos = (Key, usize);

pub enum RenderEvent {
    /// Scrolled to this (fractional) source line.
    Scrolled(f32),
    /// A link to something outside this view.
    OpenLink(String),
    /// Right-click: the workspace shows the menu here, with the misspelled
    /// word under the mouse (its place in the source), if any.
    ContextMenu(gpui::Point<gpui::Pixels>, Option<crate::spell::Hit>),
}

impl gpui::EventEmitter<RenderEvent> for RenderView {}

pub struct RenderView {
    /// The document changed since the last parse.
    stale: bool,
    pub doc: Entity<Doc>,
    blocks: Rc<Vec<Block>>,
    version: u64,
    pub list: ListState,
    pub focus: FocusHandle,
    selection: Option<(Pos, Pos)>,
    dragging: bool,
    /// The press picked a word or a line, which moving doesn't change.
    picked: bool,
    /// Lines a drag held past the top or bottom scrolls at a time.
    edge: i32,
    edge_scroll: Option<Task<()>>,
    /// When this was last drawn: off screen, it can't be told a drag ended.
    painted: Instant,
    parsing: Option<Task<()>>,
    /// Where our own `scroll_to` last put the list. A scroll event that
    /// finds the list still exactly there is ours, not the reader's, and
    /// isn't passed on; any other event clears it, so it can never swallow
    /// a real scroll.
    own_scroll: Option<ListOffset>,
    /// Find in the rendered text (Ctrl+F in Render view).
    find: Option<RenderFind>,
    /// A line to scroll to once the document is parsed (asked for before
    /// it was ever drawn: a search hit, a heading in a new tab).
    pending_line: Option<f32>,
    /// A misspelled word right-clicked in a piece: its block and the word,
    /// picked up by the view's own right-click handler.
    spell_pending: Option<(usize, String)>,
    _subs: Vec<gpui::Subscription>,
}

/// Find over the rendered text: what you see, not the Markdown source.
struct RenderFind {
    query: Entity<TextInput>,
    case: bool,
    word: bool,
    regex: bool,
    /// Every match: the text piece it's in and its bytes there.
    matches: Vec<(Key, Range<usize>)>,
    /// Matches by piece, for drawing.
    by_key: HashMap<Key, Vec<usize>>,
    current: Option<usize>,
    error: Option<String>,
    /// The document version last searched.
    searched: u64,
    focus: FocusHandle,
}

impl Focusable for RenderView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RenderView {
    pub fn new(doc: Entity<Doc>, cx: &mut Context<Self>) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(600.));
        let weak = cx.entity().downgrade();
        list.set_scroll_handler(move |_, _, cx| {
            // GPUI calls this with the list's state borrowed, so reading
            // the scroll position here would panic: look once it's done.
            let weak = weak.clone();
            cx.defer(move |cx| {
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |v, cx| v.scrolled(cx));
                }
            });
        });
        let subs = vec![cx.subscribe(&doc, |this, _, ev: &DocEvent, cx| {
            if let DocEvent::Edited = ev {
                // Parsed when next drawn: a render view that isn't on
                // screen (Code view) does no work at all.
                this.stale = true;
                cx.notify();
            }
        })];
        Self {
            stale: true,
            doc,
            blocks: Rc::new(Vec::new()),
            version: u64::MAX,
            list,
            focus: cx.focus_handle(),
            selection: None,
            dragging: false,
            picked: false,
            edge: 0,
            edge_scroll: None,
            painted: Instant::now(),
            parsing: None,
            own_scroll: None,
            find: None,
            pending_line: None,
            spell_pending: None,
            _subs: subs,
        }
    }

    pub fn blocks_for(&self, version: u64) -> Option<&[Block]> {
        (self.version == version).then_some(self.blocks.as_slice())
    }

    /// Parse the document again: at once when small, after a pause (and
    /// off the UI thread) when big.
    fn reparse(&mut self, now: bool, cx: &mut Context<Self>) {
        let doc = self.doc.read(cx);
        let version = doc.text.version();
        if version == self.version {
            return;
        }
        let kind = doc.kind;
        let rope = doc.text.buffer().rope().clone();
        let big = rope.len_bytes() > 256 * 1024;
        let parse = move |text: &str| {
            if kind == Kind::Text {
                markdown::parse_text(text)
            } else {
                markdown::parse(text)
            }
        };
        if !big || now && rope.len_bytes() < 2 * 1024 * 1024 {
            let blocks = parse(&rope.to_string());
            self.install(blocks, version);
            return;
        }
        self.parsing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let blocks = cx
                .background_executor()
                .spawn(async move { parse(&rope.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.doc.read(cx).text.version() == version {
                    this.install(blocks, version);
                    cx.notify();
                }
            });
        }));
    }

    fn install(&mut self, blocks: Vec<Block>, version: u64) {
        let old = self.blocks.len();
        let top = self.list.logical_scroll_top();
        if old != blocks.len() {
            self.list.reset(blocks.len());
            self.scroll_quietly(ListOffset {
                item_ix: top.item_ix.min(blocks.len().saturating_sub(1)),
                offset_in_item: top.offset_in_item,
            });
        } else {
            // Same shape: re-measure in place, keeping the scroll.
            self.list.splice(0..old, blocks.len());
            self.scroll_quietly(top);
        }
        self.blocks = Rc::new(blocks);
        self.version = version;
        self.selection = None;
    }

    /// The source line at the top of the view (fractional).
    pub fn top_line(&self) -> f32 {
        let top = self.list.logical_scroll_top();
        let Some(b) = self.blocks.get(top.item_ix) else {
            // Scrolled to the very end, past the last block.
            return self.blocks.last().map_or(0.0, |b| b.lines.end as f32);
        };
        let h = self
            .list
            .bounds_for_item(top.item_ix)
            .map(|b| f32::from(b.size.height))
            .unwrap_or(1.0)
            .max(1.0);
        let frac = (f32::from(top.offset_in_item) / h).clamp(0.0, 1.0);
        b.lines.start as f32 + frac * b.lines.len().max(1) as f32
    }

    /// Scroll so that source line `line` is at the top.
    pub fn set_top_line(&mut self, line: f32, cx: &mut Context<Self>) {
        if self.stale || self.version != self.doc.read(cx).text.version() {
            self.pending_line = Some(line);
            cx.notify();
            return;
        }
        let l = line.max(0.0) as usize;
        let ix = self
            .blocks
            .iter()
            .rposition(|b| b.lines.start <= l)
            .unwrap_or(0);
        let Some(b) = self.blocks.get(ix) else { return };
        let frac = ((line - b.lines.start as f32) / b.lines.len().max(1) as f32).clamp(0.0, 1.0);
        let h = self
            .list
            .bounds_for_item(ix)
            .map(|b| f32::from(b.size.height))
            .unwrap_or(0.0);
        self.scroll_quietly(ListOffset {
            item_ix: ix,
            offset_in_item: px(frac * h),
        });
        cx.notify();
    }

    /// Scroll without telling the split view's editor (it asked for it).
    fn scroll_quietly(&mut self, to: ListOffset) {
        self.list.scroll_to(to);
        // As the list clamped it.
        self.own_scroll = Some(self.list.logical_scroll_top());
    }

    /// The list scrolled: pass the reader's scrolling on, not our own.
    fn scrolled(&mut self, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        let ours = self
            .own_scroll
            .take()
            .is_some_and(|o| o.item_ix == top.item_ix && o.offset_in_item == top.offset_in_item);
        if !ours {
            cx.emit(RenderEvent::Scrolled(self.top_line()));
        }
    }

    /// Scroll to a heading by its anchor.
    pub fn go_to_anchor(&mut self, anchor: &str, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self
            .blocks
            .iter()
            .position(|b| matches!(&b.kind, BlockKind::Heading { anchor: a, .. } if a == anchor))
        else {
            return false;
        };
        self.list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
        cx.notify();
        true
    }

    // ---- selection -------------------------------------------------------

    fn ordered(&self) -> Option<(Pos, Pos)> {
        let (a, b) = self.selection?;
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// The selected byte range within a piece.
    fn selected_in(&self, key: Key, len: usize) -> Option<Range<usize>> {
        let ((ak, ai), (bk, bi)) = self.ordered()?;
        if key < ak || key > bk {
            return None;
        }
        let s = if key == ak { ai.min(len) } else { 0 };
        let e = if key == bk { bi.min(len) } else { len };
        (e > s).then_some(s..e)
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let Some(((ak, ai), (bk, bi))) = self.ordered() else {
            return;
        };
        let mut out = Vec::new();
        for (ix, block) in self.blocks.iter().enumerate() {
            if ix < ak.0 || ix > bk.0 {
                continue;
            }
            let pieces = pieces_of(block);
            for (pi, text) in pieces.iter().enumerate() {
                let key = (ix, pi as u32);
                if key < ak || key > bk {
                    continue;
                }
                let s = if key == ak { ai.min(text.len()) } else { 0 };
                let e = if key == bk {
                    bi.min(text.len())
                } else {
                    text.len()
                };
                if e > s {
                    out.push(text[s..e].to_string());
                }
            }
        }
        if !out.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(out.join("\n")));
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.blocks.is_empty() {
            return;
        }
        let last = self.blocks.len() - 1;
        self.selection = Some((((0, 0), 0), ((last, u32::MAX), usize::MAX)));
        cx.notify();
    }

    fn press(
        &mut self,
        key: Key,
        idx: usize,
        text: &str,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        let pos = (key, idx);
        if ev.click_count >= 3 {
            self.selection = Some(((key, 0), (key, text.len())));
        } else if ev.click_count == 2 {
            let w = word_around(text, idx);
            self.selection = Some(((key, w.start), (key, w.end)));
        } else if ev.modifiers.shift {
            if let Some((a, _)) = self.selection {
                self.selection = Some((a, pos));
            }
        } else {
            self.selection = Some((pos, pos));
        }
        self.dragging = true;
        self.picked = ev.click_count >= 2;
        cx.notify();
    }

    fn drag_to(&mut self, key: Key, idx: usize, cx: &mut Context<Self>) {
        if !self.dragging || self.picked {
            return;
        }
        if let Some((a, _)) = self.selection {
            self.selection = Some((a, (key, idx)));
            cx.notify();
        }
    }

    /// The pointer moved anywhere in the window. Past the top or bottom, a
    /// selection being dragged scrolls that way, faster further out, until
    /// it comes back or lets go.
    fn drag_edge(&mut self, ev: &MouseMoveEvent, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return;
        }
        let by = |out: Pixels| 1 + ((out / px(LINE)) as i32).clamp(0, 9);
        let y = ev.position.y;
        self.edge = if self.picked {
            0
        } else if y < bounds.top() {
            -by(bounds.top() - y)
        } else if y >= bounds.bottom() {
            by(y - bounds.bottom())
        } else {
            0
        };
        if self.edge == 0 || self.edge_scroll.is_some() {
            return;
        }
        self.edge_scroll = Some(cx.spawn(async move |this, cx| loop {
            let more = this.update(cx, |v, cx| {
                if v.painted.elapsed() > Duration::from_secs(1) {
                    v.dragging = false;
                }
                if !v.dragging || v.edge == 0 {
                    v.edge_scroll = None;
                    return false;
                }
                v.scroll_by(px(LINE * v.edge as f32), cx);
                // To the first or last piece in view.
                let top = v.list.logical_scroll_top().item_ix;
                let end = if v.edge < 0 {
                    ((top, 0), 0)
                } else {
                    let last = v.blocks.len().saturating_sub(1);
                    let seen = |ix: &usize| {
                        let b = v.list.bounds_for_item(*ix);
                        b.is_some_and(|b| b.top() < v.list.viewport_bounds().bottom())
                    };
                    let ix = (top..=last).take_while(seen).last().unwrap_or(last);
                    ((ix, u32::MAX), usize::MAX)
                };
                if let Some((a, _)) = v.selection {
                    v.selection = Some((a, end));
                }
                true
            });
            if !matches!(more, Ok(true)) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
        }));
    }

    /// Scroll the page (keys, a drag past an edge); a split view follows.
    fn scroll_by(&mut self, by: Pixels, cx: &mut Context<Self>) {
        self.list.scroll_by(by);
        cx.emit(RenderEvent::Scrolled(self.top_line()));
        cx.notify();
    }

    fn scroll_to_end(&mut self, end: bool, cx: &mut Context<Self>) {
        self.list.scroll_to(ListOffset {
            item_ix: if end { self.blocks.len() } else { 0 },
            offset_in_item: px(0.),
        });
        cx.emit(RenderEvent::Scrolled(self.top_line()));
        cx.notify();
    }

    /// Most of what is on screen, keeping a little for your place.
    fn page(&self) -> Pixels {
        (self.list.viewport_bounds().size.height - px(LINE * 2.)).max(px(LINE))
    }

    // ---- spelling ----------------------------------------------------------

    fn spell_on(&self, cx: &App) -> bool {
        cx.global::<AppState>().settings.spell_check
            && self.doc.read(cx).text.len() <= crate::doc::HIGHLIGHT_LIMIT
    }

    /// A right-click at byte `idx` of a prose piece: remember the word if
    /// it's misspelled.
    fn spell_click(&mut self, key: Key, idx: usize, text: &str, cx: &App) {
        if !self.spell_on(cx) {
            return;
        }
        let errs = crate::spell::misspelled(text);
        if let Some(r) = errs.iter().find(|r| r.start <= idx && idx <= r.end) {
            self.spell_pending = Some((key.0, text[r.clone()].to_string()));
        }
    }

    /// Where `word` is in the source of block `ix`: its first whole-word
    /// appearance in the block's lines.
    fn source_of(&self, ix: usize, word: &str, cx: &App) -> Option<crate::spell::Hit> {
        let block = self.blocks.get(ix)?;
        let buf = self.doc.read(cx).text.buffer();
        let a = buf.line_start(block.lines.start);
        let b = buf.line_end(block.lines.end.saturating_sub(1).max(block.lines.start));
        let src = buf.slice(a..b);
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
        let mut from = 0;
        while let Some(i) = src[from..].find(word) {
            let at = from + i;
            let before = src[..at].chars().next_back().is_none_or(|c| !is_word(c));
            let after = src[at + word.len()..]
                .chars()
                .next()
                .is_none_or(|c| !is_word(c));
            if before && after {
                return Some(crate::spell::Hit {
                    range: a + at..a + at + word.len(),
                    word: word.to_string(),
                });
            }
            from = at + word.len();
        }
        None
    }

    // ---- find ------------------------------------------------------------

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A short selection inside one piece seeds the search.
        let seed = self.ordered().and_then(|((ak, ai), (bk, bi))| {
            if ak != bk || bi <= ai {
                return None;
            }
            let text = pieces_of(self.blocks.get(ak.0)?)
                .get(ak.1 as usize)?
                .clone();
            let s = text
                .get(ai.min(text.len())..bi.min(text.len()))?
                .to_string();
            (!s.contains('\n') && s.len() <= 200).then_some(s)
        });
        self.ensure_find(cx);
        let Some(f) = &self.find else { return };
        let query = f.query.clone();
        if let Some(s) = seed {
            query.update(cx, |q, cx| q.set_text(s, cx));
        }
        query.update(cx, |q, cx| q.select_all_text(cx));
        window.focus(&query.focus_handle(cx));
        self.research(false, cx);
        cx.notify();
    }

    fn ensure_find(&mut self, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let query = cx.new(|cx| TextInput::new(cx, "Find in page"));
            cx.subscribe(&query, |this: &mut Self, _, ev: &InputEvent, cx| {
                if let InputEvent::Changed = ev {
                    this.research(true, cx);
                }
            })
            .detach();
            self.find = Some(RenderFind {
                query,
                case: false,
                word: false,
                regex: false,
                matches: Vec::new(),
                by_key: HashMap::new(),
                current: None,
                error: None,
                searched: u64::MAX,
                focus: cx.focus_handle(),
            });
        }
    }

    /// Demo hook: type into the find bar when it's open.
    pub fn demo_query(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(q) = self.find.as_ref().map(|f| f.query.clone()) else {
            return false;
        };
        q.update(cx, |q, cx| q.set_text(text.to_string(), cx));
        true
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
        }
    }

    /// Search the rendered text again. `jump` scrolls to the first match
    /// at or below the top of the view.
    fn research(&mut self, jump: bool, cx: &mut Context<Self>) {
        let version = self.version;
        let top = self.list.logical_scroll_top().item_ix;
        let Some(f) = &mut self.find else { return };
        let q = moon_text::Query {
            pattern: f.query.read(cx).text().to_string(),
            regex: f.regex,
            case_sensitive: f.case,
            whole_word: f.word,
        };
        f.matches.clear();
        f.by_key.clear();
        f.error = None;
        f.searched = version;
        match q.compile() {
            Ok(re) => {
                'blocks: for (ix, block) in self.blocks.iter().enumerate() {
                    for (pi, text) in pieces_of(block).iter().enumerate() {
                        for m in re.find_iter(text).filter(|m| !m.is_empty()) {
                            if f.matches.len() >= moon_text::search::MAX_MATCHES {
                                break 'blocks;
                            }
                            let key = (ix, pi as u32);
                            f.by_key.entry(key).or_default().push(f.matches.len());
                            f.matches.push((key, m.range()));
                        }
                    }
                }
            }
            Err(e) => f.error = (e != "empty").then_some(e),
        }
        let keep = f.current.filter(|i| *i < f.matches.len() && !jump);
        f.current = keep.or_else(|| {
            (!f.matches.is_empty())
                .then(|| f.matches.iter().position(|(k, _)| k.0 >= top).unwrap_or(0))
        });
        if jump {
            self.reveal_current();
        }
        cx.notify();
    }

    fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        let n = f.matches.len();
        if n == 0 {
            return;
        }
        f.current = Some(match f.current {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None => 0,
        });
        self.reveal_current();
        cx.notify();
    }

    fn reveal_current(&mut self) {
        let Some(ix) = self
            .find
            .as_ref()
            .and_then(|f| f.current.and_then(|i| f.matches.get(i)))
            .map(|(k, _)| k.0)
        else {
            return;
        };
        self.list.scroll_to_reveal_item(ix);
    }

    fn toggle_find(&mut self, which: u8, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find {
            match which {
                0 => f.case = !f.case,
                1 => f.word = !f.word,
                _ => f.regex = !f.regex,
            }
        }
        self.research(true, cx);
    }

    /// Paint this piece's matches (the current one stronger).
    fn with_matches(&self, key: Key, mut runs: Vec<TextRun>, p: &Palette) -> Vec<TextRun> {
        let Some(f) = &self.find else { return runs };
        let Some(hits) = f.by_key.get(&key) else {
            return runs;
        };
        for &i in hits {
            let bg = if f.current == Some(i) {
                p.accent.opacity(0.55)
            } else {
                p.accent.opacity(0.2)
            };
            runs = with_background(runs, f.matches[i].1.clone(), bg);
        }
        runs
    }

    fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::editor::find::{bar_frame, chip, count_label, field};
        let f = self.find.as_ref()?;
        let toggle = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      which: u8,
                      tip,
                      cx: &mut Context<Self>| {
            chip(id, label, on, tip, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_find(which, cx)))
        };
        let count = count_label(
            f.query.read(cx).text().is_empty(),
            f.matches.len(),
            f.current,
            f.error.as_deref(),
            cx,
        );
        Some(ui::animate_in(
            bar_frame(cx)
                .id("render-find")
                .key_context("FindBar")
                .track_focus(&f.focus)
                .on_action(cx.listener(|this, _: &FindNext, _, cx| this.step_find(true, cx)))
                .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.step_find(false, cx)))
                .on_action(cx.listener(|this, _: &Confirm, _, cx| this.step_find(true, cx)))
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
                        .child(toggle("rfind-case", "Aa", f.case, 0, "Match case", cx))
                        .child(toggle("rfind-word", "W", f.word, 1, "Whole word", cx))
                        .child(toggle(
                            "rfind-regex",
                            ".*",
                            f.regex,
                            2,
                            "Regular expression",
                            cx,
                        ))
                        .child(count)
                        .child(
                            ui::icon_button("rfind-prev", Icon::ArrowUp, false, cx)
                                .tooltip(ui::tip("Previous match", Some("Shift+↵".into())))
                                .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx))),
                        )
                        .child(
                            ui::icon_button("rfind-next", Icon::ArrowDown, false, cx)
                                .tooltip(ui::tip("Next match", Some("↵".into())))
                                .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx))),
                        )
                        .child(
                            ui::icon_button("rfind-close", Icon::Close, false, cx)
                                .tooltip(ui::tip("Close", Some("Esc".into())))
                                .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
                        ),
                ),
            "render-find-in",
            140,
            |d, t| d.opacity(t).mt(px(-6. * (1. - t))),
        ))
    }

    // ---- drawing ---------------------------------------------------------

    fn render_block(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocks = Rc::clone(&self.blocks);
        let Some(block) = blocks.get(ix) else {
            return div().into_any_element();
        };
        let state = cx.global::<AppState>();
        let s = &state.settings;
        let width = s.reading_width;
        let mut ctx = Ctx {
            ix,
            piece: 0,
            size: s.reading_size,
            spacing: s.line_spacing,
            p: state.palette.clone(),
            reading: s.reading_font.clone().into(),
            display: s.display_font.clone().into(),
            mono: s.mono_font.clone().into(),
            folder: self.doc.read(cx).folder().map(|f| f.to_path_buf()),
        };
        let body = self.block_el(block, &mut ctx, 0, window, cx);
        let first = ix == 0;
        let last = ix + 1 == self.blocks.len();
        let gap = match &block.kind {
            BlockKind::Heading { level: 1, .. } => 34.0,
            BlockKind::Heading { level: 2, .. } => 28.0,
            BlockKind::Heading { .. } => 22.0,
            _ => 14.0,
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(32.))
            .pt(px(if first { 44. } else { gap }))
            .when(last, |d| d.pb(px(160.)))
            .child(div().w_full().max_w(px(width)).child(body))
            .into_any_element()
    }

    fn block_el(
        &mut self,
        block: &Block,
        ctx: &mut Ctx,
        depth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = ctx.p.clone();
        match &block.kind {
            BlockKind::Heading { level, text, .. } => {
                let (size, weight, serif) = match level {
                    1 => (ctx.size * 1.9, FontWeight::NORMAL, true),
                    2 => (ctx.size * 1.45, FontWeight::NORMAL, true),
                    3 => (ctx.size * 1.18, FontWeight::SEMIBOLD, false),
                    4 => (ctx.size * 1.05, FontWeight::SEMIBOLD, false),
                    _ => (ctx.size * 0.95, FontWeight::SEMIBOLD, false),
                };
                let family = if serif {
                    ctx.display.clone()
                } else {
                    ctx.reading.clone()
                };
                let el = self.text_el(text, ctx, family, size, 1.25, weight, p.fg, window, cx);
                div()
                    .when(*level <= 2, |d| {
                        d.pb(px(8.)).border_b_1().border_color(p.line)
                    })
                    .child(el)
                    .into_any_element()
            }
            BlockKind::Paragraph(text) => {
                let el = self.text_el(
                    text,
                    ctx,
                    ctx.reading.clone(),
                    ctx.size,
                    ctx.spacing,
                    FontWeight::NORMAL,
                    hsla(p.term_fg),
                    window,
                    cx,
                );
                let images = self.images_el(text, ctx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(el)
                    .children(images)
                    .into_any_element()
            }
            BlockKind::Code { lang, text } => self.code_el(lang, text, ctx, cx),
            BlockKind::Quote(blocks) => {
                let inner: Vec<AnyElement> = blocks
                    .iter()
                    .map(|b| self.block_el(b, ctx, depth + 1, window, cx))
                    .collect();
                div()
                    .pl(px(16.))
                    .border_l_2()
                    .border_color(p.accent_line)
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .text_color(p.fg_muted)
                    .children(inner)
                    .into_any_element()
            }
            BlockKind::List { start, items } => {
                let mut col = div().flex().flex_col().gap(px(4.));
                for (n, item) in items.iter().enumerate() {
                    col = col.child(self.item_el(item, *start, n, ctx, depth, window, cx));
                }
                col.into_any_element()
            }
            BlockKind::Table { aligns, head, rows } => {
                self.table_el(aligns, head, rows, ctx, window, cx)
            }
            BlockKind::Rule => div()
                .py(px(10.))
                .child(div().h(px(1.)).w_full().bg(p.line_strong))
                .into_any_element(),
            BlockKind::Html(text) => self.code_el("html", text, ctx, cx),
            BlockKind::FrontMatter(kv) => {
                let mono = ctx.mono.clone();
                div()
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(p.panel_2.opacity(0.7))
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .font_family(mono)
                    .text_size(px(12.))
                    .children(kv.iter().map(|(k, v)| {
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(110.))
                                    .flex_none()
                                    .text_color(p.fg_dim)
                                    .child(k.clone()),
                            )
                            .child(div().text_color(p.fg_muted).child(v.clone()))
                    }))
                    .into_any_element()
            }
            BlockKind::Footnote { label, blocks } => {
                let inner: Vec<AnyElement> = blocks
                    .iter()
                    .map(|b| self.block_el(b, ctx, depth + 1, window, cx))
                    .collect();
                div()
                    .flex()
                    .gap(px(8.))
                    .text_size(px(ctx.size * 0.85))
                    .text_color(p.fg_dim)
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.accent)
                            .child(format!("[{label}]")),
                    )
                    .child(div().flex_1().flex().flex_col().gap(px(6.)).children(inner))
                    .into_any_element()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn item_el(
        &mut self,
        item: &Item,
        start: Option<u64>,
        n: usize,
        ctx: &mut Ctx,
        depth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = ctx.p.clone();
        let marker: AnyElement = match (item.task, start) {
            (Some((done, line)), _) => {
                let doc = self.doc.clone();
                div()
                    .id(SharedString::from(format!("task-{}-{line}", ctx.ix)))
                    .mt(px(ctx.size * ctx.spacing / 2.0 - 7.0))
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if done { p.accent } else { p.line_strong })
                    .when(done, |d| d.bg(p.accent))
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.accent))
                    .on_click(move |_, _, cx| {
                        doc.update(cx, |d, cx| {
                            if d.text.toggle_task(line) {
                                d.edited(cx);
                            }
                        });
                    })
                    .when(done, |d| d.child(icon(Icon::Check, 11., p.accent_fg)))
                    .into_any_element()
            }
            (None, Some(s)) => div()
                .min_w(px(22.))
                .text_color(p.fg_dim)
                .font_family(ctx.mono.clone())
                .text_size(px(ctx.size * 0.82))
                .mt(px(2.))
                .child(format!("{}.", s + n as u64))
                .into_any_element(),
            (None, None) => div()
                .w(px(14.))
                .flex()
                .justify_center()
                .mt(px(ctx.size * ctx.spacing / 2.0 - 2.5))
                .child(
                    div()
                        .size(px(if depth == 0 { 5. } else { 4.5 }))
                        .rounded(px(3.))
                        .when(depth == 0, |d| d.bg(p.accent))
                        .when(depth > 0, |d| d.border_1().border_color(p.accent)),
                )
                .into_any_element(),
        };
        let done = item.task.is_some_and(|(d, _)| d);
        let inner: Vec<AnyElement> = item
            .blocks
            .iter()
            .map(|b| self.block_el(b, ctx, depth + 1, window, cx))
            .collect();
        div()
            .flex()
            .gap(px(10.))
            .child(div().flex_none().child(marker))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .when(done, |d| d.opacity(0.55))
                    .children(inner),
            )
            .into_any_element()
    }

    fn table_el(
        &mut self,
        aligns: &[pulldown_cmark::Alignment],
        head: &[Inline],
        rows: &[Vec<Inline>],
        ctx: &mut Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = ctx.p.clone();
        let cols = head
            .len()
            .max(rows.iter().map(|r| r.len()).max().unwrap_or(0));
        let mut table = div()
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(p.line)
            .overflow_hidden();
        // Columns share the width by how much they hold (as a browser's
        // automatic layout does), so a column of short names doesn't take
        // as much room as one of sentences.
        let weights: Vec<f32> = (0..cols)
            .map(|c| {
                std::iter::once(head)
                    .chain(rows.iter().map(|r| r.as_slice()))
                    .filter_map(|r| r.get(c))
                    .map(|cell| cell.text.chars().count())
                    .max()
                    .unwrap_or(0)
                    .clamp(6, 60) as f32
            })
            .collect();
        let total: f32 = weights.iter().sum::<f32>().max(1.0);
        let mut all: Vec<(bool, &[Inline])> = vec![(true, head)];
        all.extend(rows.iter().map(|r| (false, r.as_slice())));
        for (ri, (is_head, cells)) in all.into_iter().enumerate() {
            let mut row = div()
                .flex()
                .w_full()
                .when(ri > 0, |d| d.border_t_1().border_color(p.line))
                .when(is_head, |d| d.bg(p.panel_2.opacity(0.6)))
                .when(!is_head && ri % 2 == 0, |d| d.bg(p.fg.opacity(0.02)));
            for (c, share) in weights.iter().enumerate() {
                let empty = Inline::default();
                let cell = cells.get(c).unwrap_or(&empty);
                let weight = if is_head {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                };
                let el = self.text_el(
                    cell,
                    ctx,
                    ctx.reading.clone(),
                    ctx.size * 0.9,
                    1.45,
                    weight,
                    if is_head { p.fg } else { hsla(p.term_fg) },
                    window,
                    cx,
                );
                let align = aligns
                    .get(c)
                    .copied()
                    .unwrap_or(pulldown_cmark::Alignment::None);
                // A column: the cell wraps its text to the width it gets.
                row = row.child(
                    div()
                        .flex_basis(gpui::relative(share / total))
                        .flex_grow()
                        .flex_shrink()
                        .min_w_0()
                        .px(px(12.))
                        .py(px(7.))
                        .flex()
                        .flex_col()
                        .when(c > 0, |d| d.border_l_1().border_color(p.line))
                        .when(align == pulldown_cmark::Alignment::Center, |d| {
                            d.text_center()
                        })
                        .when(align == pulldown_cmark::Alignment::Right, |d| {
                            d.text_right()
                        })
                        .child(el),
                );
            }
            table = table.child(row);
        }
        table.into_any_element()
    }

    fn code_el(
        &mut self,
        lang: &str,
        text: &str,
        ctx: &mut Ctx,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = ctx.p.clone();
        let size = (ctx.size * 0.78).max(11.0);
        let spans = highlight::highlight_snippet(lang, text, &p);
        let fg = hsla(p.term_fg);
        let font = gpui::font(ctx.mono.clone());
        let mut runs: Vec<TextRun> = Vec::new();
        let mut at = 0;
        let run = |len: usize, f: &gpui::Font, color| TextRun {
            len,
            font: f.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        for (r, s) in &spans {
            if r.start < at || r.end > text.len() {
                continue;
            }
            if r.start > at {
                runs.push(run(r.start - at, &font, fg));
            }
            let mut f = font.clone();
            if let Some(w) = s.weight {
                f.weight = w;
            }
            f.style = s.font_style();
            runs.push(run(r.len(), &f, s.color));
            at = r.end;
        }
        if at < text.len() {
            runs.push(run(text.len() - at, &font, fg));
        }
        let key = (ctx.ix, ctx.piece);
        ctx.piece += 1;
        runs = self.with_matches(key, runs, &p);
        let sel = self.selected_in(key, text.len());
        if let Some(sel) = sel {
            runs = with_background(runs, sel, hsla(p.selection));
        }
        let styled = StyledText::new(SharedString::from(text.to_string())).with_runs(runs);
        let piece = self.piece(key, text.to_string(), styled, cx);
        let copy_text = text.to_string();
        let label = lang.to_string();
        div()
            .group("code")
            .relative()
            .w_full()
            .rounded(px(8.))
            .bg(p.terminal.opacity(0.9))
            .border_1()
            .border_color(p.line)
            .px(px(16.))
            .py(px(12.))
            .font_family(ctx.mono.clone())
            .text_size(px(size))
            .line_height(px((size * 1.6).round()))
            .child(piece)
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .opacity(0.)
                    .group_hover("code", |s| s.opacity(1.))
                    .when(!label.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.fg_faint)
                                .child(label),
                        )
                    })
                    .child(
                        ui::icon_button(
                            SharedString::from(format!("copy-code-{}", ctx.ix)),
                            Icon::Copy,
                            false,
                            cx,
                        )
                        .tooltip(ui::tip("Copy code", None))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()))
                        }),
                    ),
            )
            .into_any_element()
    }

    fn images_el(&mut self, text: &Inline, ctx: &mut Ctx) -> Vec<AnyElement> {
        let p = ctx.p.clone();
        text.images
            .iter()
            .map(|im| {
                let url = im.url.clone();
                let local = (!url.contains("://")).then(|| {
                    let rel = url.split(['?', '#']).next().unwrap_or("");
                    let rel = percent_decode(rel);
                    // Checked before any filesystem call: a UNC path would
                    // otherwise reach out to another machine on render.
                    let rel = crate::files::safe_relative(&rel)?;
                    ctx.folder.as_ref().map(|f| f.join(rel))
                });
                match local.flatten().and_then(|path| {
                    let canon = crate::files::canonical(&path).ok()?;
                    let folder = crate::files::canonical(ctx.folder.as_ref()?).ok()?;
                    canon.starts_with(&folder).then_some(canon)
                }) {
                    Some(path) => img(path).max_w_full().rounded(px(8.)).into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.line)
                        .text_size(px(12.))
                        .text_color(p.fg_dim)
                        .child(icon(Icon::External, 12., p.fg_dim))
                        .child(if im.alt.is_empty() {
                            url.clone()
                        } else {
                            im.alt.clone()
                        })
                        .into_any_element(),
                }
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn text_el(
        &mut self,
        text: &Inline,
        ctx: &mut Ctx,
        family: SharedString,
        size: f32,
        spacing: f32,
        weight: FontWeight,
        color: gpui::Hsla,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = ctx.p.clone();
        let key = (ctx.ix, ctx.piece);
        ctx.piece += 1;
        let mut base = gpui::font(family);
        base.weight = weight;
        let mono = gpui::font(ctx.mono.clone());
        let mut runs: Vec<TextRun> = Vec::new();
        let mut at = 0;
        let plain = |len: usize| TextRun {
            len,
            font: base.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        for (r, m) in &text.marks {
            if r.start > at {
                runs.push(plain(r.start - at));
            }
            let mut f = if m.code { mono.clone() } else { base.clone() };
            if m.bold {
                f.weight = FontWeight::BOLD;
            }
            if m.italic {
                f.style = FontStyle::Italic;
            }
            let c = if m.link {
                p.accent
            } else if m.code {
                hsla(p.ansi[2])
            } else {
                color
            };
            runs.push(TextRun {
                len: r.len(),
                font: f,
                color: c,
                background_color: m.code.then(|| p.fg.opacity(0.07)),
                underline: m.link.then_some(UnderlineStyle {
                    color: Some(p.accent_line),
                    thickness: px(1.),
                    wavy: false,
                }),
                strikethrough: m.strike.then_some(StrikethroughStyle {
                    color: Some(c),
                    thickness: px(1.),
                }),
            });
            at = r.end;
        }
        if at < text.text.len() {
            runs.push(plain(text.text.len() - at));
        }
        if runs.is_empty() {
            runs.push(plain(0));
        }
        if self.spell_on(cx) {
            for r in crate::spell::misspelled(&text.text).iter() {
                // Code and link text aren't prose.
                let skip = text
                    .marks
                    .iter()
                    .any(|(mr, m)| (m.code || m.link) && mr.start < r.end && r.start < mr.end);
                if !skip {
                    runs = crate::editor::element::squiggle(runs, r.clone(), p.err);
                }
            }
        }
        runs = self.with_matches(key, runs, &p);
        if let Some(sel) = self.selected_in(key, text.text.len()) {
            runs = with_background(runs, sel, hsla(p.selection));
        }
        let styled = StyledText::new(SharedString::from(text.text.clone())).with_runs(runs);
        let line_h = (size * spacing).round();
        div()
            .text_size(px(size))
            .line_height(px(line_h))
            .child(self.piece_with_links(key, text, styled, cx))
            .into_any_element()
    }

    /// A selectable piece of text.
    fn piece(
        &mut self,
        key: Key,
        text: String,
        styled: StyledText,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = styled.layout().clone();
        let l2 = layout.clone();
        let t1: Rc<str> = text.into();
        let t2 = t1.clone();
        div()
            .id(SharedString::from(format!("piece-{}-{}", key.0, key.1)))
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
                    let i = layout.index_for_position(ev.position).unwrap_or_else(|i| i);
                    this.press(key, i.min(t1.len()), &t1, ev, w, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    let i = l2.index_for_position(ev.position).unwrap_or_else(|i| i);
                    this.drag_to(key, i.min(t2.len()), cx);
                }
            }))
            .child(styled)
            .into_any_element()
    }

    fn piece_with_links(
        &mut self,
        key: Key,
        text: &Inline,
        styled: StyledText,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if text.links.is_empty() {
            let layout = styled.layout().clone();
            let t: Rc<str> = text.text.clone().into();
            return div()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let i = layout.index_for_position(ev.position).unwrap_or_else(|i| i);
                        this.spell_click(key, i.min(t.len()), &t, cx);
                    }),
                )
                .child(self.piece(key, text.text.clone(), styled, cx))
                .into_any_element();
        }
        let ranges: Vec<Range<usize>> = text.links.iter().map(|(r, _)| r.clone()).collect();
        let urls: Vec<String> = text.links.iter().map(|(_, u)| u.clone()).collect();
        let layout = styled.layout().clone();
        let l2 = layout.clone();
        let t1: Rc<str> = text.text.clone().into();
        let t2 = t1.clone();
        let weak = cx.entity().downgrade();
        let l3 = layout.clone();
        let t3 = t1.clone();
        let interactive = InteractiveText::new(
            SharedString::from(format!("links-{}-{}", key.0, key.1)),
            styled,
        )
        .on_click(ranges, move |i, _, cx| {
            if let (Some(url), Some(v)) = (urls.get(i), weak.upgrade()) {
                let url = url.clone();
                v.update(cx, |v, cx| v.open_link(&url, cx));
            }
        });
        div()
            .id(SharedString::from(format!("piece-{}-{}", key.0, key.1)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
                    let i = layout.index_for_position(ev.position).unwrap_or_else(|i| i);
                    this.press(key, i.min(t1.len()), &t1, ev, w, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    let i = l2.index_for_position(ev.position).unwrap_or_else(|i| i);
                    this.drag_to(key, i.min(t2.len()), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let i = l3.index_for_position(ev.position).unwrap_or_else(|i| i);
                    this.spell_click(key, i.min(t3.len()), &t3, cx);
                }),
            )
            .child(interactive)
            .into_any_element()
    }

    fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        // A drag that ends on a link is a selection, not a click.
        if self.ordered().is_some_and(|(a, b)| a != b) {
            return;
        }
        if let Some(anchor) = url.strip_prefix('#') {
            self.go_to_anchor(anchor, cx);
            return;
        }
        cx.emit(RenderEvent::OpenLink(url.to_string()));
    }
}

struct Ctx {
    ix: usize,
    piece: u32,
    size: f32,
    spacing: f32,
    p: Palette,
    reading: SharedString,
    display: SharedString,
    mono: SharedString,
    folder: Option<PathBuf>,
}

/// The text pieces of a block, in the order they are drawn (for copying
/// a selection that runs through blocks that aren't on screen).
pub fn pieces_of(block: &Block) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(b: &Block, out: &mut Vec<String>) {
        match &b.kind {
            BlockKind::Heading { text, .. } | BlockKind::Paragraph(text) => {
                out.push(text.text.clone())
            }
            BlockKind::Code { text, .. } | BlockKind::Html(text) => out.push(text.clone()),
            BlockKind::Quote(bs) | BlockKind::Footnote { blocks: bs, .. } => {
                bs.iter().for_each(|b| walk(b, out))
            }
            BlockKind::List { items, .. } => items
                .iter()
                .for_each(|i| i.blocks.iter().for_each(|b| walk(b, out))),
            BlockKind::Table { head, rows, .. } => {
                let cols = head
                    .len()
                    .max(rows.iter().map(|r| r.len()).max().unwrap_or(0));
                for r in std::iter::once(head).chain(rows.iter()) {
                    for c in 0..cols {
                        out.push(r.get(c).map(|x| x.text.clone()).unwrap_or_default());
                    }
                }
            }
            BlockKind::Rule | BlockKind::FrontMatter(_) => {}
        }
    }
    walk(block, &mut out);
    out
}

/// Paint `range` of the runs with a selection background.
fn with_background(runs: Vec<TextRun>, range: Range<usize>, bg: gpui::Hsla) -> Vec<TextRun> {
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut pos = 0;
    for r in runs {
        let (s, e) = (pos, pos + r.len);
        pos = e;
        let a = range.start.clamp(s, e);
        let b = range.end.clamp(s, e);
        if a >= b {
            out.push(r);
            continue;
        }
        if a > s {
            out.push(TextRun {
                len: a - s,
                ..r.clone()
            });
        }
        out.push(TextRun {
            len: b - a,
            background_color: Some(bg),
            ..r.clone()
        });
        if e > b {
            out.push(TextRun { len: e - b, ..r });
        }
    }
    out
}

fn word_around(text: &str, at: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    let mut a = at.min(text.len());
    while a > 0 && !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = a;
    while let Some(c) = text[..a].chars().next_back().filter(|c| is_word(*c)) {
        a -= c.len_utf8();
    }
    while let Some(c) = text[b..].chars().next().filter(|c| is_word(*c)) {
        b += c.len_utf8();
    }
    a..b
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(bytes[i + 1]) * 16 + hex(bytes[i + 2]));
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Render for RenderView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::editor::element::trace() {
            eprintln!("moon-render-view {:?}", std::time::Instant::now());
        }
        if self.stale {
            self.stale = false;
            self.reparse(false, cx);
        }
        if self.pending_line.is_some() && self.version == self.doc.read(cx).text.version() {
            if let Some(l) = self.pending_line.take() {
                self.set_top_line(l, cx);
            }
        }
        if self
            .find
            .as_ref()
            .is_some_and(|f| f.searched != self.version)
        {
            self.research(false, cx);
        }
        let bar = self.find_bar(cx);
        let weak = cx.entity().downgrade();
        let p = ui::palette(cx);
        let s = &cx.global::<AppState>().settings;
        let reading: SharedString = s.reading_font.clone().into();
        div()
            .id("rendered")
            .relative()
            .on_action(cx.listener(|this, _: &Find, w, cx| this.open_find(w, cx)))
            .on_action(cx.listener(|this, _: &FindNext, w, cx| {
                if this.find.is_some() {
                    this.step_find(true, cx)
                } else {
                    this.open_find(w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FindPrevious, w, cx| {
                if this.find.is_some() {
                    this.step_find(false, cx)
                } else {
                    this.open_find(w, cx)
                }
            }))
            .key_context("Rendered Document")
            .track_focus(&self.focus)
            .size_full()
            .font_family(reading)
            .text_color(hsla(p.term_fg))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.scroll_by(px(-LINE * 2.), cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.scroll_by(px(LINE * 2.), cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll_by(-this.page(), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll_by(this.page(), cx)))
            .on_action(cx.listener(|this, _: &DocStart, _, cx| this.scroll_to_end(false, cx)))
            .on_action(cx.listener(|this, _: &DocEnd, _, cx| this.scroll_to_end(true, cx)))
            .on_action(cx.listener(|this, _: &CollapseCursors, w, cx| {
                if this.find.is_some() {
                    this.close_find(w, cx)
                } else {
                    cx.propagate()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, w, cx| {
                    w.focus(&this.focus);
                    let hit = this
                        .spell_pending
                        .take()
                        .and_then(|(ix, word)| this.source_of(ix, &word, cx));
                    cx.emit(RenderEvent::ContextMenu(ev.position, hit));
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    // A click outside any text clears the selection.
                    w.focus(&this.focus);
                    if !this.dragging {
                        this.selection = None;
                        cx.notify();
                    }
                }),
            )
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix, window, cx| this.render_block(ix, window, cx)),
                )
                .size_full(),
            )
            // Hears a drag wherever it goes, past the page's edges too.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let _ = weak.update(cx, |v, _| v.painted = Instant::now());
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                let _ = weak.update(cx, |v, cx| v.drag_edge(ev, bounds, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_background_splits_runs() {
        let f = gpui::font("Geist");
        let run = |len| TextRun {
            len,
            font: f.clone(),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let out = with_background(vec![run(5), run(5)], 3..7, gpui::white());
        let lens: Vec<_> = out.iter().map(|r| r.len).collect();
        assert_eq!(lens, vec![3, 2, 2, 3]);
        assert!(out[1].background_color.is_some() && out[2].background_color.is_some());
    }

    #[test]
    fn words_and_decoding() {
        assert_eq!(word_around("hello world", 7), 6..11);
        assert_eq!(percent_decode("a%20b.png"), "a b.png");
    }
}
