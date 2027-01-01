// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod assets;
mod demo;
mod doc;
mod editor;
mod export;
mod files;
mod library;
mod render;
mod settings;
mod single;
mod spell;
mod state;
mod workspace;

use actions::*;
use gpui::{
    point, px, size, App, AppContext, Application, Bounds, SharedString, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions,
};
use state::AppState;
use std::borrow::Cow;
use univrs_ui::UiHost;
use workspace::Workspace;

pub static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// A still run (screenshots): no animation, no session writes.
pub fn still() -> bool {
    static STILL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STILL.get_or_init(|| std::env::var_os("MOON_SNAPSHOT").is_some())
}

fn install_host(cx: &mut App) {
    fn font(cx: &App, pick: fn(&settings::Settings) -> &String) -> SharedString {
        pick(&cx.global::<AppState>().settings).clone().into()
    }
    univrs_ui::install(
        cx,
        UiHost {
            palette: |cx| cx.global::<AppState>().palette.clone(),
            ui_font: |cx| font(cx, |s| &s.ui_font),
            mono_font: |cx| font(cx, |s| &s.mono_font),
            display_font: |cx| font(cx, |s| &s.display_font),
            shortcut: |cx, binding| {
                shortcut_for(binding, &cx.global::<AppState>().settings.keybindings)
            },
            still,
        },
    );
}

/// Settings and themes, edited elsewhere, apply live.
/// Watched rather than polled, so an idle Moon does nothing at all.
fn watch_config(cx: &mut App) {
    use futures::StreamExt;
    use notify::Watcher as _;
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok() {
            let _ = tx.unbounded_send(());
        }
    });
    let Ok(mut watcher) = watcher else { return };
    let _ = std::fs::create_dir_all(settings::config_dir());
    for dir in [settings::config_dir(), settings::themes_dir()]
        .into_iter()
        .filter(|d| d.is_dir())
    {
        let _ = watcher.watch(&dir, notify::RecursiveMode::NonRecursive);
    }
    cx.spawn(async move |cx| {
        // The watcher lives as long as this task.
        let _watcher = watcher;
        while rx.next().await.is_some() {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(200))
                .await;
            while let Ok(()) = rx.try_recv() {}
            if cx.update(AppState::poll_external_changes).is_err() {
                break;
            }
        }
    })
    .detach();
}

fn window_options(cx: &mut App, saved: Option<&library::SavedBounds>) -> WindowOptions {
    let asked = std::env::var("MOON_WINDOW_SIZE").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    });
    let centered = match asked {
        Some((w, h)) => Bounds::centered(None, size(px(w), px(h)), cx),
        None => univrs_ui::window::default_bounds(cx),
    };
    // Where it was left, if that still lands on a connected display.
    let saved = saved.filter(|_| asked.is_none());
    let bounds = saved
        .map(|s| {
            let [x, y, w, h] = s.bounds;
            Bounds::new(point(px(x), px(y)), size(px(w.max(560.)), px(h.max(360.))))
        })
        .filter(|b| {
            cx.displays()
                .iter()
                .any(|d| d.bounds().contains(&(b.origin + point(px(40.), px(20.)))))
        })
        .unwrap_or(centered);
    WindowOptions {
        window_bounds: Some(if saved.is_some_and(|s| s.maximized) {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        titlebar: Some(TitlebarOptions {
            title: Some("Moon".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(10.))),
        }),
        window_min_size: Some(size(px(560.), px(360.))),
        // Transparent: the HTML engine's window shows through a hole Moon
        // leaves in its own paint (see workspace::hole).
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("dev.loserlabs.Moon".into()),
        focus: true,
        show: true,
        ..Default::default()
    }
}

pub fn open_window(
    cx: &mut App,
    paths: Vec<std::path::PathBuf>,
    session: Option<library::Session>,
) {
    let options = window_options(cx, session.as_ref().and_then(|s| s.window.as_ref()));
    if let Err(e) = cx.open_window(options, move |window, cx| {
        let ws = cx.new(|cx| {
            // Follow Windows: the theme turns with the system's light or dark.
            cx.observe_window_appearance(window, |_, window, cx| {
                let dark = matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                );
                AppState::system_appearance(cx, dark);
            })
            .detach();
            let mut ws = Workspace::new(window, cx);
            if let Some(s) = &session {
                ws.restore(s, window, cx);
            }
            for p in &paths {
                if p.is_dir() {
                    ws.open_folder(p, window, cx);
                } else {
                    ws.open_path(p, window, cx);
                }
            }
            ws.rescan(cx);
            ws
        });
        // Closing the window saves unsaved work at once.
        let weak = ws.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(ws) = weak.upgrade() {
                if !ws.update(cx, |ws, cx| ws.save_now(cx)) {
                    return false;
                }
            }
            spell::shutdown();
            true
        });
        ws
    }) {
        eprintln!("moon: failed to open window: {e}");
    }
}

fn main() {
    STARTED.get_or_init(std::time::Instant::now);
    let args: Vec<std::path::PathBuf> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(std::path::PathBuf::from)
        .collect();
    // Another Moon is running: give it the files and step aside.
    if !still() && single::forward(&args) {
        return;
    }
    let mut handoff = if still() { None } else { single::listen() };
    let app = Application::new().with_assets(assets::Assets);
    app.run(move |cx: &mut App| {
        let fonts: Vec<Cow<'static, [u8]>> =
            assets::FONTS.iter().map(|f| Cow::Borrowed(*f)).collect();
        if let Err(e) = cx.text_system().add_fonts(fonts) {
            eprintln!("moon: failed to load bundled fonts: {e}");
        }
        let dark = matches!(
            cx.window_appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        cx.set_global(AppState::load(dark));
        let (library, session) = library::Library::load();
        cx.set_global(library);
        install_host(cx);
        let overrides = cx.global::<AppState>().settings.keybindings.clone();
        bind_keys(cx, &overrides);
        cx.on_action(|_: &Quit, cx| {
            for w in cx.windows() {
                if let Some(ws) = w.downcast::<Workspace>() {
                    if !ws.update(cx, |ws, _, cx| ws.save_now(cx)).unwrap_or(false) {
                        return;
                    }
                }
            }
            spell::shutdown();
            single::release();
            cx.quit()
        });
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                spell::shutdown();
                single::release();
                cx.quit();
            }
        })
        .detach();
        let session = (!still()).then_some(session);
        open_window(cx, args.clone(), session);
        // Settings and themes, edited elsewhere.
        watch_config(cx);
        if let Some(mut rx) = handoff.take() {
            cx.spawn(async move |cx| {
                use futures::StreamExt;
                while let Some(paths) = rx.next().await {
                    let _ = cx.update(|cx| {
                        if cx.windows().is_empty() {
                            open_window(cx, paths, None);
                            return;
                        }
                        if let Some(w) =
                            cx.windows().first().and_then(|w| w.downcast::<Workspace>())
                        {
                            let _ = w.update(cx, |ws, window, cx| {
                                for p in &paths {
                                    if p.is_dir() {
                                        ws.open_folder(p, window, cx);
                                    } else {
                                        ws.open_path(p, window, cx);
                                    }
                                }
                                // Come forward once this update is over.
                                window.defer(cx, |window, _| window.activate_window());
                            });
                        }
                    });
                }
            })
            .detach();
        }
        cx.activate(true);
        demo::run(cx);
    });
}
