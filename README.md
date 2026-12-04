# VertexTV

VertexTV for Windows — live events, live channels, highlights and scores,
plus your own IPTV playlists (M3U + Xtream Codes), in a Tauri v2 desktop
app. Renamed from Krira TV Desktop in v0.4.0; saved IPTV playlists carry
over automatically on first launch.

## Build on Windows

```powershell
cd src-tauri
cargo tauri build
```

The installer (NSIS `.exe`) and MSI are produced under
`src-tauri/target/release/bundle/`, named after the product
(`VertexTV_<version>_x64-setup.exe`, `VertexTV_<version>_x64_en-US.msi`).

A GitHub Actions workflow also builds the Windows installer automatically
on `v*` tags or manual dispatch.

## Status

- Live events, channels, highlights and scores load from the backend feed.
- Live-event and channel playback proven on Windows (ClearKey DASH + HLS
  through a loopback proxy).
- IPTV section: import your own M3U / Xtream Codes playlists, browse
  channels, movies and series, with EPG now/next.
- Light and dark themes, favourites, preferred quality, player speed and
  aspect settings persist between launches.
