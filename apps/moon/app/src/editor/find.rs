//! Find and replace: a small bar floating at the top right of the code
//! view. Matches update as you type (and as the document changes), the
//! count shows where you are, and Enter / Shift+Enter step through them.

use super::EditorView;
use crate::{actions::*, doc::Doc};
use gpui::{
    div, prelude::*, px, Context, Entity, FocusHandle, Focusable, SharedString, Task, WeakEntity,
    Window,
};
use moon_text::{search, Match, Query};
use std::{ops::Range, time::Duration};
use univrs_ui::{self as ui, icon, input::InputEvent, input::TextInput, Icon};

/// Documents larger than this are searched off the UI thread.
const BIG: usize = 512 * 1024;

pub struct FindBar {
    doc: Entity<Doc>,
    editor: WeakEntity<EditorView>,
    query: Entity<TextInput>,
    with: Entity<TextInput>,
    pub replace: bool,
    regex: bool,
    case: bool,
    word: bool,
    matches: Vec<Match>,
    current: Option<usize>,
    error: Option<String>,
    pending: Option<Task<()>>,
    /// The search under way ends by showing a match.
    jumping: bool,
    focus: FocusHandle,
    /// What the last Replace all did, until the search changes.
    note: Option<String>,
}

impl Focusable for FindBar {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FindBar {
    pub fn new(
        doc: Entity<Doc>,
        editor: WeakEntity<EditorView>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| TextInput::new(cx, "Find"));
        let with = cx.new(|cx| TextInput::new(cx, "Replace with"));
        cx.subscribe(&query, |this, _, ev: &InputEvent, cx| {
            if let InputEvent::Changed = ev {
                this.note = None;
                this.research(true, cx);
            }
        })
        .detach();
        Self {
            doc,
            editor,
            query,
            with,
            replace: false,
            regex: false,
            case: false,
            word: false,
            matches: Vec::new(),
            current: None,
            error: None,
            pending: None,
            jumping: false,
            focus: cx.focus_handle(),
            note: None,
        }
    }

    pub fn open(
        &mut self,
        seed: Option<String>,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace = self.replace || replace;
        if let Some(s) = seed {
            self.query.update(cx, |q, cx| q.set_text(s, cx));
        }
        self.query.update(cx, |q, cx| q.select_all_text(cx));
        let f = if replace && self.has_query(cx) {
            self.with.focus_handle(cx)
        } else {
            self.query.focus_handle(cx)
        };
        window.focus(&f);
        self.research(false, cx);
        cx.notify();
    }

    fn has_query(&self, cx: &gpui::App) -> bool {
        !self.query.read(cx).text().is_empty()
    }

    fn query_of(&self, cx: &gpui::App) -> Query {
        Query {
            pattern: self.query.read(cx).text().to_string(),
            regex: self.regex,
            case_sensitive: self.case,
            whole_word: self.word,
        }
    }

    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    pub fn current_range(&self) -> Option<Range<usize>> {
        self.current
            .and_then(|i| self.matches.get(i))
            .map(|m| m.range.clone())
    }

    pub fn doc_changed(&mut self, cx: &mut Context<Self>) {
        self.research(false, cx);
    }

