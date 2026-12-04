// VertexTV — reconnect-overlay regression tests (2026-12-04 bug:
// "Reconnecting…" spinner over advancing live frames, then the error
// card while playback was ongoing).
// Run: node --test tests/player.reconnect-overlay.test.js   (no deps)
//
// Loads the REAL src/player.js in a vm with a stub DOM + fake engines
// and a simulated clock. Pins the progress-gated overlay rules:
//   - no spinner/stage/error card while the playhead is advancing
//   - recovery clears on first observed progress, not only `playing`
//   - a deferred re-resolve/failover/error is cancelled when data
//     flows again, and executes when the buffer runs low / stops
//   - a failed re-resolve never kills a stream still playing
//   - successful recoveries earn a fresh budget after 15 s clean, so
//     recurring drops that each recover never reach the error card
//   - watchdog does not trip on timeline resets or empty buffered
//     ranges while currentTime advances normally
'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function makeEl() {
  const listeners = {};
  return {
    hidden: false, textContent: '', value: '', dataset: {}, _listeners: listeners,
    classList: {
      _s: new Set(),
      add(c) { this._s.add(c); }, remove(c) { this._s.delete(c); },
      toggle(c, f) { if (f) this._s.add(c); else this._s.delete(c); },
      contains(c) { return this._s.has(c); },
    },
    style: {}, querySelector() { return makeEl(); },
    addEventListener(type, fn) { (listeners[type] = listeners[type] || []).push(fn); },
    removeEventListener() {}, setAttribute() {}, getAttribute() { return null; },
    removeAttribute() {}, offsetWidth: 0,
    getBoundingClientRect() { return { width: 640, height: 360, left: 0, top: 0 }; },
    play() { return Promise.resolve(); }, pause() {}, load() {},
    canPlayType() { return ''; },
  };
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function loadPlayer() {
  let nowMs = 100000;
  const video = makeEl();
  video.currentTime = 100; video._bufEnd = 125; video._bufLen = 1;
  video.buffered = { get length() { return video._bufLen; }, start: () => 0, end: () => video._bufEnd };
  video.seekable = { length: 1, start: () => 0, end: () => video.currentTime + 28 };
  video.readyState = 4; video.paused = false; video.ended = false;
  video.playbackRate = 1; video.muted = true; video.volume = 1; video.duration = NaN;
  const els = {};
  const root = makeEl(); root.hidden = false;
  const unrefTimeout = (fn, ms, ...a) => { const t = setTimeout(fn, ms, ...a); t.unref(); return t; };
  const unrefInterval = (fn, ms, ...a) => { const t = setInterval(fn, ms, ...a); t.unref(); return t; };
  const sandbox = {
    console, setTimeout: unrefTimeout, clearTimeout, setInterval: unrefInterval, clearInterval,
    addEventListener() {}, removeEventListener() {},
    performance: { now: () => nowMs },
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
    navigator: {},
    document: {
      documentElement: { dataset: {} }, body: makeEl(), fullscreenElement: null, hidden: false,
      getElementById: (id) => {
        if (id === 'video') return video;
        if (id === 'player-root') return root;
        if (!els[id]) els[id] = makeEl();
        return els[id];
      },
      addEventListener() {}, removeEventListener() {},
      querySelector() { return makeEl(); }, exitFullscreen: undefined,
    },
  };
  sandbox.window = sandbox; sandbox.globalThis = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(fs.readFileSync(path.join(__dirname, '..', 'src', 'player.js'), 'utf8'), sandbox, { filename: 'player.js' });
  const P = sandbox.VertexPlayer;
  assert.ok(P, 'player.js must expose window.VertexPlayer');
  P._recoverBackoffMs = { inplace: [5, 5], reresolve: [5, 5, 5] };
  P._gen = 1;
  P._failoverTried = new Set();
  P._watchTrips = 0;
  P._diag = { tOpen: nowMs, tManifest: nowMs, tFirstFrame: nowMs };
  const calls = { toast: [] };
  P._toast = (m) => calls.toast.push(m);
  const overlay = () => ({
    spinner: els['p-spinner'].classList.contains('on'),
    stage: els['p-stage'].hidden ? null : els['p-stage'].textContent,
    error: P._errorVisible,
  });
  const fire = (type) => { (video._listeners[type] || []).forEach((fn) => fn()); };
  // Simulate `secs` of playback in 2 s watchdog ticks. data=false
  // drains the buffer (upstream dead); data=true keeps it flowing.
  const play = (secs, data = true) => {
    let overlayTicks = 0;
    for (let s = 0; s < secs; s += 2) {
      nowMs += 2000; video.currentTime += 2;
      if (data) video._bufEnd += 2;
      P._watchdogTick();
      const o = overlay();
      if (o.spinner || o.stage || o.error) overlayTicks++;
    }
    return overlayTicks;
  };
  return { P, video, els, sandbox, calls, overlay, fire, play,
    advance: (ms) => { nowMs += ms; }, now: () => nowMs };
}

