//! IPTV playlists (v0.3.3): user-imported M3U + Xtream Codes sources.
//!
//! Modelled on the iptvnator reference (`scratch-probe/IPTVNATOR-REFERENCE.md`,
//! MIT) — playlist/channel shapes, the Xtream `player_api.php` actions and
//! the `{server}/live/{u}/{p}/{id}.{ext}` URL patterns — adapted to this
//! app's Tauri + Rust + vanilla-JS stack. The Televizo form fields the
//! user asked for that iptvnator does NOT have (update interval, per-
//! playlist stream type, archive duration, "use default User-Agent",
//! "turn on playlist", "load EPG", "use all program guides") are stored
//! here as first-class playlist fields.
//!
//! Storage: playlist metadata + Xtream credentials live in
//! `vertex_iptv.json` in the app-data dir (same trust level as the
//! app's existing `vertex_device.json` — device ids + tv_link pass).
//! Before the v0.4.0 rename the file was `krira_iptv.json` under the
//! old app identifier; `main.rs` copies it across on first launch and
//! `load_playlists` still reads the legacy name as a fallback.
//! On first launch a free public playlist ("Free IPTV", the iptv-org
//! sports playlist) is seeded once so the IPTV section is not empty
//! for new users — see `ensure_free_iptv_seed`. It is an ordinary M3U
//! playlist afterwards (refresh / on-off / delete / browse / play).
//! Deleting it never auto-reseeds; the IPTV page offers a manual
//! "Restore Free IPTV" row while it is absent
//! (`iptv_restore_free_iptv`, matched by URL, not name).
//!
//! Playlists are editable (`iptv_update_m3u` / `iptv_update_xtream`):
//! the same forms as add, prefilled from the public view, re-validated
//! like add on a trial copy so a failed edit never corrupts the
//! stored playlist. The Xtream password field starts blank — blank
//! keeps the stored password, filled replaces it — because the stored
//! password never reaches the frontend in the first place.
//!
//! Channel lists are NEVER written to disk: they are fetched fresh on
//! open/refresh and kept only in the in-memory catalog cache in
//! `AppState` (the same rule as the feed M3U cache in `resolve.rs` —
//! channel lists contain stream URLs). Passwords are never logged and
//! never appear in an error message: network errors are sanitised
//! (`net_err`) because a reqwest error Display can embed the request
//! URL, which for Xtream carries the password in its query string.
//! The frontend never receives a password or a stream URL — playback
//! goes through `iptv_resolve_channel`, which registers a loopback
//! proxy session exactly like `resolve_channel` does.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use tauri::State;

use crate::feeds::now_secs;
use crate::hls::{self, StreamKind};

/// Default Xtream User-Agent (iptvnator's `XTREAM_CLIENT_USER_AGENT`):
/// panels behind a WAF challenge generic/browser UAs, so a per-playlist
/// override wins over the browser UA, and this VLC UA is the default.
pub const XTREAM_DEFAULT_UA: &str = "VLC/3.0.18 LibVLC/3.0.18";

const IPTV_FILE: &str = "vertex_iptv.json";
/// Pre-rename (v0.3.3 and earlier) playlist file name. Read as a
/// fallback when `vertex_iptv.json` is absent; never written.
const LEGACY_IPTV_FILE: &str = "krira_iptv.json";
/// Catalog cache TTL (seconds): a browse within an hour of a fetch
/// reuses the in-memory catalog instead of re-calling the API.
const CATALOG_TTL_SECS: u64 = 3600;

fn default_true() -> bool {
    true
}

pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

// ---------------------------------------------------------------------------
// Stored model
// ---------------------------------------------------------------------------

/// One saved playlist. `url` is the M3U URL (kind `m3u`) or the Xtream
/// server URL (kind `xtream`). `password` is stored in the app-data
/// file only — it is stripped by `to_public()` before anything
/// reaches the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptvPlaylist {
    pub id: String,
    /// "m3u" | "xtream".
    pub kind: String,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub use_default_ua: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_agent: String,
    /// "daily" | "3days" | "weekly" | "monthly" | "never".
    #[serde(default)]
    pub update_interval: String,
    #[serde(default = "default_true")]
    pub enable_channels: bool,
    #[serde(default = "default_true")]
    pub enable_movies: bool,
    #[serde(default = "default_true")]
    pub enable_series: bool,
    /// "ts" | "m3u8" — the extension used for Xtream live URLs.
    #[serde(default)]
    pub stream_type: String,
    /// "auto" | days ("1" | "3" | "7" | "14" | "30").
    #[serde(default)]
    pub archive_duration: String,
    #[serde(default = "default_true")]
    pub load_epg: bool,
    #[serde(default = "default_true")]
    pub use_all_guides: bool,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub movie_count: usize,
    #[serde(default)]
    pub series_count: usize,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default)]
    pub epg_urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_timezone: Option<String>,
    #[serde(default)]
    pub allowed_formats: Vec<String>,
}

/// The playlist as the frontend sees it: identical to the stored form
/// except the password is always empty (the frontend never needs it —
/// resolve happens server-side with the stored credentials).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptvPlaylistView {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub url: String,
    pub username: String,
    pub enabled: bool,
    pub use_default_ua: bool,
    pub user_agent: String,
    pub update_interval: String,
    pub enable_channels: bool,
    pub enable_movies: bool,
    pub enable_series: bool,
    pub stream_type: String,
    pub archive_duration: String,
    pub load_epg: bool,
    pub use_all_guides: bool,
    pub count: usize,
    pub movie_count: usize,
    pub series_count: usize,
    pub updated_at: u64,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub status: Option<String>,
    pub epg_urls: Vec<String>,
    pub server_timezone: Option<String>,
    pub allowed_formats: Vec<String>,
    /// True when this playlist is the seeded Free IPTV one, matched
    /// by URL (see `is_free_iptv_playlist`) so a user-renamed copy
    /// still counts. The frontend uses it only to decide whether the
    /// "Restore Free IPTV" row shows; computed here so the URL and
    /// its normalisation live in one place.
    #[serde(default)]
    pub is_free_iptv: bool,
}

impl IptvPlaylist {
    pub fn to_public(&self) -> IptvPlaylistView {
        IptvPlaylistView {
            id: self.id.clone(),
            kind: self.kind.clone(),
            title: self.title.clone(),
            url: self.url.clone(),
            username: self.username.clone(),
            enabled: self.enabled,
            use_default_ua: self.use_default_ua,
            user_agent: self.user_agent.clone(),
            update_interval: self.update_interval.clone(),
            enable_channels: self.enable_channels,
            enable_movies: self.enable_movies,
            enable_series: self.enable_series,
            stream_type: self.stream_type.clone(),
            archive_duration: self.archive_duration.clone(),
            load_epg: self.load_epg,
            use_all_guides: self.use_all_guides,
            count: self.count,
            movie_count: self.movie_count,
            series_count: self.series_count,
            updated_at: self.updated_at,
            created_at: self.created_at,
            expires_at: self.expires_at,
            status: self.status.clone(),
            epg_urls: self.epg_urls.clone(),
            server_timezone: self.server_timezone.clone(),
            allowed_formats: self.allowed_formats.clone(),
            is_free_iptv: is_free_iptv_playlist(self),
        }
    }
}

/// One channel / movie / series item, in-memory only (never on disk).
/// `url` is the direct stream URL for M3U entries; for Xtream entries
/// it is empty and the URL is built at resolve time from `stream_id`
/// + the playlist's stream type (or `direct_source` when set).
#[derive(Debug, Clone)]
pub struct IptvChannel {
    pub id: String,
    pub name: String,
    pub logo: String,
    pub group: String,
    pub url: String,
    pub user_agent: String,
    pub referrer: String,
    pub stream_id: Option<i64>,
    pub epg_id: String,
    pub container_ext: String,
    pub direct_source: String,
    /// "live" | "movie" | "series".
    pub kind: String,
}

/// The frontend's view of one item: no stream URL (resolve is
/// server-side), just identity + display fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptvChannelView {
    pub id: String,
    pub name: String,
    pub logo: String,
    pub group: String,
    pub epg_id: String,
    pub kind: String,
}

/// One EPG programme (Xtream `get_short_epg`): now/next for a channel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpgProgram {
    pub title: String,
    pub description: String,
    pub start: String,
    pub end: String,
    pub start_timestamp: i64,
    pub end_timestamp: i64,
}

/// One series episode (from `get_series_info`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesEpisode {
    pub id: String,
    pub title: String,
    pub season: i64,
    pub episode: i64,
    pub container_ext: String,
}

/// A playlist's whole fetched catalog (in-memory cache only).
#[derive(Debug, Clone, Default)]
pub struct IptvCatalog {
    pub channels: Vec<IptvChannel>,
    pub movies: Vec<IptvChannel>,
    pub series: Vec<IptvChannel>,
}

// ---------------------------------------------------------------------------
// Storage (playlists only — channels stay in memory)
// ---------------------------------------------------------------------------

pub fn iptv_file(cache_dir: &Path) -> std::path::PathBuf {
    cache_dir.join(IPTV_FILE)
}

pub fn load_playlists(cache_dir: &Path) -> Vec<IptvPlaylist> {
    // Current name first; the pre-rename name is a read-only fallback
    // (main.rs normally copies it across on first launch, but a legacy
    // file dropped into the new app-data dir by hand still loads).
    let text = std::fs::read_to_string(iptv_file(cache_dir))
        .or_else(|_| std::fs::read_to_string(cache_dir.join(LEGACY_IPTV_FILE)));
    text.ok()
        .and_then(|t| serde_json::from_str::<Vec<IptvPlaylist>>(&t).ok())
        .unwrap_or_default()
}

pub fn save_playlists(cache_dir: &Path, playlists: &[IptvPlaylist]) {
    if std::fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    let _ = std::fs::write(
        iptv_file(cache_dir),
        serde_json::to_string(playlists).unwrap_or_default(),
    );
}

// ---------------------------------------------------------------------------
// Free IPTV seed (first launch only)
// ---------------------------------------------------------------------------

/// The seeded playlist's name. No UI special-casing anywhere: it is
/// listed, refreshed, browsed, played and deleted like any other M3U
/// playlist.
pub const FREE_IPTV_TITLE: &str = "Free IPTV";
/// iptv-org's public sports playlist (github.com/iptv-org/iptv,
/// published in its PLAYLISTS.md). Chosen over the full index.m3u
/// (measured 2026-12-04: ~11,466 channels / 2.64 MB / 192 groups vs
/// ~523 channels / 134 KB here): this is a sports app, the small file
/// seeds and refreshes fast even on a slow connection, and the
/// channel browser stays browsable (the index's biggest group alone
/// renders ~2,700 cards). The `#EXTM3U` header's XMLTV URL is stored
/// in `epg_urls` on first fetch, like any M3U playlist.
const FREE_IPTV_URL: &str = "https://iptv-org.github.io/iptv/categories/sports.m3u";
/// Seed-once flag, a sidecar next to `vertex_iptv.json` rather than a
/// wrapper around it: the playlist file keeps its bare-array format,
/// so existing files (and older app versions) read it unchanged, and
/// the flag survives the user deleting every playlist. Existence is
/// what counts — a corrupt flag file still means "already seeded",
/// never a surprise re-seed.
const SEED_FILE: &str = "vertex_iptv_seed.json";

/// What `ensure_free_iptv_seed` decided to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeedAction {
    /// Fresh install: the Free IPTV playlist was added.
    Seed,
    /// Not a fresh install: only the seeded flag was recorded.
    MarkOnly,
    /// Flag already present: nothing to do, ever again.
    Nothing,
}

/// Pure seed decision. Seeding happens only for a genuinely fresh
/// install: no flag, no playlists, and no prior playlist state file.
/// Every other no-flag state just records the flag — an upgraded user
/// with playlists must not get a surprise extra one, and a user who
/// deleted all their playlists before this feature existed (state
/// file present, list empty) must not be re-seeded either; both are
/// distinguishable from fresh because a state file exists. A user
/// who never touched IPTV before upgrading has no state file and is
/// seeded, which is the point of the feature.
fn seed_decision(flag_set: bool, playlist_count: usize, had_prior_state: bool) -> SeedAction {
    if flag_set {
        SeedAction::Nothing
    } else if playlist_count == 0 && !had_prior_state {
        SeedAction::Seed
    } else {
        SeedAction::MarkOnly
    }
}

/// The seeded playlist, field-for-field like `iptv_add_m3u` creates
/// (weekly update instead of the M3U daily default: the list is
/// small and upstream churn is low, so opening IPTV usually does not
/// wait on a re-fetch; manual Refresh is always there).
/// `updated_at: 0` + `count: 0` means "never fetched": the first
/// playlist-list open auto-refreshes it (`refresh_due`), which fills
/// the channel count and the header EPG URLs. If that fetch fails
/// (offline first launch) the entry simply stays at 0 channels until
/// a later open/refresh succeeds — no retry loop, no crash.
fn free_iptv_playlist(now: u64) -> IptvPlaylist {
    IptvPlaylist {
        id: new_uuid(),
        kind: "m3u".to_string(),
        title: FREE_IPTV_TITLE.to_string(),
        url: FREE_IPTV_URL.to_string(),
        username: String::new(),
        password: String::new(),
        enabled: true,
        use_default_ua: true,
        user_agent: String::new(),
        update_interval: "weekly".to_string(),
        enable_channels: true,
        enable_movies: false,
        enable_series: false,
        stream_type: "m3u8".to_string(),
        archive_duration: "auto".to_string(),
        load_epg: true,
        use_all_guides: true,
        count: 0,
        movie_count: 0,
        series_count: 0,
        updated_at: 0,
        created_at: now,
        expires_at: None,
        status: None,
        epg_urls: Vec::new(),
        server_timezone: None,
        allowed_formats: Vec::new(),
    }
}

