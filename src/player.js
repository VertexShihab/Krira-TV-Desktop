// Krira TV Desktop — player.
// Behaviour ported from AniFam's player (src/renderer/player.js):
//   - left-click on the video = fullscreen + hide controls, and NEVER pauses
//   - Space / K = pause / resume (bottom button is the other control)
//   - F / maximise hides the slim title bar in the player only; other
//     pages keep their title bar
//   - fullscreen idle hides ALL chrome (title bar + back + seekbar, no
//     cursor); mouse move / click brings it back
//   - right-click on the video toggles the clean player (all chrome
//     hide/show), context menu suppressed
//   - NO centre play/pause circle — paused shows just the video frame
//   - slim player title bar (brand + window controls), quality + audio
//     pickers, error overlay with Retry / Back — never a silent black screen
//
// AniStation v0.5.1 port (2026-12-03): picture-in-picture, mini player
// (floating corner box over the list), VLC speed keys (+ / - 0.25x,
// [ / ] 0.1x, 0.25–4x, big speed toast), T time overlay, S stop (back
// to the list), wheel volume over the video, diagnostics footer in the
// settings sheet ("Stream started in Xs"), collapsible keyboard
// shortcuts list, double-click left/right third seeks ±10 s on VOD
// (highlights) only. Deliberately NOT ported: aspect ratio (would crop
// the scorebug — the contain rule stands), subtitles/CC and skip
// intro/outro (sports streams carry neither), resume and auto-next
// (no episodes; live has no position), download (no Rust commands in
// this scope), hold-to-2x (live cannot fast-forward), speed reset to
// 1x per stream (Krira persists speed by design).
//
// FIX 2 (2026-12-03): the fullscreen / maximised title-bar hide is
// IDLE-GATED, not unconditional — the old rule hid the bar (and the
// back chevron with it) in every fullscreen/maximised frame, so there
// was no mouse way back. The bar now hides on idle and returns on
// mouse move; entering fullscreen hides the chrome at once.
//
// The player knows nothing about events or channels: app.js opens it with
// { title, sub, isLive, streams: [{ label, resolve }] } where resolve()
// returns { proxy_url, title, stream_type } from a Tauri command.
// Stream URLs are runtime data only — never logged, never written to disk.

