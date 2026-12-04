//! Loopback proxy: HLS playlists, DASH manifests and MP4 passthrough.
//!
//! The resolved stream URL must **never** leave Rust memory. The proxy
//! holds it server-side, keyed by a random opaque token: the frontend
//! only ever sees `http://127.0.0.1:<port>/hls?token=<opaque>`.
//! Every URL inside a playlist / manifest is rewritten to a fresh
//! sub-token URL, so segments, keys and variants are also resolved
//! server-side. Nothing in a proxy URL contains the upstream URL.
//!
//! Live facts (verified 2026-12-02): resolved live events are **DASH
//! MPDs**, resolved channels are **HLS**, resolved highlights are
//! **MP4**. The proxy therefore rewrites both HLS playlists and DASH
//! manifests. DASH `SegmentTemplate` URLs carry `$Number$` / `$Time$` /
//! `$RepresentationID$` / `$Bandwidth$` placeholders: the rewritten
//! proxy URL keeps those placeholders as query values
//! (`&n=$Number$…`) so dash.js substitutes them per segment and the
//! proxy substitutes the same values into the stored upstream template
//! — the upstream URL itself never appears in the manifest the player
//! sees. MP4 is passed through with `Range` forwarding so the video
//! element can seek.

use rand::Rng;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::resolve::DrmInfo;

/// Stream kind, sniffed from the resolved URL (`resolve.rs`) and used
/// by the frontend to pick hls.js / dash.js / a plain `<video>` /
/// mpegts.js (raw MPEG-TS, which no browser plays natively).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamKind {
    Hls,
    Dash,
    Mp4,
    /// Raw MPEG-TS (`.ts`): played with the vendored mpegts.js, which
    /// transmuxes to fMP4 over MSE. The proxy streams it through as
    /// media (not a manifest).
    Ts,
    Unknown,
}

impl StreamKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            StreamKind::Hls => "hls",
            StreamKind::Dash => "dash",
            StreamKind::Mp4 => "mp4",
            StreamKind::Ts => "ts",
            StreamKind::Unknown => "unknown",
        }
    }
}

/// One playback session: the resolved manifest / media URL plus the
/// headers the resolve step said to send (e.g. from iptv resolve).
/// `drm` is the ClearKey material parsed out of the resolved URL
/// (memory only, never logged): when present, the proxy injects a
/// ClearKey `ContentProtection` element into the served MPD so dash.js
/// selects the ClearKey key system for the locally supplied keys.
#[derive(Debug, Clone)]
pub struct Session {
    pub upstream: String,
    pub headers: HashMap<String, String>,
    pub kind: StreamKind,
    pub drm: Option<DrmInfo>,
}

/// One sub-resource inside a playlist / manifest: a concrete URL or a
/// DASH template URL (with `$…$` placeholders).
#[derive(Debug, Clone)]
pub struct Resource {
    pub upstream: String,
    pub headers: HashMap<String, String>,
    /// Master token this resource belongs to (for eviction).
    pub master: String,
}

/// Shared proxy state. `std::sync::Mutex` is used (not tokio's) because
/// playlist rewriting registers sub-tokens from inside a sync closure;
/// the critical sections are single HashMap operations. The upstream
/// client sits in an `RwLock` so the proxy settings (`net.rs`) can
/// rebuild and swap it at runtime — [`ProxyState::client`] clones
/// the current client, and a stream already in flight keeps the
/// clone it started with.
pub struct ProxyState {
    client: std::sync::RwLock<reqwest::Client>,
    pub port: Mutex<Option<u16>>,
    pub sessions: Mutex<HashMap<String, Session>>,
    pub resources: Mutex<HashMap<String, Resource>>,
    /// Downloaded-highlight files served on `/file?token=…` (see
    /// `register_file_session`): opaque token -> local MP4 path.
    /// Shares the session `order` LRU with `sessions`, so file
    /// sessions evict exactly like stream sessions.
    pub files: Mutex<HashMap<String, std::path::PathBuf>>,
    pub order: Mutex<VecDeque<String>>,
    /// Resource tokens in least-recently-used order (front = oldest).
    /// Registration, dedupe hits and proxy fetches move a token to
    /// the back, so eviction never takes a token the player is
    /// actively reloading (e.g. the variant playlist URL hls.js
    /// holds for the whole session).
    pub resource_order: Mutex<VecDeque<String>>,
}

impl ProxyState {
    /// Build with the persisted proxy settings applied, read from
    /// the default app-data dir (the constructor takes no
    /// `cache_dir`; see `net::default_app_data_dir` and the matching
    /// note on `feeds::ApiClient::new`). An unbuildable stored
    /// configuration falls back to the system-proxy behaviour
    /// rather than panicking.
    pub fn new() -> Self {
        let settings = crate::net::startup_proxy_settings();
        let client = build_proxy_client(settings.as_ref()).unwrap_or_else(|_| {
            eprintln!("[vertex] stored proxy settings are invalid, using system proxy");
            build_proxy_client(None).expect("reqwest client builds")
        });
        Self {
            client: std::sync::RwLock::new(client),
            port: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
            resources: Mutex::new(HashMap::new()),
            files: Mutex::new(HashMap::new()),
            order: Mutex::new(VecDeque::new()),
            resource_order: Mutex::new(VecDeque::new()),
        }
    }

    /// The current upstream client (a clone; see the struct docs).
    pub fn client(&self) -> reqwest::Client {
        self.client.read().unwrap().clone()
    }

    /// Swap in a rebuilt client (proxy settings changed). Streams
    /// already holding a clone finish on the old route.
    pub fn swap_client(&self, client: reqwest::Client) {
        *self.client.write().unwrap() = client;
    }
}

/// Build the loopback proxy's upstream client with the given proxy
/// settings applied (`None` = no saved settings, system proxy
/// honoured; see `net::apply_proxy_settings`). Split out of
/// `ProxyState::new` so `set_proxy_settings` can build the
/// replacement before swapping, and so the highlight downloader can
/// stream through the same client shape.
pub(crate) fn build_proxy_client(
    settings: Option<&crate::net::StoredProxySettings>,
) -> Result<reqwest::Client, String> {
    // Upstream hosts gate on the User-Agent (a bare reqwest UA gets
    // a 403 from several stream hosts); the proxy sends the same
    // browser UA as the feed/resolve client.
    // NO total client timeout: reqwest's total deadline covers the
    // whole body, and a live MPEG-TS upstream is an infinite body —
    // the old 30 s client timeout (and the 20 s per-request one) cut
    // every custom-IPTV .ts stream ~20 s in, measured on a local
    // fixture (error at 20.02 s). Instead: a connect timeout plus a
    // read-idle timeout (resets after every successful read, so a
    // flowing live stream never trips it, a stalled one does).
    // Finite bodies keep per-request total timeouts —
    // `SEGMENT_TIMEOUT_SECS` / `MANIFEST_TIMEOUT_SECS` (see
    // `upstream_total_timeout`).
    crate::net::apply_proxy_settings(
        reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .read_timeout(std::time::Duration::from_secs(READ_IDLE_TIMEOUT_SECS))
            .user_agent(crate::feeds::CHROME_UA),
        settings,
    )?
    .build()
    .map_err(|_| "could not build the HTTP client".to_string())
}

/// Max playback sessions kept (oldest evicted with its resources).
const MAX_SESSIONS: usize = 8;
/// Max sub-resources kept (oldest session's resources evicted first).
const MAX_RESOURCES: usize = 4096;

fn random_token() -> String {
    let bytes: [u8; 16] = rand::thread_rng().gen();
    hex::encode(bytes)
}

pub fn proxy_base(state: &ProxyState) -> String {
    let port = state.port.lock().map(|p| p.unwrap_or(0)).unwrap_or(0);
    format!("http://127.0.0.1:{port}")
}

/// Register a resolved URL as a new playback session. Returns
/// `(proxy_url, token)`; the proxy URL is loopback-only and contains
/// no part of the upstream URL. `drm` is the key material parsed out
/// of the resolved URL (memory only); it is kept on the session so the
/// MPD served for it can advertise ClearKey (see
/// `inject_clearkey_protection`).
pub fn register_session(
    state: &ProxyState,
    upstream: String,
    headers: HashMap<String, String>,
    kind: StreamKind,
    drm: Option<DrmInfo>,
) -> (String, String) {
    let token = random_token();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.insert(
            token.clone(),
            Session {
                upstream,
                headers,
                kind,
                drm,
            },
        );
    }
    push_session_order(state, &token);
    (format!("{}/hls?token={token}", proxy_base(state)), token)
}

/// Register a downloaded highlight file as a playback session.
/// Returns `(proxy_url, token)` with the same opaque-token shape as
/// stream sessions — `http://127.0.0.1:<port>/file?token=…` — so
/// the frontend never sees the on-disk path. File sessions share
/// the session LRU (`order`) and evict exactly like stream
/// sessions; serving is local disk reads with Range support (see
/// `serve_file`).
pub fn register_file_session(state: &ProxyState, path: std::path::PathBuf) -> (String, String) {
    let token = random_token();
    {
        let mut files = state.files.lock().unwrap();
        files.insert(token.clone(), path);
    }
    push_session_order(state, &token);
    (format!("{}/file?token={token}", proxy_base(state)), token)
}

/// Append a session token to the LRU order and evict the oldest
/// sessions (stream or file) past `MAX_SESSIONS`, with their
/// sub-resources. Locks are taken one at a time (never nested
/// across maps): the old code held `order` while locking
/// `resources` here and held `resources` while locking `order` in
/// register_resource — a lock-order inversion waiting for two
/// concurrent rewrites.
fn push_session_order(state: &ProxyState, token: &str) {
    let mut evicted: Vec<String> = Vec::new();
    {
        let mut order = state.order.lock().unwrap();
        order.push_back(token.to_string());
        while order.len() > MAX_SESSIONS {
            if let Some(old) = order.pop_front() {
                evicted.push(old);
            }
        }
    }
    if !evicted.is_empty() {
        {
            let mut sessions = state.sessions.lock().unwrap();
            for old in &evicted {
                sessions.remove(old);
            }
        }
        {
            let mut files = state.files.lock().unwrap();
            for old in &evicted {
                files.remove(old);
            }
        }
        let mut resources = state.resources.lock().unwrap();
        let mut resource_order = state.resource_order.lock().unwrap();
        let before = resources.len();
        resources.retain(|_, r| !evicted.contains(&r.master));
        if resources.len() != before {
            resource_order.retain(|t| resources.contains_key(t));
        }
    }
}

/// Move a resource token to the back of the LRU order (most recently
/// used). Caller must hold `resource_order`.
fn touch_resource_order(order: &mut VecDeque<String>, token: &str) {
    order.retain(|t| t != token);
    order.push_back(token.to_string());
}

