// VertexTV — multi-view tests (src/multiview.js).
// Run: node --test tests/multiview.test.js   (no deps)
//
// Loads the REAL src/multiview.js in a vm with a stub DOM + fake
// vendor engines (via window.__loadVendor, the same loader index.html
// provides) and drives tile management: open/add/replace-oldest,
// focus + single-audio, layout toggle + big-slot swap, keyboard,
// recovery-lite retry budget, ClearKey protection data, quality caps
// and teardown. Backoffs are shrunk via MultiView._backoffMs.
'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function makeEl(tag) {
  const el = {
    tagName: (tag || 'div').toUpperCase(),
    children: [], parentNode: null, hidden: false,
    textContent: '', innerHTML: '', className: '', dataset: {},
    style: {}, _listeners: {}, _attrs: {},
    classList: {
      _s: new Set(),
      add(c) { this._s.add(c); }, remove(c) { this._s.delete(c); },
      toggle(c, f) { if (f) this._s.add(c); else this._s.delete(c); },
      contains(c) { return this._s.has(c); },
    },
    appendChild(child) {
      if (child.parentNode) child.parentNode.removeChild(child);
      child.parentNode = el; el.children.push(child); return child;
    },
    insertBefore(child, ref) {
      if (child.parentNode) child.parentNode.removeChild(child);
      const i = el.children.indexOf(ref);
      child.parentNode = el;
      if (i === -1) el.children.push(child); else el.children.splice(i, 0, child);
      return child;
    },
    removeChild(child) {
      const i = el.children.indexOf(child);
      if (i !== -1) el.children.splice(i, 1);
      child.parentNode = null; return child;
    },
    remove() { if (el.parentNode) el.parentNode.removeChild(el); },
    addEventListener(type, fn) { (el._listeners[type] = el._listeners[type] || []).push(fn); },
    removeEventListener() {},
    setAttribute(k, v) { el._attrs[k] = v; },
    getAttribute(k) { return el._attrs[k] ?? null; },
    removeAttribute(k) { delete el._attrs[k]; if (k === 'src') el.src = ''; },
    fire(type, ev) {
      const e = Object.assign(
        { target: el, stopPropagation() {}, preventDefault() {} }, ev || {});
      (el._listeners[type] || []).slice().forEach((fn) => fn(e));
      return e;
    },
    // video-ish surface (harmless on non-video elements)
    muted: true, src: '', currentTime: 0, paused: false, ended: false,
    play() { el.playCalls = (el.playCalls || 0) + 1; el.paused = false; return Promise.resolve(); },
    pause() { el.paused = true; }, load() {}, canPlayType() { return ''; },
    requestFullscreen() { el.fsCalls = (el.fsCalls || 0) + 1; return Promise.resolve(); },
  };
  return el;
}