function fakeHls(sandbox) {
  const state = { startLoad: 0, recover: 0, errHandler: null, instances: 0 };
  sandbox.Hls = class {
    static isSupported() { return true; }
    constructor() { this.levels = []; state.instances++; }
    loadSource() {} attachMedia() {} destroy() {}
    on(ev, fn) { if (ev === 'error') state.errHandler = fn; }
    startLoad() { state.startLoad++; }
    recoverMediaError() { state.recover++; }
  };
  sandbox.Hls.Events = { MANIFEST_PARSED: 'mp', FRAG_LOADED: 'fl', LEVEL_SWITCHED: 'ls', ERROR: 'error' };
  sandbox.Hls.ErrorTypes = { NETWORK_ERROR: 'networkError', MEDIA_ERROR: 'mediaError', OTHER_ERROR: 'otherError' };
  return state;
}

function fakeMpegts(sandbox) {
  const state = { handlers: {}, destroyed: 0, instances: 0 };
  sandbox.mpegts = {
    isSupported: () => true,
    Events: { ERROR: 'error', LOADING_COMPLETE: 'loading_complete' },
    createPlayer: () => {
      state.instances++;
      const h = {}; state.handlers = h;
      return { attachMediaElement() {}, load() {}, unload() {},
        destroy() { state.destroyed++; }, on(ev, fn) { h[ev] = fn; } };
    },
  };
  return state;
}

function iptvStream(kind, resolveImpl) {
  const stream = {
    label: 'IPTV', available: true, resolveCalls: 0,
    resolve: async () => {
      stream.resolveCalls++;
      if (resolveImpl) return resolveImpl(stream.resolveCalls);
      return { proxy_url: 'http://127.0.0.1:9/x?token=t' + stream.resolveCalls, kind };
    },
  };
  return stream;
}

test('HLS fatal while buffer plays: no overlay, clears on progress, clean budget reset', async () => {
  const { P, sandbox, overlay, fire, play } = loadPlayer();
  const hls = fakeHls(sandbox);
  const stream = iptvStream('hls');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing');
  assert.equal(play(4), 0);
  hls.errHandler(null, { fatal: true, type: 'networkError' });
  assert.deepEqual(overlay(), { spinner: false, stage: null, error: false },
    'no Reconnecting overlay over advancing frames');
  await sleep(20);
  assert.equal(hls.startLoad, 1, 'in-place retry still ran behind the buffer');
  // Recovery succeeds without playback ever stalling: no `playing`
  // refires, yet the overlay must stay off and the budget reset.
  assert.equal(play(70), 0, 'zero overlay ticks over 70 s of healthy progress');
  assert.equal(P._recoverInplace, 0, '15 s clean progress reset the budget');
  hls.errHandler(null, { fatal: true, type: 'networkError' });
  await sleep(20);
  assert.equal(hls.startLoad, 2, 'next drop is a fresh in-place retry, not an escalation');
  assert.equal(stream.resolveCalls, 1);
});

test('waiting paints Reconnecting only on real stall; playing clears immediately', async () => {
  const { P, sandbox, overlay, fire, play } = loadPlayer();
  const hls = fakeHls(sandbox);
  const stream = iptvStream('hls');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  hls.errHandler(null, { fatal: true, type: 'networkError' });
  assert.equal(overlay().stage, null);
  fire('waiting');
  assert.equal(overlay().stage, 'Reconnecting…', 'stall during recovery shows the stage');
  assert.equal(overlay().spinner, true);
  fire('playing');
  assert.deepEqual(overlay(), { spinner: false, stage: null, error: false },
    'first frame after reconnect clears the overlay');
  await sleep(20);
});

