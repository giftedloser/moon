//! Drawing the code view. Only rows on screen are shaped; the minimap
//! draws its rows as runs of ink in their syntax colours, the way Orbit's
//! scrollback map draws terminal output.

use super::{highlight::Style, layout::RowText, EditorView};
use crate::{settings::CaretShape, state::AppState};
use gpui::{
    fill, point, px, relative, size, App, Bounds, ElementId, ElementInputHandler, Entity, Font,
    FontFallbacks, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla, IntoElement,
    LayoutId, Pixels, Point, ShapedLine, SharedString, StrikethroughStyle, TextRun, UnderlineStyle,
    Window,
};
use moon_text::Buffer;
use std::ops::Range;
use univrs_ui::hsla;

const SCROLLBAR_W: f32 = 10.0;
const MINIMAP_W: f32 = 76.0;
const MINIMAP_ROW: f32 = 2.0;
/// The longest row drawn unwrapped (a minified page can be one 30 MB
/// line). A document with a longer line is always wrapped.
const MAX_ROW_BYTES: usize = 16 * 1024;

pub struct EditorElement {
    view: Entity<EditorView>,
}

impl EditorElement {
    pub fn new(view: Entity<EditorView>) -> Self {
        Self { view }
    }
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// One drawn row.
pub struct RowFrame {
    pub y: Pixels,
    pub line: usize,
    pub sub: usize,
    /// Absolute byte range of the row in the document.
    pub start: usize,
    pub end: usize,
    /// True for the last row of its line (where the newline sits).
    pub line_end: bool,
    pub text: RowText,
    pub shaped: ShapedLine,
}

/// What the last frame drew, for hit testing and scroll maths.
pub struct Frame {
    pub bounds: Bounds<Pixels>,
    pub text_x: Pixels,
    pub gutter_w: Pixels,
    pub line_h: Pixels,
    pub scroll_x: Pixels,
    pub rows: Vec<RowFrame>,
    pub max_scroll: f32,
    pub scrollbar: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
    pub minimap: Option<MinimapFrame>,
}

pub struct MinimapFrame {
    pub bounds: Bounds<Pixels>,
    pub first_row: usize,
    pub row_h: f32,
}

impl Frame {
    pub fn visible_rows(&self) -> usize {
        (f32::from(self.bounds.size.height) / f32::from(self.line_h)) as usize
    }

    pub fn in_gutter(&self, p: Point<Pixels>) -> bool {
        p.x < self.bounds.left() + self.gutter_w
    }

    pub fn in_scrollbar(&self, p: Point<Pixels>) -> bool {
        self.scrollbar.is_some_and(|(track, _)| track.contains(&p))
    }

    pub fn in_minimap(&self, p: Point<Pixels>) -> bool {
        self.minimap.as_ref().is_some_and(|m| m.bounds.contains(&p))
    }

    /// Where on the thumb the pointer grabbed (0..1), or -1 off the thumb.
    pub fn scrollbar_grab(&self, p: Point<Pixels>, _scroll: f32) -> f32 {
        match self.scrollbar {
            Some((_, thumb)) if thumb.contains(&p) => {
                f32::from(p.y - thumb.top()) / f32::from(thumb.size.height).max(1.0)
            }
            _ => -1.0,
        }
    }

    pub fn scroll_for_thumb(&self, y: Pixels, grab: f32) -> f32 {
        let Some((track, thumb)) = self.scrollbar else {
            return 0.0;
        };
        let th = f32::from(thumb.size.height);
        let room = (f32::from(track.size.height) - th).max(1.0);
        let top = f32::from(y - track.top()) - grab * th;
        (top / room).clamp(0.0, 1.0) * self.max_scroll
    }

    pub fn scroll_for_thumb_center(&self, y: Pixels) -> f32 {
        self.scroll_for_thumb(y, 0.5)
    }

    pub fn scroll_for_minimap(&self, y: Pixels) -> f32 {
        let Some(m) = &self.minimap else {
            return 0.0;
        };
        let row = m.first_row as f32 + f32::from(y - m.bounds.top()) / m.row_h;
        let lh = f32::from(self.line_h);
        let view_rows = f32::from(self.bounds.size.height) / lh;
        ((row - view_rows / 2.0) * lh).clamp(0.0, self.max_scroll)
    }

