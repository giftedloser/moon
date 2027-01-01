//! The code view: a document's source with syntax colour, any number of
//! cursors, soft wrap, a minimap, find and replace, and IME input.
//!
//! The view keeps scroll position and the find bar; the document (shared
//! with every other view of it) keeps the text and cursors. Drawing is in
//! [`element`], which only shapes the rows on screen.

pub mod element;
pub mod find;
pub mod highlight;
pub mod layout;

use crate::{
    actions::*,
    doc::{Doc, DocEvent},
    files::Kind,
    state::AppState,
};
use element::{EditorElement, Frame};
use find::FindBar;
use gpui::{
    div, prelude::*, App, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle,
    Focusable, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollWheelEvent, Subscription, UTF16Selection, Window,
};
use moon_text::{movement as mv, Selection, Selections, WrapMap};
use std::{
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

/// How a drag extends: by character, word or line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Unit {
    Char,
    Word,
    Line,
}

#[derive(Clone, Debug)]
enum Drag {
    Text { unit: Unit, origin: Range<usize> },
    Scrollbar { grab: f32 },
    Minimap,
}

/// The caret easing to where it moved: short moves along a row glide,
/// anything else snaps (as Orbit's terminal cursor does).
#[derive(Default)]
pub struct CaretGlide {
    target: Option<gpui::Point<gpui::Pixels>>,
    from: Option<(gpui::Point<gpui::Pixels>, Instant)>,
}

impl CaretGlide {
    const MS: f32 = 70.0;

    /// Where to draw the caret this frame, and whether it's still moving.
    pub fn step(
        &mut self,
        target: gpui::Point<gpui::Pixels>,
        cell_w: gpui::Pixels,
        line_h: gpui::Pixels,
    ) -> (gpui::Point<gpui::Pixels>, bool) {
        let now = Instant::now();
        let current = self.position(now);
        if self.target != Some(target) {
            let near = current.is_some_and(|c| {
                (c.y - target.y).abs() < line_h * 0.5 && (c.x - target.x).abs() <= cell_w * 6.0
            });
            self.from = if near {
                current.map(|c| (c, now))
            } else {
                None
            };
            self.target = Some(target);
        }
        match self.position(now) {
            Some(p) if p != target => (p, true),
            _ => {
                self.from = None;
                (target, false)
            }
        }
    }

    fn position(&self, now: Instant) -> Option<gpui::Point<gpui::Pixels>> {
        let target = self.target?;
        let Some((from, start)) = self.from else {
            return Some(target);
        };
        let t = (now - start).as_secs_f32() * 1000.0 / Self::MS;
        if t >= 1.0 {
            return Some(target);
        }
        let e = 1.0 - (1.0 - t).powi(3);
        Some(gpui::point(
            from.x + (target.x - from.x) * e,
            from.y + (target.y - from.y) * e,
        ))
    }
}

pub enum EditorEvent {
    /// The view scrolled (split view keeps the render in step).
    Scrolled,
    /// Right-click: the workspace shows the menu here, with the misspelled
    /// word under the mouse, if any.
    ContextMenu(gpui::Point<gpui::Pixels>, Option<crate::spell::Hit>),
}

impl gpui::EventEmitter<EditorEvent> for EditorView {}

pub struct EditorView {
    pub doc: Entity<Doc>,
    pub focus: FocusHandle,
    /// Scroll position in pixels: where it is and where it is gliding to.
    pub scroll_y: f32,
    pub target_y: f32,
    glide_from: Option<(f32, Instant)>,
    pub scroll_x: f32,
    pub wrap: WrapMap,
    /// (document version, wrap width, tab size) the wrap map was built for.
    wrap_key: (u64, usize, usize),
    /// (document version, limit) last checked for an overlong line, and
    /// such a line if there is one.
    long_line: (u64, usize, Option<usize>),
    pub frame: Option<Frame>,
    drag: Option<(Drag, MouseButton)>,
    /// Where a drag is held, and the scrolling it does past an edge.
    drag_at: Point<Pixels>,
    edge_scroll: Option<gpui::Task<()>>,
    /// When this was last drawn: off screen, it can't be told a drag ended.
    painted: Instant,
    /// Bring the primary cursor into view on the next frame.
    pub autoscroll: bool,
    pub find: Option<Entity<FindBar>>,
    /// Fenced-code lines, for spelling (by text version).
    fences: Option<(u64, crate::spell::Fences, Rc<Vec<bool>>)>,
    /// The caret's glide (Orbit's smooth cursor), shared with the element.
    pub caret_glide: Rc<std::cell::RefCell<CaretGlide>>,
    /// The blink: whether the caret shows now, and the blink running.
    pub caret_on: bool,
    blink_epoch: usize,
    blink: Option<gpui::Task<()>>,
    /// IME composition in progress (absolute bytes).
    marked: Option<Range<usize>>,
    _subs: Vec<Subscription>,
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView {
    pub fn new(doc: Entity<Doc>, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.observe(&doc, |_, _, cx| cx.notify()),
            cx.subscribe(&doc, |this, _, ev: &DocEvent, cx| {
                if let DocEvent::Edited = ev {
                    if let Some(f) = &this.find {
                        f.update(cx, |f, cx| f.doc_changed(cx));
                    }
                }
            }),
        ];
        let tab = doc.read(cx).text.tab_size;
        Self {
            wrap: WrapMap::new(doc.read(cx).text.buffer(), 0, tab),
            wrap_key: (u64::MAX, 0, 0),
            long_line: (u64::MAX, 0, None),
            doc,
            focus: cx.focus_handle(),
            scroll_y: 0.0,
            target_y: 0.0,
            glide_from: None,
            scroll_x: 0.0,
            frame: None,
            drag: None,
            drag_at: Default::default(),
            edge_scroll: None,
            painted: Instant::now(),
            autoscroll: true,
            find: None,
            fences: None,
            caret_glide: Default::default(),
            caret_on: true,
            blink_epoch: 0,
            blink: None,
            marked: None,
            _subs: subs,
        }
    }

