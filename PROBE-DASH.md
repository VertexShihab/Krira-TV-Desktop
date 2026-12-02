# Krira TV Desktop — DASH decode probe + streaming coverage sweep

Date: 2026-12-02 ~23:55 to 2026-12-03 ~00:11 (+06).
Harness: ignored tokio tests appended to `mod tests` in
`src-tauri/src/resolve.rs` (`probe_dash_decode`,
`probe_dash_keyframes`, `probe_dash_segment_detail`,
`probe_coverage_sweep`). They resolve tokens with the app's own
`resolve_token_to_url`, sniff the kind, register a session on the
app's loopback proxy (`hls::ProxyState`), fetch manifest + segments
through the proxy, decode with ffprobe/ffmpeg, and delete every
downloaded segment afterwards. Segments were saved only under
`krira-desktop/scratch-probe/`; that directory now holds only
`config_cache.json` (the runtime-config cache the app itself writes)
— no segments, no stream URLs anywhere. No stream URL is collected,
stored, or reproduced in this file, the tests, or the logs; only
names, kinds, counts, and results.

Run: `cargo test -- --ignored probe_dash_decode probe_dash_keyframes
probe_dash_segment_detail probe_coverage_sweep --nocapture`
(run sequentially; resolves take seconds each once the tv_link pass is
cached in-process). `cargo test --no-run` is clean: 0 warnings.

Feed context at probe time: the mirror live feed carried **only 3
live events with tokens** (Snooker, one Polish Cup football match, one
ILT20 cricket match), so the "at least 5 live events" target was not
reachable — the shortfall is the feed's content at ~midnight, not a
probe skip. The mirror channels feed carried 142 channels with tokens.

## Task 1 — DASH: does it actually work?

Short answer: **the servers deliver genuine H.264 DASH, but the
segments do NOT decode cleanly from a cold start.** This is not the
clean "servers fine, VM browser is the problem" outcome, and it is
not a clean "server-side problem" either. Detail below.

### What the streams are (structural facts, no URLs)

- MPD fetches HTTP 200 through the proxy; segments HTTP 200.
- Video: H.264 High profile (`avc1.64001F`), 1024x576, 25 fps.
- SegmentTemplate timescale 25000, segment duration 50000 → **2 s
  segments**; `$Number$` templates, startNumber ~7,258,643 (live
  numbering in the millions — the first probe round fetched n=1..3
  and got 404s; that was a probe bug, fixed by deriving segment
  numbers from the SegmentTimeline live edge).
- 6 video Representations; init segment 1728 bytes, no template
  variables (one fixed init per representation).
- Keyframes are sparse: **2–4 per 24-segment (48 s) window**, i.e.
  roughly one every 12–24 s.
- Per-segment decode (init + one segment alone): **0 frames** for all
  4 segments tested — a single segment never starts with a closed
  keyframe; its frames depend on references from earlier segments.

### Decode results (same 3 DASH streams, repeated runs)

| Stream | Run A (3 seg) | Run B (3 seg) | Run C (8 seg) | Run D (24 seg) |
|---|---|---|---|---|
| Snooker / TNT SPORTS | 8 frames | 0 (decode error) | 6 frames | 26–32 frames |
| Snooker / TNT SPORTS 3 | 3 frames | 0 (decode error) | 0 (decode error) | 0–40 frames |
| ILT20 / WILLOW HD | 5 frames | 6 frames | 10 frames | 28 frames |

Expected frames: 8 segments × 2 s × 25 fps = **400**; 24 segments =
**1200**. Observed: **6–40**. Same stream flips between 0 and 40
frames run to run. ffmpeg errors seen: "error while decoding MB",
"number of reference frames (0+4) exceeds max (3; probably corrupt
input)", "Decoding error: Invalid data found when processing input".
A lenient ffmpeg decode (`-err_detect ignore_err`) recovered **no**
additional frames.

Interpretation (inference, from the evidence above): these streams
use open-GOP / very-long-GOP packaging — segments do not start with
closed keyframes and reference chains span many segments, so a cold
start decodes only a handful of frames and sometimes none. A tolerant
player (ExoPlayer / dash.js) that buffers to the next keyframe may
still play after a delay, but ffmpeg's strict decode mostly fails.
The VM browser's `MEDIA_ERR_SRC_NOT_SUPPORTED` is a separate,
earlier failure (the MSE pipeline rejects the stream before decode
is even reached), so the browser problem and this packaging problem
are two distinct issues — fixing one will not necessarily fix the
other.

Contrast (proves the probe method works when content is clean):
DAZN 1 (channel, DASH) decoded **1600 frames from 8 segments —
200 per segment, every segment** — and BeIN XTRA (channel, HLS)
decoded **540 frames from 3 segments**. The method is not the
problem; these particular DASH packagers are.

## Task 2 — coverage sweep (final run, current probe code)

**9 of 18 streams stream OK** (decode evidence = frames > 0;
see the caveat below about "OK" DASH streams yielding far fewer
frames than expected).

By kind: **HLS 1 of 5 OK, DASH 8 of 11 OK**, unknown-kind 0 of 2.

### Live events — 5 of 10 OK

