//! Every command in Moon is an action: bound to keys, listed in the command
//! palette, and overridable by name in `settings.toml`:
//!
//! ```toml
//! [keybindings]
//! toggle_view = "ctrl-shift-e"
//! ```

use gpui::{actions, App};
use std::collections::BTreeMap;
pub use univrs_ui::actions::*;
// The text fields' own, beside the editor's of the same names.
use univrs_ui::actions::{
    Cut as InputCut, SelectEnd as InputSelectEnd, SelectHome as InputSelectHome,
    SelectWordLeft as InputSelectWordLeft, SelectWordRight as InputSelectWordRight,
};
use univrs_ui::keys::{family, Binding};

actions!(
    moon,
    [
        // files
        NewMarkdown,
        NewHtml,
        NewText,
        OpenScratchpad,
        OpenFile,
        OpenFolder,
        Save,
        SaveAs,
        SaveAll,
        Revert,
        Reload,
        CloseTab,
        ReopenClosed,
        RevealInFolder,
        CopyPath,
        TogglePin,
        ExportHtml,
        PrintDocument,
        // workspace
        NextTab,
        PreviousTab,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectLastTab,
        ToggleView,
        ShowCode,
        ShowRender,
        ShowSplit,
        SplitRight,
        SplitDown,
        Split,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        ResizeLeft,
        ResizeRight,
        ResizeUp,
        ResizeDown,
        ShowBeside,
        ClosePane,
        FocusNextPane,
        FocusPreviousPane,
        CommandPalette,
        AppMenu,
        AppMenuAlt,
        QuickOpen,
        GoToHeading,
        ToggleSidebar,
        ToggleOutline,
        SwitchWorkspace,
        OpenSettings,
        PickTheme,
        StartTour,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleWrap,
        ToggleMinimap,
        ToggleLineNumbers,
        ToggleFullScreen,
        Minimize,
        Quit,
        // find
        Find,
        Replace,
        FindNext,
        FindPrevious,
        ReplaceNext,
        ReplaceAll,
        GoToLine,
        FindInFiles,
        // editor
        Undo,
        Redo,
        Cut,
        DeleteWordRight,
        Up,
        Down,
        SelectUp,
        SelectDown,
        SelectWordLeft,
        SelectWordRight,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        Indent,
        Outdent,
        AddCursorAbove,
        AddCursorBelow,
        SelectNextOccurrence,
        SelectAllOccurrences,
        SelectLine,
        DeleteLine,
        MoveLineUp,
        MoveLineDown,
        DuplicateLine,
        ToggleComment,
        Bold,
        Italic,
        InlineCode,
        InsertLink,
        CollapseCursors,
        SortLines,
        SortLinesDescending,
        UniqueLines,
        ReverseLines,
        JoinLines,
        TrimTrailingWhitespace,
        UpperCase,
        LowerCase,
        TitleCase,
        LineEndingsLf,
        LineEndingsCrlf,
        SaveAsUtf8,
    ]
);

// Keys are expressions, so the family's shared keys (`family::SAVE.win`)
// can stand in for a literal.
macro_rules! b {
    ($name:literal, $action:ident, $mac:expr, $win:expr, $ctx:literal) => {
        ($name, || Box::new($action), $mac, $win, Some($ctx))
    };
    ($name:literal, $action:ident, $mac:expr, $win:expr) => {
        ($name, || Box::new($action), $mac, $win, None)
    };
}

