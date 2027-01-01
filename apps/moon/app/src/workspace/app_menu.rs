//! The app menu (☰), what right-clicking the title bar offers, and the
//! menu of a tab. Everything here is also a command or a setting; the menu
//! is the place to find it without knowing its name.

use super::{titlebar, Workspace};
use crate::{
    actions::*,
    files::Kind,
    library::{Library, Pin},
    settings::View,
    state::AppState,
};
use gpui::{Action, App, Context, Pixels, Point, Window};
use std::path::{Path, PathBuf};
use univrs_core::buttons;
use univrs_ui::{
    menu::{self, item, sub, Entry},
    Icon,
};

const ISSUES: &str = "https://github.com/giftedloser/moon/issues";
/// How many documents Open recent lists.
const RECENT: usize = 10;

type Make = fn() -> Box<dyn Action>;

/// An item that runs a command.
fn act(label: &'static str, binding: &str, cx: &App, make: Make) -> Entry<Workspace> {
    item(label, None, Some(binding), cx, move |_, w, cx| {
        w.dispatch_action(make(), cx);
    })
}

/// What the menu needs to know about the document you're in.
#[derive(Default)]
struct Now {
    open: bool,
    path: Option<PathBuf>,
    pin: Option<Pin>,
    markdown: bool,
    renders: bool,
    view: View,
    /// The source has the keyboard, so editing commands reach it.
    editing: bool,
    selection: bool,
    undo: bool,
    redo: bool,
    ending: Option<moon_text::LineEnding>,
    utf8: bool,
}

impl Workspace {
    fn now(&self, cx: &App) -> Now {
        let Some(t) = self.active_tab() else {
            return Now::default();
        };
        let d = t.doc.read(cx);
        let editing = t.view != View::Render;
        Now {
            open: true,
            path: d.path.clone(),
            pin: pin_of(d),
            markdown: d.kind == Kind::Markdown,
            renders: d.kind.renders(),
            view: t.view,
            editing,
            selection: d.text.selections().iter().any(|s| !s.is_empty()),
            undo: editing && d.text.history().can_undo(),
            redo: editing && d.text.history().can_redo(),
            ending: (!d.text.mixed_endings).then_some(d.text.line_ending),
            utf8: d.text.encoding == moon_text::Encoding::Utf8,
        }
    }

