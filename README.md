<a href="https://loserlabs.dev/moon"><img src="apps/moon/assets/brand/card.webp" width="100%" alt="Moon: an editor that shows you the page while you write it. Windows, macOS." /></a>

<p align="center">
  <img alt="Status: alpha" src="https://img.shields.io/badge/status-alpha-A9C7C0?style=flat-square&labelColor=0A0B0D">
  <a href="https://github.com/giftedloser/moon/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/giftedloser/moon?style=flat-square&label=release&color=A9C7C0&labelColor=0A0B0D"></a>
  <img alt="Platform: Windows | macOS" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS-A9C7C0?style=flat-square&labelColor=0A0B0D">
  <a href="LICENSE"><img alt="License: PolyForm Shield" src="https://img.shields.io/badge/license-PolyForm%20Shield-A9C7C0?style=flat-square&labelColor=0A0B0D"></a>
  <a href="https://loserlabs.dev/moon"><img alt="loserlabs.dev/moon" src="https://img.shields.io/badge/site-loserlabs.dev%2Fmoon-A9C7C0?style=flat-square&labelColor=0A0B0D"></a>
</p>

<p align="center">Part of Univrs, with <a href="https://github.com/giftedloser/orbit">Orbit</a> and <a href="https://github.com/giftedloser/reach">Reach</a>.</p>

<p align="center"><img src="apps/moon/assets/screenshots/markdown-split.png" alt="Moon with Markdown source and its preview side by side"></p>

## Why Moon

Moon opens your documents the way Orbit opens a shell: as cards floating over
the theme's own picture. Write in the code view, read in the rendered one, or
keep both side by side and watch them scroll together. HTML renders in your
system's real browser engine, relative stylesheets, images and scripts
included. Everything else is one keystroke away and gone again once you've
used it.

**New here?** Open the command palette (Ctrl+Shift+P / ⌘⇧P) and pick **Take the
tour**: a short guided run on a made-up document, in a tab of its own.

## What it does

- **Code, render, or both.** Ctrl+E flips between them; Ctrl+\\ splits them,
  and the two halves scroll together.
- **Real HTML.** Pages render in WebView2 (Windows) or WKWebView (macOS), served
  from the document's own folder so relative assets just work. Unsaved edits
  render as you type. A page with no colours of its own takes the theme's,
  so it sits in its card like the rest of Moon; a page that sets any colour is
  shown exactly as written.
- **Native Markdown.** Headings, tables, task lists you can tick, footnotes,
  front matter and highlighted code, drawn by Moon itself: the backdrop shows
  through, and nothing runs at idle.
- **An editor that keeps up.** Any number of cursors, soft wrap, a minimap,
  bracket matching, find and replace with regex, and tree-sitter colour that
  follows your theme. A 30 MB file edits like a short one.
- **Pick up where you left off.** Moon restores open tabs and drafts when you
  reopen the app. Edited files retain their unsaved changes in Moon's recovery
  storage until you choose to save them.
- **Scratchpad.** Open it from the command palette to jot something down or
  paste text into a reusable draft.
- **The Univrs look.** The same controls and halftone rendering as Orbit and Reach. Moon starts
  in its own neutral dark theme. Moon Light gives it a near-white counterpart.
- **Private.** No account, no telemetry. Moon never touches the network; only an
  HTML page you open can, the way it would in a browser.

<p align="center"><img src="apps/moon/assets/screenshots/markdown-render.png" alt="Moon: the sidebar with pins and folders, a rendered Markdown page, and the outline"></p>

### In detail

**Documents.** `.md`, `.markdown`, `.html`, `.htm` and `.txt`. Files keep their
encoding (UTF-8, UTF-8 with BOM, UTF-16, Windows-1252) and line endings byte for
byte. Saves are atomic, and saving over a file that changed on disk asks first.
Open files are watched: a clean one reloads in place, an edited one is flagged.

**Scratchpad.** Open Scratchpad from the welcome screen or command palette and
paste or type as in a text file. Moon keeps it in its private recovery folder.
Use Save when you want a separate text file.

**Close and resume.** Moon reopens your tabs, split panes, window and unsaved work.
Closing Moon keeps a recovery copy. Your files change when you choose Save,
or when you explicitly turn on autosave.

**The menu** (☰ at the right end of the title bar, F10 or Alt). File, Edit,
View, Go and Help, with each command's shortcut. Right-click the title bar to
choose which buttons it shows, and a tab for that document's commands.