    fn settings(cx: &App) -> &crate::settings::Settings {
        &cx.global::<AppState>().settings
    }

    /// Re-wrap when the text, the width or the tab size changed. After
    /// edits only the lines they touched are wrapped again; a new width or
    /// tab size, or edits too far back to know, wrap everything.
    pub fn sync_wrap(&mut self, cols: usize, cx: &App) {
        let text = &self.doc.read(cx).text;
        let key = (text.version(), cols, text.tab_size);
        if key == self.wrap_key {
            return;
        }
        let (version, old_cols, old_tab) = self.wrap_key;
        let same_layout = version != u64::MAX && old_cols == cols && old_tab == text.tab_size;
        match text.line_edit_since(version).filter(|_| same_layout) {
            Some(e) => self
                .wrap
                .update(text.buffer(), e.start..e.old_end, e.new_end - e.start),
            None => self.wrap = WrapMap::new(text.buffer(), cols, text.tab_size),
        }
        self.wrap_key = key;
    }

    /// Whether the document has a line longer than `limit` bytes (too long
    /// to draw unwrapped). Checked once per text version: after an edit only
    /// the edited lines are looked at, unless they held the long line found
    /// before, and only then is the whole text scanned again.
    pub fn has_long_line(&mut self, limit: usize, cx: &App) -> bool {
        let text = &self.doc.read(cx).text;
        let version = text.version();
        let (seen, seen_limit, at) = self.long_line;
        if seen == version && seen_limit == limit {
            return at.is_some();
        }
        let edit = (seen != u64::MAX && seen_limit == limit)
            .then(|| text.line_edit_since(seen))
            .flatten();
        let found = long_line_after(text.buffer(), limit, edit, at);
        self.long_line = (version, limit, found);
        found.is_some()
    }

    // ---- editing ---------------------------------------------------------

