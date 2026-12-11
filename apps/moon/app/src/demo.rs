//! Dev hook for screenshots and recordings: `MOON_DEMO="palette;type:ember;wait:800"`
//! drives the window through steps after it opens. Steps are separated by `;`.
//! section:keys shows a settings section, and menu:File/Open recent the
//! app menu with those submenus open.

use crate::{actions::*, workspace::Workspace};
use gpui::{Action, App};
use std::time::Duration;

fn action(name: &str) -> Option<Box<dyn Action>> {
    Some(match name {
        "palette" => Box::new(CommandPalette),
        "quick_open" => Box::new(QuickOpen),
        "find_in_files" => Box::new(FindInFiles),
        "themes" => Box::new(PickTheme),
        "headings" => Box::new(GoToHeading),
        "settings" => Box::new(OpenSettings),
        "sidebar" => Box::new(ToggleSidebar),
        "outline" => Box::new(ToggleOutline),
        "code" => Box::new(ShowCode),
        "render" => Box::new(ShowRender),
        "split" => Box::new(ShowSplit),
        "find" => Box::new(Find),
        "replace" => Box::new(Replace),
        "next_tab" => Box::new(NextTab),
        "tour" => Box::new(StartTour),
        "down" => Box::new(SelectNext),
        "confirm" => Box::new(Confirm),
        "escape" => Box::new(Dismiss),
        "split_right" => Box::new(SplitRight),
        "split_down" => Box::new(SplitDown),
        "split_grid" => Box::new(Split),
        "focus_left" => Box::new(FocusLeft),
        "focus_right" => Box::new(FocusRight),
        "focus_up" => Box::new(FocusUp),
        "focus_down" => Box::new(FocusDown),
        "resize_right" => Box::new(ResizeRight),
        "resize_down" => Box::new(ResizeDown),
        "focus_next_pane" => Box::new(FocusNextPane),
        "close_pane" => Box::new(ClosePane),
        "close_tab" => Box::new(CloseTab),
        "reopen" => Box::new(ReopenClosed),
        _ => return None,
    })
}

pub fn run(cx: &mut App) {
    let Ok(script) = std::env::var("MOON_DEMO") else {
        return;
    };
    cx.spawn(async move |cx| {
        let ex = cx.background_executor().clone();
        ex.timer(Duration::from_millis(1500)).await;
        for step in script.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(ms) = step.strip_prefix("wait:").and_then(|m| m.parse().ok()) {
                ex.timer(Duration::from_millis(ms)).await;
                continue;
            }
            let step = step.to_string();
            let _ = cx.update(|cx| {
                let Some(w) = cx.windows().first().and_then(|w| w.downcast::<Workspace>()) else {
                    return;
                };
                let _ = w.update(cx, |ws, window, cx| {
                    if let Some(text) = step.strip_prefix("type:") {
                        ws.demo_type(text, window, cx);
                    } else if let Some(name) = step.strip_prefix("section:") {
                        ws.show_settings_section(name, cx);
                    } else if let Some(path) = step.strip_prefix("menu:") {
                        ws.toggle_app_menu(window, cx);
                        let path: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
                        univrs_ui::menu::open_path(ws, &path, cx);
                    } else if let Some(a) = action(&step) {
                        window.dispatch_action(a, cx);
                    }
                });
            });
            ex.timer(Duration::from_millis(400)).await;
        }
    })
    .detach();
}
