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
    close: '<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M5 5l14 14M19 5 5 19"/></svg>',
    winMin: '<svg viewBox="0 0 12 12" width="12" height="12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2 6h8"/></svg>',
    winMax: '<svg viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="1.5" width="9" height="9" rx="1"/></svg>',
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
    spinner: $('p-spinner'), toastEl: $('p-toast'),
    flashL: $('p-flash-l'), flashR: $('p-flash-r'),
    error: $('playerError'), errTitle: $('errTitle'), errBody: $('errBody'), btnRetry: $('btnRetry'), btnBackToList: $('btnBackToList'),
    back: $('p-back'), playBtn: $('p-play'), back10: $('p-back10'), fwd10: $('p-fwd10'),
    muteBtn: $('p-mute'), vol: $('p-vol'),
    audioBtn: $('p-audio'), settingsBtn: $('p-settings'), fullBtn: $('p-full'),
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
    scrubbing: false,
    pendingSeek: null,
    _gen: 0,
    _failoverTried: null, // Set of stream indexes already tried this open
    _idle: null,
    _stallTimer: null,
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

  /* ------------------------------ open / close ------------------------------ */

  P.open = async function (ctx) {
    P._gen++;
    const gen = P._gen;
    P.ctx = { ...ctx, streamIndex: ctx.streamIndex || 0 };
    P._failoverTried = new Set();
    P.qualityPick = null;
    els.root.hidden = false;
    els.root.classList.remove('clean', 'idle');
    P._syncMaximized();
    els.title.textContent = ctx.title || '';
    els.sub.textContent = ctx.sub || '';
    els.liveBadge.hidden = !ctx.isLive;
    // Live streams have no meaningful seek: hide the seek row, show LIVE.
    els.seekRow.style.display = ctx.isLive ? 'none' : '';
    els.error.classList.add('hidden');
    els.spinner.classList.add('on');
    els.video.playbackRate = P.speed;
    P._paintPlay();
    P._paintMute();
    P._paintFullscreen();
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
    if (P.onClose) P.onClose();
  };

  P._stopPlayback = function () {
    clearTimeout(P._stallTimer);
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

  P._armStallTimer = function () {
    clearTimeout(P._stallTimer);
    P._stallTimer = setTimeout(() => {
      // Still nothing playable after 20s and no error is shown yet: say so
      // instead of leaving a black video element on screen.
      if (els.video.readyState < 2 && els.error.classList.contains('hidden')) P._showError();
    }, 20000);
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

  P._loadStream = async function (gen) {
    const stream = P.ctx.streams[P.ctx.streamIndex];
    if (!stream) { P._showError(); return; }
    P._stopPlayback();
    els.error.classList.add('hidden');
    els.spinner.classList.add('on');
    let resolved;
    try {
      resolved = await stream.resolve();
    } catch (e) {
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
    // The backend sniffs the resolved URL's kind: live events are
    // DASH, channels HLS, highlights MP4. Each gets its own engine.
    // `resolved.drm` (when present) is the ClearKey material parsed
    // out of the stream URL — per-stream, memory only, never logged.
    const kind = (resolved.kind || '').toLowerCase();
    if (kind === 'dash') P._attachDash(url, gen, resolved.drm);
    else if (kind === 'mp4') P._attachMp4(url, gen);
    else P._attachHls(url, gen);
  };

  P._attachHls = function (url, gen) {
    const v = els.video;
    P.levels = null;
    P._renderMenu();
    if (window.Hls && Hls.isSupported()) {
      const hls = new Hls({ maxBufferLength: 30, liveSyncDurationCount: 3 });
      P.hls = hls;
      hls.loadSource(url);
      hls.attachMedia(v);
      hls.on(Hls.Events.MANIFEST_PARSED, () => {
        if (gen !== P._gen) return; // closed before the manifest arrived
        P.levels = hls.levels;
        P._applyQualityPref();
        P._renderMenu();
        els.spinner.classList.remove('on');
        v.play().catch(() => P._autoplayBlocked());
      });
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
      P._showErrorWith(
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
        P._showErrorWith(
          'Protected stream, no keys',
          'The stream is ClearKey-protected but no usable key arrived with it. Try another stream.'
        );
        return;
      }
      // EME is the gate: without requestMediaKeySystemAccess there is
      // no key session at all (WebKitGTK builds without EME hit this).
      if (typeof navigator.requestMediaKeySystemAccess !== 'function') {
        P._showErrorWith(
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
    player.initialize(v, url, false);
    player.on(dashjs.MediaPlayer.events.STREAM_INITIALIZED, () => {
      if (gen !== P._gen) return;
      const infos = player.getBitrateInfoListFor('video') || [];
      P.levels = infos.map((b) => ({ height: b.height || 0, bitrate: b.bitrate || 0 }));
      P._applyQualityPref();
      P._renderMenu();
      els.spinner.classList.remove('on');
      v.play().catch(() => P._autoplayBlocked());
    });
    player.on(dashjs.MediaPlayer.events.QUALITY_CHANGE_RENDERED, () => P._paintQuality());
    if (dashjs.MediaPlayer.events.KEY_SYSTEM_SELECTED) {
      player.on(dashjs.MediaPlayer.events.KEY_SYSTEM_SELECTED, (e) => {
        if (e && e.error) {
          const detail = (e.error && (e.error.message || e.error.code)) || e.error;
          P._showErrorWith(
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

  P._applyQualityPref = function () {
    if (P.dash) {
      const infos = P.levels;
      if (!infos || !infos.length) return;
      if (P.forceLow) {
        let lowest = 0;
        infos.forEach((l, i) => { if (l.height < infos[lowest].height) lowest = i; });
        P.dash.setAutoSwitchQualityFor('video', false);
        P.dash.setQualityFor('video', lowest);
        P.qualityPick = lowest;
        return;
      }
      if (P.qualityPick != null) {
        P.dash.setAutoSwitchQualityFor('video', false);
        P.dash.setQualityFor('video', P.qualityPick);
        return;
      }
      if (P.qualityPref === 'auto') { P.dash.setAutoSwitchQualityFor('video', true); return; }
      const want = parseInt(P.qualityPref, 10);
      let best = -1;
      infos.forEach((l, i) => {
        if (l.height <= want && (best < 0 || l.height > infos[best].height)) best = i;
      });
      P.dash.setAutoSwitchQualityFor('video', false);
      P.dash.setQualityFor('video', best < 0 ? 0 : best);
      P.qualityPick = best < 0 ? 0 : best;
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
    hls.currentLevel = best < 0 ? 0 : best;
    P.qualityPick = best < 0 ? 0 : best;
  };

  P._paintQuality = function () {
    if (!P.menuOpen) return;
    P._renderMenu();
  };

  // Quality / audio selection, engine-agnostic: hls.js levels and
  // dash.js bitrate-info lists are both indexed the same way.
  P._setQualityAuto = function () {
    if (P.dash) P.dash.setAutoSwitchQualityFor('video', true);
    else if (P.hls) P.hls.currentLevel = -1;
    P.qualityPick = null;
  };

  P._setQualityLevel = function (i) {
    if (P.dash) {
      P.dash.setAutoSwitchQualityFor('video', false);
      P.dash.setQualityFor('video', i);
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

  P._setSpeed = function (s) {
    els.video.playbackRate = s;
    P.speed = s;
    savePrefs({ speed: s });
    if (P.menuOpen) P._renderMenu();
    P._toast(s === 1 ? 'Speed normal' : 'Speed ' + s + '×');
  };

  P._toggleFullscreen = function () {
    if (document.fullscreenElement) {
      P._leavingFullscreen = true;
      document.exitFullscreen().catch(() => {});
    } else {
      P._wasFullscreen = true;
      els.root.requestFullscreen().catch(() => {});
    }
  };

  /* ------------------------------ maximised state ------------------------------ */

  // The window can be maximised outside the player's own button, so the
  // title-bar rule is re-read from the window whenever the state may have
  // changed — on open, on fullscreen changes, and on window resizes.
  P._syncMaximized = function () {
    const w = tauriWindow();
    if (!w || !w.isMaximized) return;
    w.isMaximized()
      .then((m) => els.root.classList.toggle('win-max', !!m))
      .catch(() => {});
  };

  P._onFullscreenChange = function () {
    if (document.fullscreenElement) return;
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

  P._renderMenu = function () {
    if (!P.menuOpen) return;
    const speedChips = SPEEDS.map((s) => P._chip(String(s), P.speed === s, () => P._setSpeed(s)));

    const qualityChips = [P._chip('Auto', P.qualityPick == null, () => {
      P._setQualityAuto();
      P._renderMenu();
    })];
    (P.levels || []).forEach((l, i) => {
      qualityChips.push(P._chip(l.height ? l.height + 'p' : Math.round(l.bitrate / 1000) + 'k', P.qualityPick === i, () => {
        P._setQualityLevel(i);
        P._renderMenu();
      }));
    });

    const streams = P.ctx ? P.ctx.streams : [];
    const streamChips = streams.map((s, i) => {
      const chip = P._chip((s.label || ('Stream ' + (i + 1))) + (s.available === false ? ' ✕' : ''), P.ctx.streamIndex === i, () => {
        // A tokenless server explains itself; it is never loaded.
        if (s.available === false) {
          P._toast('“' + (s.label || 'Server') + '” has no stream URL in the feed right now.');
          return;
        }
        if (i === P.ctx.streamIndex) return;
        P.ctx.streamIndex = i;
        P._failoverTried = new Set();
        P.closeMenu();
        P._loadStream(P._gen);
      });
      if (s.available === false) chip.classList.add('unavailable');
      return chip;
    });

    const tracks = P._audioTracks();
    const audioChips = tracks.map((t) => P._chip(t.label, P._audioTrackActive(t.index), () => {
      P._setAudioTrack(t.index);
      P._renderMenu();
    }));

    const groups = [];
    groups.push(P._field('Speed', speedChips));
    if (P.levels && P.levels.length) groups.push(P._field('Quality', qualityChips));
    if (tracks.length > 1) groups.push(P._field('Audio', audioChips));
    if (streams.length > 1) groups.push(P._field('Stream', streamChips));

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
    groups.forEach((g) => els.menu.appendChild(g));
    if (!groups.length) {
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

    // Window controls: hidden entirely when the Tauri window API is absent.
    if (!tauriWindow()) {
      els.winControls.style.display = 'none';
    } else {
      els.winMin.onclick = () => { const w = tauriWindow(); if (w && w.minimize) w.minimize().catch(() => {}); };
      els.winMax.onclick = async () => {
        const w = tauriWindow();
        if (!w || !w.isMaximized || !w.maximize || !w.unmaximize) { P._toggleFullscreen(); return; }
        try {
          const max = await w.isMaximized();
          if (max) await w.unmaximize(); else await w.maximize();
          const now = await w.isMaximized();
          els.root.classList.toggle('win-max', !!now);
        } catch { /* ignore */ }
      };
      els.winClose.onclick = () => { const w = tauriWindow(); if (w && w.close) w.close().catch(() => {}); };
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
    v.addEventListener('playing', () => { els.spinner.classList.remove('on'); clearTimeout(P._stallTimer); });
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
    v.addEventListener('dblclick', () => {
      clearTimeout(clickTimer);
      if (!document.fullscreenElement) {
        P._wasFullscreen = true;
        els.root.requestFullscreen().catch(() => {});
      }
      P._hideChrome();
    });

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
      P._overChrome = !!(e.target.closest && e.target.closest('.player-top, .player-sub, .player-bottom, #p-menu'));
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
    els.btnBackToList.onclick = () => P.close();
  }

  wire();
  window.KriraPlayer = P;
})();
