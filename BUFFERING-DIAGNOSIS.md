# Krira TV Desktop — buffering diagnosis (2026-12-03 ~04:00 +06)

Diagnosis only. No app code was changed for this; the temporary probe
test was removed afterwards (`git status` clean except the concurrent
dash.js fix agent's `src/player.js` change) and `cargo check` passes.

## What was measured

Temporary `#[ignore]` probe test (`probe_buffer_timing`, removed after
the run) on the VM, live at ~04:00 +06:

- DASH event: **Snooker UK Championship / TNT SPORTS** (only 3 live
  events with tokens at that hour; the Barcelona match had ended).
  Ladder: 6 video reps, bandwidths
  [350k, 700k, 1.4M, 2.1M, 4.2M, 8.2M], 2.00 s segments.
- HLS channel: **BeIN XTRA** (single-variant media playlist,
  6 s segments, ~3.0–3.4 MB ≈ 4 Mbps).
- Method: chunk-timed GETs (time-to-first-byte + total) through the
  Rust loopback proxy vs the same fetch direct (same client, same
  headers), sequential and 3× parallel. No stream URLs, keys or tokens
  are recorded anywhere in this file.

## Numbers

| Measurement | Result |
|---|---|
| VM egress baseline (jsDelivr 670 KB) | 638–669 ms ≈ **978–1025 kB/s (~8 Mbps)**. Was ~195 kB/s in earlier rounds — the VM pipe varies 5× with contention. |
| Resolve (warm state) | **1009 ms** |
| MPD via proxy (cold client) | **2221 ms**, ttfb = total (2.2 s) |
| MPD direct (warm client) | **116 ms**, ttfb 48 ms |
| DASH lowest rep (350k) via proxy, 6 segs | 524–756 ms / 2 s seg, **sustain 0.26–0.38×**, 3.5–5.5 Mbps |
| DASH lowest rep direct, 2 segs | 281–524 ms, sustain 0.14–0.26×, 4.9–9.1 Mbps |
| DASH highest rep (8.2M) via proxy, 4 segs | 1094–4652 ms / 2 s seg, **sustain 0.55–2.33×** (one seg took **4.65 s**) |
| DASH highest rep direct, 2 segs | 1303–1364 ms, sustain 0.65–0.68× |
| DASH 3× parallel via proxy (lowest rep) | 984 KB in 961 ms = **8.2 Mbps aggregate** vs ~4.3 Mbps sequential |
| HLS beIN via proxy, 6 segs | 1195–2514 ms / 6 s seg, **sustain 0.20–0.42×**, 10–20 Mbps |
| HLS direct comparison | **not captured** (master is a single-variant playlist; the probe's direct path only followed variants) |

Two proxy behaviours proven by the numbers:

1. **Store-and-forward.** For every sub-1 MiB body the proxy's
   time-to-first-byte **equals** the total time (e.g. 597/597 ms,
   629/629 ms). The proxy downloads the whole segment before the
   player sees a single byte. Direct fetches stream progressively
   (ttfb 46–351 ms, total 281–524 ms). For >1 MiB bodies the proxy
   streams only after the first 1 MiB is buffered (HLS seg0:
   ttfb 1347 ms, total 2514 ms). Net proxy tax vs direct:
   roughly **+100–350 ms per segment**, plus a full segment-time
   delay to first byte.
2. **Per-connection throttling / jitter (host-side).** The same
   segment fetched twice varies 2–4× in speed (top rep: 2.9–19.8
   Mbps effective). Three parallel fetches deliver ~2× the
   aggregate of one sequential fetch, so a single connection is
   throttled well below the available pipe. This is upstream
   behaviour, not the VM: it will hit the user's PC too.

## Current configuration inventory

Player (`src/player.js`):

- HLS: `new Hls({ maxBufferLength: 30, liveSyncDurationCount: 3 })`
  (both are hls.js defaults). No fragment/manifest timeouts set.
  `hls.js` starts from `abrEwmaDefaultEstimate` 500 kbps.
- DASH: `player.initialize(v, url, false)` with **no
  `updateSettings` at all** — every buffer/ABR value is the dash.js
  5.x default. Verified from the vendored bundle:
  `bufferTimeAtTopQuality: 30`, `bufferTimeDefault: 18`,
  `bufferToKeep: 20`, `fastSwitchEnabled: null` (= on when not
  low-latency), `fragmentRequestTimeout: 20000`,
  `manifestRequestTimeout: 10000`, `liveDelay: NaN` with
  `useSuggestedPresentationDelay: true`, `liveCatchup` present.
  There is **no `stableBufferTime` in dash.js 5.x** — do not use
  that name, it is a dead setting here.
- ABR start: dash.js `getInitialBitrateFor` falls back to
  **1000 kbps video** when `initialBitrate` is −1 (default) and no
  throughput history exists — so the first segments come at the
  ~700k–1.4M rep, not the top. Start level is **not** the problem.
- Stall timer: 20 s, fires **only while `readyState < 2`**, and is
  cleared on `playing` and never re-armed. Once one frame has
  rendered, a starved stream spins **forever** with no error, no
  retry and no failover. (Same symptom class as the Electron
  beIN freeze at `currentTime` 39.07 s with the buffer frozen.)
- Failover exists only on **resolve** failure, never on a
  mid-play stall.

Proxy (`src-tauri/src/hls.rs`):

- `REWRITE_CAP = 1 MiB`: everything is buffered up to 1 MiB before
  any byte is sent (see §1 above).
- Every response is `Connection: close` — new loopback TCP
  connection per segment (cheap on loopback, but no reuse).
- `reqwest` built with `default-features = false` and **no `http2`**
  — HTTP/1.1 only, no multiplexing.
- Upstream timeout **60 s** per request: a hung segment can block
  a segment slot for a minute while dash.js gives up after 20 s.
- `k.php` dynamic-keys step costs **0 ms** (returns immediately
  while the wall key is unrecovered) — it is not a slow-start cause.
- Feed client timeout 30 s. Cold open chain measured today:
  resolve ~1 s + cold MPD ~2.2 s + init ~0.14 s + first segments
  ~1 s ≈ **5 s**; the 20–45 s slow start from earlier rounds is the
  195 kB/s VM era (~5× slower), not a separate bug.

## Ranked causes (for the user's PC, where the pipe is fast)

1. **Upstream per-connection throughput jitter (host-side).**
   Top-rep (8.2 Mbps) segments occasionally arrive at 2.9 Mbps
   effective — a 2 s segment taking 4.65 s is a guaranteed
   rebuffer. Any time ABR sits at/near the top (or the user locked
   1080p, which disables ABR entirely), this is periodic
   buffering no buffer setting can fully cure.
2. **No mid-stream stall detection or failover (player bug).**
   The 20 s timer never fires after the first frame. This is the
   shape of "onek buffering": the spinner that never resolves,
   instead of an error / retry / server switch.
3. **Proxy store-and-forward + cold-connection cost.** +100–350 ms
   per segment, first byte delayed by a full segment download, cold
   MPD 2.2 s vs 116 ms direct. Secondary on a fast PC, but it
   stretches every startup and every rebuffer recovery.
4. **ABR/buffer defaults + no parallel fetch.** DASH sets nothing
   (live edge offset = whatever the MPD's
   `suggestedPresentationDelay` says); locked quality disables ABR;
   segments are fetched strictly sequentially although parallel
   fetch measures ~2× aggregate.
5. **Slow start.** ~5 s chain today; the 20 s stall timer can
   false-positive if the chain runs slow, showing an error for a
   stream that would have recovered.

## Concrete optimization plan for the v0.2.0 build round

### Player (`src/player.js`) — do first

1. **Stall watchdog (P0, the single most important fix).** Tick
   every 2 s while playing: if `readyState >= 2` and neither
   `currentTime` nor `buffered.end` advanced for >10 s → first
   trip: re-sync to the live edge (DASH: seek to the live edge;
   HLS: `hls.startLoad()` + seek to the live-sync position) with a
   "Buffering…" toast; second trip in the same open: auto-failover
   to the next available server via the existing
   `_nextAvailableStream`; all servers tried: error overlay.
   Also re-arm the 20 s timer on every `playing` event.
2. **DASH settings** (call `updateSettings` before `initialize`;
   all names verified in the vendored 5.x bundle):
   `streaming: { delay: { liveDelay: 12 }, buffer:
   { bufferTimeAtTopQuality: 30, bufferTimeDefault: 18 },
   liveCatchup: { enabled: true }, abr: { initialBitrate:
   { video: 1000, audio: 128 } } }`.
   12 s live delay ≈ 6 segments of cushion; live catch-up pulls
   the player back to the edge after a stall instead of drifting
   further behind. Keep `fragmentRequestTimeout` at its 20 s
   default; do **not** set `stableBufferTime` (does not exist
   in 5.x).
3. **HLS:** keep `maxBufferLength: 30, liveSyncDurationCount: 3`.
   Set the fragment timeout explicitly — but verify the key names
   against the vendored hls.js bundle first (they did not match a
   plain grep; do not guess). Aim for a hung fragment failing
   fast (~15 s) so hls.js retries / drops a level instead of
   hanging the loader.
4. **Fastest-play-first.** Race the first 3 available servers'
   resolve + manifest with a 5 s cap; play the first that yields a
   manifest; keep the rest as failover candidates. Resolves are
   ~1 s each, so racing is cheap.
5. **Quality:** default Auto. When a watchdog trip happens while
   a level is locked, auto-drop one level with a toast ("Dropped
   to 720p — connection is slow"). Never lock the top quality
   when the first 3 segments' measured throughput is <1.5× the
   top bitrate.
6. **Slow start:** pre-resolve the first server's manifest in the
   background when a match row is opened, so play-click only
   needs init + first segment (~1–2 s). Show staged loading text
   (Resolving → Manifest → First frame) instead of a bare
   spinner; raise the pre-play stall threshold to 30 s.

### Proxy (`src-tauri/src/hls.rs`)

7. **Stream-through for media (P0 on the Rust side).** Decide by
   Content-Type / first chunk: if the body is not a playlist or
   manifest, stream chunks as they arrive instead of buffering
   to 1 MiB first. Only buffer when rewriting is needed
   (Content-Type `application/vnd.apple.mpegurl` /
   `application/dash+xml`, or a body starting with `#EXTM3U` /
   `<?xml` + `<MPD`). Expected: first byte in ~100–300 ms
   instead of a full segment time.
8. **Segment timeout 60 s → 20 s** (match dash.js
   `fragmentRequestTimeout`) so a hung upstream fetch fails fast;
   keep manifests at 30 s.
9. **Enable HTTP/2** (add the `http2` reqwest feature) and measure
   whether the hosts negotiate h2; if yes it helps connection
   reuse and parallel fetch. Low risk; verify with a probe.
10. **(Stretch) Parallel segment prefetch** via a custom dash.js /
    hls.js loader: fetch the next 1–2 segments concurrently.
    Only if 1–9 are insufficient — it is the one lever against
    per-connection throttling, but the most invasive.
11. **Keep-alive to the player** (replace `Connection: close`
    with keep-alive + Content-Length). Minor; measure before/after.

## What cannot be fixed client-side

- Host per-connection throttling and jitter (the 2.9–19.8 Mbps
  spread). Mitigations only: lower quality, another server,
  parallel fetch.
- Host rate limits, the user's last-mile, and packager-late
  segments at the live edge.
- The 8.2 Mbps top rendition needs a sustained >8.2 Mbps
  connection; on a throttled single connection it will always
  be marginal.

## What the Windows PC test should measure

His connection is much faster than the VM's, so every VM
sustainability number above is a floor, not the verdict — but
the upstream jitter finding is host-side and transfers to PC.
On v0.2.0, for one live match at Auto over 5 minutes, record:
time-to-first-frame (stopwatch from click to motion), rebuffer
count + durations, the quality ABR settles at, then repeat
locked at 720p and compare; switch server mid-stall and note
whether it recovers; and note whether stalls show as
spinner-never-ends (watchdog gap) or as the error overlay.
