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
/// by the frontend to pick hls.js / dash.js / a plain `<video>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamKind {
    Hls,
    Dash,
    Mp4,
    Unknown,
}

impl StreamKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            StreamKind::Hls => "hls",
            StreamKind::Dash => "dash",
            StreamKind::Mp4 => "mp4",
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
/// the critical sections are single HashMap operations.
pub struct ProxyState {
    pub client: reqwest::Client,
    pub port: Mutex<Option<u16>>,
    pub sessions: Mutex<HashMap<String, Session>>,
    pub resources: Mutex<HashMap<String, Resource>>,
    pub order: Mutex<VecDeque<String>>,
}

impl ProxyState {
    pub fn new() -> Self {
        Self {
            // Upstream hosts gate on the User-Agent (a bare reqwest UA
            // gets a 403 from several stream hosts); the proxy sends
            // the same browser UA as the feed/resolve client.
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .user_agent(crate::feeds::CHROME_UA)
                .build()
                .expect("reqwest client builds"),
            port: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
            resources: Mutex::new(HashMap::new()),
            order: Mutex::new(VecDeque::new()),
        }
    }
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
    let mut sessions = state.sessions.lock().unwrap();
    let mut order = state.order.lock().unwrap();
    sessions.insert(
        token.clone(),
        Session {
            upstream,
            headers,
            kind,
            drm,
        },
    );
    order.push_back(token.clone());
    while order.len() > MAX_SESSIONS {
        if let Some(old) = order.pop_front() {
            sessions.remove(&old);
            let mut resources = state.resources.lock().unwrap();
            resources.retain(|_, r| r.master != old);
        }
    }
    (format!("{}/hls?token={token}", proxy_base(state)), token)
}

/// Register one sub-resource URL (concrete or DASH template) under a
/// master token. Returns the sub-token.
pub fn register_resource(
    state: &ProxyState,
    master: &str,
    upstream: String,
    headers: HashMap<String, String>,
) -> String {
    let token = random_token();
    let mut resources = state.resources.lock().unwrap();
    if resources.len() >= MAX_RESOURCES {
        // Evict the oldest session's resources to make room.
        let oldest = state
            .order
            .lock()
            .map(|o| o.front().cloned())
            .unwrap_or(None);
        if let Some(old) = oldest {
            resources.retain(|_, r| r.master != old);
        }
    }
    resources.insert(
        token.clone(),
        Resource {
            upstream,
            headers,
            master: master.to_string(),
        },
    );
    token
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
pub fn looks_like_playlist(body: &[u8]) -> bool {
    body.len() <= 1_048_576
        && body
            .iter()
            .all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace())
        && std::str::from_utf8(body)
            .map(|s| s.trim_start().starts_with("#EXTM3U"))
            .unwrap_or(false)
}

/// True when the fetched body looks like a DASH manifest.
pub fn looks_like_mpd(body: &[u8]) -> bool {
    if body.len() > 1_048_576
        || !body
            .iter()
            .all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace())
    {
        return false;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let trimmed = text.trim_start();
    trimmed.starts_with("<MPD") || (trimmed.starts_with("<?xml") && text.contains("<MPD"))
}

/// Sniff a resolved URL's kind from its first bytes: `#EXTM3U` -> HLS,
/// `<MPD` -> DASH, `ftyp` box at offset 4 -> MP4, else Unknown.
pub fn sniff_kind(first_bytes: &[u8]) -> StreamKind {
    if looks_like_playlist(first_bytes) {
        StreamKind::Hls
    } else if looks_like_mpd(first_bytes) {
        StreamKind::Dash
    } else if first_bytes.len() >= 8 && &first_bytes[4..8] == b"ftyp" {
        StreamKind::Mp4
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
        scanned.push_str(&replacement);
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
        out.push_str(&replacement);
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
                            eprintln!("[krira-proxy] connection error: {e}");
                        }
                    });
                }
                Err(e) => {
                    eprintln!("[krira-proxy] accept error: {e}");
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
}