fn write_seed_flag(cache_dir: &Path, now: u64) {
    if std::fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    let _ = std::fs::write(
        cache_dir.join(SEED_FILE),
        format!("{{\"free_iptv_seeded\":true,\"seeded_at\":{now}}}"),
    );
}

/// Seed the Free IPTV playlist exactly once, at startup (called from
/// `main` after the legacy-state migration). `had_prior_state` is
/// main's pre-migration check (a current or legacy-sibling playlist
/// file existed); a playlist file in this dir — current or legacy
/// name, even empty or corrupt — also counts as prior state, so an
/// existing user's file is never overwritten by a seed. The playlist
/// is saved before the flag: a crash in between leaves a state file
/// behind, which the next launch reads as prior state and only marks
/// the flag — no duplicate either way.
pub(crate) fn ensure_free_iptv_seed(cache_dir: &Path, had_prior_state: bool) -> SeedAction {
    if cache_dir.join(SEED_FILE).exists() {
        return SeedAction::Nothing;
    }
    let prior = had_prior_state
        || iptv_file(cache_dir).exists()
        || cache_dir.join(LEGACY_IPTV_FILE).exists();
    let playlists = load_playlists(cache_dir);
    match seed_decision(false, playlists.len(), prior) {
        SeedAction::Seed => {
            save_playlists(cache_dir, &[free_iptv_playlist(now_secs())]);
            if !iptv_file(cache_dir).exists() {
                // Save failed (unwritable app-data): leave the flag
                // unset so a later launch can try again.
                return SeedAction::Nothing;
            }
            write_seed_flag(cache_dir, now_secs());
            SeedAction::Seed
        }
        SeedAction::MarkOnly => {
            write_seed_flag(cache_dir, now_secs());
            SeedAction::MarkOnly
        }
        SeedAction::Nothing => SeedAction::Nothing,
    }
}

/// Normalise a playlist URL for identity comparison (only used to
/// recognise the seeded Free IPTV playlist, never for fetching).
/// Trimmed; scheme and host lowercased (both case-insensitive); a
/// default port (`:443` https, `:80` http) dropped; trailing `/`s
/// on the path stripped; any `#fragment` dropped. The path and
/// query keep their case (paths are case-sensitive), and http vs
/// https stay distinct — a manually added http copy is a different
/// entry the user chose, so restore still offers the https one.
fn normalize_playlist_url(raw: &str) -> String {
    let s = raw.trim();
    let s = s.split('#').next().unwrap_or(s);
    let Some((scheme, rest)) = s.split_once("://") else {
        return s.trim_end_matches('/').to_string();
    };
    let scheme = scheme.to_ascii_lowercase();
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path_query) = rest.split_at(authority_end);
    let mut authority = authority.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "https" => Some(":443"),
        "http" => Some(":80"),
        _ => None,
    };
    if let Some(port) = default_port {
        if let Some(stripped) = authority.strip_suffix(port) {
            authority = stripped.to_string();
        }
    }
    let (path, query) = match path_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_query, None),
    };
    let path = path.trim_end_matches('/');
    match query {
        Some(q) => format!("{scheme}://{authority}{path}?{q}"),
        None => format!("{scheme}://{authority}{path}"),
    }
}

/// Is this playlist the seeded Free IPTV one? Matched by normalised
/// URL on an M3U playlist — never by name, so renaming it (or
/// re-adding the same URL under another name) still counts as
/// present and restore never duplicates it, while a playlist merely
/// *named* "Free IPTV" with a different URL does not block restore.
fn is_free_iptv_playlist(pl: &IptvPlaylist) -> bool {
    pl.kind == "m3u" && normalize_playlist_url(&pl.url) == normalize_playlist_url(FREE_IPTV_URL)
}

/// The existing Free IPTV playlist, if any (see above).
fn find_free_iptv(playlists: &[IptvPlaylist]) -> Option<&IptvPlaylist> {
    playlists.iter().find(|pl| is_free_iptv_playlist(pl))
}

/// Seconds for an update-interval value; `None` = never auto-refresh.
pub fn update_interval_secs(interval: &str) -> Option<u64> {
    match interval {
        "daily" => Some(86_400),
        "3days" => Some(3 * 86_400),
        "weekly" => Some(7 * 86_400),
        "monthly" => Some(30 * 86_400),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// Sanitise a network error for display: reqwest's error Display can
/// embed the request URL, and Xtream URLs carry the password in the
/// query string — so the message is reduced to the status (when
/// known) and never includes the URL or the underlying text.
fn net_err(e: &reqwest::Error) -> String {
    if let Some(status) = e.status() {
        format!("request failed (HTTP {status})")
    } else if e.is_timeout() {
        "request timed out".to_string()
    } else if e.is_connect() {
        "could not reach the server".to_string()
    } else {
        "request failed".to_string()
    }
}

/// Normalise an Xtream server address (iptvnator
/// `normalizeXtreamServerUrl`): trim, default to http:// when no
/// scheme is given, strip a trailing `/`, strip a trailing
/// `/player_api.php` | `/panel_api.php` | `/get.php` so the client can
/// safely append `/player_api.php`. Provider subpaths are preserved.
pub fn normalize_xtream_server(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }
    let lower = s.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        s = format!("http://{s}");
    }
    loop {
        let trimmed = s.trim_end_matches('/');
        let low = trimmed.to_ascii_lowercase();
        let mut cut = None;
        for suffix in ["/player_api.php", "/panel_api.php", "/get.php"] {
            if low.ends_with(suffix) {
                cut = Some(trimmed.len() - suffix.len());
                break;
            }
        }
        match cut {
            Some(n) => s = trimmed[..n].to_string(),
            None => {
                s = trimmed.to_string();
                break;
            }
        }
    }
    s
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// One Xtream API URL: `GET {server}/player_api.php?action=…&username=…&password=…`
/// plus optional extra `key=value` params (already encoded by the caller).
pub fn xtream_api_url(server: &str, action: &str, username: &str, password: &str) -> String {
    format!(
        "{server}/player_api.php?action={action}&username={}&password={}",
        enc(username),
        enc(password)
    )
}

/// The live-stream format for a playlist (iptvnator's `auto` rule):
/// `auto` → `m3u8` when the panel advertises it, else `ts` when
/// advertised, else the first advertised format, else `m3u8`. A manual
/// `ts`/`m3u8` is honoured when advertised and falls back to the first
/// advertised format when the panel disallows it.
pub fn resolve_xtream_format(allowed: &[String], wanted: &str) -> String {
    let has = |f: &str| allowed.iter().any(|a| a.eq_ignore_ascii_case(f));
    let wanted = wanted.to_ascii_lowercase();
    if wanted == "auto" || wanted.is_empty() {
        if has("m3u8") {
            return "m3u8".to_string();
        }
        if has("ts") {
            return "ts".to_string();
        }
        if let Some(first) = allowed.first() {
            return first.to_ascii_lowercase();
        }
        return "m3u8".to_string();
    }
    if wanted == "ts" || wanted == "m3u8" {
        if has(&wanted) {
            return wanted;
        }
        if let Some(first) = allowed.first() {
            return first.to_ascii_lowercase();
        }
        return wanted;
    }
    wanted
}

/// Live stream URL: `{server}/live/{u}/{p}/{id}.{format}`.
pub fn xtream_live_url(
    server: &str,
    username: &str,
    password: &str,
    stream_id: i64,
    format: &str,
) -> String {
    format!(
        "{server}/live/{}/{}/{stream_id}.{format}",
        enc(username),
        enc(password)
    )
}

/// VOD URL: `{server}/movie/{u}/{p}/{id}.{containerExtension}`.
pub fn xtream_movie_url(
    server: &str,
    username: &str,
    password: &str,
    stream_id: i64,
    ext: &str,
) -> String {
    let ext = if ext.is_empty() { "mp4" } else { ext };
    format!(
        "{server}/movie/{}/{}/{stream_id}.{ext}",
        enc(username),
        enc(password)
    )
}

/// Series episode URL: `{server}/series/{u}/{p}/{episode_id}.{ext}`.
pub fn xtream_series_url(
    server: &str,
    username: &str,
    password: &str,
    episode_id: i64,
    ext: &str,
) -> String {
    let ext = if ext.is_empty() { "mp4" } else { ext };
    format!(
        "{server}/series/{}/{}/{episode_id}.{ext}",
        enc(username),
        enc(password)
    )
}

/// Xtream account info (from `get_account_info`).
#[derive(Debug, Clone, Default)]
pub struct XtreamAccount {
    pub auth: bool,
    pub status: String,
    pub exp_date: Option<u64>,
    /// Parsed for completeness (the panel echoes the login name);
    /// the app never displays it.
    #[allow(dead_code)]
    pub username: String,
    pub allowed_formats: Vec<String>,
    pub timezone: String,
    /// Parsed for completeness (reported but not enforced client-side,
    /// per iptvnator); the app never displays it.
    #[allow(dead_code)]
    pub max_connections: String,
}

fn json_i64(v: &serde_json::Value) -> Option<i64> {
    match v {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn json_bool(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        serde_json::Value::String(s) => s.trim() != "0" && !s.trim().is_empty(),
        _ => false,
    }
}

/// Parse a `get_account_info` body. `exp_date` is unix seconds as a
/// string or a number; 0 / missing / invalid = no expiry.
pub fn parse_xtream_account(body: &str) -> Result<XtreamAccount, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid Xtream response".to_string())?;
    let user = value
        .get("user_info")
        .ok_or_else(|| "server response has no user_info — check the server address".to_string())?;
    let server = value.get("server_info");
    let exp_raw = user.get("exp_date").and_then(json_i64).unwrap_or(0);
    let exp_date = if exp_raw > 0 {
        Some(exp_raw as u64)
    } else {
        None
    };
    let allowed_formats = user
        .get("allowed_output_formats")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    Ok(XtreamAccount {
        auth: user.get("auth").map(json_bool).unwrap_or(false),
        status: user
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        exp_date,
        username: user
            .get("username")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        allowed_formats,
        timezone: server
            .and_then(|s| s.get("timezone"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        max_connections: user
            .get("max_connections")
            .map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default(),
    })
}

/// Account status (iptvnator `resolveXtreamPortalStatus`): auth 0 →
/// `inactive`; a past positive `exp_date` → `expired` even when the
/// status text says active; otherwise the status text, lower-cased
/// (`active` when the panel says so, `unknown` when it says nothing).
pub fn xtream_account_status(acct: &XtreamAccount, now: u64) -> String {
    if !acct.auth {
        return "inactive".to_string();
    }
    if let Some(exp) = acct.exp_date {
        if exp < now {
            return "expired".to_string();
        }
    }
    let s = acct.status.trim().to_ascii_lowercase();
    if s.is_empty() {
        "active".to_string()
    } else {
        s
    }
}

fn cat_name(categories: &HashMap<String, String>, id: &serde_json::Value) -> String {
    let key = match id {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    categories.get(&key).cloned().unwrap_or_default()
}

/// Parse an Xtream categories response (`get_*_categories`) into
/// (category_id, category_name) pairs. A non-array response is an
/// error — only a real empty array proves an empty catalog.
pub fn parse_xtream_categories(body: &str) -> Result<Vec<(String, String)>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid catalog".to_string())?;
    let arr = value
        .as_array()
        .ok_or_else(|| "server did not return a valid catalog".to_string())?;
    Ok(arr
        .iter()
        .filter_map(|c| {
            let id = match c.get("category_id") {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(serde_json::Value::Number(n)) => n.to_string(),
                _ => return None,
            };
            let name = c
                .get("category_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Some((id, name))
        })
        .collect())
}

fn stream_id_of(v: &serde_json::Value) -> Option<i64> {
    v.get("stream_id").and_then(json_i64)
}

/// Parse an Xtream live-streams response (`get_live_streams`) into
/// channels, grouped by category name. `direct_source` (an absolute
/// URL) is kept verbatim for resolve, per iptvnator.
pub fn parse_xtream_live(
    body: &str,
    categories: &HashMap<String, String>,
) -> Result<Vec<IptvChannel>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid catalog".to_string())?;
    let arr = value
        .as_array()
        .ok_or_else(|| "server did not return a valid catalog".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let Some(sid) = stream_id_of(item) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        let group = item
            .get("category_id")
            .map(|c| cat_name(categories, c))
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| "All".to_string());
        out.push(IptvChannel {
            id: format!("live-{sid}"),
            name,
            logo: item
                .get("stream_icon")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            group,
            url: String::new(),
            user_agent: String::new(),
            referrer: String::new(),
            stream_id: Some(sid),
            epg_id: item
                .get("epg_channel_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            container_ext: String::new(),
            direct_source: item
                .get("direct_source")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            kind: "live".to_string(),
        });
    }
    Ok(out)
}

/// Parse an Xtream VOD response (`get_vod_streams`) into movies.
pub fn parse_xtream_vod(
    body: &str,
    categories: &HashMap<String, String>,
) -> Result<Vec<IptvChannel>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid catalog".to_string())?;
    let arr = value
        .as_array()
        .ok_or_else(|| "server did not return a valid catalog".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let Some(sid) = stream_id_of(item) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        let group = item
            .get("category_id")
            .map(|c| cat_name(categories, c))
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| "Movies".to_string());
        out.push(IptvChannel {
            id: format!("movie-{sid}"),
            name,
            logo: item
                .get("stream_icon")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            group,
            url: String::new(),
            user_agent: String::new(),
            referrer: String::new(),
            stream_id: Some(sid),
            epg_id: String::new(),
            container_ext: item
                .get("container_extension")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            direct_source: item
                .get("direct_source")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            kind: "movie".to_string(),
        });
    }
    Ok(out)
}

/// Parse an Xtream series response (`get_series`) into series rows.
/// Episodes come from `get_series_info` at play time, not here.
pub fn parse_xtream_series(
    body: &str,
    categories: &HashMap<String, String>,
) -> Result<Vec<IptvChannel>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid catalog".to_string())?;
    let arr = value
        .as_array()
        .ok_or_else(|| "server did not return a valid catalog".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let Some(sid) = item.get("series_id").and_then(json_i64) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        let group = item
            .get("category_id")
            .map(|c| cat_name(categories, c))
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| "Series".to_string());
        out.push(IptvChannel {
            id: format!("series-{sid}"),
            name,
            logo: item
                .get("cover")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            group,
            url: String::new(),
            user_agent: String::new(),
            referrer: String::new(),
            stream_id: Some(sid),
            epg_id: String::new(),
            container_ext: String::new(),
            direct_source: String::new(),
            kind: "series".to_string(),
        });
    }
    Ok(out)
}

