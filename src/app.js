// Krira TV Desktop — renderer.
// All data comes from the Rust backend via Tauri commands; nothing is
// hardcoded and no feed/stream URL, key or repo path appears in this file.
// Stream URLs are runtime data only — they are never written to disk by
// this file and never logged.
//
// When the Tauri bridge is absent (static-server smoke test), a small
// in-file mock answers the same commands so the UI can be exercised. The
// shipped app always calls the real commands when the bridge exists.

const tauriInvoke = window.__TAURI__?.core?.invoke || null;
const MOCK = !tauriInvoke;

// --- Mock data (smoke-test only; no real URLs) ---------------------------
// resolve_* in mock mode plays the stream passed as ?mockStream=<m3u8> in
// the page URL, if any; otherwise it rejects so the error overlay can be
// exercised. Nothing here is a real stream address.
function mockInvoke(cmd, args) {
  const now = Math.floor(Date.now() / 1000);
  const ev = (id, status, mins, t1, t2, tourn, sport, streams) => ({
    id, status,
    start_time_utc: new Date((now + mins * 60) * 1000).toISOString(),
    start_timestamp: now + mins * 60,
    tournament: { id: 't-' + tourn, name: tourn, logo: '' },
    sport: { id: 's-' + sport, name: sport },
    team1: { id: 'tm-' + t1, name: t1, logo: '' },
    team2: { id: 'tm-' + t2, name: t2, logo: '' },
    match_type: { id: 'league', name: 'League' },
    streams: (streams || []).map((t, i) => ({ id: 'st-' + id + '-' + i, title: t, stream_type: 'hls', position: i, has_token: true, token_source: 'primary' })),
  });
  switch (cmd) {
    case 'get_live_events':
      return Promise.resolve({
        status: 'ok', server_time_utc: new Date(now * 1000).toISOString(),
        live: [
          ev('m1', 'live', -42, 'Real Madrid', 'Barcelona', 'LaLiga', 'Football', ['WILLOW FHD', 'SKY SPORTS FHD']),
          ev('m2', 'live', -15, 'India', 'Australia', 'ICC World Cup', 'Cricket', ['STAR SPORTS 1 HD']),
        ],
        upcoming: [
          ev('m3', 'upcoming', 95, 'Liverpool', 'Arsenal', 'Premier League', 'Football', ['SKY SPORTS FHD', 'FANCODE FHD']),
          ev('m4', 'upcoming', 190, 'PSG', 'Marseille', 'Ligue 1', 'Football', []),
        ],
        ended: [
          ev('m5', 'ended', -180, 'Man City', 'Chelsea', 'Premier League', 'Football', ['SKY SPORTS FHD']),
        ],
      });
    case 'get_channels':
      return Promise.resolve({
        status: 'ok',
        data: {
          categories: ['Sports', 'Football', 'Cricket'],
          playlists: [
            {
              name: 'Sports', channels: [
                { id: 'c1', name: 'Star Sports 1 HD', logo: '', category: 'Cricket', streams: [{ title: 'HD' }, { title: 'SD' }] },
                { id: 'c2', name: 'Sky Sports Football', logo: '', category: 'Football', streams: [{ title: 'HD' }] },
                { id: 'c3', name: 'Willow TV', logo: '', category: 'Cricket', streams: [{ title: 'FHD' }] },
              ],
            },
          ],
        },
      });
    case 'get_highlights':
      return Promise.resolve([
        { title: 'Real Madrid 3–1 Barcelona — Highlights', team1: { name: 'Real Madrid' }, team2: { name: 'Barcelona' }, tournament: { name: 'LaLiga' }, date: '2026-12-02' },
        { title: 'India vs Australia — 2nd Innings Highlights', team1: { name: 'India' }, team2: { name: 'Australia' }, tournament: { name: 'ICC World Cup' }, date: '2026-12-01' },
      ]);
    case 'get_scores': {
      const sport = (args && args.sport) || 'football';
      if (sport === 'cricket') {
        return Promise.resolve([
          { team1: { name: 'India' }, team2: { name: 'Australia' }, score1: '287/6 (48.2 ov)', score2: 'Yet to bat', status: 'Live', tournament: { name: 'ICC World Cup' } },
        ]);
      }
      if (sport === 'other') return Promise.resolve([]);
      return Promise.resolve([
        { team1: { name: 'Real Madrid' }, team2: { name: 'Barcelona' }, score1: '3', score2: '1', status: 'FT', tournament: { name: 'LaLiga' } },
        { team1: { name: 'Liverpool' }, team2: { name: 'Arsenal' }, score1: '2', score2: '2', status: "78'", tournament: { name: 'Premier League' } },
      ]);
    }
    case 'get_config':
      return Promise.resolve({ app_name: 'Krira TV', dynamic_keys_required: false, dynamic_keys_available: true });
    case 'app_version':
      return Promise.resolve('0.2.1');
    case 'resolve_stream':
    case 'resolve_channel': {
      const u = new URLSearchParams(location.search).get('mockStream');
      if (u) return Promise.resolve({ proxy_url: u, title: 'Mock stream', stream_type: 'hls' });
      return Promise.reject(new Error('mock: no ?mockStream= given'));
    }
    case 'refresh_feeds':
      return Promise.resolve({ status: 'ok' });
    default:
      return Promise.reject(new Error('mock: unknown command ' + cmd));
  }
}

async function invoke(cmd, args) {
  if (tauriInvoke) return tauriInvoke(cmd, args || {});
  return mockInvoke(cmd, args || {});
}

// --- helpers ---------------------------------------------------------------

const $ = (id) => document.getElementById(id);
const els = {
  tabs: document.querySelectorAll('#tabs .tab'),
  search: $('searchInput'),
  searchWrap: $('searchWrap'),
  btnSearchToggle: $('btnSearchToggle'),
  btnSearchClose: $('btnSearchClose'),
  btnTheme: $('btnTheme'),
  navrow: $('navrow'),
  favFilter: $('btnFavFilter'),
  refresh: $('btnRefresh'),
  topbar: $('topbar'),
  tbWinControls: $('tbWinControls'),
  tbWinMin: $('tb-win-min'),
  tbWinMax: $('tb-win-max'),
  tbWinClose: $('tb-win-close'),
  appVersion: $('appVersion'),
  aboutVersion: $('aboutVersion'),
  // home
  statusSeg: $('statusSeg'),
  sportChips: $('sportChips'),
  homeStatus: $('homeStatus'),
  homeLoading: $('homeLoading'),
  homeError: $('homeError'),
  heroSlot: $('heroSlot'),
  eventList: $('eventList'),
  homeEmpty: $('homeEmpty'),
  // channels
  channelChips: $('channelChips'),
  channelStatus: $('channelStatus'),
  channelLoading: $('channelLoading'),
  channelError: $('channelError'),
  channelGrid: $('channelGrid'),
  channelEmpty: $('channelEmpty'),
  // highlights
  hlStatus: $('hlStatus'),
  hlLoading: $('hlLoading'),
  hlError: $('hlError'),
  hlGrid: $('hlGrid'),
  hlEmpty: $('hlEmpty'),
  // scores
  scoreSeg: $('scoreSeg'),
  scoreStatus: $('scoreStatus'),
  scoreLoading: $('scoreLoading'),
  scoreError: $('scoreError'),
  scoreList: $('scoreList'),
  scoreEmpty: $('scoreEmpty'),
  // settings
  qualityPref: $('qualityPref'),
  forceLow: $('forceLow'),
  // stream modal
  streamModal: $('streamModal'),
  streamModalSub: $('streamModalSub'),
  streamOptions: $('streamOptions'),
  btnCloseStreams: $('btnCloseStreams'),
  toast: $('toast'),
  // feed health banner (degraded feed / dynamic keys)
  feedBanner: $('feedBanner'),
};

