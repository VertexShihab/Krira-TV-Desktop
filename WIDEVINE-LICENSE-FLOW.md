# Krira TV Desktop — Widevine license flow (Worker A)

Date: 2026-12-03 (~02:10–03:00 +06). Local only, no commit/push/release.
Method: live pssh parse via the app's own Rust resolve/probe code
(`probe_dash_pssh_parse`, `probe_dash_resolve_drm_fields` in
`src-tauri/src/resolve.rs`) + androguard static analysis of the Krira
APK dex (v6.4.3). No stream URLs, keys, tokens, or blobs are recorded
in this file, the tests, or the logs — only DRM metadata (system IDs,
key IDs, license-server host+path) and code structure.

## 0. Headline: there is NO Widevine license flow for these streams

The live-event DASH streams are CENC-encrypted, and their pssh boxes
advertise Widevine + PlayReady — but **Krira does not acquire a license
from either system**. The content key travels inside the resolved stream
URL itself, and Krira's player uses **ClearKey with locally supplied
keys**. The Widevine/PlayReady pssh data is used only for its key ID.
A desktop player can replicate this exactly: no license server, no
EME license request, no attestation for the key itself.

## 1. pssh boxes from a live event init segment (Q1)

Target: Snooker UK Championship / TNT SPORTS, video Representation 1,
init segment 1,728 bytes, resolved live via the app's own
`resolve_token_to_url` + loopback proxy (probe `probe_dash_pssh_parse`).

MPD: 21 `ContentProtection` elements (7 AdaptationSets x 3 each):
`urn:mpeg:dash:mp4protection:2011` value `cenc`, Widevine
`urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed`, PlayReady
`urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95` value `MSPR 2.0`.

Init segment contains exactly **2 pssh boxes**:

### pssh #0 — PlayReady, 816 bytes, version 0
- system_id: `9a04f079-9840-4286-ab92-e65be0885f95`
  (**NOT the standard PlayReady UUID** `...e65e5a9b98a9` — the last
  6 bytes differ; the same variant UUID appears in the MPD, so it is
  in the content, not a parse error. A player keyed on the standard
  PlayReady UUID would not recognise this pssh.)
