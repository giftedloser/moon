//! Settings: Orbit's settings card (a rail of sections on the left, rows
//! with hairlines on the right), every change applied the moment you make
//! it and saved to `settings.toml`.

use super::Workspace;
use crate::{
    actions::{self, *},
    settings::{config_dir, settings_file, CaretShape, Settings, View},
    state::AppState,
};
use gpui::{div, prelude::*, px, AnyElement, App, Context, KeyDownEvent, SharedString, Window};
use univrs_core::Rgb;
use univrs_ui::{
    self as ui,
    backdrop::Scene,
    form, hsla, icon,
    input::{InputEvent, TextInput},
    ButtonKind, Icon,
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Themes,
    Text,
    Editor,
    Reading,
    Layout,
    Documents,
    Keys,
    About,
}

const SECTIONS: &[(Section, &str, &str, Icon)] = &[
    (Section::Themes, "nav-themes", "Themes", Icon::Palette),
    (Section::Text, "nav-text", "Text", Icon::Keyboard),
    (Section::Editor, "nav-editor", "Editor", Icon::Code),
    (Section::Reading, "nav-reading", "Reading", Icon::Eye),
    (Section::Layout, "nav-layout", "Layout", Icon::Sidebar),
    (Section::Documents, "nav-docs", "Documents", Icon::FileText),
    (Section::Keys, "nav-keys", "Keys", Icon::Command),
    (Section::About, "nav-about", "About", Icon::Moon),
];

/// The shared accent swatches.
const ACCENTS: &[(u32, &str)] = &[
    (0xe7975f, "Copper"),
    (0xff7a45, "Ember"),
    (0xf2c94c, "Gold"),
    (0xb5d36a, "Lime"),
    (0x5eead4, "Mint"),
    (0x7cc4ff, "Sky"),
    (0xa78bfa, "Violet"),
    (0xf472b6, "Rose"),
    (0xf2f2f2, "Chalk"),
];

/// What the settings card keeps between frames.
#[derive(Default)]
pub struct SettingsState {
    pub open: bool,
    pub section: Section,
    /// The shortcut waiting for its new keys.
    recording: Option<&'static str>,
    key_filter: Option<gpui::Entity<TextInput>>,
    /// The code font, typed or picked from the chips under it.
    font_input: Option<gpui::Entity<TextInput>>,
    /// Monospace faces on this machine, found when settings open.
    fonts: Vec<String>,
    /// The last theme import's result.
    note: Option<String>,
}

fn set(cx: &mut App, f: impl FnOnce(&mut Settings)) {
    AppState::update_settings(cx, f);
}

fn toggle(
    id: &'static str,
    label: &str,
    hint: Option<&str>,
    on: bool,
    f: impl Fn(&mut Settings) + 'static,
    cx: &App,
) -> AnyElement {
    let sw = ui::switch(id, on, cx).on_click(move |_, _, cx| set(cx, |s| f(s)));
    form::row(label, hint, sw, cx).into_any_element()
}

fn stepper(
    id: &'static str,
    value: String,
    dec: impl Fn(&mut Settings) + 'static,
    inc: impl Fn(&mut Settings) + 'static,
    cx: &App,
) -> gpui::Div {
    stepper_with(id, value, ("−", "+"), dec, inc, cx)
}

fn stepper_with(
    id: &'static str,
    value: String,
    glyphs: (&'static str, &'static str),
    dec: impl Fn(&mut Settings) + 'static,
    inc: impl Fn(&mut Settings) + 'static,
    cx: &App,
) -> gpui::Div {
    form::stepper(
        id,
        value,
        glyphs,
        move |_, cx| set(cx, |s| dec(s)),
        move |_, cx| set(cx, |s| inc(s)),
        cx,
    )
}

fn row(label: &str, hint: Option<&str>, control: impl IntoElement, cx: &App) -> AnyElement {
    form::row(label, hint, control, cx).into_any_element()
}

fn title(t: &str, cx: &App) -> AnyElement {
    form::section_title(t.to_string(), cx).into_any_element()
}

fn note(text: &str, cx: &App) -> AnyElement {
    let p = ui::palette(cx);
    div()
        .pb(px(6.))
        .text_size(px(11.5))
        .line_height(px(17.))
        .text_color(p.fg_dim)
        .child(text.to_string())
        .into_any_element()
}

impl Workspace {
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = &mut self.settings;
        st.open = true;
        st.section = Section::Themes;
        st.recording = None;
        st.note = None;
        if st.fonts.is_empty() {
            let mut fonts: Vec<String> = window
                .text_system()
                .all_font_names()
                .into_iter()
                .filter(|n| !n.starts_with('.'))
                .filter(|n| {
                    let l = n.to_lowercase();
                    [
                        "mono", "code", "menlo", "consolas", "courier", "iosevka", "hack",
                        "sf mono",
                    ]
                    .iter()
                    .any(|k| l.contains(k))
                        && !l.contains("emoji")
                })
                .collect();
            fonts.sort();
            fonts.dedup();
            st.fonts = fonts;
        }
        if st.key_filter.is_none() {
            let input = cx.new(|cx| TextInput::new(cx, "Filter shortcuts").boxed());
            cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            st.key_filter = Some(input);
        }
        let font = cx.global::<AppState>().settings.mono_font.clone();
        match &st.font_input {
            Some(input) => {
                if input.read(cx).text() != font {
                    input.update(cx, |i, cx| i.set_text(font, cx));
                }
            }
            None => {
                let input = cx.new(|cx| TextInput::new(cx, "Geist Mono").with_text(font).boxed());
                cx.subscribe(&input, |_, input, ev: &InputEvent, cx| {
                    if !matches!(ev, InputEvent::Changed) {
                        return;
                    }
                    let name = input.read(cx).text().trim().to_string();
                    if !name.is_empty() && cx.global::<AppState>().settings.mono_font != name {
                        AppState::update_settings(cx, |s| s.mono_font = name);
                    }
                })
                .detach();
                st.font_input = Some(input);
            }
        }
        window.focus(&self.settings_focus);
        cx.notify();
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.open = false;
        self.settings.recording = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Jump to a section by name (demos and screenshots).
    pub fn show_settings_section(&mut self, name: &str, cx: &mut Context<Self>) {
        self.settings.section = match name {
            "text" => Section::Text,
            "editor" => Section::Editor,
            "reading" => Section::Reading,
            "layout" => Section::Layout,
            "documents" => Section::Documents,
            "keys" => Section::Keys,
            "about" => Section::About,
            _ => Section::Themes,
        };
        cx.notify();
    }

