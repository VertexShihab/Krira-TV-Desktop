// VertexTV — custom playlists (league lists) tests.
// Run: node --test tests/custom-playlists.test.js   (no deps)
//
// Loads the REAL src/app.js in a vm with a stub DOM + stub player
// (same harness as tests/app.features.test.js; mock invoke answers
// the feeds) and drives window.VertexFeatures plus the nav entry
// points the UI uses. Store logic, dedupe, reorder, persistence,
// play/zap, unavailable marking, search dedupe and the picker.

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
    this.scrollTop = 0;
    this.offsetWidth = 0;
    this.files = [];
    this.options = [];
    this.firstChild = null;
    this._innerHTML = '';
  }
  set innerHTML(v) { this._innerHTML = v; if (!v) this.children = []; }
  get innerHTML() { return this._innerHTML; }
  set className(v) { this.classList._s = new Set(String(v).split(/\s+/).filter(Boolean)); }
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
  addEventListener(type, fn) { (this._listeners[type] = this._listeners[type] || []).push(fn); }
  removeEventListener() {}
  dispatch(type, ev) { (this._listeners[type] || []).forEach((fn) => fn(ev || {})); }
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

function loadApp(seed) {
  const byId = {};
  const mainScroll = new El('div');
  const storage = new Map(Object.entries(seed || {}));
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
    addEventListener() {},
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
  assert.ok(sandbox.VertexFeatures, 'app.js must expose window.VertexFeatures');
  assert.ok(sandbox.VertexNav, 'app.js must expose window.VertexNav');
  if (byId.globalSearchResults) byId.globalSearchResults.classList.add('hidden');
  return { sandbox, F: sandbox.VertexFeatures, nav: sandbox.VertexNav, player, byId, storage };
}


test('custom store: create/rename/delete validation + persistence + reload', async () => {
  const { F, storage } = loadApp();
  await sleep(10);
  assert.equal(F.createCustomPlaylist('   ').ok, false, 'empty name refused');
  assert.equal(F.createCustomPlaylist('x'.repeat(61)).ok, false, 'over-long name refused');
  const made = F.createCustomPlaylist('La Liga');
  assert.equal(made.ok, true);
  assert.equal(F.createCustomPlaylist('la liga').ok, false, 'duplicate name refused (case-insensitive)');
  const ucl = F.createCustomPlaylist('UCL').playlist;
  assert.equal(F.renameCustomPlaylist(ucl.id, 'La Liga').ok, false, 'rename onto existing refused');
  assert.equal(F.renameCustomPlaylist(ucl.id, 'Champions League').ok, true);
  assert.equal(F.findCustomPlaylist(ucl.id).name, 'Champions League');
  assert.equal(F.renameCustomPlaylist('nope', 'X').ok, false);
  const stored = JSON.parse(storage.get('vertex.customPlaylists'));
  assert.equal(stored.version, 1);
  assert.deepEqual(stored.playlists.map((p) => p.name), ['La Liga', 'Champions League']);
  // Reload from the persisted snapshot: same lists, same order.
  const again = loadApp({ 'vertex.customPlaylists': storage.get('vertex.customPlaylists') });
  assert.deepEqual([...again.F.customPlaylists()].map((p) => p.name),
    ['La Liga', 'Champions League']);
  assert.equal(F.deleteCustomPlaylist(ucl.id), true);
  assert.equal(F.deleteCustomPlaylist(ucl.id), false, 'second delete is a no-op');
  assert.deepEqual([...F.customPlaylists()].map((p) => p.name), ['La Liga']);
});