/// Register one sub-resource URL (concrete or DASH template) under a
/// master token. Returns the sub-token.
///
/// Two fixes over the original (custom-IPTV mid-stream 404s):
/// - Dedupe: re-registering the same (master, upstream) — every
///   playlist reload rewrites the same variant/segment lines —
///   returns the existing token instead of minting a new one, so a
///   long session no longer burns through the resource cap.
/// - Eviction is LRU one-by-one and prefers other sessions' oldest
///   resources; the old code evicted the OLDEST session's resources
///   wholesale, which for a single IPTV session meant wiping its
///   own just-issued tokens at the cap (measured: 410 of 600
///   same-URL variant tokens dead, total collapsing below the cap),
///   so segment fetches started 404ing mid-stream.
pub fn register_resource(
    state: &ProxyState,
    master: &str,
    upstream: String,
    headers: HashMap<String, String>,
) -> String {
    let mut resources = state.resources.lock().unwrap();
    let mut resource_order = state.resource_order.lock().unwrap();
    // Dedupe hit: same master + upstream already registered.
    if let Some((existing, _)) = resources
        .iter()
        .find(|(_, r)| r.master == master && r.upstream == upstream)
    {
        let existing = existing.clone();
        touch_resource_order(&mut resource_order, &existing);
        return existing;
    }
    while resources.len() >= MAX_RESOURCES {
        // Victim: least-recently-used resource of a session other
        // than the one registering; only when every resource belongs
        // to the registering session does its own oldest go. A token
        // issued or fetched recently sits at the back and survives.
        let victim = resource_order
            .iter()
            .find(|t| {
                resources
                    .get(*t)
                    .map(|r| r.master != master)
                    .unwrap_or(false)
            })
            .cloned()
            .or_else(|| resource_order.front().cloned());
        match victim {
            Some(v) => {
                resources.remove(&v);
                resource_order.retain(|t| t != &v);
            }
            None => break, // order empty but map full: cannot happen; bail
        }
    }
    let token = random_token();
    resources.insert(
        token.clone(),
        Resource {
            upstream,
            headers,
            master: master.to_string(),
        },
    );
    resource_order.push_back(token.clone());
    token
}

/// Mark a session and (for sub-resources) its token as recently used:
/// the playing session must be the last thing eviction touches, even
/// while other sessions register resources (race prefetches, channel
/// hops, recovery re-resolves).
fn touch_session_and_resource(state: &ProxyState, master: &str, resource: Option<&str>) {
    {
        let mut order = state.order.lock().unwrap();
        if order.iter().any(|t| t == master) {
            order.retain(|t| t != master);
            order.push_back(master.to_string());
        }
    }
    if let Some(token) = resource {
        let mut resource_order = state.resource_order.lock().unwrap();
        touch_resource_order(&mut resource_order, token);
    }
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// Resolve `uri` (relative or absolute) against the playlist it came
/// from. Same-origin relative URLs inherit the base's query string
/// (tokenized hosts authenticate every same-origin request with it).
pub fn resolve_url(base: &str, uri: &str) -> String {
    match url::Url::parse(base).and_then(|b| b.join(uri)) {
        Ok(mut u) => {
            if u.query().is_none() {
                if let Ok(b) = url::Url::parse(base) {
                    if b.origin() == u.origin() {
                        if let Some(q) = b.query() {
                            u.set_query(Some(q));
                        }
                    }
                }
            }
            u.to_string()
        }
        Err(_) => uri.to_string(),
    }
}

/// True when the fetched body looks like a plaintext HLS playlist.
/// Non-ASCII content is fine — channel/group titles in playlists are
/// routinely UTF-8 (and a BOM may precede `#EXTM3U`); the old
/// all-ASCII requirement rejected those playlists outright, so they
/// were served to the player unrewritten. Lossy decoding keeps a
/// stray invalid byte in a title from failing the check; the
/// `#EXTM3U` prefix itself is ASCII and must match exactly.
pub fn looks_like_playlist(body: &[u8]) -> bool {
    if body.len() > 1_048_576 {
        return false;
    }
    let text = String::from_utf8_lossy(body);
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with("#EXTM3U")
}

/// True when the fetched body looks like a DASH manifest. Same
/// non-ASCII tolerance as `looks_like_playlist` (manifest labels /
/// titles are UTF-8 in the wild).
pub fn looks_like_mpd(body: &[u8]) -> bool {
    if body.len() > 1_048_576 {
        return false;
    }
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with("<MPD") || (trimmed.starts_with("<?xml") && text.contains("<MPD"))
}

/// Sniff a resolved URL's kind from its first bytes: `#EXTM3U` -> HLS,
/// `<MPD` -> DASH, `ftyp` box at offset 4 -> MP4, `0x47` MPEG-TS sync
/// byte at offset 0 -> raw TS, else Unknown.
pub fn sniff_kind(first_bytes: &[u8]) -> StreamKind {
    if looks_like_playlist(first_bytes) {
        StreamKind::Hls
    } else if looks_like_mpd(first_bytes) {
        StreamKind::Dash
    } else if first_bytes.len() >= 8 && &first_bytes[4..8] == b"ftyp" {
        StreamKind::Mp4
    } else if first_bytes.len() >= 189 && first_bytes[0] == 0x47 && first_bytes[188] == 0x47 {
        // MPEG-TS sync byte at offset 0, repeated at the 188-byte
        // packet boundary. A body shorter than one full packet cannot
        // prove TS (a lone 0x47 is just the letter 'G'), so it stays
        // Unknown — the ranged sniff always fetches 8 KiB.
        StreamKind::Ts
    } else {
        StreamKind::Unknown
    }
}

/// Rewrite every URI inside an HLS playlist to a proxy URL, via the
/// caller's `proxy_url_for` (which registers the absolute URL and
/// returns its token URL). Handles bare URI lines and `URI="..."`
/// attributes (`#EXT-X-KEY`, `#EXT-X-MEDIA`).
pub fn rewrite_playlist(
    text: &str,
    base_url: &str,
    proxy_url_for: &mut dyn FnMut(&str) -> String,
) -> String {
    let mut out = String::with_capacity(text.len() + 256);
    for line in text.lines() {
        if line.starts_with('#') {
            out.push_str(&rewrite_uri_attributes(line, base_url, proxy_url_for));
        } else if line.trim().is_empty() {
            // keep blank lines as-is
        } else {
            let abs = resolve_url(base_url, line.trim());
            out.push_str(&proxy_url_for(&abs));
        }
        out.push('\n');
    }
    out
}

fn rewrite_uri_attributes(
    line: &str,
    base_url: &str,
    proxy_url_for: &mut dyn FnMut(&str) -> String,
) -> String {
    let mut out = String::with_capacity(line.len() + 128);
    let mut rest = line;
    loop {
        match rest.find("URI=\"") {
            Some(idx) => {
                let after = &rest[idx + 5..];
                match after.find('"') {
                    Some(end) => {
                        let uri = &after[..end];
                        let abs = resolve_url(base_url, uri);
                        out.push_str(&rest[..idx + 5]);
                        out.push_str(&proxy_url_for(&abs));
                        out.push('"');
                        rest = &after[end + 1..];
                    }
                    None => {
                        out.push_str(rest);
                        break;
                    }
                }
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

/// DASH template variables, in the order they appear in the
/// SegmentTemplate spec. `proxy_url_for_template` receives the
/// template URL plus the variable names present in it.
const TEMPLATE_VARS: [(&str, &str); 4] = [
    ("$Number$", "n"),
    ("$Time$", "t"),
    ("$RepresentationID$", "r"),
    ("$Bandwidth$", "b"),
];

fn template_vars_present(url: &str) -> Vec<&'static str> {
    TEMPLATE_VARS
        .iter()
        .filter(|(var, _)| url.contains(var))
        .map(|(_, param)| *param)
        .collect()
}

/// Substitute DASH template variables from the proxy query params:
/// `n` -> `$Number$`, `t` -> `$Time$`, `r` -> `$RepresentationID$`,
/// `b` -> `$Bandwidth$`. Missing params leave the placeholder in place.
pub fn substitute_template(template: &str, params: &HashMap<String, String>) -> String {
    let mut out = template.to_string();
    for (var, param) in TEMPLATE_VARS {
        if let Some(v) = params.get(param) {
            out = out.replace(var, v);
        }
    }
    out
}

/// Escape a string for insertion into MPD XML, as an attribute value
/// or as element text. A raw `&` is invalid XML — a strict parser
/// (ffmpeg) rejects the whole manifest — so template proxy URLs like
/// `…/hls?token=…&n=$Number$&t=$Time$` must be escaped before they
/// are inserted. `&` is escaped first so the entities introduced
/// below are not escaped themselves. dash.js parses the MPD with a
/// real XML parser, so `&amp;` decodes back to `&` when it fetches
/// the URL.
pub fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Rewrite a DASH manifest so every media URL goes through the proxy:
/// `<BaseURL>` elements, `media=` / `initialization=` /
/// `sourceURL=` attributes. Template URLs (containing `$…$`) go
/// through `proxy_url_for_template` with their variable names;
/// concrete URLs through `proxy_url_for`.
pub fn rewrite_mpd(
    text: &str,
    base_url: &str,
    proxy_url_for: &mut dyn FnMut(&str) -> String,
    proxy_url_for_template: &mut dyn FnMut(&str, &[&str]) -> String,
) -> String {
    let out = rewrite_attributes(
        text,
        base_url,
        proxy_url_for,
        proxy_url_for_template,
        &["media=\"", "initialization=\"", "sourceURL=\""],
    );
    // <BaseURL>…</BaseURL> elements (may carry attributes on the tag).
    // Single left-to-right scan: the rewritten content must not be
    // re-scanned, or the same element would be wrapped again and again.
    let mut scanned = String::with_capacity(out.len() + 256);
    let mut rest = out.as_str();
    while let Some(start) = rest.find("<BaseURL") {
        let Some(tag_end) = rest[start..].find('>') else {
            break;
        };
        let content_start = start + tag_end + 1;
        let Some(close_rel) = rest[content_start..].find("</BaseURL>") else {
            break;
        };
        let content_end = content_start + close_rel;
        let raw = rest[content_start..content_end].trim().to_string();
        if raw.is_empty() {
            break;
        }
        let abs = resolve_url(base_url, &raw);
        let replacement = if template_vars_present(&abs).is_empty() {
            proxy_url_for(&abs)
        } else {
            let vars = template_vars_present(&abs);
            proxy_url_for_template(&abs, &vars)
        };
        scanned.push_str(&rest[..content_start]);
        scanned.push_str(&escape_xml(&replacement));
        rest = &rest[content_end..];
    }
    scanned.push_str(rest);
    scanned
}

fn rewrite_attributes(
    text: &str,
    base_url: &str,
    proxy_url_for: &mut dyn FnMut(&str) -> String,
    proxy_url_for_template: &mut dyn FnMut(&str, &[&str]) -> String,
    attr_prefixes: &[&str],
) -> String {
    let mut out = String::with_capacity(text.len() + 256);
    let mut rest = text;
    loop {
        // Find the earliest attribute occurrence among the prefixes.
        let mut found: Option<(usize, &str)> = None;
        for prefix in attr_prefixes {
            if let Some(idx) = rest.find(prefix) {
                if found.map(|(i, _)| idx < i).unwrap_or(true) {
                    found = Some((idx, prefix));
                }
            }
        }
        let Some((idx, prefix)) = found else {
            out.push_str(rest);
            break;
        };
        let after = &rest[idx + prefix.len()..];
        let Some(end) = after.find('"') else {
            out.push_str(rest);
            break;
        };
        let uri = &after[..end];
        let abs = resolve_url(base_url, uri);
        let replacement = if template_vars_present(&abs).is_empty() {
            proxy_url_for(&abs)
        } else {
            let vars = template_vars_present(&abs);
            proxy_url_for_template(&abs, &vars)
        };
        out.push_str(&rest[..idx + prefix.len()]);
        out.push_str(&escape_xml(&replacement));
        out.push('"');
        rest = &after[end + 1..];
    }
    out
}

/// ClearKey `ContentProtection` element (EME ClearKey system ID
/// `e2719d58-a985-b3c9-781a-b030af78d30e`) injected into encrypted
/// AdaptationSets. dash.js only offers a key system as a candidate
/// when the manifest advertises its schemeIdUri — these streams
/// advertise Widevine + PlayReady but the keys are ClearKey, so the
/// MPD as served must advertise ClearKey too, or dash.js would try
/// Widevine (no CDM, no license server) and never reach the locally
/// supplied keys. The Widevine/PlayReady elements are kept: with
/// protection data present, dash.js tries the ClearKey candidate
/// first (and the non-standard PlayReady UUID never matches dash.js's
/// PlayReady system anyway).
const CLEARKEY_CONTENT_PROTECTION: &str =
    "<ContentProtection schemeIdUri=\"urn:uuid:e2719d58-a985-b3c9-781a-b030af78d30e\"/>";

/// Insert a ClearKey `ContentProtection` element into every
/// `<AdaptationSet>` block that already contains a `ContentProtection`
/// element (i.e. every encrypted set, video and audio). Sets without
/// one are clear and left alone, and a set that already advertises
/// ClearKey is left alone (idempotent). Single left-to-right scan,
/// like `rewrite_mpd`'s BaseURL pass.
pub fn inject_clearkey_protection(mpd: &str) -> String {
    let mut scanned = String::with_capacity(mpd.len() + 256);
    let mut rest = mpd;
    while let Some(start) = rest.find("<AdaptationSet") {
        let Some(tag_end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start..start + tag_end];
        let self_closing = tag.trim_end().ends_with('/');
        let content_start = start + tag_end + 1;
        if self_closing {
            scanned.push_str(&rest[..content_start]);
            rest = &rest[content_start..];
            continue;
        }
        let Some(close_rel) = rest[content_start..].find("</AdaptationSet>") else {
            break;
        };
        let content_end = content_start + close_rel;
        let block = &rest[content_start..content_end];
        let needs_it = block.contains("<ContentProtection")
            && !block.contains("e2719d58-a985-b3c9-781a-b030af78d30e")
            && !block.contains("1077efec-c0b2-4d02-acee-3c1e52e2fb4b");
        scanned.push_str(&rest[..content_start]);
        if needs_it {
            scanned.push_str(CLEARKEY_CONTENT_PROTECTION);
        }
        rest = &rest[content_start..];
    }
    scanned.push_str(rest);
    scanned
}

// ---------------------------------------------------------------------------
// Loopback proxy server
// ---------------------------------------------------------------------------

/// Start the loopback proxy on 127.0.0.1:0 (OS picks a free port).
/// Returns the port. Runs until the process exits.
pub async fn start_proxy(state: Arc<ProxyState>) -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("could not bind loopback proxy: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    *state.port.lock().unwrap() = Some(port);
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let st = Arc::clone(&state);
                    tokio::spawn(async move {
                        if let Err(e) = handle_conn(stream, st).await {
                            eprintln!("[vertex-proxy] connection error: {e}");
                        }
                    });
                }
                Err(e) => {
                    eprintln!("[vertex-proxy] accept error: {e}");
                    break;
                }
            }
        }
    });
    Ok(port)
}