- PlayReady object: total_len 784, 1 record, type 1 (Rights Management
  header, UTF-16LE XML, 774 bytes):
  - `PROTECTINFO`: `KEYLEN 16`, `ALGID AESCTR`
  - `KID` (base64): decodes to bytes `83aaa569065ae61c4a630d1046727e40`
    = the GUID-LE encoding of the Widevine KID below (same content key)
  - `CHECKSUM`: present (not reproduced — it is key-derived metadata)
  - **`LA_URL`: host `prls.atv-ps.amazon.com`, path `/cdp`**
    (Amazon's PlayReady license service)
  - `CUSTOMATTRIBUTES`: `IIS_DRM_VERSION 7.1.1439.0`
- No other fields. No auth token, no custom data.

### pssh #1 — Widevine, 99 bytes, version 0
- system_id: `edef8ba9-79d6-4ace-a3c8-27dcd51d21ed` (standard)
- data: 67-byte protobuf; field 2 = key_id (16 bytes):
  - **KID (hex): `69a5aa835a061ce64a630d1046727e40`**
- No license URL in the Widevine pssh (v0 carries no URL by design).

So the PlayReady LA_URL exists and names Amazon's license service —
but nothing in Krira ever uses it (see §2–§3).

## 2. DRM/license code in the Krira APK dex (Q2)

- Media3 DRM classes are present (library code): `DefaultDrmSession`,
  `DefaultDrmSessionManager`, `HttpMediaDrmCallback`,
  `DrmSessionManagerProvider`, `LocalMediaDrmCallback`,
  `ClearKeyUtil`, `WidevineUtil`, `C.PLAYREADY_UUID` / `C.WIDEVINE_UUID`
  / `C.CLEARKEY_UUID`.
- **Krira's own code references DRM in exactly one place:**
  `com.krira.tv.player.MultiScreenActivity.s(...)` (the internal
  media-source builder). It is the ONLY app-code method that touches
  `MediaItem$DrmConfiguration$Builder` / `setDrmConfiguration`.
- No license-URL constant for Widevine/PlayReady anywhere in Krira
  code (no `amazon` / `atv-ps` / `prls` strings in any dex — the
  Amazon LA_URL comes only from the stream's pssh, not from the app).
- `drm` fields exist on three models, all read from data, never
  hardcoded: `NetworkLink.getDrm()`, `expremental/model/Link.getDrm()`,
  `MultiScreenActivity$Source$Srv.getDrm()`.

### How `MultiScreenActivity.s` handles DRM (verified by disassembly)

Input: stream URL + a `Map<String,String>` of its query params
(parsed by `MultiScreenActivity.I`, URL-decoded, `&`-split). Keys
read (both casings): `drmScheme`/`drmscheme`, `drmLicense`/
`drmlicense`, `drmKey`/`drmkey`, `forcetype`/`force_type`. (The
reserved-key set in `LO3/e` also lists `drmKeyId`.)
- If scheme is blank, or the license/key value is blank/missing → plain
  source via `LO3/e.a` (HLS/DASH/progressive by URL/type, **no DRM**).
- `drmScheme == "clearkey"` → `LO3/b.a(uri, key, httpFactory)`:
  builds a ClearKey `DashMediaSource` with a `LocalMediaDrmCallback`
  whose JSON is `{"keys":[{"kty":"oct","k":"<key>","kid":"<kid>"}],
  "type":"temporary"}`. The key string is comma-separated `kid:key`
  pairs (hex → base64url via `LO3/b.b`), `CLEARKEY_UUID`, custom
  manifest parser, `DrmSessionManagerProvider` via `LO3/a`.
- `drmScheme == "widevine"` → `MediaItem` with
  `DrmConfiguration.Builder(C.WIDEVINE_UUID).setLicenseUri(<value>)
  .setMultiSession(true)`, played through `DefaultMediaSourceFactory`
  (whose HTTP factory carries the resolve headers). **No license
  request headers, no custom auth, no key-request properties** — a
  plain Widevine license POST to whatever URI the URL params carry.
- No PlayReady branch exists anywhere in Krira code. The PlayReady
  LA_URL in the pssh is never consumed by Krira.

## 3. Which playback path uses DRM, and what the MNet intent carries (Q3)

### Default path: MNet Player (external), NOT Krira
- `LP4/d;b` (match → streams): filters `StreamLink`s by non-blank URL,
  converts each to a `LinkEntity` with constructor
  `(id, matchId, title, position, url, drm=null, streamType, isLive=1)`.
  **The `drm` column is always null on the match path** (same for the
  `M3uChannel` path, `LK4/M0`). The Room table for MNet's `link` does
  have a `drm TEXT` column, but Krira never fills it for matches.
- Explicit intent when `player_mode == "external"`:
  `setClassName("com.mnetplayer.app", "com.mnetplayer.app.VideoActivity")`,
  `putParcelableArrayListExtra("linkList", linkEntities)`, `FLAG_ACTIVITY_NEW_TASK`.
- Extras from `LP4/d;h` (match): `app_key="001"`, `match_id`,
  `team_a_ext_id`, `team_b_ext_id`, `team_a_name`, `team_b_name`,
  `team_a_logo`, `team_b_logo`, `tournament_name`, `start_time_ms`,
  `end_time_ms`, `sport`, `match_status`, `content_type`,
  `external_fixture_id`.
- Extras from `LP4/d;f` (config, only if non-blank): `api_base_url`,
  `api_backup_url`, `tv_link_url`, `secure_hosts` (comma-joined),
  `enc_dynamic_parts` (comma-joined), `data_repo`.
- **No license URL, no DRM scheme, no key, no token in the intent.**
  MNet receives the stream URLs (which embed the DRM params, §4) plus
  the API hosts/repo/keys, so MNet does its own resolving — and, since
  the URLs carry `|drmScheme=clearkey&drmLicense=<kid:key>`, MNet's
  player can do the same ClearKey flow from the URL alone.

### Fallback path: Krira's own `VideoActivity` (ExoPlayer)
- Real player (`PlayerView`, PiP, lifecycle), but **no DRM session
  manager setup of its own**: an androguard scan of all `com.krira.*`
  / `com.mnetplayer.*` methods finds zero references to
  `DefaultDrmSessionManager` / `HttpMediaDrmCallback` /
  `DrmSessionManagerProvider` / `setDrmSessionManager` outside
  `MultiScreenActivity.s`.
- `VideoActivity.onCreate` reads `linkList` (+ `multiscreen_matches`,
  `match_id`, team names, etc.), and `VideoActivity.r` rebuilds the
  list as `MultiScreenActivity$Source$Srv` objects (title, url, type,
  drm-from-LinkEntity = null) and a `Source`, i.e. playback funnels
  into the same `MultiScreenActivity` machinery — whose DRM handling
  is `s()` above, driven by the URL's own query params.

## 4. The license flow as actually observed on live streams

Probe `probe_dash_resolve_drm_fields` (2 live DASH streams, Snooker /
TNT SPORTS and TNT SPORTS 3; both confirmed in 2 separate runs):

- The tv_link `op=open` response is **only** `{"ok": true, "url": ...}` —
  no drm fields in the response body. All DRM info rides inside the
  returned URL.
- Resolved URL query params (names only): `|drmScheme`, `drmLicense`,
  `User-Agent` (the `|` joins the base URL/token to the appended
  params; `|` is `%7C`-encoded in the raw query).
- `drmScheme` value: **`clearkey`** on both streams.
- `drmLicense` value: 65 chars, shape `hex(32):hex(32)` — a
  `kid:key` pair in hex, NOT a URL (no scheme, no host).
  - TNT SPORTS: kid **matches the pssh Widevine KID**
    (`69a5aa83...`, boolean check only) — the URL carries the content
    key for exactly the KID in the init segment.
  - TNT SPORTS 3: same shape, different key (kid does not match the
    TNT SPORTS KID; the two streams' license values differ) — each
    stream carries its own key.
- Stream host for these two: `otte.cache.aiv-cdn.net` (Amazon CDN
  host — structure only).

So the complete acquisition chain for these streams is:
1. Resolve token via tv_link `pass`/`open` (no attestation — see §5).
2. The returned URL embeds `drmScheme=clearkey` +
   `drmLicense=<kid:key hex>`.
3. Player parses the pssh for the KID, looks the key up in the
   locally built ClearKey JSON (`{"keys":[{kty:oct,k,kid}],type:temporary}`),
   decrypts CENC samples. **No license server is ever contacted.**

The Widevine branch of `s()` and the PlayReady LA_URL are both
present-but-unused for these streams. If some other stream returns
`drmScheme=widevine`, the app would POST a standard Widevine license
request to the URI in its URL params with the resolve headers and no
extra auth — but that path was NOT observed on any live stream probed.

## 5. Attestation (Q4)

- Play Integrity IS in the APK: `IntegrityManager` /
  `StandardIntegrityManager` / `PrepareIntegrityTokenRequest`, plus
  `attest_challenge` (Remote Config / AppConfig field),
  `integrity_token`, `attest_chain_b64`, `attest_key_gen`,
  `attest_registered`, and endpoint path `/api/attest_register.php`.
  `LE4/k` fetches encrypted key URLs sending `integrity_token` +
  `package_name` — attestation gates the **dynamic-key fetch**
  (`/api/v2/k.php` key path), not DRM.
- **The DRM key path needs no attestation.** Both probes ran on this
  VM with fresh random install/device UUIDs and no integrity token:
  tv_link `pass`/`open` succeeded and the ClearKey `kid:key` arrived
  in the URL. A license request is never made, so there is nothing
  for attestation to gate on this path.
- Auth the key path does carry: tv_link `pass` (fetched per resolve
  from the tv_link host with `app_key=001` + device id) + the token
  blob; the resolved URL itself carries its own token/query auth.
  No HMAC signature is sent to any license server (there is none).

## 6. MNet Player: the license flow lives there for the default path (Q5)

**Stated explicitly: on the default (external-player) path, playback —
including DRM — happens inside MNet Player, not Krira.** Krira only
hands over URLs that already embed the ClearKey material, so MNet
needs no separate license acquisition for these streams either — but
that is inferred from the URL contents, not from MNet code: **the MNet
APK (`com.mnetplayer.app`) is NOT in this workspace** (only
`Krira-TV-v6.4.3.apk`; the user installed MNet from the Play Store on
his phone). Its license handling, Widevine/PlayReady support, and any
attestation of its own are unproven from here.

What would be needed next to close that gap:
- The MNet APK from the user's phone (e.g. `adb pull` / APK extractor
  for `com.mnetplayer.app`) for the same dex-level check, or
- At minimum its Play Store listing (version, permissions, description)
  — not fetched here (no live-browser use in this worker).
- Note: for the desktop rebuild this gap is NOT blocking for the
  observed streams, because the keys arrive in the resolved URLs and
  the desktop can do the ClearKey flow itself (§7).

## 7. Can the desktop replicate the acquisition? — YES, for these streams

- **Key system actually used: ClearKey (CENC)** — keys supplied in-band
  in the resolved URL as `drmScheme=clearkey&drmLicense=<kid:key hex>`.
  The pssh boxes advertise Widevine + PlayReady (KID only, plus an
  Amazon PlayReady LA_URL that Krira never uses).
- **License server: none for the observed streams.** The only license
  URL anywhere in the evidence is the PlayReady LA_URL in the pssh —
  host `prls.atv-ps.amazon.com`, path `/cdp` — which Krira ignores.
  (If a future stream returns `drmScheme=widevine`, its license URI
  would come from the URL params, and the app's Widevine path is a
  plain license POST with resolve headers and no extra auth — untested
  here because no probed stream used it.)
- **Auth requirements:** tv_link pass + token blob (already replicated
  by the desktop's `resolve_token_to_url`); nothing else for the keys.
- **Attestation requirements:** none for this path (proven on the VM
  with random IDs, no integrity token).
- **Desktop replication shape:** after resolving a DASH URL, split off
  the `|drmScheme=...&drmLicense=...` params (strip them before the
  MPD fetch — ExoPlayer's own code treats them as reserved keys to
  strip), parse the pssh KID, build the ClearKey key set
  (`kid:key` hex → base64url JWK `{"keys":[{"kty":"oct","k","kid"}],
  "type":"temporary"}`), and feed it to the player as a ClearKey
  license (EME `clearkey` with a local license — e.g. dash.js
  `drm` config with `clearkey` + `licenseServerUri` replaced by a
  local key-session, or Chromium EME ClearKey with the keys supplied
  via `generateRequest`/`update` using the in-URL material).
  Caveats: (a) the non-standard PlayReady system ID in the pssh may
  confuse players that match pssh by standard UUID — prefer the
  Widevine pssh / MPD KID; (b) keys are per-stream (verified: two
  streams, two different keys); (c) the `widevine` scheme path is
  unobserved — if it appears, a real Widevine CDM + license POST
  would be needed.

## 8. Files / probes (local only)

- `src-tauri/src/resolve.rs`: `probe_dash_pssh_parse` (pssh parse),
  `probe_dash_resolve_drm_fields` (resolve-response + URL DRM params),
  `parse_pssh_data` / `read_varint` / `percent_decode` helpers (test-only).
- `cargo test` (non-ignored): 30 passed, 0 failed after the additions.
- No segments or raw responses were kept; probes ran in memory / via
  the loopback proxy; nothing was committed, pushed, or uploaded.
- Note: the VM's GTK/WebKit `-dev` packages were still missing;
  `cargo test` linked fine because the previous worker's manual `.so`
  symlinks in `/usr/lib/x86_64-linux-gnu/` are still in place (a
  proper `apt-get install libgtk-3-dev libwebkit2gtk-4.1-dev ...` is
  still owed, per the earlier report).
- Probe flakes seen (transient, retried OK): one tv_link re-open
  failure and one tv_link pass transport failure; first-stream results
  were reproduced across two separate runs.