    /// How far a drag at `p` is past the edges, in steps to scroll: left
    /// and up negative, 0 within.
    pub fn past_edge(&self, p: Point<Pixels>) -> (i32, i32) {
        let step = |at: Pixels, from: Pixels, to: Pixels| {
            let by = |out: Pixels| 1 + ((out / self.line_h) as i32).clamp(0, 9);
            if at < from {
                -by(from - at)
            } else if at >= to {
                by(at - to)
            } else {
                0
            }
        };
        let b = self.bounds;
        let right = self
            .minimap
            .as_ref()
            .map(|m| m.bounds.left())
            .or(self.scrollbar.map(|(track, _)| track.left()))
            .unwrap_or(b.right());
        (
            step(p.x, b.left() + self.gutter_w, right),
            step(p.y, b.top(), b.bottom()),
        )
    }

    /// How far sideways the rows on screen reach.
    pub fn max_scroll_x(&self) -> f32 {
        let widest = self
            .rows
            .iter()
            .map(|r| f32::from(r.shaped.width))
            .fold(0.0, f32::max);
        let left = f32::from(self.text_x - self.bounds.left());
        let room = f32::from(self.bounds.size.width) - left - MINIMAP_W - SCROLLBAR_W;
        (widest + 40.0 - room).max(0.0)
    }

    /// The document offset under a point.
    pub fn offset_at(&self, pos: Point<Pixels>, buf: &Buffer) -> usize {
        let Some(first) = self.rows.first() else {
            return 0;
        };
        if pos.y < first.y {
            return if first.line == 0 && first.sub == 0 {
                0
            } else {
                first.start
            };
        }
        let row = self
            .rows
            .iter()
            .rev()
            .find(|r| pos.y >= r.y)
            .unwrap_or(first);
        if pos.y >= row.y + self.line_h && std::ptr::eq(row, self.rows.last().unwrap()) {
            return buf.len().min(row.end.max(row.start));
        }
        let x = pos.x - self.text_x + self.scroll_x;
        let idx = row.shaped.closest_index_for_x(x);
        let src = row.text.to_source(idx);
        buf.clip(row.start + src)
    }

    /// The caret rectangle at `offset`, if on screen.
    pub fn caret_bounds(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let row = self.row_of(offset)?;
        let x = self.x_in(row, offset);
        Some(Bounds::new(point(x, row.y), size(px(2.), self.line_h)))
    }

    fn row_of(&self, offset: usize) -> Option<&RowFrame> {
        // A wrap break belongs to the row it starts.
        self.rows
            .iter()
            .find(|r| offset >= r.start && (offset < r.end || (offset == r.end && r.line_end)))
    }

    fn x_in(&self, row: &RowFrame, offset: usize) -> Pixels {
        let d = row
            .text
            .to_display(offset.saturating_sub(row.start).min(row.end - row.start));
        self.text_x + row.shaped.x_for_index(d) - self.scroll_x
    }
}

fn mono(family: &SharedString) -> Font {
    Font {
        family: family.clone(),
        features: FontFeatures::disable_ligatures(),
        fallbacks: Some(FontFallbacks::from_fonts(fallbacks())),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

fn fallbacks() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        vec!["Menlo".into(), "Apple Color Emoji".into()]
    }
    #[cfg(windows)]
    {
        vec![
            "Cascadia Mono".into(),
            "Consolas".into(),
            "Segoe UI Symbol".into(),
            "Segoe UI Emoji".into(),
        ]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        vec!["DejaVu Sans Mono".into(), "Noto Color Emoji".into()]
    }
}

/// A wavy underline under `range` of the runs (a misspelled word).
pub fn squiggle(runs: Vec<TextRun>, range: Range<usize>, color: Hsla) -> Vec<TextRun> {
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
            underline: Some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: true,
            }),
            ..r.clone()
        });
        if e > b {
            out.push(TextRun { len: e - b, ..r });
        }
    }
    out
}

