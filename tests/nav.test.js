// VertexTV — back/forward navigation regression tests (app pass 1).
// Run: node --test tests/nav.test.js   (no deps)
//
// Loads the REAL src/app.js in a vm with a stub DOM + stub player
// (mock invoke answers the feeds) and drives the diagnosis sequences:
//   S1 tab back/forward
//   S2 IPTV sub-view (list -> browse) back/forward with ui restore
//   S3 player close while current steps back AND applies below;
//      Forward re-opens
//   S4 mini browsing: Forward from player enters mini, Back exits
//      mini with no reload, mini restore moves the pointer without
//      truncating Forward
//   S5 filter/search/scroll snapshot restore
//   S6 identical-place collapse + 50-entry cap
//   S7 Forward re-open keeps captured server index + playlistId
//   S8 Alt+arrows / mouse side buttons / transient layer first
'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

class El {
  constructor(tag) {
    this.tagName = String(tag || 'div').toUpperCase();
    this.children = [];
    this.dataset = {};
    this.style = {};
    this.classList = {
      _s: new Set(),
      add: (...c) => c.forEach((x) => this.classList._s.add(x)),
      remove: (...c) => c.forEach((x) => this.classList._s.delete(x)),
      toggle: (c, f) => {
        if (f === undefined) f = !this.classList._s.has(c);
        if (f) this.classList._s.add(c); else this.classList._s.delete(c);
        return f;
      },
      contains: (c) => this.classList._s.has(c),
    };
    this._listeners = {};
    this._qs = {};
    this.textContent = '';
    this.value = '';
    this.checked = false;
    this.disabled = false;
    this.hidden = false;
    this.scrollTop = 0;
    this.offsetWidth = 0;
    this.files = [];
    this.options = [];
    this.firstChild = null;
    this._innerHTML = '';
  }
  set innerHTML(v) { this._innerHTML = v; if (!v) this.children = []; }
  get innerHTML() { return this._innerHTML; }
  set className(v) {
    this.classList._s = new Set(String(v).split(/\s+/).filter(Boolean));
  }
  get className() { return [...this.classList._s].join(' '); }
  appendChild(child) {
    if (child && child._isFragment) {
      child.children.forEach((c) => this.children.push(c));
      child.children = [];
    } else if (child) {
      this.children.push(child);
    }
    this.firstChild = this.children[0] || null;
    return child;
  }
  insertBefore(child, _ref) { return this.appendChild(child); }
  addEventListener(type, fn) {
    (this._listeners[type] = this._listeners[type] || []).push(fn);
  }
  removeEventListener() {}
  dispatch(type, ev) {
    (this._listeners[type] || []).forEach((fn) => fn(ev || {}));
  }
  setAttribute(k, v) { this['_attr_' + k] = v; }
  getAttribute(k) { return this['_attr_' + k] || null; }
  removeAttribute() {}
  querySelector(sel) {
    if (!this._qs[sel]) this._qs[sel] = new El('span');
    return this._qs[sel];
  }
  querySelectorAll() { return []; }
  closest() { return null; }
  focus() {}
  blur() {}
  select() {}
  getBoundingClientRect() { return { top: 0, bottom: 100, width: 100, height: 100 }; }
  scrollIntoView() {}
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function loadApp() {
  const byId = {};
  const mainScroll = new El('div');
  const windowListeners = {};
  const unrefTimeout = (fn, ms, ...a) => { const t = setTimeout(fn, ms, ...a); t.unref(); return t; };
  const unrefInterval = (fn, ms, ...a) => { const t = setInterval(fn, ms, ...a); t.unref(); return t; };
  const player = {
    ctx: null, mini: false, menuOpen: false, openCount: 0, _open: false,
    open(ctx) { this.ctx = { ...ctx }; this._open = true; this.mini = false; this.openCount++; },
    close() {
      if (!this._open) return;
      this._open = false; this.mini = false;
      if (this.onClose) this.onClose();
    },
    isPlayerOpen() { return this._open && !this.mini; },
    _enterMini() { this.mini = true; },
    _exitMini() { this.mini = false; },
    closeMenu() { this.menuOpen = false; },
    setQualityPref() {},
    resortStreams() {},
  };
  const storage = new Map();
  const sandbox = {
    console,
    setTimeout: unrefTimeout, clearTimeout,
    setInterval: unrefInterval, clearInterval,
    requestAnimationFrame: (fn) => unrefTimeout(fn, 0),
    performance: { now: () => Date.now() },
    URLSearchParams,
    location: { search: '' },
    localStorage: {
      getItem: (k) => (storage.has(k) ? storage.get(k) : null),
      setItem: (k, v) => storage.set(k, String(v)),
      removeItem: (k) => storage.delete(k),
    },
    navigator: {},
    innerHeight: 800,
    VertexPlayer: player,
    MultiView: { add: () => false, isOpen: () => false, close() {} },
    Updater: { check: () => Promise.resolve(null), init() {} },
    addEventListener(type, fn) {
      (windowListeners[type] = windowListeners[type] || []).push(fn);
    },
    removeEventListener() {},
    document: {
      documentElement: { dataset: { theme: 'dark' } },
      body: new El('body'),
      hidden: false,
      fullscreenElement: null,
      getElementById(id) {
        if (!byId[id]) byId[id] = new El('div');
        return byId[id];
      },
      createElement: (tag) => new El(tag),
      createDocumentFragment() {
        const f = new El('fragment');
        f._isFragment = true;
        return f;
      },
      querySelector(sel) {
        if (sel === '.app-main') return mainScroll;
        return new El('div');
      },
      querySelectorAll() { return []; },
      addEventListener() {},
      removeEventListener() {},
    },
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(
    fs.readFileSync(path.join(__dirname, '..', 'src', 'app.js'), 'utf8'),
    sandbox, { filename: 'app.js' });
  const nav = sandbox.VertexNav;
  assert.ok(nav, 'app.js must expose window.VertexNav');
  // index.html ships the search dropdown hidden.
  if (byId.globalSearchResults) byId.globalSearchResults.classList.add('hidden');
  return { sandbox, nav, player, byId, mainScroll, windowListeners };
}

// Spread into a test-realm array (vm arrays fail deepStrictEqual).
const kinds = (nav) => [...nav.stack()].map((e) => (e.kind === 'player' ? 'player' : e.tab + (e.sub ? '/' + e.sub : '')));

test('S1 tab back/forward', async () => {
  const { nav } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  nav.goTab('highlights');
  assert.deepEqual(kinds(nav), ['home', 'channels', 'highlights']);
  assert.equal(nav.state.tab, 'highlights');
  nav.goBack();
  assert.equal(nav.state.tab, 'channels');
  nav.goBack();
  assert.equal(nav.state.tab, 'home');
  nav.goForward();
  assert.equal(nav.state.tab, 'channels');
  assert.equal(nav.index(), 1);
});

test('S2 IPTV browse is a place: back to list, forward restores ui', async () => {
  const { nav, sandbox } = loadApp();
  await sleep(10);
  nav.goTab('iptv');
  await sleep(10); // playlist list load (mock)
  assert.equal(nav.state.iptv.sub, 'list');
  // Open the mock playlist through the same path a row click takes:
  // pushNav a browse entry via the exposed driver is not enough —
  // use the app's own openIptvBrowse through a fresh vm eval.
  vm.runInContext("openIptvBrowse('mock-pl')", sandbox);
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'browse');
  assert.equal(nav.state.iptv.browse.playlist.id, 'mock-pl');
  // User filters inside the browse, then goes Back.
  nav.state.iptv.query = 'News';
  nav.state.iptv.openGroup = 'News';
  nav.goBack();
  assert.equal(nav.state.tab, 'iptv');
  assert.equal(nav.state.iptv.sub, 'list');
  nav.goForward();
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'browse');
  assert.equal(nav.state.iptv.query, 'News');
  assert.equal(nav.state.iptv.openGroup, 'News');
  // Clicking the IPTV tab while browsing goes to the list place.
  nav.goTab('iptv');
  assert.equal(nav.state.iptv.sub, 'list');
  nav.goBack();
  assert.equal(nav.state.iptv.sub, 'browse');
});