/// One HTTP/1.1 request. Only `GET /hls?token=…` is served; everything
/// else is 404. Responses are `Connection: close`.
async fn handle_conn(mut stream: TcpStream, state: Arc<ProxyState>) -> Result<(), String> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("client closed connection".to_string());
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16_384 {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf);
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
    if method != "GET" || !target.starts_with("/hls?") {
        return respond(&mut stream, 404, "text/plain", b"not found").await;
    }
    let query = target.trim_start_matches("/hls?");
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let token = match params.get("token") {
        Some(t) if !t.is_empty() => t.clone(),
        _ => return respond(&mut stream, 400, "text/plain", b"missing token").await,
    };
    // Resolve the token to an upstream URL (master session or
    // sub-resource, with DASH template substitution).
    let target = {
        let sessions = state.sessions.lock().unwrap();
        if let Some(s) = sessions.get(&token) {
            Some(UpstreamTarget {
                upstream: s.upstream.clone(),
                headers: s.headers.clone(),
                master: token.clone(),
            })
        } else {
            drop(sessions);
            let resources = state.resources.lock().unwrap();
            resources.get(&token).map(|r| UpstreamTarget {
                upstream: substitute_template(&r.upstream, &params),
                headers: r.headers.clone(),
                master: r.master.clone(),
            })
        }
    };
    let Some(target) = target else {
        return respond(&mut stream, 404, "text/plain", b"unknown token").await;
    };
    // The session's DRM material (looked up by master token, so
    // variant manifests fetched as sub-resources get it too): it
    // decides whether the served MPD advertises ClearKey.
    let drm = {
        let sessions = state.sessions.lock().unwrap();
        sessions.get(&target.master).and_then(|s| s.drm.clone())
    };

    let mut req = state.client.get(&target.upstream);
    for (k, v) in &target.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if let Some(range) = headers.get("range") {
        req = req.header("Range", range.as_str());
    }
    let mut resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return respond(
                &mut stream,
                502,
                "text/plain",
                format!("upstream fetch failed: {e}").as_bytes(),
            )
            .await;
        }
    };
    let status = resp.status();
    if !status.is_success() {
        return respond(
            &mut stream,
            status.as_u16(),
            "text/plain",
            format!("upstream HTTP {status}").as_bytes(),
        )
        .await;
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

    // Buffer up to 1 MiB: playlists / manifests are small and need
    // rewriting; anything bigger is a segment / media file and streams
    // through after the buffered prefix.
    const REWRITE_CAP: usize = 1_048_576;
    let mut buffered: Vec<u8> = Vec::new();
    let mut stream_ended = false;
    while buffered.len() < REWRITE_CAP {
        match resp.chunk().await {
            Ok(Some(c)) => buffered.extend_from_slice(&c),
            Ok(None) => {
                stream_ended = true;
                break;
            }
            Err(e) => {
                return respond(
                    &mut stream,
                    502,
                    "text/plain",
                    format!("upstream read failed: {e}").as_bytes(),
                )
                .await;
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
            return respond(
                &mut stream,
                200,
                "application/vnd.apple.mpegurl",
                rewritten.as_bytes(),
            )
            .await;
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
            return respond(
                &mut stream,
                200,
                "application/dash+xml",
                rewritten.as_bytes(),
            )
            .await;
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
            return respond_stream(
                &mut stream,
                status.as_u16(),
                ctype,
                Some(buffered.len() as u64),
                content_range.as_deref(),
                &buffered,
                &mut resp,
            )
            .await;
        }
        return respond(&mut stream, 200, ctype, &buffered).await;
    }
    // Body exceeds the rewrite cap: stream it through (segments /
    // media). The buffered prefix is sent first, then the rest.
    let ctype = if content_type.is_empty() {
        "video/mp2t"
    } else {
        content_type.as_str()
    };
    respond_stream(
        &mut stream,
        status.as_u16(),
        ctype,
        content_length,
        content_range.as_deref(),
        &buffered,
        &mut resp,
    )
    .await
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
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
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
/// then the buffered prefix, then the remaining chunks.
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
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\n");
    if let Some(len) = content_length {
        head.push_str(&format!("Content-Length: {len}\r\n"));
    }
    if let Some(range) = content_range {
        head.push_str(&format!("Content-Range: {range}\r\n"));
    }
    head.push_str(
        "Accept-Ranges: bytes\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
    );
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(prefix).await.map_err(|e| e.to_string())?;
    loop {
        match resp.chunk().await {
            Ok(Some(c)) => {
                stream.write_all(&c).await.map_err(|e| e.to_string())?;
            }
            Ok(None) => break,
            Err(e) => return Err(format!("upstream stream failed: {e}")),
        }
    }
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
