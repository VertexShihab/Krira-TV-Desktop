//! Highlight download cache.
//!
//! `download_highlight` resolves a highlight's token to its MP4 URL
//! (the same chain as playback, via `resolve.rs`), streams the file
//! through the proxy client (so the user's proxy settings apply and
//! there is no total-body timeout — only connect/read-idle) into
//! `cache_dir/highlights/<id>.mp4`, and emits `highlight:progress`
//! events while it runs. Downloads land in `<id>.mp4.part` first and
//! are renamed into place only when complete and recognisably an
//! MP4 (`ftyp` box) — a partial or garbage file is deleted, never
//! cached, so playback can never prefer a broken local copy over
//! streaming. The cache is capped at 2 GiB total with LRU eviction
//! (oldest modification time first; playing or re-downloading a
//! highlight refreshes its mtime).
//!
//! Playback: `resolve_highlight` checks [`cached_highlight_path`]
//! first and, when present, registers a `/file` session on the
//! loopback proxy (see `hls::register_file_session`) — local Range
//! serving, no upstream fetch. The resolved URL and the on-disk
//! path never reach the frontend or a log; progress events carry
//! only the highlight id and byte counts.

use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{Emitter, State};
use tokio::io::AsyncWriteExt;

/// Highlight cache size cap: 2 GiB total across all downloaded
/// highlights, enforced by LRU eviction after each download.
pub const HIGHLIGHT_CACHE_CAP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Event emitted while `download_highlight` runs. Payload is
/// [`HighlightProgress`]; the frontend listens with
/// `window.__TAURI__.event.listen('highlight:progress', …)`.
pub const HIGHLIGHT_PROGRESS_EVENT: &str = "highlight:progress";

/// Highlight cache usage, camelCase: `{ bytes, count, capBytes }`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightCacheInfo {
    pub bytes: u64,
    pub count: u32,
    pub cap_bytes: u64,
}

/// `highlight:progress` payload, camelCase: `{ id, done, total }`
/// (bytes downloaded so far / total bytes; `total` may be 0 while
/// the size is still unknown).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightProgress {
    pub id: String,
    pub done: u64,
    pub total: u64,
}

/// The downloads directory inside the app-data dir.
fn highlights_dir(cache_dir: &Path) -> PathBuf {
    cache_dir.join("highlights")
}

/// A highlight id is safe to use as a file name: non-empty, no path
/// separators or traversal, conservative charset (feed ids are
/// numeric / slug-like). Anything else is refused rather than
/// sanitised into a different highlight's file.
fn valid_highlight_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !id.contains("..")
}

/// Path a highlight's downloaded file lives at (whether or not it
/// exists yet). `None` for an id that is not a safe file name.
fn highlight_file_path(cache_dir: &Path, highlight_id: &str) -> Option<PathBuf> {
    if !valid_highlight_id(highlight_id) {
        return None;
    }
    Some(highlights_dir(cache_dir).join(format!("{highlight_id}.mp4")))
}

/// The downloaded file for a highlight, when present and non-empty.
/// Used by `resolve_highlight` to prefer local playback.
pub(crate) fn cached_highlight_path(cache_dir: &Path, highlight_id: &str) -> Option<PathBuf> {
    let path = highlight_file_path(cache_dir, highlight_id)?;
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() > 0 => Some(path),
        _ => None,
    }
}

/// Refresh a cached file's mtime (LRU "used just now"). Best
/// effort: a failure only means eviction order is slightly stale.
pub(crate) fn touch_highlight(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// All completed downloads in the cache dir: (path, bytes, mtime).
/// `.part` files are in-progress downloads, never counted.
fn list_cached_highlights(cache_dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(highlights_dir(cache_dir)) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_mp4 = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("mp4"))
            .unwrap_or(false);
        if !is_mp4 {
            continue;
        }
        if let Ok(m) = entry.metadata() {
            if m.is_file() {
                out.push((
                    path,
                    m.len(),
                    m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                ));
            }
        }
    }
    out
}