struct UpstreamTarget {
    upstream: String,
    headers: HashMap<String, String>,
    /// Master token, for registering sub-resources under it.
    master: String,
    /// True when the upstream URL is a playlist / manifest (a
    /// master HLS/DASH session, or a sub-resource ending in
    /// `.m3u8` / `.mpd`): manifests get the longer upstream
    /// timeout and are always buffered for rewriting.
    is_manifest: bool,
    /// True for a master raw-MPEG-TS session (custom-IPTV `.ts`):
    /// the upstream body is an infinite live stream, so it must NOT
    /// get a total-body timeout (see `upstream_total_timeout`).
    is_live_ts: bool,
}

/// Upstream timeout for media segments: matches dash.js
/// `fragmentRequestTimeout` (20 s) so a hung segment fails fast
/// instead of blocking a segment slot for a minute.
const SEGMENT_TIMEOUT_SECS: u64 = 20;
/// Upstream timeout for playlists / manifests (30 s).
const MANIFEST_TIMEOUT_SECS: u64 = 30;
/// TCP/TLS connect timeout for every upstream fetch.
const CONNECT_TIMEOUT_SECS: u64 = 10;
/// Read-idle timeout: no bytes for this long = stalled upstream.
/// Resets after every successful read, so it bounds stalls without
/// bounding total stream duration (live TS runs for hours).
const READ_IDLE_TIMEOUT_SECS: u64 = 20;

/// Total-body deadline for one upstream fetch, if any. Manifests and
/// segments are finite bodies and keep their deadlines; a live TS
/// master stream is infinite and gets none — connect + read-idle
/// timeouts on the client bound it instead. (The old code applied
/// the 20 s segment deadline to live TS too, cutting every custom
/// IPTV .ts channel ~20 s after it started playing.)
fn upstream_total_timeout(is_manifest: bool, is_live_ts: bool) -> Option<std::time::Duration> {
    if is_live_ts {
        None
    } else if is_manifest {
        Some(std::time::Duration::from_secs(MANIFEST_TIMEOUT_SECS))
    } else {
        Some(std::time::Duration::from_secs(SEGMENT_TIMEOUT_SECS))
    }
}
/// Idle time after which a keep-alive proxy connection with no
/// further request is closed (prevents leaked tasks).
const KEEP_ALIVE_IDLE_SECS: u64 = 60;

/// True when the upstream URL looks like a playlist / manifest
/// (path ends in `.m3u8` / `.mpd`, ignoring query and fragment).
pub fn upstream_is_manifest(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".m3u8") || lower.ends_with(".mpd")
}

/// True when the response Content-Type says playlist / manifest
/// (parameters such as `; charset=utf-8` are ignored).
fn content_type_is_manifest(content_type: &str) -> bool {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    mime == "application/vnd.apple.mpegurl" || mime == "application/dash+xml"
}

/// True when the first bytes of a body look like a playlist /
/// manifest start (after leading whitespace): `#EXTM3U`, `<MPD`,
/// or `<?xml`. A body starting with `<?xml` whose `<MPD` tag lands
/// in a later chunk is still buffered — the buffered path re-checks
/// with the full `looks_like_*` helpers before serving it as media.
fn first_chunk_is_manifest_start(chunk: &[u8]) -> bool {
    let mut rest = chunk;
    while let Some((&b, tail)) = rest.split_first() {
        if b.is_ascii_whitespace() {
            rest = tail;
        } else {
            break;
        }
    }
    rest.starts_with(b"#EXTM3U") || rest.starts_with(b"<MPD") || rest.starts_with(b"<?xml")
}