    /// Open the app menu under its button, or close it.
    pub fn toggle_app_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if menu::is_open(self) {
            menu::close(self, window, cx);
            return;
        }
        if self.overlay_open() {
            return;
        }
        let at = titlebar::menu_corner(window);
        let entries = self.app_menu(window, cx);
        menu::open_app(self, at, entries, window, cx);
    }

    /// The same from the keyboard, with the first item ready.
    pub fn app_menu_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_app_menu(window, cx);
        menu::select_first(self, cx);
    }

    fn app_menu(&self, window: &Window, cx: &App) -> Vec<Entry<Self>> {
        let now = self.now(cx);
        vec![
            sub("File", Some(Icon::FileText), self.file_menu(&now, cx)),
            sub("Edit", Some(Icon::Edit), edit_menu(&now, cx)),
            sub("View", Some(Icon::Eye), self.view_menu(&now, window, cx)),
            sub("Go", Some(Icon::Hash), self.go_menu(&now, cx)),
            Entry::Separator,
            item(
                "Command palette",
                Some(Icon::Command),
                Some("command_palette"),
                cx,
                |_, w, cx| w.dispatch_action(Box::new(CommandPalette), cx),
            ),
            item(
                "Themes…",
                Some(Icon::Palette),
                Some("pick_theme"),
                cx,
                |_, w, cx| w.dispatch_action(Box::new(PickTheme), cx),
            ),
            item(
                "Settings",
                Some(Icon::Settings),
                Some("open_settings"),
                cx,
                |_, w, cx| w.dispatch_action(Box::new(OpenSettings), cx),
            ),
            Entry::Separator,
            sub("Help", Some(Icon::Moon), help_menu(cx)),
            item(
                "Quit Moon",
                Some(Icon::Close),
                Some("quit"),
                cx,
                |_, w, cx| w.dispatch_action(Box::new(Quit), cx),
            ),
        ]
    }

    fn file_menu(&self, now: &Now, cx: &App) -> Vec<Entry<Self>> {
        let unsaved = self.tabs.iter().any(|t| {
            let d = t.doc.read(cx);
            d.path.is_some() && d.is_dirty()
        });
        vec![
            act("New text file", "new_text", cx, || Box::new(NewText)),
            act("New Markdown", "new_markdown", cx, || Box::new(NewMarkdown)),
            act("New HTML page", "", cx, || Box::new(NewHtml)),
            act("Open Scratchpad", "", cx, || Box::new(OpenScratchpad)),
            Entry::Separator,
            act("Open file…", "open_file", cx, || Box::new(OpenFile)),
            act("Open folder…", "open_folder", cx, || Box::new(OpenFolder)),
            sub("Open recent", None, recent_menu(cx)),
            Entry::Separator,
            act("Save", "save", cx, || Box::new(Save)).enabled(now.open),
            act("Save as…", "save_as", cx, || Box::new(SaveAs)).enabled(now.open),
            act("Save all", "save_all", cx, || Box::new(SaveAll)).enabled(unsaved),
            act("Revert to saved", "reload", cx, || Box::new(Revert)).enabled(now.path.is_some()),
            Entry::Separator,
            act("Export as HTML…", "", cx, || Box::new(ExportHtml)).enabled(now.open),
            act("Print…", "print", cx, || Box::new(PrintDocument)).enabled(now.open),
            sub("This file", None, file_entries(now, cx)),
            Entry::Separator,
            act("Close tab", "close_tab", cx, || Box::new(CloseTab)).enabled(now.open),
            act("Reopen closed tab", "reopen_closed", cx, || {
                Box::new(ReopenClosed)
            })
            .enabled(!self.closed.is_empty()),
        ]
    }

    fn view_menu(&self, now: &Now, window: &Window, cx: &App) -> Vec<Entry<Self>> {
        let s = &cx.global::<AppState>().settings;
        let view = |label: &'static str, v: View, binding: &str| {
            item(
                label,
                None,
                Some(binding),
                cx,
                move |ws: &mut Self, w, cx| ws.set_view(v, w, cx),
            )
            .checked(now.open && now.view == v)
            .enabled(now.renders)
        };
        vec![
            view("Code", View::Code, "toggle_view"),
            view("Render", View::Render, ""),
            view("Side by side", View::Split, "show_split"),
            Entry::Separator,
            act("Library", "toggle_sidebar", cx, || Box::new(ToggleSidebar))
                .checked(self.sidebar_open),
            act("Outline", "toggle_outline", cx, || Box::new(ToggleOutline))
                .checked(self.outline_open)
                .enabled(now.open),
            act("Word wrap", "toggle_wrap", cx, || Box::new(ToggleWrap)).checked(s.wrap),
            act("Line numbers", "", cx, || Box::new(ToggleLineNumbers)).checked(s.line_numbers),
            act("Minimap", "", cx, || Box::new(ToggleMinimap)).checked(s.minimap),
            Entry::Separator,
            sub(
                "Panes",
                None,
                vec![
                    act("Split right", "split_right", cx, || Box::new(SplitRight)),
                    act("Split down", "split_down", cx, || Box::new(SplitDown)),
                    act("Previous document beside", "", cx, || Box::new(ShowBeside))
                        .enabled(self.tabs.len() > 1),
                    Entry::Separator,
                    act("Next pane", "focus_next_pane", cx, || {
                        Box::new(FocusNextPane)
                    })
                    .enabled(self.split.is_some()),
                    act("Previous pane", "focus_previous_pane", cx, || {
                        Box::new(FocusPreviousPane)
                    })
                    .enabled(self.split.is_some()),
                    act("Close pane", "close_pane", cx, || Box::new(ClosePane))
                        .enabled(self.split.is_some()),
                ],
            ),
            sub(
                "Text size",
                None,
                vec![
                    act("Bigger", "zoom_in", cx, || Box::new(ZoomIn)),
                    act("Smaller", "zoom_out", cx, || Box::new(ZoomOut)),
                    act("Actual size", "zoom_reset", cx, || Box::new(ZoomReset)),
                ],
            ),
            act("Full screen", "toggle_full_screen", cx, || {
                Box::new(ToggleFullScreen)
            })
            .checked(window.is_fullscreen()),
            item("Title bar…", None, None, cx, |ws: &mut Self, w, cx| {
                ws.settings_at("layout", w, cx)
            }),
        ]
    }

    fn go_menu(&self, now: &Now, cx: &App) -> Vec<Entry<Self>> {
        let several = self.tabs.len() > 1;
        vec![
            act("Document…", "quick_open", cx, || Box::new(QuickOpen)),
            act("Heading…", "go_to_heading", cx, || Box::new(GoToHeading)).enabled(now.renders),
            act("Line…", "go_to_line", cx, || Box::new(GoToLine)).enabled(now.open),
            Entry::Separator,
            act("Next tab", "next_tab", cx, || Box::new(NextTab)).enabled(several),
            act("Previous tab", "previous_tab", cx, || Box::new(PreviousTab)).enabled(several),
            Entry::Separator,
            act("Switch Docs / Text", "", cx, || Box::new(SwitchWorkspace)),
        ]
    }

    /// Settings, open at a section.
    fn settings_at(&mut self, section: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        self.show_settings_section(section, cx);
    }

    /// Right-clicking the title bar: which buttons it shows.
    pub fn titlebar_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = &cx.global::<AppState>().settings;
        let button = |(id, label): (&'static str, &'static str)| {
            item(label, None, None, cx, move |_: &mut Self, _, cx| {
                AppState::update_settings(cx, |s| buttons::toggle(&mut s.hidden_buttons, id));
            })
            .checked(buttons::shown(&s.hidden_buttons, id))
        };
        let mut entries: Vec<_> = titlebar::BUTTONS.iter().copied().map(button).collect();
        entries.push(Entry::Separator);
        entries.push(
            item("Wordmark", None, None, cx, |_, _, cx| {
                AppState::update_settings(cx, |s| s.show_wordmark = !s.show_wordmark);
            })
            .checked(s.show_wordmark),
        );
        entries.push(Entry::Separator);
        entries.push(item(
            "Layout settings…",
            None,
            None,
            cx,
            |ws: &mut Self, w, cx| ws.settings_at("layout", w, cx),
        ));
        menu::open(self, at, entries, window, cx);
    }

    /// Right-clicking a tab: that document, which comes to the front.
    pub fn tab_menu(
        &mut self,
        ix: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate(ix, window, cx);
        let now = self.now(cx);
        let mut entries = vec![
            act("Save", "save", cx, || Box::new(Save)),
            act("Save as…", "save_as", cx, || Box::new(SaveAs)),
            Entry::Separator,
        ];
        entries.extend(file_entries(&now, cx));
        entries.extend([
            Entry::Separator,
            act("Close tab", "close_tab", cx, || Box::new(CloseTab)),
        ]);
        menu::open(self, at, entries, window, cx);
    }

    /// Write every open file with changes. Drafts stay In Progress, where
    /// they already are; a file that changed on disk asks first, as Save
    /// does, after the rest are safe.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let due: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let d = t.doc.read(cx);
                let path = d.path.clone().filter(|_| d.is_dirty())?;
                Some((t.doc.clone(), path))
            })
            .collect();
        let (asks, safe): (Vec<_>, Vec<_>) = due
            .into_iter()
            .partition(|(doc, path)| super::docs::newer_on_disk(doc.read(cx), path));
        let n = safe.len();
        for (doc, path) in safe {
            self.write(doc, path, false, window, cx);
        }
        if n > 1 && self.toast.as_ref().is_some_and(|t| !t.1) {
            self.notify_toast(format!("Saved {n} documents"), false, cx);
        }
        if let Some((doc, path)) = asks.into_iter().next() {
            if let Some(ix) = self.tabs.iter().position(|t| t.doc == doc) {
                self.activate(ix, window, cx);
            }
            self.write(doc, path, false, window, cx);
        }
    }
}