test('mpegts EOF with data still flowing: deferred switch is cancelled, stream untouched', async () => {
  const { P, sandbox, overlay, fire, play } = loadPlayer();
  const mt = fakeMpegts(sandbox);
  const stream = iptvStream('ts');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  mt.handlers.loading_complete();
  assert.deepEqual(overlay(), { spinner: false, stage: null, error: false });
  assert.ok(P._pendingRecovery, 'switch deferred while buffer plays');
  assert.equal(play(10, true), 0, 'data flowing: no overlay');
  assert.equal(P._pendingRecovery, null, 'deferred switch cancelled by data flow');
  assert.equal(stream.resolveCalls, 1, 'no re-resolve happened');
  assert.equal(mt.destroyed, 0, 'healthy stream never killed');
});

test('mpegts genuine EOF: switch at low buffer, recurring drops never reach error card', async () => {
  const { P, video, sandbox, overlay, fire, play } = loadPlayer();
  const mt = fakeMpegts(sandbox);
  const stream = iptvStream('ts');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  video._bufEnd = video.currentTime + 10;
  await P._loadStream(1);
  fire('playing');
  for (let drop = 1; drop <= 5; drop++) {
    assert.equal(play(20, true), 0, 'healthy play, drop ' + drop);
    const resolvesBefore = stream.resolveCalls;
    mt.handlers.loading_complete(); // upstream ends, buffer frozen from here
    assert.deepEqual(overlay(), { spinner: false, stage: null, error: false },
      'no overlay while the buffer is still playing, drop ' + drop);
    // Drain: overlay must stay off until the switch executes at low buffer.
    let guard = 0;
    while (stream.resolveCalls === resolvesBefore && guard++ < 10) {
      play(2, false);
      await sleep(15);
    }
    assert.equal(stream.resolveCalls, resolvesBefore + 1,
      're-resolve executed once buffer ran low, drop ' + drop);
    assert.equal(P._errorVisible, false, 'no error card, drop ' + drop);
    // New stream attaches on a fresh timeline and plays.
    video.currentTime = 100; video._bufEnd = 110;
    fire('playing');
    assert.deepEqual(overlay(), { spinner: false, stage: null, error: false });
  }
});

test('error card deferred while progressing; cancelled by clean progress; shown on stop', async () => {
  const { P, video, sandbox, overlay, fire, play, advance } = loadPlayer();
  fakeHls(sandbox);
  const stream = iptvStream('hls');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  P._showError();
  assert.deepEqual(overlay(), { spinner: false, stage: null, error: false },
    'error decision over advancing frames is deferred, not shown');
  assert.equal(play(20, true), 0);
  assert.equal(P._pendingRecovery, null, 'clean progress cancelled the error decision');
  assert.equal(P._errorVisible, false);
  // Again, but this time the buffer drains and progress stops.
  video._bufEnd = video.currentTime + 6;
  P._showError();
  assert.equal(P._errorVisible, false);
  play(6, false); // drain to the edge, still progressing
  assert.equal(P._errorVisible, false, 'still no card over the last frames');
  for (let i = 0; i < 4 && !P._errorVisible; i++) { advance(2000); P._watchdogTick(); }
  assert.equal(P._errorVisible, true, 'card surfaces once progress genuinely stops');
});

test('failed re-resolve never kills a stream still playing; error only after ladder + stop', async () => {
  const { P, video, sandbox, fire, play } = loadPlayer();
  const mt = fakeMpegts(sandbox);
  const stream = iptvStream('ts', (n) => {
    if (n === 1) return { proxy_url: 'u1', kind: 'ts' };
    throw new Error('panel refused');
  });
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  video._bufEnd = video.currentTime + 6;
  await P._loadStream(1);
  fire('playing'); play(4, true);
  mt.handlers.error('NetworkError', {});
  assert.equal(mt.destroyed, 0);
  // Drain the frozen buffer; each low-buffer execution pre-resolves,
  // fails, and must leave the playing stream untouched.
  for (let i = 0; i < 8 && !P._errorVisible; i++) {
    play(2, false);
    await sleep(20);
    assert.equal(mt.destroyed, 0, 'old engine never destroyed by a failed re-resolve');
  }
  assert.equal(P._errorVisible, true, 'error card after the full ladder and progress stop');
  assert.equal(stream.resolveCalls, 4, 'initial resolve + 3 capped re-resolve attempts');
});

