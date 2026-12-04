//! Network settings (persisted proxy) + per-channel latency probes.
//!
//! Proxy settings persist as `proxy.json` in the app-data dir
//! (`cache_dir`): `{enabled, kind, host, port, username, password}`.
//! The password is stored in plaintext at the same trust level as the
//! Xtream passwords in `vertex_iptv.json`, and — exactly like those —
//! it never reaches the frontend: `get_proxy_settings` reports only
//! `hasPassword`, and a blank password in `set_proxy_settings` keeps
//! the stored one. The password is never logged and never appears in
//! an error message (proxy URLs are built with the credentials inside,
//! so construction errors are reported generically).
//!
//! Applying settings rebuilds BOTH reqwest clients (the feed/resolve
//! `ApiClient` and the loopback proxy's upstream client) and swaps
//! them into their `RwLock`s: requests already in flight keep the old
//! client clone and finish on the old route, new requests use the new
//! one. Loopback upstreams always bypass the user proxy.
//!
//! Startup: `ApiClient::new` / `ProxyState::new` take no `cache_dir`
//! argument (their call sites in `main.rs` are fixed), so the
//! constructors read `proxy.json` from the app-data dir computed by
//! [`default_app_data_dir`], which mirrors `main.rs`'s own path logic
//! for identifier `tv.vertex.desktop` — the same directory `main.rs`
//! passes as `AppState::cache_dir`. The commands themselves always
//! use `state.cache_dir`.
//!
//! Absent vs disabled: with no `proxy.json` at all (never saved, or
//! unreadable/corrupt) the clients keep reqwest's default behaviour
//! and honour the system-proxy environment (`HTTP(S)_PROXY` /
//! `NO_PROXY`) — the behaviour the app has always had. Saving with
//! `enabled: false` is an explicit off: the rebuilt clients get
//! `.no_proxy()`, which overrides the system-proxy environment too.
//! Saving with `enabled: true` routes everything (except loopback)
//! through `Proxy::all` for the chosen kind.
//!
//! Latency + health: `channel_latency` probes EVERY stream of each
//! requested channel. A tokenless stream is feed-known offline (no
//! probe). A token-bearing stream is resolved through the normal
//! resolve chain (local decrypt, then tv_link — see `resolve.rs`)
//! without registering a loopback proxy session, a bare TCP connect
//! to the manifest host:port is timed (the latency badge), and the
//! manifest itself is fetched with the resolve's own headers,
//! reading only the first chunk. Health is `online` / `offline` /
//! `unknown` and classification is deliberately conservative:
//! offline needs sufficient evidence (tokenless, 403/404/410 on a
//! fresh resolve, an empty or HTML body where a manifest belongs,
//! or a refused TCP connect confirmed by a failed manifest
//! connect); timeouts, 5xx, resolve failures and anything ambiguous
//! stay `unknown` rather than a false offline. Results (including
//! unknowns) are cached per stream for 5 minutes; at most 12 probes
//! run at once across all calls (at most 4 against one manifest
//! host), at most 64 channels and 128 stream probes per call (the
//! rest come back unchecked for the next screenful). Every result
//! streams to the frontend the moment it lands as a
//! `latency:result` event (`partial: true` while a channel still
//! has streams in flight), so a chip never waits for the slowest
//! channel in its batch; the command's return value is the same
//! final results, for callers that only await. With a
//! user proxy enabled the direct TCP connect is skipped (it would
//! bypass the proxy and could false-offline) and the manifest fetch
//! through the proxied client decides alone. Resolved URLs and
//! headers are never logged and nothing about a probe is printed.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::State;

/// Persisted proxy settings file, in the app-data dir.
const PROXY_FILE: &str = "proxy.json";

/// Proxy settings as the frontend sees them, camelCase:
/// `{ enabled, kind, host, port, username, hasPassword }`.
/// `kind` is `"http"` or `"socks5"`. The stored password itself never
/// reaches the frontend — only whether one is set (`hasPassword`),
/// mirroring the Xtream password rule in `iptv.rs`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    pub enabled: bool,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub has_password: bool,
}

impl Default for ProxySettings {
    fn default() -> Self {
        ProxySettings {
            enabled: false,
            kind: "http".to_string(),
            host: String::new(),
            port: 8080,
            username: String::new(),
            has_password: false,
        }
    }
}

/// Proxy settings as the frontend sends them to `set_proxy_settings`
/// (one `settings` argument, camelCase fields). A `null` or blank
/// `password` keeps the stored password — the field always starts
/// blank in the UI because the stored one is never sent there.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettingsInput {
    pub enabled: bool,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
}

/// Proxy settings as stored in `proxy.json` (password included —
/// plaintext, same trust level as the Xtream passwords; never sent
/// to the frontend, never logged).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredProxySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

fn default_kind() -> String {
    "http".to_string()
}

fn default_port() -> u16 {
    8080
}

impl Default for StoredProxySettings {
    fn default() -> Self {
        StoredProxySettings {
            enabled: false,
            kind: default_kind(),
            host: String::new(),
            port: default_port(),
            username: String::new(),
            password: String::new(),
        }
    }
}

impl StoredProxySettings {
    /// The frontend view: same fields, password replaced by
    /// `has_password`.
    fn to_public(&self) -> ProxySettings {
        ProxySettings {
            enabled: self.enabled,
            kind: self.kind.clone(),
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            has_password: !self.password.is_empty(),
        }
    }
}

/// App data dir for identifier `tv.vertex.desktop`, mirroring
/// `main.rs`'s `default_app_data_dir` (which is where `cache_dir`
/// comes from). Duplicated here because the client constructors
/// (`ApiClient::new`, `ProxyState::new`) are called without a
/// `cache_dir` argument and must still find `proxy.json` at startup.
pub(crate) fn default_app_data_dir() -> PathBuf {
    const APP_IDENTIFIER: &str = "tv.vertex.desktop";
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(APP_IDENTIFIER)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Library/Application Support")
            .join(APP_IDENTIFIER)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            PathBuf::from(xdg).join(APP_IDENTIFIER)
        } else {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(".local/share")
                .join(APP_IDENTIFIER)
        }
    }
}