| Event | Server | Kind | Result | Detail |
|---|---|---|---|---|
| Snooker UK Championship | TNT SPORTS | dash | OK | 24 frames / 8 segs |
| Snooker UK Championship | TNT SPORTS 3 | dash | OK | 12 frames / 8 segs |
| Snooker UK Championship | SD SERVER 1 | hls | FAIL | playlist HTTP 403 (plain and Range) |
| Snooker UK Championship | SD SERVER 2 | hls | FAIL | playlist HTTP 403 (plain and Range) |
| GKS Tychy vs Chrobry Glogow [Polish Cup] | SERVER 1 | hls | FAIL | playlist HTTP 403 (plain and Range) |
| GKS Tychy vs Chrobry Glogow [Polish Cup] | SD LIVE | hls | FAIL | playlist HTTP 403 (plain and Range) |
| Dubai Capitals vs MI Emirates [ILT20] | WILLOW HD | dash | OK | 8 frames / 8 segs |
| Dubai Capitals vs MI Emirates [ILT20] | TNT SPORTS | dash | FAIL | 0 frames, H.264 decode errors |
| Dubai Capitals vs MI Emirates [ILT20] | FANCODE | dash | OK | 8 frames / 8 segs |
| Dubai Capitals vs MI Emirates [ILT20] | WILLOW SERVER | dash | OK | 8 frames / 8 segs |

Note: one of the WILLOW HD segments fetched was only 35 KB (the
live-edge segment, still being written when fetched).

### Channels — 4 of 8 OK

| Channel | Server | Kind | Result | Detail |
|---|---|---|---|---|
| DAZN FAST | DAZN FAST | unknown | FAIL | resolve OK; direct ranged GET HTTP 403, empty body — host refuses |
| DAZN FAST | DAZN 1 | dash | OK | **1600 frames / 8 segs (200 per segment), clean decode** |
| DAZN FAST | DAZN 2 | dash | OK | 6 frames / 8 segs (same sparse-decode family as the event DASH) |
| STAR SPORTS | SERVER 1 | unknown | FAIL | resolve OK; direct ranged GET fails (network error, host unreachable from VM) |
| WILLOW SPORTS | WILLOW SPORTS | dash | OK | 6 frames / 8 segs |
| FANCODE | SERVER 1 | dash | FAIL | MPD 200, but init + all 8 segments HTTP 403 |
| FANCODE | SERVER 2 | dash | FAIL | MPD 200, but all 8 segments HTTP 403 (an earlier run of this same server decoded 3 frames — the 403 is intermittent) |
| BeIN XTRA | (unnamed) | hls | OK | **540 frames / 3 segs, 1920x1080** |

### Reading the "OK" count honestly

The 8 "OK" DASH results split into two groups:

- **Clean:** DAZN 1 only — 200 frames per segment, every segment.
  This is what a working stream looks like.
- **Marginal:** the other 7 — 6–24 frames out of ~400 expected per
  8-segment window. They contain real, decodable video (frames were
  produced), but cold-start decode recovers only a few percent of
  frames and the same stream sometimes yields 0. Do not present
  these as "working" to the user without that qualifier.

The 4 event HLS 403s are a different failure: the playlist itself
is refused (403 both plain and Range, through the proxy). The cause
was not established by this probe — geo-block, missing header, or
expired token are all possible; the proxy forwards the resolve
step's headers, and a direct ranged GET was not separately
distinguished from the proxy path for these four.

## Failures, by exact failing step

- HLS event streams (4): resolve OK → kind HLS (by hint; the
  ranged sniff fetch did not return playlist bytes) → playlist
  fetch via proxy HTTP 403, plain and with Range.
- DAZN FAST / DAZN FAST: resolve OK → sniff inconclusive → direct
  ranged GET HTTP 403, empty body.
- STAR SPORTS / SERVER 1: resolve OK → sniff inconclusive →
  direct ranged GET network error (host unreachable from VM).
- FANCODE channel SERVER 1/2: resolve OK → MPD 200 → init and
  every segment HTTP 403 (intermittent: SERVER 2 decoded 3 frames
  in an earlier run).
- DASH event/channel streams in the sparse-decode family: resolve
  OK → MPD 200 → segments 200 → decode yields 0–40 frames per
  24-segment window vs ~1200 expected, with H.264 decode errors;
  per-segment init+segment yields 0 frames.

## Not proven / caveats

- Only 3 live events existed at probe time; the sweep covers all
  of them (10 streams) but not 5 events. Re-run at a busier hour
  for a wider event sample.
- The open-GOP / long-GOP mechanism is an inference from the
  decode pattern (0 frames per lone segment, sparse keyframes,
  reference-frame errors), not a bitstream-level proof.
- HLS 403 cause (geo vs headers vs token) not established.
- Highlights MP4 and the DAZN FAST spinner were not re-probed here
  (out of this task's scope: events + channels only). DAZN FAST's
  own server 403s, which is consistent with the spinner, but the
  app's playback path for it was not exercised.
- All results are VM-side (ffmpeg decode + loopback proxy). The
  user's Windows PC verdict is still outstanding for every stream,
  especially the marginal DASH ones.

## Files changed (local only, no commit/push/release)

- `src-tauri/src/resolve.rs`: appended probe tests + helpers to the
  existing `mod tests` (no other tests touched, no non-test code
  changed).
- `krira-desktop/PROBE-DASH.md`: this file.
- `krira-desktop/scratch-probe/`: only `config_cache.json` remains;
  all probe segments were deleted by the tests.