test('S3 player close while current applies the view below; Forward re-opens', async () => {
  const { nav, player, sandbox } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  await sleep(10);
  vm.runInContext(
    "playStreams('Chan', 'Sports', true, [{ label: 'HD', resolve: () => Promise.resolve({}) }], 0, { key: 'ch:c1' })",
    sandbox);
  assert.equal(player.openCount, 1);
  assert.equal(nav.stack()[nav.index()].kind, 'player');
  player.close(); // player's own back button
  assert.equal(nav.state.tab, 'channels');
  assert.equal(nav.stack()[nav.index()].tab, 'channels');
  nav.goForward();
  assert.equal(player.openCount, 2, 'Forward re-opens the stream');
  assert.equal(nav.stack()[nav.index()].kind, 'player');
});

test('S4 mini browsing: forward enters mini, back exits mini without reload, restore keeps Forward', async () => {
  const { nav, player, sandbox } = loadApp();
  await sleep(10);
  vm.runInContext(
    "playStreams('Match', 'League', true, [{ label: 'HD', resolve: () => Promise.resolve({}) }], 0, { key: 'ev:m1' })",
    sandbox);
  assert.equal(player.openCount, 1);
  // Browse in mini: tab click from full player closes it (existing
  // flow), so enter mini the way the player does, then browse.
  player._enterMini();
  nav.goTab('channels');
  nav.goTab('highlights');
  assert.equal(player.mini, true);
  assert.deepEqual(kinds(nav), ['home', 'player', 'channels', 'highlights']);
  nav.goBack(); // highlights -> channels, still mini
  assert.equal(nav.state.tab, 'channels');
  assert.equal(player.mini, true);
  nav.goBack(); // channels -> player: exit mini, NO reload
  assert.equal(nav.stack()[nav.index()].kind, 'player');
  assert.equal(player.mini, false);
  assert.equal(player.openCount, 1, 'mini restore must not reload the stream');
  nav.goForward(); // player -> channels: enter mini, stream keeps playing
  assert.equal(nav.state.tab, 'channels');
  assert.equal(player.mini, true);
  assert.equal(player.openCount, 1);
  // Mini restore button: pointer moves to player, Forward kept.
  const lenBefore = nav.stack().length;
  nav.restorePlayerEntry();
  assert.equal(nav.stack().length, lenBefore);
  assert.equal(nav.stack()[nav.index()].kind, 'player');
  assert.equal(player.mini, false);
  nav.goForward();
  assert.equal(nav.state.tab, 'channels');
  nav.goForward();
  assert.equal(nav.state.tab, 'highlights');
});

