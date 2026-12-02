//! Stream-token resolution for Krira TV Desktop.
//!
//! Resolve chain (traced in the dex, see `../REPORT-DEEP.md`):
//!
//! 1. **Local decrypt** (`LE4/t;e`): the `stream_url` token from the feed
//!    is base64, AES-256-CBC with key = SHA-256 of a candidate string and
//!    IV = the first 16 bytes. Candidates are the native "safe" part
//!    alone, safe + each dynamic part from the config, and safe + the
//!    single config part. A decrypted token must start with `http`,
//!    `iptv://`, `yacine://` or `securelive:`. A legacy fallback
//!    (base64-decode, reverse, base64-decode) also exists.
//! 2. **tv_link** (`LE4/t;b` + `LE4/u`): the verified-live path. POST
//!    `{"op":"pass","app_key":"001","device_id":...}` to the tv_link host
//!    (Chrome UA — Cloudflare blocks anything else), then POST
//!    `{"op":"open","app_key":"001","pass":...,"blob":<token>}`. The
//!    `open` call occasionally drops the connection; retry once.
//! 3. Scheme dispatch for a decrypted token:
//!    * `http…` — direct (proxy it).
//!    * `iptv://<provider>:<cid>` — signed resolve (`Lu4/g` + `Lu4/h`):
//!      edge `/v1/iptv/resolve` (unsigned), then VPS
//!      `/api/iptv_resolve.php` (signed `GET|<path>|<ts>`, HMAC-SHA-256
//!      with the feed-key bytes, `X-Ts`/`X-Sig`/`X-Dev-Id`/`X-Ver: 1`),
//!      then edge `/api/iptv_resolve.php` (signed).
//!    * `securelive:<ch>` — signed GET on the worker
//!      (`/live/resolve?ch=<ch>`, HMAC key is a 64-char string constant,
//!      `X-Dev-Id: live`, Chrome UA, 60 s cache); `okru` results go
//!      through ok.ru video metadata.
//!    * `yacine://` and the web-page schemes (`getX.php`, `sign.php`)
//!      and Twitter/X live are out of scope for v0.1.0 — a clear error
//!      names the scheme.
//! 4. **k.php** (`LE4/r`): dynamic keys from the API. Implemented with
//!    the exact request shape (nonce, HMAC, GCM decrypt), but it is
//!    gated: the server currently reports `use_v2_keys=false`, and the
//!    wall static key was not recoverable from the APK (the native
//!    getter returned NULL), so the call cannot run yet. It returns a
//!    descriptive error naming the missing step instead of failing
//!    silently.
//!
//! Stream tokens and resolved URLs stay in Rust memory: `resolve_*`
//! looks tokens up from the cached feed, and the loopback proxy holds
//! resolved URLs server-side keyed by a random opaque token (see
//! `hls.rs`). Nothing here writes a stream URL to disk, a log, or an
//! error message.

use aes::Aes256;
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use hmac::{Hmac, Mac};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

use crate::feeds::{
    load_highlights_feed, load_runtime_config, RuntimeConfig, APP_KEY, CHROME_UA, FEED_KEY,
};
use crate::hls::{self, StreamKind};

/// Native "safe" part (`NativeKey.getSafe()` / `getNativePart()`).
/// Rust-source constant only.
const SAFE_PART: &str = "lovmybou";
/// Native feed part (`getFeedNativePart()`), an extra decrypt candidate.
const FEED_NATIVE_PART: &str = "F7tH76Y^uK=";
/// SecureLive HMAC key: the 64-char string decoded from the dex
/// (base64 constant XOR-60 per byte). Rust-source constant only.
/// Injected at build time by the repo script — see `inject_key.py`
/// next to this file's project dir (not shipped); the placeholder below
/// is replaced before compiling.
const SECURELIVE_HMAC_KEY: &str =
    "5e800eb8b653e10c2603a110d14003868a645fde2cf73fbceff22697b3a99fc6";
/// SecureLive resolve worker (fallback when the config has no
/// `secure_live_base`).
const SECURELIVE_BASE: &str = "https://live-resolve.painn9854.workers.dev";
/// ok.ru video metadata endpoint (for `okru` securelive results).
const OKRU_METADATA_URL: &str = "https://ok.ru/dk?cmd=videoPlayerMetadata";
/// k.php key names requested from the API (`LE4/s.b`).
const KPHP_KEY_NAMES: [&str; 7] = [
    "enc_dynamic_part",
    "enc_feed_dynamic_part",
    "api_base_url",
    "api_backup_url",
    "primary_origin",
    "backup_edge",
    "secure_hosts",
];
/// Wall v2 static key (32 bytes, hex). NOT recovered: the native
/// `getWallV2StaticKey()` getter returned NULL under the harness, so
/// k.php cannot run yet. When it is recovered, paste the 64-char hex
/// here and k.php becomes available.
const WALL_V2_STATIC_KEY_HEX: &str = "";

/// Device / resolver state. Persisted to disk (`krira_device.json` in
/// the app data dir) — device ids and the tv_link pass only, never a
/// stream URL.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResolverState {
    /// tv_link `device_id` (random UUID, persisted).
    #[serde(default)]
    pub device_id: String,
    /// k.php `install_id` (random UUID, persisted).
    #[serde(default)]
    pub install_id: String,
    /// Cached tv_link pass (reused on the second `open` attempt).
    #[serde(default)]
    pub tv_link_pass: Option<String>,
    /// tv_link host that worked last time (tried first).
    #[serde(default)]
    pub tv_link_good_url: Option<String>,
    /// Per-process device id for iptv signing (`X-Dev-Id`, random UUID).
    #[serde(skip, default = "new_uuid")]
    pub iptv_dev_id: String,
    /// SecureLive 60 s resolve cache: channel -> (url, expiry unix).
    #[serde(skip, default)]
    pub securelive_cache: HashMap<String, (String, u64)>,
    /// Parsed M3U channel lists, memory only: playlist id -> (channels, fetched unix).
    #[serde(skip, default)]
    pub m3u_cache: HashMap<String, (Vec<M3uChannel>, u64)>,
    /// Dynamic keys fetched from k.php (when available).
    #[serde(skip, default)]
    pub dynamic_keys: Option<HashMap<String, String>>,
}

pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const DEVICE_FILE: &str = "krira_device.json";

pub fn load_device_state(cache_dir: &Path) -> ResolverState {
    let mut state: ResolverState = std::fs::read_to_string(cache_dir.join(DEVICE_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if state.device_id.is_empty() {
        state.device_id = new_uuid();
    }
    if state.install_id.is_empty() {
        state.install_id = new_uuid();
    }
    if state.iptv_dev_id.is_empty() {
        state.iptv_dev_id = new_uuid();
    }
    state
}

pub fn save_device_state(cache_dir: &Path, state: &ResolverState) {
    if std::fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    // Only the persisted fields are serialized (the rest are #[serde(skip)]).
    let _ = std::fs::write(
        cache_dir.join(DEVICE_FILE),
        serde_json::to_string(state).unwrap_or_default(),
    );
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// HMAC-SHA-256, standard base64, no line wrapping (Android `Base64`
/// flag 2 = `NO_WRAP`).
pub fn hmac_sha256_b64(key: &[u8], msg: &[u8]) -> String {
    // `KeyInit` (imported for AES-GCM) also defines `new_from_slice`,
    // so the `Mac` trait method is named explicitly.
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC key builds");
    mac.update(msg);
    B64.encode(mac.finalize().into_bytes())
}

/// iptv resolve signature: `GET|<path>|<ts>` HMAC-SHA-256 with the
/// feed-key bytes (`Lu4/h`).
pub fn iptv_signature(path_with_query: &str, ts: &str) -> String {
    let msg = format!("GET|{path_with_query}|{ts}");
    hmac_sha256_b64(FEED_KEY, msg.as_bytes())
}

/// SecureLive signature: `GET|<path>|<ts>` HMAC-SHA-256 with the
/// 64-char worker key (`Lx4/c.a`).
pub fn securelive_signature(path_with_query: &str, ts: &str) -> String {
    let msg = format!("GET|{path_with_query}|{ts}");
    hmac_sha256_b64(SECURELIVE_HMAC_KEY.as_bytes(), msg.as_bytes())
}

/// AES-256-CBC/PKCS7 decrypt of one base64 token blob with key =
/// SHA-256 of `candidate`. The plaintext must start with a known
/// scheme, else the candidate is wrong.
fn try_candidate(blob_b64: &str, candidate: &str) -> Option<String> {
    let raw = B64.decode(blob_b64.as_bytes()).ok()?;
    if raw.len() <= 16 {
        return None;
    }
    let key = Sha256::digest(candidate.as_bytes());
    let (iv, ciphertext) = raw.split_at(16);
    let decryptor = cbc::Decryptor::<Aes256>::new(key.as_slice().into(), iv.into());
    let buf = ciphertext.to_vec();
    let plain = decryptor.decrypt_padded_vec_mut::<Pkcs7>(&buf).ok()?;
    let text = String::from_utf8(plain).ok()?;
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http")
        || lower.starts_with("iptv://")
        || lower.starts_with("yacine://")
        || lower.starts_with("securelive:")
    {
        Some(text)
    } else {
        None
    }
}

/// Legacy fallback (`LE4/t;a`): base64-decode, reverse the string,
/// base64-decode again; valid only when it starts with `http`.
fn legacy_decode(token: &str) -> Option<String> {
    let first = B64.decode(token.as_bytes()).ok()?;
    let first = String::from_utf8(first).ok()?;
    let reversed: String = first.chars().rev().collect();
    let second = B64.decode(reversed.as_bytes()).ok()?;
    let text = String::from_utf8(second).ok()?;
    if text.to_ascii_lowercase().starts_with("http") {
        Some(text)
    } else {
        None
    }
}

/// Local token decrypt (`LE4/t;e`) with an explicit safe part and
/// dynamic parts (the real call passes the constants + config parts).
/// Returns the plaintext token, or `None` when no candidate decrypts.
pub fn decrypt_token_with_parts(token: &str, safe: &str, parts: &[String]) -> Option<String> {
    let blob = token.trim().replace(' ', "+");
    // Candidates in dex order: safe alone, safe + each dynamic part,
    // safe + the single part (already folded into `parts` by the
    // caller), then the feed native part as an extra fallback.
    let mut candidates: Vec<String> = vec![safe.to_string()];
    for part in parts {
        if !part.is_empty() {
            candidates.push(format!("{safe}{part}"));
        }
    }
    candidates.push(FEED_NATIVE_PART.to_string());
    candidates.push(format!("{safe}{FEED_NATIVE_PART}"));
    for cand in &candidates {
        if let Some(plain) = try_candidate(&blob, cand) {
            return Some(plain);
        }
    }
    legacy_decode(&blob)
}

/// AES-256-GCM/NoPadding decrypt of one k.php key value: base64,
/// nonce = first 12 bytes, ciphertext + 128-bit tag = the rest.
fn decrypt_gcm_value(enc_b64: &str, key_bytes: &[u8]) -> Result<String, String> {
    let raw = B64
        .decode(enc_b64.as_bytes())
        .map_err(|e| format!("k.php key base64 decode failed: {e}"))?;
    if raw.len() <= 28 {
        return Err("k.php key too short (no nonce + ciphertext + tag)".to_string());
    }
    let (nonce, ciphertext) = raw.split_at(12);
    let cipher = Aes256Gcm::new_from_slice(key_bytes)
        .map_err(|e| format!("k.php GCM cipher setup failed: {e}"))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "k.php GCM decrypt failed".to_string())?;
    String::from_utf8(plain).map_err(|e| format!("k.php key is not UTF-8: {e}"))
}

/// k.php signature (`LE4/r`): HMAC-SHA-256 with key = the request body
/// bytes, message = static key || nonce bytes || install-id bytes.
/// The nonce is 16 random bytes rendered as 32 lowercase hex chars.
pub fn kphp_signature(
    static_key: &[u8],
    nonce_bytes: &[u8],
    install_id: &str,
    body: &str,
) -> String {
    let mut msg = Vec::with_capacity(static_key.len() + nonce_bytes.len() + install_id.len());
    msg.extend_from_slice(static_key);
    msg.extend_from_slice(nonce_bytes);
    msg.extend_from_slice(install_id.as_bytes());
    hmac_sha256_b64(body.as_bytes(), &msg)
}

/// k.php request body: `{"app_key":"001","keys":[...],"cfg_version":2}`.
pub fn kphp_body() -> String {
    let keys: Vec<String> = KPHP_KEY_NAMES.iter().map(|k| k.to_string()).collect();
    serde_json::json!({"app_key": APP_KEY, "keys": keys, "cfg_version": 2}).to_string()
}

/// Parse a k.php response body into the dynamic-keys map. The `ok`
/// flag and per-key GCM decrypt (key = SHA-256 of static key || first
/// dynamic part) are checked; a key that fails to decrypt is skipped,
/// and all failing is an error.
pub fn parse_kphp_response(
    body: &str,
    static_key: &[u8],
    first_dynamic_part: &str,
) -> Result<HashMap<String, String>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("k.php response is not JSON: {e}"))?;
    if value.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = value
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown error");
        return Err(format!("k.php returned ok=false: {err}"));
    }
    let keys = value
        .get("keys")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "k.php response has no keys object".to_string())?;
    let mut key_material = Vec::with_capacity(static_key.len() + first_dynamic_part.len());
    key_material.extend_from_slice(static_key);
    key_material.extend_from_slice(first_dynamic_part.as_bytes());
    let gcm_key = Sha256::digest(&key_material);
    let mut out = HashMap::new();
    for (name, enc) in keys {
        if let Some(enc_str) = enc.as_str() {
            if let Ok(plain) = decrypt_gcm_value(enc_str, gcm_key.as_slice()) {
                out.insert(name.clone(), plain);
            }
        }
    }
    if out.is_empty() {
        return Err("k.php: all keys undecryptable".to_string());
    }
    Ok(out)
}

/// Parse an iptv resolve response body (`Lu4/h`): `{"url", "headers",
/// "error", "expires_at"}`.
pub fn parse_iptv_response(body: &str, provider: &str, cid: i64) -> Result<IptvResult, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("iptv_resolve response is not JSON: {e}"))?;
    if let Some(err) = value.get("error").and_then(|v| v.as_str()) {
        if !err.is_empty() {
            return Err(format!("iptv_resolve: {err}"));
        }
    }
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if url.is_empty() {
        return Err(format!("iptv_resolve: empty url for {provider}:{cid}"));
    }
    let mut headers = HashMap::new();
    if let Some(obj) = value.get("headers").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                headers.insert(k.clone(), s.to_string());
            }
        }
    }
    let expires_at = value
        .get("expires_at")
        .and_then(|v| v.as_i64())
        .filter(|e| *e > 0);
    Ok(IptvResult {
        url,
        headers,
        expires_at,
    })
}

#[derive(Debug, Clone)]
pub struct IptvResult {
    pub url: String,
    pub headers: HashMap<String, String>,
    /// Unix expiry of the resolved URL, when the backend sends one.
    /// Parsed for completeness (the Android app tracks it); the
    /// desktop re-resolves on failure instead of pre-empting it.
    #[allow(dead_code)]
    pub expires_at: Option<i64>,
}

