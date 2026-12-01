# Contributing

Moon is built in a private workspace alongside Orbit and Reach, which share its
interface kit, and published here as snapshots. Pull requests can't be merged
here, but bug reports and ideas are welcome as issues.

## Build

A current stable Rust toolchain. On macOS, Xcode with the Metal toolchain
(`xcodebuild -downloadComponent MetalToolchain`); on Windows, the Windows SDK.
The HTML preview on Windows uses the WebView2 runtime.

```sh
cargo run --locked --release -p moon
```

## Checks

```sh
cargo fmt --all --check
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

## Style

- The UI is deliberately compact. Keep new controls at the existing sizes, use
  sentence-case labels, and prefer one quiet affordance over several loud ones.
- Settings save to plain TOML and apply live; new settings should too.
- No network access, accounts or telemetry. Links open in the browser.

## Dev tools

| Variable | Effect |
|---|---|
| `MOON_CONFIG_DIR=<dir>` | Use a separate config folder. |

The README screenshots are made from the real app with the scripts in `apps/moon/scripts`.

## Building installers

```powershell
scripts\package.ps1                # → dist\Moon-<version>-windows-x64-setup.exe
```

`package.ps1` needs [Inno Setup 6](https://jrsoftware.org/isinfo.php) and [cargo-about](https://github.com/EmbarkStudios/cargo-about)
(`cargo install --locked cargo-about@0.9.3`), which writes the THIRD-PARTY-NOTICES.txt
each installer carries (see `about.toml`). It reads the
version from Moon's `Cargo.toml` and keeps your user folder's path out of the binaries.