test('watchdog: timeline reset and empty buffered ranges do not trip while advancing', () => {
  const a = loadPlayer();
  a.P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [iptvStream('ts')] };
  a.P.levels = [{ height: 720, bitrate: 1 }];
  a.video.currentTime = 3600; a.video._bufEnd = 3625;
  a.P._watchLastTime = 3600; a.P._watchLastBuf = 3625;
  a.P._watchPrevTime = 3600; a.P._watchPrevAt = a.now();
  a.P._watchLastAdvance = a.now();
  a.video.currentTime = 10; a.video._bufEnd = 35; // discontinuity reset
  assert.equal(a.play(40, true), 0);
  assert.equal(a.P._watchTrips, 0, 'no trips after timeline reset');
  assert.equal(a.P._recoverReresolve, 0);

  const b = loadPlayer();
  b.P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [iptvStream('ts')] };
  b.P.levels = [{ height: 720, bitrate: 1 }];
  b.video.currentTime = 500; b.video._bufEnd = 525; b.video._bufLen = 0;
  b.P._watchLastTime = 500; b.P._watchLastBuf = 525;
  b.P._watchPrevTime = 500; b.P._watchPrevAt = b.now();
  b.P._watchLastAdvance = b.now();
  for (let i = 0; i < 20; i++) { b.advance(2000); b.video.currentTime += 2; b.P._watchdogTick(); }
  assert.equal(b.P._watchTrips, 0, 'no trips with empty buffered ranges while advancing');
  assert.ok(b.P._lastProgressAt > 0, 'progress was observed');
});

test('in-place action cancelled when data flows again during backoff', async () => {
  const { P, video, sandbox, fire, play } = loadPlayer();
  const hls = fakeHls(sandbox);
  P._recoverBackoffMs = { inplace: [40, 40], reresolve: [5, 5, 5] };
  const stream = iptvStream('hls');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  hls.errHandler(null, { fatal: true, type: 'networkError' });
  video._bufEnd += 6; // segments flowing again on their own
  play(2, true);
  await sleep(70);
  assert.equal(hls.startLoad, 0, 'startLoad must not abort a recovered stream');
  assert.equal(P._recoverPhase, null);
});

test('failover deferred while buffer plays; cancelled by data flow; executes at low buffer', async () => {
  const { P, sandbox, overlay, fire, play } = loadPlayer();
  const hls = fakeHls(sandbox);
  const a = iptvStream('hls'); a.label = 'A';
  const b = iptvStream('hls'); b.label = 'B';
  P.ctx = { title: 't', isLive: true, streamIndex: 0, streams: [a, b] };
  await P._loadStream(1);
  fire('playing'); play(4);
  for (let i = 0; i < 2; i++) {
    hls.errHandler(null, { fatal: true, type: 'networkError' });
    await sleep(20);
  }
  assert.equal(hls.startLoad, 2);
  hls.errHandler(null, { fatal: true, type: 'networkError' }); // escalate
  assert.equal(P.ctx.streamIndex, 0, 'failover deferred while buffer plays');
  assert.deepEqual(overlay(), { spinner: false, stage: null, error: false });
  play(6, true); // data flows again
  assert.equal(P._pendingRecovery, null, 'failover cancelled by data flow');
  assert.equal(P.ctx.streamIndex, 0);
  hls.errHandler(null, { fatal: true, type: 'networkError' }); // escalate again
  assert.ok(P._pendingRecovery, 'failover deferred again');
  let guard = 0;
  while (P.ctx.streamIndex === 0 && guard++ < 20) { play(2, false); await sleep(10); }
  assert.equal(P.ctx.streamIndex, 1, 'failover executed at low buffer');
  assert.equal(b.resolveCalls, 1);
});