test('custom store: add/dedupe/multi-playlist/remove/reorder, snapshots carry no stream data', async () => {
  const { F, storage } = loadApp();
  await sleep(10);
  const laLiga = F.createCustomPlaylist('La Liga').playlist;
  const ucl = F.createCustomPlaylist('UCL').playlist;
  // A Krira channel object as the feed carries it, streams and all:
  // only identity + display fields may reach storage.
  const krira = F.customEntryForKrira({
    id: 'c2', name: 'Sky Sports Football', category: 'Football', logo: '',
    streams: [{ title: 'HD', url: 'https://example.invalid/secret.m3u8', token: 'abc' }],
  });
  const iptv = F.customEntryForIptv(
    { id: 'ch-2', name: 'Sample Sports 1', group: 'Sports', logo: '', hasArchive: true, archiveDays: 7 },
    'mock-pl', 'Sample IPTV');
  assert.equal(F.addChannelToCustomPlaylist(laLiga.id, krira).ok, true);
  const dupe = F.addChannelToCustomPlaylist(laLiga.id, krira);
  assert.equal(dupe.ok, false);
  assert.equal(dupe.duplicate, true);
  assert.match(dupe.error, /already in La Liga/);
  assert.equal(F.addChannelToCustomPlaylist(ucl.id, krira).ok, true,
    'same channel may sit in several custom playlists');
  assert.equal(F.addChannelToCustomPlaylist(laLiga.id, iptv).ok, true);
  assert.equal(F.customPlaylistsContaining(krira.key).length, 2);
  const raw = storage.get('vertex.customPlaylists');
  assert.ok(!raw.includes('example.invalid'), 'no stream URL persisted');
  assert.ok(!raw.includes('streams'), 'no streams array persisted');
  assert.ok(!raw.includes('token'), 'no token persisted');
  // Reorder: up/down with honest bounds, plus direct reorder.
  const names = () => [...F.findCustomPlaylist(laLiga.id).items].map((e) => e.name);
  assert.deepEqual(names(), ['Sky Sports Football', 'Sample Sports 1']);
  assert.equal(F.moveCustomChannel(laLiga.id, krira.key, -1), -1, 'already first');
  assert.equal(F.moveCustomChannel(laLiga.id, krira.key, 1), 1);
  assert.deepEqual(names(), ['Sample Sports 1', 'Sky Sports Football']);
  assert.equal(F.moveCustomChannel(laLiga.id, krira.key, 1), -1, 'already last');
  assert.equal(F.reorderCustomChannel(laLiga.id, iptv.key, 99), 1, 'clamped to the end');
  assert.deepEqual(names(), ['Sky Sports Football', 'Sample Sports 1']);
  // Remove + persistence of the final shape.
  assert.equal(F.removeChannelFromCustomPlaylist(laLiga.id, iptv.key), true);
  assert.equal(F.removeChannelFromCustomPlaylist(laLiga.id, iptv.key), false);
  const stored = JSON.parse(storage.get('vertex.customPlaylists'));
  const storedLaLiga = stored.playlists.find((p) => p.name === 'La Liga');
  assert.equal(storedLaLiga.items.length, 1);
  assert.equal(storedLaLiga.items[0].source, 'krira');
  assert.equal(storedLaLiga.items[0].channelId, 'c2');
});

test('custom store: garbage in storage normalises away, duplicates collapse', async () => {
  const seed = JSON.stringify({
    version: 1,
    playlists: [
      {
        id: 'cp-1', name: '  Premier League  ',
        items: [
          { source: 'krira', channelId: 'c1', name: 'Star Sports 1 HD', url: 'https://example.invalid/x.m3u8' },
          { source: 'krira', channelId: 'c1', name: 'Duplicate' },
          { source: 'iptv', playlistId: 'mock-pl', itemId: 'ch-0', name: 'Sample News 1' },
          { source: 'bogus', name: 'Nope' },
          { source: 'iptv', name: 'Missing ids' },
          null, 'junk',
        ],
      },
      { id: 'cp-1', name: 'Duplicate id', items: [] },
      { name: 'No id', items: [] },
      null,
    ],
  });
  const { F } = loadApp({ 'vertex.customPlaylists': seed });
  await sleep(10);
  const list = F.customPlaylists();
  assert.equal(list.length, 1);
  assert.equal(list[0].name, 'Premier League');
  assert.deepEqual([...list[0].items].map((e) => e.name),
    ['Star Sports 1 HD', 'Sample News 1']);
  assert.ok(!('url' in list[0].items[0]), 'stream URL field stripped on load');
});

test('custom play + zap: mixed Krira/IPTV league list in user order', async () => {
  const { F, nav, player, sandbox } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  await sleep(10);
  nav.goTab('iptv');
  await sleep(10);
  const chans = nav.state.channels;
  const pl = F.createCustomPlaylist('La Liga').playlist;
  F.addChannelToCustomPlaylist(pl.id, F.customEntryForKrira(chans[1])); // c2
  F.addChannelToCustomPlaylist(pl.id, F.customEntryForIptv(
    { id: 'ch-2', name: 'Sample Sports 1', group: 'Sports', logo: '' },
    'mock-pl', 'Sample IPTV'));
  F.addChannelToCustomPlaylist(pl.id, F.customEntryForKrira(chans[0])); // c1
  F.openCustomBrowse(pl.id);
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'customBrowse');
  const entry0 = F.findCustomPlaylist(pl.id).items[0];
  assert.equal(F.playCustomEntry(pl, entry0, 0), true);
  assert.equal(player.ctx.key, 'ch:c2');
  assert.match(player.ctx.sub, /La Liga/);
  assert.equal(sandbox.__zap.label(), '1 — Sky Sports Football');
  assert.equal(sandbox.__zap.next(), 'Sample Sports 1');
  assert.equal(player.ctx.key, 'iptv:mock-pl:live:ch-2',
    'IPTV entry re-resolves by source playlist + item id');
  assert.equal(sandbox.__zap.next(), 'Star Sports 1 HD');
  assert.equal(player.ctx.key, 'ch:c1');
  assert.equal(sandbox.__zap.next(), null, 'no wrap at the end');
  assert.equal(sandbox.__zap.prev(), 'Sample Sports 1');
  assert.equal(sandbox.__zap.goto(1), 'Sky Sports Football');
  player.close();
  assert.equal(sandbox.__zap, null, 'closing the player clears zap');
  assert.equal(nav.state.iptv.sub, 'customBrowse', 'back lands on the league list');
});