/// Parse a `get_series_info` body into playable episodes
/// (`seasons[].episodes[]` → id, title, season/episode, ext).
pub fn parse_series_episodes(body: &str) -> Result<Vec<SeriesEpisode>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid series".to_string())?;
    let mut out = Vec::new();
    if let Some(seasons) = value.get("seasons").and_then(|v| v.as_array()) {
        for season in seasons {
            let season_no = season.get("season_number").and_then(json_i64).unwrap_or(0);
            if let Some(eps) = season.get("episodes").and_then(|v| v.as_array()) {
                for ep in eps {
                    let Some(id) = ep.get("id").and_then(json_i64) else {
                        continue;
                    };
                    let title = ep
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let ep_no = ep.get("episode_num").and_then(json_i64).unwrap_or(0);
                    out.push(SeriesEpisode {
                        id: format!("ep-{id}"),
                        title: if title.is_empty() {
                            format!("Episode {ep_no}")
                        } else {
                            title
                        },
                        season: season_no,
                        episode: ep_no,
                        container_ext: ep
                            .get("container_extension")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    });
                }
            }
        }
    }
    // Flat `episodes` map form (some panels): {"episodes": {"1": [...]}}.
    if out.is_empty() {
        if let Some(eps) = value.get("episodes").and_then(|v| v.as_object()) {
            for (season_key, list) in eps {
                let season_no = season_key.parse::<i64>().unwrap_or(0);
                if let Some(list) = list.as_array() {
                    for ep in list {
                        let Some(id) = ep.get("id").and_then(json_i64) else {
                            continue;
                        };
                        out.push(SeriesEpisode {
                            id: format!("ep-{id}"),
                            title: ep
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            season: season_no,
                            episode: ep.get("episode_num").and_then(json_i64).unwrap_or(0),
                            container_ext: ep
                                .get("container_extension")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                        });
                    }
                }
            }
        }
    }
    out.sort_by_key(|e| (e.season, e.episode));
    Ok(out)
}

/// Base64-decode an EPG title/description when it is base64, else
/// return the raw text (some panels send plain text).
fn epg_text(raw: &str) -> String {
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if !clean.is_empty()
        && clean.len().is_multiple_of(4)
        && clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=')
    {
        if let Ok(bytes) = B64.decode(clean.as_bytes()) {
            if let Ok(s) = String::from_utf8(bytes) {
                if !s.trim().is_empty() {
                    return s;
                }
            }
        }
    }
    raw.to_string()
}

/// Parse a `get_short_epg` body (`{"epg_listings": [...]}`) into
/// programmes, sorted by start time.
pub fn parse_short_epg(body: &str) -> Result<Vec<EpgProgram>, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "server did not return a valid guide".to_string())?;
    let arr = value
        .get("epg_listings")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<EpgProgram> = arr
        .iter()
        .map(|p| EpgProgram {
            title: p
                .get("title")
                .and_then(|v| v.as_str())
                .map(epg_text)
                .unwrap_or_default(),
            description: p
                .get("description")
                .and_then(|v| v.as_str())
                .map(epg_text)
                .unwrap_or_default(),
            start: p
                .get("start")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            end: p
                .get("end")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            start_timestamp: p.get("start_timestamp").and_then(json_i64).unwrap_or(0),
            end_timestamp: p.get("end_timestamp").and_then(json_i64).unwrap_or(0),
        })
        .filter(|p| !p.title.is_empty())
        .collect();
    out.sort_by_key(|p| p.start_timestamp);
    Ok(out)
}

// ---------------------------------------------------------------------------
// M3U parsing (playlist-level; richer than resolve.rs parse_m3u)
// ---------------------------------------------------------------------------

fn m3u_attr(line: &str, key: &str) -> String {
    let needle = format!("{key}=\"");
    let Some(start) = line.find(&needle) else {
        return String::new();
    };
    let rest = &line[start + needle.len()..];
    match rest.find('"') {
        Some(end) => rest[..end].to_string(),
        None => String::new(),
    }
}

/// Split a stream URL at the first `|` (iptvnator pipe params):
/// returns (clean URL, user-agent, referer). A `|` with no
/// recognised param is treated as data and kept in the URL.
fn split_pipe_params(url: &str) -> (String, String, String) {
    let Some((head, tail)) = url.split_once('|') else {
        return (url.to_string(), String::new(), String::new());
    };
    let mut ua = String::new();
    let mut referer = String::new();
    let mut known = false;
    for part in tail.split('&') {
        if let Some((k, v)) = part.split_once('=') {
            match k.trim().to_ascii_lowercase().as_str() {
                "user-agent" => {
                    ua = v.trim().to_string();
                    known = true;
                }
                "referer" | "referrer" => {
                    referer = v.trim().to_string();
                    known = true;
                }
                _ => {}
            }
        }
    }
    if known {
        (head.to_string(), ua, referer)
    } else {
        (url.to_string(), String::new(), String::new())
    }
}

/// Display name after the `#EXTINF:` attributes: the first comma
/// OUTSIDE double quotes. Attribute values (e.g. `http-user-agent=
/// "…(KHTML, like Gecko)…"`) contain commas, so a naive first-comma
/// split cuts the name out of the middle of a UA string.
fn extinf_display_name(rest: &str) -> String {
    let mut in_quotes = false;
    for (i, c) in rest.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => return rest[i + 1..].trim().to_string(),
            _ => {}
        }
    }
    String::new()
}

/// Parse an M3U playlist into channels + the EPG URLs from its
/// `#EXTM3U` header (`x-tvg-url` / `url-tvg` / `tvg-url`). Rules follow
/// the iptvnator contract: `#EXTINF` attrs `tvg-id` / `tvg-name` /
/// `tvg-logo` / `group-title`, `http-user-agent` / `http-referrer`
/// attrs, `#EXTVLCOPT:http-user-agent` lines, pipe params; an entry
/// with no URL line is skipped (counted in the returned `skipped`)
/// instead of breaking the parse; `group-title` lists (`A;B`) group
/// under their first entry; a missing group becomes "Ungrouped".
pub fn parse_m3u_full(text: &str) -> (Vec<IptvChannel>, Vec<String>, usize) {
    let mut out: Vec<IptvChannel> = Vec::new();
    let mut epg_urls: Vec<String> = Vec::new();
    let mut skipped = 0usize;
    let mut pending: Option<IptvChannel> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTM3U") {
            for key in ["x-tvg-url", "url-tvg", "tvg-url"] {
                let v = m3u_attr(rest, key);
                if !v.is_empty() {
                    for u in v.split(',') {
                        let u = u.trim().to_string();
                        if !u.is_empty() && !epg_urls.contains(&u) {
                            epg_urls.push(u);
                        }
                    }
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            // A previous entry with no URL line is dropped, not kept.
            if pending.is_some() {
                skipped += 1;
            }
            let name = extinf_display_name(rest);
            let tvg_name = m3u_attr(rest, "tvg-name");
            let group_raw = m3u_attr(rest, "group-title");
            let group = group_raw
                .split(';')
                .next()
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty())
                .unwrap_or_else(|| "Ungrouped".to_string());
            pending = Some(IptvChannel {
                id: m3u_attr(rest, "tvg-id"),
                name: if name.is_empty() { tvg_name } else { name },
                logo: m3u_attr(rest, "tvg-logo"),
                group,
                url: String::new(),
                user_agent: m3u_attr(rest, "http-user-agent"),
                referrer: m3u_attr(rest, "http-referrer"),
                stream_id: None,
                epg_id: m3u_attr(rest, "tvg-id"),
                container_ext: String::new(),
                direct_source: String::new(),
                kind: "live".to_string(),
            });
        } else if let Some(rest) = line.strip_prefix("#EXTVLCOPT:") {
            // Applies to the pending entry (must come before its URL).
            if let Some(ch) = pending.as_mut() {
                if let Some(ua) = rest.strip_prefix("http-user-agent=") {
                    if ch.user_agent.is_empty() {
                        ch.user_agent = ua.trim().to_string();
                    }
                }
            }
        } else if line.starts_with('#') {
            continue;
        } else if let Some(mut ch) = pending.take() {
            let (url, ua, referer) = split_pipe_params(line);
            ch.url = url;
            if ch.user_agent.is_empty() {
                ch.user_agent = ua;
            }
            if ch.referrer.is_empty() {
                ch.referrer = referer;
            }
            if ch.id.is_empty() {
                ch.id = format!("ch-{}", out.len());
            }
            if ch.name.is_empty() {
                ch.name = ch.id.clone();
            }
            out.push(ch);
        }
    }
    if pending.is_some() {
        skipped += 1;
    }
    (out, epg_urls, skipped)
}

/// Group channels by category with counts, in first-seen order
/// (Televizo's "All channels N" + category rows). Groups are keyed by
/// `group`; "All channels" is the total, not a group.
pub fn group_channels(channels: &[IptvChannel]) -> Vec<(String, usize)> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for ch in channels {
        let g = if ch.group.is_empty() {
            "Ungrouped".to_string()
        } else {
            ch.group.clone()
        };
        if !counts.contains_key(&g) {
            order.push(g.clone());
        }
        *counts.entry(g).or_insert(0) += 1;
    }
    order
        .into_iter()
        .map(|g| {
            let n = counts.get(&g).copied().unwrap_or(0);
            (g, n)
        })
        .collect()
}