const VIEWS = { home: 'view-home', channels: 'view-channels', highlights: 'view-highlights', scores: 'view-scores', settings: 'view-settings' };

const state = {
  tab: 'home',
  events: { live: [], upcoming: [], ended: [] },
  serverTime: null,
  mirrorServerTime: null,
  eventsFetchedAt: 0,
  statusFilter: 'live',
  sportFilter: 'all',
  query: '',
  favOnly: false,
  favourites: new Set(JSON.parse(localStorage.getItem('krira.favs') || '[]')),
  channels: [],
  channelCategories: [],
  channelCategory: 'all',
  highlights: [],
  scoresCache: {},
  heroScores: {}, // sport -> get_scores list, for the hero scoreboard only
  scoreSport: 'football',
  config: null,
  dynamicKeysRequired: false,
  dynamicKeysAvailable: true,
  version: '0.2.1',
  loaded: { home: false, channels: false, highlights: false, scores: false },
  qualityPref: localStorage.getItem('krira.quality') || 'auto',
  forceLow: localStorage.getItem('krira.forceLow') === '1',
};

function toast(msg) {
  els.toast.textContent = msg;
  els.toast.classList.remove('hidden');
  clearTimeout(toast._t);
  toast._t = setTimeout(() => els.toast.classList.add('hidden'), 3000);
}

/* --- theme switch (v0.2.0 restructure) ------------------------------------
   The boot script in <head> already applied the saved theme before
   first paint; this only wires the title-bar toggle. The button shows
   the theme you switch TO (sun in dark mode, moon in light mode).
   Persisted as krira.theme in localStorage. */
const THEME_KEY = 'krira.theme';
const THEME_SVG = {
  sun: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>',
  moon: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8Z"/></svg>',
};
function currentTheme() { return document.documentElement.dataset.theme === 'light' ? 'light' : 'dark'; }
function syncThemeBtn() {
  if (!els.btnTheme) return;
  const light = currentTheme() === 'light';
  els.btnTheme.innerHTML = light ? THEME_SVG.moon : THEME_SVG.sun;
  const label = light ? 'Switch to dark theme' : 'Switch to light theme';
  els.btnTheme.title = label;
  els.btnTheme.setAttribute('aria-label', label);
}
function applyTheme(t) {
  document.documentElement.dataset.theme = t;
  try { localStorage.setItem(THEME_KEY, t); } catch { /* private mode */ }
  syncThemeBtn();
}
if (els.btnTheme) {
  syncThemeBtn();
  els.btnTheme.addEventListener('click', () => applyTheme(currentTheme() === 'light' ? 'dark' : 'light'));
}

/* --- animated search (v0.2.0 restructure) ---------------------------------
   The search icon toggles the expanding pill in the title bar; the
   pill sweeps in with clip-path (CSS), no layout animation. Closing
   keeps the query — the filter stays applied, only the field hides.
   Escape closes the pill when it is open. */
function setSearchOpen(open) {
  if (!els.searchWrap) return;
  els.searchWrap.classList.toggle('open', open);
  if (els.btnSearchToggle) els.btnSearchToggle.setAttribute('aria-expanded', String(open));
  if (open) els.search.focus();
  else els.search.blur();
}
function isSearchOpen() { return !!els.searchWrap && els.searchWrap.classList.contains('open'); }
if (els.btnSearchToggle) els.btnSearchToggle.addEventListener('click', () => setSearchOpen(!isSearchOpen()));
if (els.btnSearchClose) els.btnSearchClose.addEventListener('click', () => setSearchOpen(false));

/* --- frameless window controls (v0.2.0) ------------------------------------
   The window is frameless (tauri.conf decorations:false), so this topbar
   IS the title bar and carries the single min/max/close set (mockup 3).
   Real Tauri window APIs, same as the player's own controls and the
   AniStation reference: close closes, minimise minimises, maximise
   toggles maximise/restore and the glyph flips on the live maximised
   state (re-read, never trusted from the last click — the OS can also
   maximise the window). Hidden entirely when the Tauri bridge is
   absent (static-server smoke test). Drag is JS-only (AniStation
   lesson): the native data-tauri-drag-region raced the window buttons
   and the double-click toggle. Drag starts on pointer MOVE >4px, never
   on pointerdown, so clicks keep working; interactive children are
   excluded. Double-click on the bar toggles maximise/restore. */
const TB_WIN_SVG = {
  min: '<svg viewBox="0 0 12 12" width="12" height="12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2 6h8"/></svg>',
  max: '<svg viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="1.5" width="9" height="9" rx="1"/></svg>',
  restore: '<svg viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="4.5" width="6" height="6" rx="1"/><path d="M4 4.5v-3h6v6h-2.5"/></svg>',
  close: '<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M5 5l14 14M19 5 5 19"/></svg>',
};
function tbWindow() {
  try { return window.__TAURI__?.window?.getCurrentWindow?.() || null; } catch { return null; }
}
async function syncTbWinMax() {
  const w = tbWindow();
  if (!w || !els.tbWinMax) return;
  try {
    const m = await w.isMaximized();
    els.tbWinMax.innerHTML = m ? TB_WIN_SVG.restore : TB_WIN_SVG.max;
    els.tbWinMax.classList.toggle('maximized', !!m);
    els.tbWinMax.title = m ? 'Restore' : 'Maximise';
    els.tbWinMax.setAttribute('aria-label', m ? 'Restore' : 'Maximise');
  } catch { /* no window api */ }
}
/* The glyph was reading stale state: toggleMaximize() resolves before
   the window manager applies the new state, so an immediate re-read
   returns the old value. Re-sync twice — once on the resize the
   geometry change always fires (debounced, like the player), and once
   on a short delay after every toggle, so the glyph follows the live
   state even if the resize event never arrives. */
let tbMaxTimer = null;
function syncTbWinMaxSoon() {
  clearTimeout(tbMaxTimer);
  tbMaxTimer = setTimeout(syncTbWinMax, 150);
}
window.addEventListener('resize', syncTbWinMaxSoon);
if (els.tbWinMin && els.tbWinMax && els.tbWinClose) {
  els.tbWinMin.innerHTML = TB_WIN_SVG.min;
  els.tbWinMax.innerHTML = TB_WIN_SVG.max;
  els.tbWinClose.innerHTML = TB_WIN_SVG.close;
  if (!tbWindow()) {
    els.tbWinControls.style.display = 'none';
  } else {
    els.tbWinMin.onclick = async () => { try { await tbWindow()?.minimize(); } catch { /* no window api */ } };
    els.tbWinMax.onclick = async () => {
      const w = tbWindow();
      if (!w) return;
      try { await w.toggleMaximize(); await syncTbWinMax(); syncTbWinMaxSoon(); } catch { /* no window api */ }
    };
    els.tbWinClose.onclick = async () => { try { await tbWindow()?.close(); } catch { window.close(); } };
    try {
      const w = tbWindow();
      if (w && typeof w.onResized === 'function') w.onResized(() => { syncTbWinMax(); });
    } catch { /* no window api */ }
    syncTbWinMax();
  }
  let tbPress = null, tbDragging = false;
  els.topbar.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    if (e.target.closest('button, input, textarea, a, select, [data-tauri-drag-region="false"]')) return;
    tbPress = { x: e.clientX, y: e.clientY };
    tbDragging = false;
  });
  window.addEventListener('pointermove', async (e) => {
    if (!tbPress || tbDragging) return;
    if (Math.hypot(e.clientX - tbPress.x, e.clientY - tbPress.y) < 4) return;
    tbDragging = true;
    tbPress = null;
    try { await tbWindow()?.startDragging(); } catch { /* no window api */ }
    tbDragging = false;
  });
  const clearTbPress = () => { tbPress = null; };
  window.addEventListener('pointerup', clearTbPress);
  window.addEventListener('pointercancel', clearTbPress);
  els.topbar.addEventListener('dblclick', async (e) => {
    if (e.target.closest('button, input, textarea, a, select, [data-tauri-drag-region="false"]')) return;
    const w = tbWindow();
    if (!w) return;
    try { await w.toggleMaximize(); await syncTbWinMax(); syncTbWinMaxSoon(); } catch { /* no window api */ }
  });
}