/// Load `proxy.json` from `cache_dir`. `None` when the file is absent
/// or unreadable/corrupt — the caller then keeps the system-proxy
/// environment behaviour (see the module docs for absent vs
/// explicitly disabled). File contents are never logged.
pub(crate) fn load_proxy_settings(cache_dir: &Path) -> Option<StoredProxySettings> {
    let text = std::fs::read_to_string(cache_dir.join(PROXY_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Whether a user proxy is currently enabled. Health probes use
/// this to avoid direct-TCP classification that would bypass the
/// proxy (see the module docs).
pub(crate) fn proxy_enabled(cache_dir: &Path) -> bool {
    load_proxy_settings(cache_dir).is_some_and(|s| s.enabled)
}

/// The settings the client constructors apply at startup, read from
/// the default app-data dir (see [`default_app_data_dir`]).
pub(crate) fn startup_proxy_settings() -> Option<StoredProxySettings> {
    load_proxy_settings(&default_app_data_dir())
}

/// Persist `proxy.json` in `cache_dir` (write-then-rename so a crash
/// mid-write cannot leave a truncated file with the password in it).
fn save_proxy_settings(cache_dir: &Path, settings: &StoredProxySettings) -> Result<(), String> {
    std::fs::create_dir_all(cache_dir)
        .map_err(|e| format!("could not create the app data directory: {e}"))?;
    let text = serde_json::to_string(settings)
        .map_err(|_| "could not serialize proxy settings".to_string())?;
    let tmp = cache_dir.join(format!("{PROXY_FILE}.tmp"));
    std::fs::write(&tmp, text).map_err(|e| format!("could not save proxy settings: {e}"))?;
    std::fs::rename(&tmp, cache_dir.join(PROXY_FILE))
        .map_err(|e| format!("could not save proxy settings: {e}"))
}

/// Validate a frontend submission and merge it over the stored
/// settings (blank password keeps the stored one, Xtream-style).
/// Strict checks (host/port) apply only when enabling — turning the
/// proxy off must always succeed, even with a half-filled form.
fn validate_proxy_input(
    input: &ProxySettingsInput,
    existing: &StoredProxySettings,
) -> Result<StoredProxySettings, String> {
    let kind = input.kind.trim().to_ascii_lowercase();
    if kind != "http" && kind != "socks5" {
        return Err("proxy kind must be http or socks5".to_string());
    }
    let host = input.host.trim().to_string();
    if host.contains("://") {
        return Err("proxy host must be a hostname or IP address, without a scheme".to_string());
    }
    if host
        .chars()
        .any(|c| c.is_whitespace() || "/?#@".contains(c))
    {
        return Err("proxy host contains invalid characters".to_string());
    }
    if host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_err() {
        // A colon is only valid inside an IPv6 literal; host:port in
        // the host field is a form mistake (the port has its own
        // field).
        return Err("proxy host must not contain a port — use the port field".to_string());
    }
    let username = input.username.trim().to_string();
    // Blank (after trimming, like the Xtream edit path) keeps the
    // stored password; a filled field replaces it.
    let password = match input.password.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => existing.password.clone(),
    };
    if input.enabled {
        if host.is_empty() {
            return Err("proxy host is required when the proxy is enabled".to_string());
        }
        if input.port == 0 {
            return Err("proxy port must be between 1 and 65535".to_string());
        }
        if username.is_empty() && !password.is_empty() {
            return Err("proxy username is required when a password is set".to_string());
        }
    }
    Ok(StoredProxySettings {
        enabled: input.enabled,
        kind,
        host,
        port: input.port,
        username,
        password,
    })
}

/// Build the proxy URL reqwest routes through:
/// `http://[user[:pass]@]host:port` or the `socks5://` form.
/// Credentials are percent-encoded by the URL parser. The returned
/// string contains the password — it must never be logged or put in
/// an error message.
fn proxy_url(settings: &StoredProxySettings) -> Result<String, String> {
    let host = settings.host.trim();
    // IPv6 literals need brackets in a URL authority.
    let host_part = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let mut url = url::Url::parse(&format!(
        "{}://{}:{}",
        settings.kind, host_part, settings.port
    ))
    .map_err(|_| "invalid proxy host or port".to_string())?;
    if !settings.username.is_empty() {
        url.set_username(&settings.username)
            .map_err(|_| "invalid proxy username".to_string())?;
        if !settings.password.is_empty() {
            url.set_password(Some(&settings.password))
                .map_err(|_| "invalid proxy password".to_string())?;
        }
    }
    Ok(url.to_string())
}

/// Apply proxy settings to a reqwest client builder.
///
/// * `None` (no `proxy.json`): builder untouched — reqwest honours
///   the system-proxy environment, as the app always has.
/// * Enabled: `Proxy::all` for the configured kind, with loopback
///   excluded (a local upstream must never detour via the proxy).
/// * Disabled (explicitly saved off): `.no_proxy()` — no proxy at
///   all, overriding the system-proxy environment.
pub(crate) fn apply_proxy_settings(
    builder: reqwest::ClientBuilder,
    settings: Option<&StoredProxySettings>,
) -> Result<reqwest::ClientBuilder, String> {
    let Some(settings) = settings else {
        return Ok(builder);
    };
    if !settings.enabled {
        return Ok(builder.no_proxy());
    }
    let url = proxy_url(settings)?;
    // The error from Proxy::all can embed the URL (with credentials),
    // so it is reported generically.
    let proxy = reqwest::Proxy::all(&url)
        .map_err(|_| "invalid proxy settings".to_string())?
        .no_proxy(reqwest::NoProxy::from_string("127.0.0.1,localhost,::1"));
    Ok(builder.proxy(proxy))
}

/// Current proxy settings for the Settings form (password never
/// included — see `hasPassword`).
#[tauri::command]
pub async fn get_proxy_settings(
    state: State<'_, crate::AppState>,
) -> Result<ProxySettings, String> {
    Ok(load_proxy_settings(&state.cache_dir)
        .map(|s| s.to_public())
        .unwrap_or_default())
}

/// Validate, persist and apply new proxy settings: both reqwest
/// clients are rebuilt first (so a bad configuration changes
/// nothing), then `proxy.json` is saved, then the new clients are
/// swapped in. In-flight requests keep the client they started with.
#[tauri::command]
pub async fn set_proxy_settings(
    state: State<'_, crate::AppState>,
    settings: ProxySettingsInput,
) -> Result<(), String> {
    let existing = load_proxy_settings(&state.cache_dir).unwrap_or_default();
    let stored = validate_proxy_input(&settings, &existing)?;
    // Build both clients before persisting or swapping anything: if
    // either build fails, the running clients and the file stay as
    // they were.
    let api_client = crate::feeds::build_api_client(Some(&stored))?;
    let proxy_client = crate::hls::build_proxy_client(Some(&stored))?;
    save_proxy_settings(&state.cache_dir, &stored)?;
    state.api.swap_client(api_client);
    state.proxy.swap_client(proxy_client);
    Ok(())
}

// ---------------------------------------------------------------------------
// Channel latency + stream health
// ---------------------------------------------------------------------------

/// Stream/channel health. Serialized to the frontend as the string
/// form (`"online"` / `"offline"` / `"unknown"`); see the module
/// docs for the classification rules. `Unknown` is the honest
/// default: inconclusive evidence never becomes a false offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Health {
    Online,
    Offline,
    Unknown,
}

impl Health {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Health::Online => "online",
            Health::Offline => "offline",
            Health::Unknown => "unknown",
        }
    }
}

/// One stream's health inside a channel result, camelCase:
/// `{ index, ms, health, checked }`. `index` is the feed stream
/// index (the same index `resolve_channel` takes). `checked` is
/// false when the per-call probe cap left this stream unprobed —
/// the UI re-asks soon instead of caching the gap for the TTL.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamHealth {
    pub index: usize,
    pub ms: Option<u32>,
    pub health: String,
    pub checked: bool,
}

/// One channel's (or IPTV item's) latency + health, camelCase:
/// `{ id, ms, health, streams }`. For a Krira channel `streams`
/// carries every stream's health and `health`/`ms` aggregate them
/// (offline only when every stream is offline; `ms` is the fastest
/// online stream's connect time). For an IPTV item `streams` is
/// empty and `health` is the host-level result. `ms` is `null`
/// when unmeasured — the UI shows no number then, never a fake one.
/// `partial` is true on a streamed snapshot taken while some of the
/// channel's streams are still being probed (those slots read
/// `checked: false` / unknown); the final result has it false.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLatency {
    pub id: String,
    pub ms: Option<u32>,
    pub health: String,
    pub streams: Vec<StreamHealth>,
    pub partial: bool,
}

impl ChannelLatency {
    /// Host-level result (IPTV): no per-stream breakdown.
    pub(crate) fn host(id: String, ms: Option<u32>, health: Health) -> Self {
        ChannelLatency {
            id,
            ms,
            health: health.as_str().to_string(),
            streams: Vec::new(),
            partial: false,
        }
    }

    fn unknown(id: String) -> Self {
        Self::host(id, None, Health::Unknown)
    }
}