test('acted recovery with frozen frame escalates via watchdog backstop', async () => {
  const { P, sandbox, overlay, fire, play, advance } = loadPlayer();
  const hls = fakeHls(sandbox);
  const stream = iptvStream('hls');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  hls.errHandler(null, { fatal: true, type: 'networkError' });
  await sleep(20);
  assert.equal(hls.startLoad, 1);
  fire('waiting');
  assert.equal(overlay().stage, 'Reconnecting…');
  // Frame frozen at readyState 4, no further fatals: the backstop
  // escalates to re-resolve instead of spinning forever.
  for (let i = 0; i < 16 && stream.resolveCalls === 1; i++) {
    advance(2000); P._watchdogTick(); await sleep(10);
  }
  assert.equal(stream.resolveCalls, 2, 'backstop escalated to re-resolve');
  assert.equal(P._errorVisible, false);
});

test('manual load cancels a deferred recovery decision', async () => {
  const { P, sandbox, fire, play } = loadPlayer();
  const mt = fakeMpegts(sandbox);
  const stream = iptvStream('ts');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  mt.handlers.loading_complete();
  assert.ok(P._pendingRecovery);
  await P._loadStream(1); // user switch/retry path
  assert.equal(P._pendingRecovery, null, 'deferred decision dropped on manual load');
  fire('playing');
  assert.equal(play(10, true), 0);
  assert.equal(stream.resolveCalls, 1, 'stale deferred switch never executed');
});

test('EOF self-pause does not freeze a deferred recovery; user pause holds it', async () => {
  const { P, video, sandbox, fire, play } = loadPlayer();
  const mt = fakeMpegts(sandbox);
  const stream = iptvStream('ts');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(4);
  mt.handlers.loading_complete(); // EOF over a playing buffer: deferred
  assert.ok(P._pendingRecovery);
  // User pauses: the decision holds (no switch over a still frame).
  P._toggle();
  video.paused = true;
  P._watchdogTick();
  assert.ok(P._pendingRecovery, 'user pause holds the deferred switch');
  assert.equal(stream.resolveCalls, 1);
  // Resume, then the element pauses ITSELF at EOF as the buffer
  // drains (mpegts.js behaviour): the deferred switch must execute
  // instead of freezing silently with no overlay and no reconnect.
  P._toggle();
  video.paused = false;
  fire('play');
  play(2, false);
  video.paused = true; // engine/EOF pause, _userPaused stays false
  assert.equal(P._userPaused, false);
  P._watchdogTick();
  await sleep(30);
  assert.equal(P._pendingRecovery, null, 'deferred switch executed on EOF pause');
  assert.equal(stream.resolveCalls, 2, 're-resolve ran after EOF pause');
  assert.equal(P._errorVisible, false);
});

test('self-paused live stream with no pending decision escalates (consumed EOF)', async () => {
  const { P, video, sandbox, fire, play, advance } = loadPlayer();
  const mt = fakeMpegts(sandbox);
  const stream = iptvStream('ts');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(20);
  // EOF was consumed by an earlier decision that cancelled itself;
  // the element then pauses itself at the end of the dead buffer
  // (mpegts.js sets paused AND ended as the buffer drains).
  video.paused = true;
  video.ended = true;
  P._watchdogTick(); // grace starts
  advance(3000); P._watchdogTick();
  assert.equal(stream.resolveCalls, 1, 'grace period: no instant escalation');
  advance(3000); P._watchdogTick();
  await sleep(30);
  assert.equal(stream.resolveCalls, 2, 'self-pause backstop re-resolved');
  assert.equal(P._errorVisible, false);
});

test('user-paused live stream never escalates from the watchdog', async () => {
  const { P, video, sandbox, fire, play, advance } = loadPlayer();
  fakeMpegts(sandbox);
  const stream = iptvStream('ts');
  P.ctx = { title: 't', isLive: true, reconnect: true, streamIndex: 0, streams: [stream] };
  await P._loadStream(1);
  fire('playing'); play(20);
  P._toggle();
  video.paused = true;
  for (let i = 0; i < 5; i++) { advance(5000); P._watchdogTick(); }
  await sleep(30);
  assert.equal(stream.resolveCalls, 1, 'user pause is left alone');
  assert.equal(P._errorVisible, false);
});
