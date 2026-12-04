//! Krira TV Desktop — Tauri v2 app.
//!
//! A Windows/Linux desktop port of the Krira TV Android app (v6.4.3).
//! Live events, channels, highlights and scores come from the
//! encrypted CDN feeds (`feeds.rs`); stream tokens resolve through the
//! chain in `resolve.rs` (local decrypt, tv_link pass/open, iptv and
//! securelive resolve); playback goes through the loopback proxy in
//! `hls.rs`, which holds resolved URLs server-side keyed by opaque
//! tokens so the frontend only ever sees `http://127.0.0.1:<port>/hls?token=…`.
//!
//! Resolved stream URLs never leave Rust memory and are never written
//! to disk, logs or errors. The disk cache holds decrypted feed JSON
//! only.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod feeds;
mod hls;
mod iptv;
mod resolve;

use feeds::ApiClient;
use hls::ProxyState;
use iptv::IptvCatalog;
use resolve::ResolverState;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Shared state: the API client, the loopback proxy, the resolver
/// state (device ids, tv_link pass, in-memory M3U/securelive caches)
/// and the app data dir used for the feed cache + device file.
pub struct AppState {
    pub api: ApiClient,
    pub proxy: Arc<ProxyState>,
    pub resolver: Mutex<ResolverState>,
    pub cache_dir: PathBuf,
    /// Imported-IPTV catalog cache (v0.3.3): playlist id ->
    /// (channels/movies/series, fetched unix). Memory only — channel
    /// lists contain stream URLs and are never written to disk.
    pub iptv_catalogs: std::sync::Mutex<HashMap<String, (IptvCatalog, u64)>>,
}

/// App data dir, mirroring what Tauri's `app_data_dir()` returns for
/// identifier `tv.krira.desktop` (computed here so the state can be
/// built before the app handle exists).
fn default_app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("tv.krira.desktop")
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Library/Application Support/tv.krira.desktop")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            PathBuf::from(xdg).join("tv.krira.desktop")
        } else {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(".local/share/tv.krira.desktop")
        }
    }
}

fn main() {
    let cache_dir = default_app_data_dir();
    let proxy = Arc::new(ProxyState::new());
    let proxy_for_setup = Arc::clone(&proxy);
    let resolver_state = resolve::load_device_state(&cache_dir);

    tauri::Builder::default()
        .manage(AppState {
            api: ApiClient::new(),
            proxy,
            resolver: Mutex::new(resolver_state),
            cache_dir,
            iptv_catalogs: std::sync::Mutex::new(HashMap::new()),
        })
        .setup(move |_app| {
            // Start the loopback proxy before the window is created, so
            // the renderer can play through it from the first paint.
            let proxy = Arc::clone(&proxy_for_setup);
            tauri::async_runtime::spawn(async move {
                match hls::start_proxy(proxy).await {
                    Ok(port) => println!("[krira] loopback proxy on 127.0.0.1:{port}"),
                    Err(e) => eprintln!("[krira] loopback proxy failed to start: {e}"),
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            feeds::get_live_events,
            feeds::get_channels,
            feeds::get_highlights,
            feeds::get_scores,
            feeds::get_config,
            feeds::refresh_feeds,
            feeds::app_version,
            resolve::resolve_stream,
            resolve::resolve_channel,
            resolve::resolve_highlight,
            iptv::iptv_list_playlists,
            iptv::iptv_add_m3u,
            iptv::iptv_add_m3u_text,
            iptv::iptv_add_xtream,
            iptv::iptv_delete_playlist,
            iptv::iptv_set_playlist_enabled,
            iptv::iptv_refresh_playlist,
            iptv::iptv_browse,
            iptv::iptv_series_episodes,
            iptv::iptv_epg,
            iptv::iptv_resolve_channel,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Krira TV");
}