impl IptvChannel {
    pub fn to_view(&self) -> IptvChannelView {
        IptvChannelView {
            id: self.id.clone(),
            name: self.name.clone(),
            logo: self.logo.clone(),
            group: self.group.clone(),
            epg_id: self.epg_id.clone(),
            kind: self.kind.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Fetch helpers (commands)
// ---------------------------------------------------------------------------

/// Effective User-Agent for a playlist's fetches: the default VLC UA
/// when "Use default User-Agent" is on (or no custom UA is set), else
/// the playlist's own UA.
fn playlist_ua(pl: &IptvPlaylist) -> String {
    if pl.use_default_ua || pl.user_agent.trim().is_empty() {
        XTREAM_DEFAULT_UA.to_string()
    } else {
        pl.user_agent.trim().to_string()
    }
}

async fn fetch_text(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
) -> Result<String, String> {
    let resp = client
        .get(url)
        .header("User-Agent", user_agent)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| net_err(&e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("server returned HTTP {status}"));
    }
    resp.text()
        .await
        .map_err(|_| "response could not be read".to_string())
}

/// Fetch + parse one M3U playlist's channels (used by add + refresh +
/// browse). The fetch goes through Rust (no CORS in the webview), with
/// the playlist's User-Agent.
async fn fetch_m3u_channels(
    client: &reqwest::Client,
    pl: &IptvPlaylist,
) -> Result<(Vec<IptvChannel>, Vec<String>, usize), String> {
    if pl.url.trim().is_empty() {
        return Err("playlist has no M3U URL".to_string());
    }
    let text = fetch_text(client, pl.url.trim(), &playlist_ua(pl)).await?;
    Ok(parse_m3u_full(&text))
}

/// Fetch one Xtream catalog set (live / VOD / series) for a playlist.
/// Each enabled type is fetched and stored before the next starts
/// (iptvnator's sequential import). A failed type is an error naming
/// the type — a half-imported playlist is never stored.
async fn fetch_xtream_catalog(
    client: &reqwest::Client,
    pl: &IptvPlaylist,
) -> Result<IptvCatalog, String> {
    let server = normalize_xtream_server(&pl.url);
    let ua = playlist_ua(pl);
    let mut catalog = IptvCatalog::default();
    let mut live_cats: HashMap<String, String> = HashMap::new();
    if pl.enable_channels {
        let body = fetch_text(
            client,
            &xtream_api_url(&server, "get_live_categories", &pl.username, &pl.password),
            &ua,
        )
        .await
        .map_err(|e| format!("live categories failed: {e}"))?;
        for (id, name) in
            parse_xtream_categories(&body).map_err(|e| format!("live categories failed: {e}"))?
        {
            live_cats.insert(id, name);
        }
        let body = fetch_text(
            client,
            &xtream_api_url(&server, "get_live_streams", &pl.username, &pl.password),
            &ua,
        )
        .await
        .map_err(|e| format!("live streams failed: {e}"))?;
        catalog.channels = parse_xtream_live(&body, &live_cats)
            .map_err(|e| format!("live streams failed: {e}"))?;
    }
    if pl.enable_movies {
        let body = fetch_text(
            client,
            &xtream_api_url(&server, "get_vod_categories", &pl.username, &pl.password),
            &ua,
        )
        .await
        .map_err(|e| format!("movies failed: {e}"))?;
        let mut cats: HashMap<String, String> = HashMap::new();
        for (id, name) in
            parse_xtream_categories(&body).map_err(|e| format!("movies failed: {e}"))?
        {
            cats.insert(id, name);
        }
        let body = fetch_text(
            client,
            &xtream_api_url(&server, "get_vod_streams", &pl.username, &pl.password),
            &ua,
        )
        .await
        .map_err(|e| format!("movies failed: {e}"))?;
        catalog.movies =
            parse_xtream_vod(&body, &cats).map_err(|e| format!("movies failed: {e}"))?;
    }
    if pl.enable_series {
        let body = fetch_text(
            client,
            &xtream_api_url(&server, "get_series_categories", &pl.username, &pl.password),
            &ua,
        )
        .await
        .map_err(|e| format!("series failed: {e}"))?;
        let mut cats: HashMap<String, String> = HashMap::new();
        for (id, name) in
            parse_xtream_categories(&body).map_err(|e| format!("series failed: {e}"))?
        {
            cats.insert(id, name);
        }
        let body = fetch_text(
            client,
            &xtream_api_url(&server, "get_series", &pl.username, &pl.password),
            &ua,
        )
        .await
        .map_err(|e| format!("series failed: {e}"))?;
        catalog.series =
            parse_xtream_series(&body, &cats).map_err(|e| format!("series failed: {e}"))?;
    }
    Ok(catalog)
}

fn cache_catalog(state: &crate::AppState, id: &str, catalog: IptvCatalog) {
    if let Ok(mut cache) = state.iptv_catalogs.lock() {
        cache.insert(id.to_string(), (catalog, now_secs()));
    }
}

fn cached_catalog(state: &crate::AppState, id: &str) -> Option<IptvCatalog> {
    let cache = state.iptv_catalogs.lock().ok()?;
    let (cat, fetched_at) = cache.get(id)?;
    if now_secs().saturating_sub(*fetched_at) < CATALOG_TTL_SECS {
        Some(cat.clone())
    } else {
        None
    }
}

/// Re-fetch one playlist's catalog (M3U re-download, Xtream re-call),
/// update its counts / updated time / expiry, persist it, and refresh
/// the in-memory catalog. Used by manual refresh and by the
/// due-interval auto-refresh.
async fn refresh_playlist_catalog(
    state: &crate::AppState,
    pl: &mut IptvPlaylist,
) -> Result<(), String> {
    if pl.kind == "xtream" {
        let server = normalize_xtream_server(&pl.url);
        let body = fetch_text(
            &state.api.client,
            &xtream_api_url(&server, "get_account_info", &pl.username, &pl.password),
            &playlist_ua(pl),
        )
        .await
        .map_err(|e| format!("account check failed: {e}"))?;
        let acct = parse_xtream_account(&body)?;
        if !acct.auth {
            return Err("invalid username or password (server reports auth failed)".to_string());
        }
        pl.expires_at = acct.exp_date;
        pl.status = Some(xtream_account_status(&acct, now_secs()));
        pl.server_timezone = if acct.timezone.is_empty() {
            None
        } else {
            Some(acct.timezone)
        };
        pl.allowed_formats = acct.allowed_formats;
        let catalog = fetch_xtream_catalog(&state.api.client, pl).await?;
        pl.count = catalog.channels.len();
        pl.movie_count = catalog.movies.len();
        pl.series_count = catalog.series.len();
        pl.updated_at = now_secs();
        cache_catalog(state, &pl.id.clone(), catalog);
    } else {
        let (channels, epg_urls, _skipped) = fetch_m3u_channels(&state.api.client, pl).await?;
        pl.count = channels.len();
        pl.epg_urls = epg_urls;
        pl.updated_at = now_secs();
        cache_catalog(
            state,
            &pl.id.clone(),
            IptvCatalog {
                channels,
                movies: Vec::new(),
                series: Vec::new(),
            },
        );
    }
    Ok(())
}

/// Is a playlist due an auto-refresh? Enabled, has an update
/// interval, and either never fetched (`updated_at == 0` — the seeded
/// Free IPTV playlist before its first fetch, or after an offline
/// first launch) or the interval has elapsed since the last fetch.
/// User-added playlists always carry a real `updated_at` from their
/// add-time fetch, so the never-fetched case only ever fires for the
/// seed. A failed fetch leaves `updated_at` at 0, so the next
/// list/browse open tries once more — user-driven, never a loop.
pub fn refresh_due(pl: &IptvPlaylist, now: u64) -> bool {
    pl.enabled
        && update_interval_secs(&pl.update_interval)
            .is_some_and(|secs| pl.updated_at == 0 || now.saturating_sub(pl.updated_at) >= secs)
}

/// Auto-refresh a playlist when its update interval has elapsed
/// (enabled playlists only). Best-effort: a failed refresh keeps the
/// old data and never blocks the list/browse call.
async fn maybe_auto_refresh(state: &crate::AppState, playlists: &mut [IptvPlaylist]) {
    let now = now_secs();
    for pl in playlists.iter_mut() {
        if !refresh_due(pl, now) {
            continue;
        }
        let mut trial = pl.clone();
        if refresh_playlist_catalog(state, &mut trial).await.is_ok() {
            *pl = trial;
        }
    }
    save_playlists(&state.cache_dir, playlists);
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

/// Saved playlists (newest first), without passwords.
#[tauri::command]
pub async fn iptv_list_playlists(
    state: State<'_, crate::AppState>,
) -> Result<Vec<IptvPlaylistView>, String> {
    let mut playlists = load_playlists(&state.cache_dir);
    maybe_auto_refresh(&state, &mut playlists).await;
    playlists.sort_by_key(|p| std::cmp::Reverse(p.created_at));
    Ok(playlists.iter().map(|p| p.to_public()).collect())
}

/// The form the frontend sends for a new Xtream Codes playlist —
// all of the user's screenshot fields.
#[derive(Debug, Clone, Deserialize)]
pub struct XtreamForm {
    pub title: String,
    pub username: String,
    pub password: String,
    pub server: String,
    #[serde(default = "default_true")]
    pub use_default_ua: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub update_interval: String,
    #[serde(default = "default_true")]
    pub enable_channels: bool,
    #[serde(default = "default_true")]
    pub enable_movies: bool,
    #[serde(default = "default_true")]
    pub enable_series: bool,
    #[serde(default)]
    pub stream_type: String,
    #[serde(default)]
    pub archive_duration: String,
    #[serde(default = "default_true")]
    pub load_epg: bool,
    #[serde(default = "default_true")]
    pub use_all_guides: bool,
}

/// Build the edited copy of an M3U playlist from the edit form.
/// Identity and everything the form does not show (id, kind, update
/// interval, counts, created time) carry over from the stored
/// playlist; name / URL / User-Agent / on-off ("Turn on playlist",
/// the row checkbox's replacement) come from the form. Pure — the caller
/// re-validates the copy (fetch + parse) before persisting it, so a
/// failed edit never touches the stored playlist. Editing the seeded
/// Free IPTV playlist's URL away from the iptv-org sports URL makes
/// `is_free_iptv_playlist` stop matching it, so the Restore Free IPTV
/// row may reappear — intended, same as deleting it.
fn apply_m3u_edit(
    existing: &IptvPlaylist,
    title: &str,
    url: &str,
    user_agent: Option<&str>,
    enabled: bool,
) -> Result<IptvPlaylist, String> {
    if existing.kind != "m3u" {
        return Err("that playlist is not an M3U playlist".to_string());
    }
    let title = title.trim().to_string();
    let url = url.trim().to_string();
    if title.is_empty() {
        return Err("give the playlist a name".to_string());
    }
    if url.is_empty() {
        return Err("give the M3U URL".to_string());
    }
    if !(url.to_ascii_lowercase().starts_with("http://")
        || url.to_ascii_lowercase().starts_with("https://"))
    {
        return Err("M3U URL must start with http:// or https://".to_string());
    }
    let user_agent = user_agent.unwrap_or("").trim().to_string();
    let mut pl = existing.clone();
    pl.title = title;
    pl.url = url;
    pl.use_default_ua = user_agent.is_empty();
    pl.user_agent = user_agent;
    pl.enabled = enabled;
    Ok(pl)
}

/// Build the edited copy of an Xtream playlist from the edit form.
/// The stored password is never sent to the frontend, so the form's
/// password field starts blank: blank (after trimming, like the add
/// path) keeps the stored password, a filled field replaces it.
/// Identity and unshown fields (id, kind, custom User-Agent, counts,
/// created time, EPG URLs) carry over; every form field is applied.
/// Pure — the caller re-validates the copy (`get_account_info` +
/// catalog fetch) before persisting it.
fn apply_xtream_edit(existing: &IptvPlaylist, form: &XtreamForm) -> Result<IptvPlaylist, String> {
    if existing.kind != "xtream" {
        return Err("that playlist is not an Xtream Codes playlist".to_string());
    }
    let title = form.title.trim().to_string();
    let username = form.username.trim().to_string();
    let server = normalize_xtream_server(&form.server);
    if title.is_empty() {
        return Err("give the playlist a name".to_string());
    }
    if username.is_empty() {
        return Err("username is required".to_string());
    }
    if server.is_empty() {
        return Err("give the server address".to_string());
    }
    let mut pl = existing.clone();
    pl.title = title;
    pl.username = username;
    // Blank = keep the stored password; filled = replace it.
    let password = form.password.trim().to_string();
    if !password.is_empty() {
        pl.password = password;
    }
    if pl.password.is_empty() {
        return Err("password is required".to_string());
    }
    pl.url = server;
    pl.enabled = form.enabled;
    pl.use_default_ua = form.use_default_ua;
    pl.update_interval = if form.update_interval.is_empty() {
        "daily".to_string()
    } else {
        form.update_interval.clone()
    };
    pl.enable_channels = form.enable_channels;
    pl.enable_movies = form.enable_movies;
    pl.enable_series = form.enable_series;
    pl.stream_type = if form.stream_type.is_empty() {
        "ts".to_string()
    } else {
        form.stream_type.clone()
    };
    pl.archive_duration = if form.archive_duration.is_empty() {
        "auto".to_string()
    } else {
        form.archive_duration.clone()
    };
    pl.load_epg = form.load_epg;
    pl.use_all_guides = form.use_all_guides;
    Ok(pl)
}

/// Validate an Xtream playlist against the live panel
/// (`get_account_info`) and fold the account facts (expiry, status,
/// timezone, allowed formats) into it. Shared by add and edit so both
/// refuse bad credentials / an unreachable server the same way, before
/// anything is stored. Errors never carry the password (`net_err`
/// strips the request URL).
async fn validate_xtream_account(
    client: &reqwest::Client,
    pl: &mut IptvPlaylist,
    now: u64,
) -> Result<(), String> {
    let server = normalize_xtream_server(&pl.url);
    let body = fetch_text(
        client,
        &xtream_api_url(&server, "get_account_info", &pl.username, &pl.password),
        &playlist_ua(pl),
    )
    .await
    .map_err(|e| {
        if e.contains("HTTP 401") || e.contains("HTTP 403") {
            "server rejected the request (HTTP 401/403) — check the server address".to_string()
        } else if e.contains("could not reach") {
            "could not reach the server — check the server address and your connection".to_string()
        } else {
            format!("account check failed: {e}")
        }
    })?;
    let acct = parse_xtream_account(&body)?;
    if !acct.auth {
        return Err("invalid username or password (server reports auth failed)".to_string());
    }
    pl.expires_at = acct.exp_date;
    pl.status = Some(xtream_account_status(&acct, now));
    pl.server_timezone = if acct.timezone.is_empty() {
        None
    } else {
        Some(acct.timezone)
    };
    pl.allowed_formats = acct.allowed_formats;
    Ok(())
}

/// Add an M3U playlist by URL: fetch + parse in Rust, store the
/// playlist (count + updated time), cache the channels in memory.
#[tauri::command]
pub async fn iptv_add_m3u(
    state: State<'_, crate::AppState>,
    title: String,
    url: String,
    user_agent: Option<String>,
    enabled: bool,
) -> Result<IptvPlaylistView, String> {
    let title = title.trim().to_string();
    let url = url.trim().to_string();
    if title.is_empty() {
        return Err("give the playlist a name".to_string());
    }
    if url.is_empty() {
        return Err("give the M3U URL".to_string());
    }
    if !(url.to_ascii_lowercase().starts_with("http://")
        || url.to_ascii_lowercase().starts_with("https://"))
    {
        return Err("M3U URL must start with http:// or https://".to_string());
    }
    let now = now_secs();
    let mut pl = IptvPlaylist {
        id: new_uuid(),
        kind: "m3u".to_string(),
        title,
        url,
        username: String::new(),
        password: String::new(),
        enabled,
        use_default_ua: user_agent.as_deref().unwrap_or("").trim().is_empty(),
        user_agent: user_agent.unwrap_or_default().trim().to_string(),
        update_interval: "daily".to_string(),
        enable_channels: true,
        enable_movies: false,
        enable_series: false,
        stream_type: "m3u8".to_string(),
        archive_duration: "auto".to_string(),
        load_epg: true,
        use_all_guides: true,
        count: 0,
        movie_count: 0,
        series_count: 0,
        updated_at: 0,
        created_at: now,
        expires_at: None,
        status: None,
        epg_urls: Vec::new(),
        server_timezone: None,
        allowed_formats: Vec::new(),
    };
    let (channels, epg_urls, skipped) = fetch_m3u_channels(&state.api.client, &pl).await?;
    if channels.is_empty() {
        return Err(format!(
            "the M3U parsed to no playable channels{}",
            if skipped > 0 {
                format!(" ({skipped} entries had no stream URL)")
            } else {
                String::new()
            }
        ));
    }
    pl.count = channels.len();
    pl.epg_urls = epg_urls;
    pl.updated_at = now;
    cache_catalog(
        &state,
        &pl.id.clone(),
        IptvCatalog {
            channels,
            movies: Vec::new(),
            series: Vec::new(),
        },
    );
    let mut playlists = load_playlists(&state.cache_dir);
    playlists.push(pl.clone());
    save_playlists(&state.cache_dir, &playlists);
    Ok(pl.to_public())
}

/// Add an M3U playlist from pasted / picked file text (no URL fetch).
/// Same parse + store as `iptv_add_m3u`; the origin URL is empty.
#[tauri::command]
pub async fn iptv_add_m3u_text(
    state: State<'_, crate::AppState>,
    title: String,
    text: String,
    user_agent: Option<String>,
    enabled: bool,
) -> Result<IptvPlaylistView, String> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("give the playlist a name".to_string());
    }
    if text.trim().is_empty() {
        return Err("the M3U file is empty".to_string());
    }
    let now = now_secs();
    let (channels, epg_urls, skipped) = parse_m3u_full(&text);
    if channels.is_empty() {
        return Err(format!(
            "the M3U parsed to no playable channels{}",
            if skipped > 0 {
                format!(" ({skipped} entries had no stream URL)")
            } else {
                String::new()
            }
        ));
    }
    let pl = IptvPlaylist {
        id: new_uuid(),
        kind: "m3u".to_string(),
        title,
        url: String::new(),
        username: String::new(),
        password: String::new(),
        enabled,
        use_default_ua: user_agent.as_deref().unwrap_or("").trim().is_empty(),
        user_agent: user_agent.unwrap_or_default().trim().to_string(),
        update_interval: "daily".to_string(),
        enable_channels: true,
        enable_movies: false,
        enable_series: false,
        stream_type: "m3u8".to_string(),
        archive_duration: "auto".to_string(),
        load_epg: true,
        use_all_guides: true,
        count: channels.len(),
        movie_count: 0,
        series_count: 0,
        updated_at: now,
        created_at: now,
        expires_at: None,
        status: None,
        epg_urls,
        server_timezone: None,
        allowed_formats: Vec::new(),
    };
    cache_catalog(
        &state,
        &pl.id.clone(),
        IptvCatalog {
            channels,
            movies: Vec::new(),
            series: Vec::new(),
        },
    );
    let mut playlists = load_playlists(&state.cache_dir);
    playlists.push(pl.clone());
    save_playlists(&state.cache_dir, &playlists);
    Ok(pl.to_public())
}

/// Restore the seeded Free IPTV playlist on the user's explicit
/// click (the IPTV page shows the row only while it is absent).
/// Re-adds exactly what the seed created — ordinary M3U playlist,
/// "Free IPTV", weekly update, turned on — and refreshes it right
/// away so the channel count populates. The refresh is best-effort:
/// offline, the entry is still restored with `updated_at: 0`, so the
/// next playlist-list open auto-refreshes it (`refresh_due`), same
/// as an offline first launch. Idempotent: if a playlist with the
/// Free IPTV URL already exists (renamed copy included) it is
/// returned unchanged and nothing is duplicated. The seed flag is
/// deliberately untouched — seed-once stays seed-once, deleting a
/// restored copy never auto-reseeds, and restore is never automatic.
#[tauri::command]
pub async fn iptv_restore_free_iptv(
    state: State<'_, crate::AppState>,
) -> Result<IptvPlaylistView, String> {
    let playlists = load_playlists(&state.cache_dir);
    if let Some(existing) = find_free_iptv(&playlists) {
        return Ok(existing.to_public());
    }
    let mut pl = free_iptv_playlist(now_secs());
    let _ = refresh_playlist_catalog(&state, &mut pl).await;
    // Reload before saving: the refresh awaited, so re-check for a
    // copy added in the meantime rather than duplicating it.
    let mut playlists = load_playlists(&state.cache_dir);
    if let Some(existing) = find_free_iptv(&playlists) {
        return Ok(existing.to_public());
    }
    playlists.push(pl.clone());
    save_playlists(&state.cache_dir, &playlists);
    Ok(pl.to_public())
}

/// Add an Xtream Codes playlist: validate by calling
/// `get_account_info` (bad credentials / unreachable server are a
/// clear error, never a stored playlist), then fetch the enabled
/// catalogs. Expiry / status / allowed formats come from the account
/// response and are shown on the playlist row.
#[tauri::command]
pub async fn iptv_add_xtream(
    state: State<'_, crate::AppState>,
    form: XtreamForm,
) -> Result<IptvPlaylistView, String> {
    let title = form.title.trim().to_string();
    let username = form.username.trim().to_string();
    let password = form.password.trim().to_string();
    let server = normalize_xtream_server(&form.server);
    if title.is_empty() {
        return Err("give the playlist a name".to_string());
    }
    if username.is_empty() || password.is_empty() {
        return Err("username and password are required".to_string());
    }
    if server.is_empty() {
        return Err("give the server address".to_string());
    }
    let now = now_secs();
    let mut pl = IptvPlaylist {
        id: new_uuid(),
        kind: "xtream".to_string(),
        title,
        url: server.clone(),
        username: username.clone(),
        password: password.clone(),
        enabled: form.enabled,
        use_default_ua: form.use_default_ua,
        user_agent: String::new(),
        update_interval: if form.update_interval.is_empty() {
            "daily".to_string()
        } else {
            form.update_interval
        },
        enable_channels: form.enable_channels,
        enable_movies: form.enable_movies,
        enable_series: form.enable_series,
        stream_type: if form.stream_type.is_empty() {
            "ts".to_string()
        } else {
            form.stream_type
        },
        archive_duration: if form.archive_duration.is_empty() {
            "auto".to_string()
        } else {
            form.archive_duration
        },
        load_epg: form.load_epg,
        use_all_guides: form.use_all_guides,
        count: 0,
        movie_count: 0,
        series_count: 0,
        updated_at: 0,
        created_at: now,
        expires_at: None,
        status: None,
        epg_urls: Vec::new(),
        server_timezone: None,
        allowed_formats: Vec::new(),
    };
    // Validate against the live panel before storing anything.
    validate_xtream_account(&state.api.client, &mut pl, now).await?;
    let catalog = fetch_xtream_catalog(&state.api.client, &pl).await?;
    pl.count = catalog.channels.len();
    pl.movie_count = catalog.movies.len();
    pl.series_count = catalog.series.len();
    pl.updated_at = now;
    cache_catalog(&state, &pl.id.clone(), catalog);
    let mut playlists = load_playlists(&state.cache_dir);
    playlists.push(pl.clone());
    save_playlists(&state.cache_dir, &playlists);
    Ok(pl.to_public())
}

/// Edit an M3U playlist: same validation as add (fetch + parse the
/// new URL with the new User-Agent) on a trial copy, and only a
/// successful fetch replaces the stored playlist — a validation
/// failure leaves the stored entry, its counts and its cached
/// catalog untouched. Counts / EPG URLs / updated time refresh from
/// the fetch; the channel browser reads the refreshed catalog.
#[tauri::command]
pub async fn iptv_update_m3u(
    state: State<'_, crate::AppState>,
    id: String,
    title: String,
    url: String,
    user_agent: Option<String>,
    enabled: bool,
) -> Result<IptvPlaylistView, String> {
    let playlists = load_playlists(&state.cache_dir);
    let existing = playlists
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    let mut pl = apply_m3u_edit(existing, &title, &url, user_agent.as_deref(), enabled)?;
    let (channels, epg_urls, skipped) = fetch_m3u_channels(&state.api.client, &pl).await?;
    if channels.is_empty() {
        return Err(format!(
            "the M3U parsed to no playable channels{}",
            if skipped > 0 {
                format!(" ({skipped} entries had no stream URL)")
            } else {
                String::new()
            }
        ));
    }
    pl.count = channels.len();
    pl.epg_urls = epg_urls;
    pl.updated_at = now_secs();
    // Reload before saving: the fetch awaited, so replace the slot in
    // the current list rather than saving a stale copy of it. The
    // catalog cache swaps only now that validation has passed.
    let mut playlists = load_playlists(&state.cache_dir);
    let slot = playlists
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    *slot = pl.clone();
    save_playlists(&state.cache_dir, &playlists);
    cache_catalog(
        &state,
        &pl.id.clone(),
        IptvCatalog {
            channels,
            movies: Vec::new(),
            series: Vec::new(),
        },
    );
    Ok(pl.to_public())
}

/// Edit an Xtream Codes playlist: same validation as add
/// (`get_account_info`, then the enabled catalogs) on a trial copy,
/// and only a successful validation replaces the stored playlist — a
/// failure leaves the stored entry and its cached catalog untouched.
/// A blank form password keeps the stored password (it is never sent
/// to the frontend, so the edit form cannot prefill it); a filled one
/// replaces it. Expiry / status / counts / updated time refresh from
/// the panel; the channel browser reads the refreshed catalog.
#[tauri::command]
pub async fn iptv_update_xtream(
    state: State<'_, crate::AppState>,
    id: String,
    form: XtreamForm,
) -> Result<IptvPlaylistView, String> {
    let playlists = load_playlists(&state.cache_dir);
    let existing = playlists
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    let mut pl = apply_xtream_edit(existing, &form)?;
    let now = now_secs();
    validate_xtream_account(&state.api.client, &mut pl, now).await?;
    let catalog = fetch_xtream_catalog(&state.api.client, &pl).await?;
    pl.count = catalog.channels.len();
    pl.movie_count = catalog.movies.len();
    pl.series_count = catalog.series.len();
    pl.updated_at = now;
    // Reload before saving (validation awaited), then swap the
    // catalog cache — a failed edit reaches neither.
    let mut playlists = load_playlists(&state.cache_dir);
    let slot = playlists
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    *slot = pl.clone();
    save_playlists(&state.cache_dir, &playlists);
    cache_catalog(&state, &pl.id.clone(), catalog);
    Ok(pl.to_public())
}

/// Delete a saved playlist (and drop its cached catalog).
#[tauri::command]
pub async fn iptv_delete_playlist(
    state: State<'_, crate::AppState>,
    id: String,
) -> Result<(), String> {
    let mut playlists = load_playlists(&state.cache_dir);
    let before = playlists.len();
    playlists.retain(|p| p.id != id);
    if playlists.len() == before {
        return Err("no playlist with that id".to_string());
    }
    save_playlists(&state.cache_dir, &playlists);
    if let Ok(mut cache) = state.iptv_catalogs.lock() {
        cache.remove(&id);
    }
    Ok(())
}

/// Turn a playlist on/off ("Turn on playlist"). A disabled playlist
/// stays listed but is not auto-refreshed and its channels do not play.
#[tauri::command]
pub async fn iptv_set_playlist_enabled(
    state: State<'_, crate::AppState>,
    id: String,
    enabled: bool,
) -> Result<IptvPlaylistView, String> {
    let mut playlists = load_playlists(&state.cache_dir);
    let pl = playlists
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    pl.enabled = enabled;
    let view = pl.to_public();
    save_playlists(&state.cache_dir, &playlists);
    Ok(view)
}

/// Re-fetch one playlist now (manual Refresh): M3U re-download or
/// Xtream account + catalog re-call. Returns the updated playlist.
#[tauri::command]
pub async fn iptv_refresh_playlist(
    state: State<'_, crate::AppState>,
    id: String,
) -> Result<IptvPlaylistView, String> {
    let mut playlists = load_playlists(&state.cache_dir);
    let idx = playlists
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    let mut pl = playlists[idx].clone();
    refresh_playlist_catalog(&state, &mut pl).await?;
    playlists[idx] = pl.clone();
    save_playlists(&state.cache_dir, &playlists);
    Ok(pl.to_public())
}

/// What the channel browser shows for one playlist: the playlist
/// itself, the live channels (views, no URLs) grouped with counts,
/// and the movies / series lists when the playlist has them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptvBrowse {
    pub playlist: IptvPlaylistView,
    pub groups: Vec<(String, usize)>,
    pub channels: Vec<IptvChannelView>,
    pub movies: Vec<IptvChannelView>,
    pub series: Vec<IptvChannelView>,
    pub total: usize,
}

