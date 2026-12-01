# Security

**Please don't open a public issue for a vulnerability.** Report it privately
through GitHub: **Security → Report a vulnerability** on this repository. You'll
get a reply within a few days, and credit if you'd like it.

Where things live, for context:

- Moon keeps its settings and draft recovery data in `%APPDATA%\Moon` or
  `~/.config/moon`.
- An HTML document can run scripts in the embedded WebView. It is sandboxed:
  its scripts can't read the files beside it, and can't make network requests
  unless you allow that for the document.

Only the latest version gets fixes.