    fn settings_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.settings.recording else {
            return;
        };
        let ks = &ev.keystroke;
        if ks.key == "escape" && !ks.modifiers.modified() {
            self.settings.recording = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A lone modifier is the start of a chord, not the chord.
        if matches!(
            ks.key.as_str(),
            "shift" | "control" | "alt" | "platform" | "function" | ""
        ) {
            return;
        }
        let mut parts: Vec<String> = Vec::new();
        if ks.modifiers.control {
            parts.push("ctrl".into());
        }
        if ks.modifiers.alt {
            parts.push("alt".into());
        }
        if ks.modifiers.shift {
            parts.push("shift".into());
        }
        if ks.modifiers.platform {
            parts.push(
                if cfg!(target_os = "macos") {
                    "cmd"
                } else {
                    "win"
                }
                .into(),
            );
        }
        parts.push(ks.key.clone());
        let binding = parts.join("-");
        set(cx, |s| {
            s.keybindings.insert(name.to_string(), binding);
        });
        let kb = cx.global::<AppState>().settings.keybindings.clone();
        actions::bind_keys(cx, &kb);
        self.settings.recording = None;
        cx.stop_propagation();
        cx.notify();
    }
}

/// Copy picked theme files (Orbit TOML, Ghostty, Alacritty, iTerm2) into
/// Moon's themes folder, where Moon picks them up at once.
fn import_themes(cx: &mut Context<Workspace>) {
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("Import".into()),
    });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(paths))) = rx.await else {
            return;
        };
        let dir = crate::settings::themes_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut ok = 0;
        let mut bad = Vec::new();
        for path in paths {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            match univrs_core::theme_import::parse_any(&name, &text) {
                Ok(_) => {
                    if let Some(f) = path.file_name() {
                        if std::fs::copy(&path, dir.join(f)).is_ok() {
                            ok += 1;
                        }
                    }
                }
                Err(e) => bad.push(format!("{name}: {e}")),
            }
        }
        let _ = this.update(cx, |ws, cx| {
            ws.settings.note = Some(match (ok, bad.is_empty()) {
                (0, false) => bad.join(" · "),
                (n, true) => format!("Imported {n} theme{}", if n == 1 { "" } else { "s" }),
                (n, false) => format!("Imported {n}; skipped {}", bad.join(" · ")),
            });
            cx.notify();
        });
    })
    .detach();
}

/// A theme as a card: a few lines of Markdown in its colours.
fn theme_card(t: &univrs_core::theme::Theme, active: bool, cx: &App) -> AnyElement {
    let c = |r: Rgb| hsla(r);
    let n = &t.terminal.normal;
    let sample = div()
        .h(px(52.))
        .px(px(8.))
        .py(px(7.))
        .flex()
        .flex_col()
        .gap(px(3.))
        .bg(c(t.terminal.background))
        .font_family(ui::mono_font(cx))
        .text_size(px(10.))
        .child(
            div()
                .flex()
                .gap(px(5.))
                .child(div().text_color(c(t.ui.accent)).child("#"))
                .child(div().text_color(c(t.terminal.foreground)).child("Notes"))
                .child(div().text_color(c(n[4])).child("[link]")),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(div().text_color(c(n[2])).child("- [x]"))
                .child(div().text_color(c(t.terminal.foreground)).child("draft"))
                .child(div().text_color(c(n[5])).child("`code`")),
        )
        .child(
            div().flex().gap(px(2.)).children(
                n.iter()
                    .map(|col| div().w(px(12.)).h(px(4.)).rounded(px(1.)).bg(c(*col))),
            ),
        );
    let name = t.name.clone();
    form::theme_card(
        name.clone(),
        active,
        sample,
        form::CardColors {
            accent: c(t.ui.accent),
            panel: c(t.ui.panel),
            fg: c(t.ui.fg),
        },
        cx,
    )
    .on_click(move |_, _, cx| {
        let n = name.clone();
        set(cx, |s| {
            s.theme = n;
        })
    })
    .into_any_element()
}

