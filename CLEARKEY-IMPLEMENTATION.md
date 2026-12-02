# Krira TV Desktop — ClearKey EME playback (Phase 2)

Date: 2026-12-03 (~02:40–03:00 +06). Local only, no commit/push/release.
Implements the Phase 1 verdict (`WIDEVINE-LICENSE-FLOW.md`): live-event
DASH streams carry their content key in the resolved URL as ClearKey
params (`drmScheme=clearkey`, `drmLicense=kid:key` hex). No license
server, no attestation on this path. No stream URLs, keys, tokens, or
license values are recorded in this file, the code, the tests, or the
logs — only structure, counts, and error text.

## What was built

### Rust — `src-tauri/src/resolve.rs`
- `DrmKeyPair { kid, key }` (lowercase hex, 32 chars each) and
  `DrmInfo { scheme, keys }`. Keys live in memory only: they travel to
  the frontend with the resolve result (Tauri invoke) and to the
  loopback proxy session, and are never written to disk, a log, or an
  error message.
- `extract_drm(url) -> (clean_url, Option<DrmInfo>)`: parses the
  ExoPlayer-style `|k=v&...` block in all observed spellings —
  query form `?%7CdrmScheme=...&drmLicense=...` (the observed one),
  bare `|...` suffix, `|` embedded in a param value, any casing, with
  or without the leading `|` on the key. Only DRM params
  (`drmScheme`/`drmLicense`/`drmKey`/`drmKeyId`) are removed; every
  other param (e.g. `User-Agent`) is kept byte-for-byte, so the cleaned
  URL fetches exactly what the raw URL fetched, minus player
  directives. A malformed clearkey license returns the URL untouched
  with no DRM (same as today's no-DRM path). A `widevine` (or other)
  scheme records the scheme only, with no keys.
- Applied in all four resolve commands (`resolve_stream`,
  `resolve_channel` category + M3U paths, `resolve_highlight`) after
  the URL is obtained and before the kind sniff + proxy registration.
- `ResolveResult` gains `drm: Option<DrmInfo>` (`skip_serializing_if`
  absent), so clear streams keep their exact previous shape.

### Rust — `src-tauri/src/hls.rs`
- `Session` carries `drm: Option<DrmInfo>`; `register_session` takes it.
- `inject_clearkey_protection(mpd)`: inserts
  `<ContentProtection schemeIdUri="urn:uuid:e2719d58-a985-b3c9-781a-b030af78d30e"/>`
  into every `<AdaptationSet>` block that already has a
  `ContentProtection` element (encrypted video + audio sets). Clear
  sets are untouched; already-advertising sets are untouched
  (idempotent). Applied when the proxy serves an MPD for a clearkey
  session (looked up by master token, so variant manifests get it too).
- Why the injection is required (verified against the vendored
  dash.js): dash.js only offers a key system as a candidate when the
  manifest advertises its schemeIdUri
  (`getSupportedKeySystemMetadataFromContentProtection`), and these
  MPDs advertise Widevine + PlayReady only. Without the injected
  element, dash.js would try Widevine (no CDM, no license server) and
  never reach the local keys. The Widevine/PlayReady elements are kept;
  with protection data present, dash.js tries the ClearKey candidate
  first (and the non-standard PlayReady UUID never matches dash.js's
  PlayReady system anyway).

### Frontend — `src/player.js`, `src/index.html`
- `_loadStream` passes `resolved.drm` into `_attachDash(url, gen, drm)`.
- Non-clearkey scheme (`widevine`, ...): no dash.js init — the error
  overlay says plainly the stream needs that DRM and this build has no
  CDM for it. That path stays unimplemented this round, by design.
- Clearkey: keys are validated (32 hex chars), converted hex →
  base64url (verified against Python's urlsafe base64 on two vectors),
  and set via `player.setProtectionData({ 'org.w3.clearkey':
  { clearkeys, priority: 0 } })` before `initialize()`. `priority: 0`
  puts ClearKey first in dash.js's key-system order. dash.js then
  synthesises `keyids` init data from the clearkeys map and builds the
  JWK license locally — no network license request. Keys are built
  fresh per resolve and held only in the local `resolved` variable.
- EME pre-check: when `navigator.requestMediaKeySystemAccess` is not a
  function, the overlay says protected playback is unavailable in this
  browser instead of spinning. A `KEY_SYSTEM_SELECTED` error from
  dash.js surfaces the same way. `_showErrorWith(title, body)` powers
  the specific overlays (ids `errTitle`/`errBody` added to
  `index.html`); `_showError()` restores the default text.
- The clear HLS/MP4 path is untouched.

## Verification (all local)

- `cargo check`, `cargo clippy --all-targets` (0 warnings), `cargo fmt
  --check` clean, `cargo test`: 32 passed, 0 failed (was 30; +2 new:
  `drm_url_extraction`, `clearkey_protection_injection`).
  Note: 14 of the clippy warnings fixed en route were pre-existing in
  the ignored probe-test code (unused vars, redundant guards,
  `type_complexity`, `chunks_exact`, `skip_while().next()`); all fixes
  are mechanical and behaviour-preserving.
- Live probe `probe_drm_extract_live` (ignored, needs network): 3/3
  live DASH streams carried clearkey params; cleaned URLs still fetch
  MPDs through the proxy 3/3; served MPDs carry the injected ClearKey
  ContentProtection 3/3.
- VM playback (debug binary, Xvfb :97, screenshots `screenshots/ck-*`):
  - Live event (Barcelona vs Atletico Madrid, TSN SPORTS): resolve
    returned clearkey DRM and the player took the clearkey branch —
    then stopped at the EME pre-check (see below).
  - Clear channel beIN XTRA: NO REGRESSION. Real video, FB 4–0 EYP,
    clock 44:33 → 44:51 across two screenshots 15 s apart, mean abs
    pixel diff 20.23/255, LIVE badge.

## VM STOP: EME is compiled out of this WebKitGTK build

The VM cannot play any ClearKey (or Widevine) DASH stream. Evidence,
all from this VM, WebKitGTK 2.52.6 (`libwebkit2gtk-4.1-0`):

1. The app itself, on the live event: overlay "Protected playback is
   unavailable here — This browser has no Encrypted Media Extensions
   (EME) support, so the ClearKey-protected stream cannot be
   decrypted." (`screenshots/ck-player-6s.png`). That branch fires
   only when `typeof navigator.requestMediaKeySystemAccess !==
   'function'` — after clearkey keys were present.
2. Independent runtime probe (tiny C program against the same
   libwebkit2gtk, page origin `http://localhost:1420/` mirroring the
   app's dev server):
   `{"isSecureContext":true,"rmsa":"undefined","mediaKeys":"undefined",
   "MediaKeys":"undefined","MediaKeySystemAccess":"undefined",
   "mse":"function"}` — the origin IS a secure context, so this is
   not a secure-context artifact; MSE itself exists (clear playback
   proves it), but every EME entry point is absent.
3. Binary check: `requestMediaKeySystemAccess`, `org.w3.clearkey`,
   and `com.widevine.alpha` occur 0 times in
   `libwebkit2gtk-4.1.so.0.21.10` (only vestigial permission-request /
   storage symbols remain).

No Widevine stream was observed on this run (0 in the live probe), so
the widevine overlay path is implemented but untested against a live
widevine stream.

## What decides this now

The user's Windows PC test (WebView2 = Chromium, which ships EME +
ClearKey): if the ClearKey flow works there, the implementation is
proven end to end. Nothing further can be verified on this VM for DRM
playback — do not re-run the VM player expecting a different result
without a WebKitGTK build that has EME enabled.
