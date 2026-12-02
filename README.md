# Krira TV Desktop

Krira TV for Windows — a Tauri v2 port of the Krira TV Android app (v6.4.3).
Live events, live channels, highlights and scores in a desktop app.

## Build on Windows

```powershell
cd src-tauri
cargo tauri build
```

The installer (NSIS `.exe`) and MSI are produced under
`src-tauri/target/release/bundle/`.

A GitHub Actions workflow (`.github/workflows/build.yml`) also builds the
Windows installer automatically on `v*` tags or manual dispatch — add it via
the GitHub web UI if it is not present in the repo yet.

## Status (v0.1.0)

- Live events list, channels list and scores load.
- Live channel playback proven on a Linux VM (beIN Sports Xtra played real
  live video).
- Live-event DASH streams are **not** proven on the VM (the Linux WebKit
  player reports them unsupported) — they may work on Windows WebView2.
- Highlights playback freezes on the VM.