test('custom unavailable: deleted source / delisted channel marked, skipped by zap', async () => {
  const { F, nav, player, byId, sandbox } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  await sleep(10);
  nav.goTab('iptv');
  await sleep(10); // source list loaded: only mock-pl exists
  const pl = F.createCustomPlaylist('English').playlist;
  const gone = F.customEntryForIptv(
    { id: 'ch-9', name: 'Gone Sports', group: 'Sports', logo: '' },
    'deleted-pl', 'Old Playlist');
  const delisted = F.customEntryForKrira(
    { id: 'nope', name: 'Delisted TV', category: 'Football', logo: '' });
  const good = F.customEntryForKrira(nav.state.channels[2]); // c3 Willow TV
  F.addChannelToCustomPlaylist(pl.id, gone);
  F.addChannelToCustomPlaylist(pl.id, delisted);
  F.addChannelToCustomPlaylist(pl.id, good);
  assert.match(F.customEntryUnavailableReason(gone), /source playlist.*was removed/);
  assert.match(F.customEntryUnavailableReason(delisted), /no longer listed in Channels/);
  assert.equal(F.customEntryUnavailableReason(good), null);
  assert.equal(F.playCustomEntry(pl, gone, 0), false, 'unavailable does not open the player');
  assert.match(byId.toast.textContent, /cannot play/);
  // Zap from the good entry skips both unavailable entries.
  assert.equal(F.playCustomEntry(pl, good, 2), true);
  assert.equal(player.ctx.key, 'ch:c3');
  assert.equal(sandbox.__zap.prev(), null, 'unavailable entries are skipped, not dead ends');
  assert.equal(sandbox.__zap.label(), '3 — Willow TV');
  // Search marks it unavailable instead of offering a dead play.
  const groups = F.gsLocalGroups('gone sports');
  const custom = groups.find((g) => g.title === 'Custom playlists');
  assert.ok(custom, 'custom group in search');
  assert.equal(custom.items[0].offline, true);
  assert.match(custom.items[0].sub, /Unavailable/);
});

test('global search: custom group, playlist-name search, dedupe vs Channels/Favourites', async () => {
  const { F, nav } = loadApp();
  await sleep(10);
  nav.goTab('channels');
  await sleep(10);
  const pl = F.createCustomPlaylist('La Liga').playlist;
  const ucl = F.createCustomPlaylist('UCL').playlist;
  const sky = F.customEntryForKrira(nav.state.channels[1]);
  F.addChannelToCustomPlaylist(pl.id, sky);
  F.addChannelToCustomPlaylist(ucl.id, sky);
  const favItem = { id: 'ch-2', name: 'Sample Sports 1', group: 'Sports', logo: '' };
  F.toggleIptvFav(favItem, 'mock-pl', 'Sample IPTV');
  F.addChannelToCustomPlaylist(pl.id,
    F.customEntryForIptv(favItem, 'mock-pl', 'Sample IPTV'));
  // Channel search: one row, in Custom playlists, naming both lists.
  let groups = F.gsLocalGroups('sky sports football');
  assert.equal(groups.find((g) => g.title === 'Channels'), undefined,
    'custom-listed channel not duplicated under Channels');
  let custom = groups.find((g) => g.title === 'Custom playlists');
  assert.ok(custom);
  assert.equal(custom.items.length, 1, 'in two playlists, listed once');
  assert.match(custom.items[0].sub, /La Liga, UCL/);
  assert.ok(custom.items[0].addEntry, 'search row carries the add-to-playlist entry');
  // Playlist-name search finds its channels.
  groups = F.gsLocalGroups('la liga');
  custom = groups.find((g) => g.title === 'Custom playlists');
  assert.ok(custom, 'searching the league name finds its channels');
  assert.deepEqual([...custom.items].map((i) => i.name),
    ['Sky Sports Football', 'Sample Sports 1']);
  // Favourite that is also custom-listed: Custom wins, no duplicate.
  groups = F.gsLocalGroups('sample sports');
  assert.equal(groups.find((g) => g.title === 'Favourites'), undefined);
  assert.ok(groups.find((g) => g.title === 'Custom playlists'));
  // A plain channel row still offers add-to-playlist.
  groups = F.gsLocalGroups('willow');
  const channels = groups.find((g) => g.title === 'Channels');
  assert.ok(channels && channels.items[0].addEntry,
    'Channels search row carries the add-to-playlist entry');
});