/// One keep-alive connection: serve requests until the client closes
/// it, sends a malformed head, or idles past `KEEP_ALIVE_IDLE_SECS`.
/// Responses are `Connection: keep-alive` with `Content-Length` (or
/// chunked encoding when the upstream length is unknown), so the
/// player reuses one loopback TCP connection per session instead of
/// opening one per segment.
async fn handle_conn(mut stream: TcpStream, state: Arc<ProxyState>) -> Result<(), String> {
    // Bytes of a pipelined next request already read from the socket.
    let mut pending: Vec<u8> = Vec::new();
    loop {
        match handle_request(&mut stream, Arc::clone(&state), &mut pending).await {
            Ok(true) => continue,
            Ok(false) => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

/// Serve one HTTP/1.1 request on an already-open connection.
/// Returns `Ok(true)` to keep the connection open for the next
/// request, `Ok(false)` to close it (clean client EOF, idle
/// timeout, or a malformed head after a 400 response).
async fn handle_request(
    stream: &mut TcpStream,
    state: Arc<ProxyState>,
    pending: &mut Vec<u8>,
) -> Result<bool, String> {
    // Read one request head, reusing bytes already buffered from a
    // pipelined previous read.
    loop {
        if let Some(end) = find_head_end(pending) {
            let head_bytes = pending[..end].to_vec();
            pending.drain(..end);
            return handle_head(stream, state, &head_bytes).await;
        }
        if pending.len() > 16_384 {
            // Malformed request head: answer 400 and close.
            respond(stream, 400, "text/plain", b"bad request").await?;
            return Ok(false);
        }
        let mut chunk = [0u8; 4096];
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(KEEP_ALIVE_IDLE_SECS),
            stream.read(&mut chunk),
        )
        .await;
        match read {
            Ok(Ok(0)) => return Ok(false), // client closed cleanly
            Ok(Ok(n)) => pending.extend_from_slice(&chunk[..n]),
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => return Ok(false), // idle timeout: close quietly
        }
    }
}

/// Offset just past the `\r\n\r\n` that ends a request head, if the
/// head is complete.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

/// One HTTP/1.1 request. Only `GET /hls?token=…` (upstream stream)
/// and `GET /file?token=…` (downloaded highlight on local disk) are
/// served; everything else is 404.
async fn handle_head(
    stream: &mut TcpStream,
    state: Arc<ProxyState>,
    head_bytes: &[u8],
) -> Result<bool, String> {
    let head = String::from_utf8_lossy(head_bytes);
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("");
    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let is_file = target.starts_with("/file?");
    if method != "GET" || !(is_file || target.starts_with("/hls?")) {
        respond(stream, 404, "text/plain", b"not found").await?;
        return Ok(true);
    }
    let query = target
        .strip_prefix("/file?")
        .or_else(|| target.strip_prefix("/hls?"))
        .unwrap_or("");
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let token = match params.get("token") {
        Some(t) if !t.is_empty() => t.clone(),
        _ => {
            respond(stream, 400, "text/plain", b"missing token").await?;
            return Ok(true);
        }
    };
    if is_file {
        // Downloaded highlight: serve the local file with Range
        // support. The token is the only thing the player knows;
        // the path stays server-side.
        let path = {
            let files = state.files.lock().unwrap();
            files.get(&token).cloned()
        };
        let Some(path) = path else {
            respond(stream, 404, "text/plain", b"unknown token").await?;
            return Ok(true);
        };
        touch_session_and_resource(&state, &token, None);
        return serve_file(stream, &path, headers.get("range").map(|s| s.as_str())).await;
    }
    // Resolve the token to an upstream URL (master session or
    // sub-resource, with DASH template substitution).
    let target = {
        let sessions = state.sessions.lock().unwrap();
        if let Some(s) = sessions.get(&token) {
            Some(UpstreamTarget {
                upstream: s.upstream.clone(),
                headers: s.headers.clone(),
                master: token.clone(),
                // A master session URL is the manifest itself for
                // HLS / DASH; an MP4 highlight is media.
                is_manifest: matches!(s.kind, StreamKind::Hls | StreamKind::Dash),
                is_live_ts: matches!(s.kind, StreamKind::Ts),
            })
        } else {
            drop(sessions);
            let resources = state.resources.lock().unwrap();
            resources.get(&token).map(|r| {
                let upstream = substitute_template(&r.upstream, &params);
                let is_manifest = upstream_is_manifest(&upstream);
                UpstreamTarget {
                    upstream,
                    headers: r.headers.clone(),
                    master: r.master.clone(),
                    is_manifest,
                    // Sub-resources are finite segments/keys/variants,
                    // never the infinite live body itself.
                    is_live_ts: false,
                }
            })
        }
    };
    let Some(target) = target else {
        respond(stream, 404, "text/plain", b"unknown token").await?;
        return Ok(true);
    };
    // Actively fetched = recently used: eviction must not take the
    // playing session's tokens while other sessions register theirs.
    touch_session_and_resource(
        &state,
        &target.master,
        if target.master == token {
            None
        } else {
            Some(token.as_str())
        },
    );
    // The session's DRM material (looked up by master token, so
    // variant manifests fetched as sub-resources get it too): it
    // decides whether the served MPD advertises ClearKey.
    let drm = {
        let sessions = state.sessions.lock().unwrap();
        sessions.get(&target.master).and_then(|s| s.drm.clone())
    };

    // Per-request total timeout for finite bodies (segments 20 s,
    // manifests 30 s); none for a live TS master stream — the
    // client's connect + read-idle timeouts bound that instead.
    let mut req = state.client().get(&target.upstream);
    if let Some(total) = upstream_total_timeout(target.is_manifest, target.is_live_ts) {
        req = req.timeout(total);
    }
    for (k, v) in &target.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if let Some(range) = headers.get("range") {
        req = req.header("Range", range.as_str());
    }
    let mut resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[vertex-proxy] upstream fetch failed: {e}");
            respond(stream, 502, "text/plain", upstream_error_body().as_bytes()).await?;
            return Ok(true);
        }
    };
    let status = resp.status();
    if !status.is_success() {
        respond(
            stream,
            status.as_u16(),
            "text/plain",
            format!("upstream HTTP {status}").as_bytes(),
        )
        .await?;
        return Ok(true);
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let content_range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let content_length = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    // Stream-through for media (BUFFERING-DIAGNOSIS §7): a body
    // that is not a playlist / manifest is forwarded chunk by chunk
    // as it arrives — the player sees its first byte in ~100–300 ms
    // instead of after a full segment download. Only bodies that
    // need rewriting are buffered: an HLS/DASH Content-Type, or a
    // first chunk that starts like a playlist / manifest (covers
    // playlists served with a generic Content-Type). Buffering is
    // capped at 1 MiB; anything bigger streams after its prefix.
    const REWRITE_CAP: usize = 1_048_576;
    let mut buffered: Vec<u8> = Vec::new();
    let mut stream_ended = false;
    if !content_type_is_manifest(&content_type) {
        // Peek at the first chunk to decide: media streams through
        // immediately, a playlist / manifest start falls back to
        // buffering for rewriting.
        match resp.chunk().await {
            Ok(Some(c)) => {
                if first_chunk_is_manifest_start(&c) {
                    buffered.extend_from_slice(&c);
                } else {
                    let ctype = if content_type.is_empty() {
                        "video/mp2t"
                    } else {
                        content_type.as_str()
                    };
                    respond_stream(
                        stream,
                        status.as_u16(),
                        ctype,
                        content_length,
                        content_range.as_deref(),
                        &c,
                        &mut resp,
                    )
                    .await?;
                    return Ok(true);
                }
            }
            Ok(None) => {
                stream_ended = true;
            }
            Err(e) => {
                eprintln!("[vertex-proxy] upstream read failed: {e}");
                respond(stream, 502, "text/plain", upstream_error_body().as_bytes()).await?;
                return Ok(true);
            }
        }
    }
    while buffered.len() < REWRITE_CAP {
        match resp.chunk().await {
            Ok(Some(c)) => buffered.extend_from_slice(&c),
            Ok(None) => {
                stream_ended = true;
                break;
            }
            Err(e) => {
                eprintln!("[vertex-proxy] upstream read failed: {e}");
                respond(stream, 502, "text/plain", upstream_error_body().as_bytes()).await?;
                return Ok(true);
            }
        }
    }
    if stream_ended {
        // Whole body buffered: rewrite playlists / manifests, else serve.
        if looks_like_playlist(&buffered) {
            let text = String::from_utf8_lossy(&buffered).into_owned();
            let base = proxy_base(&state);
            let master = target.master.clone();
            let st = Arc::clone(&state);
            let mut proxy_url_for = |abs: &str| {
                let sub = register_resource(&st, &master, abs.to_string(), target.headers.clone());
                format!("{base}/hls?token={sub}")
            };
            let rewritten = rewrite_playlist(&text, &target.upstream, &mut proxy_url_for);
            respond(
                stream,
                200,
                "application/vnd.apple.mpegurl",
                rewritten.as_bytes(),
            )
            .await?;
            return Ok(true);
        }
        if looks_like_mpd(&buffered) {
            let text = String::from_utf8_lossy(&buffered).into_owned();
            let base = proxy_base(&state);
            let master = target.master.clone();
            let st = Arc::clone(&state);
            let headers = target.headers.clone();
            let mut proxy_url_for = |abs: &str| {
                let sub = register_resource(&st, &master, abs.to_string(), headers.clone());
                format!("{base}/hls?token={sub}")
            };
            let st2 = Arc::clone(&state);
            let headers2 = target.headers.clone();
            let mut proxy_url_for_template = |abs: &str, vars: &[&str]| {
                let sub = register_resource(&st2, &master, abs.to_string(), headers2.clone());
                let mut url = format!("{base}/hls?token={sub}");
                for var in vars {
                    let placeholder = match *var {
                        "n" => "$Number$",
                        "t" => "$Time$",
                        "r" => "$RepresentationID$",
                        "b" => "$Bandwidth$",
                        _ => "",
                    };
                    if !placeholder.is_empty() {
                        url.push_str(&format!("&{var}={placeholder}"));
                    }
                }
                url
            };
            let mut rewritten = rewrite_mpd(
                &text,
                &target.upstream,
                &mut proxy_url_for,
                &mut proxy_url_for_template,
            );
            // ClearKey session: advertise the ClearKey key system in
            // the manifest, or dash.js never offers it as a candidate
            // (the streams advertise Widevine + PlayReady only).
            if let Some(d) = &drm {
                if d.scheme == "clearkey" && !d.keys.is_empty() {
                    rewritten = inject_clearkey_protection(&rewritten);
                }
            }
            respond(stream, 200, "application/dash+xml", rewritten.as_bytes()).await?;
            return Ok(true);
        }
        // Whole body buffered: rewrite playlists / manifests, else serve.
        // Range requests (native <video> fetching an MP4) must keep the
        // upstream status and Content-Range: answering 206 content as
        // 200 makes the video element treat a byte range as the whole
        // file, and it never reaches a playable frame. Plain requests
        // (HLS/DASH segments) keep the original respond() path.
        let ctype = if content_type.is_empty() {
            "video/mp2t"
        } else {
            content_type.as_str()
        };
        if headers.contains_key("range") {
            respond_stream(
                stream,
                status.as_u16(),
                ctype,
                Some(buffered.len() as u64),
                content_range.as_deref(),
                &buffered,
                &mut resp,
            )
            .await?;
            return Ok(true);
        }
        respond(stream, 200, ctype, &buffered).await?;
        return Ok(true);
    }
    // Body exceeds the rewrite cap: stream it through (segments /
    // media). The buffered prefix is sent first, then the rest.
    let ctype = if content_type.is_empty() {
        "video/mp2t"
    } else {
        content_type.as_str()
    };
    respond_stream(
        stream,
        status.as_u16(),
        ctype,
        content_length,
        content_range.as_deref(),
        &buffered,
        &mut resp,
    )
    .await?;
    Ok(true)
}

/// Parse a single-range `Range` header against a file length.
/// Returns `Ok(Some((start, end)))` with `end` inclusive for a
/// satisfiable range, `Ok(None)` when the header should be ignored
/// (absent, unparsable, or multi-range — answering 200 with the
/// whole file is always legal), and `Err(())` for a well-formed but
/// unsatisfiable range (416).
fn parse_range_header(header: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(header) = header else {
        return Ok(None);
    };
    let Some(spec) = header.trim().strip_prefix("bytes=") else {
        return Ok(None);
    };
    if spec.contains(',') {
        // Multi-range: not generated by a <video> element; serve
        // the whole file instead of multipart/byteranges.
        return Ok(None);
    }
    let Some((first, last)) = spec.split_once('-') else {
        return Ok(None);
    };
    let (first, last) = (first.trim(), last.trim());
    if len == 0 {
        return Err(());
    }
    if first.is_empty() {
        // Suffix range: the last N bytes.
        let suffix: u64 = last.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = len.saturating_sub(suffix);
        return Ok(Some((start, len - 1)));
    }
    let start: u64 = first.parse().map_err(|_| ())?;
    if start >= len {
        return Err(());
    }
    let end = if last.is_empty() {
        len - 1
    } else {
        let end: u64 = last.parse().map_err(|_| ())?;
        if end < start {
            return Err(());
        }
        end.min(len - 1)
    };
    Ok(Some((start, end)))
}

/// Serve a downloaded highlight MP4 from local disk with Range
/// support (206 + `Content-Range`, `Accept-Ranges: bytes`), so the
/// video element can seek and read the moov atom at the tail
/// without downloading the file through the proxy again. Streamed
/// in 64 KiB chunks; the file is never loaded whole.
async fn serve_file(
    stream: &mut TcpStream,
    path: &std::path::Path,
    range_header: Option<&str>,
) -> Result<bool, String> {
    use tokio::io::{AsyncSeekExt, SeekFrom};
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(_) => {
            // Cache cleared under a live session: a clean 404, and
            // the path is never echoed.
            respond(stream, 404, "text/plain", b"file not available").await?;
            return Ok(true);
        }
    };
    let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    let (status, start, end) = match parse_range_header(range_header, len) {
        Ok(Some((start, end))) => (206, start, end),
        Ok(None) => (200, 0, len.saturating_sub(1)),
        Err(()) => {
            let head = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Type: text/plain\r\nContent-Length: 0\r\nContent-Range: bytes */{len}\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n"
            );
            stream
                .write_all(head.as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            stream.flush().await.map_err(|e| e.to_string())?;
            return Ok(true);
        }
    };
    let body_len = if len == 0 { 0 } else { end - start + 1 };
    let reason = if status == 206 {
        "Partial Content"
    } else {
        "OK"
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: video/mp4\r\nContent-Length: {body_len}\r\nAccept-Ranges: bytes\r\n"
    );
    if status == 206 {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
    }
    head.push_str("Connection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n");
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    if body_len > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| e.to_string())?;
        let mut remaining = body_len;
        let mut buf = vec![0u8; 65_536];
        while remaining > 0 {
            let want = remaining.min(buf.len() as u64) as usize;
            let n = file
                .read(&mut buf[..want])
                .await
                .map_err(|e| e.to_string())?;
            if n == 0 {
                break; // file shrank under us; stop cleanly
            }
            stream
                .write_all(&buf[..n])
                .await
                .map_err(|e| e.to_string())?;
            remaining -= n as u64;
        }
    }
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(true)
}

/// Body for a 502 after an upstream failure. Static text only:
/// reqwest's error Display embeds the request URL, and resolved
/// stream URLs must never leave Rust memory (the body goes to the
/// player, outside Rust). The detail goes to stderr, not the response.
fn upstream_error_body() -> &'static str {
    "upstream request failed"
}

