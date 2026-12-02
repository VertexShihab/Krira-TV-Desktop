# Krira TV Desktop — server-enumeration audit: why only ~2 servers per match

Date: 2026-12-02 (probes ~17:54–18:00 UTC; all times UTC unless noted).
Scope: audit only. No app behaviour was changed. One ignored test was
appended to `src-tauri/src/feeds.rs` (`audit_servers_structure_only`,
reproduces the counts below; run with `cargo test -- --ignored
audit_servers_structure_only --nocapture`). Live probes were also run
from `/tmp` scripts (ephemeral, structure-only output). No stream URL or
token was collected, stored, or reproduced anywhere; only counts, titles,
field names, and shapes are reported. No keys or backend paths are quoted
in this file.

## 0. Short answer

There is no truncation, dedupe, or filtering bug in the desktop code.
**The feed itself lists only ~2 servers per live match, and ~84% of the
listed live streams have no playable token in either feed we can fetch.**
The picker shows exactly what the primary feed lists; the "missing"
servers do not exist in any feed we can fetch — except for one
unproven candidate (see §4).

Two separate facts combine into the user's complaint:

1. **"Only ~2 servers" — the feed lists ~2.** Primary live feed at
   probe time: 23 live events, 51 streams, distribution
   `{0: 2, 1: 8, 2: 6, 3: 3, 4: 2, 7: 2}` — mean 2.2, median 2, max 7.
   The two 7-stream events prove the feed *can* list 7; a typical match
   lists 1–2. An earlier snapshot the same day (server time 15:44) had
   7 live events / 17 streams, distribution `{1: 1, 2: 4, 4: 2}`.
2. **"None played" — 43 of those 51 live streams have no token
   anywhere.** The primary feed's `stream_url` / `stream_url_n` fields
   are empty for **all 128 event streams** (live + upcoming + ended).
   The only token source is the mirror feed, and the mirror is a stale
   snapshot frozen at server time 14:59:14 (about 3 hours old at probe
   time) while the primary advanced to 17:54:21. Of the 23 live events,
   only 2 have any mirror streams at all; only **8 of 51** live streams
   have a same-id mirror stream with a usable token. Clicking any of
   the other 43 fails in `resolve_stream` with "no stream token".

## 1. What the feeds actually contain (primary vs mirror)

Fetched + decrypted both repos' `live.json` and `channels.json`
directly (same decrypt path as `feeds.rs`), plus the repo file listings
(71 files primary, 106 mirror) and a scan of the other feed files (§5).

### 1.1 Live events — `live.json`

| | Primary (server time 17:54:21) | Mirror (server time 14:59:14, frozen) |
|---|---|---|
| live events / streams | 23 / 51 | 3 / 10 |
| upcoming events / streams | 499 / 20 (491 events have 0 streams) | 475 / 4 (471 have 0) |
| ended events / streams | 50 / 57 | 44 / 53 |
| streams with a token (`stream_url` or `stream_url_n` non-empty) | **0 of 128** | **67 of 67** |
| live streams-per-event distribution | `{0: 2, 1: 8, 2: 6, 3: 3, 4: 2, 7: 2}` | `{2: 1, 4: 2}` |
| ended streams-per-event distribution | `{0: 22, 1: 14, 2: 6, 3: 4, 4: 3, 7: 1}` | `{0: 17, 1: 15, 2: 5, 3: 3, 4: 3, 7: 1}` |
| live stream types | all `hls` | all `hls` |
| ended stream types | `hls` 47, `youtube` 2, `iframe` 2 (primary; mirror: `youtube` 4) | — |

Per live event (primary, fresh snapshot), stream counts and titles —
this is the complete list the picker can ever show for each match:

- 4 streams: event 14461 (TNT SPORTS, TNT SPORTS 3, SD SERVER 1,
  SD SERVER 2), event 14108 (WILLOW HD, TNT SPORTS, FANCODE,
  WILLOW SERVER)
- 3 streams: 14698, 14696, 14697 (SERVER 1, CH LIVE HD, SD SERVER)
- 2 streams: 14611, 14612, 14692, 14178, 14613, 14614 (all SERVER 1 +
  SD SERVER)
- 1 stream: 14556, 14554, 14558, 14693, 14694, 14695, 13467, 14615
  (all SD SERVER)
- 0 streams: 14630, 14691 (picker shows "No streams listed")
- 7 streams: 13465 (DAZN, SKY SPORT DE, D SPORTS, NOVA SPORTS,
  ARENA PREMIUM, SERVER 1, SD SERVER), 13466 (DAZN, SKY SPORTS,
  D SPORTS, SKY SPORTS TOP DE, NOVA SPORTS, SERVER 1, SD SERVER)

