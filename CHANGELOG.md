# Changelog

## 0.6.0 (2026-12-31)

### New

- New dithered backgrounds for every theme, each with a picture of its own. The earlier ones are still in Settings.
- New icons, drawn from the new backgrounds and clear at every size.
- Print, in the title bar and on Ctrl+Alt+P. Markdown, text and code open in your browser at its print dialog, dark on white, with the pictures beside the document. The button can be hidden in Settings > Layout.
- Moon's own scene can move: sunlight runs along the horizon. Motion is a setting, and only the window in front animates.
- Follow Windows switches between the light and dark themes you choose.
- A typeface setting for headings, and an accent picker with matched swatches.

### Better

- Tab size, the find and replace keys, drag scrolling and split view all behave as they should, and the outline keeps up with what you type.
- Settings, menus, tabs and frame spacing are the same across the family of apps.
- Text fields select, cut and scroll like the rest of Windows.

### Security

- A picture or link that names another machine's share is left out of printed and exported pages, as it already was in Moon's own view.

## 0.5.3 (2026-12-11)

- An icon that's on takes the theme's accent, with no shaded box behind it.
- A menu button (☰) at the right end of the title bar: File, Edit, View, Go and Help, with every command's shortcut beside it. F10 or Alt opens it from the keyboard.
- Save all (Ctrl+Alt+S) writes every open file with changes. A file that changed on disk asks first.
- Right-click a tab for that document's commands, and the title bar or any of its buttons to choose which ones show. The menu and Settings buttons are never both hidden.

## 0.5.2 (2026-12-10)

### Changed

- Ctrl+T opens a new tab, as in the rest of Univrs. Ctrl+N still does.
- Security: updated serde_json for RUSTSEC-2026-0650.

## 0.5.1 (2026-12-06)

### Fixed

- Pages and HTML animations that use storage, local files, canvas, WebGL or the network work again once you trust the page. When Moon blocks a page from storage, local files or the network, a band above it offers "Trust this page". Trust is per document, off by default, remembered across launches, and the same switch turns it off.

## 0.5.0 (2026-11-30)

### Security

Moon was audited and hardened.

- HTML previews run in a sandbox. Scripts in a page can't read other files in its folder or make network requests until you allow it for that document. Images, styles and scripts the page links from the web still load.
- Previews can't navigate away from the document or open new windows, and outside links open only after a real click.
- Moon serves only files from inside the document's folder, and only web file types.
- Dependencies updated, clearing the `url` (RUSTSEC-2026-0592) and `cookie` (RUSTSEC-2026-0594) advisories. Dependencies are now audited weekly.

### License

- Moon is now under the [PolyForm Shield License 1.0.0](LICENSE), replacing all rights reserved.
- The installer includes `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt`, which lists every open source component Moon ships with and its license, plus the Geist (OFL) and Phosphor (MIT) licenses.
- The installer's publisher is Marshall Jarvis (giftedloser).