fn pin_of(d: &crate::doc::Doc) -> Option<Pin> {
    match (&d.path, &d.draft_id) {
        (Some(p), _) => Some(Pin::File { path: p.clone() }),
        (None, Some(id)) => Some(Pin::Draft { id: id.clone() }),
        _ => None,
    }
}

/// What you can do with the file itself.
fn file_entries(now: &Now, cx: &App) -> Vec<Entry<Workspace>> {
    let saved = now.path.is_some();
    let pinned = now
        .pin
        .as_ref()
        .is_some_and(|p| cx.global::<Library>().is_pinned(p));
    use moon_text::LineEnding::{Crlf, Lf};
    vec![
        act("Show in folder", "", cx, || Box::new(RevealInFolder)).enabled(saved),
        act("Copy path", "", cx, || Box::new(CopyPath)).enabled(saved),
        act("Pinned", "", cx, || Box::new(TogglePin))
            .checked(pinned)
            .enabled(now.pin.is_some()),
        Entry::Separator,
        act("Line endings: LF", "", cx, || Box::new(LineEndingsLf))
            .checked(now.ending == Some(Lf))
            .enabled(now.open),
        act("Line endings: CRLF", "", cx, || Box::new(LineEndingsCrlf))
            .checked(now.ending == Some(Crlf))
            .enabled(now.open),
        act("UTF-8", "", cx, || Box::new(SaveAsUtf8))
            .checked(now.utf8)
            .enabled(now.open && !now.utf8),
    ]
}