So the feed's own ceiling for a live match right now is 7, its typical
value is 1–2, and 2 live matches list zero servers. No code change can
list servers the feed does not contain.

### 1.2 Mirror coverage of the 23 live events (the "none played" number)

| Primary-live events | Count |
|---|---|
| Total | 23 |
| Absent from the mirror entirely (any section) | 8 (events 14691–14698) |
| Present in the mirror but with `streams: []` (still "upcoming" there, pre-live) | 13 |
| Present in the mirror **with** streams (same ids, same titles) | 2 (events 14461, 14108 — 4 streams each) |
| **Live streams with a same-id mirror stream carrying a token** | **8 of 51 (16%)** |
| Live streams with no token in either feed | **43 of 51 (84%)** |

Stream ids are stable where both feeds have the event (14461 and
14108: identical id sets and title order in both repos), so the mirror
fallback in `resolve_stream` is not defeated by id rotation — it is
defeated by the mirror being stale: events that went live after 14:59
exist in the mirror only as tokenless upcoming entries (or not at all).

### 1.3 Channels — `channels.json`

Identical in both repos by aggregate: 10 categories, 142 channels,
179 streams, streams-per-channel distribution
`{1: 119, 2: 17, 3: 4, 5: 1, 9: 1}`. Channel-stream field union is
`{id, title, position, stream_url, stream_url_n}` — note **no
`stream_type` field** (the resolver defaults these to `hls`). 60 of
179 channel-stream titles are empty strings. Token presence is the
same split as events: primary 0/179 usable, mirror 179/179 usable.
Unlike events, channel lists are static, so the mirror fallback covers
channels fully — this is consistent with channel playback having been
proven on the VM while live-event playback was not. Per-channel maxima:
one channel lists 9 streams (FIFA+ variants), one lists 5, the rest
1–3. So channels do not hide extra per-match servers either; a channel
is a different object from a match.

### 1.4 The other server-ish fields on an event: all empty / not servers

Event field-name union across all sections (19 fields):
`id, status, is_pinned, position, start/end_time_utc, start/end_timestamp,
visible_apps, content_type, external_fixture_id, event, team1, team2,
tournament, sport, match_type, streams, app_streams, live_apps`.
Only `streams` carries servers.

- `app_streams`: **empty for every event in both repos** — primary:
  array of length 0 (all 7 live + 470 upcoming in the first snapshot;
  same in the fresh snapshot); mirror: object with 0 keys (all events).
  There is no per-app server list hiding here.
- `live_apps`: empty array for every event in both repos.
- `visible_apps`: app-key strings only (values observed: `0`, `000`,
  `001`, `010`, `011`, `1`, `10`, `11`, `_canary_only_`), lengths 0/1/2/4/8.
  A visibility filter, not a server list.

## 2. Frontend / backend trace: nothing drops, dedupes, or truncates

Verified by reading the code against the live data (not assumed):

- `feeds.rs::map_event` maps **all** of `streams[]` into
  `EventStreamRef {id, title, stream_type, position}` — no filter, no
  `.take()`, no dedupe. (Tokens are deliberately excluded from the
  frontend contract; that is by design, not a loss — the picker never
  needed them.)
- `feeds.rs::parse_live_events` maps all three sections
  (`live`/`upcoming`/`ended`); `get_live_events` returns them as-is.
- `src/app.js::loadEvents` stores all three sections; `renderEvents`
  shows `streams.length` per row; `openEventStreams` maps **every**
  stream to a picker option (`streams.map(...)`, no slice/filter);
  `openStreamPicker` renders every option with `forEach` (no cap).
  Channel path is the same: `parseChannels` keeps all streams,
  `openChannelStreams` maps all of them (a 1-stream channel plays
  directly). The only cap in the channels UI is 400 *channels*
  (`renderChannels` `list.slice(0, 400)`); there are 142, so it never
  bites.
- `resolve.rs::find_event_stream` **does** skip tokenless streams — but
  only at resolve time, never in the list. That is the documented
  behaviour (unit test `event_stream_lookup_skips_tokenless_streams`):
  a listed stream with no token returns `None`, `resolve_stream` then
  tries the mirror feed, and only if that also fails does it error
  with "no stream token …". Net effect on the user: a server is listed
  and then cannot play — it is never hidden from the picker.