test('S5 filter/search/scroll snapshot restore', async () => {
  const { nav, mainScroll } = loadApp();
  await sleep(10);
  nav.state.homeQuery = 'madrid';
  nav.state.statusFilter = 'upcoming';
  mainScroll.scrollTop = 321;
  nav.goTab('channels'); // capture-on-leave into the home entry
  const home = nav.stack()[0];
  assert.equal(home.ui.query, 'madrid');
  assert.equal(home.ui.statusFilter, 'upcoming');
  assert.equal(home.scroll, 321);
  nav.state.homeQuery = '';
  nav.state.statusFilter = 'live';
  mainScroll.scrollTop = 0;
  nav.goBack();
  assert.equal(nav.state.homeQuery, 'madrid');
  assert.equal(nav.state.statusFilter, 'upcoming');
  await sleep(20); // rAF scroll restore
  assert.equal(mainScroll.scrollTop, 321);
});

test('S6 identical places collapse; stack caps at 50', async () => {
  const { nav } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  nav.goTab('channels');
  nav.goTab('channels');
  assert.deepEqual(kinds(nav), ['home', 'channels']);
  for (let i = 0; i < 80; i++) nav.goTab(i % 2 ? 'home' : 'channels');
  assert.ok(nav.stack().length <= 50, 'stack capped at 50, got ' + nav.stack().length);
  assert.equal(nav.index(), nav.stack().length - 1);
});

test('S7 forward re-open keeps captured server index and playlistId', async () => {
  const { nav, player, sandbox } = loadApp();
  await sleep(10);
  nav.goTab('iptv');
  await sleep(10);
  vm.runInContext("openIptvBrowse('mock-pl')", sandbox);
  await sleep(10);
  vm.runInContext(
    "playIptvItem({ id: 'ch-2', name: 'Sample Sports 1', group: 'Sports' }, 'live', 'Sample IPTV', 'mock-pl')",
    sandbox);
  assert.equal(player.openCount, 1);
  const entry = nav.stack()[nav.index()];
  assert.equal(entry.kind, 'player');
  const play = entry.plays[entry.activeSlot];
  assert.equal(play.key, 'iptv:mock-pl:live:ch-2');
  // User switched server inside the player, then closed it; browse
  // state meanwhile points at another playlist.
  player.ctx.streamIndex = 2;
  nav.state.iptv.browse = { playlist: { id: 'other-pl', title: 'Other' }, groups: [], channels: [], movies: [], series: [], total: 0 };
  player.close();
  assert.equal(play.index, 2, 'server index captured on close');
  assert.equal(nav.state.iptv.sub, 'browse', 'close applies the browse place below');
  nav.goForward();
  assert.equal(player.openCount, 2);
  assert.equal(player.ctx.streamIndex, 2, 'Forward re-opens at the captured server');
  assert.equal(player.ctx.key, 'iptv:mock-pl:live:ch-2');
});

test('S8 Alt+arrows, mouse side buttons, transient layer first', async () => {
  const { nav, byId, windowListeners } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  const keydown = windowListeners.keydown[0];
  const mousedown = windowListeners.mousedown[0];
  assert.ok(keydown && mousedown, 'global handlers registered');
  const ev = (props) => ({ preventDefault() { this.defaultPrevented = true; }, ...props });
  keydown(ev({ altKey: true, key: 'ArrowLeft' }));
  assert.equal(nav.state.tab, 'home');
  keydown(ev({ altKey: true, key: 'ArrowRight' }));
  assert.equal(nav.state.tab, 'channels');
  mousedown(ev({ button: 3 }));
  assert.equal(nav.state.tab, 'home');
  mousedown(ev({ button: 4 }));
  assert.equal(nav.state.tab, 'channels');
  // Search dropdown open: first Back closes it, history stays.
  byId.globalSearchResults.classList.remove('hidden');
  const idxBefore = nav.index();
  keydown(ev({ altKey: true, key: 'ArrowLeft' }));
  assert.equal(nav.index(), idxBefore, 'transient layer eats the first Back');
  assert.ok(byId.globalSearchResults.classList.contains('hidden'));
  keydown(ev({ altKey: true, key: 'ArrowLeft' }));
  assert.equal(nav.state.tab, 'home');
});