test('picker: add from picker, duplicate feedback keeps it open', async () => {
  const { F, byId, sandbox } = loadApp();
  await sleep(10);
  const pl = F.createCustomPlaylist('Premier League').playlist;
  const entry = F.customEntryForKrira(
    { id: 'c2', name: 'Sky Sports Football', category: 'Football', logo: '' });
  F.openAddToPlaylistPicker(entry);
  assert.equal(F.isCustomPickerOpen(), true);
  const body = sandbox.document.body.children[sandbox.document.body.children.length - 1]
    .children[0].children[2];
  const row = body.children.find((c) => c.className === 'pl-picker-row');
  assert.ok(row, 'playlist row rendered in picker');
  row.dispatch('click', {});
  assert.equal(F.isCustomPickerOpen(), false, 'picker closes after adding');
  assert.equal(F.customPlaylistContains(pl, entry.key), true);
  assert.match(byId.toast.textContent, /Added Sky Sports Football to Premier League/);
  // Reopen: the row now says Added; clicking explains, stays open.
  F.openAddToPlaylistPicker(entry);
  const row2 = body.children.find((c) => c.className === 'pl-picker-row');
  assert.match(row2.innerHTML, /Added/);
  row2.dispatch('click', {});
  assert.equal(F.isCustomPickerOpen(), true, 'duplicate keeps picker open for another pick');
  assert.match(byId.toast.textContent, /already in Premier League/);
  F.closeCustomPicker();
  assert.equal(F.isCustomPickerOpen(), false);
});

test('nav: custom browse/form places, create opens the list, rename returns', async () => {
  const { F, nav, byId } = loadApp();
  await sleep(10);
  nav.goTab('iptv');
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'list');
  // Create through the form: lands in the new playlist, Back to list.
  F.openCustomForm(null, 'list');
  assert.equal(nav.state.iptv.sub, 'customForm');
  byId.customName.value = 'UCL';
  F.saveCustomForm();
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'customBrowse', 'create opens the new playlist');
  const pl = F.customPlaylists()[0];
  assert.equal(pl.name, 'UCL');
  assert.equal(byId.customBrowseTitle.textContent, 'UCL');
  nav.goBack();
  assert.equal(nav.state.iptv.sub, 'list', 'Back from a created playlist is the list, not the form');
  nav.goForward();
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'customBrowse');
  assert.equal(nav.state.iptv.customId, pl.id);
  // Rename from the browse view returns to the browse view.
  F.openCustomForm(pl.id, 'customBrowse');
  assert.equal(byId.customName.value, 'UCL', 'rename form prefilled');
  byId.customName.value = 'Champions League';
  F.saveCustomForm();
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'customBrowse');
  assert.equal(byId.customBrowseTitle.textContent, 'Champions League');
  // Rename opened from the list returns to the list.
  nav.goBack();
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'list');
  F.openCustomForm(pl.id, 'list');
  byId.customName.value = 'UCL';
  F.saveCustomForm();
  await sleep(10);
  assert.equal(nav.state.iptv.sub, 'list', 'rename from list returns to list');
  assert.equal(F.findCustomPlaylist(pl.id).name, 'UCL');
  // Status line counts custom playlists alongside sources.
  assert.match(F.iptvStatusLine(), /1 custom playlist/);
});

test('snapshot refresh: renamed source channel updates league lists in place', async () => {
  const { F } = loadApp();
  await sleep(10);
  const pl = F.createCustomPlaylist('La Liga').playlist;
  const entry = F.customEntryForKrira(
    { id: 'c1', name: 'Old Name', category: 'Cricket', logo: '' });
  F.addChannelToCustomPlaylist(pl.id, entry);
  const addedAt = F.findCustomPlaylist(pl.id).items[0].addedAt;
  F.refreshCustomSnapshot(F.customEntryForKrira(
    { id: 'c1', name: 'Star Sports 1 HD', category: 'Sports', logo: '' }));
  const after = F.findCustomPlaylist(pl.id).items[0];
  assert.equal(after.name, 'Star Sports 1 HD');
  assert.equal(after.category, 'Sports');
  assert.equal(after.addedAt, addedAt, 'identity/position facts untouched');
});