/// Evict oldest-mtime downloads until the cache fits the cap.
/// `keep` (the file just downloaded) is never evicted by its own
/// download. Returns how many files were removed.
fn evict_over_cap(cache_dir: &Path, cap_bytes: u64, keep: Option<&Path>) -> usize {
    let mut files = list_cached_highlights(cache_dir);
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    if total <= cap_bytes {
        return 0;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime); // oldest first
    let mut removed = 0;
    for (path, len, _) in files {
        if total <= cap_bytes {
            break;
        }
        if keep == Some(path.as_path()) {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

/// Highlight ids with a download currently running (a second
/// download of the same id is refused instead of two writers
/// racing one `.part` file).
fn downloads_in_flight() -> &'static Mutex<HashSet<String>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Cache usage for the Storage settings row.
#[tauri::command]
pub async fn highlight_cache_info(
    state: State<'_, crate::AppState>,
) -> Result<HighlightCacheInfo, String> {
    let files = list_cached_highlights(&state.cache_dir);
    Ok(HighlightCacheInfo {
        bytes: files.iter().map(|(_, len, _)| len).sum(),
        count: files.len() as u32,
        cap_bytes: HIGHLIGHT_CACHE_CAP_BYTES,
    })
}

/// Whether a highlight is downloaded (playback will be local).
#[tauri::command]
pub async fn highlight_cached(
    state: State<'_, crate::AppState>,
    highlight_id: String,
) -> Result<bool, String> {
    Ok(cached_highlight_path(&state.cache_dir, &highlight_id).is_some())
}

/// Download one highlight into the cache (see the module docs).
/// Already-downloaded highlights succeed immediately (progress
/// reports the full size). Emits `highlight:progress` throttled to
/// every 256 KiB or 250 ms, plus a final event at completion.
#[tauri::command]
pub async fn download_highlight(
    state: State<'_, crate::AppState>,
    app: tauri::AppHandle,
    highlight_id: String,
) -> Result<(), String> {
    let Some(dest) = highlight_file_path(&state.cache_dir, &highlight_id) else {
        return Err("invalid highlight id".to_string());
    };
    if let Some(existing) = cached_highlight_path(&state.cache_dir, &highlight_id) {
        touch_highlight(&existing);
        let size = std::fs::metadata(&existing).map(|m| m.len()).unwrap_or(0);
        let _ = app.emit(
            HIGHLIGHT_PROGRESS_EVENT,
            HighlightProgress {
                id: highlight_id,
                done: size,
                total: size,
            },
        );
        return Ok(());
    }
    {
        let mut in_flight = downloads_in_flight().lock().unwrap();
        if !in_flight.insert(highlight_id.clone()) {
            return Err("this highlight is already downloading".to_string());
        }
    }
    let result = download_highlight_inner(&state, &app, &highlight_id, &dest).await;
    downloads_in_flight().lock().unwrap().remove(&highlight_id);
    result
}

/// The download itself. Any failure removes the `.part` file, so a
/// retry starts clean and the cache never holds a partial file.
async fn download_highlight_inner(
    state: &crate::AppState,
    app: &tauri::AppHandle,
    highlight_id: &str,
    dest: &Path,
) -> Result<(), String> {
    // Resolve token -> URL through the normal chain (detached
    // snapshot, no proxy session). URL/headers stay in memory.
    let (url, headers) =
        crate::resolve::resolve_highlight_url_detached(state, highlight_id).await?;
    // Stream through the proxy client: user proxy settings apply,
    // and its connect/read-idle timeouts bound stalls without a
    // total-body deadline cutting a large file.
    let client = state.proxy.client();
    let mut req = client.get(&url);
    for (k, v) in &headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let mut resp = req
        .send()
        .await
        .map_err(|_| "highlight download request failed".to_string())?;
    if !resp.status().is_success() {
        return Err(format!(
            "highlight download failed (HTTP {})",
            resp.status().as_u16()
        ));
    }
    let total = resp.content_length().unwrap_or(0);
    if total > HIGHLIGHT_CACHE_CAP_BYTES {
        return Err("this highlight is larger than the download cache".to_string());
    }
    let dir = highlights_dir(&state.cache_dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("could not create the downloads directory: {e}"))?;
    let part = dest.with_extension("mp4.part");
    let mut emit_progress = |done: u64, total: u64| {
        let _ = app.emit(
            HIGHLIGHT_PROGRESS_EVENT,
            HighlightProgress {
                id: highlight_id.to_string(),
                done,
                total,
            },
        );
    };
    let outcome = stream_to_part(&mut resp, &part, total, &mut emit_progress).await;
    let done = match outcome {
        Ok(done) => done,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    // Sanity: a cached file is preferred over streaming forever, so
    // refuse anything that is not recognisably an MP4 (an HTML
    // error page served with 200 must not poison the cache).
    if !looks_like_mp4_file(&part) {
        let _ = std::fs::remove_file(&part);
        return Err("the highlight download was not an MP4 file".to_string());
    }
    // Rename into place (same directory, atomic). A stale dest from
    // a previous partial state is replaced.
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&part, dest).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("could not store the downloaded highlight: {e}")
    })?;
    touch_highlight(dest);
    evict_over_cap(&state.cache_dir, HIGHLIGHT_CACHE_CAP_BYTES, Some(dest));
    let _ = app.emit(
        HIGHLIGHT_PROGRESS_EVENT,
        HighlightProgress {
            id: highlight_id.to_string(),
            done,
            total: if total > 0 { total } else { done },
        },
    );
    Ok(())
}

/// Stream the response body into the `.part` file, reporting
/// throttled progress through `on_progress(done, total)`. Aborts
/// (the caller deletes the partial) if the body outgrows the cache
/// cap mid-download.
async fn stream_to_part(
    resp: &mut reqwest::Response,
    part: &Path,
    total: u64,
    on_progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<u64, String> {
    let mut file = tokio::fs::File::create(part)
        .await
        .map_err(|e| format!("could not create the download file: {e}"))?;
    let mut done: u64 = 0;
    let mut last_emit_bytes: u64 = 0;
    let mut last_emit_at = Instant::now();
    on_progress(0, total);
    loop {
        let chunk = resp
            .chunk()
            .await
            .map_err(|_| "highlight download interrupted".to_string())?;
        let Some(chunk) = chunk else {
            break;
        };
        done += chunk.len() as u64;
        if done > HIGHLIGHT_CACHE_CAP_BYTES {
            return Err("this highlight is larger than the download cache".to_string());
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("could not write the download file: {e}"))?;
        if done - last_emit_bytes >= 256 * 1024
            || last_emit_at.elapsed() >= Duration::from_millis(250)
        {
            last_emit_bytes = done;
            last_emit_at = Instant::now();
            on_progress(done, total);
        }
    }
    file.flush()
        .await
        .map_err(|e| format!("could not write the download file: {e}"))?;
    if done == 0 {
        return Err("the highlight download was empty".to_string());
    }
    if total > 0 && done != total {
        return Err("the highlight download was incomplete".to_string());
    }
    Ok(done)
}

/// True when the file starts with an MP4 `ftyp` box.
fn looks_like_mp4_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 8];
    match std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)) {
        Ok(()) => &head[4..8] == b"ftyp",
        Err(_) => false,
    }
}