/// Streamed per-result event: one channel/item verdict the moment
/// it lands, instead of the whole batch at the end. The frontend
/// listens for `latency:result` and repaints that one chip.
pub(crate) const LATENCY_RESULT_EVENT: &str = "latency:result";

/// `latency:result` payload, camelCase:
/// `{ kind, playlistId, result }` — `kind` is `"krira"` or
/// `"iptv"` (playlistId empty for Krira), `result` is one
/// [`ChannelLatency`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LatencyResultEvent {
    pub kind: String,
    pub playlist_id: String,
    pub result: ChannelLatency,
}

pub(crate) fn emit_latency_result(
    app: &tauri::AppHandle,
    kind: &str,
    playlist_id: &str,
    result: ChannelLatency,
) {
    use tauri::Emitter;
    let _ = app.emit(
        LATENCY_RESULT_EVENT,
        LatencyResultEvent {
            kind: kind.to_string(),
            playlist_id: playlist_id.to_string(),
            result,
        },
    );
}

/// Snapshot one channel from its stream slots: filled slots as-is,
/// pending slots as unchecked/unknown, aggregate over what is
/// known so far. `partial` while any slot is still pending. The
/// aggregate never invents offline: pending slots are unknown, so
/// offline still needs every stream proven offline.
fn channel_snapshot(id: &str, slots: &[Option<StreamHealth>]) -> ChannelLatency {
    let streams: Vec<StreamHealth> = slots
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            slot.clone().unwrap_or(StreamHealth {
                index,
                ms: None,
                health: Health::Unknown.as_str().to_string(),
                checked: false,
            })
        })
        .collect();
    let partial = slots.iter().any(|s| s.is_none());
    let (health, ms) = aggregate_health(&streams);
    ChannelLatency {
        id: id.to_string(),
        ms,
        health: health.as_str().to_string(),
        streams,
        partial,
    }
}

/// Aggregate per-stream health into the channel verdict: offline
/// only when there is at least one stream and every stream is
/// offline; online when at least one stream is online (mixed
/// counts are the UI's to render from `streams`); unknown
/// otherwise. `ms` is the fastest online stream's connect time.
fn aggregate_health(streams: &[StreamHealth]) -> (Health, Option<u32>) {
    if !streams.is_empty() && streams.iter().all(|s| s.health == Health::Offline.as_str()) {
        return (Health::Offline, None);
    }
    let online_ms = streams
        .iter()
        .filter(|s| s.health == Health::Online.as_str())
        .filter_map(|s| s.ms)
        .min();
    if streams.iter().any(|s| s.health == Health::Online.as_str()) {
        return (Health::Online, online_ms);
    }
    (Health::Unknown, None)
}

/// Max channel ids probed per `channel_latency` call; ids beyond
/// the cap come back unknown/unchecked (the frontend asks again
/// for the next screenful rather than one call resolving the
/// whole grid).
const LATENCY_MAX_IDS_PER_CALL: usize = 64;
/// Max distinct stream probes per call (identical tokens shared by
/// several channels/streams probe once). Streams past the cap
/// come back `checked: false`.
const HEALTH_MAX_STREAM_PROBES_PER_CALL: usize = 128;
/// Max probes running at once across ALL calls (visible batch +
/// background prefetch + periodic refresh share this one budget,
/// so parallel frontend calls cannot multiply the load). Each
/// probe is a resolve + a connect + a manifest fetch; 12 keeps a
/// screenful filling in about one probe-time instead of queuing
/// behind a 4-wide gate, without bursting a host.
const LATENCY_CONCURRENCY: usize = 12;
/// Max probes against one manifest host at once (per-host
/// politeness: a grid of channels on one CDN must not look like a
/// burst to that CDN).
const LATENCY_PER_HOST_CONCURRENCY: usize = 4;

/// The shared probe budget (see [`LATENCY_CONCURRENCY`]). Tokio's
/// semaphore wakes waiters FIFO, so jobs spawned first (the
/// visible cards, which the frontend sends first) probe first.
fn probe_budget() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static BUDGET: OnceLock<std::sync::Arc<tokio::sync::Semaphore>> = OnceLock::new();
    BUDGET.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(LATENCY_CONCURRENCY)))
}

/// Per-manifest-host probe budgets, keyed by lowercase host. Hosts
/// are few (CDNs), so the map stays small for the app's lifetime.
fn host_budget(host: &str) -> std::sync::Arc<tokio::sync::Semaphore> {
    static HOSTS: OnceLock<Mutex<HashMap<String, std::sync::Arc<tokio::sync::Semaphore>>>> =
        OnceLock::new();
    let hosts = HOSTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = hosts.lock().unwrap();
    map.entry(host.to_ascii_lowercase())
        .or_insert_with(|| {
            std::sync::Arc::new(tokio::sync::Semaphore::new(LATENCY_PER_HOST_CONCURRENCY))
        })
        .clone()
}
/// TCP connect timeout per probe.
const LATENCY_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Manifest fetch timeout per probe (headers + first chunk).
const HEALTH_MANIFEST_TIMEOUT: Duration = Duration::from_secs(6);
/// Whole-probe guard (resolve + connect + manifest): the resolve
/// chain's own per-request timeouts can stack past a minute on a
/// dead host, and a health badge is never worth that.
const LATENCY_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a probe result (online, offline or unknown) is reused.
const LATENCY_CACHE_TTL: Duration = Duration::from_secs(300);

/// One probe's outcome, as cached per (channel id, stream index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProbeOutcome {
    ms: Option<u32>,
    health: Health,
}

impl ProbeOutcome {
    fn unknown() -> Self {
        ProbeOutcome {
            ms: None,
            health: Health::Unknown,
        }
    }
}

/// Per-stream probe cache: (channel id, stream index) -> outcome.
/// Unknowns are cached too, so an inconclusive stream is not
/// re-resolved on every grid render; the TTL bounds staleness and
/// the frontend's periodic refresh re-probes after it.
type LatencyCacheMap = HashMap<(String, usize), (ProbeOutcome, Instant)>;
type LatencyCache = Mutex<LatencyCacheMap>;

fn latency_cache() -> &'static LatencyCache {
    static CACHE: OnceLock<LatencyCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn latency_cache_get(
    cache: &mut LatencyCacheMap,
    key: &(String, usize),
    now: Instant,
) -> Option<ProbeOutcome> {
    match cache.get(key) {
        Some((outcome, at)) if now.duration_since(*at) < LATENCY_CACHE_TTL => Some(*outcome),
        Some(_) => {
            cache.remove(key);
            None
        }
        None => None,
    }
}

fn latency_cache_put(
    cache: &mut LatencyCacheMap,
    key: (String, usize),
    outcome: ProbeOutcome,
    now: Instant,
) {
    // Bound growth from one-off channels: sweep expired entries
    // once the cache is large.
    if cache.len() > 1024 {
        cache.retain(|_, (_, at)| now.duration_since(*at) < LATENCY_CACHE_TTL);
    }
    cache.insert(key, (outcome, now));
}

/// Outcome of the bare TCP connect to the manifest host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TcpOutcome {
    /// Connected; connect time in ms (the latency badge value).
    Connected(u32),
    /// Every resolved address refused the connection — the port is
    /// closed. Strong evidence, still confirmed by the manifest
    /// fetch before it can classify offline (a proxy-only network
    /// refuses direct connects to perfectly healthy hosts).
    Refused,
    /// DNS failure, timeout, or any other connect error:
    /// inconclusive on its own.
    Failed,
    /// Not attempted (user proxy enabled — a direct connect would
    /// bypass it).
    Skipped,
}