    /// Run an edit on the document and tell everyone.
    /// The caret shows solid for a moment after you act, then blinks (as
    /// Orbit's does).
    pub fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.caret_on = true;
        self.blink_epoch += 1;
        let epoch = self.blink_epoch;
        if !Self::settings(cx).cursor_blink || crate::still() {
            self.blink = None;
            return;
        }
        self.blink = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            loop {
                let alive = this
                    .update(cx, |v, cx| {
                        if v.blink_epoch != epoch {
                            return false;
                        }
                        v.caret_on = !v.caret_on;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
            }
        }));
    }

    fn stop_blink(&mut self) {
        self.blink = None;
        self.blink_epoch += 1;
        self.caret_on = true;
    }

    pub fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut moon_text::Document)) {
        self.restart_blink(cx);
        self.marked = None;
        self.doc.update(cx, |d, cx| {
            f(&mut d.text);
            d.edited(cx);
        });
        self.autoscroll = true;
        cx.notify();
    }

    /// Move or select without changing text.
    fn motion(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut moon_text::Document)) {
        self.restart_blink(cx);
        self.marked = None;
        self.doc.update(cx, |d, cx| {
            f(&mut d.text);
            cx.notify();
        });
        self.autoscroll = true;
        cx.notify();
    }

    fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let kind = self.doc.read(cx).kind;
        // Typing a closer that's already there steps over it.
        if text.chars().count() == 1 {
            let c = text.chars().next().unwrap_or(' ');
            let doc = &self.doc.read(cx).text;
            let all_before_closer = doc
                .selections()
                .iter()
                .all(|s| s.is_empty() && doc.buffer().char_at(s.head) == Some(c));
            if matches!(c, ')' | ']' | '}' | '"' | '`') && all_before_closer {
                self.motion(cx, |d| d.move_right(false));
                return;
            }
            let pair = match c {
                '(' => Some(')'),
                '[' => Some(']'),
                '{' => Some('}'),
                '"' if kind != Kind::Markdown && kind != Kind::Text => Some('"'),
                '`' if kind == Kind::Markdown => Some('`'),
                _ => None,
            };
            if let Some(close) = pair {
                if kind != Kind::Text {
                    let wrap_selection = doc.selections().iter().all(|s| !s.is_empty());
                    let at_boundary = doc.selections().iter().all(|s| {
                        doc.buffer()
                            .char_at(s.end())
                            .is_none_or(|n| n.is_whitespace() || ")]}>,.;:".contains(n))
                    });
                    if wrap_selection {
                        let (l, r) = (c.to_string(), close.to_string());
                        self.edit(cx, |d| d.surround(&l, &r));
                        return;
                    }
                    if at_boundary {
                        let both = format!("{c}{close}");
                        self.edit(cx, |d| {
                            d.insert(&both);
                            d.move_left(false);
                        });
                        return;
                    }
                }
            }
        }
        let t = text.to_string();
        self.edit(cx, |d| d.insert(&t));
    }

    // ---- scrolling -------------------------------------------------------

    pub fn line_height(&self, cx: &App) -> f32 {
        let s = Self::settings(cx);
        (s.editor_font_size * s.editor_line_height).round()
    }

    /// Glide toward `y` (keyboard jumps, minimap clicks, outline jumps).
    pub fn scroll_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let y = y.max(0.0);
        if univrs_ui::still() {
            self.scroll_y = y;
            self.target_y = y;
            return;
        }
        self.glide_from = Some((self.scroll_y, Instant::now()));
        self.target_y = y;
        cx.notify();
    }

    /// Advance a glide; true while still moving.
    pub fn step_glide(&mut self) -> bool {
        let Some((from, at)) = self.glide_from else {
            self.scroll_y = self.target_y;
            return false;
        };
        let t = (at.elapsed().as_secs_f32() / 0.16).min(1.0);
        let e = 1.0 - (1.0 - t).powi(4);
        self.scroll_y = from + (self.target_y - from) * e;
        if t >= 1.0 {
            self.glide_from = None;
            self.scroll_y = self.target_y;
            false
        } else {
            true
        }
    }

    fn scroll_wheel(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lh = self.line_height(cx);
        let d = ev.delta.pixel_delta(gpui::px(lh));
        self.glide_from = None;
        self.scroll_y = (self.scroll_y - f32::from(d.y)).max(0.0);
        self.target_y = self.scroll_y;
        // Sideways only when unwrapped (a document with an overlong line
        // always wraps, whatever the setting).
        if self.wrap.width() == 0 {
            self.scroll_x = (self.scroll_x - f32::from(d.x)).max(0.0);
        }
        cx.emit(EditorEvent::Scrolled);
        cx.notify();
    }

    /// Scroll so that document line `line` sits a little below the top.
    pub fn reveal_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let row = self.wrap.line_rows(line).start;
        let lh = self.line_height(cx);
        self.scroll_to((row as f32 * lh - lh * 3.0).max(0.0), cx);
    }

    /// The document line at the top of the view (for split-view sync).
    pub fn top_line(&self, cx: &App) -> f32 {
        let lh = self.line_height(cx);
        let row = (self.scroll_y / lh).max(0.0);
        let (line, sub) = self.wrap.row_to_line(row as usize);
        let rows = self.wrap.line_rows(line);
        line as f32 + (sub as f32 + row.fract()) / rows.len().max(1) as f32
    }

    /// How far down the view is, 0 to 1 (split view with HTML).
    pub fn fraction(&self) -> f32 {
        match &self.frame {
            Some(f) if f.max_scroll > 0.0 => (self.scroll_y / f.max_scroll).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    pub fn set_fraction(&mut self, f: f32, cx: &mut Context<Self>) {
        // The page answering a glide of ours, still on its way.
        if self.glide_from.is_some() {
            return;
        }
        if let Some(fr) = &self.frame {
            self.scroll_y = f.clamp(0.0, 1.0) * fr.max_scroll;
            self.target_y = self.scroll_y;
            self.glide_from = None;
            cx.notify();
        }
    }

    /// Scroll so that (fractional) line `line` is at the top.
    pub fn set_top_line(&mut self, line: f32, cx: &mut Context<Self>) {
        let l = line.max(0.0).floor() as usize;
        let rows = self.wrap.line_rows(l);
        let row = rows.start as f32 + line.fract() * rows.len() as f32;
        self.scroll_y = row * self.line_height(cx);
        self.target_y = self.scroll_y;
        self.glide_from = None;
        cx.notify();
    }

    // ---- hit testing -----------------------------------------------------

    fn offset_at(&self, pos: Point<Pixels>, cx: &App) -> Option<usize> {
        let frame = self.frame.as_ref()?;
        Some(frame.offset_at(pos, self.doc.read(cx).text.buffer()))
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.restart_blink(cx);
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        if frame.in_scrollbar(ev.position) {
            let grab = frame.scrollbar_grab(ev.position, self.scroll_y);
            self.drag = Some((Drag::Scrollbar { grab }, ev.button));
            if grab < 0.0 {
                let y = frame.scroll_for_thumb_center(ev.position.y);
                self.scroll_to(y, cx);
                self.drag = Some((Drag::Scrollbar { grab: 0.5 }, ev.button));
            }
            return;
        }
        if frame.in_minimap(ev.position) {
            let y = frame.scroll_for_minimap(ev.position.y);
            self.scroll_to(y, cx);
            self.drag = Some((Drag::Minimap, ev.button));
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
        let Some(at) = self.offset_at(ev.position, cx) else {
            return;
        };
        let alt = ev.modifiers.alt;
        let shift = ev.modifiers.shift;
        let clicks = ev.click_count;
        // Clicking a line number selects that line.
        let in_gutter = frame.in_gutter(ev.position);
        self.marked = None;
        self.doc.update(cx, |d, cx| {
            let buf = d.text.buffer();
            let (unit, range) = if in_gutter || clicks >= 3 {
                let line = buf.line_of(at);
                (
                    Unit::Line,
                    buf.line_start(line)..buf.line_start(line + 1).max(buf.line_end(line)),
                )
            } else if clicks == 2 {
                (Unit::Word, mv::word_at(buf, at))
            } else {
                (Unit::Char, at..at)
            };
            let mut origin = range.clone();
            if shift && unit == Unit::Char {
                let p = d.text.selections().primary();
                // Dragging on goes from the same end.
                origin = p.anchor..p.anchor;
                let mut s = d.text.selections().clone();
                s.map(|sel| {
                    if sel == p {
                        Selection::new(p.anchor, at)
                    } else {
                        sel
                    }
                });
                d.text.set_selections(s);
            } else if alt {
                let mut s = d.text.selections().clone();
                s.push(Selection::new(range.start, range.end));
                d.text.set_selections(s);
            } else {
                d.text.select(range);
            }
            self.drag = Some((Drag::Text { unit, origin }, ev.button));
            cx.notify();
        });
        cx.notify();
    }

    /// The pointer moved, over the editor or, mid-drag, anywhere else.
    fn drag_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((drag, _)) = &self.drag else {
            return;
        };
        let drag = drag.clone();
        if ev.pressed_button.is_none() {
            self.drag = None;
            return;
        }
        match drag {
            Drag::Scrollbar { grab } => {
                if let Some(f) = &self.frame {
                    let y = f.scroll_for_thumb(ev.position.y, grab);
                    self.glide_from = None;
                    self.scroll_y = y;
                    self.target_y = y;
                    cx.emit(EditorEvent::Scrolled);
                    cx.notify();
                }
            }
            Drag::Minimap => {
                if let Some(f) = &self.frame {
                    let y = f.scroll_for_minimap(ev.position.y);
                    self.glide_from = None;
                    self.scroll_y = y;
                    self.target_y = y;
                    cx.emit(EditorEvent::Scrolled);
                    cx.notify();
                }
            }
            Drag::Text { .. } => {
                self.drag_at = ev.position;
                self.extend_drag(cx);
                self.scroll_past_edge(cx);
            }
        }
    }

    /// Take a text drag's selection to where the pointer is.
    fn extend_drag(&mut self, cx: &mut Context<Self>) {
        let Some((Drag::Text { unit, origin }, _)) = self.drag.clone() else {
            return;
        };
        let Some(at) = self.offset_at(self.drag_at, cx) else {
            return;
        };
        self.doc.update(cx, |d, cx| {
            let buf = d.text.buffer();
            let here = match unit {
                Unit::Char => at..at,
                Unit::Word => mv::word_at(buf, at),
                Unit::Line => {
                    let l = buf.line_of(at);
                    buf.line_start(l)..buf.line_start(l + 1).max(buf.line_end(l))
                }
            };
            let sel = if here.start < origin.start {
                Selection::new(origin.end, here.start)
            } else {
                Selection::new(origin.start, here.end.max(origin.end))
            };
            let p = d.text.selections().primary();
            if sel == p {
                return;
            }
            let mut s = d.text.selections().clone();
            s.map(|x| if x == p { sel } else { x });
            d.text.set_selections(s);
            cx.notify();
        });
        cx.notify();
    }

    /// Held past an edge, a text drag scrolls that way, faster further out,
    /// until it comes back or lets go.
    fn scroll_past_edge(&mut self, cx: &mut Context<Self>) {
        let out = |v: &Self| {
            let frame = v.frame.as_ref()?;
            let (x, y) = frame.past_edge(v.drag_at);
            let Some((Drag::Text { unit, .. }, _)) = &v.drag else {
                return None;
            };
            // Whole lines, or wrapped ones, have nothing to the side.
            let side = v.wrap.width() == 0 && *unit != Unit::Line;
            let x = if side { x } else { 0 };
            Some((x, y)).filter(|o| *o != (0, 0))
        };
        if self.edge_scroll.is_some() || out(self).is_none() {
            return;
        }
        self.edge_scroll = Some(cx.spawn(async move |this, cx| loop {
            let more = this.update(cx, |v, cx| {
                if v.painted.elapsed() > Duration::from_secs(1) {
                    v.drag = None;
                }
                let Some((x, y)) = out(v) else {
                    v.edge_scroll = None;
                    return false;
                };
                let lh = v.line_height(cx);
                let (max, widest) = v
                    .frame
                    .as_ref()
                    .map_or((0.0, 0.0), |f| (f.max_scroll, f.max_scroll_x()));
                v.glide_from = None;
                v.scroll_y = (v.scroll_y + y as f32 * lh).clamp(0.0, max);
                v.target_y = v.scroll_y;
                let most = widest.max(v.scroll_x);
                v.scroll_x = (v.scroll_x + x as f32 * lh).clamp(0.0, most);
                v.extend_drag(cx);
                cx.emit(EditorEvent::Scrolled);
                cx.notify();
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

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag = None;
    }

    // ---- vertical motion through wrapped rows -----------------------------

    fn vertical(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        // Borrowed out for the motion, not cloned: a big file's map is big.
        let wrap = std::mem::take(&mut self.wrap);
        self.motion(cx, |d| {
            let tab = d.tab_size;
            d.move_heads_goal(extend, |buf, sel| {
                let (line, col) = buf.point(sel.head);
                let (sub, row_start) = wrap.locate(line, col);
                let text = buf.line(line);
                let goal = sel
                    .goal
                    .unwrap_or_else(|| layout::column_at(&text[row_start..], col - row_start, tab));
                let row = wrap.line_rows(line).start + sub;
                let target = row as isize + delta;
                if target < 0 {
                    return (0, Some(goal));
                }
                if target as usize >= wrap.row_count() {
                    return (buf.len(), Some(goal));
                }
                let (tl, tsub) = wrap.row_to_line(target as usize);
                let ttext = buf.line(tl);
                let span = wrap.row_span(tl, tsub, ttext.len());
                let row_text = &ttext[span.clone()];
                // Walk to the goal column within the row.
                let mut c = 0;
                let mut at = row_text.len();
                for (i, ch) in row_text.char_indices() {
                    let w = moon_text::movement::char_width(ch, c, tab);
                    if c + w > goal {
                        at = if goal - c > w / 2 && w > 1 {
                            i + ch.len_utf8()
                        } else {
                            i
                        };
                        break;
                    }
                    c += w;
                }
                // A wrapped row's end belongs to the next row: stay before it.
                if at == row_text.len() && span.end < ttext.len() && at > 0 {
                    at = buf.clip(buf.line_start(tl) + span.start + at - 1)
                        - buf.line_start(tl)
                        - span.start;
                }
                (buf.line_start(tl) + span.start + at, Some(goal))
            });
        });
        self.wrap = wrap;
    }

    fn page_rows(&self) -> isize {
        self.frame
            .as_ref()
            .map(|f| f.visible_rows())
            .unwrap_or(20)
            .max(2) as isize
            - 2
    }

    // ---- clipboard -------------------------------------------------------

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let d = &self.doc.read(cx).text;
        let text = if d.selections().iter().all(|s| s.is_empty()) {
            // Nothing selected: copy the whole line, as editors do.
            let l = d.buffer().line_of(d.selections().primary().head);
            format!("{}\n", d.buffer().line(l))
        } else {
            d.selected_text()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        let none = self
            .doc
            .read(cx)
            .text
            .selections()
            .iter()
            .all(|s| s.is_empty());
        if none {
            self.edit(cx, |d| d.delete_lines());
        } else {
            self.edit(cx, |d| d.insert(""));
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.edit(cx, |d| d.paste(&text));
        }
    }

    // ---- find ------------------------------------------------------------

    pub fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let seed = {
            let d = &self.doc.read(cx).text;
            let p = d.selections().primary();
            (!p.is_empty() && !d.buffer().slice(p.range()).contains('\n'))
                .then(|| d.buffer().slice(p.range()).into_owned())
        };
        let bar = match &self.find {
            Some(b) => b.clone(),
            None => {
                let editor = cx.entity().downgrade();
                let doc = self.doc.clone();
                let b = cx.new(|cx| FindBar::new(doc, editor, window, cx));
                self.find = Some(b.clone());
                b
            }
        };
        bar.update(cx, |b, cx| b.open(seed, replace, window, cx));
        cx.notify();
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
        }
    }

    /// Select a match and bring it into view (the find bar calls this).
    /// Replace `range` with `text` (a spelling fix), as one undo step.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.edit(cx, |d| {
            let end = range.start + text.len();
            d.apply(
                vec![moon_text::Edit::new(range.clone(), text)],
                moon_text::EditKind::Other,
                Some(moon_text::Selections::single(moon_text::Selection::new(
                    end, end,
                ))),
            )
        });
    }

    /// Whether this document is spell-checked now (Markdown and text, not
    /// HTML, not past the size where colour stops).
    pub fn spell_kind(&self, cx: &App) -> Option<bool> {
        if !cx.global::<AppState>().settings.spell_check {
            return None;
        }
        let d = self.doc.read(cx);
        if d.text.len() > crate::doc::HIGHLIGHT_LIMIT {
            return None;
        }
        match d.kind {
            crate::files::Kind::Markdown => Some(true),
            crate::files::Kind::Text => Some(false),
            crate::files::Kind::Html => None,
        }
    }

    /// Which lines are fenced code (Markdown). Updated edit by edit, so
    /// typing doesn't rescan the document.
    pub fn fences(&mut self, cx: &App) -> Rc<Vec<bool>> {
        let d = self.doc.read(cx);
        let v = d.text.version();
        if let Some((at, _, shared)) = &self.fences {
            if *at == v {
                return shared.clone();
            }
        }
        let buf = d.text.buffer();
        let updated = self.fences.take().and_then(|(at, mut f, _)| {
            let e = d.text.line_edit_since(at)?;
            f.update(buf, e.start..e.old_end, e.new_end - e.start)
                .then_some(f)
        });
        let f = updated.unwrap_or_else(|| crate::spell::Fences::scan(buf));
        let shared = Rc::new(f.inside.clone());
        self.fences = Some((v, f, shared.clone()));
        shared
    }

    /// The misspelled word at `at`, if spelling is on here.
    fn spell_hit_at(&mut self, at: usize, cx: &App) -> Option<crate::spell::Hit> {
        let md = self.spell_kind(cx)?;
        let line = self.doc.read(cx).text.buffer().line_of(at);
        if md && self.fences(cx).get(line).copied().unwrap_or(false) {
            return None;
        }
        let buf = self.doc.read(cx).text.buffer();
        let ls = buf.line_start(line);
        let text = buf.line(line);
        crate::spell::line_errors(&text, md)
            .into_iter()
            .find(|r| ls + r.start <= at && at <= ls + r.end)
            .map(|r| crate::spell::Hit {
                word: text[r.clone()].to_string(),
                range: ls + r.start..ls + r.end,
            })
    }

    pub fn show_match(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.motion(cx, |d| d.select(range.clone()));
    }

    pub fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        self.motion(cx, |d| {
            let at = d.buffer().line_start(line);
            d.set_cursor(at);
        });
    }
}