/// Text runs for a row from highlight spans (absolute offsets).
fn runs_for(
    row: &RowText,
    start: usize,
    spans: &[(Range<usize>, Style)],
    base: &Font,
    fg: Hsla,
    marked: Option<&Range<usize>>,
) -> Vec<TextRun> {
    let len = row.display.len();
    let mut out: Vec<TextRun> = Vec::new();
    let mut at = 0usize;
    let end = start + row.map.last().map(|m| m.0).unwrap_or(0);
    let plain = |n: usize| TextRun {
        len: n,
        font: base.clone(),
        color: fg,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let first = spans.partition_point(|(r, _)| r.end <= start);
    for (r, s) in &spans[first..] {
        if r.start >= end {
            break;
        }
        let a = row.to_display(r.start.max(start) - start);
        let b = row.to_display(r.end.min(end) - start);
        if b <= a || a < at {
            continue;
        }
        if a > at {
            out.push(plain(a - at));
        }
        let mut font = base.clone();
        if let Some(w) = s.weight {
            font.weight = w;
        }
        font.style = s.font_style();
        out.push(TextRun {
            len: b - a,
            font,
            color: s.color,
            background_color: None,
            underline: s.underline.then_some(UnderlineStyle {
                color: Some(s.color),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: s.strike.then_some(StrikethroughStyle {
                color: Some(s.color),
                thickness: px(1.),
            }),
        });
        at = b;
    }
    if at < len {
        out.push(plain(len - at));
    }
    // IME composition is underlined.
    if let Some(m) = marked {
        if m.start < end && m.end > start {
            let a = row.to_display(m.start.max(start) - start);
            let b = row.to_display(m.end.min(end) - start);
            let mut pos = 0;
            for r in out.iter_mut() {
                let (rs, re) = (pos, pos + r.len);
                if rs < b && re > a {
                    r.underline = Some(UnderlineStyle {
                        color: Some(r.color),
                        thickness: px(1.),
                        wavy: false,
                    });
                }
                pos = re;
            }
        }
    }
    if out.is_empty() {
        out.push(plain(0));
    }
    out
}

pub struct Prepaint {
    frame: Frame,
    selections: Vec<(Bounds<Pixels>, bool)>,
    current_lines: Vec<Bounds<Pixels>>,
    cursors: Vec<Bounds<Pixels>>,
    matches: Vec<(Bounds<Pixels>, bool)>,
    brackets: Vec<Bounds<Pixels>>,
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
    minimap_ink: Vec<(Bounds<Pixels>, Hsla)>,
    minimap_view: Option<Bounds<Pixels>>,
    focused: bool,
    /// The blink's on phase, and the caret's shape.
    caret_on: bool,
    caret_shape: CaretShape,
    moving: bool,
    /// When this frame's work began (for `MOON_TRACE`).
    started: std::time::Instant,
}

impl gpui::Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let started = std::time::Instant::now();
        let state = cx.global::<AppState>();
        let s = state.settings.clone();
        let p = state.palette.clone();
        let family: SharedString = s.mono_font.clone().into();
        let base = mono(&family);
        let font_size = px(s.editor_font_size);
        let ts = window.text_system().clone();
        let font_id = ts.resolve_font(&base);
        let char_w = ts
            .advance(font_id, font_size, 'm')
            .map(|a| a.width)
            .unwrap_or(px(s.editor_font_size * 0.6));
        let scale = window.scale_factor().max(1.0);
        let line_h =
            px(((s.editor_font_size * s.editor_line_height * scale).round() / scale).max(1.0));
        // Settings, Layout: the space above the first line and beside the
        // gutter (Orbit's terminal padding).
        let pad_top = s.padding_y;
        let pad_x = s.padding_x;
        let lh = f32::from(line_h);
        let fg = hsla(p.term_fg);

        let (line_count, digits) = {
            let n = self.view.read(cx).doc.read(cx).text.buffer().line_count();
            (n, n.max(1).ilog10() as usize + 1)
        };
        let _ = line_count;
        let gutter_w = if s.line_numbers {
            char_w * digits.max(2) as f32 + px(28.)
        } else {
            px(16.)
        };
        let minimap_on = s.minimap && f32::from(bounds.size.width) > 560.0;
        let right = px(SCROLLBAR_W) + if minimap_on { px(MINIMAP_W) } else { px(0.) };
        let text_x = bounds.left() + gutter_w + px(pad_x);
        let text_w = bounds.size.width - gutter_w - px(pad_x) - right - px(10.);
        // A line longer than MAX_ROW_BYTES can't be drawn unwrapped (its
        // end would be cut off and unreachable), so such a document always
        // wraps.
        let wrapped = s.wrap
            || self
                .view
                .update(cx, |v, cx| v.has_long_line(MAX_ROW_BYTES, cx));
        let cols = if wrapped {
            ((f32::from(text_w) / f32::from(char_w)).floor() as usize).max(16)
        } else {
            0
        };
        let height = f32::from(bounds.size.height);
        let focused = self.view.read(cx).focus.is_focused(window);

        // Wrap, glide, clamp and autoscroll.
        let (scroll_y, scroll_x, moving, total_rows, max_scroll) = self.view.update(cx, |v, cx| {
            v.sync_wrap(cols, cx);
            let was = v.scroll_y;
            let moving = v.step_glide();
            let total = v.wrap.row_count();
            let content = total as f32 * lh + pad_top;
            let max_scroll = (content - height * 0.35)
                .max(0.0)
                .max(content - height)
                .max(0.0);
            if v.autoscroll {
                v.autoscroll = false;
                let doc = v.doc.read(cx);
                let head = doc.text.selections().primary().head;
                let row = v.wrap.row_of(doc.text.buffer(), head) as f32;
                let y = row * lh + pad_top;
                let margin = (lh * 3.0).min(height / 3.0);
                if y < v.target_y + margin {
                    v.target_y = (y - margin).max(0.0);
                    v.scroll_y = v.target_y;
                } else if y + lh > v.target_y + height - margin {
                    v.target_y = (y + lh - height + margin).max(0.0);
                    v.scroll_y = v.target_y;
                }
                if !wrapped {
                    let buf = doc.text.buffer();
                    let (line, col) = buf.point(head);
                    let text = buf.line(line);
                    let c =
                        super::layout::column_at(&text, col.min(MAX_ROW_BYTES), doc.text.tab_size);
                    let x = c as f32 * f32::from(char_w);
                    let w = f32::from(text_w);
                    if x < v.scroll_x + 40.0 {
                        v.scroll_x = (x - 40.0).max(0.0);
                    } else if x > v.scroll_x + w - 40.0 {
                        v.scroll_x = x - w + 40.0;
                    }
                }
            }
            if wrapped {
                v.scroll_x = 0.0;
            }
            // Moved by the keyboard, a jump or a glide: a split view follows.
            if v.scroll_y != was {
                cx.emit(super::EditorEvent::Scrolled);
            }
            v.scroll_y = v.scroll_y.clamp(0.0, max_scroll);
            v.target_y = v.target_y.clamp(0.0, max_scroll);
            (v.scroll_y, v.scroll_x, moving, total, max_scroll)
        });

        // Spelling: Markdown (outside fenced code) and text.
        let (spell_md, fences) = self.view.update(cx, |v, cx| match v.spell_kind(cx) {
            Some(true) => (Some(true), Some(v.fences(cx))),
            Some(false) => (Some(false), None),
            None => (None, None),
        });
        let view = self.view.read(cx);
        let doc = view.doc.read(cx);
        let buf = doc.text.buffer();
        let tab = doc.text.tab_size;
        let wrap = &view.wrap;
        let marked = view.marked();

        // Rows on screen.
        let first_row = ((scroll_y - pad_top) / lh).floor().max(0.0) as usize;
        let last_row = (((scroll_y + height) / lh).ceil() as usize + 1).min(total_rows);
        let mut rows_src: Vec<(usize, usize, usize, usize, bool)> = Vec::new();
        if first_row < last_row {
            let (mut line, mut sub) = wrap.row_to_line(first_row);
            for _ in first_row..last_row {
                if line >= buf.line_count() {
                    break;
                }
                let len = buf.line_len(line);
                let span = wrap.row_span(line, sub, len);
                let nrows = wrap.line_rows(line).len();
                let ls = buf.line_start(line);
                let end = if cols == 0 {
                    ls + span.end.min(MAX_ROW_BYTES)
                } else {
                    ls + span.end
                };
                rows_src.push((
                    line,
                    sub,
                    buf.clip(ls + span.start),
                    buf.clip(end),
                    sub + 1 >= nrows,
                ));
                if sub + 1 < nrows {
                    sub += 1;
                } else {
                    line += 1;
                    sub = 0;
                }
            }
        }
        let vis_range =
            rows_src.first().map(|r| r.2).unwrap_or(0)..rows_src.last().map(|r| r.3).unwrap_or(0);

        // Minimap rows.
        let mm_rows_fit = (height / MINIMAP_ROW) as usize;
        let mm_first = if !minimap_on || total_rows <= mm_rows_fit {
            0
        } else {
            let ratio = if max_scroll > 0.0 {
                scroll_y / max_scroll
            } else {
                0.0
            };
            ((total_rows - mm_rows_fit) as f32 * ratio) as usize
        };
        let mm_last = (mm_first + mm_rows_fit).min(total_rows);
        let mm_range = if minimap_on && mm_first < mm_last {
            let (l0, _) = wrap.row_to_line(mm_first);
            let (l1, _) = wrap.row_to_line(mm_last.saturating_sub(1));
            buf.line_start(l0)..buf.line_end(l1)
        } else {
            vis_range.clone()
        };
        let span_range = vis_range.start.min(mm_range.start)..vis_range.end.max(mm_range.end);
        let spans = doc.syntax.spans(buf.rope(), span_range, &p);

        let mut rows = Vec::with_capacity(rows_src.len());
        let mut numbers = Vec::new();
        let primary_line = buf.line_of(doc.text.selections().primary().head);
        let num_font = base.clone();
        for (i, (line, sub, start, end, line_end)) in rows_src.iter().copied().enumerate() {
            let y = bounds.top() + px(pad_top) + line_h * (first_row + i) as f32 - px(scroll_y);
            let src = buf.slice(start..end);
            let text = RowText::new(&src, 0, tab);
            let mut runs = runs_for(&text, start, &spans, &base, fg, marked.as_ref());
            if let Some(md) = spell_md {
                let fenced = fences
                    .as_ref()
                    .is_some_and(|f| f.get(line).copied().unwrap_or(false));
                if !fenced {
                    let ls = buf.line_start(line);
                    for r in crate::spell::line_errors(&buf.line(line), md) {
                        let (a, b) = (ls + r.start, ls + r.end);
                        if a < end && b > start {
                            let da = text.to_display(a.max(start) - start);
                            let db = text.to_display(b.min(end) - start);
                            runs = squiggle(runs, da..db, p.err);
                        }
                    }
                }
            }
            let shaped = ts.shape_line(
                SharedString::from(text.display.clone()),
                font_size,
                &runs,
                None,
            );
            if s.line_numbers && sub == 0 {
                let label = (line + 1).to_string();
                let color = if line == primary_line {
                    p.fg_muted
                } else {
                    p.fg_faint
                };
                let run = TextRun {
                    len: label.len(),
                    font: num_font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let n = ts.shape_line(SharedString::from(label), font_size * 0.86, &[run], None);
                let nx = bounds.left() + gutter_w - px(14.) - n.width;
                let ny = y + (line_h - line_h * 0.86) / 2.0;
                numbers.push((point(nx, ny), n));
            }
            rows.push(RowFrame {
                y,
                line,
                sub,
                start,
                end,
                line_end,
                text,
                shaped,
            });
        }

        let scrollbar = (total_rows as f32 * lh + pad_top > height).then(|| {
            let track = Bounds::new(
                point(bounds.right() - px(SCROLLBAR_W), bounds.top()),
                size(px(SCROLLBAR_W), bounds.size.height),
            );
            let content = total_rows as f32 * lh + pad_top + height * 0.65;
            let th = (height * height / content).clamp(28.0, height);
            let ty = if max_scroll > 0.0 {
                scroll_y / max_scroll * (height - th)
            } else {
                0.0
            };
            let thumb = Bounds::new(
                point(track.left() + px(2.), track.top() + px(ty)),
                size(px(SCROLLBAR_W - 4.), px(th)),
            );
            (track, thumb)
        });

        let mut frame = Frame {
            bounds,
            text_x,
            gutter_w,
            line_h,
            scroll_x: px(scroll_x),
            rows,
            max_scroll,
            scrollbar,
            minimap: None,
        };

        // Selections, current lines, cursors.
        let mut selections = Vec::new();
        let mut current_lines = Vec::new();
        let mut cursors = Vec::new();
        let sel_list: Vec<_> = doc.text.selections().iter().copied().collect();
        let text_left = text_x - px(4.);
        let text_right = bounds.right() - right;
        for row in &frame.rows {
            for sel in &sel_list {
                let (a, b) = (sel.start(), sel.end());
                if sel.is_empty() {
                    if a >= row.start
                        && a <= row.end
                        && (a < row.end || row.line_end || a == row.start)
                        && (row.sub == 0 || buf.line_of(a) == row.line)
                    {
                        current_lines.push(Bounds::new(
                            point(text_left, row.y),
                            size(text_right - text_left, line_h),
                        ));
                    }
                    continue;
                }
                if b < row.start || a > row.end || (a == row.end && !row.line_end) {
                    continue;
                }
                let x0 = if a <= row.start {
                    text_x - frame.scroll_x
                } else {
                    frame.x_in(row, a)
                };
                let past = b > row.end;
                let mut x1 = if past {
                    frame.x_in(row, row.end)
                } else {
                    frame.x_in(row, b)
                };
                if past && row.line_end {
                    x1 += char_w * 0.6;
                }
                if x1 > x0 {
                    selections.push((Bounds::new(point(x0, row.y), size(x1 - x0, line_h)), true));
                }
            }
        }
        current_lines.dedup_by(|a, b| a.origin.y == b.origin.y);
        // Carets in the chosen shape; the primary one glides (Orbit's
        // smooth cursor) and blinks.
        let shape = s.caret;
        let caret_at = |x: Pixels, y: Pixels| match shape {
            CaretShape::Beam => {
                Bounds::new(point(x - px(1.), y + px(2.)), size(px(2.), line_h - px(4.)))
            }
            CaretShape::Block => Bounds::new(point(x, y + px(1.)), size(char_w, line_h - px(2.))),
            CaretShape::Underline => {
                Bounds::new(point(x, y + line_h - px(3.)), size(char_w, px(2.)))
            }
        };
        let primary_head = doc.text.selections().primary().head;
        let mut caret_moving = false;
        for sel in &sel_list {
            if let Some(c) = frame.row_of(sel.head) {
                let x = frame.x_in(c, sel.head);
                let mut at = point(x, c.y);
                if sel.head == primary_head && s.cursor_glide && focused && !crate::still() {
                    let (p, m) = view.caret_glide.borrow_mut().step(at, char_w, line_h);
                    at = p;
                    caret_moving = m;
                }
                cursors.push(caret_at(at.x, at.y));
            }
        }
        if caret_moving {
            window.request_animation_frame();
        }

        // Find matches.
        let mut matches = Vec::new();
        if let Some(f) = &view.find {
            let f = f.read(cx);
            let current = f.current_range();
            let ms = f.matches();
            let first = ms.partition_point(|m| m.range.end < vis_range.start);
            for m in &ms[first..] {
                if m.range.start > vis_range.end {
                    break;
                }
                for row in &frame.rows {
                    if m.range.end <= row.start || m.range.start >= row.end.max(row.start + 1) {
                        continue;
                    }
                    let x0 = frame.x_in(row, m.range.start.max(row.start));
                    let x1 = frame.x_in(row, m.range.end.min(row.end));
                    if x1 > x0 {
                        matches.push((
                            Bounds::new(point(x0, row.y + px(1.)), size(x1 - x0, line_h - px(2.))),
                            Some(m.range.clone()) == current,
                        ));
                    }
                }
            }
        }

        // Bracket under or before the primary cursor, and its partner.
        let mut brackets = Vec::new();
        if let Some((a, b)) = matching_bracket(buf, doc.text.selections().primary().head) {
            for at in [a, b] {
                if let Some(row) = frame.row_of(at) {
                    let x0 = frame.x_in(row, at);
                    let x1 = frame.x_in(row, at + 1);
                    brackets.push(Bounds::new(
                        point(x0, row.y + px(1.)),
                        size(x1 - x0, line_h - px(2.)),
                    ));
                }
            }
        }

        // Minimap ink.
        let mut minimap_ink = Vec::new();
        let mut minimap_view = None;
        if minimap_on {
            let mb = Bounds::new(
                point(
                    bounds.right() - px(SCROLLBAR_W) - px(MINIMAP_W),
                    bounds.top(),
                ),
                size(px(MINIMAP_W), bounds.size.height),
            );
            let col_w = 1.2f32;
            let max_cols = ((MINIMAP_W - 10.0) / col_w) as usize;
            if mm_first < mm_last {
                let (mut line, mut sub) = wrap.row_to_line(mm_first);
                for r in 0..(mm_last - mm_first) {
                    if line >= buf.line_count() {
                        break;
                    }
                    let len = buf.line_len(line);
                    let span = wrap.row_span(line, sub, len);
                    let ls = buf.line_start(line);
                    let start = ls + span.start;
                    let end = buf.clip(ls + span.end.min(span.start + max_cols * 2));
                    let text = buf.slice(start..end);
                    let y = mb.top() + px(r as f32 * MINIMAP_ROW);
                    // Group runs of non-blank characters by colour.
                    let mut col = 0usize;
                    let mut run: Option<(usize, usize, Hsla)> = None;
                    let first_span = spans.partition_point(|(sr, _)| sr.end <= start);
                    let mut si = first_span;
                    for (i, ch) in text.char_indices() {
                        let abs = start + i;
                        while si < spans.len() && spans[si].0.end <= abs {
                            si += 1;
                        }
                        let color = if si < spans.len() && spans[si].0.start <= abs {
                            spans[si].1.color
                        } else {
                            fg
                        };
                        let w = moon_text::movement::char_width(ch, col, tab);
                        let blank = ch.is_whitespace();
                        match (&mut run, blank) {
                            (Some((_, e, c)), false) if *c == color && *e == col => *e = col + w,
                            (r, false) => {
                                if let Some((a, e, c)) = r.take() {
                                    minimap_ink.push((a, e, c, y));
                                }
                                *r = Some((col, col + w, color));
                            }
                            (r, true) => {
                                if let Some((a, e, c)) = r.take() {
                                    minimap_ink.push((a, e, c, y));
                                }
                            }
                        }
                        col += w;
                        if col >= max_cols {
                            break;
                        }
                    }
                    if let Some((a, e, c)) = run.take() {
                        minimap_ink.push((a, e, c, y));
                    }
                    if sub + 1 < wrap.line_rows(line).len() {
                        sub += 1;
                    } else {
                        line += 1;
                        sub = 0;
                    }
                }
            }
            let minimap_ink_rects: Vec<(Bounds<Pixels>, Hsla)> = minimap_ink
                .drain(..)
                .map(|(a, e, c, y)| {
                    let x = mb.left() + px(6.0 + a.min(max_cols) as f32 * col_w);
                    let w = px(((e.min(max_cols) - a.min(max_cols)) as f32 * col_w).max(0.6));
                    (
                        Bounds::new(point(x, y), size(w, px(MINIMAP_ROW - 0.6))),
                        c.opacity(0.55),
                    )
                })
                .collect();
            let view_top = mb.top() + px((scroll_y / lh - mm_first as f32) * MINIMAP_ROW);
            let view_h = px(height / lh * MINIMAP_ROW);
            minimap_view = Some(Bounds::new(
                point(mb.left(), view_top),
                size(mb.size.width, view_h),
            ));
            frame.minimap = Some(MinimapFrame {
                bounds: mb,
                first_row: mm_first,
                row_h: MINIMAP_ROW,
            });
            return Prepaint {
                frame,
                selections,
                current_lines,
                cursors,
                matches,
                brackets,
                numbers,
                minimap_ink: minimap_ink_rects,
                minimap_view,
                focused,
                caret_on: view.caret_on,
                caret_shape: shape,
                moving,
                started,
            };
        }
        let _: &mut Vec<(usize, usize, Hsla, Pixels)> = &mut minimap_ink;
        Prepaint {
            frame,
            selections,
            current_lines,
            cursors,
            matches,
            brackets,
            numbers,
            minimap_ink: Vec::new(),
            minimap_view,
            focused,
            caret_on: view.caret_on,
            caret_shape: shape,
            moving,
            started,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        pre: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let p = cx.global::<AppState>().palette.clone();
        let focus = self.view.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        // Drags carry on outside the editor, where its own handlers go quiet.
        self.view
            .update(cx, |v, _| v.painted = std::time::Instant::now());
        let view = self.view.downgrade();
        window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Capture {
                let _ = view.update(cx, |v, cx| v.drag_move(ev, cx));
            }
        });
        let frame = &pre.frame;
        let line_h = frame.line_h;
        let text_mask = Bounds::new(
            point(bounds.left() + frame.gutter_w, bounds.top()),
            size(bounds.size.width - frame.gutter_w, bounds.size.height),
        );
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for b in &pre.current_lines {
                window.paint_quad(fill(*b, p.fg.opacity(if p.light { 0.045 } else { 0.035 })));
            }
            window.with_content_mask(Some(gpui::ContentMask { bounds: text_mask }), |window| {
                for (b, current) in &pre.matches {
                    if *current {
                        window.paint_quad(fill(*b, p.accent.opacity(0.32)).corner_radii(px(3.)));
                    } else {
                        window.paint_quad(fill(*b, p.warn.opacity(0.22)).corner_radii(px(3.)));
                    }
                }
                let sel = hsla(p.selection).opacity(if pre.focused { 0.85 } else { 0.5 });
                for (b, _) in &pre.selections {
                    window.paint_quad(fill(*b, sel).corner_radii(px(3.)));
                }
                for b in &pre.brackets {
                    window.paint_quad(
                        gpui::outline(*b, p.fg_dim.opacity(0.7), gpui::BorderStyle::Solid)
                            .corner_radii(px(2.)),
                    );
                }
                for row in &frame.rows {
                    let _ = row.shaped.paint(
                        point(frame.text_x - frame.scroll_x, row.y),
                        line_h,
                        window,
                        cx,
                    );
                }
                if pre.focused && pre.caret_on {
                    // A block lets the letter under it show through.
                    let color = if pre.caret_shape == CaretShape::Block {
                        p.accent.opacity(0.45)
                    } else {
                        p.accent
                    };
                    for c in &pre.cursors {
                        window.paint_quad(fill(*c, color).corner_radii(px(1.)));
                    }
                }
            });
            for (at, n) in &pre.numbers {
                let _ = n.paint(*at, line_h * 0.86, window, cx);
            }
            if let Some(v) = pre.minimap_view {
                window.paint_quad(fill(v, p.fg.opacity(0.05)));
            }
            for (b, c) in &pre.minimap_ink {
                window.paint_quad(fill(*b, *c));
            }
            if let Some((_, thumb)) = frame.scrollbar {
                window.paint_quad(fill(thumb, p.fg.opacity(0.16)).corner_radii(px(3.)));
            }
        });
        // MOON_TRACE=1: how long the code view took to lay out and draw.
        if trace() {
            eprintln!(
                "moon-frame {:.3}",
                pre.started.elapsed().as_secs_f64() * 1000.0
            );
        }
        if pre.moving {
            window.request_animation_frame();
        }
        let frame = std::mem::replace(
            &mut pre.frame,
            Frame {
                bounds,
                text_x: px(0.),
                gutter_w: px(0.),
                line_h,
                scroll_x: px(0.),
                rows: Vec::new(),
                max_scroll: 0.0,
                scrollbar: None,
                minimap: None,
            },
        );
        self.view.update(cx, |v, _| v.frame = Some(frame));
    }
}