(function () {
  'use strict';

  const $ = (id) => document.getElementById(id);

  const SVG = {
    play: '<svg viewBox="0 0 24 24" width="17" height="17" fill="currentColor"><path d="M8 5.5v13c0 .8.9 1.3 1.6.9l10-6.5c.6-.4.6-1.4 0-1.8l-10-6.5c-.7-.4-1.6.1-1.6.9Z"/></svg>',
    pause: '<svg viewBox="0 0 24 24" width="17" height="17" fill="currentColor"><rect x="6" y="5" width="4" height="14" rx="1"/><rect x="14" y="5" width="4" height="14" rx="1"/></svg>',
    volume: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6.5 9H3v6h3.5L11 19V5Z" fill="currentColor" stroke="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7M18 6a8.5 8.5 0 0 1 0 12"/></svg>',
    volumeOff: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6.5 9H3v6h3.5L11 19V5Z" fill="currentColor" stroke="none"/><path d="m16 9 5 6M21 9l-5 6"/></svg>',
    fullscreen: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg>',
    exitFullscreen: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/></svg>',
    gear: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3.2"/><path d="M19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.87-.34 1.7 1.7 0 0 0-1 1.55V21a2 2 0 1 1-4 0v-.09a1.7 1.7 0 0 0-1-1.55 1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.6 15a1.7 1.7 0 0 0-1.55-1H3a2 2 0 1 1 0-4h.09a1.7 1.7 0 0 0 1.55-1 1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-1.55V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1 1.55 1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.7 1.7 0 0 0-.34 1.87c.26.6.85 1 1.55 1H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1Z"/></svg>',
    audio: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4"/></svg>',
    back10: '<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 2.6-6.3"/><path d="M3 4v5h5"/><text x="12" y="16" text-anchor="middle" font-size="7.5" font-weight="700" fill="currentColor" stroke="none">10</text></svg>',
    fwd10: '<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.6-6.3"/><path d="M21 4v5h-5"/><text x="12" y="16" text-anchor="middle" font-size="7.5" font-weight="700" fill="currentColor" stroke="none">10</text></svg>',
    chevronLeft: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="m14.5 6-6 6 6 6"/></svg>',
    chevronDown: '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>',
    pip: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="12" width="6" height="4" rx="1" fill="currentColor" stroke="none"/></svg>',
    mini: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 4h8M4 4v8"/><rect x="12" y="12" width="8" height="8" rx="1.5"/></svg>',
    close: '<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M5 5l14 14M19 5 5 19"/></svg>',
    winMin: '<svg viewBox="0 0 12 12" width="12" height="12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2 6h8"/></svg>',
    winMax: '<svg viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="1.5" width="9" height="9" rx="1"/></svg>',
    winRestore: '<svg viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="4.5" width="6" height="6" rx="1"/><path d="M4 4.5v-3h6v6h-2.5"/></svg>',
    check: '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="m4.5 12.5 5 5 10-11"/></svg>',
  };

  // 16 raw bytes, hex-encoded, as unpadded base64url — the JWK form
  // dash.js wants for ClearKey kid -> key pairs.
  function hexToB64url(hex) {
    const bytes = new Uint8Array(hex.length / 2);
    for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(hex.substr(i * 2, 2), 16);
    let bin = '';
    bytes.forEach((b) => { bin += String.fromCharCode(b); });
    return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  }

  const ERR_TITLE_DEFAULT = 'This stream could not be played';
  const ERR_BODY_DEFAULT = 'The stream may be offline right now. Try another stream, or pick a different match or channel.';
  const IDLE_MS = 1800;
  const PREFS_KEY = 'krira.player.prefs';
  // Speed chips: the VLC key steps (0.25x / 0.1x) reach 2.5x, 3x, 4x, so
  // the sheet lists them too — the chips and the keys stay in step.
  const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4];
  const SPEED_MIN = 0.25, SPEED_MAX = 4, SPEED_STEP = 0.25, SPEED_FINE = 0.1;

  const fmt = (s) => {
    if (!isFinite(s) || s < 0) s = 0;
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const sec = Math.floor(s % 60);
    return (h ? h + ':' + String(m).padStart(2, '0') : m) + ':' + String(sec).padStart(2, '0');
  };

  function prefs() {
    try { return JSON.parse(localStorage.getItem(PREFS_KEY)) || {}; } catch { return {}; }
  }
  function savePrefs(patch) {
    try { localStorage.setItem(PREFS_KEY, JSON.stringify({ ...prefs(), ...patch })); } catch { /* quota: not worth interrupting playback */ }
  }

  // Tauri window controls (decorated window). Guarded: if the window API
  // is unavailable the buttons are hidden and maximise falls back to
  // fullscreen. Never throws.
  function tauriWindow() {
    try { return window.__TAURI__?.window?.getCurrentWindow?.() || null; } catch { return null; }
  }

  const els = {
    root: $('player-root'), shell: null, video: $('video'),
    title: $('p-title'), sub: $('p-sub'), liveBadge: $('p-live'),
    spinner: $('p-spinner'), stage: $('p-stage'), toastEl: $('p-toast'),
    bigToast: $('p-bigtoast'),
    miniBar: $('p-mini-bar'), miniTitle: $('p-mini-title'),
    miniRestore: $('p-mini-restore'), miniClose: $('p-mini-close'),
    flashL: $('p-flash-l'), flashR: $('p-flash-r'),
    error: $('playerError'), errTitle: $('errTitle'), errBody: $('errBody'), btnRetry: $('btnRetry'), btnSwitchServer: $('btnSwitchServer'), btnBackToList: $('btnBackToList'),
    back: $('p-back'), playBtn: $('p-play'), back10: $('p-back10'), fwd10: $('p-fwd10'),
    muteBtn: $('p-mute'), vol: $('p-vol'),
    audioBtn: $('p-audio'), settingsBtn: $('p-settings'), fullBtn: $('p-full'),
    pipBtn: $('p-pip'), miniBtn: $('p-mini'),
    seekRow: $('seekRow'), track: $('p-track'), fill: $('p-fill'), buffer: $('p-buffer'),
    thumb: $('p-thumb'), tip: $('p-tip'), seek: $('p-seek'),
    cur: $('p-cur'), dur: $('p-dur'),
    menu: $('p-menu'),
    winMin: $('p-win-min'), winMax: $('p-win-max'), winClose: $('p-win-close'),
    winControls: $('winControls'),
  };
  els.shell = els.root.querySelector('.player-shell');

  const P = {
    hls: null,
    dash: null,           // dash.js MediaPlayer instance (DASH streams)
    _dashAudioTracks: null,
    ctx: null,            // { title, sub, isLive, streams, streamIndex }
    levels: null,
    qualityPick: null,    // null = auto, else level index
    qualityPref: 'auto',  // app setting: auto | 1080 | 720 | 480
    forceLow: false,      // app setting
    speed: prefs().speed || 1,
    menuOpen: false,
    menuFocus: 'speed',
    mini: false,          // mini player: floating corner box over the list
    _diag: null,          // { tOpen, tManifest, tFirstFrame } per open()
    _bigToastTimer: null,
    scrubbing: false,
    pendingSeek: null,
    _gen: 0,
    _failoverTried: null, // Set of stream indexes already tried this open
    _idle: null,
    _stallTimer: null,
    _watchdog: null,       // 2 s interval while a stream is open
    _watchLastTime: 0,     // last currentTime that advanced
    _watchLastBuf: 0,      // last buffered.end that advanced
    _watchLastAdvance: 0,  // performance.now() of the last advance
    _watchTrips: 0,        // stall trips this stream (1 = resync, 2 = failover)
    _tpSamples: [],        // last 3 measured throughputs, bits/s
    _overChrome: false,
    _wasFullscreen: false,
    _leavingFullscreen: false,
    _maxTimer: null,
    _toastTimer: null,
    _seekGuard: null,
  };

  /* ------------------------------ chrome / idle ------------------------------ */

  // A paused frame keeps its chrome: the controls are the only way back to
  // playback with a mouse, and a hidden cursor over a still picture is a
  // dead end. Playing again hands the picture back to the idle timer.
  P._wake = function (hold) {
    els.root.classList.remove('idle');
    clearTimeout(P._idle);
    if (hold || P._overChrome) return;
    P._idle = setTimeout(() => {
      if (!els.video.paused && !P.menuOpen && !P._overChrome) els.root.classList.add('idle');
    }, IDLE_MS);
  };

  P._hideChrome = function () {
    clearTimeout(P._idle);
    els.root.classList.add('idle');
  };

  P._toast = function (msg, ms) {
    els.toastEl.textContent = msg;
    els.toastEl.classList.add('on');
    clearTimeout(P._toastTimer);
    P._toastTimer = setTimeout(() => els.toastEl.classList.remove('on'), ms || 3200);
  };

  P._flash = function (side, text) {
    const node = side === 'right' ? els.flashR : els.flashL;
    node.textContent = text;
    node.classList.remove('go');
    void node.offsetWidth;
    node.classList.add('go');
  };

  P._setStage = function (text) {
    if (!els.stage) return;
    if (text) { els.stage.textContent = text; els.stage.hidden = false; }
    else els.stage.hidden = true;
  };

  /* ------------------------------ open / close ------------------------------ */

  P.open = async function (ctx) {
    P._gen++;
    const gen = P._gen;
    P.ctx = { ...ctx, streamIndex: ctx.streamIndex || 0 };
    P._failoverTried = new Set();
    P.qualityPick = null;
    P._tpSamples = [];
    P._watchTrips = 0;
    els.root.hidden = false;
    els.root.classList.remove('clean', 'idle');
    P.mini = false;
    els.root.classList.remove('mini');
    els.miniBar.hidden = true;
    P._diag = { tOpen: performance.now(), tManifest: 0, tFirstFrame: 0 };
    P._syncMaximized();
    els.title.textContent = ctx.title || '';
    els.sub.textContent = ctx.sub || '';
    els.liveBadge.hidden = !ctx.isLive;
    // Live streams have no meaningful seek: hide the seek row, show LIVE.
    els.seekRow.style.display = ctx.isLive ? 'none' : '';
    els.error.classList.add('hidden');
    els.spinner.classList.add('on');
    P._setStage('Resolving…');
    els.video.playbackRate = P.speed;
    P._paintPlay();
    P._paintMute();
    P._paintFullscreen();
    P._startWatchdog();
    await P._loadStream(gen);
    if (gen !== P._gen) return; // closed while loading
    P._wake();
  };

  P.close = function () {
    // Already closed (e.g. pointerdown + click both fired): nothing to do.
    if (els.root.hidden && !document.fullscreenElement) return;
    P._gen++;
    // Closing while the player is the fullscreen element hides every node
    // the browser is still presenting, which leaves the whole app black and
    // dead until fullscreen is given back. Hand the screen over first.
    if (document.fullscreenElement === els.root) {
      P._leavingFullscreen = true;
      if (document.exitFullscreen) document.exitFullscreen().catch(() => {});
    }
    P._stopPlayback();
    P.closeMenu();
    els.root.hidden = true;
    clearTimeout(P._idle);
    els.root.classList.remove('idle', 'clean');
    P.mini = false;
    els.root.classList.remove('mini');
    els.miniBar.hidden = true;
    if (P.onClose) P.onClose();
  };

  P._stopPlayback = function () {
    clearTimeout(P._stallTimer);
    P._stopWatchdog();
    P._setStage(null);
    els.video.pause();
    if (P.hls) { try { P.hls.destroy(); } catch { /* ignore */ } P.hls = null; }
    if (P.dash) { try { P.dash.reset(); } catch { /* ignore */ } P.dash = null; }
    els.video.removeAttribute('src');
    els.video.load();
  };

  /* ------------------------------ loading ------------------------------ */

  P._showError = function () {
    P._showErrorWith(ERR_TITLE_DEFAULT, ERR_BODY_DEFAULT);
  };

  // Error overlay with a specific title/body (DRM states, EME
  // missing). The generic _showError restores the default text, so a
  // stale specific message never survives a later generic failure.
  P._showErrorWith = function (title, body) {
    if (els.root.hidden) return; // closed already — nothing to report on
    els.spinner.classList.remove('on');
    if (els.errTitle) els.errTitle.textContent = title;
    if (els.errBody) els.errBody.textContent = body;
    els.error.classList.remove('hidden');
  };

  // Pre-play stall timer: fires only while nothing is playable yet
  // (readyState < 2). The first load gets 30 s (resolve + cold manifest
  // + first segments); every `playing` event re-arms it at 20 s, so a
  // stall that drops the video back below readyState 2 mid-stream is
  // still surfaced instead of spinning forever. The mid-stream watchdog
  // below is the primary stall detector once frames are flowing.
  // On firing, a stalling server FAILS OVER to the next available
  // server (same rule as the watchdog's second trip and the resolve /
  // DRM failovers): only when every server has been tried does the
  // generic error overlay appear.
  P._armStallTimer = function (ms) {
    clearTimeout(P._stallTimer);
    P._stallTimer = setTimeout(() => {
      if (els.root.hidden || !P.ctx) return;
      if (els.video.readyState >= 2 || !els.error.classList.contains('hidden')) return;
      if (P._failoverTried) P._failoverTried.add(P.ctx.streamIndex);
      const next = P._nextAvailableStream(P.ctx.streamIndex);
      if (next >= 0) {
        const cur = P.ctx.streams[P.ctx.streamIndex];
        P._toast('“' + ((cur && cur.label) || 'Server') + '” is not responding — trying ' + ((P.ctx.streams[next] || {}).label || 'next server') + '…');
        P.ctx.streamIndex = next;
        P._watchTrips = 0;
        P._tpSamples = [];
        P._renderMenu();
        // Invalidate the abandoned load: its resolve may still return
        // later, and without a new generation it would attach the old
        // server over the new one (the post-resolve `gen !== P._gen`
        // guard is the only thing standing between the two loads).
        P._gen++;
        P._loadStream(P._gen);
        return;
      }
      P._showError();
    }, ms || 30000);
  };

  /* ------------------------------ stall watchdog ------------------------------
     2 s tick while a stream is open. While playing with readyState >= 2,
     if neither currentTime nor buffered.end advanced for >10 s the stream
     is starved: trip 1 re-syncs to the live edge (+ "Buffering…" toast),
     trip 2 auto-failovers to the next available server, and when every
     server has been tried the error overlay appears. Any advance resets
     the clock, and a fresh stream resets the trip count. */

  P._startWatchdog = function () {
    P._stopWatchdog();
    const v = els.video;
    P._watchLastTime = v.currentTime || 0;
    P._watchLastBuf = v.buffered.length ? v.buffered.end(v.buffered.length - 1) : 0;
    P._watchLastAdvance = performance.now();
    P._watchdog = setInterval(() => P._watchdogTick(), 2000);
  };

  P._stopWatchdog = function () {
    if (P._watchdog) { clearInterval(P._watchdog); P._watchdog = null; }
  };

  // Rolling throughput sample (bits/s): hls.js's ABR estimate, or
  // dash.js's measured average. Kept to the last 3 samples — the
  // top-quality lock guard only trusts a settled picture.
  P._sampleThroughput = function () {
    let t = NaN;
    try {
      if (P.hls && typeof P.hls.bandwidthEstimate === 'number') t = P.hls.bandwidthEstimate;
      else if (P.dash && typeof P.dash.getAverageThroughput === 'function') t = P.dash.getAverageThroughput('video');
    } catch (_) { /* estimate is best-effort */ }
    if (isFinite(t) && t > 0) {
      P._tpSamples.push(t);
      if (P._tpSamples.length > 3) P._tpSamples.shift();
    }
  };

  P._avgThroughput = function () {
    if (!P._tpSamples.length) return null;
    return P._tpSamples.reduce((a, b) => a + b, 0) / P._tpSamples.length;
  };

  P._watchdogTick = function () {
    const v = els.video;
    if (els.root.hidden || v.paused || v.ended) return;
    P._sampleThroughput();
    if (v.readyState < 2) return; // pre-play: the stall timer owns this
    const now = performance.now();
    const t = v.currentTime || 0;
    const buf = v.buffered.length ? v.buffered.end(v.buffered.length - 1) : 0;
    if (t > P._watchLastTime + 0.05 || buf > P._watchLastBuf + 0.05) {
      P._watchLastTime = t;
      P._watchLastBuf = buf;
      P._watchLastAdvance = now;
      return;
    }
    if (now - P._watchLastAdvance <= 10000) return;
    P._watchTrips++;
    P._watchLastAdvance = now; // give the recovery below its own 10 s
    if (P._watchTrips === 1) {
      // A locked level that cannot keep up drops one rung first — a
      // lower level the connection can actually sustain beats a
      // re-sync at a level that starves again in seconds.
      P._dropOneLevel();
      P._resyncLive();
      P._toast('Buffering…');
    } else {
      // Second trip in the same stream: this server is not recovering.
      if (P._failoverTried) P._failoverTried.add(P.ctx.streamIndex);
      const next = P._nextAvailableStream(P.ctx.streamIndex);
      if (next >= 0) {
        P._toast('“' + ((P.ctx.streams[P.ctx.streamIndex] || {}).label || 'Server') + '” stalled — trying ' + ((P.ctx.streams[next] || {}).label || 'next server') + '…');
        P.ctx.streamIndex = next;
        P._watchTrips = 0;
        P._tpSamples = [];
        P._renderMenu();
        P._loadStream(P._gen);
      } else {
        P._showError();
      }
    }
  };

  // Live edge via the element's own seekable range — engine-agnostic
  // (dash.js 5.x has no getCurrentLiveTime). VOD has no edge: just kick
  // the loader instead of seeking anywhere.
  P._resyncLive = function () {
    const v = els.video;
    if (!P.ctx || !P.ctx.isLive) {
      if (P.hls) { try { P.hls.startLoad(); } catch (_) { /* ignore */ } }
      else if (v.currentTime != null) { try { v.currentTime = v.currentTime + 0.01; } catch (_) { /* ignore */ } }
      return;
    }
    if (P.hls) { try { P.hls.startLoad(); } catch (_) { /* ignore */ } }
    try {
      if (v.seekable && v.seekable.length) {
        const edge = v.seekable.end(v.seekable.length - 1);
        if (isFinite(edge) && edge > 0) v.currentTime = Math.max(0, edge - 2);
      }
    } catch (_) { /* a failed resync is the watchdog's next trip */ }
  };

  // One rung down from the currently locked level (Auto is untouched).
  // Returns true when a level was actually dropped.
  P._dropOneLevel = function () {
    if (P.qualityPick == null || !P.levels || P.levels.length < 2) return false;
    const cur = P.levels[P.qualityPick];
    if (!cur) return false;
    let lower = -1;
    P.levels.forEach((l, i) => {
      if (l.height < cur.height && (lower < 0 || l.height > P.levels[lower].height)) lower = i;
    });
    if (lower < 0) return false;
    P._setQualityLevel(lower);
    P._toast('Dropped to ' + (P.levels[lower].height ? P.levels[lower].height + 'p' : 'a lower level') + ' — connection is slow');
    P._renderMenu();
    return true;
  };

  // Never lock the top level when the first 3 segments' measured
  // throughput is under 1.5x the top bitrate — the top rung would
  // rebuffer on every jitter spike (see BUFFERING-DIAGNOSIS.md).
  // Returns the index that may be locked (the requested one, or one
  // rung down). Auto (null) and non-top picks pass through untouched.
  P._guardTopLock = function (i) {
    if (i == null || !P.levels || P.levels.length < 2) return i;
    const avg = P._avgThroughput();
    if (avg == null || P._tpSamples.length < 3) return i;
    let top = 0;
    P.levels.forEach((l, j) => { if (l.height > P.levels[top].height) top = j; });
    if (i !== top) return i;
    const topRate = P.levels[top].bitrate || 0;
    if (!topRate || avg >= topRate * 1.5) return i;
    let lower = -1;
    P.levels.forEach((l, j) => {
      if (l.height < P.levels[top].height && (lower < 0 || l.height > P.levels[lower].height)) lower = j;
    });
    if (lower < 0) return i;
    P._toast('Top quality needs a faster connection — using ' + (P.levels[lower].height ? P.levels[lower].height + 'p' : 'a lower level') + ' instead');
    return lower;
  };

  // Next stream worth trying after a resolve failure: the next
  // AVAILABLE server in picker order, wrapping once, skipping servers
  // already tried this open. -1 when none is left.
  P._nextAvailableStream = function (fromIndex) {
    const streams = P.ctx ? P.ctx.streams : [];
    if (!streams.length) return -1;
    const tried = P._failoverTried || new Set();
    for (let step = 1; step <= streams.length; step++) {
      const i = (fromIndex + step) % streams.length;
      if (tried.has(i)) continue;
      if (streams[i] && streams[i].available === false) continue;
      return i;
    }
    return -1;
  };

  // Re-sort the open player's server list by measured latency
  // (fastest first) once the race stragglers have settled, keeping the
  // currently playing stream selected. Called from app.js.
  P.resortStreams = function () {
    if (!P.ctx || !P.ctx.streams) return;
    const cur = P.ctx.streams[P.ctx.streamIndex];
    P.ctx.streams.sort((a, b) => {
      const la = a.latencyMs, lb = b.latencyMs;
      if (a.available === false && b.available !== false) return 1;
      if (a.available !== false && b.available === false) return -1;
      if (la == null && lb == null) return 0;
      if (la == null) return 1;
      if (lb == null) return -1;
      return la - lb;
    });
    P.ctx.streamIndex = Math.max(0, P.ctx.streams.indexOf(cur));
    P._renderMenu();
  };

  P._loadStream = async function (gen) {
    const stream = P.ctx.streams[P.ctx.streamIndex];
    if (!stream) { P._showError(); return; }
    P._stopPlayback();
    P._startWatchdog();
    els.error.classList.add('hidden');
    els.spinner.classList.add('on');
    P._setStage('Resolving…');
    // Arm the stall timer BEFORE the resolve: a resolve that hangs
    // (no timeout on the invoke) would otherwise sit on "Resolving…"
    // forever — the timer used to arm only in the attach step, after
    // the resolve had already returned. The attach step re-arms it,
    // so the manifest phase keeps its own window.
    P._armStallTimer();
    let resolved;
    try {
      // A race winner (or a hover prefetch) already holds its resolve
      // result — reuse it instead of resolving the same server twice.
      resolved = stream._resolved || await stream.resolve();
      stream._resolved = resolved;
    } catch (e) {
      // Record the real failure cause on the stream itself so the
      // settings server list can show it ("Unavailable — …") instead
      // of a generic mark. The message is sanitised: no URLs, keys
      // or tokens ever reach the UI (the Rust side never puts them
      // in errors, and this strips any scheme-like text anyway).
      const raw = (e && e.message ? e.message : String(e || 'resolve failed'))
        .replace(/https?:\/\/\S+/g, '').replace(/\s+/g, ' ').trim();
      stream.failReason = raw.slice(0, 60) || 'resolve failed';
      // Fail over to the next AVAILABLE server in picker order before
      // giving up: one dead server must not look like "nothing plays"
      // while a working server is listed beside it. Only when no
      // available server is left does the error overlay appear.
      if (P._failoverTried) P._failoverTried.add(P.ctx.streamIndex);
      const next = P._nextAvailableStream(P.ctx.streamIndex);
      if (next >= 0) {
        P._toast('“' + (stream.label || 'Server') + '” failed — trying ' + (P.ctx.streams[next].label || 'next server') + '…');
        P.ctx.streamIndex = next;
        P._renderMenu();
        P._loadStream(gen);
        return;
      }
      P._showError();
      return;
    }
    if (gen !== P._gen) return; // closed while resolving
    const url = resolved && (resolved.proxy_url || resolved.url);
    if (!url) { P._showError(); return; }
    P._setStage('Manifest…');
    // The backend sniffs the resolved URL's kind: live events are
    // DASH, channels HLS, highlights MP4. Each gets its own engine.
    // `resolved.drm` (when present) is the ClearKey material parsed
    // out of the stream URL — per-stream, memory only, never logged.
    const kind = (resolved.kind || '').toLowerCase();
    if (kind === 'dash') P._attachDash(url, gen, resolved.drm);
    else if (kind === 'mp4') P._attachMp4(url, gen);
    else P._attachHls(url, gen);
  };

  // A stream this build cannot decrypt (no CDM / no EME / no keys) is a
  // dead end for THIS server, not for the match: fail over to the next
  // available server exactly like a resolve failure does, and only show
  // the error when no server is left. The ClearKey path itself is
  // untouched — on an EME-capable machine the stream plays and this
  // never triggers.
  P._drmFailover = function (gen, title, body) {
    const stream = P.ctx ? P.ctx.streams[P.ctx.streamIndex] : null;
    if (stream) stream.failReason = title;
    if (P._failoverTried) P._failoverTried.add(P.ctx.streamIndex);
    const next = P._nextAvailableStream(P.ctx.streamIndex);
    if (next >= 0) {
      P._toast('“' + ((stream && stream.label) || 'Server') + '” cannot play here — trying ' + ((P.ctx.streams[next] || {}).label || 'next server') + '…');
      P.ctx.streamIndex = next;
      P._renderMenu();
      P._loadStream(gen);
      return;
    }
    P._showErrorWith(title, body);
  };

  P._attachHls = function (url, gen) {
    const v = els.video;
    P.levels = null;
    P._renderMenu();
    if (window.Hls && Hls.isSupported()) {
      // fragLoadingTimeOut is a real hls.js 1.6.x key (default 20 s):
      // a hung fragment fails fast at ~15 s so hls.js retries / drops
      // a level instead of hanging the loader. Other timeouts stay at
      // their defaults (manifest/level 10 s).
      const hls = new Hls({ maxBufferLength: 30, liveSyncDurationCount: 3, fragLoadingTimeOut: 15000 });
      P.hls = hls;
      hls.loadSource(url);
      hls.attachMedia(v);
      hls.on(Hls.Events.MANIFEST_PARSED, () => {
        if (gen !== P._gen) return; // closed before the manifest arrived
        if (P._diag && !P._diag.tManifest) P._diag.tManifest = performance.now();
        P.levels = hls.levels;
        P._applyQualityPref();
        P._renderMenu();
        els.spinner.classList.remove('on');
        P._setStage('First frame…');
        v.play().catch(() => P._autoplayBlocked());
      });
      hls.on(Hls.Events.FRAG_LOADED, () => P._sampleThroughput());
      hls.on(Hls.Events.LEVEL_SWITCHED, () => P._paintQuality());
      hls.on(Hls.Events.AUDIO_TRACKS_UPDATED, () => P._renderMenu());
      hls.on(Hls.Events.ERROR, (_e, data) => {
        if (!data.fatal) return;
        if (data.type === Hls.ErrorTypes.NETWORK_ERROR) hls.startLoad();
        else if (data.type === Hls.ErrorTypes.MEDIA_ERROR) hls.recoverMediaError();
        else P._showError();
      });
    } else if (v.canPlayType('application/vnd.apple.mpegurl')) {
      v.src = url;
      v.play().catch(() => P._autoplayBlocked());
    } else {
      P._showError();
      return;
    }
    P._armStallTimer();
  };

  // DASH via dash.js (vendored src/vendor/dash.all.min.js). Live events
  // resolve to DASH MPDs; the proxy rewrites the manifest so every
  // segment goes through the loopback token URLs, exactly like HLS.
  // DRM: `drm` is the resolve result's key material. For clearkey the
  // kid:key pairs are handed to dash.js as protection data
  // (org.w3.clearkey, hex -> base64url) so EME acquires the license
  // locally with no network license request; the proxy also injects a
  // ClearKey ContentProtection element into the MPD, or dash.js would
  // never offer ClearKey as a candidate (the streams advertise
  // Widevine + PlayReady only). Any other scheme has no CDM in this
  // build and is reported as such — no license flow is attempted.
  P._attachDash = function (url, gen, drm) {
    const v = els.video;
    P.levels = null;
    P._renderMenu();
    if (!window.dashjs || !dashjs.supportsMediaSource || !dashjs.supportsMediaSource()) {
      P._showError();
      return;
    }
    const drmScheme = drm && drm.scheme ? String(drm.scheme).toLowerCase() : '';
    let clearkeys = null;
    if (drmScheme && drmScheme !== 'clearkey') {
      const name = drmScheme === 'widevine' ? 'Widevine' : drmScheme;
      P._drmFailover(gen,
        'This stream needs ' + name + ' DRM',
        'This build has no ' + name + ' CDM, so the protected stream cannot be played here. Try another stream.'
      );
      return;
    }
    if (drmScheme === 'clearkey') {
      clearkeys = {};
      let haveKeys = false;
      (drm.keys || []).forEach((pair) => {
        if (pair && /^[0-9a-fA-F]{32}$/.test(pair.kid || '') && /^[0-9a-fA-F]{32}$/.test(pair.key || '')) {
          clearkeys[hexToB64url(pair.kid)] = hexToB64url(pair.key);
          haveKeys = true;
        }
      });
      if (!haveKeys) {
        P._drmFailover(gen,
          'Protected stream, no keys',
          'The stream is ClearKey-protected but no usable key arrived with it. Try another stream.'
        );
        return;
      }
      // EME is the gate: without requestMediaKeySystemAccess there is
      // no key session at all (WebKitGTK builds without EME hit this).
      if (typeof navigator.requestMediaKeySystemAccess !== 'function') {
        P._drmFailover(gen,
          'Protected playback is unavailable here',
          'This browser has no Encrypted Media Extensions (EME) support, so the ClearKey-protected stream cannot be decrypted.'
        );
        return;
      }
    }
    const player = dashjs.MediaPlayer().create();
    P.dash = player;
    if (clearkeys) {
      // priority 0 puts ClearKey first in dash.js's key-system order:
      // without it the player would try Widevine (no CDM, no license
      // server) before ever reaching the local keys.
      player.setProtectionData({ 'org.w3.clearkey': { clearkeys: clearkeys, priority: 0 } });
    }
    // Buffer/ABR tuning (BUFFERING-DIAGNOSIS.md §2). updateSettings MUST
    // run before initialize — every name below was verified against the
    // vendored dash.js 5.x bundle. 12 s live delay is ~6 segments of
    // cushion; live catch-up pulls the player back to the edge after a
    // stall instead of drifting further behind. There is NO
    // `stableBufferTime` in dash.js 5.x — do not add it, it is a dead
    // setting here.
    if (typeof player.updateSettings === 'function') {
      try {
        player.updateSettings({
          streaming: {
            delay: { liveDelay: 12 },
            buffer: { bufferTimeAtTopQuality: 30, bufferTimeDefault: 18 },
            liveCatchup: { enabled: true },
            abr: { initialBitrate: { video: 1000, audio: 128 } },
          },
        });
      } catch (_) { /* defaults stand if a setting name ever drifts */ }
    }
    player.initialize(v, url, false);
    player.on(dashjs.MediaPlayer.events.STREAM_INITIALIZED, () => {
      if (gen !== P._gen) return;
      // dash.js 5.x has NO getBitrateInfoListFor (that was the 4.x name):
      // the old call threw here, so v.play() below never ran and a DASH
      // stream sat paused forever. _dashLevels falls back to [] and
      // play() always runs.
      if (P._diag && !P._diag.tManifest) P._diag.tManifest = performance.now();
      P.levels = P._dashLevels(player);
      P._applyQualityPref();
      P._renderMenu();
      els.spinner.classList.remove('on');
      P._setStage('First frame…');
      v.play().catch(() => P._autoplayBlocked());
    });
    player.on(dashjs.MediaPlayer.events.QUALITY_CHANGE_RENDERED, () => P._paintQuality());
    if (dashjs.MediaPlayer.events.KEY_SYSTEM_SELECTED) {
      player.on(dashjs.MediaPlayer.events.KEY_SYSTEM_SELECTED, (e) => {
        if (e && e.error) {
          if (gen !== P._gen) return; // moved on already
          const detail = (e.error && (e.error.message || e.error.code)) || e.error;
          P._drmFailover(gen,
            'Protected playback failed',
            'The browser refused the key system' + (detail ? ': ' + detail : '') + '. Try another stream.'
          );
        }
      });
    }
    player.on(dashjs.MediaPlayer.events.ERROR, (e) => {
      // dash.js recovers from most errors itself; the 20 s stall timer
      // is the backstop that surfaces a dead stream.
      if (window.console && console.warn) console.warn('[krira] dash error', e && e.error);
    });
    P._armStallTimer();
  };

  // Plain MP4 (highlights): the <video> element plays it natively.
  P._attachMp4 = function (url, gen) {
    const v = els.video;
    P.levels = null;
    P._renderMenu();
    v.src = url;
    P._setStage('First frame…');
    v.play().catch(() => P._autoplayBlocked());
    P._armStallTimer();
  };

  P._autoplayBlocked = function () {
    els.video.muted = true;
    P._paintMute();
    els.video.play().catch(() => {});
    P._toast('Started muted — press M to unmute', 4200);
  };

  /* ------------------------------ quality / audio ------------------------------ */

  // Settings page preference (auto / 1080 / 720 / 480) and Force Low
  // Quality: applied once the level list exists.
  P.setQualityPref = function (pref, forceLow) {
    P.qualityPref = pref || 'auto';
    P.forceLow = !!forceLow;
    P._applyQualityPref();
  };

  // dash.js quality API, version-tolerant: the vendored bundle is
  // dash.js 5.x, which has NO getBitrateInfoListFor / setQualityFor /
  // setAutoSwitchQualityFor (those were the 4.x names). 5.x reads levels
  // via getRepresentationsByType, picks one via
  // setRepresentationForTypeByIndex, and toggles ABR via updateSettings.
  // Every helper degrades gracefully (old names first, then 5.x) and
  // never throws — quality selection must never break playback.
  P._dashLevels = function (player) {
    try {
      if (typeof player.getBitrateInfoListFor === 'function') {
        return (player.getBitrateInfoListFor('video') || [])
          .map((b) => ({ height: b.height || 0, bitrate: b.bitrate || 0 }));
      }
      if (typeof player.getRepresentationsByType === 'function') {
        return (player.getRepresentationsByType('video') || [])
          .map((r) => ({ height: r.height || 0, bitrate: r.bandwidth || r.bitrate || 0 }));
      }
    } catch (_) { /* fall through to [] */ }
    return [];
  };

  P._dashSetAuto = function (on) {
    const d = P.dash;
    if (!d) return;
    try {
      if (typeof d.setAutoSwitchQualityFor === 'function') { d.setAutoSwitchQualityFor('video', on); return; }
      if (typeof d.updateSettings === 'function') {
        d.updateSettings({ streaming: { abr: { autoSwitchBitrate: { video: !!on } } } });
      }
    } catch (_) { /* quality toggle is best-effort */ }
  };

  P._dashSetLevel = function (i) {
    const d = P.dash;
    if (!d) return;
    try {
      if (typeof d.setQualityFor === 'function') { d.setQualityFor('video', i); return; }
      if (typeof d.setRepresentationForTypeByIndex === 'function') {
        d.setRepresentationForTypeByIndex('video', i);
      }
    } catch (_) { /* quality pick is best-effort */ }
  };

  P._applyQualityPref = function () {
    if (P.dash) {
      const infos = P.levels;
      if (!infos || !infos.length) return;
      if (P.forceLow) {
        let lowest = 0;
        infos.forEach((l, i) => { if (l.height < infos[lowest].height) lowest = i; });
        P._dashSetAuto(false);
        P._dashSetLevel(lowest);
        P.qualityPick = lowest;
        return;
      }
      if (P.qualityPick != null) {
        P._dashSetAuto(false);
        P._dashSetLevel(P.qualityPick);
        return;
      }
      if (P.qualityPref === 'auto') { P._dashSetAuto(true); return; }
      const want = parseInt(P.qualityPref, 10);
      let best = -1;
      infos.forEach((l, i) => {
        if (l.height <= want && (best < 0 || l.height > infos[best].height)) best = i;
      });
      best = best < 0 ? 0 : best;
      best = P._guardTopLock(best);
      P._dashSetAuto(false);
      P._dashSetLevel(best);
      P.qualityPick = best;
      return;
    }
    const hls = P.hls;
    if (!hls || !P.levels || !P.levels.length) return;
    if (P.forceLow) {
      let lowest = 0;
      P.levels.forEach((l, i) => { if (l.height < P.levels[lowest].height) lowest = i; });
      hls.currentLevel = lowest;
      P.qualityPick = lowest;
      return;
    }
    if (P.qualityPick != null) { hls.currentLevel = P.qualityPick; return; }
    if (P.qualityPref === 'auto') { hls.currentLevel = -1; return; }
    const want = parseInt(P.qualityPref, 10);
    let best = -1;
    P.levels.forEach((l, i) => {
      if (l.height <= want && (best < 0 || l.height > P.levels[best].height)) best = i;
    });
    best = P._guardTopLock(best < 0 ? 0 : best);
    hls.currentLevel = best;
    P.qualityPick = best;
  };

  P._paintQuality = function () {
    if (!P.menuOpen) return;
    P._renderMenu();
  };

  // Quality / audio selection, engine-agnostic: hls.js levels and
  // dash.js bitrate-info lists are both indexed the same way.
  P._setQualityAuto = function () {
    if (P.dash) P._dashSetAuto(true);
    else if (P.hls) P.hls.currentLevel = -1;
    P.qualityPick = null;
  };

  P._setQualityLevel = function (i) {
    i = P._guardTopLock(i);
    if (P.dash) {
      P._dashSetAuto(false);
      P._dashSetLevel(i);
    } else if (P.hls) P.hls.currentLevel = i;
    P.qualityPick = i;
  };

  P._audioTrackActive = function (i) {
    if (P.dash) {
      const cur = P.dash.getCurrentTrackFor ? P.dash.getCurrentTrackFor('audio') : null;
      return !!cur && P._dashAudioTracks && P._dashAudioTracks.indexOf(cur) === i;
    }
    return !!(P.hls && P.hls.audioTrack === i);
  };

  P._setAudioTrack = function (i) {
    if (P.dash && P._dashAudioTracks && P._dashAudioTracks[i]) P.dash.setCurrentTrack(P._dashAudioTracks[i]);
    else if (P.hls) P.hls.audioTrack = i;
  };

  P._audioTracks = function () {
    if (P.dash) {
      const tracks = P.dash.getTracksFor('audio') || [];
      P._dashAudioTracks = tracks;
      return tracks.map((t, i) => ({
        index: i,
        label: (t.labels && t.labels[0] && t.labels[0].text) || t.lang || ('Audio ' + (i + 1)),
      }));
    }
    const hls = P.hls;
    if (!hls || !hls.audioTracks) return [];
    return hls.audioTracks.map((t, i) => ({ index: i, label: t.name || t.lang || ('Audio ' + (i + 1)) }));
  };

  /* ------------------------------ controls paint ------------------------------ */

  P._toggle = function () {
    const v = els.video;
    if (v.paused) v.play().catch(() => P._autoplayBlocked());
    else v.pause();
  };

  P._paintPlay = function () {
    // No centre play/pause circle: the paused frame is just the picture,
    // and the bottom play button is the control.
    els.playBtn.innerHTML = els.video.paused ? SVG.play : SVG.pause;
  };

  P._paintMute = function () {
    const v = els.video;
    els.muteBtn.innerHTML = (v.muted || v.volume === 0) ? SVG.volumeOff : SVG.volume;
    els.vol.value = v.muted ? 0 : Math.round(v.volume * 100);
  };

  P._paintFullscreen = function () {
    els.fullBtn.innerHTML = document.fullscreenElement ? SVG.exitFullscreen : SVG.fullscreen;
  };

  P._paintTime = function () {
    const v = els.video;
    if (P.pendingSeek != null) {
      if (Math.abs(v.currentTime - P.pendingSeek) >= 1.5) return;
      clearTimeout(P._seekGuard);
      P.pendingSeek = null;
    }
    if (P.scrubbing) return;
    const live = !isFinite(v.duration);
    els.cur.textContent = live ? 'LIVE' : fmt(v.currentTime);
    els.dur.textContent = live ? '' : fmt(v.duration);
    const ratio = v.duration ? v.currentTime / v.duration : 0;
    els.seek.value = Math.round(ratio * 1000);
    els.fill.style.width = (ratio * 100) + '%';
    els.thumb.style.left = (ratio * 100) + '%';
  };

  P._paintBuffer = function () {
    const v = els.video;
    if (!v.duration || !v.buffered.length) return;
    const end = v.buffered.end(v.buffered.length - 1) / v.duration;
    els.buffer.style.width = Math.min(100, end * 100) + '%';
  };

  P._seekValue = function () {
    return (Number(els.seek.value) / 1000) * (els.video.duration || 0);
  };

  P._beginScrub = function () {
    P.scrubbing = true;
    P.pendingSeek = null;
    clearTimeout(P._seekGuard);
    els.track.classList.add('drag');
  };

  P._scrubTo = function (t) {
    if (!els.video.duration) return;
    const ratio = Math.max(0, Math.min(1, t / els.video.duration));
    els.fill.style.width = (ratio * 100) + '%';
    els.thumb.style.left = (ratio * 100) + '%';
    els.cur.textContent = fmt(t);
    els.tip.textContent = fmt(t);
    els.tip.style.left = (ratio * 100) + '%';
    els.tip.classList.add('on');
  };

  P._endScrub = function () {
    if (!P.scrubbing) return;
    P.scrubbing = false;
    els.track.classList.remove('drag');
    els.tip.classList.remove('on');
    if (!els.video.duration) return;
    const t = P._seekValue();
    P.pendingSeek = t;
    P._scrubTo(t);
    els.video.currentTime = Math.max(0, Math.min(els.video.duration, t));
    // If the stream never reports the new position, stop holding the bar.
    clearTimeout(P._seekGuard);
    P._seekGuard = setTimeout(() => { P.pendingSeek = null; P._paintTime(); }, 5000);
  };

  P.nudge = function (delta) {
    const v = els.video;
    if (!isFinite(v.duration)) return; // live: nothing to seek in
    v.currentTime = Math.max(0, Math.min(v.duration, v.currentTime + delta));
    P._flash(delta > 0 ? 'right' : 'left', delta > 0 ? '+' + delta + 's' : delta + 's');
  };

  P._volumeBy = function (delta) {
    const v = els.video;
    v.volume = Math.max(0, Math.min(1, v.volume + delta));
    v.muted = v.volume === 0;
    P._paintMute();
    savePrefs({ volume: v.volume, muted: v.muted });
    P._toast(Math.round(v.volume * 100) + '%');
  };

  // VLC-style speed (AniStation v0.4.5): + / = steps 0.25x, - steps down
  // 0.25x, [ / ] fine-step 0.1x, all clamped to 0.25x–4x. Every change
  // shows a big centred speed toast ("1.5x", "(fastest)"/"(slowest)" at
  // the limits). Unlike AniStation the rate PERSISTS across streams here
  // — Krira's speed is a user setting (savePrefs), not a per-episode one.
  P._bigToast = function (text, ms) {
    els.bigToast.textContent = text;
    els.bigToast.hidden = false;
    clearTimeout(P._bigToastTimer);
    P._bigToastTimer = setTimeout(() => { els.bigToast.hidden = true; }, ms || 1400);
  };

  P._setSpeed = function (s) {
    const want = Math.round(s * 100) / 100;
    const next = Math.max(SPEED_MIN, Math.min(SPEED_MAX, want));
    els.video.playbackRate = next;
    P.speed = next;
    savePrefs({ speed: next });
    if (P.menuOpen) P._renderMenu();
    P._bigToast(next + '×' + (next !== want ? (next >= SPEED_MAX ? ' (fastest)' : ' (slowest)') : ''));
  };

  P._changeSpeed = function (d) { P._setSpeed(P.speed + d); };

  // T (VLC time, AniStation): position / duration · speed, as a toast.
  // Live has no duration — it shows LIVE instead of a meaningless
  // live-edge number.
  P._showTimeOverlay = function () {
    const v = els.video;
    const live = !isFinite(v.duration);
    P._toast(live ? 'LIVE · ' + P.speed + '×' : fmt(v.currentTime) + ' / ' + fmt(v.duration) + ' · ' + P.speed + '×');
  };

  P._toggleFullscreen = function () {
    if (document.fullscreenElement) {
      P._leavingFullscreen = true;
      document.exitFullscreen().catch(() => {});
    } else {
      P._wasFullscreen = true;
      els.root.requestFullscreen().catch(() => {});
      // FIX 2: the bar hides at once on entry (AniStation v0.4.7) — the
      // idle-gated CSS only hides it when idle, so entering fullscreen
      // must hide the chrome immediately; mouse move wakes it again.
      P._hideChrome();
    }
  };

  /* ------------------------------ mini player ------------------------------ */

  // Mini player (AniStation "Pop"): the player shrinks to a floating
  // corner box over the list while the stream keeps playing. The normal
  // chrome is replaced by a small restore/close strip that never hides.
  // Entering fullscreen exits mini mode; closing the player clears it.
  P._enterMini = function () {
    if (document.fullscreenElement) P._toggleFullscreen();
    P.mini = true;
    els.root.classList.add('mini');
    els.miniTitle.textContent = (P.ctx && P.ctx.title) || '';
    els.miniBar.hidden = false;
    P.closeMenu();
    P._wake(true);
  };

  P._exitMini = function () {
    P.mini = false;
    els.root.classList.remove('mini');
    els.miniBar.hidden = true;
    P._wake();
  };

  /* ------------------------------ maximised state ------------------------------ */

  // The window can be maximised outside the player's own button, so the
  // title-bar rule is re-read from the window whenever the state may have
  // changed — on open, on fullscreen changes, and on window resizes.
  // The maximise glyph flips with the live state (single square when
  // windowed, overlapping squares when maximised), like the main bar.
  P._syncMaximized = function () {
    const w = tauriWindow();
    if (!w || !w.isMaximized) return;
    w.isMaximized()
      .then((m) => {
        els.root.classList.toggle('win-max', !!m);
        els.winMax.innerHTML = m ? SVG.winRestore : SVG.winMax;
        els.winMax.classList.toggle('maximized', !!m);
      })
      .catch(() => {});
  };

  P._onFullscreenChange = function () {
    if (document.fullscreenElement) {
      // Entering fullscreen by any path hides the chrome at once (FIX 2:
      // the bar is idle-gated now, so entry must hide it immediately —
      // the video click path already does this, F / the button do it
      // in _toggleFullscreen, this covers any other entry). Mini mode
      // ends here — a fullscreen mini box is just the player.
      if (P.mini) P._exitMini();
      P._hideChrome();
      return;
    }
    if (els.root.hidden || P._leavingFullscreen) {
      P._leavingFullscreen = false;
      return;
    }
    // Left fullscreen without the fullscreen button (Esc or the system):
    // the first Escape only exits fullscreen, so say so.
    if (P._wasFullscreen) P._toast('Press Esc again to go back');
    P._wasFullscreen = false;
  };

  /* ------------------------------ settings menu ------------------------------ */

  P.openMenu = function (focus) {
    P.menuFocus = focus || 'speed';
    P.menuOpen = true;
    els.menu.hidden = false;
    els.root.classList.remove('idle');
    P._renderMenu();
  };

  P.toggleMenu = function (focus) {
    if (P.menuOpen) P.closeMenu();
    else P.openMenu(focus);
  };

  P.closeMenu = function () {
    P.menuOpen = false;
    els.menu.hidden = true;
    els.menu.replaceChildren();
    P._wake();
  };

  P._chip = function (label, active, onclick) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'pm-chip' + (active ? ' on' : '');
    b.textContent = label;
    b.onclick = (e) => { e.stopPropagation(); onclick(); };
    return b;
  };

  P._field = function (label, chips) {
    const row = document.createElement('div');
    row.className = 'pm-field';
    const lab = document.createElement('span');
    lab.className = 'pm-field-label';
    lab.textContent = label;
    const wrap = document.createElement('div');
    wrap.className = 'pm-chips';
    chips.forEach((c) => wrap.appendChild(c));
    row.appendChild(lab);
    row.appendChild(wrap);
    return row;
  };

  P._latencyText = function (s) {
    if (!s || s.latencyMs == null || !isFinite(s.latencyMs)) return '';
    return s.latencyMs < 1000 ? Math.round(s.latencyMs) + 'ms' : (s.latencyMs / 1000).toFixed(1) + 's';
  };

  // Quality box (mockup 2): Auto + one row per level, highest first,
  // the selected row a white pill with a check. Clicking a row locks
  // that level for this server; Auto hands control back to ABR.
  P._qualityBox = function () {
    const box = document.createElement('div');
    box.className = 'pm-qbox';
    const sub = (h) => (h >= 1080 ? 'Full HD' : h >= 720 ? 'HD' : h >= 480 ? 'SD' : h > 0 ? 'Low' : '');
    const mkRow = (label, sublabel, active, onclick) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'pm-qrow' + (active ? ' on' : '');
      const lab = document.createElement('span');
      lab.className = 'pm-qrow-label';
      lab.textContent = label;
      b.appendChild(lab);
      if (sublabel) {
        const s = document.createElement('span');
        s.className = 'pm-qrow-sub';
        s.textContent = sublabel;
        b.appendChild(s);
      }
      if (active) {
        const c = document.createElement('span');
        c.className = 'pm-qrow-check';
        c.innerHTML = SVG.check;
        b.appendChild(c);
      }
      b.onclick = (e) => { e.stopPropagation(); onclick(); };
      return b;
    };
    box.appendChild(mkRow('Auto', 'Best available', P.qualityPick == null, () => {
      P._setQualityAuto();
      P._renderMenu();
    }));
    const order = (P.levels || []).map((l, i) => ({ l, i })).sort((a, b) => (b.l.height || 0) - (a.l.height || 0));
    order.forEach(({ l, i }, pos) => {
      // A level with no height and no bitrate is still a real, selectable
      // level — label it by position, never as "0k": a zero bitrate is
      // unknown, not a measurement, and "0k" reads as a fake number.
      const label = l.height ? l.height + 'p'
        : l.bitrate > 0 ? Math.round(l.bitrate / 1000) + 'k'
        : 'Level ' + (pos + 1);
      box.appendChild(mkRow(
        label,
        sub(l.height),
        P.qualityPick === i,
        () => { P._setQualityLevel(i); P._renderMenu(); },
      ));
    });
    return box;
  };

  // Server rows for the settings sheet: name + measured latency beside
  // it ("DAZN 1 — 240ms"), the fastest carrying its badge. A server with
  // no measurement yet shows no latency value — never a fake number.
  P._streamRows = function () {
    const wrap = document.createElement('div');
    wrap.className = 'pm-streams';
    const streams = P.ctx ? P.ctx.streams : [];
    streams.forEach((s, i) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'pm-stream-row' + (P.ctx.streamIndex === i ? ' on' : '') + (s.available === false ? ' unavailable' : '');
      const lab = document.createElement('span');
      lab.className = 'pm-stream-label';
      lab.textContent = s.label || ('Stream ' + (i + 1));
      b.appendChild(lab);
      const lat = P._latencyText(s);
      if (lat) {
        const l = document.createElement('span');
        l.className = 'pm-stream-lat';
        l.textContent = lat;
        b.appendChild(l);
      }
      if (s.fastest) {
        const f = document.createElement('span');
        f.className = 'pm-fastest';
        f.textContent = 'Fastest';
        b.appendChild(f);
      }
      if (s.available === false) {
        const u = document.createElement('span');
        u.className = 'pm-stream-unavail';
        u.textContent = s.failReason ? 'Unavailable — ' + s.failReason : 'Unavailable';
        b.appendChild(u);
      } else if (s.failReason) {
        // A server that failed a resolve/play attempt keeps its row
        // (it may recover) but carries the real cause beside its name.
        const n = document.createElement('span');
        n.className = 'pm-stream-note';
        n.textContent = 'Failed: ' + s.failReason;
        b.appendChild(n);
      } else if (P.ctx.streamIndex === i) {
        const c = document.createElement('span');
        c.className = 'pm-qrow-check';
        c.innerHTML = SVG.check;
        b.appendChild(c);
      }
      b.onclick = (e) => {
        e.stopPropagation();
        if (s.available === false) {
          P._toast('“' + (s.label || 'Server') + '” ' + (s.failReason ? s.failReason : 'has no stream URL in the feed right now.'));
          return;
        }
        if (i === P.ctx.streamIndex) return;
        P.ctx.streamIndex = i;
        P._failoverTried = new Set();
        P.closeMenu();
        P._loadStream(P._gen);
      };
      wrap.appendChild(b);
    });
    return wrap;
  };

  P._renderMenu = function () {
    if (!P.menuOpen) return;
    const speedChips = SPEEDS.map((s) => P._chip(String(s), P.speed === s, () => P._setSpeed(s)));

    const tracks = P._audioTracks();
    const audioChips = tracks.map((t) => P._chip(t.label, P._audioTrackActive(t.index), () => {
      P._setAudioTrack(t.index);
      P._renderMenu();
    }));

    const streams = P.ctx ? P.ctx.streams : [];

    els.menu.replaceChildren();
    const head = document.createElement('div');
    head.className = 'pm-head';
    const ht = document.createElement('span');
    ht.textContent = 'Playback settings';
    const close = document.createElement('button');
    close.type = 'button';
    close.className = 'pm-close';
    close.title = 'Close (Esc)';
    close.setAttribute('aria-label', 'Close settings');
    close.innerHTML = SVG.close;
    close.onclick = () => P.closeMenu();
    head.appendChild(ht);
    head.appendChild(close);
    els.menu.appendChild(head);

    els.menu.appendChild(P._field('Speed', speedChips));

    if (P.levels && P.levels.length) {
      const qHead = document.createElement('div');
      qHead.className = 'pm-field-head';
      const qLab = document.createElement('span');
      qLab.className = 'pm-field-label';
      qLab.textContent = 'Quality';
      const qCur = document.createElement('span');
      qCur.className = 'pm-field-value';
      qCur.textContent = P.qualityPick == null
        ? 'Auto'
        : (P.levels[P.qualityPick] && P.levels[P.qualityPick].height ? P.levels[P.qualityPick].height + 'p' : 'Auto');
      qHead.appendChild(qLab);
      qHead.appendChild(qCur);
      els.menu.appendChild(qHead);
      els.menu.appendChild(P._qualityBox());
      // Quality is per server: the footer names this server's ceiling
      // so "no 1080p" is a fact about the server, not a bug.
      const maxH = Math.max.apply(null, P.levels.map((l) => l.height || 0));
      const cur = streams[P.ctx.streamIndex];
      const foot = document.createElement('div');
      foot.className = 'pm-foot';
      foot.textContent = 'Quality is per server' + (cur && cur.label && maxH
        ? ' — ' + cur.label + ' tops out at ' + maxH + 'p.'
        : '.');
      els.menu.appendChild(foot);
    }

    if (tracks.length > 1) els.menu.appendChild(P._field('Audio', audioChips));
    if (streams.length > 1) {
      const sHead = document.createElement('div');
      sHead.className = 'pm-field-head';
      const sLab = document.createElement('span');
      sLab.className = 'pm-field-label';
      sLab.textContent = 'Server';
      sHead.appendChild(sLab);
      els.menu.appendChild(sHead);
      els.menu.appendChild(P._streamRows());
    }

    // Keyboard shortcuts — collapsed by default (AniStation v0.4.5);
    // the header toggles the list in place, state persists in
    // localStorage so a re-render never resets the user's choice.
    const keysOpen = (() => { try { return localStorage.getItem('krira.player.keysOpen') === '1'; } catch { return false; } })();
    const keysHead = document.createElement('button');
    keysHead.type = 'button';
    keysHead.className = 'pm-keys-head';
    keysHead.setAttribute('aria-expanded', String(keysOpen));
    const khLabel = document.createElement('span');
    khLabel.textContent = 'Keyboard shortcuts';
    const khChev = document.createElement('span');
    khChev.className = 'row-chev';
    khChev.innerHTML = SVG.chevronDown;
    keysHead.appendChild(khLabel);
    keysHead.appendChild(khChev);
    els.menu.appendChild(keysHead);
    const keysList = document.createElement('div');
    keysList.className = 'pm-keys-list' + (keysOpen ? ' open' : '');
    const KEYS_HELP = [
      ['Space / K', 'Play / pause'],
      ['Left / Right', 'Seek 10 seconds'],
      ['Up / Down', 'Volume'],
      ['F', 'Fullscreen'],
      ['M', 'Mute'],
      ['+ / -', 'Speed 0.25x'],
      ['[ / ]', 'Speed 0.1x'],
      ['T', 'Show time'],
      ['S', 'Stop, back to list'],
      ['Esc', 'Back'],
    ];
    KEYS_HELP.forEach(([k, a]) => {
      const row = document.createElement('div');
      row.className = 'pm-key-row';
      const kb = document.createElement('b');
      kb.textContent = k;
      const ac = document.createElement('span');
      ac.textContent = a;
      row.appendChild(kb);
      row.appendChild(ac);
      keysList.appendChild(row);
    });
    els.menu.appendChild(keysList);
    keysHead.onclick = () => {
      const open = keysHead.getAttribute('aria-expanded') !== 'true';
      keysHead.setAttribute('aria-expanded', String(open));
      keysList.classList.toggle('open', open);
      try { localStorage.setItem('krira.player.keysOpen', open ? '1' : '0'); } catch { /* ignore */ }
    };

    // Diagnostics footer (AniStation): one muted line — how long the
    // stream took to reach its first frame. "—" until it has.
    const diagFoot = document.createElement('div');
    diagFoot.className = 'pm-foot';
    diagFoot.textContent = 'Stream started in ' + (P._diag && P._diag.tFirstFrame
      ? ((P._diag.tFirstFrame - P._diag.tOpen) / 1000).toFixed(1) + 's' : '—');
    els.menu.appendChild(diagFoot);

    if (!els.menu.querySelector('.pm-field, .pm-qbox, .pm-streams')) {
      const empty = document.createElement('div');
      empty.className = 'pm-empty';
      empty.textContent = 'No playback options for this stream yet.';
      els.menu.appendChild(empty);
    }
  };

  /* ------------------------------ wiring ------------------------------ */

  function wire() {
    const v = els.video;
    els.back.innerHTML = SVG.chevronLeft;
    els.winMin.innerHTML = SVG.winMin;
    els.winMax.innerHTML = SVG.winMax;
    els.winClose.innerHTML = SVG.close;
    els.playBtn.innerHTML = SVG.play;
    els.back10.innerHTML = SVG.back10;
    els.fwd10.innerHTML = SVG.fwd10;
    els.muteBtn.innerHTML = SVG.volume;
    els.audioBtn.innerHTML = SVG.audio;
    els.settingsBtn.innerHTML = SVG.gear;
    els.fullBtn.innerHTML = SVG.fullscreen;
    els.pipBtn.innerHTML = SVG.pip;
    els.miniBtn.innerHTML = SVG.mini;
    els.miniRestore.innerHTML = SVG.fullscreen;
    els.miniClose.innerHTML = SVG.close;

    // Window controls: hidden entirely when the Tauri window API is absent.
    if (!tauriWindow()) {
      els.winControls.style.display = 'none';
    } else {
      els.winMin.onclick = () => { const w = tauriWindow(); if (w && w.minimize) w.minimize().catch(() => {}); };
      els.winMax.onclick = async () => {
        const w = tauriWindow();
        // toggleMaximize, not isMaximized() → maximize()/unmaximize():
        // the read-then-act sequence never maximised (the maximise call
        // silently no-ops after the read), while the main bar's plain
        // toggleMaximize() works. Same call, same delayed re-sync.
        if (!w || !w.toggleMaximize) { P._toggleFullscreen(); return; }
        try {
          await w.toggleMaximize();
          setTimeout(P._syncMaximized, 250);
        } catch { /* ignore */ }
      };
      els.winClose.onclick = () => { const w = tauriWindow(); if (w && w.close) w.close().catch(() => {}); };
    }

    // Frameless drag (v0.2.0): the window is frameless, so the player
    // bar is the drag handle. JS-only, same pattern as the main topbar
    // (AniStation lesson): drag starts on pointer MOVE >4px, never on
    // pointerdown, so the back chevron and window buttons keep their
    // clicks; interactive children are excluded.
    const pTop = els.root.querySelector('.player-top');
    if (pTop) {
      let pPress = null, pDragging = false;
      pTop.addEventListener('pointerdown', (e) => {
        if (e.button !== 0) return;
        if (e.target.closest('button, input, textarea, a, select, [data-tauri-drag-region="false"]')) return;
        pPress = { x: e.clientX, y: e.clientY };
        pDragging = false;
      });
      window.addEventListener('pointermove', async (e) => {
        if (!pPress || pDragging) return;
        if (Math.hypot(e.clientX - pPress.x, e.clientY - pPress.y) < 4) return;
        pDragging = true;
        pPress = null;
        try { const w = tauriWindow(); if (w && w.startDragging) await w.startDragging(); } catch { /* no window api */ }
        pDragging = false;
      });
      const clearPPress = () => { pPress = null; };
      window.addEventListener('pointerup', clearPPress);
      window.addEventListener('pointercancel', clearPPress);
      pTop.addEventListener('dblclick', async (e) => {
        if (e.target.closest('button, input, textarea, a, select, [data-tauri-drag-region="false"]')) return;
        const w = tauriWindow();
        if (!w || !w.toggleMaximize) return;
        try {
          await w.toggleMaximize();
          setTimeout(P._syncMaximized, 250);
        } catch { /* ignore */ }
      });
    }

    // The way out must answer on the FIRST press, not the first click.
    // A click can be swallowed while the chrome is waking or the stream is
    // still loading — pointerdown fires before any of that, so Back closes
    // on press; the click stays as a fallback for keyboards / assistive
    // tech that synthesize clicks without pointerdown.
    els.back.addEventListener('pointerdown', (e) => { e.stopPropagation(); P.close(); });
    els.back.onclick = () => P.close();

    els.playBtn.onclick = () => P._toggle();
    els.back10.onclick = () => P.nudge(-10);
    els.fwd10.onclick = () => P.nudge(10);
    els.fullBtn.onclick = () => P._toggleFullscreen();
    // Picture-in-picture (AniStation): the real PiP window, toggled.
    els.pipBtn.onclick = async () => {
      try {
        if (document.pictureInPictureElement) await document.exitPictureInPicture();
        else await els.video.requestPictureInPicture();
      } catch { P._toast('Picture-in-picture unavailable'); }
    };
    els.miniBtn.onclick = () => (P.mini ? P._exitMini() : P._enterMini());
    els.miniRestore.onclick = () => P._exitMini();
    els.miniClose.onclick = () => P.close();
    els.muteBtn.onclick = () => {
      v.muted = !v.muted;
      P._paintMute();
      savePrefs({ muted: v.muted });
    };
    els.vol.oninput = () => {
      v.volume = els.vol.value / 100;
      v.muted = v.volume === 0;
      P._paintMute();
      savePrefs({ volume: v.volume, muted: v.muted });
    };
    const saved = prefs();
    if (typeof saved.volume === 'number') { v.volume = saved.volume; }
    v.muted = !!saved.muted;
    P._paintMute();

    els.settingsBtn.onclick = () => P.toggleMenu('speed');
    els.audioBtn.onclick = () => P.toggleMenu('audio');

    v.addEventListener('play', () => { P._paintPlay(); P._wake(); });
    v.addEventListener('pause', () => { P._paintPlay(); P._wake(true); });
    v.addEventListener('waiting', () => els.spinner.classList.add('on'));
    v.addEventListener('playing', () => {
      els.spinner.classList.remove('on');
      P._setStage(null);
      // First frame (AniStation diagnostics): stamp it once per open so
      // the settings sheet can say "Stream started in Xs".
      if (P._diag && P._diag.tOpen && !P._diag.tFirstFrame) {
        P._diag.tFirstFrame = performance.now();
        if (P.menuOpen) P._renderMenu();
      }
      // Re-arm the pre-play timer on every `playing`: a stall that
      // drops the video back below readyState 2 mid-stream is still
      // surfaced within 20 s instead of spinning forever.
      P._armStallTimer(20000);
    });
    v.addEventListener('canplay', () => els.spinner.classList.remove('on'));
    v.addEventListener('loadedmetadata', () => { P._paintTime(); });
    v.addEventListener('timeupdate', () => P._paintTime());
    v.addEventListener('progress', () => P._paintBuffer());
    v.addEventListener('error', () => {
      P._showError();
    });
    v.addEventListener('ended', () => { /* live streams rarely end; VOD highlights do */ });

    // While the settings sheet is up, the first click anywhere else only
    // dismisses it — otherwise picking a quality would also pause the video.
    els.root.addEventListener('click', (e) => {
      if (!P.menuOpen) return;
      if (els.menu.contains(e.target)) return;
      if (e.target.closest && e.target.closest('#p-settings, #p-audio')) return;
      e.stopPropagation();
      e.preventDefault();
      P.closeMenu();
    }, true);

    // Left-click on the video: fullscreen + hide the controls, and NEVER
    // pause. A paused click resumes instead of hiding the only way back.
    // A double click still means fullscreen, so a single one waits 200ms
    // to find out — otherwise the double-click would toggle the chrome
    // twice and land back where it started.
    let clickTimer = null;
    v.addEventListener('click', () => {
      clearTimeout(clickTimer);
      clickTimer = setTimeout(() => {
        if (v.paused) P._toggle();
        if (!document.fullscreenElement) {
          P._wasFullscreen = true;
          els.root.requestFullscreen().catch(() => {});
        }
        P._hideChrome();
      }, 200);
    });
    v.addEventListener('dblclick', (e) => {
      clearTimeout(clickTimer);
      // AniStation double-click: the left/right third seeks ∓10 s —
      // VOD only (highlights). Live has nothing to seek in, so every
      // third still means fullscreen there. The middle third is
      // fullscreen on VOD too.
      const r = v.getBoundingClientRect();
      const x = (e.clientX - r.left) / r.width;
      if (P.ctx && !P.ctx.isLive && isFinite(v.duration)) {
        if (x < 0.33) { P.nudge(-10); return; }
        if (x > 0.66) { P.nudge(10); return; }
      }
      if (!document.fullscreenElement) {
        P._wasFullscreen = true;
        els.root.requestFullscreen().catch(() => {});
      }
      P._hideChrome();
    });

    // Wheel over the video changes the volume (AniStation): up louder,
    // down quieter, 5% a notch. The seekbar and the menu are separate
    // elements, so a wheel there never reaches the video.
    v.addEventListener('wheel', (e) => {
      e.preventDefault();
      P._volumeBy(e.deltaY < 0 ? 0.05 : -0.05);
    }, { passive: false });

    // Right-click on the picture toggles the clean player: every control
    // hides, and a second right-click brings it all back. The browser
    // context menu never appears in the player. Separate from idle:
    // moving the mouse does not wake clean mode; turning clean off hands
    // the picture back to the normal idle rules, chrome up.
    v.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      if (P.menuOpen) P.closeMenu();
      const clean = els.root.classList.toggle('clean');
      if (!clean) P._wake(true);
    });

    els.track.addEventListener('mousemove', (e) => {
      if (P.scrubbing || !isFinite(v.duration)) return;
      const r = els.track.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
      els.tip.textContent = fmt(ratio * (v.duration || 0));
      els.tip.style.left = (ratio * 100) + '%';
      els.tip.classList.add('on');
    });
    els.track.addEventListener('mouseleave', () => { if (!P.scrubbing) els.tip.classList.remove('on'); });
    els.seek.addEventListener('pointerdown', () => P._beginScrub());
    els.seek.addEventListener('input', () => P._scrubTo(P._seekValue()));
    els.seek.addEventListener('change', () => P._endScrub());
    els.seek.addEventListener('pointerup', () => P._endScrub());
    els.seek.addEventListener('pointercancel', () => P._endScrub());
    v.addEventListener('seeked', () => {
      if (P.pendingSeek != null) { clearTimeout(P._seekGuard); P.pendingSeek = null; P._paintTime(); }
    });

    // Idle cursor / control hiding. The pointer resting on the chrome itself
    // keeps it up — hiding the bar out from under the button being aimed at
    // is the one case where going quiet is worse than clutter.
    els.root.addEventListener('mousemove', (e) => {
      P._overChrome = !!(e.target.closest && e.target.closest('.player-top, .player-bottom, #p-menu'));
      P._wake();
    });
    // Any control click keeps the chrome up. The picture is not a control
    // here — it decides for itself after its own delay, and waking on its
    // click would cancel the hide it just asked for.
    els.root.addEventListener('click', (e) => { if (e.target !== v) P._wake(); });

    // Capture phase, so the player's Escape is answered before any other
    // keydown handler on the page can swallow it.
    document.addEventListener('keydown', (e) => {
      if (els.root.hidden) return;
      if (e.code === 'Escape' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        if (P.menuOpen) P.closeMenu();
        // In fullscreen Chromium eats the first Escape to exit fullscreen
        // and the page never sees it, so this branch only runs windowed.
        else if (!document.fullscreenElement) P.close();
        return;
      }
      const tag = e.target && e.target.tagName;
      if (tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      switch (e.code) {
        case 'Space':
        case 'KeyK':
          if (tag === 'BUTTON') return; // the focused button already toggles
          e.preventDefault();
          P._toggle();
          break;
        case 'ArrowRight':
        case 'KeyL':
          e.preventDefault(); P.nudge(10); break;
        case 'ArrowLeft':
        case 'KeyJ':
          e.preventDefault(); P.nudge(-10); break;
        case 'ArrowUp':
          e.preventDefault(); P._volumeBy(0.05); break;
        case 'ArrowDown':
          e.preventDefault(); P._volumeBy(-0.05); break;
        case 'KeyM':
          v.muted = !v.muted; P._paintMute(); savePrefs({ muted: v.muted }); break;
        case 'KeyF':
          P._toggleFullscreen(); break;
        // VLC-style speed (AniStation v0.4.5): Equal is the physical
        // + / = key (Shift makes no difference to e.code); Minus is -.
        case 'Equal': case 'NumpadAdd':
          e.preventDefault(); P._changeSpeed(SPEED_STEP); break;
        case 'Minus': case 'NumpadSubtract':
          e.preventDefault(); P._changeSpeed(-SPEED_STEP); break;
        case 'BracketLeft':
          e.preventDefault(); P._changeSpeed(-SPEED_FINE); break;
        case 'BracketRight':
          e.preventDefault(); P._changeSpeed(SPEED_FINE); break;
        case 'KeyS':
          P.close(); break; // VLC stop: ends playback, back to the list
        case 'KeyT':
          P._showTimeOverlay(); break; // VLC time: position / duration · speed
        case 'BrowserBack':
          e.preventDefault(); P.close(); break;
      }
    }, true);

    document.addEventListener('fullscreenchange', () => {
      P._paintFullscreen();
      P._onFullscreenChange();
      // Leaving fullscreen can land on a maximised window — re-read the
      // state so the title-bar rule stays right.
      P._syncMaximized();
    });

    // A window resize is the only signal that the OS maximised or restored
    // the window behind the player's back — re-read the state, debounced,
    // while the player is open.
    window.addEventListener('resize', () => {
      if (els.root.hidden) return;
      clearTimeout(P._maxTimer);
      P._maxTimer = setTimeout(() => P._syncMaximized(), 150);
    });

    els.btnRetry.onclick = () => {
      if (!P.ctx) return;
      els.error.classList.add('hidden');
      els.spinner.classList.add('on');
      // Retry re-tries the CURRENT server from scratch: the failover
      // history is cleared so a previously failed-over server is
      // tried again instead of skipped.
      P._failoverTried = new Set();
      P._loadStream(P._gen);
    };
    // The error overlay covers the bottom bar, so the gear is not
    // reachable from an error state — this button is the way to the
    // server list (with each server's measured latency and failure
    // reason) instead. Picking a server there loads it and hides
    // the error via _loadStream.
    els.btnSwitchServer.onclick = () => P.openMenu('stream');
    els.btnBackToList.onclick = () => P.close();
  }

  wire();
  window.KriraPlayer = P;
})();
