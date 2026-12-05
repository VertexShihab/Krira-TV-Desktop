# VertexTV

VertexTV for Windows — live events, live channels, highlights and scores,
plus your own IPTV playlists (M3U + Xtream Codes), in a Tauri v2 desktop
app. Renamed from Krira TV Desktop in v0.4.0; saved IPTV playlists carry
over automatically on first launch.

**[Download the latest release](https://github.com/VertexShihab/VertexTV-Desktop/releases/latest)**
— Windows setup (.exe) / MSI.

## Screenshots

| Home (dark) | Channels (light) |
| --- | --- |
| ![Home — live events, dark theme](docs/screenshots/home-dark.jpg) | ![Channels — light theme](docs/screenshots/channels-light.jpg) |

| Channels (dark) | Player |
| --- | --- |
| ![Channels — dark theme](docs/screenshots/channels-dark.jpg) | ![Player — live match](docs/screenshots/player.jpg) |

| IPTV playlists | Highlights |
| --- | --- |
| ![IPTV — custom league playlists and M3U sources](docs/screenshots/iptv-dark.jpg) | ![Highlights — dark theme](docs/screenshots/highlights-dark.jpg) |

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