function saveFavs() {
  localStorage.setItem('krira.favs', JSON.stringify([...state.favourites]));
}

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function asArray(v) {
  if (Array.isArray(v)) return v;
  if (v && typeof v === 'object') {
    for (const k of ['data', 'items', 'matches', 'events', 'highlights', 'channels', 'scores']) {
      if (Array.isArray(v[k])) return v[k];
    }
  }
  return [];
}

function fmtLatency(ms) {
  if (ms == null || !isFinite(ms)) return '';
  return ms < 1000 ? Math.round(ms) + 'ms' : (ms / 1000).toFixed(1) + 's';
}

// Short, honest reason for a failed resolve — never a URL, key or token
// (the Rust side never puts those in errors, and this strips any
// scheme-like text anyway). Shown next to "Unavailable" in the picker
// so the marking reflects the real cause, not a guess.
function shortFailReason(e) {
  let m = (e && e.message ? e.message : String(e || 'resolve failed'));
  m = m.replace(/https?:\/\/\S+/g, '').replace(/\s+/g, ' ').trim();
  if (/no stream url/i.test(m) || /no token/i.test(m) || /no stream with id/i.test(m)) return 'no stream URL in feed';
  if (/widevine/i.test(m)) return 'needs Widevine DRM';
  if (/clearkey/i.test(m)) return 'protected, no keys';
  if (/timed? ?out/i.test(m)) return 'timed out';
  if (/403|forbidden/i.test(m)) return 'blocked (403)';
  if (/404|not found/i.test(m)) return 'not found (404)';
  return (m || 'resolve failed').slice(0, 60);
}

function normName(n) {
  return String(n || '').toLowerCase().replace(/[^a-z0-9]/g, '');
}