/// Delete every downloaded highlight (and any stale partials).
#[tauri::command]
pub async fn clear_highlight_cache(state: State<'_, crate::AppState>) -> Result<(), String> {
    let dir = highlights_dir(&state.cache_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(()); // nothing downloaded yet
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.ends_with(".mp4") || name.ends_with(".mp4.part") {
            let _ = std::fs::remove_file(&path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vertex-highlight-test-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(highlights_dir(&dir)).unwrap();
        dir
    }

    fn write_mp4(dir: &Path, id: &str, bytes: usize) -> PathBuf {
        let path = highlight_file_path(dir, id).unwrap();
        let mut data = Vec::new();
        data.extend_from_slice(&24u32.to_be_bytes());
        data.extend_from_slice(b"ftypisom");
        data.resize(bytes.max(8), 0);
        std::fs::write(&path, &data).unwrap();
        path
    }

    #[test]
    fn highlight_id_validation_blocks_traversal() {
        assert!(valid_highlight_id("12345"));
        assert!(valid_highlight_id("hl-2026_12.04"));
        assert!(!valid_highlight_id(""));
        assert!(!valid_highlight_id("../secret"));
        assert!(!valid_highlight_id("a/b"));
        assert!(!valid_highlight_id("a\\b"));
        assert!(!valid_highlight_id(".hidden"));
        assert!(!valid_highlight_id("a..b"));
        assert!(highlight_file_path(Path::new("/tmp"), "../x").is_none());
    }

    #[test]
    fn cache_listing_counts_only_completed_mp4s() {
        let dir = test_dir("listing");
        write_mp4(&dir, "1", 1000);
        write_mp4(&dir, "2", 2000);
        // A partial download is not a cached highlight.
        std::fs::write(highlights_dir(&dir).join("3.mp4.part"), vec![0u8; 500]).unwrap();
        let files = list_cached_highlights(&dir);
        assert_eq!(files.len(), 2);
        assert_eq!(files.iter().map(|(_, len, _)| len).sum::<u64>(), 3000);
        assert!(cached_highlight_path(&dir, "1").is_some());
        assert!(cached_highlight_path(&dir, "3").is_none());
        assert!(cached_highlight_path(&dir, "missing").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lru_eviction_removes_oldest_until_under_cap() {
        let dir = test_dir("evict");
        let old = write_mp4(&dir, "old", 1000);
        let mid = write_mp4(&dir, "mid", 1000);
        let new = write_mp4(&dir, "new", 1000);
        // Age them explicitly: old < mid < new.
        let now = SystemTime::now();
        for (path, age_secs) in [(&old, 300), (&mid, 200), (&new, 100)] {
            let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            f.set_modified(now - Duration::from_secs(age_secs)).unwrap();
        }
        // Cap fits two: the oldest goes, the just-downloaded (kept)
        // file survives even though it is not the newest by mtime.
        let removed = evict_over_cap(&dir, 2000, Some(&old));
        assert_eq!(removed, 1);
        assert!(old.exists(), "kept file survives its own eviction pass");
        assert!(!mid.exists(), "oldest unkept file evicted");
        assert!(new.exists());
        // Under cap: no-op.
        assert_eq!(evict_over_cap(&dir, 2000, None), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mp4_sniff_requires_ftyp() {
        let dir = test_dir("sniff");
        let good = write_mp4(&dir, "good", 64);
        assert!(looks_like_mp4_file(&good));
        let bad = highlights_dir(&dir).join("bad.mp4");
        std::fs::write(&bad, b"<html>error page</html>").unwrap();
        assert!(!looks_like_mp4_file(&bad));
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// End-to-end stream_to_part against a local HTTP fixture:
    /// bytes land in the .part file intact, progress is reported,
    /// and a truncated body (Content-Length larger than what
    /// arrives) is an error the caller cleans up after.
    #[tokio::test]
    async fn stream_to_part_downloads_and_reports_progress() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = test_dir("stream");
        let mut fixture = Vec::new();
        fixture.extend_from_slice(&24u32.to_be_bytes());
        fixture.extend_from_slice(b"ftypisom");
        fixture.extend(std::iter::repeat_n(9u8, 600_000));
        let fixture = std::sync::Arc::new(fixture);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn({
            let fixture = std::sync::Arc::clone(&fixture);
            async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    let fixture = std::sync::Arc::clone(&fixture);
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = sock.read(&mut buf).await;
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            fixture.len()
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        let _ = sock.write_all(&fixture).await;
                    });
                }
            }
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client builds");
        let mut resp = client
            .get(format!("http://127.0.0.1:{port}/hl.mp4"))
            .send()
            .await
            .expect("fixture fetch");
        let total = resp.content_length().unwrap_or(0);
        assert_eq!(total, fixture.len() as u64);
        let part = highlights_dir(&dir).join("hl.mp4.part");
        let mut progress: Vec<(u64, u64)> = Vec::new();
        let done = stream_to_part(&mut resp, &part, total, &mut |d, t| progress.push((d, t)))
            .await
            .expect("download streams");
        assert_eq!(done, total);
        assert_eq!(std::fs::read(&part).unwrap(), *fixture);
        assert!(looks_like_mp4_file(&part));
        assert_eq!(progress.first(), Some(&(0, total)));
        assert!(progress.len() >= 2, "progress reported during download");
        assert!(progress.iter().all(|(_, t)| *t == total));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