    /// Search again: at once for small documents; for big ones after a
    /// pause (so typing isn't searched letter by letter) and off the UI
    /// thread. A newer search replaces one still waiting or running.
    fn research(&mut self, jump: bool, cx: &mut Context<Self>) {
        let q = self.query_of(cx);
        let big = self.doc.read(cx).text.len() > BIG;
        if !big {
            self.pending = None;
            let r = q.find_all(&self.doc.read(cx).text.text());
            self.landed(r, jump, cx);
            return;
        }
        // The edit a Replace makes asks for a search of its own: it mustn't
        // lose the jump to the next match.
        self.jumping |= jump;
        let jump = self.jumping;
        self.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            // The text as it is now, after the pause: a rope snapshot is
            // cheap to take and can cross to another thread.
            let Ok(rope) = this.update(cx, |this, cx| {
                this.doc.read(cx).text.buffer().rope().clone()
            }) else {
                return;
            };
            let r = cx
                .background_executor()
                .spawn(async move { q.find_all(&rope.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| this.landed(r, jump, cx));
        }));
    }

    fn landed(&mut self, r: Result<Vec<Match>, String>, jump: bool, cx: &mut Context<Self>) {
        self.jumping = false;
        match r {
            Ok(m) => {
                self.matches = m;
                self.error = None;
            }
            Err(e) => {
                self.matches.clear();
                self.error = (e != "empty").then_some(e);
            }
        }
        let head = self.doc.read(cx).text.selections().primary().start();
        self.current = search::next_from(&self.matches, head);
        cx.notify();
        // The editor may be the one telling us the text changed (it is
        // mid-update then): reach back into it once that's done, never
        // from inside it.
        let editor = self.editor.clone();
        let show = jump.then(|| self.current_range()).flatten();
        cx.defer(move |cx| {
            if let Some(ed) = editor.upgrade() {
                ed.update(cx, |e, cx| match show {
                    Some(r) => e.show_match(r, cx),
                    None => cx.notify(),
                });
            }
        });
    }

    pub fn step(&mut self, forward: bool, _: &mut Window, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let sel = self.doc.read(cx).text.selections().primary();
        let i = if forward {
            // A match starting at the cursor is next, unless it's an empty
            // one already found.
            let here = sel.start()..sel.end();
            let from = if sel.is_empty() && self.current_range() == Some(here) {
                sel.end() + 1
            } else {
                sel.end()
            };
            search::next_from(&self.matches, from)
        } else {
            search::prev_from(&self.matches, sel.start())
        };
        self.current = i;
        if let (Some(r), Some(ed)) = (self.current_range(), self.editor.upgrade()) {
            ed.update(cx, |e, cx| e.show_match(r, cx));
        }
        cx.notify();
    }

    fn replace_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let q = self.query_of(cx);
        let with = self.with.read(cx).text().to_string();
        let Some(ed) = self.editor.upgrade() else {
            return;
        };
        let done = ed.update(cx, |e, cx| {
            let mut done = false;
            e.edit(cx, |d| {
                done = d.replace_selected(&q, &with).unwrap_or(false)
            });
            done
        });
        if !done {
            self.step(true, window, cx);
        } else {
            // From the end of what was put in, once the new text is searched.
            self.research(true, cx);
        }
    }

    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let q = self.query_of(cx);
        let with = self.with.read(cx).text().to_string();
        let mut replaced = 0;
        if let Some(ed) = self.editor.upgrade() {
            ed.update(cx, |e, cx| {
                e.edit(cx, |d| {
                    replaced = d.replace_all(&q, &with).unwrap_or(0);
                })
            });
        }
        self.research(false, cx);
        self.note = Some(match replaced {
            0 => "Nothing to replace".to_string(),
            1 => "Replaced 1".to_string(),
            n => format!("Replaced {n}"),
        });
    }

    fn toggle(&mut self, which: u8, cx: &mut Context<Self>) {
        match which {
            0 => self.case = !self.case,
            1 => self.word = !self.word,
            _ => self.regex = !self.regex,
        }
        self.research(true, cx);
    }

    /// Tab: between Find and Replace with.
    fn next_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let find = self.query.focus_handle(cx);
        let to = if self.replace && find.is_focused(window) {
            self.with.focus_handle(cx)
        } else {
            find
        };
        window.focus(&to);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ed) = self.editor.upgrade() {
            ed.update(cx, |e, cx| e.close_find(window, cx));
        }
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ui::palette(cx);
        let count = match &self.note {
            Some(n) => div()
                .flex_none()
                .text_size(px(11.))
                .font_family(ui::mono_font(cx))
                .text_color(ui::palette(cx).ok)
                .truncate()
                .child(n.clone()),
            None => count_label(
                !self.has_query(cx),
                self.matches.len(),
                self.current,
                self.error.as_deref(),
                cx,
            ),
        };
        let toggle =
            |id: &'static str, label: &'static str, on: bool, which: u8, tip: &'static str| {
                chip(id, label, on, tip, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(which, cx)))
            };
        let replace = self.replace;
        ui::animate_in(
            bar_frame(cx)
                .id("find-bar")
                .key_context("FindBar")
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, _: &FindNext, w, cx| this.step(true, w, cx)))
                .on_action(cx.listener(|this, _: &FindPrevious, w, cx| this.step(false, w, cx)))
                .on_action(cx.listener(|this, _: &ReplaceNext, w, cx| this.replace_next(w, cx)))
                .on_action(cx.listener(|this, _: &ReplaceAll, _, cx| this.replace_all(cx)))
                .on_action(cx.listener(|this, _: &FocusNextField, w, cx| this.next_field(w, cx)))
                .on_action(
                    cx.listener(|this, _: &FocusPreviousField, w, cx| this.next_field(w, cx)),
                )
                .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.close(w, cx)))
                .on_action(cx.listener(|this, _: &CollapseCursors, w, cx| this.close(w, cx)))
                .child(
                    div()
                        .key_context("Overlay")
                        .h(px(34.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("find-replace-toggle")
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.replace = !this.replace;
                                    if this.replace {
                                        w.focus(&this.with.focus_handle(cx));
                                    }
                                    cx.notify();
                                }))
                                .child(icon(
                                    if replace {
                                        Icon::ChevronDown
                                    } else {
                                        Icon::ChevronRight
                                    },
                                    12.,
                                    p.fg_dim,
                                )),
                        )
                        .child(field(&self.query, "FindField", cx))
                        .child(toggle("find-case", "Aa", self.case, 0, "Match case"))
                        .child(toggle("find-word", "W", self.word, 1, "Whole word"))
                        .child(toggle(
                            "find-regex",
                            ".*",
                            self.regex,
                            2,
                            "Regular expression",
                        ))
                        .child(count)
                        .child(
                            ui::icon_button("find-prev", Icon::ArrowUp, false, cx)
                                .tooltip(ui::tip("Previous match", Some("Shift+↵".into())))
                                .on_click(cx.listener(|this, _, w, cx| this.step(false, w, cx))),
                        )
                        .child(
                            ui::icon_button("find-next", Icon::ArrowDown, false, cx)
                                .tooltip(ui::tip("Next match", Some("↵".into())))
                                .on_click(cx.listener(|this, _, w, cx| this.step(true, w, cx))),
                        )
                        .child(
                            ui::icon_button("find-close", Icon::Close, false, cx)
                                .tooltip(ui::tip("Close", Some("Esc".into())))
                                .on_click(cx.listener(|this, _, w, cx| this.close(w, cx))),
                        ),
                )
                .when(replace, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(34.))
                            .gap(px(6.))
                            .pl(px(22.))
                            .border_t_1()
                            .border_color(ui::palette(cx).line)
                            .child(field(&self.with, "ReplaceField", cx))
                            .child(
                                ui::button("replace-one", "Replace", ui::ButtonKind::Normal, cx)
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.replace_next(w, cx)),
                                    ),
                            )
                            .child(
                                ui::button("replace-all", "All", ui::ButtonKind::Normal, cx)
                                    .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                            ),
                    )
                }),
            "find-in",
            140,
            |d, t| d.opacity(t).mt(px(-6. * (1. - t))),
        )
    }
}

