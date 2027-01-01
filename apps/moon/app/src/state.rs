//! Global app state: settings and the active theme as ready-to-paint
//! colours. Views read it through `cx.global::<AppState>()`; a change calls
//! `refresh_windows`. A theme change morphs every colour in place.

use crate::settings::{self, Settings};
use gpui::{App, Global};
use std::time::{Duration, Instant, SystemTime};
use univrs_core::theme::{Theme, ThemeRegistry};
use univrs_ui::Palette;

struct Morph {
    from: Palette,
    to: Palette,
    start: Instant,
}

const MORPH: Duration = Duration::from_millis(240);

pub struct AppState {
    pub settings: Settings,
    pub themes: ThemeRegistry,
    pub theme: Theme,
    pub palette: Palette,
    /// Config problems to show (bad TOML and the like).
    pub problems: Vec<String>,
    /// Windows is in its dark appearance (Follow Windows reads it).
    pub system_dark: bool,
    settings_mtime: Option<SystemTime>,
    themes_stamp: (Option<SystemTime>, usize),
    morph: Option<Morph>,
    morph_running: bool,
}

impl Global for AppState {}

fn mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn themes_stamp() -> (Option<SystemTime>, usize) {
    let dir = settings::themes_dir();
    let mut newest = mtime(&dir);
    let mut count = 0;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            count += 1;
            newest = newest.max(e.metadata().and_then(|m| m.modified()).ok());
        }
    }
    (newest, count)
}

fn load_themes() -> ThemeRegistry {
    ThemeRegistry::load_from(&settings::themes_dir())
}

impl AppState {
    /// `dark`: Windows is in its dark appearance now.
    pub fn load(dark: bool) -> Self {
        let (settings, err) = Settings::load();
        let themes = load_themes();
        let mut problems: Vec<String> = err.into_iter().collect();
        problems.extend(themes.errors.iter().cloned());
        let theme = resolve_theme(&themes, &settings, dark);
        let palette = Palette::from_theme(&theme, settings.background_opacity);
        Self {
            settings,
            themes,
            theme,
            palette,
            problems,
            system_dark: dark,
            settings_mtime: mtime(&settings::settings_file()),
            themes_stamp: themes_stamp(),
            morph: None,
            morph_running: false,
        }
    }

    fn rebuild_theme(&mut self) {
        self.theme = resolve_theme(&self.themes, &self.settings, self.system_dark);
        let target = Palette::from_theme(&self.theme, self.settings.background_opacity);
        self.morph_to(target);
    }

    /// Ease to `target` from whatever is on screen now, even mid-morph.
    pub fn morph_to(&mut self, target: Palette) {
        if univrs_ui::still() {
            self.palette = target;
            return;
        }
        if self.palette == target {
            self.morph = None;
            return;
        }
        self.morph = Some(Morph {
            from: self.palette.clone(),
            to: target,
            start: Instant::now(),
        });
    }

    /// Preview a theme without saving it (the palette's live preview).
    pub fn preview_theme(cx: &mut App, name: Option<&str>) {
        let state = cx.global_mut::<AppState>();
        let theme = match name {
            Some(n) => state.themes.get(n).with_accent(state.settings.accent),
            None => resolve_theme(&state.themes, &state.settings, state.system_dark),
        };
        state.theme = theme;
        let target = Palette::from_theme(&state.theme, state.settings.background_opacity);
        state.morph_to(target);
        cx.refresh_windows();
        Self::drive_morph(cx);
    }

    /// Windows went dark or light: Follow Windows switches theme.
    pub fn system_appearance(cx: &mut App, dark: bool) {
        let state = cx.global_mut::<AppState>();
        if state.system_dark == dark {
            return;
        }
        state.system_dark = dark;
        if state.settings.follow_system {
            state.rebuild_theme();
            cx.refresh_windows();
            Self::drive_morph(cx);
        }
    }

    /// Run a pending morph to its end, repainting every window.
    pub fn drive_morph(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        if state.morph.is_none() || state.morph_running {
            return;
        }
        state.morph_running = true;
        cx.spawn(async move |cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(1000 / 60))
                .await;
            let more = cx.update(|cx| {
                let state = cx.global_mut::<AppState>();
                let more = match &state.morph {
                    Some(m) => {
                        let t = (m.start.elapsed().as_secs_f32() / MORPH.as_secs_f32()).min(1.0);
                        let eased = t * t * (3.0 - 2.0 * t);
                        state.palette = m.from.lerp(&m.to, eased);
                        if t >= 1.0 {
                            state.palette = m.to.clone();
                            state.morph = None;
                            false
                        } else {
                            true
                        }
                    }
                    None => false,
                };
                state.morph_running = more;
                cx.refresh_windows();
                more
            });
            if !matches!(more, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    /// Replace settings, persist and repaint.
    pub fn apply_settings(cx: &mut App, settings: Settings) {
        let settings = settings.sanitized();
        let state = cx.global_mut::<AppState>();
        state.settings = settings;
        state.rebuild_theme();
        if let Err(e) = state.settings.save() {
            state.problems.push(format!("Could not save settings: {e}"));
        }
        state.settings_mtime = mtime(&settings::settings_file());
        cx.refresh_windows();
        Self::drive_morph(cx);
    }

    pub fn update_settings(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        let mut s = cx.global::<AppState>().settings.clone();
        f(&mut s);
        Self::apply_settings(cx, s);
    }

    /// On a timer: pick up edits to settings.toml and the themes folder.
    pub fn poll_external_changes(cx: &mut App) {
        let mut changed = false;
        let stamp = themes_stamp();
        if stamp != cx.global::<AppState>().themes_stamp {
            let state = cx.global_mut::<AppState>();
            state.themes_stamp = stamp;
            state.themes = load_themes();
            changed = true;
        }
        let path = settings::settings_file();
        let now = mtime(&path);
        if now != cx.global::<AppState>().settings_mtime {
            let (settings, err) = Settings::load();
            let state = cx.global_mut::<AppState>();
            state.settings_mtime = now;
            state.problems.retain(|p| !p.starts_with("settings.toml"));
            match err {
                Some(e) => state.problems.push(e),
                None => {
                    let keys = settings.keybindings != state.settings.keybindings;
                    state.settings = settings;
                    if keys {
                        let kb = state.settings.keybindings.clone();
                        crate::actions::bind_keys(cx, &kb);
                    }
                }
            }
            changed = true;
        }
        if changed {
            cx.global_mut::<AppState>().rebuild_theme();
            cx.refresh_windows();
            Self::drive_morph(cx);
        }
    }
}

/// The theme to show: Moon's own choice, or with Follow Windows on, the
/// light or dark theme for the Windows appearance.
fn resolve_theme(themes: &ThemeRegistry, s: &Settings, dark: bool) -> Theme {
    let name = match (s.follow_system, dark) {
        (false, _) => &s.theme,
        (true, true) => &s.dark_theme,
        (true, false) => &s.light_theme,
    };
    themes.get(name).with_accent(s.accent)
}