/// Parse a securelive resolve response body (`Lx4/b`): `{"type",
/// "url", "mid"}`. Returns `Ok(Some(url))` for `hls`, `Ok(None)` for
/// `okru` (the caller then looks the `mid` up on ok.ru), and an error
/// for anything else.
pub fn parse_securelive_response(body: &str) -> Result<Option<(String, Option<String>)>, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("securelive response is not JSON: {e}"))?;
    let typ = value
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mid = value
        .get("mid")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    match typ.as_str() {
        "hls" if !url.is_empty() => Ok(Some((url, None))),
        "okru" => Ok(Some((String::new(), mid))),
        _ => Err(format!(
            "securelive: unsupported resolve type '{typ}' (no playable url)"
        )),
    }
}

/// Parse an ok.ru video-metadata response: prefer
/// `hlsMasterPlaylistUrl`, else `hlsPlaybackMasterPlaylistUrl`.
pub fn parse_okru_response(body: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("ok.ru metadata is not JSON: {e}"))?;
    for key in ["hlsMasterPlaylistUrl", "hlsPlaybackMasterPlaylistUrl"] {
        if let Some(u) = value.get(key).and_then(|v| v.as_str()) {
            if !u.is_empty() {
                return Ok(u.to_string());
            }
        }
    }
    Err("ok.ru metadata has no HLS playlist URL".to_string())
}

/// Parse a tv_link `op=open` response body: `{"ok": true, "url": ...}`.
pub fn parse_tv_link_open(body: &str) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("tv_link open response is not JSON: {e}"))?;
    if value.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = value
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown error");
        return Err(format!("tv_link open returned ok=false: {err}"));
    }
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if url.is_empty() {
        return Err("tv_link open returned an empty url".to_string());
    }
    Ok(url)
}

// ---------------------------------------------------------------------------
// M3U parsing (pure, unit-tested)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct M3uChannel {
    pub id: String,
    pub name: String,
    pub logo: String,
    pub group: String,
    pub url: String,
}

fn attr(line: &str, key: &str) -> String {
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

/// Parse an M3U playlist into channels. `#EXTINF` lines carry the
/// metadata (`tvg-id`, `tvg-logo`, `group-title`, display name after
/// the comma); the next non-comment line is the stream URL.
pub fn parse_m3u(text: &str) -> Vec<M3uChannel> {
    let mut out = Vec::new();
    let mut pending: Option<M3uChannel> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let name = rest.split_once(',').map(|(_, n)| n.trim().to_string());
            let id = attr(rest, "tvg-id");
            pending = Some(M3uChannel {
                id,
                name: name.unwrap_or_default(),
                logo: attr(rest, "tvg-logo"),
                group: attr(rest, "group-title"),
                url: String::new(),
            });
        } else if line.starts_with('#') {
            continue;
        } else if let Some(mut ch) = pending.take() {
            ch.url = line.to_string();
            if ch.id.is_empty() {
                ch.id = format!("ch-{}", out.len());
            }
            if ch.name.is_empty() {
                ch.name = ch.id.clone();
            }
            out.push(ch);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Network steps
// ---------------------------------------------------------------------------

fn post_json(
    client: &reqwest::Client,
    url: &str,
    body: &serde_json::Value,
) -> reqwest::RequestBuilder {
    client
        .post(url)
        .header("Content-Type", "application/json")
        .header("User-Agent", CHROME_UA)
        .json(body)
}

/// k.php dynamic-keys fetch (`LE4/r`). Gated by the caller: only run
/// when the config reports `use_v2_keys` and a bootstrap dynamic part
/// is available. Returns a descriptive error naming the missing step
/// when the static key is unavailable.
async fn fetch_dynamic_keys(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    install_id: &str,
) -> Result<HashMap<String, String>, String> {
    if WALL_V2_STATIC_KEY_HEX.is_empty() {
        return Err(
            "k.php unavailable: wall_v2 static key not recovered from the APK \
             (native getWallV2StaticKey() returned NULL under the harness)"
                .to_string(),
        );
    }
    let static_key = hex::decode(WALL_V2_STATIC_KEY_HEX)
        .map_err(|e| format!("k.php static key is not hex: {e}"))?;
    if static_key.len() != 32 {
        return Err("k.php unavailable: wall_v2 static key is not 32 bytes".to_string());
    }
    let bootstrap = cfg
        .enc_dynamic_parts
        .first()
        .cloned()
        .unwrap_or_else(|| cfg.enc_dynamic_part.clone());
    if bootstrap.is_empty() {
        return Err("k.php unavailable: no bootstrap dynamic part in config".to_string());
    }
    let nonce_bytes: [u8; 16] = rand::thread_rng().gen();
    let nonce_hex = hex::encode(nonce_bytes);
    let body = kphp_body();
    let signature = kphp_signature(&static_key, &nonce_bytes, install_id, &body);
    let url = format!("{}/api/v2/k.php", cfg.api_base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .header("User-Agent", CHROME_UA)
        .header("X-Install-Id", install_id)
        .header("X-Nonce", &nonce_hex)
        .header("X-Signature", &signature)
        .body(body)
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("k.php request failed: {e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("k.php response read failed: {e}"))?;
    if !status.is_success() {
        return Err(format!("k.php returned {status}"));
    }
    parse_kphp_response(&text, &static_key, &bootstrap)
}

/// Attempt the k.php refresh when the server says v2 keys are in use.
/// Currently a no-op in practice (`use_v2_keys=false` server-side);
/// failures are logged, never fatal — the tv_link path still works.
async fn maybe_refresh_dynamic_keys(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    state: &mut ResolverState,
) {
    if !cfg.use_v2_keys {
        return;
    }
    match fetch_dynamic_keys(client, cfg, &state.install_id).await {
        Ok(keys) => {
            state.dynamic_keys = Some(keys);
        }
        Err(e) => eprintln!("[krira] dynamic keys refresh skipped: {e}"),
    }
}

/// Whether the k.php dynamic-key path is required and whether it can
/// run at all, for the UI to show instead of failing silently.
/// `(required, available)`: required is the server config's
/// `use_v2_keys`; available is false while the wall v2 static key is
/// unrecovered (the native getter returned NULL under the harness),
/// which is the only thing gating the path today. Recovering the key
/// is a separate RE task — this only surfaces the state.
pub fn dynamic_keys_status(cfg: &RuntimeConfig) -> (bool, bool) {
    (cfg.use_v2_keys, !WALL_V2_STATIC_KEY_HEX.is_empty())
}

/// iptv resolve (`Lu4/g` + `Lu4/h`). Tries, in order: edge
/// `/v1/iptv/resolve` (unsigned), VPS `/api/iptv_resolve.php` (signed),
/// edge `/api/iptv_resolve.php` (signed).
async fn resolve_iptv(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    dev_id: &str,
    provider: &str,
    cid: i64,
) -> Result<IptvResult, String> {
    let enc_provider =
        url::form_urlencoded::byte_serialize(provider.as_bytes()).collect::<String>();
    let attempts: [(&str, &str, bool); 3] = [
        (&cfg.edge_host(), "/v1/iptv/resolve", false),
        (&cfg.vps_host(), "/api/iptv_resolve.php", true),
        (&cfg.edge_host(), "/api/iptv_resolve.php", true),
    ];
    let mut errors: Vec<String> = Vec::new();
    for (host, path, signed) in attempts {
        let path_q = format!("{path}?provider={enc_provider}&cid={cid}");
        let url = format!("{host}{path_q}");
        let mut req = client
            .get(&url)
            .header("Accept", "application/json")
            .header("User-Agent", CHROME_UA)
            .timeout(std::time::Duration::from_secs(15));
        if signed {
            let ts = (now_secs()).to_string();
            let sig = iptv_signature(&path_q, &ts);
            req = req
                .header("X-Ts", &ts)
                .header("X-Sig", &sig)
                .header("X-Dev-Id", dev_id)
                .header("X-Ver", "1");
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                match resp.text().await {
                    Ok(text) => {
                        if !status.is_success() {
                            errors.push(format!("{path} HTTP {status}"));
                            continue;
                        }
                        match parse_iptv_response(&text, provider, cid) {
                            Ok(r) => return Ok(r),
                            Err(e) => {
                                errors.push(format!("{path}: {e}"));
                                continue;
                            }
                        }
                    }
                    Err(e) => errors.push(format!("{path} read failed: {e}")),
                }
            }
            Err(e) => errors.push(format!("{path} request failed: {e}")),
        }
    }
    Err(format!(
        "iptv_resolve failed: edge /v1: {}; vps /api: {}; edge /api: {}",
        errors.first().cloned().unwrap_or_default(),
        errors.get(1).cloned().unwrap_or_default(),
        errors.get(2).cloned().unwrap_or_default(),
    ))
}

/// SecureLive resolve (`Lx4/b`): signed GET on the worker, 60 s cache,
/// `okru` results via ok.ru metadata.
async fn resolve_securelive(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    state: &mut ResolverState,
    ch_raw: &str,
) -> Result<String, String> {
    let mut ch = ch_raw.trim().to_string();
    if ch.to_ascii_lowercase().starts_with("securelive:") {
        ch = ch["securelive:".len()..].to_string();
    }
    let ch = ch.trim().trim_start_matches('/').to_string();
    if ch.is_empty() {
        return Err("securelive: empty channel after prefix".to_string());
    }
    if let Some((url, expiry)) = state.securelive_cache.get(&ch) {
        if now_secs() < *expiry {
            return Ok(url.clone());
        }
    }
    let base = if cfg.secure_live_base.is_empty() {
        SECURELIVE_BASE.to_string()
    } else {
        cfg.secure_live_base.trim_end_matches('/').to_string()
    };
    let path_q = format!("/live/resolve?ch={ch}");
    let ts = now_secs().to_string();
    let sig = securelive_signature(&path_q, &ts);
    let url = format!("{base}{path_q}");
    let resp = client
        .get(&url)
        .header("X-Ts", &ts)
        .header("X-Sig", &sig)
        .header("X-Dev-Id", "live")
        .header("User-Agent", CHROME_UA)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("securelive request failed: {e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("securelive response read failed: {e}"))?;
    if !status.is_success() {
        return Err(format!("securelive resolve HTTP {status}"));
    }
    match parse_securelive_response(&text)? {
        Some((url, None)) => {
            state
                .securelive_cache
                .insert(ch, (url.clone(), now_secs() + 60));
            Ok(url)
        }
        Some((_, Some(mid))) => {
            // ok.ru: POST metadata, read the HLS master URL.
            let resp = client
                .post(format!("{OKRU_METADATA_URL}&mid={mid}"))
                .header("User-Agent", CHROME_UA)
                .timeout(std::time::Duration::from_secs(15))
                .send()
                .await
                .map_err(|e| format!("ok.ru metadata request failed: {e}"))?;
            let status = resp.status();
            let text = resp
                .text()
                .await
                .map_err(|e| format!("ok.ru metadata read failed: {e}"))?;
            if !status.is_success() {
                return Err(format!("ok.ru metadata HTTP {status}"));
            }
            let url = parse_okru_response(&text)?;
            state
                .securelive_cache
                .insert(ch, (url.clone(), now_secs() + 60));
            Ok(url)
        }
        None => Err("securelive: empty resolve result".to_string()),
    }
}

/// tv_link `op=pass` (`LE4/u.d`): fetch a fresh pass, or return the
/// cached one when `use_cached`. Returns `(pass, http_status)`.
async fn tv_link_pass(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    state: &mut ResolverState,
    use_cached: bool,
) -> Result<String, String> {
    if use_cached {
        if let Some(pass) = &state.tv_link_pass {
            return Ok(pass.clone());
        }
    }
    let hosts = cfg.tv_link_hosts();
    if hosts.is_empty() {
        return Err("tv_link: no tv_link_url in config".to_string());
    }
    // Good URL first (the host that worked last time).
    let mut ordered: Vec<String> = Vec::new();
    if let Some(good) = &state.tv_link_good_url {
        if hosts.contains(good) {
            ordered.push(good.clone());
        }
    }
    for h in &hosts {
        if !ordered.contains(h) {
            ordered.push(h.clone());
        }
    }
    let device_id = state.device_id.clone();
    let mut last_err = String::new();
    for host in &ordered {
        let body = serde_json::json!({"op": "pass", "app_key": APP_KEY, "device_id": device_id});
        match post_json(client, host, &body)
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                if !status.is_success() {
                    last_err = format!("tv_link pass HTTP {status}");
                    continue;
                }
                match resp.json::<serde_json::Value>().await {
                    Ok(v) => {
                        if let Some(pass) = v.get("pass").and_then(|p| p.as_str()) {
                            if !pass.is_empty() {
                                state.tv_link_pass = Some(pass.to_string());
                                state.tv_link_good_url = Some(host.clone());
                                return Ok(pass.to_string());
                            }
                        }
                        last_err = "tv_link pass response has no pass".to_string();
                    }
                    Err(e) => last_err = format!("tv_link pass is not JSON: {e}"),
                }
            }
            Err(e) => last_err = format!("tv_link pass request failed: {e}"),
        }
    }
    Err(format!("tv_link pass failed: {last_err}"))
}

/// tv_link `op=open` (`LE4/t;b`): exchange a pass + token blob for a
/// playable URL. Retries once on transport failure (the server
/// occasionally drops the connection with no response).
async fn tv_link_open(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    state: &ResolverState,
    pass: &str,
    blob: &str,
) -> Result<String, String> {
    let hosts = cfg.tv_link_hosts();
    if hosts.is_empty() {
        return Err("tv_link: no tv_link_url in config".to_string());
    }
    let mut ordered: Vec<String> = Vec::new();
    if let Some(good) = &state.tv_link_good_url {
        if hosts.contains(good) {
            ordered.push(good.clone());
        }
    }
    for h in &hosts {
        if !ordered.contains(h) {
            ordered.push(h.clone());
        }
    }
    let body = serde_json::json!({"op": "open", "app_key": APP_KEY, "pass": pass, "blob": blob});
    let mut last_err = String::new();
    for host in &ordered {
        for attempt in 0..2 {
            match post_json(client, host, &body)
                .timeout(std::time::Duration::from_secs(15))
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status();
                    match resp.text().await {
                        Ok(text) => {
                            if status.as_u16() == 401 {
                                return Err("tv_link open: 401 (pass expired)".to_string());
                            }
                            if !status.is_success() {
                                last_err = format!("tv_link open HTTP {status}");
                                break;
                            }
                            match parse_tv_link_open(&text) {
                                Ok(url) => return Ok(url),
                                Err(e) => {
                                    last_err = e;
                                    break;
                                }
                            }
                        }
                        Err(e) => last_err = format!("tv_link open read failed: {e}"),
                    }
                }
                Err(e) => {
                    last_err = format!("tv_link open request failed: {e}");
                    if attempt == 0 {
                        continue; // retry once on transport failure
                    }
                }
            }
        }
    }
    Err(format!("tv_link open failed: {last_err}"))
}