// ---- pieces every find bar shares (code, rendered, HTML) ---------------

/// The floating card a find bar sits in, at the top right of its view.
pub fn bar_frame(cx: &gpui::App) -> gpui::Div {
    let p = ui::palette(cx);
    // Orbit's find bar: 34px rows on the panel colour, a hairline edge.
    div()
        .absolute()
        .top(px(10.))
        .right(px(14.))
        .w(px(400.))
        .max_w(gpui::relative(0.92))
        // The fields handle their click first. Keep it from bubbling to
        // the editor, which would otherwise move the caret and take focus.
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .px(px(10.))
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(p.panel)
        .border_1()
        .border_color(p.line_strong)
        .shadow(vec![gpui::BoxShadow {
            color: p.shadow,
            offset: gpui::point(px(0.), px(6.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
        }])
}

/// An option chip: `Aa`, `W`, `.*`.
pub fn chip(
    id: &'static str,
    label: &'static str,
    on: bool,
    tip: &'static str,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let p = ui::palette(cx);
    div()
        .id(id)
        .flex_none()
        .h(px(20.))
        .px(px(5.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .text_size(px(11.))
        .font_family(ui::mono_font(cx))
        .cursor_pointer()
        .text_color(if on { p.accent } else { p.fg_dim })
        .when(on, |d| d.bg(p.accent_soft))
        .hover(|s| s.bg(p.hover))
        .tooltip(ui::tip(tip, None))
        .child(label)
}

/// A text field in a find bar.
pub fn field(input: &Entity<TextInput>, ctx: &'static str, cx: &gpui::App) -> gpui::Div {
    // Bare, as Orbit's: the bar is the box.
    let p = ui::palette(cx);
    div()
        .key_context(ctx)
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_size(px(12.5))
        .text_color(p.fg)
        .child(input.clone())
}

/// "3/12", "no results", or why the pattern doesn't compile.
pub fn count_label(
    query_empty: bool,
    total: usize,
    current: Option<usize>,
    error: Option<&str>,
    cx: &gpui::App,
) -> gpui::Div {
    let p = ui::palette(cx);
    // As Orbit counts: "3/12", "no results" in red.
    let missing = error.is_none() && total == 0 && !query_empty;
    let text: SharedString = if let Some(e) = error {
        e.to_string().into()
    } else if total == 0 {
        if query_empty {
            "".into()
        } else {
            "no results".into()
        }
    } else {
        let more = if total >= search::MAX_MATCHES {
            "+"
        } else {
            ""
        };
        match current {
            Some(i) => format!("{}/{total}{more}", i + 1).into(),
            None => format!("{total}{more}").into(),
        }
    };
    div()
        .flex_none()
        .max_w(gpui::relative(0.3))
        .text_size(px(11.))
        .font_family(ui::mono_font(cx))
        .text_color(if error.is_some() || missing {
            p.err
        } else {
            p.fg_dim
        })
        .truncate()
        .child(text)
}