async fn respond(
    stream: &mut TcpStream,
    status: u16,
    ctype: &str,
    body: &[u8],
) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        206 => "Partial Content",
        400 => "Bad Request",
        404 => "Not Found",
        502 => "Bad Gateway",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(body).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Stream a large upstream body through: headers first (relaying the
/// upstream status, Content-Range and Content-Length when present),
/// then the buffered prefix, then the remaining chunks. When the
/// upstream length is unknown the body is sent chunked
/// (`Transfer-Encoding: chunked`) so the keep-alive connection still
/// has a message boundary. `Connection: keep-alive` throughout.
#[allow(clippy::too_many_arguments)]
async fn respond_stream(
    stream: &mut TcpStream,
    status: u16,
    ctype: &str,
    content_length: Option<u64>,
    content_range: Option<&str>,
    prefix: &[u8],
    resp: &mut reqwest::Response,
) -> Result<(), String> {
    let reason = if status == 206 {
        "Partial Content"
    } else {
        "OK"
    };
    // Chunked framing when the upstream gave no Content-Length.
    let chunked = content_length.is_none();
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\n");
    if let Some(len) = content_length {
        head.push_str(&format!("Content-Length: {len}\r\n"));
    } else {
        head.push_str("Transfer-Encoding: chunked\r\n");
    }
    if let Some(range) = content_range {
        head.push_str(&format!("Content-Range: {range}\r\n"));
    }
    head.push_str(
        "Accept-Ranges: bytes\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
    );
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    if chunked {
        write_chunk(stream, prefix).await?;
    } else {
        stream.write_all(prefix).await.map_err(|e| e.to_string())?;
    }
    loop {
        match resp.chunk().await {
            Ok(Some(c)) => {
                if chunked {
                    write_chunk(stream, &c).await?;
                } else {
                    stream.write_all(&c).await.map_err(|e| e.to_string())?;
                }
            }
            Ok(None) => break,
            Err(e) => return Err(format!("upstream stream failed: {e}")),
        }
    }
    if chunked {
        stream
            .write_all(b"0\r\n\r\n")
            .await
            .map_err(|e| e.to_string())?;
    }
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Write one chunked-transfer frame: `<hex length>\r\n<data>\r\n`.
async fn write_chunk(stream: &mut TcpStream, data: &[u8]) -> Result<(), String> {
    if data.is_empty() {
        return Ok(());
    }
    stream
        .write_all(format!("{:x}\r\n", data.len()).as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(data).await.map_err(|e| e.to_string())?;
    stream.write_all(b"\r\n").await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_sniffing_covers_suffix_content_type_and_first_chunk() {
        assert!(upstream_is_manifest(
            "https://cdn.example/live/master.m3u8?token=XYZ"
        ));
        assert!(upstream_is_manifest(
            "https://cdn.example/live/manifest.MPD"
        ));
        assert!(!upstream_is_manifest("https://cdn.example/live/seg0.ts"));
        assert!(!upstream_is_manifest(
            "https://cdn.example/live/seg-$Number$.m4s"
        ));
        assert!(content_type_is_manifest("application/vnd.apple.mpegurl"));
        assert!(content_type_is_manifest(
            "application/dash+xml; charset=utf-8"
        ));
        assert!(!content_type_is_manifest("video/mp2t"));
        assert!(!content_type_is_manifest(""));
        assert!(first_chunk_is_manifest_start(
            b"#EXTM3U\n#EXT-X-VERSION:3\n"
        ));
        assert!(first_chunk_is_manifest_start(
            b"\n  <?xml version=\"1.0\"?>"
        ));
        assert!(first_chunk_is_manifest_start(b"<MPD type=\"dynamic\">"));
        assert!(!first_chunk_is_manifest_start(b"\x47\x40\x00\x10"));
        assert!(!first_chunk_is_manifest_start(b""));
    }

    #[test]
    fn resolve_url_handles_absolute_and_relative() {
        assert_eq!(
            resolve_url("https://a.b/c/d/master.m3u8", "../x/video.m3u8"),
            "https://a.b/c/x/video.m3u8"
        );
        assert_eq!(
            resolve_url("https://a.b/c/d/master.m3u8", "https://other.host/v.m3u8"),
            "https://other.host/v.m3u8"
        );
        assert_eq!(
            resolve_url("https://a.b/c/d/master.m3u8", "seg0.ts"),
            "https://a.b/c/d/seg0.ts"
        );
        // Same-origin relative URLs inherit the base query (tokenized hosts).
        assert_eq!(
            resolve_url("https://a.b/c/master.m3u8?token=XYZ", "v.m3u8"),
            "https://a.b/c/v.m3u8?token=XYZ"
        );
        // Different host: no token carried over.
        assert_eq!(
            resolve_url(
                "https://a.b/c/master.m3u8?token=XYZ",
                "https://other.host/seg0.ts"
            ),
            "https://other.host/seg0.ts"
        );
    }

    #[test]
    fn playlist_rewriting_proxies_every_url_with_tokens() {
        let mut proxy_url_for = |abs: &str| format!("PROXY[{abs}]");
        let base = "https://cdn.example/live/master.m3u8";
        let playlist = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",URI=\"audio.m3u8\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x00000000000000000000000000000001\n#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080\nvideo.m3u8\n";
        let out = rewrite_playlist(playlist, base, &mut proxy_url_for);
        assert!(out.contains("URI=\"PROXY[https://cdn.example/live/audio.m3u8]\""));
        assert!(out.contains("URI=\"PROXY[https://cdn.example/live/key.bin]\""));
        assert!(out.contains("PROXY[https://cdn.example/live/video.m3u8]"));
        // No bare upstream URL survives as a playlist line.
        for line in out.lines() {
            if !line.starts_with('#') && !line.trim().is_empty() {
                assert!(line.starts_with("PROXY["), "{line}");
            }
        }
        // Absolute URLs are proxied too.
        let abs = rewrite_playlist(
            "#EXTM3U\nhttps://other.host/seg0.ts\n",
            base,
            &mut proxy_url_for,
        );
        assert!(abs.contains("PROXY[https://other.host/seg0.ts]"));
    }

    #[test]
    fn mpd_rewriting_handles_baseurl_and_templates() {
        let mut proxy_url_for = |abs: &str| format!("PROXY[{abs}]");
        let mut proxy_url_for_template =
            |abs: &str, vars: &[&str]| format!("TPL[{}|{}]", abs, vars.join(","));
        let base = "https://cdn.example/live/manifest.mpd";
        let mpd = r#"<?xml version="1.0"?><MPD><Period><AdaptationSet><BaseURL>https://cdn.example/live/</BaseURL><SegmentTemplate media="seg-$Number$.m4s" initialization="init-$RepresentationID$.mp4"/><Representation id="v1" bandwidth="4000000"><BaseURL>video/</BaseURL></Representation></AdaptationSet></Period></MPD>"#;
        let out = rewrite_mpd(mpd, base, &mut proxy_url_for, &mut proxy_url_for_template);
        assert!(
            out.contains("<BaseURL>PROXY[https://cdn.example/live/]</BaseURL>"),
            "{out}"
        );
        assert!(
            out.contains("media=\"TPL[https://cdn.example/live/seg-$Number$.m4s|n]\""),
            "{out}"
        );
        assert!(
            out.contains(
                "initialization=\"TPL[https://cdn.example/live/init-$RepresentationID$.mp4|r]\""
            ),
            "{out}"
        );
        assert!(
            out.contains("<BaseURL>PROXY[https://cdn.example/live/video/]</BaseURL>"),
            "{out}"
        );
        // No raw upstream URL remains as an attribute value or element
        // content — every URL is wrapped in its proxy form.
        assert!(!out.contains("media=\"https://cdn.example"), "{out}");
        assert!(
            !out.contains("initialization=\"https://cdn.example"),
            "{out}"
        );
        assert!(!out.contains("<BaseURL>https://cdn.example"), "{out}");
    }

    /// True when `text` contains no bare `&` — every `&` must start a
    /// well-formed entity (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`,
    /// or a numeric reference). A bare `&` is invalid XML.
    fn has_no_bare_ampersand(text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'&' {
                let rest = &text[i + 1..];
                let named = ["amp;", "lt;", "gt;", "quot;", "apos;"]
                    .iter()
                    .any(|e| rest.starts_with(e));
                let numeric = match rest.strip_prefix('#') {
                    Some(after_hash) => {
                        let digits = after_hash
                            .chars()
                            .take_while(|c| c.is_ascii_digit())
                            .count();
                        digits > 0 && after_hash[digits..].starts_with(';')
                    }
                    None => false,
                };
                if !named && !numeric {
                    return false;
                }
            }
            i += 1;
        }
        true
    }

    #[test]
    fn escape_xml_escapes_ampersand_first() {
        assert_eq!(escape_xml("a&b"), "a&amp;b");
        assert_eq!(escape_xml("a<b>c\"d"), "a&lt;b&gt;c&quot;d");
        // `&` goes first: an input that already looks like an entity
        // is escaped again rather than double-decoded later.
        assert_eq!(escape_xml("&amp;"), "&amp;amp;");
        assert_eq!(escape_xml("plain"), "plain");
        assert_eq!(escape_xml(""), "");
    }

    #[test]
    fn upstream_error_body_never_contains_a_url() {
        // Regression: the old 502 body formatted the reqwest error,
        // whose Display embeds the request URL — resolved stream URLs
        // must never leave Rust memory.
        let body = upstream_error_body();
        assert!(!body.contains("http"));
        assert!(!body.contains("://"));
        assert!(!body.contains("token="));
    }

    #[test]
    fn mpd_template_urls_are_xml_escaped() {
        // Mimic the real proxy closure: template URLs carry the
        // template vars as extra query params joined with raw `&`.
        let mut proxy_url_for = |abs: &str| format!("http://127.0.0.1:9/hls?token=TOK{abs}");
        let mut proxy_url_for_template = |abs: &str, vars: &[&str]| {
            let mut url = "http://127.0.0.1:9/hls?token=TOK".to_string();
            for var in vars {
                let placeholder = match *var {
                    "n" => "$Number$",
                    "t" => "$Time$",
                    "r" => "$RepresentationID$",
                    "b" => "$Bandwidth$",
                    _ => "",
                };
                if !placeholder.is_empty() {
                    url.push_str(&format!("&{var}={placeholder}"));
                }
            }
            let _ = abs;
            url
        };
        let base = "https://cdn.example/live/manifest.mpd";
        let mpd = r#"<?xml version="1.0"?><MPD><Period><AdaptationSet><SegmentTemplate media="seg-$Number$-$Time$.m4s" initialization="init-$RepresentationID$.mp4"/><BaseURL>seg-$Number$.m4s</BaseURL><Representation id="v1" bandwidth="4000000"/></AdaptationSet></Period></MPD>"#;
        let out = rewrite_mpd(mpd, base, &mut proxy_url_for, &mut proxy_url_for_template);
        // Template vars survive as escaped query params in attributes
        // and in BaseURL text.
        assert!(
            out.contains("media=\"http://127.0.0.1:9/hls?token=TOK&amp;n=$Number$&amp;t=$Time$\""),
            "{out}"
        );
        assert!(
            out.contains(
                "initialization=\"http://127.0.0.1:9/hls?token=TOK&amp;r=$RepresentationID$\""
            ),
            "{out}"
        );
        assert!(
            out.contains("<BaseURL>http://127.0.0.1:9/hls?token=TOK&amp;n=$Number$</BaseURL>"),
            "{out}"
        );
        // No bare `&` anywhere in the rewritten manifest — a strict
        // XML parser must accept it.
        assert!(has_no_bare_ampersand(&out), "{out}");
        // Concrete URLs (no `&`) are untouched by the escaping.
        let concrete = r#"<?xml version="1.0"?><MPD><Period><AdaptationSet><BaseURL>https://cdn.example/live/</BaseURL></AdaptationSet></Period></MPD>"#;
        let out2 = rewrite_mpd(
            concrete,
            base,
            &mut proxy_url_for,
            &mut proxy_url_for_template,
        );
        assert!(
            out2.contains(
                "<BaseURL>http://127.0.0.1:9/hls?token=TOKhttps://cdn.example/live/</BaseURL>"
            ),
            "{out2}"
        );
        assert!(has_no_bare_ampersand(&out2), "{out2}");
    }

    #[test]
    fn clearkey_protection_injection_targets_encrypted_sets_only() {
        let mpd = r#"<?xml version="1.0"?><MPD><Period>
<AdaptationSet mimeType="video/mp4"><ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/><ContentProtection schemeIdUri="urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95" value="MSPR 2.0"/><Representation id="v1"/></AdaptationSet>
<AdaptationSet mimeType="audio/mp4"><ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/><Representation id="a1"/></AdaptationSet>
<AdaptationSet mimeType="text/vtt"><Representation id="t1"/></AdaptationSet>
</Period></MPD>"#;
        let out = inject_clearkey_protection(mpd);
        // Both encrypted sets gain exactly one ClearKey element, right
        // after their opening tag; the clear text set is untouched.
        assert_eq!(
            out.matches("e2719d58-a985-b3c9-781a-b030af78d30e").count(),
            2,
            "{out}"
        );
        assert!(
            out.contains("<AdaptationSet mimeType=\"video/mp4\"><ContentProtection schemeIdUri=\"urn:uuid:e2719d58-a985-b3c9-781a-b030af78d30e\"/>"),
            "{out}"
        );
        assert!(
            out.contains("<AdaptationSet mimeType=\"audio/mp4\"><ContentProtection schemeIdUri=\"urn:uuid:e2719d58-a985-b3c9-781a-b030af78d30e\"/>"),
            "{out}"
        );
        // The Widevine / PlayReady elements survive untouched.
        assert!(
            out.contains("urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"),
            "{out}"
        );
        assert!(out.contains("e65be0885f95"), "{out}");
        // Idempotent: a second pass changes nothing.
        assert_eq!(inject_clearkey_protection(&out), out);
        // A manifest with no ContentProtection at all is unchanged.
        let clear = "<MPD><Period><AdaptationSet mimeType=\"video/mp4\"><Representation id=\"v1\"/></AdaptationSet></Period></MPD>";
        assert_eq!(inject_clearkey_protection(clear), clear);
    }

    #[test]
    fn template_substitution_uses_query_params() {
        let mut params = HashMap::new();
        params.insert("n".to_string(), "123".to_string());
        params.insert("t".to_string(), "456789".to_string());
        params.insert("r".to_string(), "v1".to_string());
        let out = substitute_template(
            "https://cdn.example/seg-$Number$-$Time$-$RepresentationID$-$Bandwidth$.m4s",
            &params,
        );
        assert_eq!(out, "https://cdn.example/seg-123-456789-v1-$Bandwidth$.m4s");
        // Missing params leave the placeholder (the player always sends them).
        assert_eq!(
            substitute_template("https://cdn.example/s$Number$.m4s", &HashMap::new()),
            "https://cdn.example/s$Number$.m4s"
        );
    }

    #[test]
    fn sniff_kind_classifies_first_bytes() {
        assert_eq!(sniff_kind(b"#EXTM3U\n#EXT-X-VERSION:3\n"), StreamKind::Hls);
        assert_eq!(
            sniff_kind(b"<?xml version=\"1.0\"?><MPD xmlns=\"x\">"),
            StreamKind::Dash
        );
        assert_eq!(sniff_kind(b"<MPD type=\"dynamic\">"), StreamKind::Dash);
        let mut mp4 = vec![0u8; 16];
        mp4[4..8].copy_from_slice(b"ftyp");
        assert_eq!(sniff_kind(&mp4), StreamKind::Mp4);
        assert_eq!(sniff_kind(b"random bytes here"), StreamKind::Unknown);
        assert_eq!(sniff_kind(b""), StreamKind::Unknown);
        // MPEG-TS: 0x47 sync byte at 0 and at the 188-byte boundary.
        let mut ts = vec![0u8; 376];
        ts[0] = 0x47;
        ts[188] = 0x47;
        assert_eq!(sniff_kind(&ts), StreamKind::Ts);
        // A lone 0x47 with no packet repeat is not enough.
        assert_eq!(sniff_kind(&[0x47, 0x40, 0x00, 0x10]), StreamKind::Unknown);
        assert!(looks_like_mpd(b"<?xml version=\"1.0\"?>\n<MPD>"));
        assert!(!looks_like_mpd(b"<html><body>not a manifest"));
        assert!(looks_like_playlist(b"#EXTM3U\n"));
        assert!(!looks_like_playlist(b"plain text"));
    }

    #[test]
    fn registered_sessions_never_leak_the_upstream_url() {
        let state = ProxyState::new();
        let upstream = "https://secret-cdn.example/private/stream.m3u8?auth=XYZ".to_string();
        let (proxy_url, token) = register_session(
            &state,
            upstream.clone(),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        assert!(proxy_url.starts_with("http://127.0.0.1:"));
        assert!(proxy_url.contains(&format!("token={token}")));
        assert!(!proxy_url.contains("secret-cdn.example"), "{proxy_url}");
        assert!(!proxy_url.contains("auth=XYZ"), "{proxy_url}");
        // The session is retrievable server-side by token.
        let stored = state.sessions.lock().unwrap();
        assert_eq!(stored.get(&token).unwrap().upstream, upstream);
        // Sub-resources register under the same master token.
        drop(stored);
        let sub = register_resource(
            &state,
            &token,
            "https://secret-cdn.example/seg0.ts".into(),
            HashMap::new(),
        );
        assert_ne!(sub, token);
        let resources = state.resources.lock().unwrap();
        assert_eq!(resources.get(&sub).unwrap().master, token);
    }

    #[test]
    fn session_eviction_drops_oldest_with_its_resources() {
        let state = ProxyState::new();
        let mut first_token = String::new();
        for i in 0..(MAX_SESSIONS + 2) {
            let (url, token) = register_session(
                &state,
                format!("https://example.invalid/{i}.m3u8"),
                HashMap::new(),
                StreamKind::Hls,
                None,
            );
            let _ = url;
            if i == 0 {
                first_token = token.clone();
                register_resource(
                    &state,
                    &token,
                    "https://example.invalid/seg.ts".into(),
                    HashMap::new(),
                );
            }
        }
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions.len(), MAX_SESSIONS);
        assert!(!sessions.contains_key(&first_token));
        let resources = state.resources.lock().unwrap();
        assert!(resources.values().all(|r| r.master != first_token));
    }

    /// End-to-end proxy check: a tiny upstream server serves a master
    /// playlist; the proxy must serve it rewritten, with the variant URL
    /// as a token URL on the same proxy — and that token URL must
    /// resolve again through the proxy. No upstream host or port may
    /// leak into anything the player sees.
    #[tokio::test]
    async fn proxy_serves_rewritten_playlist_end_to_end() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = upstream.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nvideo.m3u8\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let state = Arc::new(ProxyState::new());
        let port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (proxy_url, _token) = register_session(
            &state,
            format!("http://127.0.0.1:{upstream_port}/master.m3u8"),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        assert!(
            proxy_url.starts_with(&format!("http://127.0.0.1:{port}/hls?token=")),
            "{proxy_url}"
        );
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client builds");
        let body = client
            .get(&proxy_url)
            .send()
            .await
            .expect("proxy fetch")
            .text()
            .await
            .expect("proxy read");
        assert!(body.starts_with("#EXTM3U\n"), "{body}");
        let variant_line = body
            .lines()
            .find(|l| !l.starts_with('#') && !l.trim().is_empty())
            .expect("variant line");
        assert!(
            variant_line.starts_with(&format!("http://127.0.0.1:{port}/hls?token=")),
            "{variant_line}"
        );
        assert!(
            !variant_line.contains(&upstream_port.to_string()),
            "no upstream port leaks: {variant_line}"
        );
        let body2 = client
            .get(variant_line)
            .send()
            .await
            .expect("variant fetch")
            .text()
            .await
            .expect("variant read");
        assert!(body2.contains("#EXTM3U"), "{body2}");
    }

    /// MP4 highlight regression test (moov-at-end freeze): the player
    /// (GStreamer) first fetches without a Range, aborts once it sees
    /// the file is moov-at-end, then asks for the tail
    /// (`Range: bytes=<end-1MiB>-`) to read the moov atom. The proxy
    /// must answer that second request with the upstream 206 +
    /// Content-Range + the exact tail bytes — answering 206 content
    /// as 200 makes the video element treat the range as the whole
    /// file and it never reaches a frame. The fixture is synthesized
    /// here (ftyp + 1 MiB of mdat + moov at the end); the fake
    /// upstream honors Range. (Live, the real highlight host never
    /// answers the tail Range at all — see the 20 s upstream timeout
    /// in the proxy log — so this test pins the proxy side correct
    /// and the fault upstream.)
    #[tokio::test]
    async fn proxy_mp4_tail_range_after_abort_serves_206_with_moov() {
        use tokio::io::AsyncWriteExt as _;
        // Fixture: ftyp box, 1 MiB mdat box, moov box at the end.
        let mut fixture = Vec::new();
        fixture.extend_from_slice(&24u32.to_be_bytes());
        fixture.extend_from_slice(b"ftypisom");
        fixture.extend_from_slice(&512u32.to_be_bytes());
        fixture.extend_from_slice(b"isomiso2");
        let mdat_len = 1_000_000usize;
        fixture.extend_from_slice(&((mdat_len + 8) as u32).to_be_bytes());
        fixture.extend_from_slice(b"mdat");
        fixture.extend(std::iter::repeat_n(0u8, mdat_len));
        let moov_payload = b"moov-marker-0123456789";
        fixture.extend_from_slice(&((8 + moov_payload.len()) as u32).to_be_bytes());
        fixture.extend_from_slice(b"moov");
        fixture.extend_from_slice(moov_payload);
        let total = fixture.len() as u64;
        assert!(fixture.windows(4).any(|w| w == b"moov"), "fixture has moov");
        assert_eq!(&fixture[total as usize - 26..total as usize - 22], b"moov");
        let fixture = std::sync::Arc::new(fixture);

        // Fake upstream that honors Range (200 full, 206 slice).
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn({
            let fixture = std::sync::Arc::clone(&fixture);
            async move {
                loop {
                    let Ok((mut sock, _)) = upstream.accept().await else {
                        break;
                    };
                    let fixture = std::sync::Arc::clone(&fixture);
                    tokio::spawn(async move {
                        use tokio::io::AsyncReadExt as _;
                        let mut buf = [0u8; 4096];
                        let Ok(n) = sock.read(&mut buf).await else {
                            return;
                        };
                        let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let range = head
                            .lines()
                            .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                            .and_then(|l| l.split_once(':'))
                            .map(|(_, v)| v.trim().to_string());
                        let (status, body): (u16, Vec<u8>) = match range.as_deref() {
                            Some(r) if r.starts_with("bytes=") => {
                                let spec = &r["bytes=".len()..];
                                let (a, b) = spec.split_once('-').unwrap_or((spec, ""));
                                let start: u64 = a.parse().unwrap_or(0);
                                let end: u64 = if b.is_empty() {
                                    total - 1
                                } else {
                                    b.parse().unwrap_or(total - 1)
                                };
                                let start = start.min(total - 1);
                                let end = end.min(total - 1);
                                (206, fixture[start as usize..=end as usize].to_vec())
                            }
                            _ => (200, (*fixture).clone()),
                        };
                        let range_head = if status == 206 {
                            let start: u64 = range
                                .as_deref()
                                .unwrap_or("bytes=0-")
                                .trim_start_matches("bytes=")
                                .split('-')
                                .next()
                                .unwrap_or("0")
                                .parse()
                                .unwrap_or(0);
                            format!(
                                "Content-Range: bytes {}-{}/{}\r\n",
                                start,
                                start + body.len() as u64 - 1,
                                total
                            )
                        } else {
                            String::new()
                        };
                        let resp = format!(
                            "HTTP/1.1 {} {}\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\n{}Accept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            status,
                            if status == 206 { "Partial Content" } else { "OK" },
                            body.len(),
                            range_head
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.write_all(&body).await;
                        let _ = sock.flush().await;
                    });
                }
            }
        });
        let state = Arc::new(ProxyState::new());
        let _port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (proxy_url, _token) = register_session(
            &state,
            format!("http://127.0.0.1:{upstream_port}/hl.mp4"),
            HashMap::new(),
            StreamKind::Mp4,
            None,
        );
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client builds");
        // Request 1 (player probe): plain GET, read the first bytes,
        // then abort mid-body, exactly as the player does when it
        // finds no moov up front.
        let mut resp1 = client.get(&proxy_url).send().await.expect("plain get");
        assert_eq!(resp1.status(), 200);
        let mut first: Vec<u8> = Vec::new();
        while first.len() < 24 {
            match resp1.chunk().await.expect("chunk reads") {
                Some(c) => first.extend_from_slice(&c),
                None => break,
            }
        }
        assert!(
            first.starts_with(b"\0\0\0\x18ftyp"),
            "ftyp first: {first:?}"
        );
        drop(resp1);
        // Request 2 (moov fetch): the tail Range, open-ended.
        let tail_start = total - 100_000;
        let resp2 = client
            .get(&proxy_url)
            .header("Range", format!("bytes={tail_start}-"))
            .send()
            .await
            .expect("tail range get");
        assert_eq!(resp2.status(), 206, "tail range is 206, not 200");
        let content_range = resp2
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert_eq!(
            content_range,
            format!("bytes {tail_start}-{}/{}", total - 1, total),
            "Content-Range preserved"
        );
        let body = resp2.bytes().await.expect("tail body reads");
        assert_eq!(body.len(), 100_000, "tail length is the range length");
        assert_eq!(
            body.as_ref(),
            &fixture[tail_start as usize..],
            "tail bytes are the exact fixture tail"
        );
        assert!(
            body.windows(4).any(|w| w == b"moov"),
            "tail contains the moov atom"
        );
    }

    /// Trickle upstream for the stream-through tests: serves one
    /// `video/mp2t` body in two parts — headers + `first_len` bytes
    /// immediately, then (after `pause`, and once the returned `go`
    /// sender fires — or the 30 s guard elapses, so a stuck test can
    /// never hang the upstream task forever) the remaining `rest_len`
    /// bytes. The body is all 0x47 (TS sync) bytes, so it can never
    /// be mistaken for a playlist or manifest. Returns the upstream
    /// URL and the `go` sender.
    async fn spawn_trickle_upstream(
        first_len: usize,
        rest_len: usize,
        pause: std::time::Duration,
    ) -> (String, tokio::sync::oneshot::Sender<()>) {
        use tokio::io::AsyncWriteExt as _;
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let Ok((mut sock, _)) = upstream.accept().await else {
                return;
            };
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let total = first_len + rest_len;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(head.as_bytes()).await;
            let _ = sock.write_all(&vec![0x47u8; first_len]).await;
            let _ = sock.flush().await;
            tokio::time::sleep(pause).await;
            // Wait for the test's go-ahead (bounded: a dropped
            // sender or the 30 s guard also releases the rest).
            let _ = tokio::time::timeout(std::time::Duration::from_secs(30), go_rx).await;
            let _ = sock.write_all(&vec![0x47u8; rest_len]).await;
            let _ = sock.flush().await;
        });
        (format!("http://127.0.0.1:{upstream_port}/seg0.ts"), go_tx)
    }

    /// Stream-through (BUFFERING-DIAGNOSIS §7): the first chunk of a
    /// media body must reach the player BEFORE the upstream body is
    /// complete. The upstream holds the second half until the test
    /// signals it, so a store-and-forward proxy can never deliver a
    /// first byte in time — the read below times out and the test
    /// fails. (Run before the fix to see it fail; after the fix the
    /// first chunk arrives in milliseconds.)
    #[tokio::test]
    async fn proxy_streams_media_first_chunk_before_body_complete() {
        let (upstream_url, go) =
            spawn_trickle_upstream(16 * 1024, 16 * 1024, std::time::Duration::ZERO).await;
        let state = Arc::new(ProxyState::new());
        let port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (proxy_url, _token) =
            register_session(&state, upstream_url, HashMap::new(), StreamKind::Mp4, None);
        let _ = port;
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client builds");
        let mut resp = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            client.get(&proxy_url).send(),
        )
        .await
        .expect("proxy responds to a media fetch within 10 s")
        .expect("proxy fetch");
        // First chunk must arrive while the upstream is still holding
        // the second half (no `go` sent yet).
        let first = tokio::time::timeout(std::time::Duration::from_secs(3), resp.chunk())
            .await
            .expect("first chunk arrives before the upstream body is complete")
            .expect("chunk read")
            .expect("first chunk present");
        assert!(!first.is_empty(), "first chunk is non-empty");
        assert!(first.iter().all(|b| *b == 0x47), "first chunk is media");
        // Release the rest and read the whole body through.
        let _ = go.send(());
        let mut body = first.to_vec();
        while let Some(c) = resp.chunk().await.expect("rest reads") {
            body.extend_from_slice(&c);
        }
        assert_eq!(body.len(), 32 * 1024);
        assert!(body.iter().all(|b| *b == 0x47));
    }

    /// Timing probe (ignored, run with `-- --ignored --nocapture`):
    /// a 64 KiB media body whose second half arrives 800 ms after
    /// the first. Prints time-to-first-byte + total through the
    /// proxy. Store-and-forward: ttfb == total (~800 ms).
    /// Stream-through: ttfb is a few ms, total stays ~800 ms.
    #[tokio::test]
    #[ignore]
    async fn probe_stream_through_timing() {
        let (upstream_url, go) =
            spawn_trickle_upstream(16 * 1024, 48 * 1024, std::time::Duration::from_millis(800))
                .await;
        // No go signal needed: dropping the sender releases the rest
        // after the pause.
        drop(go);
        let state = Arc::new(ProxyState::new());
        let _port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (proxy_url, _token) =
            register_session(&state, upstream_url, HashMap::new(), StreamKind::Mp4, None);
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client builds");
        let start = tokio::time::Instant::now();
        let mut resp = client.get(&proxy_url).send().await.expect("proxy fetch");
        let first = resp
            .chunk()
            .await
            .expect("chunk read")
            .expect("first chunk");
        let ttfb = start.elapsed();
        let mut body = first.to_vec();
        while let Some(c) = resp.chunk().await.expect("rest reads") {
            body.extend_from_slice(&c);
        }
        let total = start.elapsed();
        println!(
            "PROBE stream-through: ttfb={ttfb:?} total={total:?} first_chunk={}B body={}B",
            first.len(),
            body.len()
        );
        assert_eq!(body.len(), 64 * 1024);
    }

    /// Read one full HTTP/1.1 response (head + `Content-Length` body)
    /// from a buffered proxy connection. Used by the keep-alive test.
    async fn read_proxy_response(
        reader: &mut tokio::io::BufReader<&mut TcpStream>,
    ) -> (String, Vec<u8>) {
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _};
        let mut head = String::new();
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            let n = reader
                .read_line(&mut line)
                .await
                .expect("proxy head line reads");
            assert!(n > 0, "proxy closed the connection mid-response");
            if line == "\r\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().expect("content-length parses");
                }
            }
            head.push_str(&line);
        }
        let mut body = vec![0u8; content_length];
        reader
            .read_exact(&mut body)
            .await
            .expect("proxy body reads");
        (head, body)
    }

    /// Keep-alive (BUFFERING-DIAGNOSIS §11): two sequential GETs on
    /// ONE loopback connection must both get 200 responses. With
    /// `Connection: close` the second request never gets a reply.
    #[tokio::test]
    async fn proxy_keeps_connection_alive_across_requests() {
        use tokio::io::AsyncWriteExt as _;
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = upstream.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nvideo.m3u8\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let state = Arc::new(ProxyState::new());
        let port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (_proxy_url, token) = register_session(
            &state,
            format!("http://127.0.0.1:{upstream_port}/master.m3u8"),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        let mut sock = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("proxy connects");
        let mut reader = tokio::io::BufReader::new(&mut sock);
        for i in 0..2 {
            reader
                .get_mut()
                .write_all(
                    format!("GET /hls?token={token} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                        .as_bytes(),
                )
                .await
                .expect("request writes");
            reader.get_mut().flush().await.expect("request flushes");
            let (head, body) = read_proxy_response(&mut reader).await;
            assert!(head.starts_with("HTTP/1.1 200"), "request {i}: {head}");
            assert!(
                head.to_ascii_lowercase().contains("connection: keep-alive"),
                "request {i} must be keep-alive: {head}"
            );
            assert!(
                String::from_utf8_lossy(&body).starts_with("#EXTM3U"),
                "request {i} serves the playlist"
            );
        }
    }

    /// HTTP/2 probe (ignored, needs network — run with
    /// `-- --ignored --nocapture`): reports the HTTP version the
    /// proxy client negotiates with the feed CDN (a public host that
    /// offers h2). Print-only, no assert: the VM's egress path may
    /// terminate TLS itself, which would report HTTP/1.1 even when
    /// the client negotiates h2 fine end to end. The stream-host
    /// check is a separate temporary live probe (see the
    /// BUFFERING-DIAGNOSIS §9 note) — it resolves a real stream at
    /// runtime and prints only the version.
    #[tokio::test]
    #[ignore]
    async fn probe_proxy_client_negotiates_http2() {
        let client = ProxyState::new().client();
        let resp = client
            .get(crate::feeds::CDN_BASE)
            .send()
            .await
            .expect("feed CDN fetch");
        println!(
            "PROBE h2: feed CDN negotiated {:?} (status {})",
            resp.version(),
            resp.status()
        );
    }
    /// Live-TS timeout regression: finite bodies keep total
    /// deadlines, the infinite live TS body gets none.
    #[test]
    fn live_ts_gets_no_total_body_timeout() {
        assert_eq!(upstream_total_timeout(false, true), None);
        assert_eq!(
            upstream_total_timeout(false, false),
            Some(std::time::Duration::from_secs(SEGMENT_TIMEOUT_SECS))
        );
        assert_eq!(
            upstream_total_timeout(true, false),
            Some(std::time::Duration::from_secs(MANIFEST_TIMEOUT_SECS))
        );
    }

    /// Playlist reloads re-register the same lines: dedupe must
    /// return the existing token, per master session.
    #[test]
    fn register_resource_dedupes_same_master_and_url() {
        let state = ProxyState::new();
        let (_u, master) = register_session(
            &state,
            "http://127.0.0.1:9/master.m3u8".into(),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        let a = register_resource(
            &state,
            &master,
            "http://127.0.0.1:9/video.m3u8".into(),
            HashMap::new(),
        );
        let b = register_resource(
            &state,
            &master,
            "http://127.0.0.1:9/video.m3u8".into(),
            HashMap::new(),
        );
        assert_eq!(a, b, "same master + URL dedupes to one token");
        assert_eq!(state.resources.lock().unwrap().len(), 1);
        let (_u2, other) = register_session(
            &state,
            "http://127.0.0.1:9/other.m3u8".into(),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        let c = register_resource(
            &state,
            &other,
            "http://127.0.0.1:9/video.m3u8".into(),
            HashMap::new(),
        );
        assert_ne!(a, c, "a different session gets its own token");
    }

    /// Eviction at the cap must never wipe the active session's
    /// tokens wholesale (the old behaviour 404ed segment fetches
    /// mid-stream for single-session IPTV): the cap holds, the
    /// just-issued token survives, and a fetched (touched) token
    /// survives other sessions registering past the cap.
    #[test]
    fn resource_eviction_never_wipes_active_session() {
        let state = ProxyState::new();
        let (_u, master) = register_session(
            &state,
            "http://127.0.0.1:9/master.m3u8".into(),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        let variant = register_resource(
            &state,
            &master,
            "http://127.0.0.1:9/video.m3u8".into(),
            HashMap::new(),
        );
        // Fill past the cap with unique segment URLs, re-registering
        // the variant line on every simulated playlist reload.
        let mut last = String::new();
        for i in 0..(MAX_RESOURCES + 500) {
            last = register_resource(
                &state,
                &master,
                format!("http://127.0.0.1:9/seg{i}.ts"),
                HashMap::new(),
            );
            if i % 10 == 0 {
                let again = register_resource(
                    &state,
                    &master,
                    "http://127.0.0.1:9/video.m3u8".into(),
                    HashMap::new(),
                );
                assert_eq!(again, variant, "variant token is stable across reloads");
            }
        }
        {
            let resources = state.resources.lock().unwrap();
            assert_eq!(resources.len(), MAX_RESOURCES, "cap holds exactly");
            assert!(resources.contains_key(&variant), "variant token survives");
            assert!(resources.contains_key(&last), "just-issued token survives");
        }
        // Another session registering past the cap evicts stale
        // resources, not the active session's touched variant token.
        touch_session_and_resource(&state, &master, Some(&variant));
        let (_u2, other) = register_session(
            &state,
            "http://127.0.0.1:9/other.m3u8".into(),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        for i in 0..100 {
            register_resource(
                &state,
                &other,
                format!("http://127.0.0.1:9/other-seg{i}.ts"),
                HashMap::new(),
            );
        }
        let resources = state.resources.lock().unwrap();
        assert_eq!(resources.len(), MAX_RESOURCES);
        assert!(
            resources.contains_key(&variant),
            "touched variant token survives other sessions' registrations"
        );
    }

    /// Probe (ignored, ~45 s — run with `-- --ignored --nocapture`):
    /// live TS upstream (infinite body) through the proxy. Before
    /// the timeout fix this errored at 20.02 s; it must now still be
    /// streaming when the probe gives up at 45 s.
    #[tokio::test]
    #[ignore]
    async fn probe_live_ts_through_proxy() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = upstream.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let head =
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nConnection: close\r\n\r\n";
                    if sock.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    // One TS packet (188 B, sync 0x47) every 50 ms, forever.
                    let mut pkt = [0u8; 188];
                    pkt[0] = 0x47;
                    loop {
                        if sock.write_all(&pkt).await.is_err() {
                            return;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                });
            }
        });
        let state = Arc::new(ProxyState::new());
        let _port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (proxy_url, _token) = register_session(
            &state,
            format!("http://127.0.0.1:{upstream_port}/live.ts"),
            HashMap::new(),
            StreamKind::Ts,
            None,
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let t0 = std::time::Instant::now();
        let mut resp = client.get(&proxy_url).send().await.expect("proxy fetch");
        println!(
            "PROBE ts: status {} after {:?}",
            resp.status(),
            t0.elapsed()
        );
        let mut bytes = 0usize;
        let mut chunks = 0usize;
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => {
                    bytes += c.len();
                    chunks += 1;
                }
                Ok(None) => {
                    println!(
                        "PROBE ts: clean EOF at {:?} bytes={bytes} chunks={chunks}",
                        t0.elapsed()
                    );
                    break;
                }
                Err(e) => {
                    println!(
                        "PROBE ts: ERROR at {:?} bytes={bytes} chunks={chunks}: {e}",
                        t0.elapsed()
                    );
                    break;
                }
            }
            if t0.elapsed() > std::time::Duration::from_secs(45) {
                println!(
                    "PROBE ts: still streaming at {:?} bytes={bytes} chunks={chunks} (giving up)",
                    t0.elapsed()
                );
                break;
            }
        }
    }

    /// Probe (ignored): resource-token self-eviction for a single
    /// session. Before the dedupe/LRU fix: 190 of 600 same-URL
    /// variant tokens alive, 1904 total (wholesale wipe). After:
    /// one variant token, reused every reload.
    #[test]
    #[ignore]
    fn probe_resource_self_eviction() {
        let state = ProxyState::new();
        let (_url, master) = register_session(
            &state,
            "http://127.0.0.1:9/master.m3u8".into(),
            HashMap::new(),
            StreamKind::Hls,
            None,
        );
        // Simulate playlist reloads: each rewrite registers fresh
        // sub-tokens for the same variant + segment lines.
        let mut variant_tokens = Vec::new();
        for i in 0..600 {
            let v = register_resource(
                &state,
                &master,
                "http://127.0.0.1:9/video.m3u8".into(),
                HashMap::new(),
            );
            variant_tokens.push(v);
            for s in 0..9 {
                register_resource(
                    &state,
                    &master,
                    format!("http://127.0.0.1:9/seg{}.ts", i * 9 + s),
                    HashMap::new(),
                );
            }
        }
        let resources = state.resources.lock().unwrap();
        let alive = variant_tokens
            .iter()
            .filter(|t| resources.contains_key(*t))
            .count();
        println!(
            "PROBE resources: registered {} variant tokens for the SAME url, {} still alive, total resources {} (cap {})",
            variant_tokens.len(), alive, resources.len(), MAX_RESOURCES
        );
        println!(
            "PROBE resources: most recent variant token alive = {}",
            resources.contains_key(variant_tokens.last().unwrap())
        );
    }
    #[test]
    fn playlist_and_mpd_sniffing_accept_non_ascii_bodies() {
        // UTF-8 channel/group titles (the measured rejection: any
        // non-ASCII byte used to fail the whole check).
        let playlist = "#EXTM3U\n#EXTINF:-1 group-title=\"খেলা\",বাংলা চ্যানেল\nseg.ts\n";
        assert!(looks_like_playlist(playlist.as_bytes()));
        assert_eq!(sniff_kind(playlist.as_bytes()), StreamKind::Hls);
        // BOM before #EXTM3U.
        let bom_playlist = "\u{feff}#EXTM3U\nseg.ts\n";
        assert!(looks_like_playlist(bom_playlist.as_bytes()));
        let mpd = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<MPD><Period><AdaptationSet label=\"العربية\"/></Period></MPD>";
        assert!(looks_like_mpd(mpd.as_bytes()));
        assert_eq!(sniff_kind(mpd.as_bytes()), StreamKind::Dash);
        assert!(looks_like_mpd("<MPD>\u{00e9}</MPD>".as_bytes()));
        // Still strict about the actual markers.
        assert!(!looks_like_playlist("খেলা\nseg.ts\n".as_bytes()));
        assert!(!looks_like_mpd("<html>খেলা</html>".as_bytes()));
        assert!(!looks_like_playlist(&[0xff, 0xfe, 0x00, 0x01]));
    }

    #[test]
    fn range_header_parsing() {
        assert_eq!(parse_range_header(None, 100), Ok(None));
        assert_eq!(parse_range_header(Some("bytes=0-"), 100), Ok(Some((0, 99))));
        assert_eq!(
            parse_range_header(Some("bytes=10-19"), 100),
            Ok(Some((10, 19)))
        );
        assert_eq!(
            parse_range_header(Some("bytes=90-999"), 100),
            Ok(Some((90, 99)))
        );
        assert_eq!(
            parse_range_header(Some("bytes=-10"), 100),
            Ok(Some((90, 99)))
        );
        assert_eq!(
            parse_range_header(Some("bytes=-999"), 100),
            Ok(Some((0, 99)))
        );
        assert_eq!(parse_range_header(Some("bytes=100-"), 100), Err(()));
        assert_eq!(parse_range_header(Some("bytes=50-40"), 100), Err(()));
        assert_eq!(parse_range_header(Some("bytes=-0"), 100), Err(()));
        assert_eq!(parse_range_header(Some("bytes=0-"), 0), Err(()));
        // Ignored, not an error: multi-range and garbage.
        assert_eq!(parse_range_header(Some("bytes=0-9,20-29"), 100), Ok(None));
        assert_eq!(parse_range_header(Some("items=0-9"), 100), Ok(None));
    }

    /// Downloaded-highlight playback: /file serves the local MP4
    /// with Range support — full body, tail range (moov read), and
    /// 416 past the end. The proxy URL carries no path.
    #[tokio::test]
    async fn file_session_serves_local_mp4_with_ranges() {
        let dir = std::env::temp_dir().join("vertex-hls-test-file-session");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hl1.mp4");
        let mut fixture = Vec::new();
        fixture.extend_from_slice(&24u32.to_be_bytes());
        fixture.extend_from_slice(b"ftypisom");
        fixture.extend(std::iter::repeat_n(7u8, 100_000));
        fixture.extend_from_slice(b"moov-tail-marker");
        std::fs::write(&path, &fixture).unwrap();
        let total = fixture.len() as u64;

        let state = Arc::new(ProxyState::new());
        let port = start_proxy(Arc::clone(&state)).await.expect("proxy starts");
        let (proxy_url, token) = register_file_session(&state, path.clone());
        assert_eq!(
            proxy_url,
            format!("http://127.0.0.1:{port}/file?token={token}")
        );
        assert!(!proxy_url.contains("hl1.mp4"));

        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client builds");
        // Full body.
        let resp = client.get(&proxy_url).send().await.expect("full fetch");
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers()
                .get(reqwest::header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok()),
            Some("bytes")
        );
        let body = resp.bytes().await.expect("full body");
        assert_eq!(body.len() as u64, total);
        assert_eq!(&body[..], &fixture[..]);
        // Tail range: exactly the last 16 bytes, 206 + Content-Range.
        let resp = client
            .get(&proxy_url)
            .header("Range", format!("bytes={}-", total - 16))
            .send()
            .await
            .expect("tail fetch");
        assert_eq!(resp.status().as_u16(), 206);
        assert_eq!(
            resp.headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some(format!("bytes {}-{}/{}", total - 16, total - 1, total).as_str())
        );
        let body = resp.bytes().await.expect("tail body");
        assert_eq!(&body[..], b"moov-tail-marker");
        // Suffix range.
        let resp = client
            .get(&proxy_url)
            .header("Range", "bytes=-16")
            .send()
            .await
            .expect("suffix fetch");
        assert_eq!(resp.status().as_u16(), 206);
        assert_eq!(
            &resp.bytes().await.expect("suffix body")[..],
            b"moov-tail-marker"
        );
        // Past the end: 416 with Content-Range */len.
        let resp = client
            .get(&proxy_url)
            .header("Range", format!("bytes={}-", total + 10))
            .send()
            .await
            .expect("unsatisfiable fetch");
        assert_eq!(resp.status().as_u16(), 416);
        assert_eq!(
            resp.headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some(format!("bytes */{total}").as_str())
        );
        // Unknown token: 404.
        let resp = client
            .get(format!("http://127.0.0.1:{port}/file?token=deadbeef"))
            .send()
            .await
            .expect("unknown token fetch");
        assert_eq!(resp.status().as_u16(), 404);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