/// Time a bare TCP connect to `host:port` (DNS resolved first, not
/// timed — the badge is about the stream host's responsiveness,
/// and the resolve step already paid the lookup for its own
/// requests). Tries each resolved address until one connects.
async fn tcp_connect_probe(host: &str, port: u16, timeout: Duration) -> TcpOutcome {
    let addrs: Vec<std::net::SocketAddr> = match tokio::net::lookup_host((host, port)).await {
        Ok(addrs) => addrs.collect(),
        Err(_) => return TcpOutcome::Failed,
    };
    if addrs.is_empty() {
        return TcpOutcome::Failed;
    }
    let mut all_refused = true;
    for addr in addrs {
        let started = Instant::now();
        match tokio::time::timeout(timeout, tokio::net::TcpStream::connect(addr)).await {
            Ok(Ok(_stream)) => {
                let micros = started.elapsed().as_micros();
                // Round to the nearest millisecond; a sub-ms connect
                // still reports 1 rather than a fake-looking 0.
                return TcpOutcome::Connected(((micros + 500) / 1000).max(1) as u32);
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => continue,
            _ => all_refused = false,
        }
    }
    if all_refused {
        TcpOutcome::Refused
    } else {
        TcpOutcome::Failed
    }
}

/// What the manifest fetch produced.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ManifestOutcome {
    /// An HTTP response arrived. `body` is the first chunk (capped)
    /// or `None` when the body could not be read at all.
    Response {
        status: u16,
        body: Option<Vec<u8>>,
        content_type: String,
    },
    /// The request never connected (refused / DNS / TLS connect
    /// phase). Combined with a refused TCP probe this is the
    /// host-down evidence; alone it stays unknown.
    ConnectFailed,
    /// Timeout or any other fetch failure: inconclusive.
    Failed,
}

/// Sniff a 200/206 body for stream evidence. Manifest signatures
/// (HLS `#EXTM3U`, DASH `<MPD`), raw TS sync bytes and MP4 `ftyp`
/// are online; an empty body or an HTML page where a manifest
/// belongs is offline (a block/error page is not a stream, and
/// the player would fail on it identically); anything else is
/// unknown rather than guessed.
fn sniff_stream_body(body: &[u8], content_type: &str) -> Health {
    if body.is_empty() {
        return Health::Offline;
    }
    // TS: sync byte 0x47, repeated at the 188-byte packet stride
    // when the chunk is long enough to check.
    if body[0] == 0x47 && (body.len() <= 188 || body[188] == 0x47) {
        return Health::Online;
    }
    // MP4/MOV family: box type at offset 4.
    if body.len() >= 8 && &body[4..8] == b"ftyp" {
        return Health::Online;
    }
    let text = String::from_utf8_lossy(&body[..body.len().min(4096)]);
    let head = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_ascii_lowercase();
    if head.starts_with("#extm3u") || head[..head.len().min(1024)].contains("<mpd") {
        return Health::Online;
    }
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        return Health::Offline;
    }
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("text/html") {
        return Health::Offline;
    }
    if ct.contains("mpegurl") || ct.contains("dash+xml") || ct.starts_with("video/") {
        return Health::Online;
    }
    Health::Unknown
}

/// Classify a manifest HTTP response. 403/404/410 on a fresh
/// resolve with the player's own headers is sufficient evidence
/// of offline (the same verdict the play race already applies);
/// 401, other 4xx and 5xx stay unknown — they can be transient or
/// an auth nuance the player might still satisfy.
fn classify_manifest_response(status: u16, body: Option<&[u8]>, content_type: &str) -> Health {
    match status {
        403 | 404 | 410 => Health::Offline,
        200 | 206 => match body {
            Some(bytes) => sniff_stream_body(bytes, content_type),
            None => Health::Unknown,
        },
        _ => Health::Unknown,
    }
}

/// Combine the TCP and manifest evidence into the stream verdict.
fn classify_probe(tcp: TcpOutcome, manifest: &ManifestOutcome) -> Health {
    match manifest {
        ManifestOutcome::Response {
            status,
            body,
            content_type,
        } => classify_manifest_response(*status, body.as_deref(), content_type),
        ManifestOutcome::ConnectFailed => {
            if tcp == TcpOutcome::Refused {
                Health::Offline
            } else {
                Health::Unknown
            }
        }
        ManifestOutcome::Failed => Health::Unknown,
    }
}

/// Probe one resolved stream URL: time the TCP connect (unless a
/// user proxy is enabled) and fetch the manifest with the
/// resolve's headers, reading only the first chunk — segments are
/// never fetched and a raw-TS stream is dropped after one chunk,
/// so probing a gridful of channels stays a handful of small
/// requests. The URL and headers are never logged.
async fn probe_resolved_stream(
    client: &reqwest::Client,
    url: &str,
    headers: &HashMap<String, String>,
    proxy_enabled: bool,
    manifest_timeout: Duration,
) -> ProbeOutcome {
    let Ok(parsed) = ::url::Url::parse(url) else {
        return ProbeOutcome::unknown();
    };
    let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) else {
        return ProbeOutcome::unknown();
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    // Per-host politeness: at most a few probes touch one manifest
    // host at once, however many channels share it.
    let _host_permit = host_budget(host).acquire_owned().await.ok();
    // The timed TCP connect and the manifest fetch run CONCURRENTLY
    // (they used to be serial, so every probe paid connect time on
    // top of fetch time). Classification is unchanged: it combines
    // both outcomes exactly as before.
    let tcp_probe = async {
        if proxy_enabled {
            TcpOutcome::Skipped
        } else {
            tcp_connect_probe(host, port, LATENCY_CONNECT_TIMEOUT).await
        }
    };
    let manifest_probe = async {
        let mut request = client.get(url).timeout(manifest_timeout);
        for (name, value) in headers {
            // Hop-by-hop / authority headers from the resolve would
            // break or misroute this fetch; everything else (UA,
            // Referer, Origin, Cookie, custom auth) goes through so
            // the answer matches what playback would get.
            if name.eq_ignore_ascii_case("host")
                || name.eq_ignore_ascii_case("content-length")
                || name.eq_ignore_ascii_case("connection")
            {
                continue;
            }
            if let (Ok(n), Ok(v)) = (
                reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                reqwest::header::HeaderValue::from_str(value),
            ) {
                request = request.header(n, v);
            }
        }
        match request.send().await {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let content_type = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                // First chunk only, capped for the sniff; dropping the
                // response here closes a live TS stream immediately.
                let body = match resp.chunk().await {
                    Ok(Some(chunk)) => Some(chunk[..chunk.len().min(8192)].to_vec()),
                    Ok(None) => Some(Vec::new()),
                    Err(_) => None,
                };
                ManifestOutcome::Response {
                    status,
                    body,
                    content_type,
                }
            }
            Err(e) if e.is_connect() => ManifestOutcome::ConnectFailed,
            Err(_) => ManifestOutcome::Failed,
        }
    };
    let (tcp, manifest) = tokio::join!(tcp_probe, manifest_probe);
    let ms = match tcp {
        TcpOutcome::Connected(ms) => Some(ms),
        _ => None,
    };
    ProbeOutcome {
        ms,
        health: classify_probe(tcp, &manifest),
    }
}

