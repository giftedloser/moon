# Security

**Please don't open a public issue for a vulnerability.** Report it privately
through GitHub: **Security → Report a vulnerability** on this repository. You'll
get a reply within a few days, and credit if you'd like it.

Where things live, for context:

- Moon keeps its settings and draft recovery data in `%APPDATA%\Moon` or
  `~/.config/moon`.
- An HTML document can run scripts and make requests in the embedded WebView,
  like it would in a browser.

Only the latest version gets fixes.