fn themes(ws: &mut Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let state = cx.global::<AppState>();
    let s = state.settings.clone();
    let all = state.themes.themes.clone();
    let current = state.theme.name.clone();

    let originals = univrs_core::theme::univrs_themes(&all, univrs_core::theme::ThemeApp::Moon);
    let community: Vec<String> = univrs_core::theme_import::popular()
        .into_iter()
        .map(|t| t.name)
        .collect();
    let cards = |pick: &dyn Fn(&str) -> bool, cx: &App| -> Vec<AnyElement> {
        all.iter()
            .filter(|t| pick(&t.name))
            .map(|t| theme_card(t, t.name.eq_ignore_ascii_case(&current), cx))
            .collect()
    };
    let builtin_cards = originals
        .iter()
        .map(|t| theme_card(t, t.name.eq_ignore_ascii_case(&current), cx))
        .collect();
    let community_cards = cards(&|n| community.iter().any(|o| o == n), cx);
    let mine = cards(
        &|n| !originals.iter().any(|o| o.name == n) && !community.iter().any(|o| o == n),
        cx,
    );

    // Backdrop: on or off, which scene, how strongly it shows.
    let on = s.backdrop != "off";
    let mut backdrop = div().flex().flex_col().child(toggle(
        "backdrop",
        "Backdrop",
        Some("A dithered scene behind every document, painted in the theme's colours."),
        on,
        |s| {
            s.backdrop = if s.backdrop == "off" {
                "theme".into()
            } else {
                "off".into()
            }
        },
        cx,
    ));
    if on {
        fn step(current: &str, by: isize) -> String {
            let all: Vec<&str> = std::iter::once("theme")
                .chain(std::iter::once(Scene::Moon.name()))
                .chain(Scene::ALL.iter().map(|sc| sc.name()))
                .collect();
            let at = all.iter().position(|n| *n == current).unwrap_or(0) as isize;
            all[(at + by).rem_euclid(all.len() as isize) as usize].to_string()
        }
        let (label, hint) = match Scene::from_name(&s.backdrop) {
            Some(sc) => (sc.label(), None),
            None => ("Theme", Some(Scene::for_theme(&current).label())),
        };
        backdrop = backdrop
            .child(row(
                "Scene",
                hint,
                stepper_with(
                    "backdrop-scene",
                    label.into(),
                    ("‹", "›"),
                    |s| s.backdrop = step(&s.backdrop, -1),
                    |s| s.backdrop = step(&s.backdrop, 1),
                    cx,
                ),
                cx,
            ))
            .child(row(
                "Strength",
                None,
                stepper(
                    "backdrop-strength",
                    format!("{:.0}%", s.backdrop_strength * 100.0),
                    |s| s.backdrop_strength = ((s.backdrop_strength - 0.05) * 20.0).round() / 20.0,
                    |s| s.backdrop_strength = ((s.backdrop_strength + 0.05) * 20.0).round() / 20.0,
                    cx,
                ),
                cx,
            ));
    }

    let mut accents = div().flex().flex_wrap().items_center().gap(px(6.)).child(
        div()
            .id("accent-default")
            .px(px(8.))
            .h(px(22.))
            .flex()
            .items_center()
            .rounded(px(11.))
            .border_1()
            .border_color(if s.accent.is_none() { p.accent } else { p.line })
            .text_size(px(11.))
            .text_color(p.fg_muted)
            .cursor_pointer()
            .child("Theme")
            .on_click(|_, _, cx| keep_look(cx, None)),
    );
    for (hex, label) in ACCENTS {
        let rgb = Rgb::hex(*hex);
        let active = s.accent == Some(rgb);
        accents = accents.child(
            div()
                .id(SharedString::from(format!("accent-{label}")))
                .size(px(22.))
                .rounded(px(11.))
                .border_2()
                .border_color(if active {
                    p.fg
                } else {
                    gpui::transparent_black()
                })
                .p(px(2.))
                .cursor_pointer()
                .child(div().size_full().rounded(px(9.)).bg(hsla(rgb)))
                .on_click(move |_, _, cx| keep_look(cx, Some(rgb))),
        );
    }

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .child(title("Theme", cx))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .pb(px(4.))
                        .child(
                            ui::button("import-theme", "Import…", ButtonKind::Normal, cx)
                                .on_click(cx.listener(|_, _, _, cx| import_themes(cx))),
                        )
                        .child(
                            ui::button("themes-folder", "Folder", ButtonKind::Ghost, cx).on_click(
                                |_, _, cx| {
                                    let dir = crate::settings::themes_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    cx.open_with_system(&dir);
                                },
                            ),
                        ),
                ),
        )
        .when_some(ws.settings.note.clone(), |d, n| {
            d.child(div().text_size(px(11.)).text_color(p.fg_faint).child(n))
        })
        .child(backdrop.pb(px(6.)))
        .child(form::shelf("univrs", builtin_cards, cx))
        .child(form::shelf("Community", community_cards, cx))
        .when(!mine.is_empty(), |d| {
            d.child(form::shelf("Yours", mine, cx))
        })
        .child(
            div()
                .pt(px(16.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(12.5)).text_color(p.fg).child("Accent"))
                        .child(div().text_size(px(11.)).text_color(p.fg_dim).child(
                            "Overrides the theme's accent: focus, selection, cursor, links.",
                        )),
                )
                .child(accents),
        )
        .into_any_element()
}

/// Pick an accent, keeping the theme on screen.
fn keep_look(cx: &mut App, accent: Option<Rgb>) {
    let name = cx.global::<AppState>().theme.name.clone();
    set(cx, |s| {
        s.theme = name;
        s.accent = accent;
    })
}