- `resolve.rs::parse_tv_link_open` returns a **single** `url` string;
  `tv_link pass/open` return single values. One token expands to
  exactly one playable URL — never a list. Local token decrypt yields
  one plaintext scheme (`http` / `iptv://` / `securelive:` /
  `yacine://`); the iptv and securelive resolvers each return one URL
  (securelive `okru` results go through one ok.ru metadata lookup to
  one URL). The only one-to-many expansion in the whole chain is M3U
  parsing (`parse_m3u`: one playlist → many channels), which is the
  channels/playlists path, not per-match servers.
- `src/player.js`: no auto-failover. `_loadStream` catches a resolve
  failure and calls `_showError()`; the user must manually pick another
  server chip. Retry re-tries the *same* server. So one dead server
  looks like "nothing plays" even when a working server is listed
  beside it.

## 3. Why the list is what it is (cause, in one paragraph)

The desktop lists exactly what the primary feed lists, because that is
its only list source (`get_live_events` reads the primary-first feed
and caches it for 1 hour; it never consults the mirror for the list).
The primary feed currently lists 1–2 servers for a typical live match
(max 7, §1.1), and carries no tokens at all — so the picker shows
~2 servers and `resolve_stream` can only rescue the 8 streams whose
mirror copies still carry tokens. The mirror would rescue more, but it
stopped updating at 14:59:14 while the primary kept updating, so every
match that went live after that has no token anywhere the app can read.
That staleness — not a UI bug — is the proximate cause of "none played".

## 4. The one unproven candidate: `stream_url_n`

Every stream entry carries **two** token fields. In the mirror, both
are non-empty for all 67 event streams and all 179 channel streams;
the two values are always **different ciphertext of equal length**
(16 distinct length pairs observed, 88–536 chars). Equal length +
different bytes is exactly what re-encrypting the *same* plaintext
with a fresh IV also produces, so equality alone proves nothing. Two
live probes were run (in-memory only; nothing stored or reproduced):

- **Local decrypt: fails for both fields.** Tried with the exact
  candidate list the Rust code uses; the current config reports no
  dynamic parts at all and `use_v2_keys=true`, so local decrypt cannot
  succeed on this build right now (the dynamic-key fetch path is
  gated on an unrecovered key and fails silently into the tv_link path).
- **tv_link `open`: `stream_url` resolves 3/3 streams (all DASH);
  `stream_url_n` resolves 0/12 attempts** — HTTP 422 on 10 attempts,
  dropped connections on 2, across 3 different streams and 2 fresh
  passes. The same pass/host resolves the `stream_url` side moments
  apart, so this is a systematic rejection of the `_n` blob, not
  flakiness. **Conclusion: `stream_url_n` is NOT a second playable
  server via the tv_link path.** What it *is* remains unproven — the
  leading hypothesis (not a finding) is a token for a different
  resolve path that needs the dynamic keys (e.g. local decrypt after a
  successful dynamic-key fetch). Until a probe resolves one `_n` token
  to a playable URL different from its `stream_url` twin, it must NOT
  be surfaced as extra servers: that would only double the dead
  entries in the picker.

## 5. Proof the missing servers are not in any other fetchable feed

Both repos' full file listings were enumerated (primary 71 files,
mirror 106) and every plausible file was fetched + decrypted (or
confirmed plain JSON) and scanned for stream-ish keys
(`streams`, `stream_url`, `stream_url_n`, `servers`, `links`,
`video_url`, `video_urls`, `m3u_url`, `m3u_url_n`, `app_streams`):

- `football_today.json`, `cricket_today.json`, `scores.json`,
  `top_leagues.json`, `fixtures_11.json`, `seasons_11.json`,
  `standings.json`: no stream-ish keys (match/score/fixture data only).
- `live_odds.json`, `mtvplayer.json`: plain JSON, not encrypted —
  odds data and an update-dialog config; no streams.
- `player.json`, `player_1_config.json`, `player_2_config.json`,
  `embed_config.json`, `stats.json`, `_probe_size.json`,
  `mirror_smoketest.json` (mirror only): plain JSON update/ad/config
  data; no streams.
- `store_feed.json`: plain JSON, same shape as `live.json` but
  live 1 / upcoming 0 / ended 0 / pinned 1 with **0 streams total** in
  both repos.
- `highlights.json`: only `video_url` / `video_urls` per highlight
  (VOD items, resolved by `resolve_highlight`) — not match servers.

No file other than `live.json` / `channels.json` contains per-match
servers. The "MANY servers" the user remembers from mobile are not
recoverable from any feed this build can fetch today; the most likely
explanations, in order, are (a) the feed was healthy when he used
mobile (more streams per match were listed then — the two 7-stream
matches today show the feed can do that), and/or (b) mobile resolves
tokens through a path this build does not have (dynamic keys), which
is a fix-phase question, not an audit finding.

