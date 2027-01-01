//! Moon's settings, in `settings.toml` in Moon's own folder, with its own
//! themes folder beside it.

use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
use univrs_core::Rgb;

/// Where Moon keeps its files.
///
/// * Windows: `%APPDATA%\Moon`
/// * macOS / Linux: `~/.config/moon`
///
/// `MOON_CONFIG_DIR` overrides it (demos and tests).
pub fn config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("MOON_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Moon")
    }
    #[cfg(not(windows))]
    {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
            .join("moon")
    }
}

pub fn settings_file() -> PathBuf {
    config_dir().join("settings.toml")
}

/// Moon's own themes: Orbit TOML, Ghostty, Alacritty and iTerm2 files.
pub fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}

/// How a Markdown or HTML document opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Code,
    #[default]
    Render,
    Split,
}

impl View {
    pub fn label(self) -> &'static str {
        match self {
            View::Code => "Code",
            View::Render => "Render",
            View::Split => "Split",
        }
    }
}

/// The caret in the code view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CaretShape {
    #[default]
    Beam,
    Block,
    Underline,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    /// Follow the Windows light or dark appearance with the two themes below.
    pub follow_system: bool,
    /// The theme Follow Windows uses by day.
    pub light_theme: String,
    /// And by night.
    pub dark_theme: String,
    pub accent: Option<Rgb>,
    /// "theme" for the theme's own picture, a scene name, or "off".
    pub backdrop: String,
    /// How much of the picture shows through a document, 0.05 to 0.8.
    pub backdrop_strength: f32,
    /// Sparse animated details above the cached scene, only while active.
    #[serde(default)]
    pub backdrop_motion: bool,
    pub ui_font: String,
    pub ui_font_size: f32,
    pub mono_font: String,
    pub display_font: String,
    /// The body face of rendered Markdown.
    pub reading_font: String,
    pub editor_font_size: f32,
    /// Code view line height, times the font size.
    pub editor_line_height: f32,
    /// Space between the gutter and the text, and above the first line.
    pub padding_x: f32,
    pub padding_y: f32,
    pub caret: CaretShape,
    pub cursor_blink: bool,
    /// Ease the caret to its new place while typing instead of jumping.
    pub cursor_glide: bool,
    /// 0.3 to 1. Below 1 the window is translucent.
    pub background_opacity: f32,
    /// Blur what's behind a translucent window (Windows 11, macOS).
    pub background_blur: bool,
    /// Fade the document card that doesn't have the keyboard (splits).
    pub dim_inactive_panes: bool,
    /// The serif "Moon" beside the mark in the title bar.
    pub show_wordmark: bool,
    /// Title-bar buttons to hide: menu, view, sidebar, outline, split, print,
    /// palette, settings. The menu and settings are never both hidden.
    pub hidden_buttons: Vec<String>,
    /// Where tabs live: "top" (title bar) or "left" (a column, on the
    /// library's side).
    pub tab_position: String,
    /// Which edge the library (and a tab column) sits on: "left" or "right".
    pub sidebar_side: String,
    pub line_numbers: bool,
    pub wrap: bool,
    pub minimap: bool,
    pub tab_size: usize,
    pub soft_tabs: bool,
    /// Underline misspelled words in Markdown and text.
    pub spell_check: bool,
    /// Rendered text column, in pixels.
    pub reading_width: f32,
    /// Rendered text size, in pixels.
    pub reading_size: f32,
    pub line_spacing: f32,
    /// Zoom for rendered HTML, 0.5 to 2.
    pub html_zoom: f32,
    /// HTML pages with no colours of their own take the theme's.
    pub theme_plain_pages: bool,
    pub default_view: View,
    pub sidebar_open: bool,
    pub outline_open: bool,
    pub restore_session: bool,
    /// Write edited files a second after typing stops.
    pub autosave: bool,
    pub pane_gap: f32,
    /// Card headers: "splits" (only when two documents show), "always" or "never".
    pub pane_headers: String,
    /// Hidden by default.
    pub show_status_bar: bool,
    /// Shortcut overrides: `command_palette = "ctrl-k"`.
    pub keybindings: BTreeMap<String, String>,
    pub tour_seen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "Moon".into(),
            follow_system: false,
            light_theme: "Moon Light".into(),
            dark_theme: "Moon".into(),
            accent: None,
            backdrop: "theme".into(),
            backdrop_strength: 0.25,
            backdrop_motion: false,
            ui_font: "Geist".into(),
            ui_font_size: 12.5,
            mono_font: "Geist Mono".into(),
            display_font: "Geist Serif".into(),
            reading_font: "Geist Serif".into(),
            editor_font_size: 14.0,
            editor_line_height: 1.6,
            padding_x: 12.0,
            padding_y: 6.0,
            caret: CaretShape::Beam,
            cursor_blink: true,
            cursor_glide: true,
            background_opacity: 1.0,
            background_blur: true,
            dim_inactive_panes: true,
            show_wordmark: true,
            hidden_buttons: Vec::new(),
            tab_position: "top".into(),
            sidebar_side: "left".into(),
            line_numbers: true,
            wrap: true,
            minimap: true,
            tab_size: 4,
            soft_tabs: true,
            spell_check: true,
            reading_width: 760.0,
            reading_size: 17.0,
            line_spacing: 1.7,
            html_zoom: 1.0,
            theme_plain_pages: true,
            default_view: View::Render,
            sidebar_open: false,
            outline_open: false,
            restore_session: true,
            autosave: false,
            pane_gap: 6.0,
            pane_headers: "splits".into(),
            show_status_bar: false,
            keybindings: BTreeMap::new(),
            tour_seen: false,
        }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        self.backdrop_strength = self.backdrop_strength.clamp(0.05, 0.8);
        self.ui_font_size = self.ui_font_size.clamp(10.0, 16.0);
        self.editor_font_size = self.editor_font_size.clamp(9.0, 32.0);
        self.editor_line_height = self.editor_line_height.clamp(1.0, 2.4);
        self.padding_x = self.padding_x.clamp(0.0, 64.0);
        self.padding_y = self.padding_y.clamp(0.0, 64.0);
        self.background_opacity = self.background_opacity.clamp(0.3, 1.0);
        if !matches!(self.tab_position.as_str(), "top" | "left") {
            self.tab_position = "top".into();
        }
        if !matches!(self.sidebar_side.as_str(), "left" | "right") {
            self.sidebar_side = "left".into();
        }
        self.tab_size = self.tab_size.clamp(1, 16);
        self.reading_width = self.reading_width.clamp(480.0, 1600.0);
        self.reading_size = self.reading_size.clamp(11.0, 32.0);
        self.line_spacing = self.line_spacing.clamp(1.2, 2.4);
        self.html_zoom = self.html_zoom.clamp(0.5, 2.0);
        self.pane_gap = self.pane_gap.clamp(0.0, 16.0);
        if !matches!(self.pane_headers.as_str(), "splits" | "always" | "never") {
            self.pane_headers = "splits".into();
        }
        univrs_core::buttons::keep_a_way_in(&mut self.hidden_buttons);
        self
    }

    /// Load, falling back to defaults. A broken file is reported, never
    /// overwritten until you change a setting.
    pub fn load() -> (Self, Option<String>) {
        let path = settings_file();
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Settings>(&text) {
                Ok(s) => (s.sanitized(), None),
                Err(e) => (
                    Settings::default(),
                    Some(format!("settings.toml: {}", e.message())),
                ),
            },
            Err(_) => (Settings::default(), None),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::create_dir_all(config_dir())?;
        crate::files::write_atomic(&settings_file(), format!("{HEADER}{text}").as_bytes())
    }
}

const HEADER: &str = "# Moon settings. Saved changes apply instantly.\n# Open from the app with Ctrl+, (Cmd+, on macOS) or edit this file directly.\n";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_partial() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
        let p: Settings = toml::from_str("theme = \"Ember\"\n").unwrap();
        assert_eq!(p.theme, "Ember");
        assert!(p.wrap);
        let wild = Settings {
            html_zoom: 9.0,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(wild.html_zoom, 2.0);
        let big = Settings {
            ui_font_size: 18.0,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(big.ui_font_size, 16.0);
        let d = Settings::default();
        assert!(!d.follow_system);
        assert_eq!(
            (d.light_theme.as_str(), d.dark_theme.as_str()),
            ("Moon Light", "Moon")
        );
    }
}