#[tauri::command]
pub async fn iptv_browse(
    state: State<'_, crate::AppState>,
    id: String,
) -> Result<IptvBrowse, String> {
    let mut playlists = load_playlists(&state.cache_dir);
    let pl = playlists
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "no playlist with that id".to_string())?
        .clone();
    if !pl.enabled {
        return Err("this playlist is turned off — turn it on to browse it".to_string());
    }
    // Due-interval auto-refresh, same as the list view.
    maybe_auto_refresh(&state, &mut playlists).await;
    let pl = playlists.iter().find(|p| p.id == id).cloned().unwrap_or(pl);
    let catalog = match cached_catalog(&state, &id) {
        Some(c) => c,
        None => {
            let mut trial = pl.clone();
            refresh_playlist_catalog(&state, &mut trial).await?;
            let mut all = load_playlists(&state.cache_dir);
            if let Some(slot) = all.iter_mut().find(|p| p.id == id) {
                *slot = trial;
            }
            save_playlists(&state.cache_dir, &all);
            cached_catalog(&state, &id).unwrap_or_default()
        }
    };
    let groups = group_channels(&catalog.channels);
    let total = catalog.channels.len();
    Ok(IptvBrowse {
        playlist: pl.to_public(),
        groups,
        channels: catalog.channels.iter().map(|c| c.to_view()).collect(),
        movies: catalog.movies.iter().map(|c| c.to_view()).collect(),
        series: catalog.series.iter().map(|c| c.to_view()).collect(),
        total,
    })
}