/// Probe one channel stream: resolve its token to a manifest URL
/// (detached resolver snapshot — the shared resolver lock is never
/// held across the network), then probe the resolved stream. A
/// resolve failure is inconclusive (dynamic keys, a mirror hiccup
/// or a stale token can all cause one while the stream itself is
/// fine), so it classifies unknown, never offline.
async fn probe_channel_stream(
    client: &reqwest::Client,
    cfg: &crate::feeds::RuntimeConfig,
    snapshot: crate::resolve::ResolverState,
    token: &str,
    proxy_enabled: bool,
) -> ProbeOutcome {
    let Ok((url, headers)) =
        crate::resolve::resolve_token_detached(client, cfg, snapshot, token).await
    else {
        return ProbeOutcome::unknown();
    };
    probe_resolved_stream(
        client,
        &url,
        &headers,
        proxy_enabled,
        HEALTH_MANIFEST_TIMEOUT,
    )
    .await
}

/// Latency + health per channel id (see the module docs). Unknown
/// channels come back `health: "unknown"` with no streams; the
/// batch as a whole only errors when the channels feed itself
/// cannot load.
#[tauri::command]
pub async fn channel_latency(
    app: tauri::AppHandle,
    state: State<'_, crate::AppState>,
    channel_ids: Vec<String>,
) -> Result<Vec<ChannelLatency>, String> {
    // Distinct ids in caller order, split at the per-call cap.
    let mut distinct: Vec<String> = Vec::new();
    for id in &channel_ids {
        if !distinct.contains(id) {
            distinct.push(id.clone());
        }
    }
    let capped: Vec<String> = distinct
        .iter()
        .take(LATENCY_MAX_IDS_PER_CALL)
        .cloned()
        .collect();
    let (feed_streams, cfg) = crate::resolve::channel_streams_and_config(&state, &capped).await?;
    let proxy_enabled = proxy_enabled(&state.cache_dir);
    let now = Instant::now();

    // Per-channel stream slots, filled from the feed (tokenless),
    // the cache, or a probe. Probe jobs dedupe by token: the same
    // stream listed under several channels probes once.
    let mut slots: HashMap<String, Vec<Option<StreamHealth>>> = HashMap::new();
    let mut jobs: Vec<(String, Vec<(String, usize)>)> = Vec::new();
    let mut job_index: HashMap<String, usize> = HashMap::new();
    {
        let mut cache = latency_cache().lock().unwrap();
        for id in &capped {
            let Some(list) = feed_streams.get(id) else {
                continue;
            };
            let mut channel_slots: Vec<Option<StreamHealth>> = Vec::with_capacity(list.len());
            for (index, token) in list.iter().enumerate() {
                let Some(token) = token else {
                    // Listed without a token: feed-known offline.
                    channel_slots.push(Some(StreamHealth {
                        index,
                        ms: None,
                        health: Health::Offline.as_str().to_string(),
                        checked: true,
                    }));
                    continue;
                };
                if let Some(outcome) = latency_cache_get(&mut cache, &(id.clone(), index), now) {
                    channel_slots.push(Some(StreamHealth {
                        index,
                        ms: outcome.ms,
                        health: outcome.health.as_str().to_string(),
                        checked: true,
                    }));
                    continue;
                }
                channel_slots.push(None);
                match job_index.get(token) {
                    Some(&at) => jobs[at].1.push((id.clone(), index)),
                    None => {
                        job_index.insert(token.clone(), jobs.len());
                        jobs.push((token.clone(), vec![(id.clone(), index)]));
                    }
                }
            }
            slots.insert(id.clone(), channel_slots);
        }
    }
    // Streams past the probe cap stay unchecked for the next call.
    if jobs.len() > HEALTH_MAX_STREAM_PROBES_PER_CALL {
        for (_, targets) in jobs.drain(HEALTH_MAX_STREAM_PROBES_PER_CALL..) {
            for (id, index) in targets {
                if let Some(channel_slots) = slots.get_mut(&id) {
                    channel_slots[index] = Some(StreamHealth {
                        index,
                        ms: None,
                        health: Health::Unknown.as_str().to_string(),
                        checked: false,
                    });
                }
            }
        }
    }

    // Stream what is already known (cache hits + tokenless streams)
    // BEFORE any probe runs: revisiting the page, or a channel with
    // one cached stream, paints instantly instead of waiting for
    // the slowest probe in the batch.
    for id in &capped {
        if let Some(channel_slots) = slots.get(id) {
            if channel_slots
                .iter()
                .any(|s| s.as_ref().is_some_and(|s| s.checked))
            {
                emit_latency_result(&app, "krira", "", channel_snapshot(id, channel_slots));
            }
        }
    }

    if !jobs.is_empty() {
        // One resolver snapshot cloned per probe; the dynamic-key
        // refresh (if any) happens once here, not per probe.
        let mut snapshot = { state.resolver.lock().await.clone() };
        let client = state.api.client();
        crate::resolve::prepare_latency_snapshot(&client, &cfg, &mut snapshot).await;
        // Every job spawns now and queues on the shared probe
        // budget (FIFO: caller order = visible cards first). No
        // chunk barrier: a finished probe frees its slot at once
        // and its channel snapshot streams to the UI immediately,
        // however slow its neighbours are.
        let mut tasks = tokio::task::JoinSet::new();
        for (token, targets) in jobs {
            let snapshot = snapshot.clone();
            let client = client.clone();
            let cfg = cfg.clone();
            let budget = probe_budget().clone();
            tasks.spawn(async move {
                let _permit = budget.acquire_owned().await.ok();
                let outcome = tokio::time::timeout(
                    LATENCY_PROBE_TIMEOUT,
                    probe_channel_stream(&client, &cfg, snapshot, &token, proxy_enabled),
                )
                .await
                .unwrap_or_else(|_| ProbeOutcome::unknown());
                (targets, outcome)
            });
        }
        while let Some(joined) = tasks.join_next().await {
            let Ok((targets, outcome)) = joined else {
                continue;
            };
            let mut touched: Vec<String> = Vec::new();
            {
                let mut cache = latency_cache().lock().unwrap();
                for (id, index) in targets {
                    latency_cache_put(&mut cache, (id.clone(), index), outcome, Instant::now());
                    if let Some(channel_slots) = slots.get_mut(&id) {
                        channel_slots[index] = Some(StreamHealth {
                            index,
                            ms: outcome.ms,
                            health: outcome.health.as_str().to_string(),
                            checked: true,
                        });
                    }
                    if !touched.contains(&id) {
                        touched.push(id);
                    }
                }
            }
            for id in touched {
                if let Some(channel_slots) = slots.get(&id) {
                    emit_latency_result(&app, "krira", "", channel_snapshot(&id, channel_slots));
                }
            }
        }
    }

    let mut results: HashMap<String, ChannelLatency> = HashMap::new();
    for id in &capped {
        let Some(channel_slots) = slots.remove(id) else {
            results.insert(id.clone(), ChannelLatency::unknown(id.clone()));
            continue;
        };
        results.insert(id.clone(), channel_snapshot(id, &channel_slots));
    }
    Ok(channel_ids
        .into_iter()
        .map(|id| {
            results
                .get(&id)
                .cloned()
                .unwrap_or_else(|| ChannelLatency::unknown(id))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(enabled: bool, kind: &str, host: &str, port: u16) -> ProxySettingsInput {
        ProxySettingsInput {
            enabled,
            kind: kind.to_string(),
            host: host.to_string(),
            port,
            username: String::new(),
            password: None,
        }
    }

    #[test]
    fn proxy_url_construction_http_socks5_and_auth() {
        let mut s = StoredProxySettings {
            enabled: true,
            kind: "http".to_string(),
            host: "proxy.example.com".to_string(),
            port: 8080,
            username: String::new(),
            password: String::new(),
        };
        assert_eq!(proxy_url(&s).unwrap(), "http://proxy.example.com:8080/");
        s.kind = "socks5".to_string();
        s.port = 1080;
        assert_eq!(proxy_url(&s).unwrap(), "socks5://proxy.example.com:1080");
        // Credentials are percent-encoded, never spliced raw.
        s.username = "user@corp".to_string();
        s.password = "p@ss:word/1".to_string();
        let url = proxy_url(&s).unwrap();
        assert!(
            url.starts_with("socks5://user%40corp:p%40ss%3Aword%2F1@"),
            "{url}"
        );
        // IPv6 literal hosts get brackets.
        s.username.clear();
        s.password.clear();
        s.host = "::1".to_string();
        assert_eq!(proxy_url(&s).unwrap(), "socks5://[::1]:1080");
    }

    #[test]
    fn validate_rejects_bad_kind_host_and_port_when_enabled() {
        let existing = StoredProxySettings::default();
        assert!(validate_proxy_input(&input(true, "ftp", "h", 8080), &existing).is_err());
        assert!(validate_proxy_input(&input(true, "http", "", 8080), &existing).is_err());
        assert!(validate_proxy_input(&input(true, "http", "h", 0), &existing).is_err());
        assert!(validate_proxy_input(&input(true, "http", "http://h", 8080), &existing).is_err());
        assert!(validate_proxy_input(&input(true, "http", "h:8080", 8080), &existing).is_err());
        assert!(validate_proxy_input(&input(true, "SOCKS5", "h", 1080), &existing).is_ok());
        // Turning off always succeeds, even with an empty form.
        assert!(validate_proxy_input(&input(false, "http", "", 0), &existing).is_ok());
    }

    #[test]
    fn blank_password_keeps_stored_password() {
        let existing = StoredProxySettings {
            password: "stored-secret".to_string(),
            ..StoredProxySettings::default()
        };
        let mut form = input(true, "http", "proxy.example.com", 8080);
        form.username = "user".to_string();
        // null password keeps, blank keeps, filled replaces.
        let kept = validate_proxy_input(&form, &existing).unwrap();
        assert_eq!(kept.password, "stored-secret");
        form.password = Some("   ".to_string());
        let kept = validate_proxy_input(&form, &existing).unwrap();
        assert_eq!(kept.password, "stored-secret");
        form.password = Some("new-secret".to_string());
        let replaced = validate_proxy_input(&form, &existing).unwrap();
        assert_eq!(replaced.password, "new-secret");
        // A stored password with the username cleared is refused
        // while enabling (it would build a broken proxy URL).
        form.username.clear();
        form.password = None;
        assert!(validate_proxy_input(&form, &existing).is_err());
    }

    #[test]
    fn proxy_settings_persistence_round_trip() {
        let dir = std::env::temp_dir().join("vertex-net-test-proxy-roundtrip");
        let _ = std::fs::remove_dir_all(&dir);
        // Absent file -> None (system-proxy behaviour).
        assert!(load_proxy_settings(&dir).is_none());
        let stored = StoredProxySettings {
            enabled: true,
            kind: "socks5".to_string(),
            host: "proxy.example.com".to_string(),
            port: 1080,
            username: "user".to_string(),
            password: "secret".to_string(),
        };
        save_proxy_settings(&dir, &stored).unwrap();
        let loaded = load_proxy_settings(&dir).expect("saved settings load");
        assert!(loaded.enabled);
        assert_eq!(loaded.kind, "socks5");
        assert_eq!(loaded.host, "proxy.example.com");
        assert_eq!(loaded.port, 1080);
        assert_eq!(loaded.username, "user");
        assert_eq!(loaded.password, "secret");
        // The public view never carries the password.
        let public = serde_json::to_value(loaded.to_public()).unwrap();
        assert_eq!(public["hasPassword"], serde_json::json!(true));
        assert!(public.get("password").is_none());
        // Corrupt file -> None, not a panic or a half-applied proxy.
        std::fs::write(dir.join(PROXY_FILE), "not json").unwrap();
        assert!(load_proxy_settings(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_proxy_settings_builds_for_each_state() {
        // Absent: builder untouched (system proxy honoured).
        assert!(apply_proxy_settings(reqwest::Client::builder(), None).is_ok());
        // Explicitly disabled: .no_proxy().
        let disabled = StoredProxySettings::default();
        let client = apply_proxy_settings(reqwest::Client::builder(), Some(&disabled))
            .unwrap()
            .build()
            .unwrap();
        drop(client);
        // Enabled http + socks5 with auth both build.
        for kind in ["http", "socks5"] {
            let enabled = StoredProxySettings {
                enabled: true,
                kind: kind.to_string(),
                host: "127.0.0.1".to_string(),
                port: 18080,
                username: "user".to_string(),
                password: "secret".to_string(),
            };
            apply_proxy_settings(reqwest::Client::builder(), Some(&enabled))
                .unwrap()
                .build()
                .unwrap();
        }
    }

    /// End-to-end through a tiny local HTTP proxy fixture: a client
    /// built from enabled settings must send the request to the
    /// proxy (absolute-URI form), and the same client with the proxy
    /// disabled must go direct. Loopback upstreams bypass the proxy
    /// by design, so the fixture target is a non-loopback name that
    /// only the fake proxy "resolves" — it answers without ever
    /// connecting onwards.
    #[tokio::test]
    async fn enabled_proxy_routes_through_local_fixture() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let seen2 = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let seen = std::sync::Arc::clone(&seen2);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    seen.lock().unwrap().push(head);
                    let body = "via-proxy";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let enabled = StoredProxySettings {
            enabled: true,
            kind: "http".to_string(),
            host: "127.0.0.1".to_string(),
            port: proxy_port,
            username: "user".to_string(),
            password: "secret".to_string(),
        };
        let client = apply_proxy_settings(reqwest::Client::builder(), Some(&enabled))
            .unwrap()
            .build()
            .unwrap();
        let body = client
            .get("http://fixture.invalid/hello")
            .send()
            .await
            .expect("proxied request")
            .text()
            .await
            .expect("proxied body");
        assert_eq!(body, "via-proxy");
        let heads = seen.lock().unwrap().clone();
        assert_eq!(heads.len(), 1);
        // Absolute-URI request line + Proxy-Authorization prove the
        // request really went through the configured proxy with auth.
        assert!(
            heads[0].starts_with("GET http://fixture.invalid/hello"),
            "{}",
            heads[0].lines().next().unwrap_or("")
        );
        assert!(
            heads[0]
                .to_ascii_lowercase()
                .contains("proxy-authorization: basic"),
            "proxy auth header present"
        );
    }

    #[tokio::test]
    async fn tcp_connect_probe_measures_loopback_and_reports_refused() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        match tcp_connect_probe("127.0.0.1", port, LATENCY_CONNECT_TIMEOUT).await {
            TcpOutcome::Connected(ms) => assert!(ms < 3000),
            other => panic!("loopback connect measured, got {other:?}"),
        }
        // A port nothing listens on (listener dropped) is refused —
        // distinct from a timeout/DNS failure, which stay Failed.
        drop(listener);
        assert_eq!(
            tcp_connect_probe("127.0.0.1", port, LATENCY_CONNECT_TIMEOUT).await,
            TcpOutcome::Refused
        );
    }

    fn stream(index: usize, health: Health, ms: Option<u32>) -> StreamHealth {
        StreamHealth {
            index,
            ms,
            health: health.as_str().to_string(),
            checked: true,
        }
    }

    #[test]
    fn aggregate_health_offline_only_when_every_stream_offline() {
        // All offline -> offline, no ms.
        let (h, ms) = aggregate_health(&[
            stream(0, Health::Offline, None),
            stream(1, Health::Offline, Some(12)),
        ]);
        assert_eq!((h, ms), (Health::Offline, None));
        // Mixed: one online is enough; ms is the fastest online.
        let (h, ms) = aggregate_health(&[
            stream(0, Health::Offline, None),
            stream(1, Health::Online, Some(90)),
            stream(2, Health::Online, Some(40)),
        ]);
        assert_eq!((h, ms), (Health::Online, Some(40)));
        // Offline + unknown is NOT offline (the unknown may play).
        let (h, _) = aggregate_health(&[
            stream(0, Health::Offline, None),
            stream(1, Health::Unknown, None),
        ]);
        assert_eq!(h, Health::Unknown);
        // No streams / all unknown -> unknown.
        assert_eq!(aggregate_health(&[]).0, Health::Unknown);
        assert_eq!(
            aggregate_health(&[stream(0, Health::Unknown, None)]).0,
            Health::Unknown
        );
        // Online without a measured ms (proxy path) stays online.
        let (h, ms) = aggregate_health(&[stream(0, Health::Online, None)]);
        assert_eq!((h, ms), (Health::Online, None));
    }

    #[test]
    fn classify_manifest_response_is_conservative() {
        let hls = b"#EXTM3U\n#EXT-X-VERSION:3\n";
        // Sufficient evidence of offline.
        for status in [403, 404, 410] {
            assert_eq!(
                classify_manifest_response(status, Some(b"nope"), "text/plain"),
                Health::Offline,
                "status {status}"
            );
        }
        assert_eq!(
            classify_manifest_response(200, Some(b""), "application/vnd.apple.mpegurl"),
            Health::Offline,
            "empty manifest"
        );
        assert_eq!(
            classify_manifest_response(
                200,
                Some(b"<!DOCTYPE html><html>blocked</html>"),
                "text/html"
            ),
            Health::Offline,
            "HTML block page"
        );
        // Online evidence.
        assert_eq!(
            classify_manifest_response(200, Some(hls), "application/vnd.apple.mpegurl"),
            Health::Online
        );
        assert_eq!(
            classify_manifest_response(206, Some(hls), ""),
            Health::Online
        );
        assert_eq!(
            classify_manifest_response(
                200,
                Some(b"<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash\"></MPD>"),
                "application/dash+xml"
            ),
            Health::Online
        );
        let mut ts = vec![0u8; 376];
        ts[0] = 0x47;
        ts[188] = 0x47;
        assert_eq!(
            classify_manifest_response(200, Some(&ts), "video/mp2t"),
            Health::Online
        );
        // Inconclusive stays unknown: 5xx, 401, unrecognised body,
        // unreadable body.
        for status in [401, 429, 500, 502, 503] {
            assert_eq!(
                classify_manifest_response(status, Some(b"err"), "text/plain"),
                Health::Unknown,
                "status {status}"
            );
        }
        assert_eq!(
            classify_manifest_response(
                200,
                Some(b"\x00\x01\x02garbage"),
                "application/octet-stream"
            ),
            Health::Unknown
        );
        assert_eq!(
            classify_manifest_response(200, None, "application/vnd.apple.mpegurl"),
            Health::Unknown
        );
    }

    #[test]
    fn classify_probe_needs_refused_plus_connect_failure_for_host_down() {
        // Refused TCP confirmed by a failed manifest connect.
        assert_eq!(
            classify_probe(TcpOutcome::Refused, &ManifestOutcome::ConnectFailed),
            Health::Offline
        );
        // Either signal alone is inconclusive.
        assert_eq!(
            classify_probe(TcpOutcome::Failed, &ManifestOutcome::ConnectFailed),
            Health::Unknown
        );
        assert_eq!(
            classify_probe(TcpOutcome::Skipped, &ManifestOutcome::ConnectFailed),
            Health::Unknown,
            "proxy path: connect failure may be the proxy"
        );
        assert_eq!(
            classify_probe(TcpOutcome::Refused, &ManifestOutcome::Failed),
            Health::Unknown,
            "manifest timeout after refused TCP stays unknown"
        );
        // A manifest answer decides on its own, whatever TCP said.
        let ok = ManifestOutcome::Response {
            status: 200,
            body: Some(b"#EXTM3U\n".to_vec()),
            content_type: "application/vnd.apple.mpegurl".to_string(),
        };
        assert_eq!(classify_probe(TcpOutcome::Refused, &ok), Health::Online);
        assert_eq!(classify_probe(TcpOutcome::Skipped, &ok), Health::Online);
    }

    #[test]
    fn latency_cache_hits_expires_and_caches_unknowns() {
        let mut cache: LatencyCacheMap = HashMap::new();
        let key = ("ch-1".to_string(), 0usize);
        let t0 = Instant::now();
        assert_eq!(latency_cache_get(&mut cache, &key, t0), None);
        let online = ProbeOutcome {
            ms: Some(42),
            health: Health::Online,
        };
        latency_cache_put(&mut cache, key.clone(), online, t0);
        assert_eq!(latency_cache_get(&mut cache, &key, t0), Some(online));
        // A different stream index is a different entry.
        assert_eq!(
            latency_cache_get(&mut cache, &("ch-1".to_string(), 1), t0),
            None
        );
        let later = t0 + LATENCY_CACHE_TTL + Duration::from_secs(1);
        assert_eq!(latency_cache_get(&mut cache, &key, later), None);
        // Unknowns are cached too (no re-probe storm), then expire
        // so the periodic refresh re-checks them.
        latency_cache_put(&mut cache, key.clone(), ProbeOutcome::unknown(), t0);
        assert_eq!(
            latency_cache_get(&mut cache, &key, t0),
            Some(ProbeOutcome::unknown())
        );
        assert_eq!(latency_cache_get(&mut cache, &key, later), None);
    }

    #[test]
    fn channel_snapshot_partial_never_false_offline() {
        let slot = |index: usize, ms: Option<u32>, health: Health| {
            Some(StreamHealth {
                index,
                ms,
                health: health.as_str().to_string(),
                checked: true,
            })
        };
        // One stream landed online, one still probing: partial,
        // ms already shown.
        let snap = channel_snapshot("c1", &[slot(0, Some(90), Health::Online), None]);
        assert!(snap.partial);
        assert_eq!(snap.health, "online");
        assert_eq!(snap.ms, Some(90));
        assert!(!snap.streams[1].checked);
        // One offline + one pending: NOT offline (pending may play).
        let snap = channel_snapshot("c1", &[slot(0, None, Health::Offline), None]);
        assert!(snap.partial);
        assert_eq!(snap.health, "unknown");
        // All landed: final, offline only when every stream is.
        let snap = channel_snapshot(
            "c1",
            &[
                slot(0, None, Health::Offline),
                slot(1, None, Health::Offline),
            ],
        );
        assert!(!snap.partial);
        assert_eq!(snap.health, "offline");
        assert_eq!(snap.ms, None);
    }

    #[test]
    fn host_budget_is_shared_per_host_case_insensitively() {
        let a = host_budget("CDN.Example.test");
        let b = host_budget("cdn.example.test");
        let c = host_budget("other.example.test");
        assert!(std::sync::Arc::ptr_eq(&a, &b), "same host, same budget");
        assert!(
            !std::sync::Arc::ptr_eq(&a, &c),
            "different host, own budget"
        );
        assert_eq!(a.available_permits(), LATENCY_PER_HOST_CONCURRENCY);
        assert_eq!(
            probe_budget().available_permits(),
            LATENCY_CONCURRENCY,
            "shared budget starts full"
        );
    }

    #[test]
    fn latency_result_event_serializes_camel_case() {
        let ev = LatencyResultEvent {
            kind: "iptv".to_string(),
            playlist_id: "pl1".to_string(),
            result: ChannelLatency::host("ch-1".to_string(), Some(42), Health::Online),
        };
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["kind"], "iptv");
        assert_eq!(v["playlistId"], "pl1");
        assert_eq!(v["result"]["id"], "ch-1");
        assert_eq!(v["result"]["ms"], 42);
        assert_eq!(v["result"]["health"], "online");
        assert_eq!(v["result"]["partial"], false);
    }

    /// Local HTTP fixture for probe_resolved_stream: routes by
    /// path, optionally requiring a header. Loopback only.
    async fn spawn_manifest_fixture() -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = head
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();
                    let (status, ct, body): (&str, &str, &str) = match path.as_str() {
                        "/ok.m3u8" => (
                            "200 OK",
                            "application/vnd.apple.mpegurl",
                            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6,\nseg.ts\n",
                        ),
                        "/gone.m3u8" => ("404 Not Found", "text/plain", "gone"),
                        "/blocked.m3u8" => ("403 Forbidden", "text/plain", "blocked"),
                        "/html.m3u8" => (
                            "200 OK",
                            "text/html",
                            "<!DOCTYPE html><html>geo blocked</html>",
                        ),
                        "/empty.m3u8" => ("200 OK", "application/vnd.apple.mpegurl", ""),
                        "/sick.m3u8" => ("503 Service Unavailable", "text/plain", "sick"),
                        "/gated.m3u8" => {
                            if head.to_ascii_lowercase().contains("x-fixture-auth: yes") {
                                ("200 OK", "application/vnd.apple.mpegurl", "#EXTM3U\n")
                            } else {
                                ("403 Forbidden", "text/plain", "no header")
                            }
                        }
                        "/hang.m3u8" => {
                            tokio::time::sleep(Duration::from_secs(30)).await;
                            ("200 OK", "application/vnd.apple.mpegurl", "#EXTM3U\n")
                        }
                        _ => ("404 Not Found", "text/plain", "unknown path"),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn probe_resolved_stream_classifies_fixture_manifests() {
        let port = spawn_manifest_fixture().await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let no_headers: HashMap<String, String> = HashMap::new();
        let probe = |path: &str, headers: HashMap<String, String>, proxy: bool| {
            let client = client.clone();
            let url = format!("http://127.0.0.1:{port}{path}");
            async move {
                probe_resolved_stream(&client, &url, &headers, proxy, Duration::from_millis(400))
                    .await
            }
        };
        // Healthy manifest: online with a measured connect time.
        let ok = probe("/ok.m3u8", no_headers.clone(), false).await;
        assert_eq!(ok.health, Health::Online);
        assert!(ok.ms.is_some(), "connect time measured");
        // Known-dead / blocked / HTML / empty: offline.
        for path in ["/gone.m3u8", "/blocked.m3u8", "/html.m3u8", "/empty.m3u8"] {
            assert_eq!(
                probe(path, no_headers.clone(), false).await.health,
                Health::Offline,
                "{path}"
            );
        }
        // 5xx and a hanging manifest: unknown, never false offline.
        assert_eq!(
            probe("/sick.m3u8", no_headers.clone(), false).await.health,
            Health::Unknown
        );
        assert_eq!(
            probe("/hang.m3u8", no_headers.clone(), false).await.health,
            Health::Unknown
        );
        // Resolve headers are sent (player-equivalent probe): the
        // gated manifest is offline without them, online with.
        assert_eq!(
            probe("/gated.m3u8", no_headers.clone(), false).await.health,
            Health::Offline
        );
        let mut gated = HashMap::new();
        gated.insert("X-Fixture-Auth".to_string(), "yes".to_string());
        assert_eq!(
            probe("/gated.m3u8", gated, false).await.health,
            Health::Online
        );
        // Proxy path: no direct TCP, manifest still decides, ms
        // stays unmeasured rather than fake.
        let via_proxy = probe("/ok.m3u8", no_headers, true).await;
        assert_eq!(via_proxy.health, Health::Online);
        assert_eq!(via_proxy.ms, None);
    }

    #[tokio::test]
    async fn probe_resolved_stream_closed_port_offline_only_when_direct() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}/dead.m3u8");
        let headers: HashMap<String, String> = HashMap::new();
        // Direct: refused TCP + failed manifest connect = offline.
        let direct =
            probe_resolved_stream(&client, &url, &headers, false, Duration::from_millis(400)).await;
        assert_eq!(direct.health, Health::Offline);
        assert_eq!(direct.ms, None);
        // Proxy-enabled: the same failure may be the proxy's, so it
        // stays unknown.
        let proxied =
            probe_resolved_stream(&client, &url, &headers, true, Duration::from_millis(400)).await;
        assert_eq!(proxied.health, Health::Unknown);
    }
    /// End-to-end through a tiny local SOCKS5 fixture (no-auth
    /// CONNECT, relaying to a local HTTP target): a client built
    /// from enabled socks5 settings must reach a name only the
    /// proxy can "resolve".
    #[tokio::test]
    async fn enabled_socks5_proxy_routes_through_local_fixture() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // HTTP target.
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = target.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = target.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let body = "via-socks5";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        // SOCKS5 proxy: greeting + CONNECT, then relay to the target
        // regardless of the requested name.
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = proxy.local_addr().unwrap().port();
        let connects = std::sync::Arc::new(Mutex::new(0usize));
        let connects2 = std::sync::Arc::clone(&connects);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = proxy.accept().await else {
                    break;
                };
                let connects = std::sync::Arc::clone(&connects2);
                tokio::spawn(async move {
                    // Greeting: VER, NMETHODS, METHODS...
                    let mut head = [0u8; 2];
                    if sock.read_exact(&mut head).await.is_err() {
                        return;
                    }
                    let mut methods = vec![0u8; head[1] as usize];
                    if sock.read_exact(&mut methods).await.is_err() {
                        return;
                    }
                    if sock.write_all(&[5, 0]).await.is_err() {
                        return;
                    }
                    // Request: VER, CMD, RSV, ATYP, DST, PORT.
                    let mut req = [0u8; 4];
                    if sock.read_exact(&mut req).await.is_err() {
                        return;
                    }
                    let addr_len = match req[3] {
                        1 => 4,
                        3 => {
                            let mut len = [0u8; 1];
                            if sock.read_exact(&mut len).await.is_err() {
                                return;
                            }
                            len[0] as usize
                        }
                        4 => 16,
                        _ => return,
                    };
                    let mut addr = vec![0u8; addr_len + 2];
                    if sock.read_exact(&mut addr).await.is_err() {
                        return;
                    }
                    *connects.lock().unwrap() += 1;
                    let Ok(mut upstream) =
                        tokio::net::TcpStream::connect(("127.0.0.1", target_port)).await
                    else {
                        return;
                    };
                    // Success reply: VER, REP=0, RSV, ATYP=1, BND, PORT.
                    if sock
                        .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let _ = tokio::io::copy_bidirectional(&mut sock, &mut upstream).await;
                });
            }
        });
        let enabled = StoredProxySettings {
            enabled: true,
            kind: "socks5".to_string(),
            host: "127.0.0.1".to_string(),
            port: proxy_port,
            username: String::new(),
            password: String::new(),
        };
        let client = apply_proxy_settings(reqwest::Client::builder(), Some(&enabled))
            .unwrap()
            .build()
            .unwrap();
        let body = client
            .get("http://fixture.invalid/hello")
            .send()
            .await
            .expect("socks5 request")
            .text()
            .await
            .expect("socks5 body");
        assert_eq!(body, "via-socks5");
        assert_eq!(*connects.lock().unwrap(), 1);
    }
}
