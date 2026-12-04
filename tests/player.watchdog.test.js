// Krira TV Desktop — watchdog ladder regression test (v0.3.2 buffering).
// Run: node --test tests/player.watchdog.test.js   (no deps, no package.json)
//
// Loads the REAL src/player.js in a vm with a stub DOM + a fake <video>
// and drives P._watchdogTick() through a frozen stream. Pins the ladder
// measured on the throttled single-variant HLS fixture (see
// BUFFERING-DIAGNOSIS.md addendum, v0.3.2):
//   trip 1 = drop one level (Auto: autoLevelCapping), NO seek, NO
//   loader restart (hls.startLoad() aborts the in-flight fragment)
//   trip 2 = re-sync to the live edge
//   trip 3 = failover to the next server (only then the error overlay)
// and that every trip re-arms the pre-play stall timer with a fresh 20 s
// window, so the timer cannot fire mid-recovery and discard it.
'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function makeEl() {
  const listeners = {};
  return {
    hidden: false, textContent: '', value: '', dataset: {},
    classList: { add() {}, remove() {}, toggle() {}, contains() { return false; } },
    style: {}, querySelector() { return makeEl(); },
    addEventListener(type, fn) { (listeners[type] = listeners[type] || []).push(fn); },
    removeEventListener() {}, setAttribute() {}, getAttribute() { return null; },
    offsetWidth: 0, clientRect: null,
    getBoundingClientRect() { return { width: 640, height: 360 }; },
    play() { return Promise.resolve(); }, pause() {}, load() {},
  };
}