**The sidebar** (Ctrl+B). Pinned (drag to reorder), In Progress, Recent (in the
order you used them) and your folders, for documents or for text.
Removing anything only removes it from the sidebar.

**The palette** (Ctrl+Shift+P). Every command, every document, every theme
(previewed live as you move), and the current document's headings. Ctrl+P jumps
straight to documents; Ctrl+G to a line.

**Find, everywhere.** Ctrl+F finds in the code, in the rendered page (every match
highlighted) and inside an HTML page. Ctrl+Shift+F searches every document in
your folders and open tabs, unsaved edits included, with case, whole-word and
regex options. A result selects the exact match in the source. Ctrl+H opens
Replace in the editor, including from a preview. OneDrive files that aren't
on this machine stay offline.

**Line tools.** Sort (in natural order: 2 before 10), remove duplicates,
reverse, join, trim trailing whitespace, and upper, lower or title case. Each
is one undo step, on the selected lines or the whole document.

**Spell check** in Markdown and text, code and rendered page alike, with
Windows' own checker: your language, and your Windows dictionary. Code,
links, tags, fenced blocks, acronyms and words with digits are left alone.
Right-click a word for suggestions, Add to dictionary or Ignore. Off in
Settings, Editor.

**Right-click** the code or the rendered page for the clipboard, find,
Markdown marks, the line tools, export and print.

**File format.** Switch line endings (LF or CRLF) from the palette or the
status bar, or save as UTF-8.

**Save automatically** is a setting (Settings, Documents), off by default. It
writes files a second after you stop typing, never one that changed on disk.

**Drop** files or folders on the window to open them.

**The outline** (Ctrl+Alt+O). Every heading of a Markdown or HTML document, the
one you're reading marked.

**Side by side.** Split right or down starts a new document alongside the
current one. **Show the previous document beside** compares two existing
documents. At narrow widths the panes stack and return to their requested
direction as the window widens.

**Export and print.** Any document exports as one standalone HTML page in the
current theme's colours. **Print** is in the title bar and on Ctrl+Alt+P. HTML
prints (and saves PDFs) from its own engine; Markdown, text and code open in
your browser at its print dialog, dark on white with their pictures.

<p align="center"><img src="apps/moon/assets/screenshots/html-split.png" alt="An HTML page in split view: highlighted source beside the live page with its stylesheet, image and script"></p>

### Keys