/// Resolve one encrypted token to a playable URL: local decrypt first,
/// then the tv_link `pass`/`open` flow (fresh pass, then cached pass
/// on 401 / failure). Returns `(url, headers)`.
async fn resolve_token_to_url(
    client: &reqwest::Client,
    cfg: &RuntimeConfig,
    state: &mut ResolverState,
    token: &str,
) -> Result<(String, HashMap<String, String>), String> {
    // 1. Local decrypt (dex candidates: safe + config dynamic parts).
    if let Some(plain) = decrypt_token_with_parts(token, SAFE_PART, &cfg.dynamic_parts()) {
        let lower = plain.to_ascii_lowercase();
        if lower.starts_with("http") {
            return Ok((plain, HashMap::new()));
        }
        if let Some(rest) = lower.strip_prefix("iptv://") {
            let (provider, cid) = parse_iptv_token(rest)?;
            let r = resolve_iptv(client, cfg, &state.iptv_dev_id.clone(), &provider, cid).await?;
            return Ok((r.url, r.headers));
        }
        if lower.starts_with("securelive:") {
            let url = resolve_securelive(client, cfg, state, &plain).await?;
            return Ok((url, HashMap::new()));
        }
        if lower.starts_with("yacine://") {
            return Err("yacine:// streams are out of scope for v0.1.0".to_string());
        }
        return Err("token decrypt produced an unsupported scheme".to_string());
    }
    // 2. tv_link: fresh pass first, cached pass on failure (LE4/t;b).
    let mut last_err = String::new();
    for use_cached in [false, true] {
        match tv_link_pass(client, cfg, state, use_cached).await {
            Ok(pass) => {
                let snapshot = state.clone();
                match tv_link_open(client, cfg, &snapshot, &pass, token).await {
                    Ok(url) => return Ok((url, HashMap::new())),
                    Err(e) => {
                        last_err = e;
                        if last_err.contains("401") {
                            continue; // try the other pass source
                        }
                        // Non-401 open failure: still try the cached pass once.
                        if !use_cached {
                            continue;
                        }
                    }
                }
            }
            Err(e) => last_err = e,
        }
    }
    Err(format!("token resolve failed: {last_err}"))
}