function loadPlayer() {
  let nowMs = 0;
  const video = makeEl();
  video.currentTime = 100;
  video._bufEnd = 100; // buffered.end — the test moves it
  video.buffered = { length: 1, start: () => video.currentTime, end: () => video._bufEnd };
  video._seekEnd = video.currentTime + 28;
  video.seekable = { length: 1, start: () => 0, end: () => video._seekEnd };
  video.readyState = 2; video.paused = false; video.ended = false;
  video.playbackRate = 1; video.muted = true; video.volume = 1; video.duration = NaN;
  const els = {};
  const docEl = { dataset: {} };
  const sandbox = {
    console,
    setTimeout, clearTimeout, setInterval, clearInterval,
    addEventListener() {}, removeEventListener() {},
    performance: { now: () => nowMs },
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
    navigator: {},
    document: {
      documentElement: docEl,
      body: makeEl(),
      fullscreenElement: null,
      hidden: false,
      getElementById: (id) => {
        if (id === 'video') return video;
        if (!els[id]) els[id] = makeEl();
        return els[id];
      },
      addEventListener() {}, removeEventListener() {},
      querySelector() { return makeEl(); },
      exitFullscreen: undefined,
    },
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(fs.readFileSync(path.join(__dirname, '..', 'src', 'player.js'), 'utf8'), sandbox, { filename: 'player.js' });
  const P = sandbox.KriraPlayer;
  assert.ok(P, 'player.js must expose window.KriraPlayer');
  // Spies over the recovery actions (the real ones touch engines/DOM).
  const calls = { toast: [], startLoad: 0, resync: 0, armTimer: [], loadStream: [], error: 0, renderMenu: 0 };
  P._toast = (m) => calls.toast.push(m);
  P._renderMenu = () => calls.renderMenu++;
  P._armStallTimer = (ms) => calls.armTimer.push(ms);
  P._loadStream = (gen) => calls.loadStream.push(gen);
  P._showError = () => calls.error++;
  P._resyncLive = () => { calls.resync++; };
  // Fresh open state, without going through P.open (no engines involved).
  P.ctx = { title: 't', sub: '', isLive: true, streamIndex: 0,
    streams: [{ label: 'A', available: true }, { label: 'B', available: true }] };
  P._failoverTried = new Set();
  P._gen = 1;
  P._watchTrips = 0;
  P._autoCapAt = 0; P._autoCapLevel = -1;
  P.qualityPick = null; // Auto
  P.levels = [
    { height: 360, bitrate: 560000 },
    { height: 480, bitrate: 1300000 },
    { height: 720, bitrate: 4200000 },
  ];
  P.hls = { currentLevel: 2, autoLevelCapping: -1, bandwidthEstimate: 6000000,
    startLoad() { calls.startLoad++; } };
  P.dash = null;
  return { P, video, calls, advance: (ms) => { nowMs += ms; } };
}

function freeze(P, video) {
  // currentTime + buffered.end both frozen, readyState playable.
  P._watchLastTime = video.currentTime;
  P._watchLastBuf = video._bufEnd;
  P._watchLastAdvance = 0; // performance.now() starts at 0 in the sandbox
}

test('trip 1 caps Auto ABR one level — no seek, no loader restart, no failover', () => {
  const { P, video, calls, advance } = loadPlayer();
  freeze(P, video);
  advance(10001);
  P._watchdogTick();
  assert.equal(P._watchTrips, 1);
  assert.equal(calls.startLoad, 0, 'trip 1 must NOT restart the loader: startLoad aborts the in-flight fragment');
  assert.equal(calls.resync, 0, 'trip 1 must NOT re-sync (that discards the in-flight fragment)');
  assert.equal(calls.loadStream.length, 0, 'trip 1 must NOT fail over');
  assert.equal(P.hls.autoLevelCapping, 1, 'Auto ABR capped one rung below the starving level (720p -> 480p)');
  assert.match(calls.toast.join(' '), /480p/, 'trip 1 toasts the drop');
  assert.deepEqual(calls.armTimer, [20000], 'trip 1 re-arms the stall timer with a fresh 20 s window');
});

test('trip 2 re-syncs only when drifted far behind the live edge', () => {
  const { P, video, calls, advance } = loadPlayer();
  freeze(P, video);
  advance(10001); P._watchdogTick(); // trip 1
  // Near the edge (drift 28 s): trip 2 must NOT seek — hls.js already
  // nudges toward the edge itself, and a seek would discard the buffer.
  video._seekEnd = video.currentTime + 28;
  advance(10001); P._watchdogTick(); // trip 2
  assert.equal(P._watchTrips, 2);
  assert.equal(calls.resync, 0, 'trip 2 must not re-sync when already near the live edge');
  assert.deepEqual(calls.armTimer, [20000, 20000], 'trip 2 still re-arms the timer');
  advance(10001); P._watchdogTick(); // trip 3: failover stays on schedule
  assert.equal(P.ctx.streamIndex, 1);

  // Drifted far behind (drift 45 s): trip 2 DOES re-sync.
  const second = loadPlayer();
  freeze(second.P, second.video);
  second.advance(10001); second.P._watchdogTick();
  second.video._seekEnd = second.video.currentTime + 45;
  second.advance(10001); second.P._watchdogTick();
  assert.equal(second.calls.resync, 1, 'trip 2 re-syncs when drifted > 30 s behind the edge');
});

test('trip 2 re-syncs, trip 3 fails over to the next server', () => {
  const { P, video, calls, advance } = loadPlayer();
  freeze(P, video);
  advance(10001); P._watchdogTick(); // trip 1
  video._seekEnd = video.currentTime + 45; // drifted: resync applies
  advance(10001); P._watchdogTick(); // trip 2
  assert.equal(P._watchTrips, 2);
  assert.equal(calls.resync, 1, 'trip 2 re-syncs to the live edge');
  assert.equal(calls.loadStream.length, 0, 'trip 2 must NOT fail over yet');
  assert.deepEqual(calls.armTimer, [20000, 20000], 'trip 2 re-arms the timer again');
  advance(10001); P._watchdogTick(); // trip 3
  assert.equal(P.ctx.streamIndex, 1, 'trip 3 fails over to server B');
  assert.equal(calls.loadStream.length, 1);
  assert.equal(P._watchTrips, 0, 'trip count resets on failover');
  assert.equal(calls.error, 0);
});

test('error overlay only when every server has been tried', () => {
  const { P, video, calls, advance } = loadPlayer();
  P.ctx.streams = [{ label: 'A', available: true }];
  freeze(P, video);
  advance(10001); P._watchdogTick();
  advance(10001); P._watchdogTick();
  advance(10001); P._watchdogTick();
  assert.equal(calls.error, 1, 'single-server stream shows the error on trip 3');
  assert.equal(calls.loadStream.length, 0);
});

test('single-variant streams: trip 1 cannot drop a level, still re-arms the timer', () => {
  const { P, video, calls, advance } = loadPlayer();
  P.levels = [{ height: 720, bitrate: 4200000 }];
  P.hls.currentLevel = 0;
  freeze(P, video);
  advance(10001); P._watchdogTick();
  assert.equal(P.hls.autoLevelCapping, -1, 'nothing to cap to on a single-variant stream');
  assert.equal(calls.startLoad, 0, 'trip 1 must not restart the loader even with nothing to drop');
  assert.match(calls.toast.join(' '), /Buffering/, 'trip 1 still toasts while starved');
  assert.deepEqual(calls.armTimer, [20000]);
});

test('a stall nudge to an unbuffered position does NOT reset the watchdog clock', () => {
  const { P, video, calls, advance } = loadPlayer();
  freeze(P, video); // ct 100, bufEnd 100, clock at 0
  advance(5000);
  P._watchdogTick(); // 5 s frozen: no trip yet
  assert.equal(P._watchTrips, 0);
  // hls.js nudges the playhead forward past the buffered end (measured:
  // 108 -> 124 -> 136 s with no frame rendered). That jump is not progress.
  video.currentTime = 124.1;
  advance(5001); // 10.001 s since the last real advance
  P._watchdogTick();
  assert.equal(P._watchTrips, 1, 'the nudge must not count as playback progress');
  assert.equal(calls.resync, 0);
});

test('readyState < 2 mid-play trips the ladder after 20 s; startup does not', () => {
  const { P, video, calls, advance } = loadPlayer();
  P._diag = { tOpen: 0, tManifest: 500, tFirstFrame: 1000 }; // mid-play
  video.readyState = 1;
  advance(10000); P._watchdogTick();
  assert.equal(P._watchTrips, 0, 'no trip in the first 10 s below readyState 2');
  advance(10001); P._watchdogTick();
  assert.equal(P._watchTrips, 0, 'no trip before 20 s below readyState 2');
  advance(10000); P._watchdogTick();
  assert.equal(P._watchTrips, 1, 'mid-play readyState < 2 for > 20 s trips the ladder');
  assert.deepEqual(calls.armTimer, [20000]);

  // Startup (no first frame yet) stays the pre-play stall timer's job.
  const second = loadPlayer();
  second.P._diag = { tOpen: 0, tManifest: 0, tFirstFrame: 0 };
  second.video.readyState = 1;
  second.advance(30000); second.P._watchdogTick();
  assert.equal(second.P._watchTrips, 0, 'startup readyState < 2 must not trip the watchdog');
  assert.equal(second.calls.armTimer.length, 0);
});

test('Auto cap lifts after 90 s of healthy buffer', () => {
  const { P, video, calls, advance } = loadPlayer();
  freeze(P, video);
  advance(10001); P._watchdogTick(); // trip 1 sets the cap
  assert.equal(P.hls.autoLevelCapping, 1);
  const cappedAt = P._autoCapAt;
  assert.ok(cappedAt > 0);
  // Stream recovers: buffer grows 12 s ahead and stays there.
  video._bufEnd = video.currentTime + 12;
  advance(89000);
  P._watchdogTick(); // advance seen, but cap is only 89 s old
  assert.equal(P.hls.autoLevelCapping, 1, 'cap must NOT lift before 90 s');
  video.currentTime += 5; video._bufEnd += 5; // keep advancing
  advance(2000);
  P._watchdogTick();
  assert.equal(P.hls.autoLevelCapping, -1, 'cap lifts once healthy for 90 s');
  assert.equal(P._autoCapAt, 0);
});