fn text(ws: &mut Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let s = cx.global::<AppState>().settings.clone();
    let mut fonts = vec!["Geist Mono".to_string()];
    fonts.extend(
        ws.settings
            .fonts
            .iter()
            .filter(|f| *f != "Geist Mono")
            .take(11)
            .cloned(),
    );
    let chips = div()
        .flex()
        .flex_wrap()
        .gap(px(5.))
        .pt(px(6.))
        .children(fonts.into_iter().map(|f| {
            let active = s.mono_font == f;
            let name = f.clone();
            let input = ws.settings.font_input.clone();
            div()
                .id(SharedString::from(format!("font-{f}")))
                .px(px(8.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(if active { p.accent } else { p.line })
                .font_family(SharedString::from(f.clone()))
                .text_size(px(11.5))
                .text_color(if active { p.fg } else { p.fg_muted })
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(f)
                .on_click(move |_, _, cx| {
                    let n = name.clone();
                    match &input {
                        Some(i) => i.update(cx, |i, cx| i.set_text(n, cx)),
                        None => set(cx, |s| s.mono_font = n),
                    }
                })
        }));
    let field = match ws.settings.font_input.clone() {
        Some(input) => ui::field(
            "Code font",
            false,
            input,
            Some("The Code view, code blocks and inline code."),
            cx,
        )
        .into_any_element(),
        None => div().into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .child(title("Code text", cx))
        .child(
            div()
                .py(px(10.))
                .border_b_1()
                .border_color(p.line)
                .child(field)
                .child(chips),
        )
        .child(row(
            "Font size",
            None,
            stepper(
                "ed-size",
                format!("{:.0}", s.editor_font_size),
                |s| s.editor_font_size = (s.editor_font_size - 1.0).max(9.0),
                |s| s.editor_font_size = (s.editor_font_size + 1.0).min(32.0),
                cx,
            ),
            cx,
        ))
        .child(row(
            "Line height",
            None,
            stepper(
                "ed-line-height",
                format!("{:.2}", s.editor_line_height),
                |s| {
                    s.editor_line_height =
                        (((s.editor_line_height - 0.05) * 100.0).round() / 100.0).max(1.0)
                },
                |s| {
                    s.editor_line_height =
                        (((s.editor_line_height + 0.05) * 100.0).round() / 100.0).min(2.4)
                },
                cx,
            ),
            cx,
        ))
        .child(row(
            "Headings typeface",
            Some("Used for titles, the wordmark and empty states."),
            ui::segmented(
                "display-font",
                &[
                    ("Geist Serif".to_string(), "Serif"),
                    ("Geist Serif Square".to_string(), "Serif Square"),
                    ("Geist".to_string(), "Sans"),
                ],
                &s.display_font,
                |v, _, cx| set(cx, |s| s.display_font = v),
                cx,
            ),
            cx,
        ))
        .child(title("Cursor", cx))
        .child(row(
            "Shape",
            None,
            ui::segmented(
                "caret-shape",
                &[
                    (CaretShape::Beam, "Beam"),
                    (CaretShape::Block, "Block"),
                    (CaretShape::Underline, "Underline"),
                ],
                &s.caret,
                |v, _, cx| set(cx, |s| s.caret = v),
                cx,
            ),
            cx,
        ))
        .child(toggle(
            "cursor-blink",
            "Blink",
            None,
            s.cursor_blink,
            |s| s.cursor_blink = !s.cursor_blink,
            cx,
        ))
        .child(toggle(
            "cursor-glide",
            "Smooth cursor",
            Some("Short moves along a line glide instead of jumping."),
            s.cursor_glide,
            |s| s.cursor_glide = !s.cursor_glide,
            cx,
        ))
        .child(title("Interface text", cx))
        .child(row(
            "Interface font",
            Some("Menus, dialogs, tabs."),
            ui::segmented(
                "ui-font",
                &[
                    ("Geist".to_string(), "Geist"),
                    (".SystemUIFont".to_string(), "System"),
                ],
                &s.ui_font,
                |v, _, cx| set(cx, |s| s.ui_font = v),
                cx,
            ),
            cx,
        ))
        .child(row(
            "Interface size",
            None,
            stepper(
                "ui-size",
                format!("{:.1}", s.ui_font_size),
                |s| s.ui_font_size = (s.ui_font_size - 0.5).max(10.0),
                |s| s.ui_font_size = (s.ui_font_size + 0.5).min(18.0),
                cx,
            ),
            cx,
        ))
        .into_any_element()
}

fn editor(cx: &mut Context<Workspace>) -> AnyElement {
    let s = cx.global::<AppState>().settings.clone();
    div()
        .flex()
        .flex_col()
        .child(title("Editing", cx))
        .child(toggle(
            "wrap",
            "Wrap long lines",
            None,
            s.wrap,
            |s| s.wrap = !s.wrap,
            cx,
        ))
        .child(toggle(
            "soft-tabs",
            "Indent with spaces",
            None,
            s.soft_tabs,
            |s| s.soft_tabs = !s.soft_tabs,
            cx,
        ))
        .child(row(
            "Tab width",
            None,
            stepper(
                "tab-size",
                format!("{}", s.tab_size),
                |s| s.tab_size = s.tab_size.saturating_sub(1).max(1),
                |s| s.tab_size = (s.tab_size + 1).min(16),
                cx,
            ),
            cx,
        ))
        .child(toggle(
            "spell-check",
            "Check spelling",
            Some("Markdown and text, with Windows' own checker and your dictionary. Right-click a word for suggestions."),
            s.spell_check,
            |s| s.spell_check = !s.spell_check,
            cx,
        ))
        .child(title("Gutter", cx))
        .child(toggle(
            "line-numbers",
            "Line numbers",
            None,
            s.line_numbers,
            |s| s.line_numbers = !s.line_numbers,
            cx,
        ))
        .child(toggle(
            "minimap",
            "Minimap",
            Some("A map of the whole document at the right edge."),
            s.minimap,
            |s| s.minimap = !s.minimap,
            cx,
        ))
        .into_any_element()
}

fn reading(cx: &mut Context<Workspace>) -> AnyElement {
    let s = cx.global::<AppState>().settings.clone();
    div()
        .flex()
        .flex_col()
        .child(title("Rendered Markdown", cx))
        .child(row(
            "Body face",
            None,
            ui::segmented(
                "reading-face",
                &[
                    ("Geist Serif".to_string(), "Serif"),
                    ("Geist".to_string(), "Sans"),
                ],
                &s.reading_font,
                |v, _, cx| set(cx, |s| s.reading_font = v),
                cx,
            ),
            cx,
        ))
        .child(row(
            "Column width",
            None,
            ui::segmented(
                "reading-width",
                &[(640u32, "Narrow"), (760, "Default"), (1040, "Wide")],
                &(s.reading_width as u32),
                |v, _, cx| set(cx, |s| s.reading_width = v as f32),
                cx,
            ),
            cx,
        ))
        .child(row(
            "Text size",
            None,
            stepper(
                "reading-size",
                format!("{:.0}", s.reading_size),
                |s| s.reading_size = (s.reading_size - 1.0).max(11.0),
                |s| s.reading_size = (s.reading_size + 1.0).min(32.0),
                cx,
            ),
            cx,
        ))
        .child(row(
            "Line spacing",
            None,
            stepper(
                "line-spacing",
                format!("{:.1}", s.line_spacing),
                |s| s.line_spacing = ((s.line_spacing - 0.1) * 10.0).round() / 10.0,
                |s| s.line_spacing = ((s.line_spacing + 0.1) * 10.0).round() / 10.0,
                cx,
            ),
            cx,
        ))
        .child(title("HTML", cx))
        .child(toggle(
            "theme-plain-pages",
            "Theme plain pages",
            Some("A page with no colours of its own takes the theme's. Pages that set any colour are shown as written."),
            s.theme_plain_pages,
            |s| s.theme_plain_pages = !s.theme_plain_pages,
            cx,
        ))
        .child(row(
            "Page zoom",
            Some("HTML renders in the system's browser engine."),
            stepper(
                "html-zoom",
                format!("{:.0}%", s.html_zoom * 100.0),
                |s| s.html_zoom = ((s.html_zoom - 0.1) * 10.0).round() / 10.0,
                |s| s.html_zoom = ((s.html_zoom + 0.1) * 10.0).round() / 10.0,
                cx,
            ),
            cx,
        ))
        .into_any_element()
}

/// A live miniature of the window, redrawn from the current settings, as
/// Orbit's Layout section has.
fn layout_preview(s: &Settings, cx: &App) -> impl IntoElement {
    let p = ui::palette(cx);
    let vis = |id: &str| univrs_core::buttons::shown(&s.hidden_buttons, id);
    let gap = (s.pane_gap * 0.6).max(0.0);
    let cards = s.pane_gap >= 0.5;
    let headers = s.pane_headers != "never";
    let left_tabs = s.tab_position == "left";
    let right = s.sidebar_side == "right";
    let btn = |on: bool| div().when(on, |d| d.size(px(7.)).rounded(px(2.)).bg(p.fg_faint));
    let bar = |w: f32, c: gpui::Hsla| div().h(px(3.)).w(px(w)).rounded(px(1.)).bg(c);
    let lines = |rows: &[(f32, gpui::Hsla)]| {
        let mut col = div().flex().flex_col().gap(px(3.)).p(px(5.));
        for (w, c) in rows {
            col = col.child(div().h(px(3.)).w(gpui::relative(*w)).rounded(px(1.)).bg(*c));
        }
        col
    };
    let pane = |focused: bool, rows: &[(f32, gpui::Hsla)]| {
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(p.terminal)
            .when(cards, |d| {
                d.rounded(px(4.)).border_1().border_color(if focused {
                    p.accent_line
                } else {
                    p.line
                })
            })
            .overflow_hidden()
            .when(headers, |d| {
                d.child(
                    div()
                        .h(px(8.))
                        .px(px(4.))
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(p.line)
                        .child(bar(14., if focused { p.fg_dim } else { p.fg_faint })),
                )
            })
            .child(lines(rows))
            .when(s.dim_inactive_panes && !focused, |d| d.opacity(0.6))
    };
    // The library and outline are panels of their own beside the cards.
    let panel = |w: f32, rows: &[f32]| {
        let mut col = div()
            .w(px(w))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(3.))
            .p(px(4.))
            .rounded(px(4.))
            .bg(p.panel)
            .border_1()
            .border_color(p.line);
        for r in rows {
            col = col.child(bar(w * r, p.fg_faint));
        }
        col
    };
    let library = s.sidebar_open.then(|| panel(44., &[0.5, 0.7, 0.6, 0.4]));
    let outline = s.outline_open.then(|| panel(36., &[0.6, 0.45, 0.5]));
    let tab_column = left_tabs.then(|| {
        div()
            .w(px(46.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(div().h(px(9.)).rounded(px(2.)).bg(p.panel_2))
            .child(div().mx(px(3.)).child(bar(26., p.fg_faint)))
            .child(div().mx(px(3.)).child(bar(20., p.fg_faint)))
    });
    let (first_panel, last_panel) = if right {
        (outline, library)
    } else {
        (library, outline)
    };
    let (first_tabs, last_tabs) = if right {
        (None, tab_column)
    } else {
        (tab_column, None)
    };
    div()
        .w(px(300.))
        .h(px(176.))
        .flex_none()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .overflow_hidden()
        .border_1()
        .border_color(p.line_strong)
        .bg(p.bg)
        // Title bar: mark, wordmark, tabs, the view switch and tools, then
        // the window's own buttons.
        .child(
            div()
                .h(px(18.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().size(px(6.)).rounded(px(3.)).bg(p.accent))
                .when(s.show_wordmark, |d| d.child(bar(18., p.fg_dim)))
                .when(!left_tabs, |d| {
                    d.child(
                        div()
                            .ml(px(4.))
                            .w(px(34.))
                            .h(px(10.))
                            .rounded(px(3.))
                            .bg(p.panel_2),
                    )
                    .child(div().w(px(16.)).h(px(10.)).rounded(px(3.)).bg(p.hover))
                })
                .child(div().flex_1())
                .when(vis("view"), |d| {
                    d.child(btn(true))
                        .child(btn(true))
                        .child(btn(true))
                        .child(div().w(px(2.)))
                })
                .child(btn(vis("sidebar")))
                .child(btn(vis("outline")))
                .child(div().w(px(2.)))
                .child(btn(vis("split")))
                .child(btn(vis("palette")))
                .child(btn(vis("settings")))
                .child(btn(vis("menu")))
                .child(div().w(px(4.)))
                .children((0..3).map(|_| div().w(px(5.)).h(px(1.)).bg(p.fg_faint))),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(gap.max(2.)))
                .px(px(gap + 1.))
                .pb(px(gap + 1.))
                .children(first_tabs)
                .children(first_panel)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap(px(gap))
                        .when(!cards, |d| d.border_t_1().border_color(p.line))
                        .child(pane(
                            true,
                            &[
                                (0.4, p.accent),
                                (0.8, p.fg_dim),
                                (0.6, p.fg_faint),
                                (0.7, p.fg_faint),
                                (0.3, hsla(p.ansi[4])),
                            ],
                        ))
                        .when(!cards, |d| d.child(div().w(px(1.)).bg(p.line)))
                        .child(pane(
                            false,
                            &[
                                (0.5, p.fg_dim),
                                (0.9, p.fg_faint),
                                (0.7, p.fg_faint),
                                (0.5, hsla(p.ansi[2])),
                            ],
                        )),
                )
                .children(last_panel)
                .children(last_tabs),
        )
        .when(s.show_status_bar, |d| {
            d.child(
                div()
                    .h(px(9.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(bar(30., p.fg_faint))
                    .child(div().flex_1())
                    .child(bar(18., p.fg_faint)),
            )
        })
}

fn layout(cx: &mut Context<Workspace>) -> AnyElement {
    let s = cx.global::<AppState>().settings.clone();
    let button = |elem: &'static str,
                  id: &'static str,
                  label: &'static str,
                  hint: Option<&'static str>,
                  cx: &App| {
        let on = univrs_core::buttons::shown(&s.hidden_buttons, id);
        toggle(
            elem,
            label,
            hint,
            on,
            move |s| univrs_core::buttons::toggle(&mut s.hidden_buttons, id),
            cx,
        )
    };
    div()
        .flex()
        .flex_col()
        .child(title("Layout", cx))
        .child(
            div()
                .pt(px(6.))
                .pb(px(8.))
                .flex()
                .child(layout_preview(&s, cx)),
        )
        .child(title("Window", cx))
        .child(row(
            "Background opacity",
            None,
            stepper(
                "opacity",
                format!("{:.0}%", s.background_opacity * 100.0),
                |s| {
                    s.background_opacity =
                        (((s.background_opacity - 0.05) * 20.0).round() / 20.0).max(0.3)
                },
                |s| {
                    s.background_opacity =
                        (((s.background_opacity + 0.05) * 20.0).round() / 20.0).min(1.0)
                },
                cx,
            ),
            cx,
        ))
        .child(toggle(
            "blur",
            "Blur behind window",
            Some("When translucent."),
            s.background_blur,
            |s| s.background_blur = !s.background_blur,
            cx,
        ))
        .child(row(
            "Padding",
            Some("Around the text in the Code view."),
            div()
                .flex()
                .gap(px(8.))
                .child(stepper(
                    "pad-x",
                    format!("{:.0} x", s.padding_x),
                    |s| s.padding_x = (s.padding_x - 2.0).max(0.0),
                    |s| s.padding_x = (s.padding_x + 2.0).min(64.0),
                    cx,
                ))
                .child(stepper(
                    "pad-y",
                    format!("{:.0} y", s.padding_y),
                    |s| s.padding_y = (s.padding_y - 2.0).max(0.0),
                    |s| s.padding_y = (s.padding_y + 2.0).min(64.0),
                    cx,
                )),
            cx,
        ))
        .child(title("Cards", cx))
        .child(row(
            "Card spacing",
            Some("0 for flush documents."),
            stepper(
                "gap",
                if s.pane_gap < 0.5 {
                    "flush".to_string()
                } else {
                    format!("{:.0}px", s.pane_gap)
                },
                |s| s.pane_gap = (s.pane_gap - 2.0).max(0.0),
                |s| s.pane_gap = (s.pane_gap + 2.0).min(16.0),
                cx,
            ),
            cx,
        ))
        .child(row(
            "Card headers",
            Some("A strip with the document's name and folder."),
            ui::segmented(
                "pane-headers",
                &[
                    ("splits".to_string(), "In splits"),
                    ("always".to_string(), "Always"),
                    ("never".to_string(), "Never"),
                ],
                &s.pane_headers,
                |v, _, cx| set(cx, |s| s.pane_headers = v),
                cx,
            ),
            cx,
        ))
        .child(toggle(
            "dim",
            "Dim unfocused cards",
            Some("In a split, the card you're not in steps back."),
            s.dim_inactive_panes,
            |s| s.dim_inactive_panes = !s.dim_inactive_panes,
            cx,
        ))
        .child(toggle(
            "status-bar",
            "Status bar",
            Some("Line and column, words, encoding and line endings."),
            s.show_status_bar,
            |s| s.show_status_bar = !s.show_status_bar,
            cx,
        ))
        .child(title("Tabs", cx))
        // One choice for where tabs go. A tab column sits on the side the
        // library opens on, so Left and Right set both, as in Orbit.
        .child(row(
            "Tab position",
            None,
            ui::segmented(
                "tab-pos",
                &[
                    ("top".to_string(), "Top"),
                    ("left".to_string(), "Left"),
                    ("right".to_string(), "Right"),
                ],
                &if s.tab_position == "top" {
                    "top".to_string()
                } else {
                    s.sidebar_side.clone()
                },
                |v, _, cx| {
                    set(cx, |s| {
                        if v == "top" {
                            s.tab_position = "top".into();
                        } else {
                            s.tab_position = "left".into();
                            s.sidebar_side = v;
                        }
                    })
                },
                cx,
            ),
            cx,
        ))
        .when(s.tab_position == "top", |d| {
            d.child(row(
                "Library side",
                Some("The outline opens on the other side."),
                ui::segmented(
                    "sidebar-side",
                    &[("left".to_string(), "Left"), ("right".to_string(), "Right")],
                    &s.sidebar_side,
                    |v, _, cx| set(cx, |s| s.sidebar_side = v),
                    cx,
                ),
                cx,
            ))
        })
        .child(title("Panels", cx))
        .child(toggle(
            "sidebar-open",
            "Library",
            Some("Pinned, in progress, recent and your folders."),
            s.sidebar_open,
            |s| s.sidebar_open = !s.sidebar_open,
            cx,
        ))
        .child(toggle(
            "outline-open",
            "Outline",
            Some("The headings of the document you're in."),
            s.outline_open,
            |s| s.outline_open = !s.outline_open,
            cx,
        ))
        .child(title("Title bar", cx))
        .child(toggle(
            "wordmark",
            "Wordmark",
            Some("The name beside the mark. Narrow windows hide it anyway."),
            s.show_wordmark,
            |s| s.show_wordmark = !s.show_wordmark,
            cx,
        ))
        .child(button(
            "btn-view",
            "view",
            "View switch",
            Some("Code, Render and Split, for documents that render."),
            cx,
        ))
        .child(button("btn-sidebar", "sidebar", "Library button", None, cx))
        .child(button("btn-outline", "outline", "Outline button", None, cx))
        .child(button(
            "btn-split",
            "split",
            "Split button",
            Some("Opens a new document beside the one you're in."),
            cx,
        ))
        .child(button(
            "btn-palette",
            "palette",
            "Command palette button",
            None,
            cx,
        ))
        .child(button(
            "btn-settings",
            "settings",
            "Settings button",
            Some("Settings stay on Ctrl+, either way."),
            cx,
        ))
        .child(button(
            "btn-menu",
            "menu",
            "Menu button",
            Some("Everything Moon does. The menu and Settings buttons are never both hidden."),
            cx,
        ))
        .into_any_element()
}

fn documents(cx: &mut Context<Workspace>) -> AnyElement {
    let s = cx.global::<AppState>().settings.clone();
    div()
        .flex()
        .flex_col()
        .child(title("Opening", cx))
        .child(row(
            "Markdown and HTML open in",
            None,
            ui::segmented(
                "default-view",
                &[
                    (View::Code, "Code"),
                    (View::Render, "Render"),
                    (View::Split, "Split"),
                ],
                &s.default_view,
                |v, _, cx| set(cx, |s| s.default_view = v),
                cx,
            ),
            cx,
        ))
        .child(toggle(
            "restore",
            "Reopen last time's tabs",
            Some("Unsaved work is always kept, whatever this says."),
            s.restore_session,
            |s| s.restore_session = !s.restore_session,
            cx,
        ))
        .child(toggle(
            "autosave",
            "Save automatically",
            Some("Writes files a second after you stop typing. Drafts stay in In Progress until you save them."),
            s.autosave,
            |s| s.autosave = !s.autosave,
            cx,
        ))
        .child(title("Files", cx))
        .child(row(
            "Settings file",
            Some("Shortcuts and everything here, as text."),
            ui::button(
                "edit-settings",
                "Open settings.toml",
                ButtonKind::Normal,
                cx,
            )
            .on_click(cx.listener(|ws, _, w, cx| {
                ws.close_settings(w, cx);
                let path = settings_file();
                if !path.exists() {
                    let _ = cx.global::<AppState>().settings.save();
                }
                cx.global_mut::<crate::library::Library>().allowed.allow(
                    &crate::files::canonical(&path).unwrap_or(path.clone()),
                    false,
                );
                ws.open_toml(&path, w, cx);
            })),
            cx,
        ))
        .into_any_element()
}

fn keys(ws: &mut Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let overrides = cx.global::<AppState>().settings.keybindings.clone();
    let mac = cfg!(target_os = "macos");
    let q = ws
        .settings
        .key_filter
        .as_ref()
        .map(|f| f.read(cx).text().to_lowercase())
        .unwrap_or_default();
    let recording_now = ws.settings.recording;
    let mut list = div().flex().flex_col();
    for (name, _, m, w, ctx) in actions::defaults() {
        // Text-field and overlay keys aren't yours to change here.
        if matches!(
            ctx,
            Some("TextInput")
                | Some("MultilineInput")
                | Some("Overlay")
                | Some("Palette")
                | Some("Dialog")
        ) || name.ends_with("_alt")
        {
            continue;
        }
        let current = overrides
            .get(name)
            .cloned()
            .unwrap_or_else(|| (if mac { m } else { w }).to_string());
        let custom = overrides.contains_key(name);
        let recording = recording_now == Some(name);
        let label = name.replace('_', " ");
        let label = label[..1].to_uppercase() + &label[1..];
        let pretty = univrs_ui::keys::pretty_keys(&current);
        if !q.is_empty()
            && !label.to_lowercase().contains(&q)
            && !pretty.to_lowercase().contains(&q)
        {
            continue;
        }
        list = list.child(
            div()
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .text_color(p.fg)
                        .child(label),
                )
                .when(custom && !recording, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("reset-{name}")))
                            .text_size(px(11.))
                            .text_color(p.fg_dim)
                            .cursor_pointer()
                            .hover(|s| s.text_color(p.fg))
                            .child("Reset")
                            .on_click(move |_, _, cx| {
                                set(cx, |s| {
                                    s.keybindings.remove(name);
                                });
                                let kb = cx.global::<AppState>().settings.keybindings.clone();
                                actions::bind_keys(cx, &kb);
                            }),
                    )
                })
                .child(
                    form::key_cell(
                        SharedString::from(format!("key-{name}")),
                        pretty,
                        recording,
                        custom,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, w, cx| {
                        ws.settings.recording = Some(name);
                        w.focus(&ws.settings_focus);
                        cx.notify();
                    })),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .child(title("Keyboard shortcuts", cx))
        .child(note(
            "Click a shortcut, then press the new keys. Esc cancels.",
            cx,
        ))
        .children(
            ws.settings
                .key_filter
                .clone()
                .map(|f| div().pb(px(6.)).child(f)),
        )
        .child(list)
        .into_any_element()
}

fn about(cx: &mut Context<Workspace>) -> AnyElement {
    let p = ui::palette(cx);
    let dir = config_dir();
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .pt(px(22.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon(Icon::Moon, 28., p.accent))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_family(ui::display_font(cx))
                                .text_size(px(30.))
                                .text_color(p.fg)
                                .child("Moon"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_family(ui::mono_font(cx))
                                .text_color(p.fg_dim)
                                .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                        ),
                ),
        )
        .child(div().text_size(px(12.5)).text_color(p.fg_muted).child(
            "Text, Markdown and HTML, from Loser Labs. GPU-rendered, written in Rust. No telemetry.",
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(ui::eyebrow("Config", cx))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_family(ui::mono_font(cx))
                        .text_color(p.fg)
                        .child(crate::workspace::titlebar::short_path(&dir)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    ui::button("open-config", "Open config folder", ButtonKind::Normal, cx)
                        .on_click(|_, _, cx| {
                            let dir = config_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            cx.open_with_system(&dir);
                        }),
                )
                .child(
                    ui::button("about-tour", "Take the tour", ButtonKind::Normal, cx).on_click(
                        cx.listener(|ws, _, w, cx| {
                            ws.close_settings(w, cx);
                            ws.start_tour(w, cx);
                        }),
                    ),
                ),
        )
        .child(
            div().text_size(px(11.)).text_color(p.fg_faint).child(
                "Fonts: Geist, Geist Mono, Geist Serif by Vercel (SIL Open Font License).",
            ),
        )
        .into_any_element()
}

pub fn render(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    if !ws.settings.open {
        return None;
    }
    // Sized from the window, as Orbit sizes its own.
    let vp = window.viewport_size();
    let width = f32::from(vp.width);
    let height = f32::from(vp.height);
    let card_w = (width - 48.0).clamp(420.0, 860.0).min(width - 16.0);
    let card_h = (height - 72.0).clamp(300.0, 620.0).min(height - 16.0);
    let compact = card_w < 600.0;
    let nav_w = if compact { 144.0 } else { 190.0 };
    let content_inset = if compact { 16.0 } else { 24.0 };
    let p = ui::palette(cx);
    let content = match ws.settings.section {
        Section::Themes => themes(ws, cx),
        Section::Text => text(ws, cx),
        Section::Editor => editor(cx),
        Section::Reading => reading(cx),
        Section::Layout => layout(cx),
        Section::Documents => documents(cx),
        Section::Keys => keys(ws, cx),
        Section::About => about(cx),
    };
    let current = ws.settings.section;
    let nav = SECTIONS.iter().map(|&(section, id, label, i)| {
        form::nav_item(id, label, i, section == current, cx).on_click(cx.listener(
            move |ws, _, _, cx| {
                ws.settings.section = section;
                ws.settings.recording = None;
                cx.notify();
            },
        ))
    });
    let card = ui::modal_card(card_w, cx)
        .h(px(card_h))
        .track_focus(&ws.settings_focus)
        .key_context("Overlay Settings")
        .on_key_down(cx.listener(Workspace::settings_key_down))
        .on_action(cx.listener(|ws, _: &Dismiss, w, cx| {
            if ws.settings.recording.take().is_none() {
                ws.close_settings(w, cx);
            }
            cx.notify();
        }))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .px(px(20.))
                .py(px(6.))
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .font_family(ui::display_font(cx))
                        .text_size(px(16.))
                        .text_color(p.fg)
                        .child("Settings"),
                )
                .child(
                    ui::icon_button("settings-close", Icon::Close, false, cx)
                        .tooltip(ui::tip("Close settings", Some("Esc".into())))
                        .on_click(cx.listener(|ws, _, w, cx| ws.close_settings(w, cx))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("settings-nav")
                        .w(px(nav_w))
                        .flex_none()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .bg(p.bg)
                        .border_r_1()
                        .border_color(p.line)
                        .children(nav),
                )
                .child(
                    div()
                        .id("settings-scroll")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(content_inset))
                        .pb(px(28.))
                        .child(content),
                ),
        );
    Some(super::overlay_frame("settings", false, card, cx))
}