pub fn trace() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("MOON_TRACE").is_some())
}

/// The bracket at or just before `at` and its partner, within reach.
fn matching_bracket(buf: &Buffer, at: usize) -> Option<(usize, usize)> {
    const REACH: usize = 20_000;
    let pairs = [('(', ')'), ('[', ']'), ('{', '}')];
    let candidates = [
        buf.char_at(at).map(|c| (at, c)),
        buf.char_before(at).map(|c| (at - c.len_utf8(), c)),
    ];
    for (pos, c) in candidates.into_iter().flatten() {
        for (open, close) in pairs {
            if c == open {
                let mut depth = 0;
                let rope = buf.rope();
                let ci = rope.byte_to_char(pos);
                for (n, ch) in rope.chars_at(ci).enumerate().take(REACH) {
                    if ch == open {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth == 0 {
                            return Some((pos, rope.char_to_byte(ci + n)));
                        }
                    }
                }
                return None;
            }
            if c == close {
                let mut depth = 0;
                let rope = buf.rope();
                let ci = rope.byte_to_char(pos) + 1;
                let mut it = rope.chars_at(ci);
                let mut idx = ci;
                for _ in 0..REACH {
                    let Some(ch) = it.prev() else { break };
                    idx -= 1;
                    if ch == close {
                        depth += 1;
                    } else if ch == open {
                        depth -= 1;
                        if depth == 0 {
                            return Some((rope.char_to_byte(idx), pos));
                        }
                    }
                }
                return None;
            }
        }
    }
    None
}