pub fn defaults() -> Vec<Binding> {
    vec![
        // files
        // A new tab is a new text document: Ctrl+T as in every family
        // app, and Ctrl+N as editors have it.
        b!("new_tab", NewText, family::NEW_TAB.mac, family::NEW_TAB.win),
        b!("new_text", NewText, "cmd-n", "ctrl-n"),
        b!("new_markdown", NewMarkdown, "cmd-alt-n", "ctrl-alt-n"),
        b!("open_file", OpenFile, "cmd-o", "ctrl-o"),
        b!("open_folder", OpenFolder, "cmd-shift-o", "ctrl-shift-o"),
        b!("save", Save, family::SAVE.mac, family::SAVE.win),
        b!("save_as", SaveAs, "cmd-shift-s", "ctrl-shift-s"),
        b!("save_all", SaveAll, "cmd-alt-s", "ctrl-alt-s"),
        b!("reload", Reload, "cmd-r", "ctrl-r"),
        b!(
            "close_tab",
            CloseTab,
            family::CLOSE_TAB.mac,
            family::CLOSE_TAB.win
        ),
        b!("close_tab_alt", CloseTab, "cmd-w", "ctrl-alt-w"),
        b!("close_pane", ClosePane, "cmd-shift-w", "ctrl-shift-w"),
        b!("reopen_closed", ReopenClosed, "cmd-shift-t", "ctrl-shift-t"),
        // workspace
        b!("next_tab", NextTab, "ctrl-tab", "ctrl-tab"),
        b!(
            "previous_tab",
            PreviousTab,
            "ctrl-shift-tab",
            "ctrl-shift-tab"
        ),
        b!("next_tab_alt", NextTab, "cmd-shift-]", "ctrl-pagedown"),
        b!(
            "previous_tab_alt",
            PreviousTab,
            "cmd-shift-[",
            "ctrl-pageup"
        ),
        b!("select_tab_1", SelectTab1, "cmd-1", "alt-1"),
        b!("select_tab_2", SelectTab2, "cmd-2", "alt-2"),
        b!("select_tab_3", SelectTab3, "cmd-3", "alt-3"),
        b!("select_tab_4", SelectTab4, "cmd-4", "alt-4"),
        b!("select_tab_5", SelectTab5, "cmd-5", "alt-5"),
        b!("select_tab_6", SelectTab6, "cmd-6", "alt-6"),
        b!("select_tab_7", SelectTab7, "cmd-7", "alt-7"),
        b!("select_tab_8", SelectTab8, "cmd-8", "alt-8"),
        b!("select_last_tab", SelectLastTab, "cmd-9", "alt-9"),
        b!("toggle_view", ToggleView, "cmd-e", "ctrl-e"),
        b!("show_split", ShowSplit, "cmd-\\", "ctrl-\\"),
        // Window keys are Orbit's, so the two apps agree; Moon's earlier keys
        // stay as hidden alternates (`_alt`). Editing keys (copy, paste,
        // find, close tab) stay the usual editor ones: Orbit shifts those
        // only because a shell needs the plain Ctrl keys.
        b!("split_right", SplitRight, "cmd-alt-d", "ctrl-alt-shift-d"),
        // Orbit's split: the pane with the keyboard splits along its longer
        // side, so pressing it again builds a grid.
        b!("split", Split, family::SPLIT.mac, family::SPLIT.win),
        b!("split_right_alt", SplitRight, "cmd-alt-\\", "ctrl-alt-\\"),
        b!("split_down", SplitDown, "cmd-shift-d", "ctrl-alt-d"),
        b!(
            "split_down_alt",
            SplitDown,
            "cmd-alt-shift-\\",
            "ctrl-alt-shift-\\"
        ),
        b!("focus_next_pane", FocusNextPane, "cmd-]", "ctrl-alt-]"),
        b!(
            "focus_next_pane_alt",
            FocusNextPane,
            "cmd-alt-]",
            "ctrl-alt-right"
        ),
        b!(
            "focus_previous_pane",
            FocusPreviousPane,
            "cmd-[",
            "ctrl-alt-["
        ),
        b!(
            "focus_previous_pane_alt",
            FocusPreviousPane,
            "cmd-alt-[",
            "ctrl-alt-left"
        ),
        b!("focus_left", FocusLeft, "cmd-alt-left", "alt-left"),
        b!("focus_right", FocusRight, "cmd-alt-right", "alt-right"),
        b!("focus_up", FocusUp, "cmd-alt-up", "alt-up"),
        b!("focus_down", FocusDown, "cmd-alt-down", "alt-down"),
        b!("resize_left", ResizeLeft, "cmd-ctrl-left", "alt-shift-left"),
        b!(
            "resize_right",
            ResizeRight,
            "cmd-ctrl-right",
            "alt-shift-right"
        ),
        b!("resize_up", ResizeUp, "cmd-ctrl-up", "alt-shift-up"),
        b!("resize_down", ResizeDown, "cmd-ctrl-down", "alt-shift-down"),
        b!(
            "command_palette",
            CommandPalette,
            "cmd-shift-p",
            "ctrl-shift-p"
        ),
        b!(
            "command_palette_alt",
            CommandPalette,
            "cmd-shift-p",
            "ctrl-shift-space"
        ),
        b!("app_menu", AppMenu, "f10", "f10"),
        // Alt on its own, as Windows apps have it. On a Mac the key types.
        b!("app_menu_alt", AppMenuAlt, "", "alt"),
        b!("quick_open", QuickOpen, "cmd-p", "ctrl-p"),
        b!("print", PrintDocument, "cmd-alt-p", "ctrl-alt-p"),
        b!("find_in_files", FindInFiles, "cmd-shift-f", "ctrl-shift-f"),
        b!("go_to_heading", GoToHeading, "cmd-shift-.", "ctrl-shift-."),
        b!("toggle_sidebar", ToggleSidebar, "cmd-b", "ctrl-b"),
        b!("toggle_outline", ToggleOutline, "cmd-alt-o", "ctrl-alt-o"),
        b!("open_settings", OpenSettings, "cmd-,", "ctrl-,"),
        b!("pick_theme", PickTheme, "cmd-shift-,", "ctrl-shift-,"),
        b!("pick_theme_alt", PickTheme, "cmd-k cmd-t", "ctrl-k ctrl-t"),
        b!("zoom_in", ZoomIn, family::ZOOM_IN.mac, family::ZOOM_IN.win),
        b!("zoom_in_alt", ZoomIn, "cmd-+", "ctrl-+"),
        b!(
            "zoom_out",
            ZoomOut,
            family::ZOOM_OUT.mac,
            family::ZOOM_OUT.win
        ),
        b!(
            "zoom_reset",
            ZoomReset,
            family::ZOOM_RESET.mac,
            family::ZOOM_RESET.win
        ),
        b!("toggle_wrap", ToggleWrap, "alt-z", "alt-z"),
        b!("toggle_full_screen", ToggleFullScreen, "cmd-ctrl-f", "f11"),
        b!("quit", Quit, family::QUIT.mac, family::QUIT.win),
        b!("quit_alt", Quit, "cmd-q", "ctrl-shift-q"),
        b!("minimize", Minimize, "cmd-m", "ctrl-alt-m"),
        // find (in a document)
        b!("find", Find, "cmd-f", "ctrl-f", "Document"),
        b!("replace", Replace, "cmd-alt-f", "ctrl-h", "Document"),
        b!("find_next", FindNext, "cmd-g", "f3", "Document"),
        b!(
            "find_previous",
            FindPrevious,
            "cmd-shift-g",
            "shift-f3",
            "Document"
        ),
        b!("go_to_line", GoToLine, "ctrl-g", "ctrl-g", "Document"),
        b!("find_next_enter", FindNext, "enter", "enter", "FindBar"),
        b!(
            "find_previous_enter",
            FindPrevious,
            "shift-enter",
            "shift-enter",
            "FindBar"
        ),
        b!(
            "replace_next_enter",
            ReplaceNext,
            "enter",
            "enter",
            "ReplaceField"
        ),
        b!(
            "replace_all_enter",
            ReplaceAll,
            "cmd-enter",
            "ctrl-alt-enter",
            "ReplaceField"
        ),
        b!("find_next_field", FocusNextField, "tab", "tab", "FindBar"),
        b!(
            "find_previous_field",
            FocusPreviousField,
            "shift-tab",
            "shift-tab",
            "FindBar"
        ),
        // editor (its find bar's fields keep their own keys)
        b!("undo", Undo, "cmd-z", "ctrl-z", "Editor && !FindBar"),
        b!("redo", Redo, "cmd-shift-z", "ctrl-y", "Editor && !FindBar"),
        b!(
            "redo_alt",
            Redo,
            "cmd-y",
            "ctrl-shift-z",
            "Editor && !FindBar"
        ),
        b!("cut", Cut, "cmd-x", "ctrl-x", "Editor && !FindBar"),
        b!(
            "copy",
            Copy,
            family::COPY.mac,
            family::COPY.win,
            "Editor && !FindBar"
        ),
        b!(
            "paste",
            Paste,
            family::PASTE.mac,
            family::PASTE.win,
            "Editor && !FindBar"
        ),
        b!(
            "select_all",
            SelectAll,
            "cmd-a",
            "ctrl-a",
            "Editor && !FindBar"
        ),
        b!(
            "backspace",
            Backspace,
            "backspace",
            "backspace",
            "Editor && !FindBar"
        ),
        b!(
            "backspace_shift",
            Backspace,
            "shift-backspace",
            "shift-backspace",
            "Editor && !FindBar"
        ),
        b!("delete", Delete, "delete", "delete", "Editor && !FindBar"),
        b!(
            "delete_word_left",
            DeleteWordLeft,
            "alt-backspace",
            "ctrl-backspace",
            "Editor && !FindBar"
        ),
        b!(
            "delete_word_right",
            DeleteWordRight,
            "alt-delete",
            "ctrl-delete",
            "Editor && !FindBar"
        ),
        b!(
            "delete_to_start",
            DeleteToStart,
            "cmd-backspace",
            "ctrl-shift-backspace",
            "Editor && !FindBar"
        ),
        b!("left", Left, "left", "left", "Editor && !FindBar"),
        b!("right", Right, "right", "right", "Editor && !FindBar"),
        b!("up", Up, "up", "up", "Editor && !FindBar"),
        b!("down", Down, "down", "down", "Editor && !FindBar"),
        b!(
            "select_left",
            SelectLeft,
            "shift-left",
            "shift-left",
            "Editor && !FindBar"
        ),
        b!(
            "select_right",
            SelectRight,
            "shift-right",
            "shift-right",
            "Editor && !FindBar"
        ),
        b!(
            "select_up",
            SelectUp,
            "shift-up",
            "shift-up",
            "Editor && !FindBar"
        ),
        b!(
            "select_down",
            SelectDown,
            "shift-down",
            "shift-down",
            "Editor && !FindBar"
        ),
        b!(
            "word_left",
            WordLeft,
            "alt-left",
            "ctrl-left",
            "Editor && !FindBar"
        ),
        b!(
            "word_right",
            WordRight,
            "alt-right",
            "ctrl-right",
            "Editor && !FindBar"
        ),
        b!(
            "select_word_left",
            SelectWordLeft,
            "alt-shift-left",
            "ctrl-shift-left",
            "Editor && !FindBar"
        ),
        b!(
            "select_word_right",
            SelectWordRight,
            "alt-shift-right",
            "ctrl-shift-right",
            "Editor && !FindBar"
        ),
        b!("home", Home, "cmd-left", "home", "Editor && !FindBar"),
        b!("end", End, "cmd-right", "end", "Editor && !FindBar"),
        b!("home_alt", Home, "home", "home", "Editor && !FindBar"),
        b!("end_alt", End, "end", "end", "Editor && !FindBar"),
        b!(
            "select_home",
            SelectHome,
            "cmd-shift-left",
            "shift-home",
            "Editor && !FindBar"
        ),
        b!(
            "select_end",
            SelectEnd,
            "cmd-shift-right",
            "shift-end",
            "Editor && !FindBar"
        ),
        b!(
            "doc_start",
            DocStart,
            "cmd-up",
            "ctrl-home",
            "Editor && !FindBar"
        ),
        b!(
            "doc_end",
            DocEnd,
            "cmd-down",
            "ctrl-end",
            "Editor && !FindBar"
        ),
        b!(
            "select_doc_start",
            SelectDocStart,
            "cmd-shift-up",
            "ctrl-shift-home",
            "Editor && !FindBar"
        ),
        b!(
            "select_doc_end",
            SelectDocEnd,
            "cmd-shift-down",
            "ctrl-shift-end",
            "Editor && !FindBar"
        ),
        b!("page_up", PageUp, "pageup", "pageup", "Editor && !FindBar"),
        b!(
            "page_down",
            PageDown,
            "pagedown",
            "pagedown",
            "Editor && !FindBar"
        ),
        b!(
            "select_page_up",
            SelectPageUp,
            "shift-pageup",
            "shift-pageup",
            "Editor && !FindBar"
        ),
        b!(
            "select_page_down",
            SelectPageDown,
            "shift-pagedown",
            "shift-pagedown",
            "Editor && !FindBar"
        ),
        b!(
            "newline",
            InsertNewline,
            "enter",
            "enter",
            "Editor && !FindBar"
        ),
        b!(
            "newline_shift",
            InsertNewline,
            "shift-enter",
            "shift-enter",
            "Editor && !FindBar"
        ),
        b!("indent", Indent, "tab", "tab", "Editor && !FindBar"),
        b!(
            "outdent",
            Outdent,
            "shift-tab",
            "shift-tab",
            "Editor && !FindBar"
        ),
        b!(
            "add_cursor_above",
            AddCursorAbove,
            "cmd-alt-up",
            "ctrl-alt-up",
            "Editor && !FindBar"
        ),
        b!(
            "add_cursor_below",
            AddCursorBelow,
            "cmd-alt-down",
            "ctrl-alt-down",
            "Editor && !FindBar"
        ),
        b!(
            "select_next_occurrence",
            SelectNextOccurrence,
            "cmd-d",
            "ctrl-d",
            "Editor && !FindBar"
        ),
        b!(
            "select_all_occurrences",
            SelectAllOccurrences,
            "cmd-shift-l",
            "ctrl-shift-l",
            "Editor && !FindBar"
        ),
        b!(
            "select_line",
            SelectLine,
            "cmd-l",
            "ctrl-l",
            "Editor && !FindBar"
        ),
        b!(
            "delete_line",
            DeleteLine,
            "cmd-shift-k",
            "ctrl-shift-k",
            "Editor && !FindBar"
        ),
        b!(
            "move_line_up",
            MoveLineUp,
            "alt-up",
            "alt-up",
            "Editor && !FindBar"
        ),
        b!(
            "move_line_down",
            MoveLineDown,
            "alt-down",
            "alt-down",
            "Editor && !FindBar"
        ),
        b!(
            "duplicate_line",
            DuplicateLine,
            "alt-shift-down",
            "alt-shift-down",
            "Editor && !FindBar"
        ),
        b!(
            "toggle_comment",
            ToggleComment,
            "cmd-/",
            "ctrl-/",
            "Editor && !FindBar"
        ),
        b!(
            "join_lines",
            JoinLines,
            "cmd-j",
            "ctrl-j",
            "Editor && !FindBar"
        ),
        b!("sort_lines", SortLines, "f9", "f9", "Editor && !FindBar"),
        b!(
            "upper_case",
            UpperCase,
            "cmd-k cmd-u",
            "ctrl-k ctrl-u",
            "Editor && !FindBar"
        ),
        b!(
            "lower_case",
            LowerCase,
            "cmd-k cmd-shift-u",
            "ctrl-k ctrl-shift-u",
            "Editor && !FindBar"
        ),
        b!(
            "bold",
            Bold,
            "cmd-shift-b",
            "ctrl-shift-b",
            "Editor && !FindBar"
        ),
        b!("italic", Italic, "cmd-i", "ctrl-i", "Editor && !FindBar"),
        b!(
            "inline_code",
            InlineCode,
            "cmd-`",
            "ctrl-`",
            "Editor && !FindBar"
        ),
        b!(
            "insert_link",
            InsertLink,
            "cmd-k cmd-l",
            "ctrl-k ctrl-l",
            "Editor && !FindBar"
        ),
        b!(
            "collapse_cursors",
            CollapseCursors,
            "escape",
            "escape",
            "Editor"
        ),
        // overlays and text fields (shared with Orbit)
        b!("dismiss", Dismiss, "escape", "escape", "Overlay"),
        b!("confirm", Confirm, "enter", "enter", "Overlay"),
        b!("select_next", SelectNext, "down", "down", "Overlay"),
        b!("select_previous", SelectPrevious, "up", "up", "Overlay"),
        b!("select_next_tab", SelectNext, "tab", "tab", "Palette"),
        b!(
            "select_previous_tab",
            SelectPrevious,
            "shift-tab",
            "shift-tab",
            "Palette"
        ),
        b!("focus_next_field", FocusNextField, "tab", "tab", "Dialog"),
        b!(
            "focus_previous_field",
            FocusPreviousField,
            "shift-tab",
            "shift-tab",
            "Dialog"
        ),
        b!(
            "select_next_ctrl",
            SelectNext,
            "ctrl-n",
            "ctrl-n",
            "Overlay"
        ),
        b!(
            "select_previous_ctrl",
            SelectPrevious,
            "ctrl-p",
            "ctrl-p",
            "Overlay"
        ),
        b!(
            "input_backspace",
            Backspace,
            "backspace",
            "backspace",
            "TextInput"
        ),
        b!("input_delete", Delete, "delete", "delete", "TextInput"),
        b!(
            "input_delete_word",
            DeleteWordLeft,
            "alt-backspace",
            "ctrl-backspace",
            "TextInput"
        ),
        b!(
            "input_delete_start",
            DeleteToStart,
            "cmd-backspace",
            "ctrl-shift-backspace",
            "TextInput"
        ),
        b!("input_left", Left, "left", "left", "TextInput"),
        b!("input_right", Right, "right", "right", "TextInput"),
        b!(
            "input_word_left",
            WordLeft,
            "alt-left",
            "ctrl-left",
            "TextInput"
        ),
        b!(
            "input_word_right",
            WordRight,
            "alt-right",
            "ctrl-right",
            "TextInput"
        ),
        b!(
            "input_select_left",
            SelectLeft,
            "shift-left",
            "shift-left",
            "TextInput"
        ),
        b!(
            "input_select_right",
            SelectRight,
            "shift-right",
            "shift-right",
            "TextInput"
        ),
        b!("input_home", Home, "cmd-left", "home", "TextInput"),
        b!("input_end", End, "cmd-right", "end", "TextInput"),
        b!(
            "input_select_all",
            SelectAll,
            "cmd-a",
            "ctrl-a",
            "TextInput"
        ),
        b!("input_copy", Copy, "cmd-c", "ctrl-c", "TextInput"),
        b!("input_paste", Paste, "cmd-v", "ctrl-v", "TextInput"),
        b!("input_cut", InputCut, "cmd-x", "ctrl-x", "TextInput"),
        b!(
            "input_select_word_left",
            InputSelectWordLeft,
            "alt-shift-left",
            "ctrl-shift-left",
            "TextInput"
        ),
        b!(
            "input_select_word_right",
            InputSelectWordRight,
            "alt-shift-right",
            "ctrl-shift-right",
            "TextInput"
        ),
        b!(
            "input_select_home",
            InputSelectHome,
            "cmd-shift-left",
            "shift-home",
            "TextInput"
        ),
        b!(
            "input_select_end",
            InputSelectEnd,
            "cmd-shift-right",
            "shift-end",
            "TextInput"
        ),
        // rendered views: scroll, copy a selection
        b!("render_up", Up, "up", "up", "Rendered && !FindBar"),
        b!("render_down", Down, "down", "down", "Rendered && !FindBar"),
        b!(
            "render_page_up",
            PageUp,
            "pageup",
            "pageup",
            "Rendered && !FindBar"
        ),
        b!(
            "render_page_down",
            PageDown,
            "pagedown",
            "pagedown",
            "Rendered && !FindBar"
        ),
        b!(
            "render_start",
            DocStart,
            "home",
            "home",
            "Rendered && !FindBar"
        ),
        b!("render_end", DocEnd, "end", "end", "Rendered && !FindBar"),
        b!(
            "render_start_alt",
            DocStart,
            "cmd-up",
            "ctrl-home",
            "Rendered && !FindBar"
        ),
        b!(
            "render_end_alt",
            DocEnd,
            "cmd-down",
            "ctrl-end",
            "Rendered && !FindBar"
        ),
        b!(
            "render_close_find",
            CollapseCursors,
            "escape",
            "escape",
            "Rendered"
        ),
        b!("render_copy", Copy, "cmd-c", "ctrl-c", "Rendered"),
        b!(
            "render_select_all",
            SelectAll,
            "cmd-a",
            "ctrl-a",
            "Rendered"
        ),
    ]
}

pub fn bind_keys(cx: &mut App, overrides: &BTreeMap<String, String>) {
    univrs_ui::keys::bind(cx, &defaults(), overrides);
}

/// Shortcut label for a named binding, respecting overrides.
pub fn shortcut_for(name: &str, overrides: &BTreeMap<String, String>) -> Option<String> {
    univrs_ui::keys::shortcut_for(&defaults(), name, overrides)
}