## 6. Fix plan (for the build phase — not done here)

No code change in this phase can conjure tokens that do not exist in
either feed. The plan below is ordered so each step is verifiable
before the next.

### Step 0 — probes that must come first (they decide Steps 1–3)

1. **Fresh-mirror hunt.** The mirror is stale; find a fresh token
   source before writing merge code: fetch `live.json` for the primary
   repo from the other CDN hosts the app already knows (fastly,
   raw.githubusercontent, statically.io) and check their
   `server_time_utc` + token presence; check whether the repo itself
   has a newer commit than the jsDelivr copy; check the other app
   configs in the mirror repo (`000`/`010`) only for a fresher
   `live.json`. If a fresh token-carrying copy exists, it becomes the
   new token source; if none exists, say so — the feed is degraded
   upstream and no client-side fix restores playback.
2. **How does mobile play the 43 tokenless streams today?** If the
   Android app plays them, it must get tokens from somewhere this
   audit did not find (a per-match API call, or dynamic keys). Probe
   that before assuming the desktop can ever play them.
3. **`_n` meaning.** One `_n` token resolved through the dynamic-key
   path (once/if that path works) or through any other documented op,
   compared in-memory with its `stream_url` twin (same/different +
   kind only). Only a "different" result justifies surfacing `_n` as
   extra servers.

### Step 1 — Rust: surface token availability (the honest picker)

- `feeds.rs::EventStreamRef`: add `has_token: bool` and
  `token_source: String` (`"primary" | "mirror" | "none"`), computed
  by comparing the stream id against both feeds. New
  `feeds.rs::merge_live_feeds(primary, mirror) -> LiveEventsResult`
  (or extend `get_live_events`): fetch primary + mirror, merge by
  event id (primary wins for metadata), union streams by stream id
  with token-availability from either feed. Do the same merge in
  `get_channels` for `categories[].channels[].streams[]` (that command
  currently passes raw feed JSON through, so add the computed flags
  per stream there).
- `resolve.rs::find_event_stream` / `resolve_stream`: resolve against
  the same merged feed the list came from, so list and resolve can no
  longer disagree; keep the mirror fallback as a safety net. Do NOT
  add `stream_url_n` as a second picker entry until Step 0.3 proves it
  resolves differently.
- `resolve.rs::maybe_refresh_dynamic_keys` / k.php path: currently the
  config reports `use_v2_keys=true` while the fetch always fails on
  the unrecovered static key and only `eprintln!`s. Surface that
  failure to the frontend (e.g. a `resolve_health` field) instead of
  failing silently, so "dynamic keys unavailable" is a visible state
  rather than a mystery. Recovering the key is a separate RE task.

### Step 2 — JS: show availability, stop presenting dead servers as playable

- `src/app.js::openEventStreams`: render each option with its
  availability — playable servers first, tokenless ones greyed out and
  labelled unavailable (still listed, so the count stays truthful),
  with a header like "2 of 4 servers available". Same in
  `openChannelStreams` (channel streams need the same flags from
  `get_channels`; today they carry no `stream_type` either, so show
  the title or "Stream N").
- `src/app.js::renderEvents`: show the available count next to the
  total (`"2 streams (1 available)"` instead of `"2 streams"`), so the
  list no longer promises what resolve cannot deliver.
- `src/app.js::loadEvents` / `feeds.rs::load_live_feed`: shorten or
  bypass the 1-hour disk cache for the live list (or refetch on
  entering the Live tab), so newly live matches and newly added
  servers appear without waiting out the cache.

### Step 3 — JS player: fail over instead of dying on the first server

- `src/player.js::_loadStream`: on a resolve failure, automatically
  try the next **available** server in `P.ctx.streams` (in picker
  order) before calling `_showError()`; only show the error when no
  available server is left. Keep the manual server chips (they already
  exist in the settings menu) and keep Retry re-trying the current
  server. This is what turns "2 servers, first one dead" from a dead
  end into a working stream.

### What success looks like (acceptance checks for the build phase)

- Picker for a match lists every stream the merged feed knows, each
  marked available/unavailable; the available count equals the number
  `resolve_stream` can actually resolve (spot-check: event 14461
  should show 4 available; a match whose streams exist only in the
  primary should show 0 available and say so).
- Clicking any available server plays (or fails over to the next
  available one); clicking an unavailable server explains why instead
  of a bare resolve error.
- If Step 0 finds no fresh token source, the app must say the feed is
  degraded rather than silently listing dead servers — that is the
  honest outcome, and it matches what the data actually supports.