/// Episodes of one series (Xtream `get_series_info`), playable rows.
#[tauri::command]
pub async fn iptv_series_episodes(
    state: State<'_, crate::AppState>,
    playlist_id: String,
    series_id: String,
) -> Result<Vec<SeriesEpisode>, String> {
    let playlists = load_playlists(&state.cache_dir);
    let pl = playlists
        .iter()
        .find(|p| p.id == playlist_id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    if pl.kind != "xtream" {
        return Err("series episodes need an Xtream playlist".to_string());
    }
    let sid = series_id
        .trim_start_matches("series-")
        .parse::<i64>()
        .map_err(|_| "bad series id".to_string())?;
    let server = normalize_xtream_server(&pl.url);
    let mut url = xtream_api_url(&server, "get_series_info", &pl.username, &pl.password);
    url.push_str(&format!("&series_id={sid}"));
    let body = fetch_text(&state.api.client, &url, &playlist_ua(pl)).await?;
    parse_series_episodes(&body)
}

/// Now/next guide for one channel (Xtream `get_short_epg`, limit 10).
/// M3U playlists have no portal EPG: the XMLTV files from the M3U
/// header are listed on the playlist but not parsed in v0.3.3 (see
/// the report), so this returns an empty list for them.
#[tauri::command]
pub async fn iptv_epg(
    state: State<'_, crate::AppState>,
    playlist_id: String,
    channel_id: String,
) -> Result<Vec<EpgProgram>, String> {
    let playlists = load_playlists(&state.cache_dir);
    let pl = playlists
        .iter()
        .find(|p| p.id == playlist_id)
        .ok_or_else(|| "no playlist with that id".to_string())?;
    if pl.kind != "xtream" || !pl.load_epg {
        return Ok(Vec::new());
    }
    let sid = channel_id
        .trim_start_matches("live-")
        .parse::<i64>()
        .map_err(|_| "bad channel id".to_string())?;
    let server = normalize_xtream_server(&pl.url);
    let mut url = xtream_api_url(&server, "get_short_epg", &pl.username, &pl.password);
    url.push_str(&format!("&stream_id={sid}&limit=10"));
    let body = fetch_text(&state.api.client, &url, &playlist_ua(pl)).await?;
    parse_short_epg(&body)
}

/// Resolve one imported-playlist item to a loopback proxy URL, in the
/// existing player. `kind` is "live" | "movie" | "series"; for series
/// `item_id` is the episode id (`ep-<n>`). M3U channels play by direct
/// URL through the proxy (with the channel's own User-Agent /
/// Referer when the playlist carries them); Xtream live channels use
/// `{server}/live/{u}/{p}/{id}.{ext}` with the playlist's stream type
/// resolved against the panel's advertised formats.
#[tauri::command]
pub async fn iptv_resolve_channel(
    state: State<'_, crate::AppState>,
    playlist_id: String,
    item_id: String,
    kind: String,
) -> Result<crate::resolve::ResolveResult, String> {
    let playlists = load_playlists(&state.cache_dir);
    let pl = playlists
        .iter()
        .find(|p| p.id == playlist_id)
        .ok_or_else(|| "no playlist with that id".to_string())?
        .clone();
    if !pl.enabled {
        return Err("this playlist is turned off — turn it on to play it".to_string());
    }
    // The catalog must be in memory: browse (or a refresh) loads it.
    // A cold start after a restart re-fetches it here instead of
    // failing — the playlist is the source of truth, not the cache.
    let catalog = match cached_catalog(&state, &playlist_id) {
        Some(c) => c,
        None => {
            let mut trial = pl.clone();
            refresh_playlist_catalog(&state, &mut trial).await?;
            cached_catalog(&state, &playlist_id).unwrap_or_default()
        }
    };
    let (url, headers, title, stream_type, ext_hint) = if pl.kind == "xtream" {
        let server = normalize_xtream_server(&pl.url);
        let format = resolve_xtream_format(&pl.allowed_formats, &pl.stream_type);
        match kind.as_str() {
            "movie" => {
                let item = catalog
                    .movies
                    .iter()
                    .find(|c| c.id == item_id)
                    .ok_or_else(|| "movie not found in this playlist".to_string())?;
                let sid = item
                    .stream_id
                    .ok_or_else(|| "movie has no stream id".to_string())?;
                let ext = if item.container_ext.is_empty() {
                    "mp4".to_string()
                } else {
                    item.container_ext.clone()
                };
                let url = if item.direct_source.starts_with("http") {
                    item.direct_source.clone()
                } else {
                    xtream_movie_url(&server, &pl.username, &pl.password, sid, &ext)
                };
                (
                    url,
                    HashMap::new(),
                    item.name.clone(),
                    "movie".to_string(),
                    ext,
                )
            }
            "series" => {
                let ep_id = item_id
                    .trim_start_matches("ep-")
                    .parse::<i64>()
                    .map_err(|_| "bad episode id".to_string())?;
                // Episode extension: look it up from the series info
                // would cost a call; the stored catalog has no episode
                // rows, so default mp4 and let the sniff correct it.
                let url = xtream_series_url(&server, &pl.username, &pl.password, ep_id, "mp4");
                (
                    url,
                    HashMap::new(),
                    format!("Episode {ep_id}"),
                    "series".to_string(),
                    "mp4".to_string(),
                )
            }
            _ => {
                let item = catalog
                    .channels
                    .iter()
                    .find(|c| c.id == item_id)
                    .ok_or_else(|| "channel not found in this playlist".to_string())?;
                let sid = item
                    .stream_id
                    .ok_or_else(|| "channel has no stream id".to_string())?;
                let url = if item.direct_source.starts_with("http") {
                    item.direct_source.clone()
                } else {
                    xtream_live_url(&server, &pl.username, &pl.password, sid, &format)
                };
                let mut headers = HashMap::new();
                headers.insert("User-Agent".to_string(), playlist_ua(&pl));
                (url, headers, item.name.clone(), "live".to_string(), format)
            }
        }
    } else {
        let item = catalog
            .channels
            .iter()
            .find(|c| c.id == item_id)
            .ok_or_else(|| "channel not found in this playlist".to_string())?;
        if item.url.trim().is_empty() {
            return Err("this channel has no stream URL".to_string());
        }
        let mut headers = HashMap::new();
        let ua = if item.user_agent.is_empty() {
            playlist_ua(&pl)
        } else {
            item.user_agent.clone()
        };
        headers.insert("User-Agent".to_string(), ua);
        if !item.referrer.is_empty() {
            headers.insert("Referer".to_string(), item.referrer.clone());
        }
        let ext = item
            .url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        (
            item.url.clone(),
            headers,
            item.name.clone(),
            "live".to_string(),
            ext,
        )
    };
    let (url, drm) = crate::resolve::extract_drm(&url);
    // Kind by extension first (Xtream .ts / M3U .ts need the mpegts
    // engine, not hls.js), else the ranged sniff.
    let kind = if ext_hint.eq_ignore_ascii_case("ts") {
        StreamKind::Ts
    } else if ext_hint.eq_ignore_ascii_case("m3u8") {
        StreamKind::Hls
    } else if ext_hint.eq_ignore_ascii_case("mp4") {
        StreamKind::Mp4
    } else {
        crate::resolve::sniff_kind(&state.api.client, &url, &headers, &stream_type).await
    };
    let (proxy_url, _token) =
        hls::register_session(&state.proxy, url, headers, kind.clone(), drm.clone());
    Ok(crate::resolve::ResolveResult {
        proxy_url,
        title,
        stream_type,
        kind: kind.as_str().to_string(),
        drm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_M3U: &str = "#EXTM3U x-tvg-url=\"https://example.invalid/epg.xml,https://example.invalid/epg2.xml\"\n\
        #EXTINF:-1 tvg-id=\"sky1\" tvg-name=\"Sky One\" tvg-logo=\"https://example.invalid/l.png\" group-title=\"Sports\" catchup=\"default\" http-user-agent=\"UA/1\",Sky Sports 1\n\
        https://example.invalid/sky1.m3u8\n\
        #EXTINF:-1 tvg-id=\"news1\" group-title=\"News;World\",News One\n\
        https://example.invalid/n1.m3u8|User-Agent=CustomUA/2&Referer=https://example.invalid/\n\
        #EXTINF:-1 tvg-id=\"\" group-title=\"\",Nameless\n\
        https://example.invalid/n2.ts\n\
        #EXTINF:-1 tvg-id=\"dead\" group-title=\"Sports\",Dead Entry\n\
        #EXTINF:-1 tvg-id=\"vlc1\" group-title=\"Sports\",VLC UA\n\
        #EXTVLCOPT:http-user-agent=VLCUA/3\n\
        https://example.invalid/vlc.m3u8\n";

    #[test]
    fn m3u_full_parse_groups_pipe_vlcopt_and_epg_header() {
        let (chans, epg_urls, skipped) = parse_m3u_full(SAMPLE_M3U);
        // The entry with no URL line is skipped, not kept.
        assert_eq!(skipped, 1);
        assert_eq!(chans.len(), 4);
        assert_eq!(chans[0].id, "sky1");
        assert_eq!(chans[0].name, "Sky Sports 1");
        assert_eq!(chans[0].group, "Sports");
        assert_eq!(chans[0].logo, "https://example.invalid/l.png");
        assert_eq!(chans[0].user_agent, "UA/1");
        assert_eq!(chans[0].url, "https://example.invalid/sky1.m3u8");
        // Pipe params: URL cut at `|`, UA + referer captured.
        assert_eq!(chans[1].id, "news1");
        assert_eq!(chans[1].group, "News"); // first of "News;World"
        assert_eq!(chans[1].url, "https://example.invalid/n1.m3u8");
        assert_eq!(chans[1].user_agent, "CustomUA/2");
        assert_eq!(chans[1].referrer, "https://example.invalid/");
        // Missing id + group: generated id, "Ungrouped".
        assert_eq!(chans[2].id, "ch-2");
        assert_eq!(chans[2].name, "Nameless");
        assert_eq!(chans[2].group, "Ungrouped");
        // #EXTVLCOPT UA applies to the pending entry.
        assert_eq!(chans[3].user_agent, "VLCUA/3");
        // Header EPG URLs harvested.
        assert_eq!(
            epg_urls,
            vec![
                "https://example.invalid/epg.xml".to_string(),
                "https://example.invalid/epg2.xml".to_string()
            ]
        );
        // Grouping counts, first-seen order.
        let groups = group_channels(&chans);
        assert_eq!(
            groups,
            vec![
                ("Sports".to_string(), 2),
                ("News".to_string(), 1),
                ("Ungrouped".to_string(), 1),
            ]
        );
        assert!(parse_m3u_full("#EXTM3U\n").0.is_empty());
    }

    #[test]
    fn extinf_name_ignores_commas_inside_quoted_attrs() {
        // Regression (v0.3.3 VM check): the DMAX entry's http-user-agent
        // contains "(KHTML, like Gecko)" — a naive first-comma split
        // named the channel "like Gecko) Chrome/156.0.0.0 …".
        let text = "#EXTM3U\n#EXTINF:-1 tvg-id=\"dmax\" tvg-logo=\"https://example.invalid/d.png\" http-user-agent=\"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0 Safari/537.36\" group-title=\"Lifestyle\",DMAX (Spain)\nhttps://example.invalid/dmax.m3u8\n";
        let (chans, _, _) = parse_m3u_full(text);
        assert_eq!(chans.len(), 1);
        assert_eq!(chans[0].name, "DMAX (Spain)");
        assert_eq!(chans[0].group, "Lifestyle");
        assert!(chans[0].user_agent.contains("like Gecko"));
        assert_eq!(
            extinf_display_name("-1 tvg-id=\"x\",Plain Name"),
            "Plain Name"
        );
        assert_eq!(extinf_display_name("-1"), "");
    }

    #[test]
    fn pipe_params_without_known_keys_keep_the_url() {
        let (url, ua, referer) = split_pipe_params("https://example.invalid/x.m3u8|Foo=bar");
        assert_eq!(url, "https://example.invalid/x.m3u8|Foo=bar");
        assert!(ua.is_empty() && referer.is_empty());
        let (url, ua, _) = split_pipe_params("https://example.invalid/x.ts|User-Agent=A%20B");
        assert_eq!(url, "https://example.invalid/x.ts");
        assert_eq!(ua, "A%20B");
    }

    #[test]
    fn xtream_server_normalisation() {
        assert_eq!(
            normalize_xtream_server("  example.com:8080/ "),
            "http://example.com:8080"
        );
        assert_eq!(
            normalize_xtream_server("https://panel.example.com/player_api.php"),
            "https://panel.example.com"
        );
        assert_eq!(
            normalize_xtream_server("http://host/panel_api.php"),
            "http://host"
        );
        assert_eq!(
            normalize_xtream_server("http://host/sub/get.php"),
            "http://host/sub"
        );
        assert_eq!(normalize_xtream_server(""), "");
    }

    #[test]
    fn xtream_url_building_and_format_rule() {
        let server = "http://panel.example.com";
        assert_eq!(
            xtream_api_url(server, "get_account_info", "user", "p@ss"),
            "http://panel.example.com/player_api.php?action=get_account_info&username=user&password=p%40ss"
        );
        assert_eq!(
            xtream_live_url(server, "user", "p@ss", 42, "m3u8"),
            "http://panel.example.com/live/user/p%40ss/42.m3u8"
        );
        assert_eq!(
            xtream_movie_url(server, "u", "p", 7, "mkv"),
            "http://panel.example.com/movie/u/p/7.mkv"
        );
        assert_eq!(
            xtream_movie_url(server, "u", "p", 7, ""),
            "http://panel.example.com/movie/u/p/7.mp4"
        );
        assert_eq!(
            xtream_series_url(server, "u", "p", 99, "mp4"),
            "http://panel.example.com/series/u/p/99.mp4"
        );
        // Format rule: auto prefers m3u8, then ts, then first advertised.
        assert_eq!(
            resolve_xtream_format(&["m3u8".to_string(), "ts".to_string()], "auto"),
            "m3u8"
        );
        assert_eq!(resolve_xtream_format(&["ts".to_string()], "auto"), "ts");
        assert_eq!(resolve_xtream_format(&["mp4".to_string()], "auto"), "mp4");
        assert_eq!(resolve_xtream_format(&[], "auto"), "m3u8");
        // Manual choice honoured when advertised, else first advertised.
        assert_eq!(
            resolve_xtream_format(&["m3u8".to_string(), "ts".to_string()], "ts"),
            "ts"
        );
        assert_eq!(resolve_xtream_format(&["m3u8".to_string()], "ts"), "m3u8");
    }

    #[test]
    fn xtream_account_parse_and_status() {
        let body = serde_json::json!({
            "user_info": {
                "auth": 1, "status": "Active", "exp_date": "1893456000",
                "username": "user", "max_connections": "2",
                "allowed_output_formats": ["m3u8", "ts"]
            },
            "server_info": {"timezone": "Europe/London", "url": "http://panel.example.com"}
        })
        .to_string();
        let acct = parse_xtream_account(&body).expect("parses");
        assert!(acct.auth);
        assert_eq!(acct.exp_date, Some(1893456000));
        assert_eq!(acct.timezone, "Europe/London");
        assert_eq!(acct.allowed_formats, vec!["m3u8", "ts"]);
        assert_eq!(xtream_account_status(&acct, 1764600000), "active");
        // Past expiry beats an "Active" status text.
        let mut expired = acct.clone();
        expired.exp_date = Some(1000000000);
        assert_eq!(xtream_account_status(&expired, 1764600000), "expired");
        // auth 0 -> inactive even with a future expiry.
        let mut inactive = acct.clone();
        inactive.auth = false;
        assert_eq!(xtream_account_status(&inactive, 1764600000), "inactive");
        // exp_date 0 / missing = no expiry.
        let body =
            serde_json::json!({"user_info": {"auth": 1, "status": "Active", "exp_date": "0"}})
                .to_string();
        let acct = parse_xtream_account(&body).expect("parses");
        assert_eq!(acct.exp_date, None);
        // Missing user_info is an error naming the step.
        assert!(parse_xtream_account(r#"{"server_info": {}}"#).is_err());
        // Non-JSON is an error.
        assert!(parse_xtream_account("not json").is_err());
    }

    #[test]
    fn xtream_catalog_parsing() {
        let cats = serde_json::json!([
            {"category_id": "1", "category_name": "Sports"},
            {"category_id": 2, "category_name": "News"}
        ])
        .to_string();
        let parsed = parse_xtream_categories(&cats).expect("parses");
        assert_eq!(parsed.len(), 2);
        assert!(parse_xtream_categories(r#"{"error": "x"}"#).is_err());
        let mut map: HashMap<String, String> = HashMap::new();
        for (id, name) in parsed {
            map.insert(id, name);
        }
        let live = serde_json::json!([
            {"num": 1, "name": "Sky 1", "stream_type": "live", "stream_id": 42,
             "stream_icon": "https://example.invalid/i.png", "category_id": "1",
             "epg_channel_id": "sky1", "direct_source": ""},
            {"num": 2, "name": "NoCat", "stream_type": "live", "stream_id": 43,
             "stream_icon": "", "category_id": "99", "epg_channel_id": ""}
        ])
        .to_string();
        let chans = parse_xtream_live(&live, &map).expect("parses");
        assert_eq!(chans.len(), 2);
        assert_eq!(chans[0].id, "live-42");
        assert_eq!(chans[0].group, "Sports");
        assert_eq!(chans[0].epg_id, "sky1");
        assert_eq!(chans[1].group, "All"); // unknown category -> All
        let vod = serde_json::json!([
            {"name": "Film", "stream_id": 7, "category_id": 2, "container_extension": "mkv",
             "stream_icon": "", "direct_source": "https://cdn.example.invalid/f.mp4"}
        ])
        .to_string();
        let movies = parse_xtream_vod(&vod, &map).expect("parses");
        assert_eq!(movies[0].id, "movie-7");
        assert_eq!(movies[0].container_ext, "mkv");
        assert_eq!(movies[0].direct_source, "https://cdn.example.invalid/f.mp4");
        let series = serde_json::json!([
            {"name": "Show", "series_id": 9, "category_id": "1", "cover": ""}
        ])
        .to_string();
        let shows = parse_xtream_series(&series, &map).expect("parses");
        assert_eq!(shows[0].id, "series-9");
        assert_eq!(shows[0].kind, "series");
    }

    #[test]
    fn series_episodes_and_short_epg_parsing() {
        let body = serde_json::json!({
            "seasons": [{"season_number": 1, "episodes": [
                {"id": 101, "title": "Pilot", "episode_num": 1, "container_extension": "mp4"},
                {"id": 102, "title": "Second", "episode_num": 2, "container_extension": "mkv"}
            ]}]
        })
        .to_string();
        let eps = parse_series_episodes(&body).expect("parses");
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0].id, "ep-101");
        assert_eq!(eps[1].container_ext, "mkv");
        // get_short_epg titles/descriptions are base64.
        let title = B64.encode("Evening News");
        let desc = B64.encode("Top stories");
        let epg = serde_json::json!({"epg_listings": [
            {"title": title, "description": desc, "start": "2026-12-04 18:00:00",
             "end": "2026-12-04 19:00:00", "start_timestamp": 1764871200, "end_timestamp": 1764874800},
            {"title": "Plain Title", "description": "", "start": "", "end": "",
             "start_timestamp": 1764874800, "end_timestamp": 1764878400}
        ]})
        .to_string();
        let progs = parse_short_epg(&epg).expect("parses");
        assert_eq!(progs.len(), 2);
        assert_eq!(progs[0].title, "Evening News");
        assert_eq!(progs[0].description, "Top stories");
        assert_eq!(progs[1].title, "Plain Title");
    }

    #[test]
    fn update_intervals_and_playlist_persistence_roundtrip() {
        assert_eq!(update_interval_secs("daily"), Some(86_400));
        assert_eq!(update_interval_secs("3days"), Some(3 * 86_400));
        assert_eq!(update_interval_secs("weekly"), Some(7 * 86_400));
        assert_eq!(update_interval_secs("monthly"), Some(30 * 86_400));
        assert_eq!(update_interval_secs("never"), None);
        assert_eq!(update_interval_secs("bogus"), None);
        // Persist + reload: credentials survive, the public view
        // never carries the password.
        let dir = std::env::temp_dir().join("vertex-iptv-persist-test");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let pl = IptvPlaylist {
            id: "pl-1".to_string(),
            kind: "xtream".to_string(),
            title: "Test".to_string(),
            url: "http://panel.example.com".to_string(),
            username: "user".to_string(),
            password: "s3cret".to_string(),
            enabled: true,
            use_default_ua: true,
            user_agent: String::new(),
            update_interval: "daily".to_string(),
            enable_channels: true,
            enable_movies: true,
            enable_series: false,
            stream_type: "ts".to_string(),
            archive_duration: "auto".to_string(),
            load_epg: true,
            use_all_guides: true,
            count: 214,
            movie_count: 12,
            series_count: 0,
            updated_at: 1764600000,
            created_at: 1764600000,
            expires_at: Some(1893456000),
            status: Some("active".to_string()),
            epg_urls: vec![],
            server_timezone: Some("Europe/London".to_string()),
            allowed_formats: vec!["m3u8".to_string(), "ts".to_string()],
        };
        // Legacy fallback (v0.4.0 rename): a pre-rename krira_iptv.json
        // with no vertex_iptv.json beside it still loads.
        let _ = std::fs::write(
            dir.join(LEGACY_IPTV_FILE),
            serde_json::to_string(std::slice::from_ref(&pl)).expect("playlist serializes"),
        );
        let legacy_loaded = load_playlists(&dir);
        assert_eq!(legacy_loaded.len(), 1);
        assert_eq!(legacy_loaded[0].id, "pl-1");
        // Saving writes the new name; the legacy file is left untouched.
        save_playlists(&dir, std::slice::from_ref(&pl));
        assert!(dir.join(IPTV_FILE).exists());
        let loaded = load_playlists(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].password, "s3cret");
        assert_eq!(loaded[0].count, 214);
        assert_eq!(loaded[0].stream_type, "ts");
        let view = loaded[0].to_public();
        let view_json = serde_json::to_string(&view).expect("view serializes");
        assert!(
            !view_json.contains("s3cret"),
            "password must not leak into the view"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn seed_test_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vertex-iptv-seed-test-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("seed test dir");
        dir
    }

    fn user_playlist() -> IptvPlaylist {
        let mut pl = free_iptv_playlist(1_764_600_000);
        pl.id = "pl-user".to_string();
        pl.title = "My Playlist".to_string();
        pl.url = "https://example.invalid/mine.m3u".to_string();
        pl.count = 42;
        pl.updated_at = 1_764_600_000;
        pl
    }

    #[test]
    fn seed_decision_matrix() {
        // Flag set: never again, whatever the list looks like.
        assert_eq!(seed_decision(true, 0, false), SeedAction::Nothing);
        assert_eq!(seed_decision(true, 3, true), SeedAction::Nothing);
        // Fresh install: seed.
        assert_eq!(seed_decision(false, 0, false), SeedAction::Seed);
        // Existing playlists, no flag: mark only, no surprise extra.
        assert_eq!(seed_decision(false, 1, true), SeedAction::MarkOnly);
        assert_eq!(seed_decision(false, 5, false), SeedAction::MarkOnly);
        // Prior state but empty list (deleted everything before this
        // feature, or a migrated empty file): mark only.
        assert_eq!(seed_decision(false, 0, true), SeedAction::MarkOnly);
    }

    #[test]
    fn fresh_install_seeds_once_and_deletion_is_permanent() {
        let dir = seed_test_dir("fresh");
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::Seed);
        let playlists = load_playlists(&dir);
        assert_eq!(playlists.len(), 1);
        let pl = &playlists[0];
        assert_eq!(pl.title, FREE_IPTV_TITLE);
        assert_eq!(pl.kind, "m3u");
        assert_eq!(pl.url, FREE_IPTV_URL);
        assert!(pl.enabled);
        assert_eq!(pl.update_interval, "weekly");
        // Never fetched yet: count fills on first list open.
        assert_eq!(pl.count, 0);
        assert_eq!(pl.updated_at, 0);
        assert!(dir.join(SEED_FILE).exists());
        // Relaunch: no duplicate.
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::Nothing);
        assert_eq!(load_playlists(&dir).len(), 1);
        // User deletes Free IPTV (and with it, all playlists):
        // relaunch must not bring it back.
        save_playlists(&dir, &[]);
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::Nothing);
        assert!(load_playlists(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_playlists_are_marked_without_seeding() {
        let dir = seed_test_dir("existing");
        save_playlists(&dir, &[user_playlist()]);
        assert_eq!(ensure_free_iptv_seed(&dir, true), SeedAction::MarkOnly);
        let playlists = load_playlists(&dir);
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].title, "My Playlist");
        assert!(dir.join(SEED_FILE).exists());
        // Even if they later delete everything, no seed appears.
        save_playlists(&dir, &[]);
        assert_eq!(ensure_free_iptv_seed(&dir, true), SeedAction::Nothing);
        assert!(load_playlists(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prior_empty_or_corrupt_state_does_not_seed() {
        // Migrated / pre-existing empty list: the user had IPTV state
        // and chose to have no playlists. Mark only.
        let dir = seed_test_dir("prior-empty");
        std::fs::write(dir.join(IPTV_FILE), "[]").unwrap();
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::MarkOnly);
        assert!(load_playlists(&dir).is_empty());
        assert!(dir.join(SEED_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
        // Corrupt state file: never overwritten by a seed.
        let dir = seed_test_dir("prior-corrupt");
        std::fs::write(dir.join(IPTV_FILE), "{not json").unwrap();
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::MarkOnly);
        assert_eq!(
            std::fs::read_to_string(dir.join(IPTV_FILE)).unwrap(),
            "{not json"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_state_does_not_trigger_duplicate_seed() {
        // Pre-rename file in the app-data dir (migration normally
        // copies it across first; the read fallback covers the rest).
        let dir = seed_test_dir("legacy");
        std::fs::write(
            dir.join(LEGACY_IPTV_FILE),
            serde_json::to_string(&[user_playlist()]).unwrap(),
        )
        .unwrap();
        assert_eq!(ensure_free_iptv_seed(&dir, true), SeedAction::MarkOnly);
        let playlists = load_playlists(&dir);
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].title, "My Playlist");
        assert!(dir.join(SEED_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
        // Legacy file present but migration could not copy it (main
        // reports prior state, this dir is still empty): mark only,
        // so a later successful migration is not blocked by a seed.
        let dir = seed_test_dir("legacy-blocked");
        assert_eq!(ensure_free_iptv_seed(&dir, true), SeedAction::MarkOnly);
        assert!(!dir.join(IPTV_FILE).exists());
        assert!(load_playlists(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_seed_flag_counts_as_seeded() {
        let dir = seed_test_dir("corrupt-flag");
        std::fs::write(dir.join(SEED_FILE), "garbage").unwrap();
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::Nothing);
        assert!(load_playlists(&dir).is_empty());
        assert!(!dir.join(IPTV_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn free_iptv_identification_matches_url_not_name() {
        let seeded = free_iptv_playlist(1_764_600_000);
        assert!(is_free_iptv_playlist(&seeded));
        assert!(seeded.to_public().is_free_iptv);
        // Renamed copy: still present, restore must not duplicate it.
        let mut renamed = seeded.clone();
        renamed.title = "Sports (mine)".to_string();
        assert!(is_free_iptv_playlist(&renamed));
        // URL variants a user might paste by hand still count:
        // trailing slash, scheme/host case, default port, padding.
        for url in [
            "https://iptv-org.github.io/iptv/categories/sports.m3u/",
            "HTTPS://IPTV-ORG.GITHUB.IO/iptv/categories/sports.m3u",
            "https://iptv-org.github.io:443/iptv/categories/sports.m3u",
            "  https://iptv-org.github.io/iptv/categories/sports.m3u  ",
        ] {
            let mut pl = seeded.clone();
            pl.url = url.to_string();
            assert!(is_free_iptv_playlist(&pl), "variant should match: {url}");
        }
        // Name alone is not identity: a "Free IPTV" pointing
        // elsewhere does not block restore.
        let mut named_only = user_playlist();
        named_only.title = FREE_IPTV_TITLE.to_string();
        assert!(!is_free_iptv_playlist(&named_only));
        assert!(!named_only.to_public().is_free_iptv);
        // Different path case / scheme / query: different entry.
        for url in [
            "https://iptv-org.github.io/iptv/categories/Sports.m3u",
            "http://iptv-org.github.io/iptv/categories/sports.m3u",
            "https://iptv-org.github.io/iptv/categories/sports.m3u?x=1",
            "https://iptv-org.github.io/iptv/index.m3u",
            "",
        ] {
            let mut pl = seeded.clone();
            pl.url = url.to_string();
            assert!(!is_free_iptv_playlist(&pl), "should not match: {url}");
        }
        // An Xtream entry never counts, whatever its server URL.
        let mut xtream = seeded.clone();
        xtream.kind = "xtream".to_string();
        assert!(!is_free_iptv_playlist(&xtream));
        // find_free_iptv over a mixed list.
        assert!(find_free_iptv(&[user_playlist()]).is_none());
        assert!(find_free_iptv(&[]).is_none());
        let mixed = [user_playlist(), renamed];
        let found = find_free_iptv(&mixed).expect("renamed copy found");
        assert_eq!(found.title, "Sports (mine)");
    }

    #[test]
    fn restore_recreates_seed_fields_and_stays_seed_once() {
        // The restored entry is field-for-field the seed (the command
        // builds it with free_iptv_playlist), and restoring does not
        // touch the seed flag: after delete + restore + delete, a
        // relaunch still does not reseed.
        let dir = seed_test_dir("restore");
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::Seed);
        save_playlists(&dir, &[]); // user deletes Free IPTV
        let restored = free_iptv_playlist(now_secs());
        assert_eq!(restored.title, FREE_IPTV_TITLE);
        assert_eq!(restored.kind, "m3u");
        assert_eq!(restored.url, FREE_IPTV_URL);
        assert!(restored.enabled);
        assert_eq!(restored.update_interval, "weekly");
        save_playlists(&dir, &[restored]);
        assert!(find_free_iptv(&load_playlists(&dir)).is_some());
        save_playlists(&dir, &[]); // deleted again
        assert_eq!(ensure_free_iptv_seed(&dir, false), SeedAction::Nothing);
        assert!(load_playlists(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn xtream_playlist() -> IptvPlaylist {
        let mut pl = free_iptv_playlist(1_764_600_000);
        pl.id = "pl-xt".to_string();
        pl.kind = "xtream".to_string();
        pl.title = "My Xtream".to_string();
        pl.url = "http://panel.example.com:8080".to_string();
        pl.username = "user1".to_string();
        pl.password = "stored-secret".to_string();
        pl.update_interval = "weekly".to_string();
        pl.enable_movies = true;
        pl.enable_series = true;
        pl.stream_type = "ts".to_string();
        pl.count = 214;
        pl.movie_count = 12;
        pl.series_count = 3;
        pl.updated_at = 1_764_600_000;
        pl
    }

    fn xtream_form(password: &str) -> XtreamForm {
        XtreamForm {
            title: "Renamed Xtream".to_string(),
            username: "user2".to_string(),
            password: password.to_string(),
            server: "panel2.example.com:9000/".to_string(),
            use_default_ua: false,
            enabled: false,
            update_interval: "monthly".to_string(),
            enable_channels: true,
            enable_movies: false,
            enable_series: true,
            stream_type: "m3u8".to_string(),
            archive_duration: "7".to_string(),
            load_epg: false,
            use_all_guides: false,
        }
    }

    #[test]
    fn xtream_edit_blank_password_keeps_stored_filled_replaces() {
        let existing = xtream_playlist();
        // Blank password (the edit form always starts blank — the
        // stored password never reaches the frontend): kept, while
        // every other form field is applied.
        let kept = apply_xtream_edit(&existing, &xtream_form("")).expect("blank keeps");
        assert_eq!(kept.password, "stored-secret");
        assert_eq!(kept.title, "Renamed Xtream");
        assert_eq!(kept.username, "user2");
        assert_eq!(kept.url, "http://panel2.example.com:9000");
        assert!(!kept.use_default_ua);
        assert!(!kept.enabled);
        assert_eq!(kept.update_interval, "monthly");
        assert!(kept.enable_channels);
        assert!(!kept.enable_movies);
        assert!(kept.enable_series);
        assert_eq!(kept.stream_type, "m3u8");
        assert_eq!(kept.archive_duration, "7");
        assert!(!kept.load_epg);
        assert!(!kept.use_all_guides);
        // Identity and unshown state carry over.
        assert_eq!(kept.id, existing.id);
        assert_eq!(kept.kind, "xtream");
        assert_eq!(kept.created_at, existing.created_at);
        assert_eq!(kept.count, existing.count);
        // Whitespace-only is blank too (the add path trims).
        let kept_ws = apply_xtream_edit(&existing, &xtream_form("   ")).expect("ws keeps");
        assert_eq!(kept_ws.password, "stored-secret");
        // A filled password replaces the stored one.
        let replaced =
            apply_xtream_edit(&existing, &xtream_form("new-secret")).expect("filled replaces");
        assert_eq!(replaced.password, "new-secret");
        // Neither password ever appears in the frontend-bound view —
        // no password field at all, and no value leak.
        for pl in [&existing, &kept, &replaced] {
            let view_json = serde_json::to_string(&pl.to_public()).expect("view serializes");
            assert!(
                !view_json.contains("stored-secret") && !view_json.contains("new-secret"),
                "password must not leak into the view"
            );
            assert!(
                !view_json.contains("\"password\""),
                "view must have no password field"
            );
        }
        // Validation still applies on edit: empty name / username /
        // server are refused, and editing the wrong kind is refused.
        let mut form = xtream_form("");
        form.title = "  ".to_string();
        assert!(apply_xtream_edit(&existing, &form).is_err());
        let mut form = xtream_form("");
        form.username = String::new();
        assert!(apply_xtream_edit(&existing, &form).is_err());
        let mut form = xtream_form("");
        form.server = String::new();
        assert!(apply_xtream_edit(&existing, &form).is_err());
        assert!(apply_xtream_edit(&user_playlist(), &xtream_form("")).is_err());
    }

    #[test]
    fn m3u_edit_applies_form_and_preserves_the_rest() {
        // Free IPTV renamed only: still the Free IPTV playlist
        // (matched by URL), weekly interval and identity preserved.
        let seeded = free_iptv_playlist(1_764_600_000);
        let renamed = apply_m3u_edit(&seeded, "Sports (mine)", FREE_IPTV_URL, None, true)
            .expect("rename edits");
        assert_eq!(renamed.title, "Sports (mine)");
        assert_eq!(renamed.id, seeded.id);
        assert_eq!(renamed.created_at, seeded.created_at);
        assert_eq!(renamed.update_interval, "weekly");
        assert!(renamed.enabled);
        assert!(is_free_iptv_playlist(&renamed));
        // URL edited away: no longer Free IPTV, so Restore may
        // reappear (acceptable, by design) — and a custom User-Agent
        // turns the default-UA flag off, clearing it turns it back on.
        let moved = apply_m3u_edit(
            &seeded,
            "Other sports",
            "https://example.invalid/other.m3u",
            Some("MyPlayer/1.0"),
            true,
        )
        .expect("url edits");
        assert_eq!(moved.url, "https://example.invalid/other.m3u");
        assert_eq!(moved.user_agent, "MyPlayer/1.0");
        assert!(!moved.use_default_ua);
        assert!(!is_free_iptv_playlist(&moved));
        let cleared = apply_m3u_edit(&moved, "Other sports", &moved.url.clone(), Some(""), false)
            .expect("ua clears");
        assert!(cleared.user_agent.is_empty());
        assert!(cleared.use_default_ua);
        // "Turn on playlist" off in the edit form turns it off.
        assert!(!cleared.enabled);
        // Same validation as add; wrong kind refused.
        assert!(apply_m3u_edit(&seeded, "", FREE_IPTV_URL, None, true).is_err());
        assert!(apply_m3u_edit(&seeded, "Name", "", None, true).is_err());
        assert!(apply_m3u_edit(&seeded, "Name", "ftp://x/y.m3u", None, true).is_err());
        assert!(apply_m3u_edit(&xtream_playlist(), "Name", FREE_IPTV_URL, None, true).is_err());
    }

    #[test]
    fn refresh_due_rules() {
        let now = 1_800_000_000;
        let mut pl = free_iptv_playlist(now);
        // Never fetched (seeded, possibly offline first launch): due.
        assert!(refresh_due(&pl, now));
        // Fetched just now, weekly interval: not due.
        pl.updated_at = now;
        assert!(!refresh_due(&pl, now));
        assert!(!refresh_due(&pl, now + 6 * 86_400));
        // Interval elapsed: due.
        assert!(refresh_due(&pl, now + 7 * 86_400));
        // Turned off: never auto-refreshes, even if never fetched.
        pl.enabled = false;
        pl.updated_at = 0;
        assert!(!refresh_due(&pl, now));
        // "never" interval: not due even if never fetched.
        pl.enabled = true;
        pl.update_interval = "never".to_string();
        assert!(!refresh_due(&pl, now));
    }
}