| | Windows | macOS |
|---|---|---|
| Code ↔ render | Ctrl+E | ⌘E |
| Split code and render | Ctrl+\\ | ⌘\\ |
| Command palette | Ctrl+Shift+P | ⌘⇧P |
| Menu | F10 or Alt | F10 |
| Open a document by name | Ctrl+P | ⌘P |
| Sidebar | Ctrl+B | ⌘B |
| Outline | Ctrl+Alt+O | ⌘⌥O |
| New tab / new Markdown | Ctrl+T or Ctrl+N / Ctrl+Alt+N | ⌘T or ⌘N / ⌘⌥N |
| Open file / folder | Ctrl+O / Ctrl+Shift+O | ⌘O / ⌘⇧O |
| Save / save as | Ctrl+S / Ctrl+Shift+S | ⌘S / ⌘⇧S |
| Save all | Ctrl+Alt+S | ⌘⌥S |
| Find / replace | Ctrl+F / Ctrl+H | ⌘F / ⌘⌥F |
| Find in files | Ctrl+Shift+F | ⌘⇧F |
| Sort lines / join lines | F9 / Ctrl+J | F9 / ⌘J |
| Upper / lower case | Ctrl+K Ctrl+U / Ctrl+K Ctrl+Shift+U | ⌘K ⌘U / ⌘K ⌘⇧U |
| Next match | F3 or Enter | ⌘G |
| Add the next occurrence | Ctrl+D | ⌘D |
| Cursor above / below | Ctrl+Alt+↑ / ↓ | ⌘⌥↑ / ↓ |
| Move line | Alt+↑ / ↓ | ⌥↑ / ↓ |
| Settings / themes | Ctrl+, / Ctrl+Shift+, | ⌘, / ⌘⇧, |
| Split (again for a grid: right, then down, then right) | Ctrl+Shift+D | ⌘D outside a document |
| Split right / down | Ctrl+Alt+Shift+D / Ctrl+Alt+D | ⌘⌥D / ⌘⇧D |
| Move between panes | Alt+arrows, or Ctrl+Alt+] / [ | ⌘⌥arrows, or ⌘] / [ |
| Resize a pane | Alt+Shift+arrows (or drag a divider) | ⌘⌃arrows |

The window keys (splits, panes, tabs, themes, settings, zoom, full screen) are
Orbit's, so the two apps agree, and panes behave as Orbit's do: each split
opens a new document in a new pane, the grid comes back with the session, and
Ctrl+Shift+W closes a pane (its tab stays open). Inside a document Alt+Up,
Alt+Down and Alt+Shift+Down keep moving and duplicating lines, as editors do;
Ctrl+Alt+] and [ move between panes from anywhere. Editing keys stay the usual editor ones (Ctrl+C,
Ctrl+V, Ctrl+F, Ctrl+W): Orbit adds Shift to those only because a shell needs
the plain Ctrl keys.

Every key can be changed in Settings, Keys (click a shortcut, press the new
keys) or in `settings.toml` under `[keybindings]`, by name. Changes reach HTML
pages too.

## Themes

Moon and Moon Light pair neutral dark and light surfaces with a lunar teal
accent and an earthrise over cratered ground in the family's halftone style. Every built-in
theme is here too, and **Import…** in Settings → Themes adds Ghostty, iTerm2 and
Alacritty schemes, including their code colours, to Moon's own themes folder.

<p align="center"><img src="apps/moon/assets/screenshots/markdown-code-light.png" width="49%" alt="Markdown source in Moon Light"> <img src="apps/moon/assets/screenshots/text-reading.png" width="49%" alt="A text file's reading view in Moon Light"></p>

## Install

The Windows installer is on the [Releases page](https://github.com/giftedloser/moon/releases).

## Build from source

```sh
cargo build --release -p moon
target/release/moon-app            # or: moon-app path/to/notes.md
```

What ships is the `dist` profile (release with whole-program LTO: a little
smaller, faster frames, slower to build). The Windows installer (Inno Setup 6),
with file associations for every type Moon opens, packs it:

```sh
scripts\package.ps1 -Apps moon
```

## Under the hood

| | |
|---|---|
| [`moon-text`](apps/moon/text) | The text engine: rope buffer, multi-cursor edits, undo that groups typing, search, soft-wrap layout and byte-exact encodings. No UI. Checked by differential and invariant fuzz suites. |
| [`univrs-ui`](kit/ui) | The shared interface kit, used by Orbit, Moon and Reach: palette, controls, icons, text input, menus, dialogs, loaders and the dithered backdrops. |
| [`moon`](apps/moon/app) | The app: the editor element, tree-sitter highlighting, native Markdown rendering, the HTML engine host, the library and the window. |

Moon keeps its settings, library and unsaved work in `%APPDATA%\Moon`
(Windows) or `~/.config/moon`.

## Security

Moon was audited and hardened in November 2026:

1. HTML previews run in a strict sandbox: scripts in a page get no storage, can't read other files in its folder, and can't make network requests. Images, styles and scripts the page links from the web still load.
2. When a page needs more, the band above it offers **Trust this page**. A trusted page gets storage, the files in its own folder and the network, the way a browser would run it. Trust is per document, off by default, remembered, and the same switch turns it off.
3. Trusted or not, Moon only serves files from inside the document's folder, each document keeps its own origin so one page can't read another's files, and outside links open only after a real click.

Dependencies are audited weekly. Report a vulnerability privately through **Security → Report a vulnerability**.

## Roadmap

1. A simple File, Edit and Help menu behind the logo
2. Pinned notes on the left or right rail, including unsaved scratch notes, that stay put between launches
3. New files that match the type you're working in
4. Paste detection that offers to switch a plain text file to HTML, Markdown, SQL, PowerShell or cmd

## License

Moon is licensed under the [PolyForm Shield License 1.0.0](LICENSE).
You can use it, change it and share it for any purpose, at home or at work,
except to offer a product that competes with Moon or with anything else built on
it. Anyone you share it with must get the license and its Required Notice line
along with it. It comes with no warranty.

Geist, Geist Mono and Geist Serif by Vercel ([SIL Open Font License](kit/assets/fonts/OFL.txt)).
Icons from [Phosphor](https://phosphoricons.com) ([MIT](kit/assets/icons/LICENSE-phosphor)).
UI framework: [GPUI](https://www.gpui.rs) by Zed Industries.