function fmtTime(ev) {
  const ts = ev.start_timestamp ? ev.start_timestamp * 1000
    : ev.start_time_utc ? Date.parse(ev.start_time_utc) : NaN;
  if (!isFinite(ts)) return '—';
  return new Date(ts).toLocaleString([], { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

function teamLogo(team, cls) {
  const name = (team && team.name) || '?';
  const letter = esc(name.trim().charAt(0).toUpperCase());
  const logo = team && team.logo;
  if (logo) {
    return `<img class="${cls}" src="${esc(logo)}" alt="" loading="lazy" onerror="this.outerHTML='<span class=&quot;${cls} logo-fallback&quot;>${letter}</span>'">`;
  }
  return `<span class="${cls} logo-fallback">${letter}</span>`;
}

function showSkeletons(el, n, cls) {
  el.innerHTML = Array.from({ length: n }, () => `<div class="skel ${cls || ''}"></div>`).join('');
  el.classList.remove('hidden');
}

// --- tabs ------------------------------------------------------------------

function switchTab(tab) {
  state.tab = tab;
  els.tabs.forEach((b) => b.classList.toggle('active', b.dataset.tab === tab));
  // Favourites + the Live/Upcoming/Ended seg filter home events only,
  // so they hide on the other tabs; tabs and Refresh stay everywhere.
  const homeOnly = tab === 'home';
  els.statusSeg.classList.toggle('hidden', !homeOnly);
  els.favFilter.classList.toggle('hidden', !homeOnly);
  Object.entries(VIEWS).forEach(([key, id]) => {
    const sec = $(id);
    sec.classList.toggle('hidden', key !== tab);
    if (key === tab) {
      sec.classList.remove('view-enter');
      void sec.offsetWidth; // restart the enter animation
      sec.classList.add('view-enter');
    }
  });
  if (tab === 'channels' && !state.loaded.channels) loadChannels(false);
  if (tab === 'highlights' && !state.loaded.highlights) loadHighlights(false);
  if (tab === 'scores') loadScores(false);
  // Live list: refetch on entering the Live tab when the last fetch is
  // over a minute old, so newly live matches and newly added servers
  // appear without waiting out the 1-hour disk cache.
  if (tab === 'home') {
    if (!state.loaded.home || Date.now() - state.eventsFetchedAt > 60000) loadEvents(true);
    else renderEvents();
  }
  if (tab === 'channels') renderChannels();
}

// --- home: live events ------------------------------------------------------

function buildSportChips() {
  const sports = [...new Set(
    [...state.events.live, ...state.events.upcoming, ...state.events.ended]
      .map((e) => (e.sport && e.sport.name) || 'Other'),
  )].sort();
  els.sportChips.innerHTML = '';
  const mk = (value, label) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'chip' + (state.sportFilter === value ? ' active' : '');
    b.textContent = label;
    b.onclick = () => { state.sportFilter = value; buildSportChips(); renderEvents(); };
    return b;
  };
  els.sportChips.appendChild(mk('all', 'All sports'));
  sports.forEach((s) => els.sportChips.appendChild(mk(s, s)));
}

function filteredEvents() {
  const list = state.events[state.statusFilter] || [];
  const q = state.query.trim().toLowerCase();
  return list.filter((ev) => {
    if (state.favOnly && !state.favourites.has('ev:' + ev.id)) return false;
    if (state.sportFilter !== 'all' && ((ev.sport && ev.sport.name) || 'Other') !== state.sportFilter) return false;
    if (q) {
      const hay = [ev.team1 && ev.team1.name, ev.team2 && ev.team2.name,
        ev.tournament && ev.tournament.name, ev.match_type && ev.match_type.name]
        .join(' ').toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });
}

function statusBadge(ev) {
  const s = (ev.status || '').toLowerCase();
  if (s === 'live' || state.statusFilter === 'live') return '<span class="badge live"><span class="live-dot"></span>LIVE</span>';
  if (s === 'ended' || s === 'finished' || s === 'ft') return '<span class="badge ended">Ended</span>';
  return '<span class="badge upcoming">' + esc(fmtTime(ev)) + '</span>';
}

// --- stream availability (honest picker) -----------------------------------
// The backend flags every stream with has_token / token_source; a
// missing flag (mock data only) counts as available so the demo still
// plays. A tokenless stream is listed, greyed out and never resolved.
function streamAvailable(s) {
  return !s || s.has_token !== false;
}

function streamAvailability(streams) {
  const list = Array.isArray(streams) ? streams : [];
  const available = list.filter(streamAvailable).length;
  return { total: list.length, available };
}

function streamsLabel(streams) {
  const { total, available } = streamAvailability(streams);
  if (!total) return 'No streams listed';
  if (available === total) return total + ' stream' + (total === 1 ? '' : 's');
  return `${total} stream${total === 1 ? '' : 's'} (${available} available)`;
}

// Degraded-feed banner: shown when the live list has streams but none
// of them carries a token anywhere the app can fetch — the feed is
// degraded upstream and no client-side retry will fix it. Also notes
// when dynamic keys are required but unavailable.
function updateFeedBanner() {
  const liveStreams = state.events.live.flatMap((ev) => (Array.isArray(ev.streams) ? ev.streams : []));
  const { total, available } = streamAvailability(liveStreams);
  const notes = [];
  if (state.events.live.length > 0 && total > 0 && available === 0) {
    notes.push('Feed degraded: the live matches list ' + total + ' server' + (total === 1 ? '' : 's') + ' but none has a playable stream URL right now. This is an upstream feed problem — try again later.');
  }
  if (state.dynamicKeysRequired && !state.dynamicKeysAvailable) {
    notes.push('Dynamic keys unavailable: the server wants v2 keys but this build cannot fetch them, so some servers may stay unplayable.');
  }
  if (!notes.length) {
    els.feedBanner.classList.add('hidden');
    els.feedBanner.textContent = '';
    return;
  }
  els.feedBanner.textContent = notes.join(' ');
  els.feedBanner.classList.remove('hidden');
}

let heroGen = 0;

// The hero scoreboard joins the live event to the Scores feed by team
// names (the events feed carries no scores itself). A miss just leaves
// the score area as "vs" + kickoff — never a guessed number.
function findScoreMatch(ev, list) {
  const a = normName(ev.team1 && ev.team1.name);
  const b = normName(ev.team2 && ev.team2.name);
  if (!a || !b) return null;
  const hit = (list || []).find((m) => {
    const f = scoreFields(m);
    const x = normName(f.t1);
    const y = normName(f.t2);
    if ((x === a && y === b) || (x === b && y === a)) return true;
    if (a.length >= 4 && b.length >= 4 && x.length >= 4 && y.length >= 4) {
      return ((x.includes(a) || a.includes(x)) && (y.includes(b) || b.includes(y)))
        || ((x.includes(b) || b.includes(x)) && (y.includes(a) || a.includes(y)));
    }
    return false;
  });
  return hit || null;
}

function heroScoreSport(ev) {
  const s = ((ev.sport && ev.sport.name) || '').toLowerCase();
  if (s.includes('cricket')) return 'cricket';
  if (s.includes('football') || s.includes('soccer')) return 'football';
  return 'other';
}

async function fillHeroScore(ev, gen) {
  const sport = heroScoreSport(ev);
  try {
    if (!state.heroScores[sport]) {
      state.heroScores[sport] = asArray(await invoke('get_scores', { sport }));
    }
    if (gen !== heroGen) return; // a newer hero has taken the slot
    const m = findScoreMatch(ev, state.heroScores[sport]);
    if (!m || gen !== heroGen) return;
    const f = scoreFields(m);
    const scoreEl = els.heroSlot.querySelector('.hero-nums');
    const clockEl = els.heroSlot.querySelector('.hero-clock');
    const roundEl = els.heroSlot.querySelector('.hero-round');
    if (!scoreEl) return;
    const numeric = /^-?\d+$/.test((f.s1 || '').trim()) && /^-?\d+$/.test((f.s2 || '').trim());
    if (numeric) {
      scoreEl.innerHTML = `<b>${esc(f.s1)}</b><span class="hero-dash">–</span><b>${esc(f.s2)}</b>`;
    } else if (f.scoreText) {
      scoreEl.textContent = f.scoreText;
      scoreEl.classList.add('hero-text-score');
    } else if (f.s1 || f.s2) {
      scoreEl.innerHTML = `<b>${esc(f.s1 || '–')}</b><span class="hero-dash">–</span><b>${esc(f.s2 || '–')}</b>`;
    }
    const elapsed = m.status && typeof m.status === 'object' ? m.status.elapsed : null;
    const clockMatch = String(f.status || '').match(/(\d+)'/);
    const clock = elapsed != null ? elapsed + "'" : (clockMatch ? clockMatch[0] : '');
    if (clock && clockEl) {
      clockEl.innerHTML = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg><span>${esc(clock)}</span>`;
    }
    const round = (m.league && m.league.round) || '';
    if (round && roundEl) roundEl.textContent = round;
  } catch (_) { /* scores are a bonus — the hero stands without them */ }
}

function renderHero(ev) {
  heroGen++;
  const gen = heroGen;
  els.heroSlot.innerHTML = '';
  if (!ev) return;
  const streams = Array.isArray(ev.streams) ? ev.streams : [];
  const fav = state.favourites.has('ev:' + ev.id);
  const card = document.createElement('article');
  card.className = 'hero-card';
  card.tabIndex = 0;
  const tournLogo = ev.tournament && ev.tournament.logo
    ? `<img class="hero-t-logo" src="${esc(ev.tournament.logo)}" alt="" loading="lazy" onerror="this.remove()">`
    : '';
  const round = (ev.match_type && ev.match_type.name) || '';
  card.innerHTML = `
    <div class="hero-top">
      <span class="hero-tourn">${tournLogo}<span>${esc((ev.tournament && ev.tournament.name) || 'Live')}</span></span>
      <span class="hero-live"><span class="live-dot"></span>LIVE</span>
    </div>
    <div class="hero-main">
      <span class="hero-team">${teamLogo(ev.team1, 'hero-crest')}<span class="hero-team-name">${esc(ev.team1 && ev.team1.name)}</span></span>
      <span class="hero-score">
        <span class="hero-nums"><b>–</b><span class="hero-dash">–</span><b>–</b></span>
        <span class="hero-clock"><svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg><span>LIVE</span></span>
      </span>
      <span class="hero-team">${teamLogo(ev.team2, 'hero-crest')}<span class="hero-team-name">${esc(ev.team2 && ev.team2.name)}</span></span>
    </div>
    <div class="hero-foot">
      ${round ? `<span class="hero-chip hero-round">${esc(round)}</span>` : ''}
      <span class="hero-chip"><svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/></svg><span>${esc(fmtTime(ev))}</span></span>
      <span class="hero-chip hero-streams"><svg viewBox="0 0 24 24" width="13" height="13" fill="currentColor"><path d="M8 5.5v13c0 .8.9 1.3 1.6.9l10-6.5c.6-.4.6-1.4 0-1.8l-10-6.5c-.7-.4-1.6.1-1.6.9Z"/></svg><span>${esc(streamsLabel(streams))}</span></span>
      <button class="hero-star star ${fav ? 'fav' : ''}" type="button" title="Favourite" aria-label="Favourite">${fav ? '★' : '☆'}</button>
      <button class="hero-cta" type="button"><svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><path d="M8 5.5v13c0 .8.9 1.3 1.6.9l10-6.5c.6-.4.6-1.4 0-1.8l-10-6.5c-.7-.4-1.6.1-1.6.9Z"/></svg><span>Play fastest</span></button>
    </div>`;
  card.querySelector('.hero-star').addEventListener('click', (e) => {
    e.stopPropagation();
    const key = 'ev:' + ev.id;
    if (state.favourites.has(key)) state.favourites.delete(key);
    else state.favourites.add(key);
    saveFavs();
    renderEvents();
  });
  card.querySelector('.hero-cta').addEventListener('click', (e) => {
    e.stopPropagation();
    playEventFastest(ev);
  });
  card.addEventListener('click', () => playEventFastest(ev));
  card.addEventListener('pointerenter', () => prefetchEvent(ev));
  card.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') { e.preventDefault(); playEventFastest(ev); }
  });
  els.heroSlot.appendChild(card);
  fillHeroScore(ev, gen);
}

function renderEvents() {
  const list = filteredEvents();
  els.homeEmpty.classList.toggle('hidden', list.length > 0 || !state.loaded.home);
  els.eventList.innerHTML = '';
  // Hero: the top live match, kept above the groups; it is not repeated
  // as a row below. Any other status shows rows only.
  const heroEv = (state.statusFilter === 'live' && list.length) ? list[0] : null;
  renderHero(heroEv);
  const rows = heroEv ? list.filter((e) => e !== heroEv) : list;
  // Group by tournament, keeping the feed's order inside each group.
  const groups = new Map();
  rows.forEach((ev) => {
    const name = (ev.tournament && ev.tournament.name) || 'Other';
    if (!groups.has(name)) groups.set(name, { logo: ev.tournament && ev.tournament.logo, items: [] });
    groups.get(name).items.push(ev);
  });
  groups.forEach((g, name) => {
    const gh = document.createElement('div');
    gh.className = 'tournament-group';
    const logo = g.logo
      ? `<img class="t-logo" src="${esc(g.logo)}" alt="" loading="lazy" onerror="this.remove()">`
      : '';
    gh.innerHTML = `<div class="t-head">${logo}<span class="t-name">${esc(name)}</span><span class="t-count">${g.items.length} match${g.items.length === 1 ? '' : 'es'}</span></div>`;
    const rows = document.createElement('div');
    rows.className = 'event-rows';
    g.items.forEach((ev) => {
      const row = document.createElement('button');
      row.type = 'button';
      row.className = 'event-row';
      const streams = Array.isArray(ev.streams) ? ev.streams : [];
      const fav = state.favourites.has('ev:' + ev.id);
      row.innerHTML = `
        <span class="ev-status">${statusBadge(ev)}</span>
        <span class="ev-teams">
          <span class="ev-team">${teamLogo(ev.team1, 'team-logo')}<span class="team-name">${esc(ev.team1 && ev.team1.name)}</span></span>
          <span class="ev-vs">vs</span>
          <span class="ev-team">${teamLogo(ev.team2, 'team-logo')}<span class="team-name">${esc(ev.team2 && ev.team2.name)}</span></span>
        </span>
        <span class="ev-meta">
          ${ev.match_type && ev.match_type.name ? `<span class="badge">${esc(ev.match_type.name)}</span>` : ''}
          <span class="ev-time">${esc(fmtTime(ev))}</span>
        </span>
        <span class="ev-streams">${esc(streamsLabel(streams))}</span>
        <span class="star ${fav ? 'fav' : ''}" data-star="ev:${esc(ev.id)}" title="Favourite">${fav ? '★' : '☆'}</span>`;
      row.querySelector('[data-star]').addEventListener('click', (e) => {
        e.stopPropagation();
        const key = 'ev:' + ev.id;
        if (state.favourites.has(key)) state.favourites.delete(key);
        else state.favourites.add(key);
        saveFavs();
        renderEvents();
      });
      row.addEventListener('click', () => playEventFastest(ev));
      row.addEventListener('pointerenter', () => prefetchEvent(ev));
      rows.appendChild(row);
    });
    gh.appendChild(rows);
    els.eventList.appendChild(gh);
  });
}

async function loadEvents(force) {
  showSkeletons(els.homeLoading, 6, 'skel-row');
  els.homeError.classList.add('hidden');
  els.homeStatus.textContent = 'Loading live events…';
  try {
    const res = await invoke('get_live_events', { force: !!force });
    state.events = {
      live: asArray(res.live),
      upcoming: asArray(res.upcoming),
      ended: asArray(res.ended),
    };
    state.serverTime = res.server_time_utc || null;
    state.mirrorServerTime = res.mirror_server_time_utc || null;
    state.eventsFetchedAt = Date.now();
    state.loaded.home = true;
    els.homeLoading.classList.add('hidden');
    buildSportChips();
    renderEvents();
    updateFeedBanner();
    const n = state.events.live.length + state.events.upcoming.length + state.events.ended.length;
    els.homeStatus.textContent =
      `${state.events.live.length} live · ${state.events.upcoming.length} upcoming · ${state.events.ended.length} ended` +
      (state.mirrorServerTime ? ` · token feed ${state.mirrorServerTime}` : ' · token feed unavailable') +
      (state.dynamicKeysRequired && !state.dynamicKeysAvailable ? ' · dynamic keys unavailable' : '') +
      (MOCK ? ' · demo data (no desktop shell)' : '');
  } catch (e) {
    els.homeLoading.classList.add('hidden');
    els.homeError.innerHTML = `Could not load live events: ${esc(e && e.message ? e.message : e)}<br><button class="btn primary" id="btnRetryEvents" type="button">Retry</button>`;
    els.homeError.classList.remove('hidden');
    $('btnRetryEvents').onclick = () => loadEvents(true);
    els.homeStatus.textContent = 'Live events failed to load — check your connection and retry.';
  }
}

// --- stream picker + playback -----------------------------------------------

// --- fastest-play race -----------------------------------------------------
// Rank is measured LATENCY (resolve + manifest first-byte), never feed
// order. The race runs the first 3 available servers concurrently with
// a 5 s cap: the first to yield a manifest wins and plays immediately,
// the rest keep running in the background so their latencies still land
// for the picker and for failover order. A server with no measurement
// yet shows no latency value — never a fake number.
const RACE_CAP_MS = 5000;
const RACE_SERVERS = 3;

function buildEventOptions(ev) {
  const streams = Array.isArray(ev.streams) ? ev.streams : [];
  return streams.map((s, i) => ({
    label: s.title || ('Stream ' + (i + 1)),
    sub: s.stream_type || '',
    available: streamAvailable(s),
    latencyMs: null,
    fastest: false,
    failReason: null,
    _resolved: null,
    resolve: () => invoke('resolve_stream', { eventId: ev.id, streamId: s.id }),
  }));
}

// Measured first (fastest first), then available-but-unmeasured, then
// unavailable. Feed order only breaks ties between unmeasured servers.
function sortOptionsByLatency(options) {
  options.sort((a, b) => {
    if (a.available === false && b.available !== false) return 1;
    if (a.available !== false && b.available === false) return -1;
    if (a.latencyMs == null && b.latencyMs == null) return 0;
    if (a.latencyMs == null) return 1;
    if (b.latencyMs == null) return -1;
    return a.latencyMs - b.latencyMs;
  });
  return options;
}

function markFastest(options) {
  let best = null;
  options.forEach((o) => {
    o.fastest = false;
    if (o.available !== false && o.latencyMs != null && (!best || o.latencyMs < best.latencyMs)) best = o;
  });
  if (best) best.fastest = true;
}

async function raceStreams(options) {
  const racers = options.filter((o) => o.available !== false).slice(0, RACE_SERVERS);
  let winner = null;
  let settleWinner = null;
  const winnerP = new Promise((r) => { settleWinner = r; });
  const attempts = racers.map(async (opt) => {
    const start = performance.now();
    try {
      const resolved = await opt.resolve();
      const url = resolved && (resolved.proxy_url || resolved.url);
      if (!url) throw new Error('no stream URL');
      // Manifest first-byte through the loopback proxy (CORS *):
      // headers arriving proves the manifest, the body is cancelled
      // so nothing is downloaded twice.
      const ctrl = new AbortController();
      const timer = setTimeout(() => ctrl.abort(), RACE_CAP_MS);
      try {
        const resp = await fetch(url, { signal: ctrl.signal });
        if (resp.body && resp.body.cancel) { try { resp.body.cancel(); } catch (_) { /* ignore */ } }
        if (!resp.ok) throw new Error('manifest HTTP ' + resp.status);
      } finally { clearTimeout(timer); }
      opt._resolved = resolved;
      opt.latencyMs = Math.round(performance.now() - start);
      if (!winner) { winner = opt; settleWinner(opt); }
      return opt;
    } catch (e) {
      opt.failReason = shortFailReason(e);
      opt.latencyMs = null;
      return null;
    }
  });
  const done = Promise.allSettled(attempts).then(() => {
    sortOptionsByLatency(options);
    markFastest(options);
    return options;
  });
  const won = await Promise.race([
    winnerP,
    new Promise((r) => setTimeout(() => r(null), RACE_CAP_MS)),
  ]);
  return { winner: won, done };
}

// Background pre-resolve: hovering (or focusing) a match row starts the
// race early so a click usually only needs init + first segment. Cached
// per event for 60 s; a stale entry re-races on the next hover.
const prefetchCache = {};
function prefetchEvent(ev) {
  if (!ev || !ev.id) return null;
  const hit = prefetchCache[ev.id];
  if (hit && Date.now() - hit.at < 60000) return hit.promise;
  const options = buildEventOptions(ev);
  const p = raceStreams(options).catch(() => null);
  prefetchCache[ev.id] = { at: Date.now(), promise: p, options };
  return p;
}

async function playEventFastest(ev) {
  const streams = Array.isArray(ev.streams) ? ev.streams : [];
  if (!streams.length) {
    toast('No streams listed for this match yet.');
    return;
  }
  const title = `${(ev.team1 && ev.team1.name) || '?'} vs ${(ev.team2 && ev.team2.name) || '?'}`;
  const playCtx = {
    title,
    sub: `${(ev.tournament && ev.tournament.name) || ''} · ${fmtTime(ev)}`,
    isLive: (ev.status || '').toLowerCase() === 'live',
  };
  // No playable server at all: straight to the picker so the
  // unavailable marking (with its real cause) is visible.
  if (!streams.some(streamAvailable)) {
    openStreamPicker(title, buildEventOptions(ev), playCtx);
    return;
  }
  const hit = prefetchCache[ev.id];
  const options = (hit && Date.now() - hit.at < 60000) ? hit.options : buildEventOptions(ev);
  const raceP = (hit && Date.now() - hit.at < 60000) ? hit.promise : raceStreams(options);
  const race = await raceP.catch(() => null);
  const winner = race && race.winner;
  if (winner) {
    // Play now; when the stragglers settle, re-sort the player's list
    // by latency so failover tries the fastest remaining server next.
    if (race.done) race.done.then(() => { if (window.KriraPlayer) window.KriraPlayer.resortStreams(); });
    playStreams(playCtx.title, playCtx.sub, playCtx.isLive, options, options.indexOf(winner));
    return;
  }
  // Nothing yielded a manifest in 5 s: show the picker immediately
  // with the results so far (latencies where measured, failure reasons
  // where not) so the user can still try a server by hand; stragglers
  // re-render the picker when they settle.
  if (race && race.done) {
    race.done.then(() => {
      if (pickerState && pickerState.options === options) renderPickerRows();
    });
  } else { sortOptionsByLatency(options); markFastest(options); }
  openStreamPicker(title, options, playCtx);
}

function openEventStreams(ev) {
  playEventFastest(ev);
}

function openChannelStreams(ch) {
  const streams = Array.isArray(ch.streams) ? ch.streams : [];
  if (!streams.length) {
    toast('No streams listed for this channel yet.');
    return;
  }
  const chId = ch.id != null ? String(ch.id) : ch.name;
  const ordered = streams
    .map((s, i) => ({ s, i }))
    .sort((a, b) => (streamAvailable(b.s) - streamAvailable(a.s)) || (a.i - b.i));
  const opts = ordered.map(({ s, i }) => ({
    label: (s && s.title) || ('Stream ' + (i + 1)),
    sub: (s && s.stream_type) || '',
    available: streamAvailable(s),
    resolve: () => invoke('resolve_channel', { channelId: chId, streamIndex: i }),
  }));
  if (opts.length === 1 && opts[0].available) {
    playStreams(ch.name || 'Channel', '', true, opts, 0);
    return;
  }
  if (opts.length === 1 && !opts[0].available) {
    toast('This channel has no playable stream URL in the feed right now.');
    return;
  }
  openStreamPicker(ch.name || 'Channel', opts, { title: ch.name || 'Channel', sub: ch.category || '', isLive: true });
}

// Latency-ranked picker: fastest first, each row showing its measured
// latency beside its name ("DAZN 1 — 240ms") and the fastest carrying
// its badge. Servers with no measurement yet show no latency value.
let pickerState = null;

function renderPickerRows() {
  if (!pickerState) return;
  const { options, playCtx } = pickerState;
  els.streamOptions.innerHTML = '';
  options.forEach((opt) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'stream-opt' + (opt.available === false ? ' unavailable' : '') + (opt.fastest ? ' fastest' : '');
    const lat = fmtLatency(opt.latencyMs);
    b.innerHTML = `<span class="stream-opt-play" aria-hidden="true"><svg viewBox="0 0 24 24" width="13" height="13" fill="currentColor"><path d="M8 5.5v13c0 .8.9 1.3 1.6.9l10-6.5c.6-.4.6-1.4 0-1.8l-10-6.5c-.7-.4-1.6.1-1.6.9Z"/></svg></span><span class="stream-opt-label">${esc(opt.label)}</span>${opt.fastest ? '<span class="stream-opt-fastest">Fastest</span>' : ''}${lat ? `<span class="stream-opt-lat">${esc(lat)}</span>` : ''}${opt.available === false ? `<span class="stream-opt-unavail">Unavailable${opt.failReason ? ' — ' + esc(opt.failReason) : ''}</span>` : (opt.failReason ? `<span class="stream-opt-sub">Failed: ${esc(opt.failReason)}</span>` : (opt.sub ? `<span class="stream-opt-sub">${esc(opt.sub)}</span>` : ''))}`;
    if (opt.fastest) {
      const auto = document.createElement('span');
      auto.className = 'stream-opt-auto';
      auto.textContent = 'Auto-plays on click';
      b.appendChild(auto);
    }
    b.onclick = () => {
      // A tokenless server explains itself instead of failing on a
      // bare resolve error; the player never sees it.
      if (opt.available === false) {
        toast('“' + opt.label + '” ' + (opt.failReason ? opt.failReason : 'has no stream URL in the feed right now') + ' — pick an available server.');
        return;
      }
      els.streamModal.classList.add('hidden');
      pickerState = null;
      playStreams(playCtx.title, playCtx.sub, playCtx.isLive, options, options.indexOf(opt));
    };
    els.streamOptions.appendChild(b);
  });
}

function openStreamPicker(heading, options, playCtx) {
  const total = options.length;
  const available = options.filter((o) => o.available !== false).length;
  els.streamModalSub.textContent = heading + ` — ${available} of ${total} server${total === 1 ? '' : 's'} available`;
  pickerState = { options, playCtx };
  renderPickerRows();
  els.streamModal.classList.remove('hidden');
}

function playStreams(title, sub, isLive, streams, index) {
  window.KriraPlayer.setQualityPref(state.qualityPref, state.forceLow);
  window.KriraPlayer.open({ title, sub, isLive, streams, streamIndex: index || 0 });
}

// --- channels -----------------------------------------------------------------

function parseChannels(res) {
  const data = (res && res.data) || res || {};
  const categories = asArray(data.categories);
  const playlists = asArray(data.playlists);
  const channels = [];
  // Real feed: the categories carry the channels (each with streams);
  // the playlists are M3U lists, not channels.
  categories.forEach((cat) => {
    const catName = (cat && cat.name) || cat || '';
    asArray(cat && cat.channels).forEach((ch) => channels.push({ ...ch, category: ch.category || catName }));
  });
  // Mock / legacy shape: playlists carry the channels.
  if (!channels.length) {
    playlists.forEach((pl) => {
      if (pl && Array.isArray(pl.channels)) {
        pl.channels.forEach((ch) => channels.push({ ...ch, category: ch.category || pl.name || '' }));
      } else if (pl && pl.name) {
        channels.push(pl);
      }
    });
  }
  if (!channels.length) asArray(data.channels).forEach((ch) => channels.push(ch));
  if (!channels.length && Array.isArray(res)) res.forEach((ch) => channels.push(ch));
  const catNames = categories.map((c) => (c && c.name) || c).filter(Boolean);
  return { channels, categories: catNames.length ? [...new Set(catNames)] : [...new Set(channels.map((c) => c.category).filter(Boolean))].sort() };
}

function buildChannelChips() {
  els.channelChips.innerHTML = '';
  const mk = (value, label) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'chip' + (state.channelCategory === value ? ' active' : '');
    b.textContent = label;
    b.onclick = () => { state.channelCategory = value; buildChannelChips(); renderChannels(); };
    return b;
  };
  els.channelChips.appendChild(mk('all', 'All'));
  els.channelChips.appendChild(mk('__fav__', 'Favourites'));
  state.channelCategories.forEach((c) => els.channelChips.appendChild(mk(c, c)));
}

function filteredChannels() {
  const q = state.query.trim().toLowerCase();
  return state.channels.filter((ch) => {
    if (state.channelCategory === '__fav__' && !state.favourites.has('ch:' + (ch.id != null ? ch.id : ch.name))) return false;
    if (state.channelCategory !== 'all' && state.channelCategory !== '__fav__' && (ch.category || '') !== state.channelCategory) return false;
    if (state.favOnly && !state.favourites.has('ch:' + (ch.id != null ? ch.id : ch.name))) return false;
    if (q && !(ch.name || '').toLowerCase().includes(q)) return false;
    return true;
  });
}

function renderChannels() {
  const list = filteredChannels();
  els.channelEmpty.classList.toggle('hidden', list.length > 0 || !state.loaded.channels);
  els.channelGrid.innerHTML = '';
  list.slice(0, 400).forEach((ch) => {
    const key = 'ch:' + (ch.id != null ? ch.id : ch.name);
    const fav = state.favourites.has(key);
    const streams = Array.isArray(ch.streams) ? ch.streams : [];
    const card = document.createElement('button');
    card.type = 'button';
    card.className = 'card';
    const letter = esc((ch.name || '?').trim().charAt(0).toUpperCase());
    const logo = ch.logo
      ? `<img class="logo" src="${esc(ch.logo)}" alt="" loading="lazy" onerror="this.outerHTML='<span class=&quot;logo logo-fallback&quot;>${letter}</span>'">`
      : `<span class="logo logo-fallback">${letter}</span>`;
    card.innerHTML = `
      <span class="star ${fav ? 'fav' : ''}" data-star="${esc(key)}" title="Favourite">${fav ? '★' : '☆'}</span>
      <span class="logo-row">${logo}<span class="name">${esc(ch.name)}</span></span>
      <span class="meta">${ch.category ? `<span class="badge">${esc(ch.category)}</span>` : ''}<span>${esc(streamsLabel(streams))}</span></span>
      <span class="foot"><span class="play-hint">▶ Play</span></span>`;
    card.querySelector('[data-star]').addEventListener('click', (e) => {
      e.stopPropagation();
      if (state.favourites.has(key)) state.favourites.delete(key);
      else state.favourites.add(key);
      saveFavs();
      renderChannels();
    });
    card.addEventListener('click', () => openChannelStreams(ch));
    els.channelGrid.appendChild(card);
  });
  if (list.length > 400) {
    const more = document.createElement('p');
    more.className = 'muted';
    more.textContent = `Showing 400 of ${list.length} — narrow the search or pick a category to see the rest.`;
    els.channelGrid.appendChild(more);
  }
}

async function loadChannels(force) {
  showSkeletons(els.channelLoading, 12, 'skel-card');
  els.channelError.classList.add('hidden');
  els.channelStatus.textContent = 'Loading channels…';
  try {
    const res = await invoke('get_channels');
    const parsed = parseChannels(res);
    state.channels = parsed.channels;
    state.channelCategories = parsed.categories;
    state.loaded.channels = true;
    els.channelLoading.classList.add('hidden');
    buildChannelChips();
    renderChannels();
    els.channelStatus.textContent = `${state.channels.length} channels${MOCK ? ' · demo data (no desktop shell)' : ''}`;
  } catch (e) {
    els.channelLoading.classList.add('hidden');
    els.channelError.innerHTML = `Could not load channels: ${esc(e && e.message ? e.message : e)}<br><button class="btn primary" id="btnRetryChannels" type="button">Retry</button>`;
    els.channelError.classList.remove('hidden');
    $('btnRetryChannels').onclick = () => loadChannels(true);
    els.channelStatus.textContent = 'Channels failed to load — check your connection and retry.';
  }
}

// --- highlights --------------------------------------------------------------

function hlFields(h) {
  const t1 = (h.team1 && h.team1.name) || h.team1 || h.home || '';
  const t2 = (h.team2 && h.team2.name) || h.team2 || h.away || '';
  const title = h.title || h.name || (t1 && t2 ? `${t1} vs ${t2}` : 'Highlight');
  const tourn = (h.tournament && h.tournament.name) || h.tournament || h.league || '';
  const date = h.date || h.start_time_utc || h.created_at || '';
  const thumb = h.thumbnail || h.poster || h.image || (h.team1 && h.team1.logo) || '';
  return { t1, t2, title, tourn, date, thumb };
}

function renderHighlights() {
  const q = state.query.trim().toLowerCase();
  const list = state.highlights.filter((h) => {
    if (!q) return true;
    const f = hlFields(h);
    return [f.title, f.t1, f.t2, f.tourn].join(' ').toLowerCase().includes(q);
  });
  els.hlEmpty.classList.toggle('hidden', list.length > 0 || !state.loaded.highlights);
  els.hlGrid.innerHTML = '';
  list.forEach((h) => {
    const f = hlFields(h);
    const card = document.createElement('button');
    card.type = 'button';
    card.className = 'card hl-card';
    const letter = esc((f.title || '?').trim().charAt(0).toUpperCase());
    const thumb = f.thumb
      ? `<img class="hl-thumb" src="${esc(f.thumb)}" alt="" loading="lazy" onerror="this.outerHTML='<span class=&quot;hl-thumb logo-fallback&quot;>${letter}</span>'">`
      : `<span class="hl-thumb logo-fallback">${letter}</span>`;
    card.innerHTML = `
      ${thumb}
      <span class="name">${esc(f.title)}</span>
      <span class="meta">${f.tourn ? `<span class="badge">${esc(f.tourn)}</span>` : ''}${f.date ? `<span>${esc(String(f.date).slice(0, 10))}</span>` : ''}</span>
      ${f.t1 && f.t2 ? `<span class="meta">${esc(f.t1)} vs ${esc(f.t2)}</span>` : ''}`;
    // Tap a highlight to play it (resolve_highlight -> MP4 via the
    // player). Highlights without an id have nothing to resolve.
    card.addEventListener('click', () => {
      const hid = h.id != null ? String(h.id) : '';
      if (!hid) { toast('This highlight has no playable video.'); return; }
      playStreams(f.title, f.tourn || '', false,
        [{ label: 'Highlight', resolve: () => invoke('resolve_highlight', { highlightId: hid }) }], 0);
    });
    els.hlGrid.appendChild(card);
  });
}

async function loadHighlights(force) {
  showSkeletons(els.hlLoading, 8, 'skel-card');
  els.hlError.classList.add('hidden');
  els.hlStatus.textContent = 'Loading highlights…';
  try {
    const res = await invoke('get_highlights');
    state.highlights = asArray(res);
    state.loaded.highlights = true;
    els.hlLoading.classList.add('hidden');
    renderHighlights();
    els.hlStatus.textContent = `${state.highlights.length} highlights${MOCK ? ' · demo data (no desktop shell)' : ''}`;
  } catch (e) {
    els.hlLoading.classList.add('hidden');
    els.hlError.innerHTML = `Could not load highlights: ${esc(e && e.message ? e.message : e)}<br><button class="btn primary" id="btnRetryHl" type="button">Retry</button>`;
    els.hlError.classList.remove('hidden');
    $('btnRetryHl').onclick = () => loadHighlights(true);
    els.hlStatus.textContent = 'Highlights failed to load — check your connection and retry.';
  }
}

// --- scores -------------------------------------------------------------------

function scoreFields(m) {
  // Real feed (API-Sports shape): teams {home, away} with .name, goals
  // {home, away}, league {name, round}, status {long, short, elapsed}.
  // The legacy shape (team1/team2, score1/score2, status string,
  // tournament string) is accepted too.
  const home = (m.teams && m.teams.home) || m.team1 || m.home_team || m.home || '';
  const away = (m.teams && m.teams.away) || m.team2 || m.away_team || m.away || '';
  const t1 = (home && home.name) || home || '';
  const t2 = (away && away.name) || away || '';
  const goals = m.goals || {};
  const s1 = m.score1 != null ? String(m.score1)
    : (goals.home != null ? String(goals.home)
    : (m.home_score != null ? String(m.home_score)
    : (m.score && m.score.home != null ? String(m.score.home) : '')));
  const s2 = m.score2 != null ? String(m.score2)
    : (goals.away != null ? String(goals.away)
    : (m.away_score != null ? String(m.away_score)
    : (m.score && m.score.away != null ? String(m.score.away) : '')));
  const scoreText = m.score_text || (typeof m.score === 'string' ? m.score : '');
  let status = '';
  if (typeof m.status === 'string') status = m.status;
  else if (m.status && typeof m.status === 'object') {
    status = m.status.long || m.status.short || '';
    if (m.status.elapsed != null && status) status += ' · ' + m.status.elapsed + "'";
  } else status = m.state || '';
  const league = m.league || m.tournament || '';
  const tournName = (league && league.name) || league || '';
  const round = (m.league && m.league.round) || '';
  return { t1, t2, s1, s2, scoreText, status, tourn: tournName + (round ? ' · ' + round : '') };
}

function renderScores() {
  const list = state.scoresCache[state.scoreSport] || [];
  els.scoreEmpty.classList.toggle('hidden', list.length > 0);
  els.scoreList.innerHTML = '';
  list.forEach((m) => {
    const f = scoreFields(m);
    const row = document.createElement('div');
    row.className = 'score-row';
    const score = f.scoreText && typeof f.scoreText === 'string'
      ? `<span class="score-text">${esc(f.scoreText)}</span>`
      : `<span class="score-num"><b>${esc(f.s1 || '–')}</b><span class="score-sep">–</span><b>${esc(f.s2 || '–')}</b></span>`;
    row.innerHTML = `
      <span class="score-teams"><span class="team-name">${esc(f.t1)}</span><span class="ev-vs">vs</span><span class="team-name">${esc(f.t2)}</span></span>
      ${score}
      <span class="score-meta">${f.tourn ? `<span class="badge">${esc(f.tourn)}</span>` : ''}${f.status ? `<span class="score-status">${esc(f.status)}</span>` : ''}</span>`;
    els.scoreList.appendChild(row);
  });
}

async function loadScores(force) {
  const sport = state.scoreSport;
  if (!force && state.scoresCache[sport]) { renderScores(); return; }
  showSkeletons(els.scoreLoading, 6, 'skel-row');
  els.scoreError.classList.add('hidden');
  els.scoreStatus.textContent = 'Loading scores…';
  try {
    const res = await invoke('get_scores', { sport });
    let list = asArray(res);
    if (!list.length && res && typeof res === 'object' && !Array.isArray(res)) {
      list = asArray(res[sport]) || asArray(res.matches) || [];
    }
    state.scoresCache[sport] = list;
    els.scoreLoading.classList.add('hidden');
    renderScores();
    els.scoreStatus.textContent = `${list.length} ${sport} score${list.length === 1 ? '' : 's'}${MOCK ? ' · demo data (no desktop shell)' : ''}`;
  } catch (e) {
    els.scoreLoading.classList.add('hidden');
    els.scoreError.innerHTML = `Could not load scores: ${esc(e && e.message ? e.message : e)}<br><button class="btn primary" id="btnRetryScores" type="button">Retry</button>`;
    els.scoreError.classList.remove('hidden');
    $('btnRetryScores').onclick = () => loadScores(true);
    els.scoreStatus.textContent = 'Scores failed to load — check your connection and retry.';
  }
}

// --- refresh / settings --------------------------------------------------------

async function refreshAll() {
  els.refresh.disabled = true;
  els.refresh.classList.add('spinning');
  try {
    await invoke('refresh_feeds').catch(() => {});
    state.loaded = { home: false, channels: false, highlights: false, scores: false };
    state.scoresCache = {};
    await loadEvents(true);
    if (state.tab === 'channels') await loadChannels(true);
    if (state.tab === 'highlights') await loadHighlights(true);
    if (state.tab === 'scores') await loadScores(true);
    toast('Feeds refreshed.');
  } finally {
    els.refresh.disabled = false;
    els.refresh.classList.remove('spinning');
  }
}

function applySettingsToPlayer() {
  if (window.KriraPlayer) window.KriraPlayer.setQualityPref(state.qualityPref, state.forceLow);
}

// --- wiring -------------------------------------------------------------------

els.tabs.forEach((b) => b.addEventListener('click', () => switchTab(b.dataset.tab)));
els.statusSeg.querySelectorAll('.seg-btn').forEach((b) => b.addEventListener('click', () => {
  state.statusFilter = b.dataset.status;
  els.statusSeg.querySelectorAll('.seg-btn').forEach((x) => x.classList.toggle('active', x === b));
  renderEvents();
}));
els.scoreSeg.querySelectorAll('.seg-btn').forEach((b) => b.addEventListener('click', () => {
  state.scoreSport = b.dataset.sport;
  els.scoreSeg.querySelectorAll('.seg-btn').forEach((x) => x.classList.toggle('active', x === b));
  loadScores(false);
}));
els.search.addEventListener('input', (e) => {
  state.query = e.target.value;
  if (state.tab === 'home') renderEvents();
  else if (state.tab === 'channels') renderChannels();
  else if (state.tab === 'highlights') renderHighlights();
});
els.favFilter.addEventListener('click', () => {
  state.favOnly = !state.favOnly;
  els.favFilter.classList.toggle('active', state.favOnly);
  els.favFilter.setAttribute('aria-pressed', String(state.favOnly));
  if (state.tab === 'home') renderEvents();
  else if (state.tab === 'channels') renderChannels();
});
els.refresh.addEventListener('click', refreshAll);
els.btnCloseStreams.addEventListener('click', () => { els.streamModal.classList.add('hidden'); pickerState = null; });
els.streamModal.addEventListener('click', (e) => { if (e.target === els.streamModal) { els.streamModal.classList.add('hidden'); pickerState = null; } });
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !els.streamModal.classList.contains('hidden')) { els.streamModal.classList.add('hidden'); pickerState = null; }
  else if (e.key === 'Escape' && isSearchOpen()) setSearchOpen(false);
});

els.qualityPref.value = state.qualityPref;
els.forceLow.checked = state.forceLow;
els.qualityPref.addEventListener('change', () => {
  state.qualityPref = els.qualityPref.value;
  localStorage.setItem('krira.quality', state.qualityPref);
  applySettingsToPlayer();
  toast('Preferred quality: ' + (state.qualityPref === 'auto' ? 'Auto' : state.qualityPref + 'p'));
});
els.forceLow.addEventListener('change', () => {
  state.forceLow = els.forceLow.checked;
  localStorage.setItem('krira.forceLow', state.forceLow ? '1' : '0');
  applySettingsToPlayer();
  toast(state.forceLow ? 'Force low quality on' : 'Force low quality off');
});

// --- start --------------------------------------------------------------------

(async () => {
  try {
    state.version = await invoke('app_version');
  } catch { /* keep the default */ }
  els.appVersion.textContent = 'v' + state.version;
  els.aboutVersion.textContent = state.version;
  try {
    state.config = await invoke('get_config').catch(() => null);
    if (state.config) {
      state.dynamicKeysRequired = state.config.dynamic_keys_required === true;
      state.dynamicKeysAvailable = state.config.dynamic_keys_available !== false;
    }
  } catch { /* optional */ }
  await loadEvents(false);
})();