impl EntityInputHandler for EditorView {
    // The platform sees the primary cursor's line, in UTF-16 units: enough
    // for composition and candidate windows, without converting a whole
    // 30 MB document on every keystroke.
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (line_start, text) = self.ime_line(cx);
        let range = utf16_to_bytes(&text, &r);
        actual.replace(bytes_to_utf16(&text, &range));
        let _ = line_start;
        Some(text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (start, text) = self.ime_line(cx);
        let p = self.doc.read(cx).text.selections().primary();
        let end = start + text.len();
        let a = p.start().clamp(start, end) - start;
        let b = p.end().clamp(start, end) - start;
        Some(UTF16Selection {
            range: bytes_to_utf16(&text, &(a..b)),
            reversed: p.reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let m = self.marked.clone()?;
        let (start, text) = self.ime_line(cx);
        if m.start < start || m.end > start + text.len() {
            return None;
        }
        Some(bytes_to_utf16(&text, &(m.start - start..m.end - start)))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        new: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Plain typing: every cursor types.
        if r.is_none() && self.marked.is_none() {
            if !new.is_empty() {
                self.type_text(new, cx);
            }
            return;
        }
        let (start, text) = self.ime_line(cx);
        let range = match (r, self.marked.clone()) {
            (Some(r), _) => {
                let b = utf16_to_bytes(&text, &r);
                start + b.start..start + b.end
            }
            (None, Some(m)) => m,
            (None, None) => unreachable!(),
        };
        let new = new.to_string();
        self.edit(cx, move |d| {
            d.select(range.clone());
            d.insert(&new);
        });
        self.marked = None;
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        new: &str,
        _sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, text) = self.ime_line(cx);
        let range = match (r, self.marked.clone()) {
            (Some(r), _) => {
                let b = utf16_to_bytes(&text, &r);
                start + b.start..start + b.end
            }
            (None, Some(m)) => m,
            (None, None) => {
                let p = self.doc.read(cx).text.selections().primary();
                p.range()
            }
        };
        let new_s = new.to_string();
        let rs = range.start;
        self.edit(cx, move |d| {
            d.select(range.clone());
            d.insert(&new_s);
        });
        self.marked = (!new.is_empty()).then(|| rs..rs + new.len());
    }

    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: gpui::Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<Pixels>> {
        let (start, text) = self.ime_line(cx);
        let b = utf16_to_bytes(&text, &r);
        let frame = self.frame.as_ref()?;
        frame.caret_bounds(start + b.start)
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self.offset_at(p, cx)?;
        let (start, text) = self.ime_line(cx);
        if at < start || at > start + text.len() {
            return None;
        }
        Some(bytes_to_utf16(&text, &(0..at - start)).end)
    }
}

impl EditorView {
    fn ime_line(&self, cx: &App) -> (usize, String) {
        let d = &self.doc.read(cx).text;
        let head = self
            .marked
            .as_ref()
            .map(|m| m.start)
            .unwrap_or(d.selections().primary().head);
        let line = d.buffer().line_of(head);
        (
            d.buffer().line_start(line),
            d.buffer().line(line).into_owned(),
        )
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }
}

/// A line longer than `limit` bytes after `edit` (None: unknown, look
/// everywhere), given `at`, such a line before it.
fn long_line_after(
    buf: &moon_text::Buffer,
    limit: usize,
    edit: Option<moon_text::LineEdit>,
    at: Option<usize>,
) -> Option<usize> {
    let Some(e) = edit else {
        return long_line(buf, limit);
    };
    // A long line the edit didn't touch is still there.
    let kept = at.and_then(|l| {
        if l < e.start {
            Some(l)
        } else if l >= e.old_end {
            Some(l - e.old_end + e.new_end)
        } else {
            None
        }
    });
    kept.or_else(|| (e.start..e.new_end).find(|&l| buf.line_len(l) > limit))
        // It was edited away: there may be another one elsewhere.
        .or_else(|| at.and_then(|_| long_line(buf, limit)))
}

/// The first line longer than `limit` bytes, found by scanning the text
/// for newlines (fast even over 30 MB, and done only when needed).
fn long_line(buf: &moon_text::Buffer, limit: usize) -> Option<usize> {
    let mut line = 0;
    let mut run = 0;
    for chunk in buf.rope().chunks() {
        let mut rest = chunk;
        while let Some(i) = rest.find('\n') {
            if run + i > limit {
                return Some(line);
            }
            run = 0;
            line += 1;
            rest = &rest[i + 1..];
        }
        run += rest.len();
        if run > limit {
            return Some(line);
        }
    }
    None
}

fn utf16_to_bytes(text: &str, r: &Range<usize>) -> Range<usize> {
    let conv = |u: usize| {
        let mut n = 0;
        for (i, c) in text.char_indices() {
            if n >= u {
                return i;
            }
            n += c.len_utf16();
        }
        text.len()
    };
    conv(r.start)..conv(r.end)
}

fn bytes_to_utf16(text: &str, r: &Range<usize>) -> Range<usize> {
    let conv = |b: usize| text[..b.min(text.len())].encode_utf16().count();
    conv(r.start)..conv(r.end)
}

macro_rules! motions {
    ($($action:ident => |$d:ident| $body:expr;)*) => {
        fn bind_motions(div: gpui::Stateful<gpui::Div>, cx: &mut Context<EditorView>) -> gpui::Stateful<gpui::Div> {
            div
            $(
                .on_action(cx.listener(|this, _: &$action, _, cx| this.motion(cx, |$d| $body)))
            )*
        }
    };
}

motions! {
    Left => |d| d.move_left(false);
    Right => |d| d.move_right(false);
    SelectLeft => |d| d.move_left(true);
    SelectRight => |d| d.move_right(true);
    WordLeft => |d| d.move_word_left(false);
    WordRight => |d| d.move_word_right(false);
    SelectWordLeft => |d| d.move_word_left(true);
    SelectWordRight => |d| d.move_word_right(true);
    Home => |d| d.move_home(false);
    End => |d| d.move_end(false);
    SelectHome => |d| d.move_home(true);
    SelectEnd => |d| d.move_end(true);
    DocStart => |d| d.move_to_start(false);
    DocEnd => |d| d.move_to_end(false);
    SelectDocStart => |d| d.move_to_start(true);
    SelectDocEnd => |d| d.move_to_end(true);
    SelectAll => |d| d.select_all();
    SelectLine => |d| d.select_line();
    SelectNextOccurrence => |d| d.select_next_occurrence();
    SelectAllOccurrences => |d| d.select_all_occurrences();
    AddCursorAbove => |d| d.add_cursor_vertical(-1);
    AddCursorBelow => |d| d.add_cursor_vertical(1);
}

macro_rules! edits {
    ($($action:ident => |$d:ident| $body:expr;)*) => {
        fn bind_edits(div: gpui::Stateful<gpui::Div>, cx: &mut Context<EditorView>) -> gpui::Stateful<gpui::Div> {
            div
            $(
                .on_action(cx.listener(|this, _: &$action, _, cx| this.edit(cx, |$d| { $body; })))
            )*
        }
    };
}

edits! {
    Backspace => |d| d.backspace();
    Delete => |d| d.delete_forward();
    DeleteWordLeft => |d| d.delete_word_left();
    DeleteWordRight => |d| d.delete_word_right();
    DeleteToStart => |d| d.delete_to_line_start();
    InsertNewline => |d| d.newline();
    Indent => |d| d.indent();
    Outdent => |d| d.outdent();
    DeleteLine => |d| d.delete_lines();
    MoveLineUp => |d| d.move_lines(true);
    MoveLineDown => |d| d.move_lines(false);
    DuplicateLine => |d| d.duplicate_lines();
    ToggleComment => |d| d.toggle_comment();
    SortLines => |d| d.sort_lines(false);
    SortLinesDescending => |d| d.sort_lines(true);
    UniqueLines => |d| d.unique_lines();
    ReverseLines => |d| d.reverse_lines();
    JoinLines => |d| d.join_lines();
    TrimTrailingWhitespace => |d| d.trim_trailing_whitespace();
    UpperCase => |d| d.change_case(moon_text::Case::Upper);
    LowerCase => |d| d.change_case(moon_text::Case::Lower);
    TitleCase => |d| d.change_case(moon_text::Case::Title);
    Undo => |d| d.undo();
    Redo => |d| d.redo();
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Blink only while this editor has the keyboard.
        let focused = self.focus.is_focused(window);
        let want_blink = focused && Self::settings(cx).cursor_blink;
        if want_blink && self.blink.is_none() {
            self.restart_blink(cx);
        } else if !want_blink && self.blink.is_some() {
            self.stop_blink();
        }
        // Keep the syntax tree current before drawing.
        let s = Self::settings(cx);
        let (tab, soft) = (s.tab_size, s.soft_tabs);
        self.doc.update(cx, |d, cx| {
            d.text.tab_size = tab;
            d.text.soft_tabs = soft;
            d.refresh_syntax(cx)
        });
        let kind = self.doc.read(cx).kind;
        let find = self.find.clone();
        let root = div()
            .id("editor")
            .key_context("Editor Document")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .cursor(gpui::CursorStyle::IBeam)
            .on_scroll_wheel(cx.listener(Self::scroll_wheel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, w, cx| {
                    w.focus(&this.focus);
                    // Right-click outside the selection moves the cursor
                    // there, so the menu acts where you clicked.
                    let hit = this.offset_at(ev.position, cx).and_then(|at| {
                        let inside = this
                            .doc
                            .read(cx)
                            .text
                            .selections()
                            .iter()
                            .any(|s| s.start() <= at && at <= s.end() && !s.is_empty());
                        if !inside {
                            this.motion(cx, |d| d.set_cursor(at));
                        }
                        this.spell_hit_at(at, cx)
                    });
                    cx.emit(EditorEvent::ContextMenu(ev.position, hit));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.vertical(-1, false, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.vertical(1, false, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.vertical(-1, true, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.vertical(1, true, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| {
                let n = this.page_rows();
                this.vertical(-n, false, cx)
            }))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| {
                let n = this.page_rows();
                this.vertical(n, false, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
                let n = this.page_rows();
                this.vertical(-n, true, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| {
                let n = this.page_rows();
                this.vertical(n, true, cx)
            }))
            .on_action(cx.listener(|this, _: &CollapseCursors, w, cx| {
                let d = &this.doc.read(cx).text;
                if d.selections().len() > 1 {
                    this.motion(cx, |d| d.collapse_selections());
                } else if this.find.is_some() {
                    this.close_find(w, cx);
                } else if !d.selections().primary().is_empty() {
                    this.motion(cx, |d| {
                        let h = d.selections().primary().head;
                        d.set_cursor(h)
                    });
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Find, w, cx| this.open_find(false, w, cx)))
            .on_action(cx.listener(|this, _: &Replace, w, cx| this.open_find(true, w, cx)))
            .on_action(cx.listener(|this, _: &FindNext, w, cx| {
                if let Some(f) = this.find.clone() {
                    f.update(cx, |f, cx| f.step(true, w, cx));
                } else {
                    this.open_find(false, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindPrevious, w, cx| {
                if let Some(f) = this.find.clone() {
                    f.update(cx, |f, cx| f.step(false, w, cx));
                }
            }))
            .on_action(cx.listener(move |this, _: &Bold, _, cx| {
                if kind == Kind::Markdown {
                    this.edit(cx, |d| d.surround("**", "**"));
                } else if kind == Kind::Html {
                    this.edit(cx, |d| d.surround("<strong>", "</strong>"));
                }
            }))
            .on_action(cx.listener(move |this, _: &Italic, _, cx| {
                if kind == Kind::Markdown {
                    this.edit(cx, |d| d.surround("*", "*"));
                } else if kind == Kind::Html {
                    this.edit(cx, |d| d.surround("<em>", "</em>"));
                }
            }))
            .on_action(cx.listener(move |this, _: &InlineCode, _, cx| {
                if kind == Kind::Markdown {
                    this.edit(cx, |d| d.surround("`", "`"));
                } else if kind == Kind::Html {
                    this.edit(cx, |d| d.surround("<code>", "</code>"));
                }
            }))
            .on_action(cx.listener(move |this, _: &InsertLink, _, cx| {
                if kind == Kind::Markdown {
                    this.edit(cx, |d| d.surround("[", "](https://)"));
                } else if kind == Kind::Html {
                    this.edit(cx, |d| d.surround("<a href=\"\">", "</a>"));
                }
            }));
        let root = bind_motions(root, cx);
        let root = bind_edits(root, cx);
        let _ = window;
        root.child(EditorElement::new(cx.entity()))
            .when_some(find, |d, f| d.child(f))
    }
}

/// Extension used above: move heads with an explicit goal column.
trait MoveGoal {
    fn move_heads_goal(
        &mut self,
        extend: bool,
        f: impl FnMut(&moon_text::Buffer, Selection) -> (usize, Option<usize>),
    );
}

impl MoveGoal for moon_text::Document {
    fn move_heads_goal(
        &mut self,
        extend: bool,
        mut f: impl FnMut(&moon_text::Buffer, Selection) -> (usize, Option<usize>),
    ) {
        let buf = self.buffer().clone();
        let mut s: Selections = self.selections().clone();
        s.map(|sel| {
            let (head, goal) = f(&buf, sel);
            let mut n = sel.moved(head, extend);
            n.goal = goal;
            n
        });
        self.set_selections(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_overlong_line() {
        let b = moon_text::Buffer::new("short\nexactly10!\n");
        assert_eq!(long_line(&b, 10), None);
        assert_eq!(long_line(&b, 9), Some(1));
        assert_eq!(long_line(&b, 4), Some(0));
        // A long last line with no newline, across the rope's chunks.
        let text = format!("a\nb\n{}", "x".repeat(100_000));
        let b = moon_text::Buffer::new(&text);
        assert_eq!(long_line(&b, 16 * 1024), Some(2));
        assert_eq!(long_line(&b, 100_000), None);
        // Many short lines spanning many chunks.
        let b = moon_text::Buffer::new(&"word word\n".repeat(50_000));
        assert_eq!(long_line(&b, 9), None);
        assert_eq!(long_line(&b, 8), Some(0));
    }

    #[test]
    fn overlong_lines_are_tracked_through_edits() {
        let long = "x".repeat(20);
        let mut d = moon_text::Document::new(&format!("a\n{long}\nb\n{long}"));
        let mut at = long_line(d.buffer(), 10);
        assert_eq!(at, Some(1));
        let mut v = d.version();
        let step = |d: &moon_text::Document, at: &mut Option<usize>, v: &mut u64| {
            *at = long_line_after(d.buffer(), 10, d.line_edit_since(*v), *at);
            *v = d.version();
            // Whatever it reports really is long, and none is missed.
            assert_eq!(at.is_some(), long_line(d.buffer(), 10).is_some());
            if let Some(l) = *at {
                assert!(d.buffer().line_len(l) > 10);
            }
        };
        // An edit above it moves it down.
        d.set_cursor(0);
        d.insert("new\n");
        step(&d, &mut at, &mut v);
        assert_eq!(at, Some(2));
        // Shortening it finds the other one.
        let s = d.buffer().line_start(2);
        d.select(s..s + 15);
        d.insert("");
        step(&d, &mut at, &mut v);
        assert_eq!(at, Some(4));
        // Shortening that leaves none.
        let s = d.buffer().line_start(4);
        d.select(s..s + 15);
        d.insert("");
        step(&d, &mut at, &mut v);
        assert_eq!(at, None);
        // Typing a long line makes one.
        d.set_cursor(0);
        d.insert(&long);
        step(&d, &mut at, &mut v);
        assert_eq!(at, Some(0));
    }
}