/// Parse an `iptv://` token body into `(provider, cid)`. Accepts
/// `provider:cid`, `provider/cid` and `provider?cid=…` spellings.
fn parse_iptv_token(rest: &str) -> Result<(String, i64), String> {
    let rest = rest.trim().trim_start_matches('/');
    let (provider, cid_str) = match rest.split_once(':') {
        Some((p, c)) => (p.to_string(), c.to_string()),
        None => match rest.split_once('/') {
            Some((p, c)) => (p.to_string(), c.to_string()),
            None => return Err("iptv token has an unparsable provider/cid".to_string()),
        },
    };
    let cid_str = cid_str
        .split(['?', '&'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches("cid=")
        .to_string();
    let cid: i64 = cid_str
        .parse()
        .map_err(|_| "iptv token cid is not a number".to_string())?;
    if provider.is_empty() {
        return Err("iptv token has an empty provider".to_string());
    }
    Ok((provider, cid))
}

/// Sniff a resolved URL's kind with a ranged GET (first 8 KiB):
/// `#EXTM3U` -> HLS, `<MPD` -> DASH, `ftyp` box -> MP4. Falls back to
/// the feed `stream_type` when the sniff is inconclusive.
async fn sniff_kind(
    client: &reqwest::Client,
    url: &str,
    headers: &HashMap<String, String>,
    stream_type_hint: &str,
) -> StreamKind {
    let mut req = client.get(url).header("Range", "bytes=0-8191");
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if let Ok(resp) = req.send().await {
        if let Ok(body) = resp.bytes().await {
            let kind = hls::sniff_kind(&body);
            if kind != StreamKind::Unknown {
                return kind;
            }
        }
    }
    let hint = stream_type_hint.to_ascii_lowercase();
    if hint.contains("dash") || hint.contains("mpd") {
        StreamKind::Dash
    } else if hint.contains("hls") || hint.contains("m3u8") {
        StreamKind::Hls
    } else if hint.contains("mp4") {
        StreamKind::Mp4
    } else {
        StreamKind::Unknown
    }
}

fn id_matches(value: &serde_json::Value, wanted: &str) -> bool {
    match value.get("id") {
        Some(serde_json::Value::String(s)) => s == wanted,
        Some(serde_json::Value::Number(n)) => n.to_string() == wanted,
        _ => false,
    }
}

/// What a resolve command returns to the frontend. `proxy_url` is the
/// loopback token URL only — the resolved URL never leaves Rust.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolveResult {
    pub proxy_url: String,
    pub title: String,
    pub stream_type: String,
    pub kind: String,
}

async fn register_resolved(
    state: &crate::AppState,
    url: String,
    headers: HashMap<String, String>,
    kind: StreamKind,
    title: String,
    stream_type: String,
) -> ResolveResult {
    let (proxy_url, _token) = hls::register_session(&state.proxy, url, headers, kind.clone());
    ResolveResult {
        proxy_url,
        title,
        stream_type,
        kind: kind.as_str().to_string(),
    }
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

/// Look one stream token up in a live feed by (event_id, stream_id).
/// Returns (token, title, stream_type). A stream listed without a
/// token (empty `stream_url` / `stream_url_n`) is skipped, not
/// returned — the caller may then try the mirror feed.
fn find_event_stream(
    feed: &serde_json::Value,
    event_id: &str,
    stream_id: &str,
) -> Option<(String, String, String)> {
    for section in ["live", "upcoming", "ended"] {
        if let Some(events) = feed.get(section).and_then(|v| v.as_array()) {
            for ev in events {
                if !id_matches(ev, event_id) {
                    continue;
                }
                if let Some(streams) = ev.get("streams").and_then(|v| v.as_array()) {
                    for s in streams {
                        if id_matches(s, stream_id) {
                            let token = s
                                .get("stream_url")
                                .and_then(|v| v.as_str())
                                .filter(|t| !t.trim().is_empty())
                                .map(|t| t.to_string())
                                .or_else(|| {
                                    s.get("stream_url_n")
                                        .and_then(|v| v.as_str())
                                        .filter(|t| !t.trim().is_empty())
                                        .map(|t| t.to_string())
                                });
                            let title = s
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let stream_type = s
                                .get("stream_type")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            if let Some(t) = token {
                                return Some((t, title, stream_type));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// Resolve one event stream to a loopback proxy URL. Tokens are looked
/// up from the merged live feed (primary + mirror, same feed the list
/// came from) by (event_id, stream_id) — the frontend never sees them.
/// The direct mirror fetch stays as a safety net for a stream the
/// merged feed somehow missed.
#[tauri::command]
pub async fn resolve_stream(
    state: State<'_, crate::AppState>,
    event_id: String,
    stream_id: String,
) -> Result<ResolveResult, String> {
    let (_result, feed) =
        crate::feeds::load_merged_live_feeds(&state.api.client, &state.cache_dir, false).await?;
    // The primary feed currently lists live streams without tokens;
    // the merged feed already carries the mirror's tokens, so the
    // lookup below normally succeeds on the first try.
    let found = find_event_stream(&feed, &event_id, &stream_id);
    let found = match found {
        Some(f) => Some(f),
        None => match crate::feeds::load_live_feed_mirror(&state.api.client).await {
            Ok(mirror) => find_event_stream(&mirror, &event_id, &stream_id),
            Err(e) => {
                eprintln!("[krira] mirror live feed fallback failed: {e}");
                None
            }
        },
    };
    let (token, title, stream_type) = found.ok_or_else(|| {
        format!("no stream token for event {event_id} stream {stream_id} (feed lists the stream without a URL or the ids do not match)")
    })?;
    let cfg = load_runtime_config(&state.api.client, &state.cache_dir).await;
    let mut guard = state.resolver.lock().await;
    maybe_refresh_dynamic_keys(&state.api.client, &cfg, &mut guard).await;
    let (url, headers) = resolve_token_to_url(&state.api.client, &cfg, &mut guard, &token).await?;
    let kind = sniff_kind(&state.api.client, &url, &headers, &stream_type).await;
    save_device_state(&state.cache_dir, &guard);
    drop(guard);
    Ok(register_resolved(&state, url, headers, kind, title, stream_type).await)
}

/// Find a channel stream in the feed's categories
/// (`data.categories[].channels[]` or top-level `categories`), by
/// channel id + stream index. Returns (token, title, stream_type).
/// The feed's real shape is top-level; the `data` wrapper is accepted
/// too (see `get_channels`).
fn find_category_channel_stream(
    feed: &serde_json::Value,
    channel_id: &str,
    stream_index: u32,
) -> Option<(String, String, String)> {
    let source = feed.get("data").unwrap_or(feed);
    let categories = source.get("categories")?.as_array()?;
    for cat in categories {
        let channels = cat.get("channels")?.as_array()?;
        for ch in channels {
            if !id_matches(ch, channel_id) {
                continue;
            }
            let streams = ch.get("streams")?.as_array()?;
            let stream = streams.get(stream_index as usize)?;
            let token = stream
                .get("stream_url")
                .and_then(|v| v.as_str())
                .filter(|t| !t.trim().is_empty())
                .map(|t| t.to_string())
                .or_else(|| {
                    stream
                        .get("stream_url_n")
                        .and_then(|v| v.as_str())
                        .filter(|t| !t.trim().is_empty())
                        .map(|t| t.to_string())
                })?;
            let channel_name = ch
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let stream_title = stream
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let title = if channel_name.is_empty() {
                stream_title
            } else {
                channel_name
            };
            let stream_type = stream
                .get("stream_type")
                .and_then(|v| v.as_str())
                .unwrap_or("hls")
                .to_string();
            return Some((token, title, stream_type));
        }
    }
    None
}

/// Resolve one channel to a loopback proxy URL.
///
/// Primary path: `channel_id` is a channel id from `get_channels()`
/// (`data.categories[].channels[]`) and `stream_index` is the 0-based
/// index into that channel's `streams` array — the token runs the same
/// resolve chain as event streams. Fallback: `channel_id` is a playlist
/// id and `stream_index` is the 0-based channel index inside that
/// playlist's M3U (the playlist's `m3u_url` is decrypted/fetched
/// server-side and parsed in Rust memory — the frontend never sees the
/// M3U or its URLs). If a channel entry carries a plain HLS URL it is
/// proxied directly; if it carries an encrypted token the same chain
/// runs.
#[tauri::command]
pub async fn resolve_channel(
    state: State<'_, crate::AppState>,
    channel_id: String,
    stream_index: u32,
) -> Result<ResolveResult, String> {
    let feed =
        crate::feeds::load_merged_channels_feed(&state.api.client, &state.cache_dir, false).await?;
    // 1. Category channel (the normal path). The merged feed already
    // carries the mirror's tokens for the primary's tokenless channel
    // streams, so the lookup below normally succeeds on the first try.
    let mut found = find_category_channel_stream(&feed, &channel_id, stream_index);
    if found.is_none() {
        if let Ok(mirror) = crate::feeds::load_channels_feed_mirror(&state.api.client).await {
            found = find_category_channel_stream(&mirror, &channel_id, stream_index);
        }
    }
    if let Some((token, title, stream_type)) = found {
        let cfg = load_runtime_config(&state.api.client, &state.cache_dir).await;
        let mut guard = state.resolver.lock().await;
        maybe_refresh_dynamic_keys(&state.api.client, &cfg, &mut guard).await;
        let (url, headers) =
            resolve_token_to_url(&state.api.client, &cfg, &mut guard, &token).await?;
        let kind = sniff_kind(&state.api.client, &url, &headers, &stream_type).await;
        save_device_state(&state.cache_dir, &guard);
        drop(guard);
        return Ok(register_resolved(&state, url, headers, kind, title, stream_type).await);
    }
    // 2. Playlist / M3U fallback.
    let source = feed.get("data").unwrap_or(&feed);
    let playlists = source
        .get("playlists")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let playlist = playlists
        .iter()
        .find(|p| id_matches(p, &channel_id))
        .ok_or_else(|| format!("no channel or playlist with id {channel_id}"))?;
    let token = playlist
        .get("m3u_url")
        .and_then(|v| v.as_str())
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.to_string())
        .or_else(|| {
            playlist
                .get("m3u_url_n")
                .and_then(|v| v.as_str())
                .filter(|t| !t.trim().is_empty())
                .map(|t| t.to_string())
        })
        .ok_or_else(|| format!("playlist {channel_id} has no m3u token"))?;
    let playlist_name = playlist
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cfg = load_runtime_config(&state.api.client, &state.cache_dir).await;
    let mut guard = state.resolver.lock().await;
    maybe_refresh_dynamic_keys(&state.api.client, &cfg, &mut guard).await;
    // Parsed M3U, cached in memory for one hour (never on disk: the
    // channel URLs inside are stream URLs).
    let channels = match guard.m3u_cache.get(&channel_id) {
        Some((list, fetched_at)) if now_secs().saturating_sub(*fetched_at) < 3600 => list.clone(),
        _ => {
            let (m3u_url, headers) =
                resolve_token_to_url(&state.api.client, &cfg, &mut guard, &token).await?;
            let mut req = state.api.client.get(&m3u_url);
            for (k, v) in &headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let text = req
                .send()
                .await
                .map_err(|e| format!("playlist fetch failed: {e}"))?
                .text()
                .await
                .map_err(|e| format!("playlist read failed: {e}"))?;
            let list = parse_m3u(&text);
            if list.is_empty() {
                return Err(format!("playlist {channel_id} parsed to no channels"));
            }
            guard
                .m3u_cache
                .insert(channel_id.clone(), (list.clone(), now_secs()));
            list
        }
    };
    let channel = channels
        .get(stream_index as usize)
        .ok_or_else(|| {
            format!(
                "playlist {channel_id} has {} channels, index {stream_index} is out of range",
                channels.len()
            )
        })?
        .clone();
    save_device_state(&state.cache_dir, &guard);
    let channel_url = channel.url.clone();
    let title = if channel.name.is_empty() {
        playlist_name
    } else {
        channel.name.clone()
    };
    drop(guard);
    // The channel entry itself: plain URL -> proxy directly, token -> chain.
    let (url, headers) = if channel_url.to_ascii_lowercase().starts_with("http") {
        (channel_url, HashMap::new())
    } else if channel_url.trim().is_empty() {
        return Err(format!(
            "channel {stream_index} in playlist {channel_id} has no URL"
        ));
    } else {
        let mut guard = state.resolver.lock().await;
        let r = resolve_token_to_url(&state.api.client, &cfg, &mut guard, &channel_url).await;
        save_device_state(&state.cache_dir, &guard);
        drop(guard);
        r?
    };
    let kind = sniff_kind(&state.api.client, &url, &headers, "hls").await;
    Ok(register_resolved(&state, url, headers, kind, title, "hls".to_string()).await)
}

/// Resolve one highlight to a loopback proxy URL. (Additive command —
/// the contract has no highlight resolve; highlights carry `video_url`
/// tokens and would otherwise be unplayable.) `highlight_id` is the
/// highlight's id from `get_highlights()`.
#[tauri::command]
pub async fn resolve_highlight(
    state: State<'_, crate::AppState>,
    highlight_id: String,
) -> Result<ResolveResult, String> {
    let feed = load_highlights_feed(&state.api.client, &state.cache_dir, false).await?;
    let source = feed.get("data").unwrap_or(&feed);
    let highlights = source
        .get("highlights")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let item = highlights
        .iter()
        .find(|h| id_matches(h, &highlight_id))
        .ok_or_else(|| format!("no highlight with id {highlight_id}"))?;
    let first_of = |key: &str| -> Option<String> {
        item.get(key)
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .filter(|t| !t.trim().is_empty())
            .map(|t| t.to_string())
    };
    let token = item
        .get("video_url")
        .and_then(|v| v.as_str())
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.to_string())
        .or_else(|| first_of("video_urls"))
        .or_else(|| {
            item.get("video_url_n")
                .and_then(|v| v.as_str())
                .filter(|t| !t.trim().is_empty())
                .map(|t| t.to_string())
        })
        .or_else(|| first_of("video_urls_n"))
        .ok_or_else(|| format!("highlight {highlight_id} has no video token"))?;
    // Highlight entries carry no `title`; build one from the teams.
    let team_name = |key: &str| {
        item.get(key)
            .and_then(|t| t.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let title = {
        let t1 = team_name("team1");
        let t2 = team_name("team2");
        if !t1.is_empty() && !t2.is_empty() {
            format!("{t1} vs {t2}")
        } else {
            first_of("video_titles").unwrap_or_default()
        }
    };
    let cfg = load_runtime_config(&state.api.client, &state.cache_dir).await;
    let mut guard = state.resolver.lock().await;
    maybe_refresh_dynamic_keys(&state.api.client, &cfg, &mut guard).await;
    let (url, headers) = resolve_token_to_url(&state.api.client, &cfg, &mut guard, &token).await?;
    let kind = sniff_kind(&state.api.client, &url, &headers, "mp4").await;
    save_device_state(&state.cache_dir, &guard);
    drop(guard);
    Ok(register_resolved(&state, url, headers, kind, title, "mp4".to_string()).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixed fixture: the plaintext `iptv://sky:42` encrypted with
    /// key = SHA-256 of the safe part, IV = bytes 0..16, AES-256-CBC.
    const TOKEN_BLOB: &str = "AAECAwQFBgcICQoLDA0OD/pGyhx67q1wKF5mHrZgycI=";
    /// Fixed fixture: `dynamic-part-abc` AES-256-GCM under
    /// SHA-256("STAT" || "PART"), nonce 12 zero bytes.
    const GCM_BLOB: &str = "AAAAAAAAAAAAAAAA0GC6mdcLTt71cxgOuDDstdL1sOMfvxTva29Gh/Mi0A0=";

    #[test]
    fn token_decrypt_fixture_with_safe_part() {
        let plain = decrypt_token_with_parts(TOKEN_BLOB, SAFE_PART, &[])
            .expect("safe part alone decrypts the fixture");
        assert_eq!(plain, "iptv://sky:42");
        // Wrong safe part must not decrypt.
        assert!(decrypt_token_with_parts(TOKEN_BLOB, "wrongpart", &[]).is_none());
        // Extra dynamic parts do not disturb the safe-alone candidate,
        // which is always tried first.
        assert_eq!(
            decrypt_token_with_parts(TOKEN_BLOB, SAFE_PART, &["somepart".to_string()]),
            Some("iptv://sky:42".to_string())
        );
        // Legacy base64-reverse fallback: build the legacy encoding
        // (reverse(b64(plain)) then b64) and check it decodes.
        let legacy = {
            let inner = B64.encode(b"http://example.invalid/live.mp4");
            let reversed: String = inner.chars().rev().collect();
            B64.encode(reversed.as_bytes())
        };
        assert_eq!(
            decrypt_token_with_parts(&legacy, SAFE_PART, &[]).as_deref(),
            Some("http://example.invalid/live.mp4")
        );
    }

    #[test]
    fn hmac_signing_format_matches_independent_vectors() {
        // Vectors computed with Python's hmac (independent implementation).
        assert_eq!(
            iptv_signature("/api/iptv_resolve.php?provider=sky&cid=42", "1764600000"),
            "F3UzhfhZzSCHJjzJ7s11NIuJLIFiXQpUp7X/CEibmIw="
        );
        assert_eq!(
            securelive_signature("/live/resolve?ch=TESTCH", "1764600000"),
            "BKZSrlvPD3k96qeNuUG9G3AKhm44IPKy6b/mWPVo1E0="
        );
        // Base64 is standard, padded, no line wrapping.
        let sig = hmac_sha256_b64(b"k", b"m");
        assert_eq!(sig.len(), 44);
        assert!(sig.ends_with('='));
        assert!(!sig.contains('\n'));
    }

    #[test]
    fn kphp_signature_and_body_shape() {
        let body = kphp_body();
        let parsed: serde_json::Value = serde_json::from_str(&body).expect("body is JSON");
        assert_eq!(parsed.get("app_key").and_then(|v| v.as_str()), Some("001"));
        assert_eq!(parsed.get("cfg_version").and_then(|v| v.as_i64()), Some(2));
        assert_eq!(
            parsed
                .get("keys")
                .and_then(|v| v.as_array())
                .map(|a| a.len()),
            Some(7)
        );
        // Signature: HMAC key = body bytes, msg = static || nonce || install id.
        let static_key = [7u8; 32];
        let nonce = [3u8; 16];
        let sig = kphp_signature(&static_key, &nonce, "install-1", &body);
        let mut msg = Vec::new();
        msg.extend_from_slice(&static_key);
        msg.extend_from_slice(&nonce);
        msg.extend_from_slice(b"install-1");
        assert_eq!(sig, hmac_sha256_b64(body.as_bytes(), &msg));
        // The same construction must be reproducible by hand.
        let expected = hmac_sha256_b64(body.as_bytes(), &msg);
        assert_eq!(sig, expected);
    }

    #[test]
    fn kphp_response_parsing_with_fixture() {
        // GCM fixture decrypts under SHA-256("STAT" || "PART").
        let body = serde_json::json!({
            "ok": true,
            "keys": {"enc_dynamic_part": GCM_BLOB, "api_base_url": GCM_BLOB}
        })
        .to_string();
        let keys = parse_kphp_response(&body, b"STAT", "PART").expect("parses");
        assert_eq!(
            keys.get("enc_dynamic_part").map(|s| s.as_str()),
            Some("dynamic-part-abc")
        );
        assert_eq!(
            keys.get("api_base_url").map(|s| s.as_str()),
            Some("dynamic-part-abc")
        );
        // ok=false is an error naming the step.
        let bad = serde_json::json!({"ok": false, "error": "bad sig"}).to_string();
        assert!(parse_kphp_response(&bad, b"STAT", "PART").is_err());
        // All keys undecryptable is an error.
        let badkeys = serde_json::json!({"ok": true, "keys": {"x": "AAAA"}}).to_string();
        assert!(parse_kphp_response(&badkeys, b"STAT", "PART").is_err());
    }

    #[test]
    fn iptv_response_parsing_with_fixture() {
        let body = serde_json::json!({
            "url": "https://example.invalid/stream.m3u8",
            "headers": {"Referer": "https://example.invalid/", "User-Agent": "UA/1"},
            "expires_at": 1764603600
        })
        .to_string();
        let r = parse_iptv_response(&body, "sky", 42).expect("parses");
        assert_eq!(r.url, "https://example.invalid/stream.m3u8");
        assert_eq!(
            r.headers.get("Referer").map(|s| s.as_str()),
            Some("https://example.invalid/")
        );
        assert_eq!(r.expires_at, Some(1764603600));
        // Error field -> error naming the step.
        let err = serde_json::json!({"error": "unknown provider"}).to_string();
        assert!(parse_iptv_response(&err, "sky", 42).is_err());
        // Empty url -> error naming provider:cid.
        let empty = serde_json::json!({"url": ""}).to_string();
        let e = parse_iptv_response(&empty, "sky", 42).unwrap_err();
        assert!(e.contains("sky:42"), "{e}");
        // Missing expires_at is fine (None).
        let noexp = serde_json::json!({"url": "https://example.invalid/x"}).to_string();
        assert!(parse_iptv_response(&noexp, "p", 1)
            .expect("parses")
            .expires_at
            .is_none());
    }

    #[test]
    fn securelive_and_okru_response_parsing() {
        let hls =
            serde_json::json!({"type": "hls", "url": "https://example.invalid/l.m3u8"}).to_string();
        assert_eq!(
            parse_securelive_response(&hls).expect("hls parses"),
            Some(("https://example.invalid/l.m3u8".to_string(), None))
        );
        let okru = serde_json::json!({"type": "okru", "mid": "12345"}).to_string();
        assert_eq!(
            parse_securelive_response(&okru).expect("okru parses"),
            Some((String::new(), Some("12345".to_string())))
        );
        let bad = serde_json::json!({"type": "unknown"}).to_string();
        assert!(parse_securelive_response(&bad).is_err());
        let okru_body =
            serde_json::json!({"hlsMasterPlaylistUrl": "https://example.invalid/o.m3u8"})
                .to_string();
        assert_eq!(
            parse_okru_response(&okru_body).expect("okru url parses"),
            "https://example.invalid/o.m3u8"
        );
        let fallback =
            serde_json::json!({"hlsPlaybackMasterPlaylistUrl": "https://example.invalid/p.m3u8"})
                .to_string();
        assert_eq!(
            parse_okru_response(&fallback).expect("fallback parses"),
            "https://example.invalid/p.m3u8"
        );
        assert!(parse_okru_response(r#"{"videos": []}"#).is_err());
    }

    #[test]
    fn tv_link_open_parsing() {
        let ok =
            serde_json::json!({"ok": true, "url": "https://example.invalid/s.mpd"}).to_string();
        assert_eq!(
            parse_tv_link_open(&ok).expect("parses"),
            "https://example.invalid/s.mpd"
        );
        let bad = serde_json::json!({"ok": false, "error": "bad pass"}).to_string();
        assert!(parse_tv_link_open(&bad).is_err());
        let empty = serde_json::json!({"ok": true, "url": ""}).to_string();
        assert!(parse_tv_link_open(&empty).is_err());
    }

    #[test]
    fn iptv_token_parsing() {
        assert_eq!(
            parse_iptv_token("sky:42").expect("colon form"),
            ("sky".to_string(), 42)
        );
        assert_eq!(
            parse_iptv_token("sky/42").expect("slash form"),
            ("sky".to_string(), 42)
        );
        assert!(parse_iptv_token("sky").is_err());
        assert!(parse_iptv_token("sky:abc").is_err());
        assert!(parse_iptv_token(":42").is_err());
    }

    #[test]
    fn event_stream_lookup_skips_tokenless_streams() {
        // A stream listed without a token must NOT match: resolve_stream
        // then falls back to the mirror feed instead of failing on an
        // empty token.
        let feed = serde_json::json!({
            "live": [{
                "id": 123,
                "streams": [
                    {"id": 5, "title": "HD", "stream_type": "dash", "stream_url": "", "stream_url_n": ""},
                    {"id": 6, "title": "FHD", "stream_type": "dash", "stream_url": "TOKEN-X"}
                ]
            }],
            "upcoming": [], "ended": []
        });
        assert!(find_event_stream(&feed, "123", "5").is_none());
        assert_eq!(
            find_event_stream(&feed, "123", "6"),
            Some(("TOKEN-X".to_string(), "FHD".to_string(), "dash".to_string()))
        );
        assert!(find_event_stream(&feed, "999", "6").is_none());
        assert!(find_event_stream(&feed, "123", "9").is_none());
    }

    #[test]
    fn category_channel_stream_lookup() {
        // Real feed shape: top-level `categories`, each with `channels`
        // carrying `streams` (tokens live on the stream entries).
        let feed = serde_json::json!({
            "status": true,
            "playlists": [],
            "categories": [{
                "id": 30, "name": "SPORTS CHANNEL",
                "channels": [
                    {"id": 179, "name": "BeIN XTRA", "streams": [
                        {"id": 230, "title": "", "position": 1, "stream_url": "TOKEN-A", "stream_url_n": ""},
                        {"id": 231, "title": "SERVER 2", "position": 2, "stream_url": "", "stream_url_n": "TOKEN-B"}
                    ]},
                    {"id": 204, "name": "WIN SPORTS", "streams": [
                        {"id": 263, "title": "WIN SPORTS", "position": 1, "stream_url": "TOKEN-C", "stream_url_n": ""}
                    ]}
                ]
            }]
        });
        assert_eq!(
            find_category_channel_stream(&feed, "179", 0),
            Some((
                "TOKEN-A".to_string(),
                "BeIN XTRA".to_string(),
                "hls".to_string()
            ))
        );
        // Second stream falls back to `stream_url_n`.
        assert_eq!(
            find_category_channel_stream(&feed, "179", 1),
            Some((
                "TOKEN-B".to_string(),
                "BeIN XTRA".to_string(),
                "hls".to_string()
            ))
        );
        assert_eq!(
            find_category_channel_stream(&feed, "204", 0),
            Some((
                "TOKEN-C".to_string(),
                "WIN SPORTS".to_string(),
                "hls".to_string()
            ))
        );
        // Unknown channel / out-of-range index -> None.
        assert!(find_category_channel_stream(&feed, "999", 0).is_none());
        assert!(find_category_channel_stream(&feed, "179", 5).is_none());
        // A `data`-wrapped feed is accepted too.
        let wrapped = serde_json::json!({"status": true, "data": feed});
        assert_eq!(
            find_category_channel_stream(&wrapped, "204", 0),
            Some((
                "TOKEN-C".to_string(),
                "WIN SPORTS".to_string(),
                "hls".to_string()
            ))
        );
    }

    #[test]
    fn m3u_parsing() {
        let text = "#EXTM3U\n#EXTINF:-1 tvg-id=\"sky1\" tvg-logo=\"https://example.invalid/l.png\" group-title=\"Sports\",Sky Sports 1\nhttps://example.invalid/sky1.m3u8\n#EXTINF:-1 tvg-id=\"\" group-title=\"News\",Nameless\nhttps://example.invalid/n.m3u8\n";
        let chans = parse_m3u(text);
        assert_eq!(chans.len(), 2);
        assert_eq!(chans[0].id, "sky1");
        assert_eq!(chans[0].name, "Sky Sports 1");
        assert_eq!(chans[0].group, "Sports");
        assert_eq!(chans[0].url, "https://example.invalid/sky1.m3u8");
        assert_eq!(chans[1].id, "ch-1");
        assert_eq!(chans[1].name, "Nameless");
        assert!(parse_m3u("#EXTM3U\n").is_empty());
    }

    #[test]
    fn dynamic_keys_status_reports_unavailable_without_static_key() {
        // The wall v2 static key was not recovered, so the k.php path
        // can never run on this build — the UI must say so instead of
        // failing silently. (If the key is ever recovered, this test
        // must be updated alongside the constant.)
        assert!(WALL_V2_STATIC_KEY_HEX.is_empty());
        let cfg = RuntimeConfig {
            use_v2_keys: true,
            ..RuntimeConfig::default()
        };
        assert_eq!(dynamic_keys_status(&cfg), (true, false));
        let cfg = RuntimeConfig::default();
        assert_eq!(dynamic_keys_status(&cfg), (false, false));
    }

    /// WORKER C spot-check (ignored, needs network): the picker's
    /// availability counts must equal what `resolve_stream` can
    /// actually resolve. Loads the merged live feed, picks the live
    /// event with the most streams, and resolves every stream the
    /// merge flags `has_token`. Prints counts + kinds only — never
    /// tokens or URLs.
    #[tokio::test]
    #[ignore]
    async fn step0_spot_check_merged_resolve_counts() {
        use crate::feeds::{load_merged_live_feeds, load_runtime_config, ApiClient};
        let client = ApiClient::new().client;
        let dir = std::env::temp_dir().join("krira-spot-check-merged");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let (result, merged) = load_merged_live_feeds(&client, &dir, true)
            .await
            .expect("merged live feeds load");
        let best = result
            .live
            .iter()
            .max_by_key(|ev| ev.streams.len())
            .expect("at least one live event");
        println!(
            "SPOT event id={} teams={} vs {} streams={} available={} server_time={} mirror_time={}",
            best.id,
            best.team1.name,
            best.team2.name,
            best.streams.len(),
            best.streams.iter().filter(|s| s.has_token).count(),
            result.server_time_utc,
            result.mirror_server_time_utc,
        );
        assert!(!best.streams.is_empty(), "picked event lists streams");
        let cfg = load_runtime_config(&client, &dir).await;
        let mut state = ResolverState {
            device_id: new_uuid(),
            install_id: new_uuid(),
            ..Default::default()
        };
        let mut resolved = 0usize;
        let mut failed = 0usize;
        for s in &best.streams {
            // Look the token up exactly the way resolve_stream does.
            let found = find_event_stream(&merged, &best.id, &s.id);
            if !s.has_token {
                assert!(
                    found.is_none(),
                    "tokenless stream {} must not resolve",
                    s.id
                );
                println!(
                    "SPOT stream {} ({}): flagged unavailable, lookup none as expected",
                    s.id, s.title
                );
                continue;
            }
            let (token, _title, stream_type) =
                found.unwrap_or_else(|| panic!("flagged-available stream {} has no token", s.id));
            match resolve_token_to_url(&client, &cfg, &mut state, &token).await {
                Ok((url, headers)) => {
                    let kind = sniff_kind(&client, &url, &headers, &stream_type).await;
                    resolved += 1;
                    println!(
                        "SPOT stream {} ({}): resolved kind={}",
                        s.id,
                        s.title,
                        kind.as_str()
                    );
                }
                Err(_) => {
                    failed += 1;
                    println!("SPOT stream {} ({}): resolve FAILED", s.id, s.title);
                }
            }
        }
        let available = best.streams.iter().filter(|s| s.has_token).count();
        println!("SPOT available={available} resolved={resolved} failed={failed}");
        assert_eq!(resolved + failed, available);
    }

    /// Live check (ignored, needs network): resolve the first
    /// mirror-feed live token end to end through the tv_link chain
    /// and confirm it yields a playable stream kind. Restored after
    /// the diagnostics cleanup accidentally removed it with the TEMP
    /// tests. Prints the kind only, never tokens or URLs.
    #[tokio::test]
    #[ignore]
    async fn live_tv_link_resolve_of_mirror_token() {
        use crate::feeds::{load_live_feed_mirror, load_runtime_config, ApiClient};
        let client = ApiClient::new().client;
        let feed = load_live_feed_mirror(&client)
            .await
            .expect("mirror live feed loads");
        let mut token: Option<String> = None;
        if let Some(events) = feed.get("live").and_then(|v| v.as_array()) {
            'outer: for ev in events {
                if let Some(streams) = ev.get("streams").and_then(|v| v.as_array()) {
                    for s in streams {
                        let t = s
                            .get("stream_url")
                            .and_then(|v| v.as_str())
                            .filter(|t| !t.trim().is_empty())
                            .map(|t| t.to_string())
                            .or_else(|| {
                                s.get("stream_url_n")
                                    .and_then(|v| v.as_str())
                                    .filter(|t| !t.trim().is_empty())
                                    .map(|t| t.to_string())
                            });
                        if let Some(t) = t {
                            token = Some(t);
                            break 'outer;
                        }
                    }
                }
            }
        }
        let token = token.expect("mirror feed has a live stream with a token");
        let dir = std::env::temp_dir().join("krira-live-test-resolve");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let cfg = load_runtime_config(&client, &dir).await;
        let mut state = ResolverState {
            device_id: new_uuid(),
            install_id: new_uuid(),
            ..Default::default()
        };
        let (url, headers) = resolve_token_to_url(&client, &cfg, &mut state, &token)
            .await
            .expect("tv_link resolve works");
        let kind = sniff_kind(&client, &url, &headers, "").await;
        println!("resolved kind: {}", kind.as_str());
        assert!(matches!(
            kind,
            StreamKind::Hls | StreamKind::Dash | StreamKind::Mp4
        ));
    }

    // ---- DASH decode probe + coverage sweep (2026-12-02) ----
    // Ignored live tests. Resolve + probe in memory; segments are saved
    // ONLY under krira-desktop/scratch-probe/ and deleted after probing.
    // Nothing here prints or stores a stream URL (proxy token URLs only,
    // and even those are not printed).

    struct StreamProbe {
        label: String,
        sport: String,
        server: String,
        kind: String,
        resolved: bool,
        manifest_ok: bool,
        segments_ok: usize,
        segments_tried: usize,
        frames: Option<u64>,
        codec: String,
        note: String,
    }

    impl StreamProbe {
        fn failed(label: &str, sport: &str, server: &str, note: String) -> Self {
            Self {
                label: label.to_string(),
                sport: sport.to_string(),
                server: server.to_string(),
                kind: "n/a".to_string(),
                resolved: false,
                manifest_ok: false,
                segments_ok: 0,
                segments_tried: 0,
                frames: None,
                codec: String::new(),
                note,
            }
        }
        fn ok(&self) -> bool {
            self.resolved
                && self.manifest_ok
                && self.segments_ok > 0
                && self.frames.unwrap_or(0) > 0
        }
    }

    fn scratch_dir() -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("scratch-probe");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// All values of `prefix="..."` in `text`.
    fn attr_values(text: &str, prefix: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(idx) = rest.find(prefix) {
            let after = &rest[idx + prefix.len()..];
            match after.find('"') {
                Some(end) => {
                    out.push(after[..end].to_string());
                    rest = &after[end + 1..];
                }
                None => break,
            }
        }
        out
    }

    /// ffprobe with frame counting (decodes). Returns parsed JSON.
    fn ffprobe_count(path: &std::path::Path) -> Option<serde_json::Value> {
        let out = std::process::Command::new("timeout")
            .args([
                "180",
                "ffprobe",
                "-v",
                "error",
                "-count_frames",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height,nb_read_frames",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    }

    /// Plain ffprobe (no decode): stream list only.
    fn ffprobe_streams(path: &std::path::Path) -> Option<serde_json::Value> {
        let out = std::process::Command::new("timeout")
            .args([
                "120",
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,codec_type,width,height,avg_frame_rate,r_frame_rate",
                "-show_entries",
                "format=duration",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    }

    /// Lenient ffmpeg decode: ignore decode errors, conceal missing
    /// references. Reports the frame= count even when the strict
    /// decoder aborts — distinguishes "content is broken" from
    /// "strict decoder gives up at the first bad macroblock".
    fn ffmpeg_lenient_frame_count(path: &std::path::Path) -> Option<u64> {
        let out = std::process::Command::new("timeout")
            .args([
                "180",
                "ffmpeg",
                "-v",
                "info",
                "-err_detect",
                "ignore_err",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-ec",
                "guess_mvs+deblock",
                "-f",
                "null",
                "-",
            ])
            .output()
            .ok()?;
        let err = String::from_utf8_lossy(&out.stderr);
        let mut best: Option<u64> = None;
        for line in err.lines() {
            if let Some(idx) = line.find("frame=") {
                let num: String = line[idx + 6..]
                    .chars()
                    .skip_while(|c| *c == ' ')
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(n) = num.parse::<u64>() {
                    best = Some(n);
                }
            }
        }
        best.filter(|n| *n > 0)
    }

    /// ffmpeg full decode frame count (fallback when ffprobe counting fails).
    fn ffmpeg_frame_count(path: &std::path::Path) -> Option<u64> {
        let out = std::process::Command::new("timeout")
            .args(["180", "ffmpeg", "-v", "info", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-f", "null", "-"])
            .output()
            .ok()?;
        let err = String::from_utf8_lossy(&out.stderr);
        let mut best: Option<u64> = None;
        for line in err.lines() {
            if let Some(idx) = line.find("frame=") {
                let num: String = line[idx + 6..]
                    .chars()
                    .skip_while(|c| *c == ' ')
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(n) = num.parse::<u64>() {
                    best = Some(n);
                }
            }
        }
        best.filter(|n| *n > 0)
    }

    /// (frames, codec/desc) from an ffprobe-count JSON value.
    fn frames_and_codec(v: &serde_json::Value) -> (Option<u64>, String) {
        let stream = v
            .get("streams")
            .and_then(|s| s.as_array())
            .and_then(|a| a.first());
        let Some(s) = stream else {
            return (None, String::new());
        };
        let frames = s
            .get("nb_read_frames")
            .and_then(|f| f.as_str())
            .and_then(|f| f.parse::<u64>().ok());
        let codec = s
            .get("codec_name")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string();
        let w = s.get("width").and_then(|x| x.as_i64()).unwrap_or(0);
        let h = s.get("height").and_then(|x| x.as_i64()).unwrap_or(0);
        let desc = if w > 0 {
            format!("{codec} {w}x{h}")
        } else {
            codec
        };
        (frames, desc)
    }

    fn codec_desc_plain(v: &serde_json::Value) -> String {
        let mut parts = Vec::new();
        if let Some(streams) = v.get("streams").and_then(|s| s.as_array()) {
            for s in streams {
                let c = s.get("codec_name").and_then(|x| x.as_str()).unwrap_or("?");
                let t = s.get("codec_type").and_then(|x| x.as_str()).unwrap_or("?");
                let w = s.get("width").and_then(|x| x.as_i64()).unwrap_or(0);
                let h = s.get("height").and_then(|x| x.as_i64()).unwrap_or(0);
                if w > 0 {
                    parts.push(format!("{t}:{c} {w}x{h}"));
                } else {
                    parts.push(format!("{t}:{c}"));
                }
                if let Some(fps) = s.get("avg_frame_rate").and_then(|x| x.as_str()) {
                    if fps != "0/0" {
                        parts.push(format!("fps={fps}"));
                    }
                }
            }
        }
        if let Some(d) = v
            .get("format")
            .and_then(|f| f.get("duration"))
            .and_then(|x| x.as_str())
        {
            parts.push(format!("dur={d}s"));
        }
        parts.join(", ")
    }

    struct ProbeCtx {
        client: reqwest::Client,
        cfg: crate::feeds::RuntimeConfig,
        state: ResolverState,
        proxy: std::sync::Arc<hls::ProxyState>,
        pclient: reqwest::Client,
        scratch: std::path::PathBuf,
    }

    async fn probe_setup() -> ProbeCtx {
        use crate::feeds::{load_runtime_config, ApiClient};
        let client = ApiClient::new().client;
        let scratch = scratch_dir();
        let cfg = load_runtime_config(&client, &scratch).await;
        let proxy = std::sync::Arc::new(hls::ProxyState::new());
        hls::start_proxy(std::sync::Arc::clone(&proxy))
            .await
            .expect("loopback proxy starts");
        let pclient = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .expect("proxy test client builds");
        ProbeCtx {
            client,
            cfg,
            state: ResolverState {
                device_id: new_uuid(),
                install_id: new_uuid(),
                ..Default::default()
            },
            proxy,
            pclient,
            scratch,
        }
    }

    async fn proxy_get(
        pclient: &reqwest::Client,
        url: &str,
        range: Option<&str>,
    ) -> Result<(u16, Vec<u8>), String> {
        let mut req = pclient.get(url);
        if let Some(r) = range {
            req = req.header("Range", r);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("proxy fetch failed: {e}"))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("proxy read failed: {e}"))?;
        Ok((status, bytes.to_vec()))
    }

    /// Resolve one token and register the loopback session.
    /// Returns (proxy_url, kind, resolved url, headers).
    async fn resolve_for_probe(
        ctx: &mut ProbeCtx,
        token: &str,
        hint: &str,
    ) -> Result<(String, StreamKind, String, HashMap<String, String>), String> {
        let (url, headers) =
            resolve_token_to_url(&ctx.client, &ctx.cfg, &mut ctx.state, token).await?;
        let kind = sniff_kind(&ctx.client, &url, &headers, hint).await;
        let (proxy_url, _tok) =
            hls::register_session(&ctx.proxy, url.clone(), headers.clone(), kind.clone());
        Ok((proxy_url, kind, url, headers))
    }

    /// Probe one resolved stream through the loopback proxy.
    /// Returns a filled StreamProbe. Files under scratch are deleted.
    async fn probe_stream(
        ctx: &mut ProbeCtx,
        label: &str,
        sport: &str,
        server: &str,
        token: &str,
        hint: &str,
        tag: &str,
    ) -> StreamProbe {
        let (proxy_url, kind, url, headers) = match resolve_for_probe(ctx, token, hint).await {
            Ok(r) => r,
            Err(e) => {
                return StreamProbe::failed(label, sport, server, format!("resolve failed: {e}"));
            }
        };
        let kind_s = kind.as_str().to_string();
        if kind == StreamKind::Unknown {
            // Diagnose: ranged GET of the resolved URL — status,
            // content-type and first printable bytes (never the URL).
            let mut req = ctx.client.get(&url).header("Range", "bytes=0-8191");
            for (k, v) in &headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let diag = match req.send().await {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let ctype = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let body = resp.bytes().await.unwrap_or_default();
                    let head: String = body
                        .iter()
                        .take(48)
                        .map(|b| {
                            if b.is_ascii_graphic() || *b == b' ' {
                                *b as char
                            } else {
                                '.'
                            }
                        })
                        .collect();
                    format!("sniff inconclusive; direct ranged GET HTTP {status} ctype={ctype} first_bytes={head:?}")
                }
                // Never print the raw error: reqwest errors embed the
                // request URL, which must never leave Rust memory.
                Err(_) => {
                    "sniff inconclusive; direct ranged GET failed (network error)".to_string()
                }
            };
            return StreamProbe {
                label: label.to_string(),
                sport: sport.to_string(),
                server: server.to_string(),
                kind: kind_s,
                resolved: true,
                manifest_ok: false,
                segments_ok: 0,
                segments_tried: 0,
                frames: None,
                codec: String::new(),
                note: format!("resolve OK but sniffed kind is unknown; {diag}"),
            };
        }
        let mut probe = StreamProbe {
            label: label.to_string(),
            sport: sport.to_string(),
            server: server.to_string(),
            kind: kind_s,
            resolved: true,
            manifest_ok: false,
            segments_ok: 0,
            segments_tried: 0,
            frames: None,
            codec: String::new(),
            note: String::new(),
        };
        match kind {
            StreamKind::Dash => probe_dash(ctx, &proxy_url, tag, &mut probe).await,
            StreamKind::Hls => probe_hls(ctx, &proxy_url, tag, &mut probe).await,
            StreamKind::Mp4 => probe_mp4(ctx, &proxy_url, tag, &mut probe).await,
            StreamKind::Unknown => unreachable!(),
        }
        probe
    }

    /// One video Representation inside an MPD, with its templates.
    struct DashRep {
        id: String,
        bandwidth: String,
        media: String,
        init: String,
        start_number: u64,
        /// SegmentTimeline entries: (t, d, r).
        timeline: Vec<(u64, u64, i64)>,
    }

    /// Parse the video AdaptationSet of an MPD into its Representations.
    /// Templates are taken per-Representation when present, else from
    /// the AdaptationSet. Only the video set is returned (audio sets
    /// decode to zero video frames by definition).
    fn parse_mpd_video_reps(mpd: &str) -> Vec<DashRep> {
        let mut out = Vec::new();
        let mut rest = mpd;
        while let Some(start) = rest.find("<AdaptationSet") {
            let seg = &rest[start..];
            let Some(tag_end) = seg.find('>') else { break };
            let open_tag = &seg[..tag_end];
            let mime = attr_values(open_tag, "mimeType=\"")
                .into_iter()
                .next()
                .unwrap_or_default();
            let ctype = attr_values(open_tag, "contentType=\"")
                .into_iter()
                .next()
                .unwrap_or_default();
            let is_video = mime.contains("video") || ctype == "video";
            let Some(close_rel) = seg.find("</AdaptationSet>") else {
                break;
            };
            let block = &seg[..close_rel];
            rest = &seg[close_rel + "</AdaptationSet>".len()..];
            if !is_video {
                continue;
            }
            // AdaptationSet-level SegmentTemplate (fallback).
            let set_tpl = block
                .find("<SegmentTemplate")
                .map(|i| {
                    let t = &block[i..];
                    let end = t.find('>').unwrap_or(t.len());
                    t[..end].to_string()
                })
                .unwrap_or_default();
            let set_media = attr_values(&set_tpl, "media=\"")
                .into_iter()
                .next()
                .unwrap_or_default();
            let set_init = attr_values(&set_tpl, "initialization=\"")
                .into_iter()
                .next()
                .unwrap_or_default();
            let set_start: u64 = attr_values(&set_tpl, "startNumber=\"")
                .into_iter()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            // SegmentTimeline (AdaptationSet or Representation level).
            let timeline_of = |text: &str| -> Vec<(u64, u64, i64)> {
                let mut tl = Vec::new();
                if let Some(tl_start) = text.find("<SegmentTimeline") {
                    let tl_seg = &text[tl_start..];
                    let tl_end = tl_seg.find("</SegmentTimeline>").unwrap_or(tl_seg.len());
                    let tl_body = &tl_seg[..tl_end];
                    // Parse <S .../> elements directly.
                    let mut r = tl_body;
                    while let Some(si) = r.find("<S ") {
                        let sseg = &r[si..];
                        let send = sseg.find('>').unwrap_or(sseg.len());
                        let stag = &sseg[..send];
                        let t: u64 = attr_values(stag, "t=\"")
                            .into_iter()
                            .next()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        let d: u64 = attr_values(stag, "d=\"")
                            .into_iter()
                            .next()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        let rep: i64 = attr_values(stag, "r=\"")
                            .into_iter()
                            .next()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        tl.push((t, d, rep));
                        r = &sseg[send..];
                    }
                }
                tl
            };
            let set_timeline = timeline_of(block);
            // Representations inside this set.
            let mut rrest = block;
            while let Some(ri) = rrest.find("<Representation") {
                let rseg = &rrest[ri..];
                let Some(rend) = rseg.find('>') else { break };
                let rtag = &rseg[..rend];
                let self_closing = rtag.ends_with('/');
                let id = attr_values(rtag, "id=\"")
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let bw = attr_values(rtag, "bandwidth=\"")
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                // Representation body (up to </Representation>) for its
                // own SegmentTemplate / SegmentTimeline.
                let body = if self_closing {
                    ""
                } else {
                    match rseg.find("</Representation>") {
                        Some(e) => &rseg[..e],
                        None => "",
                    }
                };
                let rep_tpl = body.find("<SegmentTemplate").map(|i| {
                    let t = &body[i..];
                    let end = t.find('>').unwrap_or(t.len());
                    t[..end].to_string()
                });
                let media = rep_tpl
                    .as_ref()
                    .and_then(|t| attr_values(t, "media=\"").into_iter().next())
                    .unwrap_or_else(|| set_media.clone());
                let init = rep_tpl
                    .as_ref()
                    .and_then(|t| attr_values(t, "initialization=\"").into_iter().next())
                    .unwrap_or_else(|| set_init.clone());
                let start_number: u64 = rep_tpl
                    .as_ref()
                    .and_then(|t| {
                        attr_values(t, "startNumber=\"")
                            .into_iter()
                            .next()
                            .and_then(|s| s.parse().ok())
                    })
                    .unwrap_or(set_start);
                let timeline = {
                    let rt = timeline_of(body);
                    if rt.is_empty() {
                        set_timeline.clone()
                    } else {
                        rt
                    }
                };
                if !media.is_empty() {
                    out.push(DashRep {
                        id,
                        bandwidth: bw,
                        media,
                        init,
                        start_number,
                        timeline,
                    });
                }
                rrest = if self_closing {
                    &rseg[rend + 1..]
                } else {
                    match rseg.find("</Representation>") {
                        Some(e) => &rseg[e + "</Representation>".len()..],
                        None => break,
                    }
                };
            }
        }
        out
    }

    /// DASH: MPD via proxy, init + 3 media segments via proxy, concat,
    /// ffprobe frame count. Segment numbers come from the live edge:
    /// SegmentTimeline's last entries (live MPDs number segments far
    /// past 1), falling back to startNumber..+2 for static MPDs.
    async fn probe_dash(ctx: &mut ProbeCtx, proxy_url: &str, tag: &str, probe: &mut StreamProbe) {
        let (status, body) = match proxy_get(&ctx.pclient, proxy_url, None).await {
            Ok(r) => r,
            Err(e) => {
                probe.note = format!("MPD fetch failed: {e}");
                return;
            }
        };
        if status != 200 {
            probe.note = format!("MPD HTTP {status}");
            return;
        }
        let mpd = String::from_utf8_lossy(&body).into_owned();
        if !mpd.contains("<MPD") {
            probe.note = "MPD body is not a manifest".to_string();
            return;
        }
        probe.manifest_ok = true;
        let reps = parse_mpd_video_reps(&mpd);
        if reps.is_empty() {
            // No video AdaptationSet parsed: fall back to any media
            // template in the manifest (old behaviour) so the probe
            // still says something instead of nothing.
            probe.note =
                "MPD has no parsable video Representation (no media template found)".to_string();
            return;
        }
        // First video Representation (lowest bandwidth is usually first;
        // any decodable video rep proves the stream).
        let rep = &reps[0];
        let subst = |u: &str, n: u64, t: u64| {
            u.replace("$Number$", &n.to_string())
                .replace("$Time$", &t.to_string())
                .replace("$RepresentationID$", &rep.id)
                .replace("$Bandwidth$", &rep.bandwidth)
        };
        // Candidate (number, time) pairs: live edge from the timeline,
        // else startNumber..+2. Eight consecutive segments: these
        // packagers' sub-second segments do not each start with a
        // keyframe, so a 3-segment cold start can land mid-GOP and
        // decode nothing even when the content is fine — a longer run
        // reaches the next IDR.
        let mut candidates: Vec<(u64, u64)> = Vec::new();
        if !rep.timeline.is_empty() {
            // Expand the timeline into (number, time) per segment.
            let mut n = rep.start_number;
            let mut pairs: Vec<(u64, u64)> = Vec::new();
            let mut cur_t: Option<u64> = None;
            for (t, d, r) in &rep.timeline {
                let mut tt = *t;
                if tt == 0 {
                    if let Some(prev_t) = cur_t {
                        tt = prev_t;
                    }
                }
                for _ in 0..=*r {
                    pairs.push((n, tt));
                    n += 1;
                    tt += *d;
                }
                cur_t = Some(tt);
            }
            let take = pairs.len().min(8);
            candidates = pairs[pairs.len() - take..].to_vec();
        }
        if candidates.is_empty() {
            for k in 0..3u64 {
                candidates.push((rep.start_number + k, 0));
            }
        }
        let mut note_parts: Vec<String> = vec![format!(
            "video reps={} picked id={} timeline_entries={} timeline_d={:?}",
            reps.len(),
            if rep.id.is_empty() { "(none)" } else { &rep.id },
            rep.timeline.len(),
            rep.timeline.first().map(|(_, d, _)| *d),
        )];
        let mut fetched: Vec<std::path::PathBuf> = Vec::new();
        let mut seg_paths: Vec<std::path::PathBuf> = Vec::new();
        let mut init_path: Option<std::path::PathBuf> = None;
        if !rep.init.is_empty() {
            let u = subst(&rep.init, candidates[0].0, candidates[0].1);
            let path = ctx.scratch.join(format!("{tag}-init.bin"));
            match proxy_get(&ctx.pclient, &u, None).await {
                Ok((200, bytes)) if !bytes.is_empty() => {
                    if std::fs::write(&path, &bytes).is_ok() {
                        init_path = Some(path.clone());
                        fetched.push(path);
                    }
                }
                Ok((s, _)) => note_parts.push(format!("init HTTP {s}")),
                Err(e) => note_parts.push(format!("init fetch failed: {e}")),
            }
        } else {
            note_parts.push("no initialization template".to_string());
        }
        for (i, (n, t)) in candidates.iter().enumerate() {
            let u = subst(&rep.media, *n, *t);
            probe.segments_tried += 1;
            let path = ctx.scratch.join(format!("{tag}-seg{i}.m4s"));
            match proxy_get(&ctx.pclient, &u, None).await {
                Ok((200, bytes)) if !bytes.is_empty() => {
                    if std::fs::write(&path, &bytes).is_ok() {
                        probe.segments_ok += 1;
                        seg_paths.push(path.clone());
                        fetched.push(path);
                    }
                }
                Ok((s, _)) => note_parts.push(format!("seg n={n} HTTP {s}")),
                Err(e) => note_parts.push(format!("seg n={n} fetch failed: {e}")),
            }
        }
        // Decode evidence, per segment AND combined. A naive init+3-seg
        // concat is unreliable for live DASH (absolute timestamps,
        // possible discontinuities), so a segment only counts as
        // decodable when init+that-segment alone yields frames.
        let init_bytes: Vec<u8> = init_path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_default();
        let has_init = !init_bytes.is_empty();
        let mut per_seg_frames: Vec<u64> = Vec::new();
        let mut seg_sizes: Vec<usize> = Vec::new();
        for (i, sp) in seg_paths.iter().enumerate() {
            let seg = std::fs::read(sp).unwrap_or_default();
            seg_sizes.push(seg.len());
            if !has_init {
                continue;
            }
            let single = ctx.scratch.join(format!("{tag}-single{i}.mp4"));
            let mut buf = init_bytes.clone();
            buf.extend_from_slice(&seg);
            if std::fs::write(&single, &buf).is_ok() {
                if let Some(v) = ffprobe_count(&single) {
                    let (frames, codec) = frames_and_codec(&v);
                    if let Some(f) = frames {
                        per_seg_frames.push(f);
                        if probe.codec.is_empty() {
                            probe.codec = codec;
                        }
                    }
                }
                if per_seg_frames.len() <= i {
                    if let Some(n) = ffmpeg_frame_count(&single) {
                        per_seg_frames.push(n);
                    }
                }
                let _ = std::fs::remove_file(&single);
            }
        }
        note_parts.push(format!("seg_bytes={seg_sizes:?}"));
        if !per_seg_frames.is_empty() {
            let total: u64 = per_seg_frames.iter().sum();
            probe.frames = Some(total);
            note_parts.push(format!("per_seg_frames={per_seg_frames:?}"));
        }
        if probe.frames.is_none() && !seg_paths.is_empty() && !fetched.is_empty() {
            let combined = ctx.scratch.join(format!("{tag}-combined.mp4"));
            let mut buf: Vec<u8> = Vec::new();
            for p in &fetched {
                if let Ok(b) = std::fs::read(p) {
                    buf.extend_from_slice(&b);
                }
            }
            if std::fs::write(&combined, &buf).is_ok() {
                if let Some(v) = ffprobe_count(&combined) {
                    let (frames, codec) = frames_and_codec(&v);
                    probe.frames = frames;
                    if probe.codec.is_empty() {
                        probe.codec = codec;
                    }
                }
                if probe.frames.is_none() || probe.frames == Some(0) {
                    if let Some(n) = ffmpeg_frame_count(&combined) {
                        probe.frames = Some(n);
                    }
                }
                if probe.frames.is_none() {
                    if let Some(v) = ffprobe_streams(&combined) {
                        probe.codec = codec_desc_plain(&v);
                        let derr = ffmpeg_decode_error(&combined);
                        note_parts.push(format!(
                            "combined file probes but frame count failed{}",
                            derr.map(|e| format!("; ffmpeg: {e}")).unwrap_or_default()
                        ));
                    } else {
                        note_parts.push("combined init+segments do not ffprobe".to_string());
                    }
                }
                let _ = std::fs::remove_file(&combined);
            }
        } else if probe.segments_ok == 0 {
            note_parts.push("no media segments fetched".to_string());
        }
        for p in fetched {
            let _ = std::fs::remove_file(p);
        }
        probe.note = note_parts.join("; ");
    }

    /// Informative ffmpeg decode error lines (truncated, no paths/URLs):
    /// lines mentioning an error first, else the last line.
    fn ffmpeg_decode_error(path: &std::path::Path) -> Option<String> {
        let out = std::process::Command::new("timeout")
            .args(["120", "ffmpeg", "-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-f", "null", "-"])
            .output()
            .ok()?;
        let err = String::from_utf8_lossy(&out.stderr);
        let mut picked: Vec<String> = Vec::new();
        for line in err.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            let low = l.to_ascii_lowercase();
            if low.contains("error")
                || low.contains("invalid")
                || low.contains("corrupt")
                || low.contains("moov")
                || low.contains("no such")
                || low.contains("failed")
            {
                picked.push(l.chars().take(160).collect());
            }
            if picked.len() >= 2 {
                break;
            }
        }
        if picked.is_empty() {
            picked.push(
                err.lines()
                    .last()
                    .map(|l| l.trim().chars().take(160).collect())
                    .unwrap_or_default(),
            );
        }
        let joined = picked.join(" | ");
        if joined.trim().is_empty() {
            None
        } else {
            Some(joined)
        }
    }

    /// HLS: playlist via proxy, variant if master, first 3 segments,
    /// ffprobe each (TS) or concat (fMP4 + EXT-X-MAP). A non-200
    /// playlist fetch is retried once with a Range header: some hosts
    /// only answer ranged media requests.
    async fn probe_hls(ctx: &mut ProbeCtx, proxy_url: &str, tag: &str, probe: &mut StreamProbe) {
        let mut note_parts: Vec<String> = Vec::new();
        let (status, body) = match proxy_get(&ctx.pclient, proxy_url, None).await {
            Ok((200, b)) => (200u16, b),
            Ok((s, _)) => match proxy_get(&ctx.pclient, proxy_url, Some("bytes=0-1048575")).await {
                Ok((200, b)) => {
                    note_parts.push(format!("playlist HTTP {s} plain, 200 with Range"));
                    (200u16, b)
                }
                Ok((s2, _)) => {
                    probe.note = format!("playlist HTTP {s} plain, HTTP {s2} with Range");
                    return;
                }
                Err(e) => {
                    probe.note = format!("playlist HTTP {s} plain, Range retry failed: {e}");
                    return;
                }
            },
            Err(e) => {
                probe.note = format!("playlist fetch failed: {e}");
                return;
            }
        };
        let _ = status;
        let playlist = String::from_utf8_lossy(&body).into_owned();
        if !playlist.contains("#EXTM3U") {
            probe.note = "playlist body is not HLS".to_string();
            return;
        }
        probe.manifest_ok = true;
        // Master playlist -> first variant; media playlist -> segments.
        let mut media_text = playlist.clone();
        if playlist.contains("#EXT-X-STREAM-INF") {
            let variant = playlist
                .lines()
                .find(|l| !l.starts_with('#') && !l.trim().is_empty())
                .map(|l| l.trim().to_string());
            match variant {
                Some(v) => match proxy_get(&ctx.pclient, &v, None).await {
                    Ok((200, b)) => media_text = String::from_utf8_lossy(&b).into_owned(),
                    Ok((s, _)) => {
                        probe.note = format!("variant playlist HTTP {s}");
                        return;
                    }
                    Err(e) => {
                        probe.note = format!("variant fetch failed: {e}");
                        return;
                    }
                },
                None => {
                    probe.note = "master playlist has no variant line".to_string();
                    return;
                }
            }
        }
        let seg_urls: Vec<String> = media_text
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .take(3)
            .map(|l| l.trim().to_string())
            .collect();
        if seg_urls.is_empty() {
            probe.note = "media playlist has no segment lines".to_string();
            return;
        }
        // EXT-X-MAP init (fMP4 HLS).
        let mut init_path: Option<std::path::PathBuf> = None;
        for uri in attr_values(&media_text, "URI=\"") {
            if media_text.contains("#EXT-X-MAP") {
                let path = ctx.scratch.join(format!("{tag}-map.bin"));
                if let Ok((200, bytes)) = proxy_get(&ctx.pclient, &uri, None).await {
                    if std::fs::write(&path, &bytes).is_ok() {
                        init_path = Some(path);
                    }
                }
                break;
            }
        }
        let mut seg_paths: Vec<std::path::PathBuf> = Vec::new();
        let mut total_frames: u64 = 0;
        let mut any_frames = false;
        for (i, u) in seg_urls.iter().enumerate() {
            probe.segments_tried += 1;
            let path = ctx.scratch.join(format!("{tag}-seg{i}.ts"));
            match proxy_get(&ctx.pclient, u, None).await {
                Ok((200, bytes)) if !bytes.is_empty() => {
                    if std::fs::write(&path, &bytes).is_err() {
                        continue;
                    }
                    probe.segments_ok += 1;
                    seg_paths.push(path.clone());
                    if let Some(v) = ffprobe_count(&path) {
                        let (frames, codec) = frames_and_codec(&v);
                        if probe.codec.is_empty() {
                            probe.codec = codec;
                        }
                        if let Some(f) = frames {
                            total_frames += f;
                            any_frames = true;
                        }
                    }
                }
                Ok((s, _)) => note_parts.push(format!("seg {i} HTTP {s}")),
                Err(e) => note_parts.push(format!("seg {i} fetch failed: {e}")),
            }
        }
        if any_frames {
            probe.frames = Some(total_frames);
        } else if !seg_paths.is_empty() {
            // Try init + segments concatenated (fMP4 HLS).
            let combined = ctx.scratch.join(format!("{tag}-combined.mp4"));
            let mut buf: Vec<u8> = Vec::new();
            if let Some(ip) = &init_path {
                if let Ok(b) = std::fs::read(ip) {
                    buf.extend_from_slice(&b);
                }
            }
            for p in &seg_paths {
                if let Ok(b) = std::fs::read(p) {
                    buf.extend_from_slice(&b);
                }
            }
            if std::fs::write(&combined, &buf).is_ok() {
                if let Some(v) = ffprobe_count(&combined) {
                    let (frames, codec) = frames_and_codec(&v);
                    probe.frames = frames;
                    if probe.codec.is_empty() {
                        probe.codec = codec;
                    }
                }
                if probe.frames.is_none() {
                    probe.frames = ffmpeg_frame_count(&combined);
                }
                if probe.frames.is_none() {
                    if let Some(v) = ffprobe_streams(&combined) {
                        probe.codec = codec_desc_plain(&v);
                        note_parts.push("segments probe but frame count failed".to_string());
                    }
                }
                let _ = std::fs::remove_file(&combined);
            }
        }
        if let Some(ip) = init_path {
            let _ = std::fs::remove_file(ip);
        }
        for p in seg_paths {
            let _ = std::fs::remove_file(p);
        }
        probe.note = note_parts.join("; ");
    }

    /// MP4: first ~1 MB via proxy range request + ffprobe; if the
    /// partial file is inconclusive, fetch the whole file (capped) once.
    async fn probe_mp4(ctx: &mut ProbeCtx, proxy_url: &str, tag: &str, probe: &mut StreamProbe) {
        let path = ctx.scratch.join(format!("{tag}-part.mp4"));
        match proxy_get(&ctx.pclient, proxy_url, Some("bytes=0-1048575")).await {
            Ok((status, bytes)) if (status == 200 || status == 206) && !bytes.is_empty() => {
                probe.manifest_ok = true;
                probe.segments_tried = 1;
                probe.segments_ok = 1;
                if std::fs::write(&path, &bytes).is_ok() {
                    if let Some(v) = ffprobe_count(&path) {
                        let (frames, codec) = frames_and_codec(&v);
                        probe.frames = frames;
                        probe.codec = codec;
                    }
                    if probe.frames.is_none() {
                        probe.frames = ffmpeg_frame_count(&path);
                    }
                    if probe.frames.is_none() {
                        if let Some(v) = ffprobe_streams(&path) {
                            probe.codec = codec_desc_plain(&v);
                            probe.note =
                                "partial (1 MB) file probes but no frames decoded yet".to_string();
                        } else {
                            probe.note =
                                "partial (1 MB) file does not ffprobe (moov may be at file end)"
                                    .to_string();
                        }
                    }
                    let _ = std::fs::remove_file(&path);
                }
                if probe.frames.is_some() {
                    return;
                }
                // Full fetch (cap 200 MB) as a second attempt.
                match proxy_get(&ctx.pclient, proxy_url, None).await {
                    Ok((200, full)) if full.len() < 200_000_000 => {
                        let full_path = ctx.scratch.join(format!("{tag}-full.mp4"));
                        if std::fs::write(&full_path, &full).is_ok() {
                            if let Some(v) = ffprobe_count(&full_path) {
                                let (frames, codec) = frames_and_codec(&v);
                                probe.frames = frames;
                                probe.codec = codec;
                            }
                            if probe.frames.is_none() {
                                probe.frames = ffmpeg_frame_count(&full_path);
                            }
                            if probe.frames.is_none() {
                                probe.note = format!(
                                    "{}; full file ({} bytes) also yields no frames",
                                    probe.note,
                                    full.len()
                                );
                            } else {
                                probe.note =
                                    format!("frames from full file ({} bytes)", full.len());
                            }
                            let _ = std::fs::remove_file(&full_path);
                        }
                    }
                    Ok((s, _)) => probe.note = format!("{}; full fetch HTTP {s}", probe.note),
                    Err(e) => probe.note = format!("{}; full fetch failed: {e}", probe.note),
                }
            }
            Ok((s, _)) => probe.note = format!("MP4 range fetch HTTP {s}"),
            Err(e) => probe.note = format!("MP4 fetch failed: {e}"),
        }
    }

    fn event_label(ev: &serde_json::Value) -> String {
        let team = |k: &str| {
            ev.get(k)
                .and_then(|t| t.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let t1 = team("team1");
        let t2 = team("team2");
        let tourn = ev
            .get("tournament")
            .and_then(|t| t.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !t1.is_empty() && !t2.is_empty() {
            format!("{t1} vs {t2} [{tourn}]")
        } else {
            ev.get("event")
                .and_then(|e| e.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("?")
                .to_string()
        }
    }

    fn event_sport(ev: &serde_json::Value) -> String {
        ev.get("sport")
            .and_then(|s| s.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string()
    }

    /// (label, sport, [(server title, stream_type, token)]) for live
    /// events carrying at least one token.
    #[allow(clippy::type_complexity)]
    fn live_events_with_tokens(
        feed: &serde_json::Value,
    ) -> Vec<(String, String, Vec<(String, String, String)>)> {
        let mut out = Vec::new();
        let Some(events) = feed.get("live").and_then(|v| v.as_array()) else {
            return out;
        };
        for ev in events {
            let mut streams = Vec::new();
            if let Some(list) = ev.get("streams").and_then(|v| v.as_array()) {
                for s in list {
                    let token = s
                        .get("stream_url")
                        .and_then(|v| v.as_str())
                        .filter(|t| !t.trim().is_empty())
                        .map(|t| t.to_string())
                        .or_else(|| {
                            s.get("stream_url_n")
                                .and_then(|v| v.as_str())
                                .filter(|t| !t.trim().is_empty())
                                .map(|t| t.to_string())
                        });
                    if let Some(t) = token {
                        streams.push((
                            s.get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            s.get("stream_type")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            t,
                        ));
                    }
                }
            }
            if !streams.is_empty() {
                out.push((event_label(ev), event_sport(ev), streams));
            }
        }
        out
    }

    /// (channel name, [(server title, stream_type, token)]) for channels
    /// carrying at least one token.
    #[allow(clippy::type_complexity)]
    fn channels_with_tokens(
        feed: &serde_json::Value,
    ) -> Vec<(String, Vec<(String, String, String)>)> {
        let mut out = Vec::new();
        let source = feed.get("data").unwrap_or(feed);
        let Some(cats) = source.get("categories").and_then(|v| v.as_array()) else {
            return out;
        };
        for cat in cats {
            let Some(channels) = cat.get("channels").and_then(|v| v.as_array()) else {
                continue;
            };
            for ch in channels {
                let name = ch
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let mut streams = Vec::new();
                if let Some(list) = ch.get("streams").and_then(|v| v.as_array()) {
                    for s in list {
                        let token = s
                            .get("stream_url")
                            .and_then(|v| v.as_str())
                            .filter(|t| !t.trim().is_empty())
                            .map(|t| t.to_string())
                            .or_else(|| {
                                s.get("stream_url_n")
                                    .and_then(|v| v.as_str())
                                    .filter(|t| !t.trim().is_empty())
                                    .map(|t| t.to_string())
                            });
                        if let Some(t) = token {
                            streams.push((
                                s.get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                s.get("stream_type")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                t,
                            ));
                        }
                    }
                }
                if !streams.is_empty() {
                    out.push((name, streams));
                }
            }
        }
        out
    }

    fn print_probe(p: &StreamProbe) {
        println!(
            "  [{}] {} ({}) | server={} | kind={} | resolved={} manifest={} segs={}/{} frames={} codec={} {}",
            if p.ok() { "OK " } else { "FAIL" },
            p.label,
            p.sport,
            if p.server.is_empty() { "(unnamed)" } else { &p.server },
            p.kind,
            p.resolved,
            p.manifest_ok,
            p.segments_ok,
            p.segments_tried,
            p.frames.map(|f| f.to_string()).unwrap_or_else(|| "-".to_string()),
            if p.codec.is_empty() { "-" } else { &p.codec },
            if p.note.is_empty() { String::new() } else { format!("// {}", p.note) },
        );
    }

    fn print_summary(title: &str, probes: &[StreamProbe]) {
        let total = probes.len();
        let ok = probes.iter().filter(|p| p.ok()).count();
        println!("\n=== {title}: {ok} of {total} stream OK ===");
        for kind in ["hls", "dash", "mp4", "n/a"] {
            let ks: Vec<&StreamProbe> = probes.iter().filter(|p| p.kind == kind).collect();
            if !ks.is_empty() {
                let kok = ks.iter().filter(|p| p.ok()).count();
                println!("  {kind}: {kok} of {} OK", ks.len());
            }
        }
        for p in probes {
            println!(
                "  {} | {} | {} | {}",
                if p.ok() { "OK  " } else { "FAIL" },
                p.label,
                if p.server.is_empty() {
                    "(unnamed)"
                } else {
                    &p.server
                },
                p.kind,
            );
        }
    }

    /// Task 1: DASH decode probe. The feed's `stream_type` hint is not
    /// trusted (live DASH streams have been listed as other types), so
    /// each live token stream is resolved + sniffed first and the DASH
    /// ones are probed. Target: 3 different live events (mixed sports
    /// when the feed allows); if the feed currently carries fewer DASH
    /// streams, that is reported, not invented.
    #[tokio::test]
    #[ignore]
    #[allow(clippy::type_complexity)]
    async fn probe_dash_decode() {
        use crate::feeds::load_live_feed_mirror;
        let mut ctx = probe_setup().await;
        let feed = load_live_feed_mirror(&ctx.client)
            .await
            .expect("mirror live feed loads");
        let events = live_events_with_tokens(&feed);
        println!("live events with tokens: {}", events.len());
        // Sport-diverse order: one event per sport first, then the rest.
        let mut ordered: Vec<(String, String, Vec<(String, String, String)>)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for ev in &events {
            if !seen.contains(&ev.1) {
                seen.push(ev.1.clone());
                ordered.push(ev.clone());
            }
        }
        for ev in &events {
            if !ordered.iter().any(|p| p.0 == ev.0) {
                ordered.push(ev.clone());
            }
        }
        let mut probes: Vec<StreamProbe> = Vec::new();
        let mut dash_events = 0usize;
        let mut sniffed: Vec<(String, String)> = Vec::new(); // (label, kind)
        for (i, (label, sport, streams)) in ordered.iter().enumerate() {
            if dash_events >= 3 {
                break;
            }
            for (j, (server, stype, token)) in streams.iter().enumerate() {
                if dash_events >= 3 {
                    break;
                }
                println!(" resolving {label} / {server} (hint={stype}) ...");
                let (proxy_url, kind, _url, _headers) =
                    match resolve_for_probe(&mut ctx, token, stype).await {
                        Ok(r) => r,
                        Err(e) => {
                            println!("  resolve failed: {e}");
                            probes.push(StreamProbe::failed(
                                label,
                                sport,
                                server,
                                format!("resolve failed: {e}"),
                            ));
                            continue;
                        }
                    };
                sniffed.push((label.clone(), kind.as_str().to_string()));
                if kind != StreamKind::Dash {
                    println!(
                        "  sniffed kind={} (not DASH, skipping decode probe)",
                        kind.as_str()
                    );
                    continue;
                }
                dash_events += 1;
                let tag = format!("dash-{i}-{j}");
                let mut p = StreamProbe {
                    label: label.clone(),
                    sport: sport.clone(),
                    server: server.clone(),
                    kind: "dash".to_string(),
                    resolved: true,
                    manifest_ok: false,
                    segments_ok: 0,
                    segments_tried: 0,
                    frames: None,
                    codec: String::new(),
                    note: String::new(),
                };
                println!(" probing DASH {label} / {server} ...");
                probe_dash(&mut ctx, &proxy_url, &tag, &mut p).await;
                print_probe(&p);
                probes.push(p);
            }
        }
        println!("sniffed kinds across live token streams:");
        for (label, kind) in &sniffed {
            println!("  {label}: {kind}");
        }
        print_summary("TASK 1 — DASH decode probe", &probes);
        println!("DASH events probed: {dash_events} (target 3)");
        assert!(
            !probes.is_empty(),
            "no live token stream could be resolved at all"
        );
    }

    /// Count (total frames, keyframes) in a file via ffprobe show_frames.
    fn ffprobe_frame_kinds(path: &std::path::Path) -> Option<(u64, u64)> {
        let out = std::process::Command::new("timeout")
            .args([
                "180",
                "ffprobe",
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "frame=key_frame",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut total = 0u64;
        let mut keys = 0u64;
        for line in text.lines() {
            let l = line.trim();
            if l == "0" || l == "1" {
                total += 1;
                if l == "1" {
                    keys += 1;
                }
            }
        }
        Some((total, keys))
    }

    /// Task 1 follow-up: keyframe spacing. For each live DASH stream,
    /// fetch init + the last 24 segments and count total frames and
    /// keyframes in the run. Sparse/absent keyframes explain flaky
    /// cold-start decode (open GOP / long GOP); a healthy stream shows
    /// an IDR every few seconds.
    #[tokio::test]
    #[ignore]
    async fn probe_dash_keyframes() {
        use crate::feeds::load_live_feed_mirror;
        let mut ctx = probe_setup().await;
        let feed = load_live_feed_mirror(&ctx.client)
            .await
            .expect("mirror live feed loads");
        let events = live_events_with_tokens(&feed);
        let mut done = 0;
        for (i, (label, sport, streams)) in events.iter().enumerate() {
            if done >= 3 {
                break;
            }
            for (j, (server, stype, token)) in streams.iter().enumerate() {
                if done >= 3 {
                    break;
                }
                let (proxy_url, kind, _u, _h) =
                    match resolve_for_probe(&mut ctx, token, stype).await {
                        Ok(r) => r,
                        Err(e) => {
                            println!("{label} / {server}: resolve failed: {e}");
                            continue;
                        }
                    };
                if kind != StreamKind::Dash {
                    continue;
                }
                done += 1;
                let tag = format!("kf-{i}-{j}");
                let (status, body) = match proxy_get(&ctx.pclient, &proxy_url, None).await {
                    Ok(r) => r,
                    Err(e) => {
                        println!("{label} / {server}: MPD fetch failed: {e}");
                        continue;
                    }
                };
                if status != 200 {
                    println!("{label} / {server}: MPD HTTP {status}");
                    continue;
                }
                let mpd = String::from_utf8_lossy(&body).into_owned();
                let reps = parse_mpd_video_reps(&mpd);
                if reps.is_empty() {
                    println!("{label} / {server}: no video reps parsed");
                    continue;
                }
                let rep = &reps[0];
                let subst = |u: &str, n: u64, t: u64| {
                    u.replace("$Number$", &n.to_string())
                        .replace("$Time$", &t.to_string())
                        .replace("$RepresentationID$", &rep.id)
                        .replace("$Bandwidth$", &rep.bandwidth)
                };
                let mut pairs: Vec<(u64, u64)> = Vec::new();
                let mut n = rep.start_number;
                let mut cur_t: Option<u64> = None;
                for (t, d, r) in &rep.timeline {
                    let mut tt = *t;
                    if cur_t.is_some() && tt == 0 {
                        tt = cur_t.unwrap();
                    }
                    for _ in 0..=*r {
                        pairs.push((n, tt));
                        n += 1;
                        tt += *d;
                    }
                    cur_t = Some(tt);
                }
                let take = pairs.len().min(24);
                let cands = pairs[pairs.len() - take..].to_vec();
                let mut fetched: Vec<std::path::PathBuf> = Vec::new();
                let mut segs_ok = 0usize;
                if !rep.init.is_empty() {
                    let u = subst(&rep.init, cands[0].0, cands[0].1);
                    let path = ctx.scratch.join(format!("{tag}-init.bin"));
                    if let Ok((200, bytes)) = proxy_get(&ctx.pclient, &u, None).await {
                        if !bytes.is_empty() && std::fs::write(&path, &bytes).is_ok() {
                            fetched.push(path);
                        }
                    }
                }
                for (k, (num, tm)) in cands.iter().enumerate() {
                    let u = subst(&rep.media, *num, *tm);
                    let path = ctx.scratch.join(format!("{tag}-seg{k}.m4s"));
                    if let Ok((200, bytes)) = proxy_get(&ctx.pclient, &u, None).await {
                        if !bytes.is_empty() && std::fs::write(&path, &bytes).is_ok() {
                            segs_ok += 1;
                            fetched.push(path);
                        }
                    }
                }
                let combined = ctx.scratch.join(format!("{tag}-combined.mp4"));
                let mut buf: Vec<u8> = Vec::new();
                for p in &fetched {
                    if let Ok(b) = std::fs::read(p) {
                        buf.extend_from_slice(&b);
                    }
                }
                let _ = std::fs::write(&combined, &buf);
                let counted = ffprobe_count(&combined);
                let (cframes, codec) = counted
                    .as_ref()
                    .map(frames_and_codec)
                    .unwrap_or((None, String::new()));
                let kinds = ffprobe_frame_kinds(&combined);
                let lenient = ffmpeg_lenient_frame_count(&combined);
                let streams_desc = ffprobe_streams(&combined)
                    .map(|v| codec_desc_plain(&v))
                    .unwrap_or_default();
                println!(
                    "{label} ({sport}) / {server}: segs {segs_ok}/{} counted_frames={} codec={} show_frames={:?} lenient_frames={} streams={}",
                    cands.len(),
                    cframes.map(|f| f.to_string()).unwrap_or_else(|| "-".to_string()),
                    codec,
                    kinds.map(|(t, k)| format!("total={t} keyframes={k}")).unwrap_or_else(|| "-".to_string()),
                    lenient.map(|f| f.to_string()).unwrap_or_else(|| "-".to_string()),
                    streams_desc,
                );
                let _ = std::fs::remove_file(&combined);
                for p in fetched {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        println!("DASH streams keyframe-probed: {done}");
        assert!(done > 0, "no live DASH stream found to keyframe-probe");
    }

    /// Per-frame detail of one file: (frames, keyframes, first pts,
    /// last pts) via ffprobe show_frames.
    fn ffprobe_frame_detail(path: &std::path::Path) -> Option<(u64, u64, f64, f64)> {
        let out = std::process::Command::new("timeout")
            .args([
                "180",
                "ffprobe",
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "frame=key_frame,pts_time",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut total = 0u64;
        let mut keys = 0u64;
        let mut first: Option<f64> = None;
        let mut last: Option<f64> = None;
        for line in text.lines() {
            let mut parts = line.split(',');
            let kf = parts.next().unwrap_or("").trim();
            let pts: f64 = parts.next().unwrap_or("").trim().parse().ok()?;
            if kf != "0" && kf != "1" {
                continue;
            }
            total += 1;
            if kf == "1" {
                keys += 1;
            }
            if first.is_none() {
                first = Some(pts);
            }
            last = Some(pts);
        }
        Some((total, keys, first.unwrap_or(0.0), last.unwrap_or(0.0)))
    }

    /// Task 1 follow-up: MPD structure + per-segment frame detail for
    /// the first live DASH stream. Prints structure only (no URLs):
    /// timescale, template variables, frameRate, timeline shape — plus
    /// per-segment decoded frames and their pts span, to tell a
    /// one-GOP-then-abort apart from sparse decode throughout.
    #[tokio::test]
    #[ignore]
    async fn probe_dash_segment_detail() {
        use crate::feeds::load_live_feed_mirror;
        let mut ctx = probe_setup().await;
        let feed = load_live_feed_mirror(&ctx.client)
            .await
            .expect("mirror live feed loads");
        let events = live_events_with_tokens(&feed);
        let mut target: Option<(String, String, String, String, String)> = None;
        'outer: for (label, sport, streams) in &events {
            for (server, stype, token) in streams {
                let (proxy_url, kind, _u, _h) =
                    match resolve_for_probe(&mut ctx, token, stype).await {
                        Ok(r) => r,
                        Err(_) => continue,
                    };
                if kind == StreamKind::Dash {
                    target = Some((
                        label.clone(),
                        sport.clone(),
                        server.clone(),
                        token.clone(),
                        proxy_url,
                    ));
                    break 'outer;
                }
            }
        }
        let (label, sport, server, _token, proxy_url) = target.expect("a live DASH stream exists");
        println!("target: {label} ({sport}) / {server}");
        let (status, body) = proxy_get(&ctx.pclient, &proxy_url, None)
            .await
            .expect("MPD fetch");
        assert_eq!(status, 200, "MPD HTTP {status}");
        let mpd = String::from_utf8_lossy(&body).into_owned();
        // Structural facts only (no URLs, no hosts).
        let tpl = mpd
            .find("<SegmentTemplate")
            .map(|i| {
                let t = &mpd[i..];
                let end = t.find('>').unwrap_or(t.len());
                t[..end].to_string()
            })
            .unwrap_or_default();
        let timescale = attr_values(&tpl, "timescale=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        let duration = attr_values(&tpl, "duration=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        let start_number = attr_values(&tpl, "startNumber=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        let media_tpl = attr_values(&tpl, "media=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        let init_tpl = attr_values(&tpl, "initialization=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        let media_vars = ["$Number$", "$Time$", "$RepresentationID$", "$Bandwidth$"]
            .iter()
            .filter(|v| media_tpl.contains(**v))
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        let init_vars = ["$Number$", "$Time$", "$RepresentationID$", "$Bandwidth$"]
            .iter()
            .filter(|v| init_tpl.contains(**v))
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        let framerate = attr_values(&mpd, "frameRate=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        let codecs = attr_values(&mpd, "codecs=\"")
            .into_iter()
            .next()
            .unwrap_or_default();
        println!(
            "SegmentTemplate timescale={timescale} duration={duration} startNumber={start_number}"
        );
        println!("media vars=[{media_vars}] init vars=[{init_vars}] frameRate={framerate} codecs={codecs}");
        let reps = parse_mpd_video_reps(&mpd);
        println!("video reps parsed: {}", reps.len());
        let rep = reps.first().expect("video rep");
        let mut pairs: Vec<(u64, u64)> = Vec::new();
        let mut n = rep.start_number;
        let mut cur_t: Option<u64> = None;
        for (t, d, r) in &rep.timeline {
            let mut tt = *t;
            if cur_t.is_some() && tt == 0 {
                tt = cur_t.unwrap();
            }
            for _ in 0..=*r {
                pairs.push((n, tt));
                n += 1;
                tt += *d;
            }
            cur_t = Some(tt);
        }
        println!(
            "timeline S entries={} expanded segments={} first pair={:?} last pair={:?} segment_d={:?}",
            rep.timeline.len(),
            pairs.len(),
            pairs.first(),
            pairs.last(),
            rep.timeline.first().map(|(_, d, _)| *d),
        );
        let subst = |u: &str, num: u64, tm: u64| {
            u.replace("$Number$", &num.to_string())
                .replace("$Time$", &tm.to_string())
                .replace("$RepresentationID$", &rep.id)
                .replace("$Bandwidth$", &rep.bandwidth)
        };
        let take = pairs.len().min(4);
        let cands = pairs[pairs.len() - take..].to_vec();
        let mut init_bytes: Vec<u8> = Vec::new();
        if !rep.init.is_empty() {
            let u = subst(&rep.init, cands[0].0, cands[0].1);
            if let Ok((200, bytes)) = proxy_get(&ctx.pclient, &u, None).await {
                init_bytes = bytes;
            }
        }
        println!("init bytes: {}", init_bytes.len());
        for (k, (num, tm)) in cands.iter().enumerate() {
            let u = subst(&rep.media, *num, *tm);
            let path = ctx.scratch.join(format!("detail-seg{k}.m4s"));
            match proxy_get(&ctx.pclient, &u, None).await {
                Ok((200, bytes)) if !bytes.is_empty() => {
                    let single = ctx.scratch.join(format!("detail-single{k}.mp4"));
                    let mut buf = init_bytes.clone();
                    buf.extend_from_slice(&bytes);
                    let _ = std::fs::write(&single, &buf);
                    let detail = ffprobe_frame_detail(&single);
                    println!(
                        "seg {k} (n={num} t={tm}): bytes={} init+seg frames={:?}",
                        bytes.len(),
                        detail.map(|(t, kf, p0, p1)| format!(
                            "total={t} key={kf} pts {p0:.3}..{p1:.3}"
                        )),
                    );
                    let _ = std::fs::remove_file(&single);
                    let _ = std::fs::remove_file(&path);
                }
                Ok((s, _)) => println!("seg {k} (n={num}): HTTP {s}"),
                Err(e) => println!("seg {k} (n={num}): fetch failed: {e}"),
            }
        }
    }

    /// Task 2: coverage sweep. >=5 live events (mixed sports) x all
    /// token streams, plus >=5 channels (DAZN / Star Sports / Willow /
    /// FANCODE when present) x all token streams.
    #[tokio::test]
    #[ignore]
    #[allow(clippy::type_complexity)]
    async fn probe_coverage_sweep() {
        use crate::feeds::{load_channels_feed_mirror, load_live_feed_mirror};
        let mut ctx = probe_setup().await;
        let feed = load_live_feed_mirror(&ctx.client)
            .await
            .expect("mirror live feed loads");
        let events = live_events_with_tokens(&feed);
        println!("live events with tokens: {}", events.len());
        // Sport-diverse pick: one per sport first, then fill to 6.
        let mut picked: Vec<(String, String, Vec<(String, String, String)>)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for ev in &events {
            if picked.len() >= 6 {
                break;
            }
            if !seen.contains(&ev.1) {
                seen.push(ev.1.clone());
                picked.push(ev.clone());
            }
        }
        for ev in &events {
            if picked.len() >= 6 {
                break;
            }
            if !picked.iter().any(|p| p.0 == ev.0) {
                picked.push(ev.clone());
            }
        }
        println!("events picked: {}", picked.len());
        let mut probes: Vec<StreamProbe> = Vec::new();
        for (i, (label, sport, streams)) in picked.iter().enumerate() {
            for (j, (server, stype, token)) in streams.iter().enumerate() {
                let tag = format!("ev-{i}-{j}");
                println!(" probing event {label} / {server} ({stype}) ...");
                let p = probe_stream(&mut ctx, label, sport, server, token, stype, &tag).await;
                print_probe(&p);
                probes.push(p);
            }
        }
        // Channels.
        let cfeed = load_channels_feed_mirror(&ctx.client)
            .await
            .expect("mirror channels feed loads");
        let channels = channels_with_tokens(&cfeed);
        println!("channels with tokens: {}", channels.len());
        let wanted = ["dazn", "star sports", "willow", "fancode"];
        let mut picked_ch: Vec<(String, Vec<(String, String, String)>)> = Vec::new();
        for w in wanted {
            if let Some(ch) = channels
                .iter()
                .find(|(n, _)| n.to_ascii_lowercase().contains(w))
            {
                if !picked_ch.iter().any(|(n, _)| n == &ch.0) {
                    picked_ch.push(ch.clone());
                }
            }
        }
        for ch in &channels {
            if picked_ch.len() >= 5 {
                break;
            }
            if !picked_ch.iter().any(|(n, _)| n == &ch.0) {
                picked_ch.push(ch.clone());
            }
        }
        println!(
            "channels picked: {}",
            picked_ch
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        for (i, (name, streams)) in picked_ch.iter().enumerate() {
            for (j, (server, stype, token)) in streams.iter().enumerate() {
                let tag = format!("ch-{i}-{j}");
                println!(" probing channel {name} / {server} ({stype}) ...");
                let p = probe_stream(&mut ctx, name, "channel", server, token, stype, &tag).await;
                print_probe(&p);
                probes.push(p);
            }
        }
        print_summary("TASK 2 — coverage sweep", &probes);
        println!(
            "events picked: {} (target >=5), channels picked: {} (target >=5) — shortfall, if any, is the live feed's current content, not a probe skip",
            picked.len(),
            picked_ch.len()
        );
        assert!(!picked.is_empty(), "no live event with a token in the feed");
        assert!(!picked_ch.is_empty(), "no channel with a token in the feed");
    }
}