fn edit_menu(now: &Now, cx: &App) -> Vec<Entry<Workspace>> {
    let e = now.editing && now.open;
    let mut v = vec![
        act("Undo", "undo", cx, || Box::new(Undo)).enabled(now.undo),
        act("Redo", "redo", cx, || Box::new(Redo)).enabled(now.redo),
        Entry::Separator,
        act("Cut", "cut", cx, || Box::new(Cut)).enabled(e && now.selection),
        act("Copy", "copy", cx, || Box::new(Copy)).enabled(now.open),
        act("Paste", "paste", cx, || Box::new(Paste)).enabled(e),
        act("Select all", "select_all", cx, || Box::new(SelectAll)).enabled(now.open),
        Entry::Separator,
        act("Find", "find", cx, || Box::new(Find)).enabled(now.open),
        act("Find and replace", "replace", cx, || Box::new(Replace)).enabled(now.open),
        act("Find in files…", "find_in_files", cx, || {
            Box::new(FindInFiles)
        }),
        Entry::Separator,
    ];
    if now.markdown {
        v.push(sub(
            "Format",
            None,
            vec![
                act("Bold", "bold", cx, || Box::new(Bold)).enabled(e),
                act("Italic", "italic", cx, || Box::new(Italic)).enabled(e),
                act("Code", "inline_code", cx, || Box::new(InlineCode)).enabled(e),
                act("Link", "insert_link", cx, || Box::new(InsertLink)).enabled(e),
            ],
        ));
    }
    v.extend([
        sub(
            "Lines",
            None,
            vec![
                act("Duplicate", "duplicate_line", cx, || {
                    Box::new(DuplicateLine)
                })
                .enabled(e),
                act("Delete", "delete_line", cx, || Box::new(DeleteLine)).enabled(e),
                act("Move up", "move_line_up", cx, || Box::new(MoveLineUp)).enabled(e),
                act("Move down", "move_line_down", cx, || Box::new(MoveLineDown)).enabled(e),
                act("Join", "join_lines", cx, || Box::new(JoinLines)).enabled(e),
                Entry::Separator,
                act("Sort", "sort_lines", cx, || Box::new(SortLines)).enabled(e),
                act("Sort descending", "", cx, || Box::new(SortLinesDescending)).enabled(e),
                act("Reverse", "", cx, || Box::new(ReverseLines)).enabled(e),
                act("Remove duplicates", "", cx, || Box::new(UniqueLines)).enabled(e),
                act("Trim trailing spaces", "", cx, || {
                    Box::new(TrimTrailingWhitespace)
                })
                .enabled(e),
            ],
        ),
        sub(
            "Case",
            None,
            vec![
                act("Upper case", "upper_case", cx, || Box::new(UpperCase)).enabled(e),
                act("Lower case", "lower_case", cx, || Box::new(LowerCase)).enabled(e),
                act("Title case", "", cx, || Box::new(TitleCase)).enabled(e),
            ],
        ),
        act("Toggle comment", "toggle_comment", cx, || {
            Box::new(ToggleComment)
        })
        .enabled(e),
    ]);
    v
}