function loadMultiView(opts) {
  opts = opts || {};
  const els = {};
  ['multiview', 'multiviewGrid', 'multiviewLayoutBtn', 'multiviewClose', 'toast']
    .forEach((id) => { els[id] = makeEl('div'); });
  els.multiview.hidden = true;
  els.toast.classList.add('hidden');
  // Real index.html shape: toolbar (layout + close) and grid inside
  // #multiview, everything under <body> — multiview.js injects the
  // "Add more" button into the toolbar and the queue pill into body.
  els.toolbar = makeEl('div');
  els.toolbar.appendChild(els.multiviewLayoutBtn);
  els.toolbar.appendChild(els.multiviewClose);
  els.multiview.appendChild(els.toolbar);
  els.multiview.appendChild(els.multiviewGrid);
  els.body = makeEl('body');
  els.body.appendChild(els.multiview);
  const docListeners = {};
  const document = {
    body: els.body,
    fullscreenElement: null,
    exitFullscreen() { document.fullscreenElement = null; return Promise.resolve(); },
    getElementById: (id) => els[id] || null,
    createElement: (tag) => makeEl(tag),
    addEventListener(type, fn) { (docListeners[type] = docListeners[type] || []).push(fn); },
  };

  const hlsInstances = [];
  class FakeHls {
    constructor(config) {
      this.config = config; this._on = {}; this.destroyed = false;
      this.levels = [
        { bitrate: 800000, height: 360 },
        { bitrate: 2400000, height: 720 },
        { bitrate: 6000000, height: 1080 },
      ];
      this.currentLevel = 2;
      hlsInstances.push(this);
    }
    static isSupported() { return true; }
    loadSource(url) { this.url = url; }
    attachMedia(v) { this.video = v; }
    on(ev, fn) { this._on[ev] = fn; }
    emit(ev, data) { if (this._on[ev]) this._on[ev](ev, data); }
    destroy() { this.destroyed = true; }
  }
  FakeHls.Events = { MANIFEST_PARSED: 'manifest', ERROR: 'error' };

  const dashPlayers = [];
  const FakeDash = {
    supportsMediaSource: () => true,
    MediaPlayer: () => ({
      create() {
        const p = {
          _on: {}, protection: null, settings: null, resetDone: false,
          setProtectionData(d) { p.protection = d; },
          updateSettings(s) { p.settings = s; },
          initialize(v, url, auto) { p.video = v; p.url = url; p.auto = auto; },
          on(ev, fn) { p._on[ev] = fn; },
          emit(ev, data) { if (p._on[ev]) p._on[ev](data); },
          reset() { p.resetDone = true; },
        };
        dashPlayers.push(p);
        return p;
      },
    }),
  };
  FakeDash.MediaPlayer.events = {
    STREAM_INITIALIZED: 'init', ERROR: 'error', KEY_SYSTEM_SELECTED: 'keys',
  };

  const tsPlayers = [];
  const FakeMpegts = {
    isSupported: () => true,
    Events: { ERROR: 'error', LOADING_COMPLETE: 'complete' },
    createPlayer(cfg) {
      const p = {
        cfg, _on: {}, destroyed: false,
        attachMediaElement(v) { p.video = v; },
        load() {},
        on(ev, fn) { p._on[ev] = fn; },
        emit(ev, a, b) { if (p._on[ev]) p._on[ev](a, b); },
        destroy() { p.destroyed = true; },
      };
      tsPlayers.push(p);
      return p;
    },
  };

  const sandbox = {
    console, setTimeout, clearTimeout, setInterval, clearInterval,
    btoa: (s) => Buffer.from(s, 'binary').toString('base64'),
    navigator: { requestMediaKeySystemAccess: () => Promise.resolve({}) },
    document,
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  sandbox.__loadVendor = (kind) => Promise.resolve(
    { hls: FakeHls, dash: FakeDash, mpegts: FakeMpegts }[kind]);
  if (opts.vertexPlayer) sandbox.VertexPlayer = opts.vertexPlayer;
  vm.createContext(sandbox);
  vm.runInContext(
    fs.readFileSync(path.join(__dirname, '..', 'src', 'multiview.js'), 'utf8'),
    sandbox, { filename: 'multiview.js' });
  const MV = sandbox.MultiView;
  assert.ok(MV, 'multiview.js must expose window.MultiView');
  MV._backoffMs = [1, 1, 1];
  const key = (k, target) => (docListeners.keydown || []).forEach((fn) => fn({
    key: k, target: target || { tagName: 'BODY' },
    ctrlKey: false, metaKey: false, altKey: false, preventDefault() {},
  }));
  return { MV, els, document, hlsInstances, dashPlayers, tsPlayers, key };
}

const hlsItem = (title) => ({
  title, sub: 'Live',
  resolve: () => Promise.resolve({
    proxy_url: 'http://127.0.0.1:9/' + title + '.m3u8',
    title, stream_type: 'hls', kind: 'hls',
  }),
});
// Array.from: _state() arrays come from the vm realm, and
// deepStrictEqual rejects cross-realm prototypes.
const titles = (MV) => Array.from(MV._state().tiles, (t) => t.title);
const col = (MV, fn) => Array.from(MV._state().tiles, fn);
// Injected chrome: pill in <body> [main(label), clear], Add more in toolbar.
const pillOf = (els) => els.body.children.find((c) => String(c.className).includes('mv-pill'));
const pillLabel = (els) => pillOf(els).children[0].children[0].textContent;
const addMoreOf = (els) => els.toolbar.children.find((c) => String(c.className).includes('mv-add-more'));

test('open: tiles, focus audio, layout, HLS quality cap', async () => {
  const { MV, els, hlsInstances } = loadMultiView();
  assert.equal(MV.isOpen(), false);
  assert.equal(MV.open([hlsItem('A'), hlsItem('B')]), true);
  await sleep(10);
  assert.equal(MV.isOpen(), true);
  assert.equal(els.multiview.hidden, false);
  assert.deepEqual(titles(MV), ['A', 'B']);
  const st = MV._state();
  assert.equal(st.layout, '2x2');
  assert.deepEqual(col(MV, (t) => t.focused), [true, false]);
  assert.deepEqual(col(MV, (t) => t.muted), [false, true], 'only focused unmuted');
  assert.equal(els.multiviewGrid.style.gridTemplateRows, '1fr', '2 tiles side by side');
  assert.equal(els.multiviewLayoutBtn.textContent, '1+1', 'button names the target layout');
  assert.equal(hlsInstances.length, 2);
  assert.equal(hlsInstances[0].config.capLevelToPlayerSize, true);
  assert.equal(hlsInstances[0].config.startLevel, 0);
  hlsInstances.forEach((h) => h.emit('manifest'));
  assert.equal(hlsInstances[0].autoLevelCapping, 1, 'capped at 720p/2.5Mbps level');
  assert.equal(hlsInstances[0].nextLevel, 1, 'drops off the 1080p start level');
  MV.close();
});

test('open keeps first 4, rejects junk; add while closed opens', async () => {
  const { MV } = loadMultiView();
  assert.equal(MV.open([]), false);
  assert.equal(MV.add({ title: 'no resolve' }), false);
  assert.equal(MV.add(hlsItem('Solo')), true);
  await sleep(10);
  assert.equal(MV.isOpen(), true);
  assert.deepEqual(titles(MV), ['Solo']);
  MV.open(['A', 'B', 'C', 'D', 'E'].map(hlsItem));
  await sleep(10);
  assert.deepEqual(titles(MV), ['A', 'B', 'C', 'D']);
  MV.close();
});

test('5th tile replaces oldest non-focused, toasts, keeps audio', async () => {
  const { MV, els, hlsInstances, key } = loadMultiView();
  MV.open(['A', 'B', 'C', 'D'].map(hlsItem));
  await sleep(10);
  key('2'); // focus B — A is now the oldest non-focused
  assert.deepEqual(col(MV, (t) => t.focused), [false, true, false, false]);
  assert.equal(MV.add(hlsItem('E')), true);
  await sleep(10);
  assert.deepEqual(titles(MV), ['E', 'B', 'C', 'D'], 'E takes A slot');
  assert.deepEqual(col(MV, (t) => t.muted), [true, false, true, true]);
  assert.equal(hlsInstances[0].destroyed, true, 'evicted engine destroyed');
  assert.match(els.toast.textContent, /replaced “A”/);
  assert.equal(els.toast.classList.contains('hidden'), false);
  MV.close();
});

test('layout toggle, big-slot swap on dblclick, fullscreen in 2x2', async () => {
  const { MV, els } = loadMultiView();
  MV.open(['A', 'B', 'C', 'D'].map(hlsItem));
  await sleep(10);
  els.multiviewLayoutBtn.fire('click');
  assert.equal(MV._state().layout, '1p1');
  assert.equal(els.multiviewGrid.classList.contains('mv-layout-1p1'), true);
  assert.equal(els.multiviewGrid.style.gridTemplateRows, '1fr 1fr 1fr');
  assert.equal(els.multiviewGrid.children[0].style.gridRow, '1 / span 3');
  assert.equal(els.multiviewLayoutBtn.textContent, '2x2');
  els.multiviewGrid.children[2].fire('dblclick'); // C -> big slot
  assert.deepEqual(titles(MV), ['C', 'A', 'B', 'D']);
  assert.deepEqual(col(MV, (t) => t.focused), [true, false, false, false]);
  assert.equal(els.multiviewGrid.children[0].dataset.tileId,
    String(els.multiviewGrid.children[0].dataset.tileId));
  els.multiviewLayoutBtn.fire('click'); // back to 2x2
  const tileEl = els.multiviewGrid.children[1];
  tileEl.fire('dblclick');
  assert.equal(tileEl.fsCalls, 1, '2x2 dblclick fullscreens the tile');
  MV.close();
});

test('click focuses + unmutes; mute button semantics; M key', async () => {
  const { MV, els, key } = loadMultiView();
  MV.open([hlsItem('A'), hlsItem('B')]);
  await sleep(10);
  els.multiviewGrid.children[1].fire('click');
  assert.deepEqual(col(MV, (t) => t.muted), [true, false]);
  key('m');
  assert.deepEqual(col(MV, (t) => t.muted), [true, true], 'M mutes focused');
  assert.equal(MV._state().tiles[1].userMuted, true);
  // Mute button on the non-focused tile focuses it unmuted.
  const barA = els.multiviewGrid.children[0].children[2];
  barA.children[1].fire('click'); // [title, mute, expand, close]
  assert.deepEqual(col(MV, (t) => t.focused), [true, false]);
  assert.deepEqual(col(MV, (t) => t.muted), [false, true]);
  MV.close();
});

test('keyboard: 1-4, L, Esc; typing guard; inert when closed', async () => {
  const { MV, els, key, hlsInstances } = loadMultiView();
  key('Escape'); // closed: no-op, no throw
  MV.open(['A', 'B', 'C'].map(hlsItem));
  await sleep(10);
  key('3');
  assert.deepEqual(col(MV, (t) => t.focused), [false, false, true]);
  key('l');
  assert.equal(MV._state().layout, '1p1');
  key('Escape', { tagName: 'INPUT' });
  assert.equal(MV.isOpen(), true, 'Esc while typing must not close');
  key('1', { tagName: 'TEXTAREA' });
  assert.deepEqual(col(MV, (t) => t.focused), [false, false, true]);
  key('Escape');
  assert.equal(MV.isOpen(), false);
  assert.equal(els.multiview.hidden, true);
  assert.equal(els.multiviewGrid.children.length, 0);
  assert.ok(hlsInstances.every((h) => h.destroyed), 'close destroys every engine');
});

test('recovery-lite: 3 re-resolves then tile error; manual retry recovers', async () => {
  const { MV, els } = loadMultiView();
  let calls = 0;
  let failMode = true;
  const item = {
    title: 'Flaky', sub: '',
    resolve: () => {
      calls++;
      return failMode
        ? Promise.reject(new Error('upstream https://secret.example/x gone'))
        : Promise.resolve({ proxy_url: 'http://127.0.0.1:9/a.m3u8', kind: 'hls' });
    },
  };
  MV.open([item, hlsItem('Steady')]);
  await sleep(60);
  assert.equal(calls, 4, 'initial + 3 retries');
  const st = MV._state();
  assert.equal(st.tiles[0].status, 'error');
  assert.equal(st.tiles[1].status, 'loading', 'other tile untouched (no global overlay)');
  const statusEl = els.multiviewGrid.children[0].children[1];
  assert.equal(statusEl.children[2].style.display, 'inline-flex', 'retry button shown');
  assert.doesNotMatch(statusEl.children[1].textContent, /secret\.example/, 'URLs stripped');
  failMode = false;
  statusEl.children[2].fire('click'); // Retry
  await sleep(20);
  assert.equal(calls, 5);
  assert.equal(MV._state().tiles[0].status, 'loading');
  MV.close();
});

test('fatal HLS error before first frame re-resolves', async () => {
  const { MV, hlsInstances } = loadMultiView();
  let calls = 0;
  MV.open([{
    title: 'A', sub: '',
    resolve: () => { calls++; return Promise.resolve({ proxy_url: 'u', kind: 'hls' }); },
  }]);
  await sleep(10);
  hlsInstances[0].emit('error', { fatal: false });
  await sleep(10);
  assert.equal(calls, 1, 'non-fatal errors ignored');
  hlsInstances[0].emit('error', { fatal: true });
  await sleep(20);
  assert.equal(calls, 2, 'fatal error triggers re-resolve');
  assert.equal(hlsInstances[0].destroyed, true);
  assert.equal(hlsInstances.length, 2, 'fresh engine attached');
  MV.close();
});

test('ClearKey DASH: protection data + bitrate cap; Widevine is non-retryable', async () => {
  const { MV, dashPlayers } = loadMultiView();
  const kid = '00112233445566778899aabbccddeeff';
  const keyHex = 'ffeeddccbbaa99887766554433221100';
  MV.open([{
    title: 'Match', sub: 'ESPN',
    resolve: () => Promise.resolve({
      proxy_url: 'http://127.0.0.1:9/m.mpd', kind: 'dash', stream_type: 'dash',
      drm: { scheme: 'clearkey', keys: [{ kid, key: keyHex }] },
    }),
  }]);
  await sleep(10);
  assert.equal(dashPlayers.length, 1);
  const b64url = (hex) => Buffer.from(hex, 'hex').toString('base64')
    .replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  assert.deepEqual(JSON.parse(JSON.stringify(dashPlayers[0].protection)), {
    'org.w3.clearkey': { clearkeys: { [b64url(kid)]: b64url(keyHex) }, priority: 0 },
  });
  assert.equal(dashPlayers[0].settings.streaming.abr.maxBitrate.video, 2500);
  MV.close();
  assert.equal(dashPlayers[0].resetDone, true);

  let calls = 0;
  MV.open([{
    title: 'WV', sub: '',
    resolve: () => {
      calls++;
      return Promise.resolve({
        proxy_url: 'u', kind: 'dash',
        drm: { scheme: 'widevine', keys: [] },
      });
    },
  }]);
  await sleep(30);
  assert.equal(calls, 1, 'DRM dead end does not burn the retry budget');
  assert.equal(MV._state().tiles[0].status, 'error');
  MV.close();
});

test('ts and mp4 tiles attach; close-tile button; last tile closes view', async () => {
  const { MV, els, tsPlayers } = loadMultiView();
  MV.open([
    { title: 'TS', sub: '', resolve: () => Promise.resolve({ proxy_url: 'u.ts', kind: 'ts' }) },
    { title: 'MP4', sub: '', resolve: () => Promise.resolve({ proxy_url: 'u.mp4', kind: 'mp4' }) },
  ]);
  await sleep(10);
  assert.equal(tsPlayers.length, 1);
  assert.equal(tsPlayers[0].cfg.type, 'mpegts');
  assert.equal(tsPlayers[0].cfg.isLive, true);
  const mp4Video = els.multiviewGrid.children[1].children[0];
  assert.equal(mp4Video.src, 'u.mp4');
  // Close focused tile (TS): focus moves to MP4, ts engine destroyed.
  els.multiviewGrid.children[0].children[2].children[3].fire('click');
  assert.deepEqual(titles(MV), ['MP4']);
  assert.equal(tsPlayers[0].destroyed, true);
  assert.deepEqual(col(MV, (t) => t.muted), [false]);
  // Close the last tile: whole multi-view closes.
  els.multiviewGrid.children[0].children[2].children[3].fire('click');
  assert.equal(MV.isOpen(), false);
  assert.equal(els.multiview.hidden, true);
});

test('defensively closes the main player (full or mini) on open/add', async () => {
  let closes = 0;
  const vp = { mini: false, isPlayerOpen: () => true, close: () => { closes++; } };
  const a = loadMultiView({ vertexPlayer: vp });
  a.MV.open([hlsItem('A')]);
  await sleep(10);
  assert.equal(closes, 1);
  a.MV.close();

  const vp2 = { mini: true, isPlayerOpen: () => false, close: () => { closes++; } };
  const b = loadMultiView({ vertexPlayer: vp2 });
  b.MV.add(hlsItem('B'));
  await sleep(10);
  assert.equal(closes, 2, 'mini player also closed');
  b.MV.close();

  const vp3 = { mini: false, isPlayerOpen: () => false, close: () => { closes++; } };
  const c = loadMultiView({ vertexPlayer: vp3 });
  c.MV.open([hlsItem('C')]);
  await sleep(10);
  assert.equal(closes, 2, 'closed player left alone');
  c.MV.close();
});

test('queue: card adds queue without opening; pill opens the set; cap 4 toasts', async () => {
  const { MV, els } = loadMultiView();
  assert.equal(MV.add(hlsItem('A'), { queue: true }), true);
  assert.equal(MV.add(hlsItem('B'), { queue: true }), true);
  await sleep(10);
  assert.equal(MV.isOpen(), false, 'queueing must not open the overlay');
  assert.equal(els.multiview.hidden, true);
  assert.deepEqual(titles(MV), [], 'no tiles until the pill is tapped');
  assert.equal(MV.queueCount(), 2);
  assert.equal(MV.pendingCount(), 2);
  assert.equal(MV._state().pillVisible, true);
  assert.equal(pillLabel(els), 'Multi-view (2)');
  // Cap: tiles + queued <= 4; the 5th queue attempt toasts, no eviction.
  assert.equal(MV.add(hlsItem('C'), { queue: true }), true);
  assert.equal(MV.add(hlsItem('D'), { queue: true }), true);
  assert.equal(MV.add(hlsItem('E'), { queue: true }), false);
  assert.equal(MV.queueCount(), 4);
  assert.match(els.toast.textContent, /Multi-view is full \(4 streams\)/);
  assert.equal(pillLabel(els), 'Multi-view (4)');
  // Pill tap opens everything queued and clears the queue.
  pillOf(els).children[0].fire('click');
  await sleep(10);
  assert.equal(MV.isOpen(), true);
  assert.deepEqual(titles(MV), ['A', 'B', 'C', 'D']);
  assert.equal(MV.queueCount(), 0, 'queue clears on open');
  assert.equal(MV._state().pillVisible, false, 'pill hides while overlay is up');
  MV.close();
  assert.equal(MV._state().pillVisible, false);
});

test('pill x clears the queue; close()/open() also drop a pending queue', async () => {
  const { MV, els } = loadMultiView();
  MV.add(hlsItem('A'), { queue: true });
  MV.add(hlsItem('B'), { queue: true });
  pillOf(els).children[1].fire('click'); // small x
  assert.equal(MV.queueCount(), 0);
  assert.equal(MV._state().pillVisible, false);
  assert.equal(MV.isOpen(), false);
  assert.match(els.toast.textContent, /queue cleared/);
  // close() with only a queue pending dismisses the pill too.
  MV.add(hlsItem('A'), { queue: true });
  assert.equal(MV.close(), true);
  assert.equal(MV.queueCount(), 0);
  assert.equal(MV._state().pillVisible, false);
  // Explicit open supersedes the queue.
  MV.add(hlsItem('A'), { queue: true });
  MV.open([hlsItem('Z')]);
  await sleep(10);
  assert.deepEqual(titles(MV), ['Z']);
  assert.equal(MV.queueCount(), 0);
  MV.close();
});

test('Add more minimizes without destroying tiles; queue more; pill resumes', async () => {
  const { MV, els, hlsInstances } = loadMultiView();
  MV.open([hlsItem('A'), hlsItem('B')]);
  await sleep(10);
  const addMore = addMoreOf(els);
  assert.ok(addMore, 'Add more button injected into the toolbar');
  assert.equal(els.toolbar.children[0], addMore, 'sits before layout/close');
  addMore.fire('click');
  assert.equal(MV.isOpen(), false, 'minimized is not open (list owns Back/keys)');
  assert.equal(MV._state().minimized, true);
  assert.equal(els.multiview.hidden, true, 'hidden overlay cannot block list clicks');
  assert.deepEqual(titles(MV), ['A', 'B'], 'tiles kept');
  assert.ok(hlsInstances.every((h) => !h.destroyed), 'engines kept');
  assert.deepEqual(col(MV, (t) => t.paused), [true, true], 'hidden tiles pause');
  assert.deepEqual(col(MV, (t) => t.muted), [true, true], 'hidden tiles mute');
  assert.equal(pillLabel(els), 'Multi-view (2)');
  // Queue one more from the list; pill counts tiles + queued.
  assert.equal(MV.add(hlsItem('C'), { queue: true }), true);
  assert.equal(pillLabel(els), 'Multi-view (3)');
  assert.deepEqual(titles(MV), ['A', 'B'], 'still not a tile until reopen');
  // Reopen: queued becomes a tile, kept tiles resume, focus audio back.
  pillOf(els).children[0].fire('click');
  await sleep(10);
  assert.equal(MV.isOpen(), true);
  assert.equal(MV._state().minimized, false);
  assert.deepEqual(titles(MV), ['A', 'B', 'C']);
  assert.equal(MV.queueCount(), 0);
  assert.deepEqual(col(MV, (t) => t.paused), [false, false, true],
    'kept tiles resume at once; the new tile waits for its manifest');
  hlsInstances[2].emit('manifest');
  assert.deepEqual(col(MV, (t) => t.paused), [false, false, false], 'new tile plays');
  assert.deepEqual(col(MV, (t) => t.muted), [false, true, true], 'only focused unmuted');
  assert.equal(MV._state().pillVisible, false);
  MV.close();
});

test('pill x two-stage: queued first, then minimized session; cap counts tiles', async () => {
  const { MV, els } = loadMultiView();
  MV.open(['A', 'B', 'C'].map(hlsItem));
  await sleep(10);
  assert.equal(MV.minimize(), true);
  assert.equal(MV.add(hlsItem('D'), { queue: true }), true, '3 tiles + 1 queued fits');
  assert.equal(MV.add(hlsItem('E'), { queue: true }), false, 'cap counts kept tiles');
  assert.equal(pillLabel(els), 'Multi-view (4)');
  pillOf(els).children[1].fire('click'); // x: queue only
  assert.equal(MV.queueCount(), 0);
  assert.deepEqual(titles(MV), ['A', 'B', 'C'], 'tiles survive queue clear');
  assert.equal(pillLabel(els), 'Multi-view (3)');
  pillOf(els).children[1].fire('click'); // x again: close session
  assert.deepEqual(titles(MV), []);
  assert.equal(MV._state().minimized, false);
  assert.equal(MV._state().pillVisible, false);
});

test('direct add compat: opens queued set plus item; queue-while-visible adds tile', async () => {
  const { MV } = loadMultiView();
  MV.add(hlsItem('A'), { queue: true });
  assert.equal(MV.add(hlsItem('B')), true, 'default add unchanged (no options)');
  await sleep(10);
  assert.equal(MV.isOpen(), true);
  assert.deepEqual(titles(MV), ['A', 'B'], 'queued item not dropped');
  assert.equal(MV.queueCount(), 0);
  // Queueing while the overlay is up adds directly — nothing to queue for.
  assert.equal(MV.add(hlsItem('C'), { queue: true }), true);
  await sleep(10);
  assert.deepEqual(titles(MV), ['A', 'B', 'C']);
  assert.equal(MV.queueCount(), 0);
  // Direct add while minimized restores the session and adds.
  assert.equal(MV.minimize(), true);
  assert.equal(MV.add(hlsItem('D')), true);
  await sleep(10);
  assert.equal(MV.isOpen(), true);
  assert.deepEqual(titles(MV), ['A', 'B', 'C', 'D']);
  MV.close();
});