fn help_menu(cx: &App) -> Vec<Entry<Workspace>> {
    vec![
        item(
            "Keyboard shortcuts",
            None,
            None,
            cx,
            |ws: &mut Workspace, w, cx| ws.settings_at("keys", w, cx),
        ),
        act("Take the tour", "", cx, || Box::new(StartTour)),
        item("Report a problem…", None, None, cx, |_, _, cx| {
            cx.open_url(ISSUES)
        }),
        Entry::Separator,
        item("About Moon", None, None, cx, |ws: &mut Workspace, w, cx| {
            ws.settings_at("about", w, cx)
        }),
    ]
}

/// The documents you used last, and a way to forget them.
fn recent_menu(cx: &App) -> Vec<Entry<Workspace>> {
    let paths: Vec<PathBuf> = cx
        .global::<Library>()
        .recent
        .iter()
        .map(|r| &r.path)
        .filter(|p| crate::files::supported(p))
        .take(RECENT)
        .cloned()
        .collect();
    if paths.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<_> = recent_labels(&paths)
        .into_iter()
        .zip(paths)
        .map(|(label, path)| {
            item(label, None, None, cx, move |ws: &mut Workspace, w, cx| {
                ws.open_path(&path, w, cx)
            })
        })
        .collect();
    v.push(Entry::Separator);
    v.push(
        item(
            "Clear recent",
            None,
            None,
            cx,
            |ws: &mut Workspace, _, cx| {
                cx.global_mut::<Library>().recent.clear();
                ws.schedule_save(cx);
                cx.notify();
            },
        )
        .danger(),
    );
    v
}

/// File names, with the folder added where two are the same.
fn recent_labels(paths: &[PathBuf]) -> Vec<String> {
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    paths
        .iter()
        .map(|p| {
            let n = name(p);
            if paths.iter().filter(|o| name(o) == n).count() < 2 {
                return n;
            }
            match p.parent().map(name).filter(|f| !f.is_empty()) {
                Some(folder) => format!("{n} ({folder})"),
                None => n,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_names_say_their_folder_only_when_they_must() {
        let paths: Vec<PathBuf> = ["a/notes.md", "b/notes.md", "b/plan.md"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(
            recent_labels(&paths),
            ["notes.md (a)", "notes.md (b)", "plan.md"]
        );
    }

    /// Every shortcut the menu names is a real one, so an item never shows
    /// nothing where a key was meant.
    #[test]
    fn the_menu_names_real_shortcuts() {
        let names: Vec<&str> = defaults().iter().map(|b| b.0).collect();
        let source = include_str!("app_menu.rs");
        let menu = source.split("mod tests").next().unwrap();
        let mut seen = 0;
        for part in menu.split("act(").skip(1) {
            let mut quoted = part.split('"').skip(1).step_by(2);
            let (Some(_), Some(binding)) = (quoted.next(), quoted.next()) else {
                continue;
            };
            if !binding.is_empty() && binding.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                assert!(names.contains(&binding), "{binding}");
                seen += 1;
            }
        }
        assert!(seen > 30, "{seen}");
    }
}
