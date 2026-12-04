// VertexTV — renderer.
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
      return Promise.resolve({ app_name: 'VertexTV', dynamic_keys_required: false, dynamic_keys_available: true });
    case 'app_version':
      return Promise.resolve('0.4.1');
    case 'resolve_stream':
    case 'resolve_channel': {
      const u = new URLSearchParams(location.search).get('mockStream');
      if (u) return Promise.resolve({ proxy_url: u, title: 'Mock stream', stream_type: 'hls' });
      return Promise.reject(new Error('mock: no ?mockStream= given'));
    }
    case 'refresh_feeds':
      return Promise.resolve({ status: 'ok' });
    case 'iptv_list_playlists':
      return Promise.resolve([{
        id: 'mock-pl', kind: 'm3u', title: 'Sample IPTV', url: 'https://example.invalid/sample.m3u',
        username: '', enabled: true, use_default_ua: true, user_agent: '', update_interval: 'daily',
        enable_channels: true, enable_movies: false, enable_series: false, stream_type: 'm3u8',
        archive_duration: 'auto', load_epg: true, use_all_guides: true, count: 3, movie_count: 0,
        series_count: 0, updated_at: now, created_at: now, expires_at: null, status: null,
        epg_urls: [], server_timezone: null, allowed_formats: ['m3u8'],
      }]);
    case 'iptv_browse':
      return Promise.resolve({
        playlist: {
          id: 'mock-pl', kind: 'm3u', title: 'Sample IPTV', url: 'https://example.invalid/sample.m3u',
          username: '', enabled: true, use_default_ua: true, user_agent: '', update_interval: 'daily',
          enable_channels: true, enable_movies: false, enable_series: false, stream_type: 'm3u8',
          archive_duration: 'auto', load_epg: true, use_all_guides: true, count: 3, movie_count: 0,
          series_count: 0, updated_at: now, created_at: now, expires_at: null, status: null,
          epg_urls: [], server_timezone: null, allowed_formats: ['m3u8'],
        },
        groups: [['News', 2], ['Sports', 1]],
        channels: [
          { id: 'ch-0', name: 'Sample News 1', logo: '', group: 'News', epg_id: '', kind: 'live' },
          { id: 'ch-1', name: 'Sample News 2', logo: '', group: 'News', epg_id: '', kind: 'live' },
          { id: 'ch-2', name: 'Sample Sports 1', logo: '', group: 'Sports', epg_id: '', kind: 'live' },
        ],
        movies: [], series: [], total: 3,
      });
    case 'iptv_add_m3u':
    case 'iptv_add_m3u_text':
      return Promise.resolve({
        id: 'mock-pl', kind: 'm3u', title: (args && args.title) || 'Sample IPTV',
        url: (args && args.url) || '', username: '', enabled: !args || args.enabled !== false, use_default_ua: true,
        user_agent: '', update_interval: 'daily', enable_channels: true, enable_movies: false,
        enable_series: false, stream_type: 'm3u8', archive_duration: 'auto', load_epg: true,
        use_all_guides: true, count: 3, movie_count: 0, series_count: 0, updated_at: now,
        created_at: now, expires_at: null, status: null, epg_urls: [],
        server_timezone: null, allowed_formats: ['m3u8'],
      });
    case 'iptv_add_xtream':
      return Promise.resolve({
        id: 'mock-xt', kind: 'xtream', title: (args && args.form && args.form.title) || 'Xtream',
        url: (args && args.form && args.form.server) || '', username: (args && args.form && args.form.username) || '',
        enabled: true, use_default_ua: true, user_agent: '', update_interval: 'daily',
        enable_channels: true, enable_movies: true, enable_series: true, stream_type: 'ts',
        archive_duration: 'auto', load_epg: true, use_all_guides: true, count: 2, movie_count: 1,
        series_count: 1, updated_at: now, created_at: now, expires_at: now + 86400 * 30,
        status: 'active', epg_urls: [], server_timezone: null, allowed_formats: ['m3u8', 'ts'],
      });
    case 'iptv_update_m3u':
      return Promise.resolve({
        id: (args && args.id) || 'mock-pl', kind: 'm3u', title: (args && args.title) || 'Sample IPTV',
        url: (args && args.url) || '', username: '', enabled: !args || args.enabled !== false, use_default_ua: !(args && args.userAgent),
        user_agent: (args && args.userAgent) || '', update_interval: 'daily', enable_channels: true,
        enable_movies: false, enable_series: false, stream_type: 'm3u8', archive_duration: 'auto',
        load_epg: true, use_all_guides: true, count: 3, movie_count: 0, series_count: 0,
        updated_at: now, created_at: now, expires_at: null, status: null, epg_urls: [],
        server_timezone: null, allowed_formats: ['m3u8'],
      });
    case 'iptv_update_xtream': {
      const f = (args && args.form) || {};
      return Promise.resolve({
        id: (args && args.id) || 'mock-xt', kind: 'xtream', title: f.title || 'Xtream',
        url: f.server || '', username: f.username || '',
        enabled: f.enabled !== false, use_default_ua: f.use_default_ua !== false, user_agent: '',
        update_interval: f.update_interval || 'daily',
        enable_channels: f.enable_channels !== false, enable_movies: f.enable_movies !== false,
        enable_series: f.enable_series !== false, stream_type: f.stream_type || 'ts',
        archive_duration: f.archive_duration || 'auto', load_epg: f.load_epg !== false,
        use_all_guides: f.use_all_guides !== false, count: 2, movie_count: 1,
        series_count: 1, updated_at: now, created_at: now, expires_at: now + 86400 * 30,
        status: 'active', epg_urls: [], server_timezone: null, allowed_formats: ['m3u8', 'ts'],
      });
    }
    case 'iptv_restore_free_iptv':
      return Promise.resolve({
        id: 'mock-free', kind: 'm3u', title: 'Free IPTV',
        url: 'https://example.invalid/free.m3u', username: '', enabled: true,
        use_default_ua: true, user_agent: '', update_interval: 'weekly',
        enable_channels: true, enable_movies: false, enable_series: false,
        stream_type: 'm3u8', archive_duration: 'auto', load_epg: true,
        use_all_guides: true, count: 3, movie_count: 0, series_count: 0,
        updated_at: now, created_at: now, expires_at: null, status: null,
        epg_urls: [], server_timezone: null, allowed_formats: ['m3u8'],
        is_free_iptv: true,
      });
    case 'iptv_delete_playlist':
      return Promise.resolve(null);
    case 'iptv_set_playlist_enabled':
      return Promise.resolve({ id: args.id, enabled: args.enabled });
    case 'iptv_refresh_playlist':
      return Promise.resolve({ id: args.id, updated_at: now });
    case 'iptv_epg':
      return Promise.resolve([]);
    case 'iptv_series_episodes':
      return Promise.resolve([]);
    case 'iptv_resolve_channel': {
      const u = new URLSearchParams(location.search).get('mockStream');
      if (u) return Promise.resolve({ proxy_url: u, title: 'Mock IPTV stream', stream_type: 'hls' });
      return Promise.reject(new Error('mock: no ?mockStream= given'));
    }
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
  sideTabs: document.querySelectorAll('#sidebar .side-item[data-tab]'),
  channelSearch: $('channelSearch'),
  channelSearchClear: $('channelSearchClear'),
  iptvSearch: $('iptvSearch'),
  iptvSearchClear: $('iptvSearchClear'),
  btnTheme: $('btnTheme'),
  btnSidebarToggle: $('btnSidebarToggle'),
  favFilter: $('btnFavFilter'),
  refresh: $('btnRefresh'),
  sideMatches: $('sideMatches'),
  countLive: $('countLive'),
  countUpcoming: $('countUpcoming'),
  countEnded: $('countEnded'),
  sideVersion: $('sideVersion'),
  topbar: $('topbar'),
  tbWinControls: $('tbWinControls'),
  tbWinMin: $('tb-win-min'),
  tbWinMax: $('tb-win-max'),
  tbWinClose: $('tb-win-close'),
  btnBack: $('btnBack'),
  btnForward: $('btnForward'),
  aboutVersion: $('aboutVersion'),
  // home
  sportChips: $('sportChips'),
  homeStatus: $('homeStatus'),
  homeLoading: $('homeLoading'),
  homeError: $('homeError'),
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
  toast: $('toast'),
  // feed health banner (degraded feed only — v0.3.1 removed the
  // dynamic-keys note; the limitation is no longer announced)
  feedBanner: $('feedBanner'),
  // iptv (v0.3.3)
  iptvStatus: $('iptvStatus'),
  iptvError: $('iptvError'),
  iptvListBody: $('iptvListBody'),
  iptvRestore: $('iptvRestore'),
  iptvEmpty: $('iptvEmpty'),
  iptvList: $('iptvList'),
  iptvFormM3u: $('iptvFormM3u'),
  iptvFormXtream: $('iptvFormXtream'),
  iptvBrowse: $('iptvBrowse'),
  iptvBrowseTitle: $('iptvBrowseTitle'),
  iptvBrowseStatus: $('iptvBrowseStatus'),
  iptvBrowseError: $('iptvBrowseError'),
  iptvBrowseBody: $('iptvBrowseBody'),
  iptvSeg: $('iptvSeg'),
  m3uName: $('m3uName'),
  m3uUrl: $('m3uUrl'),
  m3uFile: $('m3uFile'),
  m3uUa: $('m3uUa'),
  m3uEnabled: $('m3uEnabled'),
  m3uError: $('m3uError'),
  xtName: $('xtName'),
  xtUser: $('xtUser'),
  xtPass: $('xtPass'),
  xtServer: $('xtServer'),
  xtDefaultUa: $('xtDefaultUa'),
  xtEnabled: $('xtEnabled'),
  xtInterval: $('xtInterval'),
  xtEnableChannels: $('xtEnableChannels'),
  xtEnableMovies: $('xtEnableMovies'),
  xtEnableSeries: $('xtEnableSeries'),
  xtStreamType: $('xtStreamType'),
  xtArchive: $('xtArchive'),
  xtLoadEpg: $('xtLoadEpg'),
  xtAllGuides: $('xtAllGuides'),
  xtError: $('xtError'),
};

const VIEWS = { home: 'view-home', channels: 'view-channels', highlights: 'view-highlights', scores: 'view-scores', iptv: 'view-iptv', settings: 'view-settings' };

/* One-time localStorage key migration (v0.4.0 rename): copy each legacy
   krira.* value to its vertex.* key when the new key is absent. This
   only helps when the webview profile survived the rename (dev/mock
   runs in a browser); with the new app identifier the shipped app gets
   a fresh webview profile, so favourites/theme/quality start empty
   there. IPTV playlists migrate on the Rust side instead (main.rs). */
function migrateLegacyKeys(keys) {
  for (const key of keys) {
    try {
      if (localStorage.getItem('vertex.' + key) === null) {
        const legacy = localStorage.getItem('krira.' + key);
        if (legacy !== null) localStorage.setItem('vertex.' + key, legacy);
      }
    } catch { /* private mode */ }
  }
}
migrateLegacyKeys(['favs', 'quality', 'forceLow', 'theme']);

const state = {
  tab: 'home',
  events: { live: [], upcoming: [], ended: [] },
  serverTime: null,
  mirrorServerTime: null,
  eventsFetchedAt: 0,
  statusFilter: 'live',
  sportFilter: 'all',
  channelQuery: '',
  favOnly: false,
  favourites: new Set(JSON.parse(localStorage.getItem('vertex.favs') || '[]')),
  channels: [],
  channelCategories: [],
  channelCategory: 'all',
  highlights: [],
  scoresCache: {},
  heroScores: {}, // sport -> get_scores list, feeding the row scores
  rowScoreIndex: {}, // sport -> Map("normA|normB" -> score record), for row scores
  scoreSport: 'football',
  version: '0.4.1',
  expandedGroups: new Set(), // league names expanded past the 5-row cap
  loaded: { home: false, channels: false, highlights: false, scores: false, iptv: false },
  // IPTV (v0.3.3): saved playlists, the open browser playlist, the
  // Channels/Movies/Series tab, the expanded category row, and the
  // now/next EPG fetched per channel (Xtream only).
  iptv: {
    playlists: [],
    browse: null, // { playlist, groups, channels, movies, series, total }
    kind: 'live',
    openGroup: null, // group title, or '__all__'
    query: '', // playlist-browser search (name filter, all categories)
    openSeries: null, // series id with its episodes expanded
    episodes: {}, // series id -> [episodes]
    epg: {}, // channel id -> [programmes]
    editing: null, // playlist id open in an edit form, null when adding
  },
  qualityPref: localStorage.getItem('vertex.quality') || 'auto',
  forceLow: localStorage.getItem('vertex.forceLow') === '1',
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
   Persisted as vertex.theme in localStorage. */
const THEME_KEY = 'vertex.theme';
const THEME_SVG = {
  sun: '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>',
  moon: '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8Z"/></svg>',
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

/* --- sidebar collapse (AniStation hamburger) ------------------------------
   The titlebar hamburger collapses the 248px sidebar to the 76px
   icon rail (body.sidebar-collapsed); the choice persists as
   vertex.sidebarCollapsed and the boot script in index.html applies
   it before first paint. */
function syncSidebarToggle() {
  if (!els.btnSidebarToggle) return;
  els.btnSidebarToggle.setAttribute('aria-expanded',
    String(!document.body.classList.contains('sidebar-collapsed')));
}
if (els.btnSidebarToggle) {
  syncSidebarToggle();
  els.btnSidebarToggle.addEventListener('click', () => {
    const collapsed = document.body.classList.toggle('sidebar-collapsed');
    try { localStorage.setItem('vertex.sidebarCollapsed', collapsed ? '1' : '0'); } catch { /* private mode */ }
    syncSidebarToggle();
  });
}

/* --- page search boxes (2026-12-04) ----------------------------------------
   The titlebar search is gone (user order). Search now lives on the
   pages that have something to filter: Channels (right of the category
   chips) and the IPTV playlist browser (right of the Channels /
   Movies / Series tabs). Live filter as he types; the clear button
   and Escape both empty the box and restore the unfiltered list.
   Home / Highlights no longer have a search — the titlebar pill was
   their only one. */
function wirePageSearch(input, clearBtn, onChange) {
  if (!input) return;
  const sync = () => { if (clearBtn) clearBtn.classList.toggle('hidden', !input.value); };
  input.addEventListener('input', () => { sync(); onChange(input.value); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && input.value) {
      e.stopPropagation();
      input.value = '';
      sync();
      onChange('');
    }
  });
  if (clearBtn) clearBtn.addEventListener('click', () => {
    input.value = '';
    sync();
    onChange('');
    input.focus();
  });
  sync();
}
function clearPageSearch(input, clearBtn) {
  if (input) input.value = '';
  if (clearBtn) clearBtn.classList.add('hidden');
}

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
  min: '<svg viewBox="0 0 12 12" width="10" height="10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2 6h8"/></svg>',
  max: '<svg viewBox="0 0 12 12" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="1.5" width="9" height="9" rx="1"/></svg>',
  restore: '<svg viewBox="0 0 12 12" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="1.5" y="4.5" width="6" height="6" rx="1"/><path d="M4 4.5v-3h6v6h-2.5"/></svg>',
  close: '<svg viewBox="0 0 24 24" width="10" height="10" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M5 5l14 14M19 5 5 19"/></svg>',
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
      // Maximise in player mode routes to fullscreen (AniStation app.js
      // pattern): in the player the maximise button is a fullscreen
      // entry, like F and the title-bar double-click. Outside the
      // player the plain toggleMaximize still applies.
      if (window.VertexPlayer && window.VertexPlayer.isPlayerOpen && window.VertexPlayer.isPlayerOpen()) {
        window.VertexPlayer.toggleFullscreen();
        return;
      }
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
    // Title-bar double-click in the player = fullscreen (AniStation),
    // not maximise — same entry as F and the maximise button.
    if (window.VertexPlayer && window.VertexPlayer.isPlayerOpen && window.VertexPlayer.isPlayerOpen()) {
      window.VertexPlayer.toggleFullscreen();
      return;
    }
    const w = tbWindow();
    if (!w) return;
    try { await w.toggleMaximize(); await syncTbWinMax(); syncTbWinMaxSoon(); } catch { /* no window api */ }
  });
}

function saveFavs() {
  localStorage.setItem('vertex.favs', JSON.stringify([...state.favourites]));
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

// Favourite star (AniStation ICO.star / starFill paths): outline when
// off, filled amber when on — SVG, never a text glyph.
function starSvg(fav) {
  const d = 'M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01L12 2z';
  return fav
    ? `<svg viewBox="0 0 24 24" width="19" height="19" fill="currentColor" aria-hidden="true"><path d="${d}"/></svg>`
    : `<svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round" aria-hidden="true"><path d="${d}"/></svg>`;
}

// Play triangle for card hints — drawn SVG, never the U+25B6 glyph
// (it can present as an emoji; no-emoji rule).
const PLAY_SVG = '<svg viewBox="0 0 24 24" width="11" height="11" fill="currentColor" aria-hidden="true" style="vertical-align:-1px"><path d="M8 5.14v13.72c0 .8.87 1.3 1.56.88l10.5-6.86a1.04 1.04 0 0 0 0-1.76L9.56 4.26A1.04 1.04 0 0 0 8 5.14z"/></svg>';

function teamLogo(team, cls) {
  const name = (team && team.name) || '?';
  const letter = esc(name.trim().charAt(0).toUpperCase() || '?');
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
  els.sideTabs.forEach((b) => b.classList.toggle('active', b.dataset.tab === tab));
  // The sidebar MATCHES section filters home events only, so it hides
  // on the other tabs; the Favourites item stays everywhere.
  const homeOnly = tab === 'home';
  if (els.sideMatches) els.sideMatches.classList.toggle('hidden', !homeOnly);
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
  if (tab === 'iptv') {
    showIptvSub('list');
    if (!state.loaded.iptv) loadIptvPlaylists();
    else renderIptvList();
  }
  // Live list: refetch on entering the Live tab when the last fetch is
  // over a minute old, so newly live matches and newly added servers
  // appear without waiting out the 1-hour disk cache.
  if (tab === 'home') {
    if (!state.loaded.home || Date.now() - state.eventsFetchedAt > 60000) loadEvents(true);
    else renderEvents();
  }
  if (tab === 'channels') renderChannels();
}

/* --- view history: back / forward (v0.3.2) --------------------------------
   The top bar's back / forward buttons walk the app's view history:
   home / channels / highlights / scores / settings, and the player.
   Entries are {kind:'view', tab} or {kind:'player', play} where play is
   the exact playStreams() argument set, so Forward re-opens the same
   stream. The player is an overlay, not a tab: opening it pushes an
   entry, and closing it (its own back button, mini close, or the
   top-bar Back) steps the pointer back to the view underneath — the
   list was never un-rendered, so no tab switch is needed on close.
   There is at most ONE player entry in the stack: opening a second
   stream (possible from mini mode, where the lists stay clickable)
   replaces the first. A history step never records itself (applyNav),
   and clicking the already-active tab is not a navigation (goTab). */
const navStack = [{ kind: 'view', tab: 'home' }];
let navIdx = 0;
let suppressOnClose = false;

function syncNavButtons() {
  if (els.btnBack) els.btnBack.disabled = navIdx <= 0;
  if (els.btnForward) els.btnForward.disabled = navIdx >= navStack.length - 1;
}

function openPlayerEntry(play) {
  window.VertexPlayer.setQualityPref(state.qualityPref, state.forceLow);
  window.VertexPlayer.open({ title: play.title, sub: play.sub, isLive: play.isLive, streams: play.streams, streamIndex: play.index || 0, reconnect: !!play.reconnect });
}

// Drop the (single) player entry wherever it sits — opening a new
// stream supersedes the old one, so Back never re-opens it. (A player
// close is different: onPlayerClosed steps back but keeps the entry
// for Forward — see below.)
function removePlayerEntry() {
  const at = navStack.findIndex((e) => e.kind === 'player');
  if (at < 0) return;
  navStack.splice(at, 1);
  if (at <= navIdx) navIdx--;
  syncNavButtons();
}

function applyNav(entry) {
  if (entry.kind === 'player') {
    openPlayerEntry(entry.play);
    syncNavButtons();
    return;
  }
  // Stepping back to a view closes the FULL player if it is open —
  // with suppression, so P.onClose does not step the pointer a second
  // time. Mini mode is exempt: the corner player keeps playing while
  // the user browses, and a tab click there must not kill it.
  if (window.VertexPlayer && window.VertexPlayer.isPlayerOpen && window.VertexPlayer.isPlayerOpen()) {
    suppressOnClose = true;
    try { window.VertexPlayer.close(); } finally { suppressOnClose = false; }
  }
  switchTab(entry.tab);
  syncNavButtons();
}

function pushNav(entry) {
  if (entry.kind === 'player') removePlayerEntry();
  navStack.length = navIdx + 1;
  navStack.push(entry);
  navIdx++;
  applyNav(entry);
}

function goTab(tab) {
  // Clicking the already-active tab re-renders (existing behaviour)
  // but is not a navigation — no duplicate history entry.
  if (tab === state.tab && navStack[navIdx] && navStack[navIdx].kind === 'view' && navStack[navIdx].tab === tab) {
    switchTab(tab);
    return;
  }
  pushNav({ kind: 'view', tab });
}

function goBack() {
  if (navIdx <= 0) return;
  navIdx--;
  applyNav(navStack[navIdx]);
}

function goForward() {
  if (navIdx >= navStack.length - 1) return;
  navIdx++;
  applyNav(navStack[navIdx]);
}

// The player's own close paths (its back button, mini close) are a
// Back step. Two cases: if the player entry is CURRENT, step the
// pointer back but KEEP the entry — Forward must be able to re-open
// it. If it is NOT current (the user navigated on in mini mode and
// then closed the mini player), the entry is stale and is removed,
// so Back never re-opens a dead player.
// (applyNav's own close is suppressed — see suppressOnClose.)
function onPlayerClosed() {
  if (suppressOnClose) return;
  const at = navStack.findIndex((e) => e.kind === 'player');
  if (at < 0) return;
  if (at === navIdx) navIdx--;
  else {
    navStack.splice(at, 1);
    if (at < navIdx) navIdx--;
  }
  syncNavButtons();
}
if (window.VertexPlayer) window.VertexPlayer.onClose = onPlayerClosed;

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

// Sidebar MATCHES rows are the Live / Upcoming / Ended filter (the
// v0.2.0 status pills moved here in v0.3.1). Same filter, same
// render — only the control moved.
function setStatusFilter(status) {
  state.statusFilter = status;
  document.querySelectorAll('.side-match').forEach((x) => x.classList.toggle('active', x.dataset.status === status));
  renderEvents();
}

// Sidebar count badges show the live feed totals, not the filtered
// view — the numbers in the crop (21 / 593 / 38) are feed counts.
function updateMatchCounts() {
  if (els.countLive) els.countLive.textContent = state.events.live.length;
  if (els.countUpcoming) els.countUpcoming.textContent = state.events.upcoming.length;
  if (els.countEnded) els.countEnded.textContent = state.events.ended.length;
}

function filteredEvents() {
  const list = state.events[state.statusFilter] || [];
  return list.filter((ev) => {
    if (state.favOnly && !state.favourites.has('ev:' + ev.id)) return false;
    if (state.sportFilter !== 'all' && ((ev.sport && ev.sport.name) || 'Other') !== state.sportFilter) return false;
    return true;
  });
}

// --- row scores (v0.3.1 mini-cards) --------------------------------------
// The events feed carries no scores, so each row's big score comes
// from the Scores feed, joined on team names. Exact-name index per
// sport (O(1) per row, so a 600-row Upcoming list stays cheap); live
// rows fall back to the fuzzy join, since a live score is the one
// users watch.
function buildScoreIndex(list) {
  const idx = new Map();
  (list || []).forEach((m) => {
    const f = scoreFields(m);
    const a = normName(f.t1);
    const b = normName(f.t2);
    if (!a || !b) return;
    idx.set(a + '|' + b, m);
    idx.set(b + '|' + a, m);
  });
  return idx;
}

function rowScoreFor(ev) {
  const sport = heroScoreSport(ev);
  const list = state.heroScores[sport];
  if (!list) return null;
  const idx = state.rowScoreIndex[sport];
  let m = null;
  if (idx) {
    const a = normName(ev.team1 && ev.team1.name);
    const b = normName(ev.team2 && ev.team2.name);
    m = (a && b) ? (idx.get(a + '|' + b) || null) : null;
  }
  // Live rows get the fuzzy join too — the exact index misses when
  // the feeds spell a team differently ("Man City" vs
  // "Manchester City"). Upcoming/ended lists are big, so they stay
  // exact-only; their rows show kickoff / FT without a score.
  if (!m && (ev.status || '').toLowerCase() === 'live') m = findScoreMatch(ev, list);
  if (!m) return null;
  const f = scoreFields(m);
  const elapsed = m.status && typeof m.status === 'object' ? m.status.elapsed : null;
  const clockMatch = String(f.status || '').match(/(\d+)'/);
  const clock = elapsed != null ? elapsed + "'" : (clockMatch ? clockMatch[0] : '');
  return { s1: f.s1, s2: f.s2, scoreText: f.scoreText, clock };
}

// Prefetch the Scores feed for every sport once the events land, so
// row scores fill in without blocking the first render. Best-effort:
// a sport that fails just leaves its rows unscored.
async function ensureRowScores() {
  await Promise.all(['football', 'cricket', 'other'].map(async (sport) => {
    if (state.heroScores[sport]) return;
    try {
      const list = asArray(await invoke('get_scores', { sport }));
      state.heroScores[sport] = list;
      state.rowScoreIndex[sport] = buildScoreIndex(list);
    } catch { state.heroScores[sport] = []; }
  }));
  if (state.tab === 'home' && state.loaded.home) renderEvents();
}

function fmtKickoffTime(ev) {
  const ts = ev.start_timestamp ? ev.start_timestamp * 1000
    : ev.start_time_utc ? Date.parse(ev.start_time_utc) : NaN;
  if (!isFinite(ts)) return '—';
  return new Date(ts).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

// --- stream availability ---------------------------------------------------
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
// degraded upstream and no client-side retry will fix it. (v0.3.1: the
// dynamic-keys note is gone — that limitation is no longer announced,
// some servers just stay unplayable silently.)
function updateFeedBanner() {
  const liveStreams = state.events.live.flatMap((ev) => (Array.isArray(ev.streams) ? ev.streams : []));
  const { total, available } = streamAvailability(liveStreams);
  const notes = [];
  if (state.events.live.length > 0 && total > 0 && available === 0) {
    notes.push('Feed degraded: the live matches list ' + total + ' server' + (total === 1 ? '' : 's') + ' but none has a playable stream URL right now. This is an upstream feed problem — try again later.');
  }
  if (!notes.length) {
    els.feedBanner.classList.add('hidden');
    els.feedBanner.textContent = '';
    return;
  }
  els.feedBanner.textContent = notes.join(' ');
  els.feedBanner.classList.remove('hidden');
}

// The Scores-feed join (findScoreMatch + heroScoreSport) is shared
// by the row scores above — the rows are the only consumer now that
// the hero is gone (v0.3.1). A miss leaves the row unscored — never a
// guessed number.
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

// Mini-card rows (v0.3.1, from the user's LIVE NOW rail; v0.3.1: a
// 2-per-row grid inside each league group): every match in every
// list — Live, Upcoming, Ended, every league group — is the same
// card: crest circles + two team names stacked on the left, a BIG
// score on the right, clock • streams underneath the score. Live
// shows the score (or dashes when the Scores feed has no join);
// upcoming shows the kickoff time instead of a score; ended shows
// the final score (or FT).
const GROUP_CAP = 5;

function renderEvents() {
  const list = filteredEvents();
  els.homeEmpty.classList.toggle('hidden', list.length > 0 || !state.loaded.home);
  els.eventList.innerHTML = '';
  updateMatchCounts();
  // v0.3.1: no hero — every match renders as a grid card below.
  const rows = list;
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
    const rowsEl = document.createElement('div');
    rowsEl.className = 'event-rows';
    const expanded = state.expandedGroups.has(name);
    const shown = expanded ? g.items : g.items.slice(0, GROUP_CAP);
    shown.forEach((ev) => {
      const row = document.createElement('button');
      row.type = 'button';
      row.className = 'event-row';
      const streams = Array.isArray(ev.streams) ? ev.streams : [];
      const fav = state.favourites.has('ev:' + ev.id);
      const status = (ev.status || '').toLowerCase();
      const isLive = status === 'live' || state.statusFilter === 'live';
      const isEnded = status === 'ended' || status === 'finished' || status === 'ft';
      const rs = rowScoreFor(ev);
      // Meta is built from parts and joined, so a missing clock never
      // leaves a doubled separator ("LIVE • • 1 stream").
      const sep = '<span class="mc-sep">•</span>';
      let big = '';
      let meta = '';
      if (isLive) {
        big = (rs && /^-?\d+$/.test((rs.s1 || '').trim()) && /^-?\d+$/.test((rs.s2 || '').trim()))
          ? `${esc(rs.s1)} – ${esc(rs.s2)}`
          : (rs && rs.scoreText ? esc(rs.scoreText) : '– –');
        const parts = ['<span class="mc-live"><span class="live-dot"></span>LIVE</span>'];
        if (rs && rs.clock) parts.push(`<span>${esc(rs.clock)}</span>`);
        parts.push(`<span>${esc(streamsLabel(streams))}</span>`);
        meta = parts.join(sep);
      } else if (isEnded) {
        big = (rs && /^-?\d+$/.test((rs.s1 || '').trim()) && /^-?\d+$/.test((rs.s2 || '').trim()))
          ? `${esc(rs.s1)} – ${esc(rs.s2)}`
          : (rs && rs.scoreText ? esc(rs.scoreText) : 'FT');
        meta = ['<span>FT</span>', `<span>${esc(streamsLabel(streams))}</span>`].join(sep);
      } else {
        big = esc(fmtKickoffTime(ev));
        meta = [`<span>${esc(fmtTime(ev))}</span>`, `<span>${esc(streamsLabel(streams))}</span>`].join(sep);
      }
      // Nameless events (snooker, darts) show tournament + sport
      // instead of two blank team names — the feed has nothing else.
      const t1name = (ev.team1 && ev.team1.name) || '';
      const t2name = (ev.team2 && ev.team2.name) || '';
      const nameless = !t1name && !t2name;
      const line1 = nameless ? ((ev.tournament && ev.tournament.name) || 'Live event') : t1name;
      const line2 = nameless ? ((ev.sport && ev.sport.name) || '') : t2name;
      row.innerHTML = `
        <span class="mc-crests">${teamLogo(ev.team1, 'mc-crest')}${teamLogo(ev.team2, 'mc-crest')}</span>
        <span class="mc-teams">
          <span class="mc-team"><span class="team-name">${esc(line1)}</span></span>
          ${line2 ? `<span class="mc-team"><span class="team-name">${esc(line2)}</span></span>` : ''}
        </span>
        <span class="mc-right">
          <span class="mc-score">${big}</span>
          <span class="mc-meta">${meta}</span>
        </span>
        <span class="star ${fav ? 'fav' : ''}" data-star="ev:${esc(ev.id)}" title="Favourite">${starSvg(fav)}</span>`;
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
      rowsEl.appendChild(row);
    });
    gh.appendChild(rowsEl);
    // A2 "View all": groups longer than the cap show the rest on
    // demand instead of rendering hundreds of rows up front.
    if (g.items.length > GROUP_CAP) {
      const va = document.createElement('button');
      va.type = 'button';
      va.className = 't-viewall';
      va.textContent = expanded ? 'Show less' : `View all (${g.items.length}) ›`;
      va.addEventListener('click', () => {
        if (state.expandedGroups.has(name)) state.expandedGroups.delete(name);
        else state.expandedGroups.add(name);
        renderEvents();
      });
      gh.appendChild(va);
    }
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
      (MOCK ? ' · demo data (no desktop shell)' : '');
    // Row scores fill in once the Scores feed answers; the first
    // render already happened above, this re-renders with scores.
    ensureRowScores();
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
      // A hard block (403/404 on the manifest) means this server is
      // known-dead for this match: it sorts last and is never picked
      // as the best while an alternative exists. It is NOT deleted —
      // when it is the only server, playOptions still tries it in the
      // player (the probe is a plain fetch, not the player's own
      // resolve). A timeout or other transient failure keeps the
      // server listed, sorted last — it may still play when tried
      // directly.
      if (/blocked \(403\)|not found \(404\)/.test(opt.failReason)) opt.available = false;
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

// --- direct play (v0.3.1) + instant player (v0.3.1) ----------------------
// Match click plays directly with the best server — there is no stream
// picker any more. INSTANT PLAYER: the shell opens SYNCHRONOUSLY in
// the click handler (playStreams → VertexPlayer.open unhides the root
// before its first await) — the latency race NEVER gates the shell.
// The race keeps running behind the spinner: when it settles, the
// player's list is re-sorted by measured latency (resortStreams) so
// failover tries the fastest remaining server next. The 5 s cap only
// bounds the race, never the shell. Servers known failed/blocked
// (403/404 in the race) are already marked unavailable and are
// skipped both here and by the player's failover.
async function playOptions(options, playCtx, racePromise) {
  sortOptionsByLatency(options);
  markFastest(options);
  let first = options.findIndex((o) => o.available !== false);
  if (first < 0) {
    // Every server is known-blocked — still try the least-bad one in
    // the player instead of giving up here: the race probe is a plain
    // manifest fetch, not the player's own resolve, so a 403 there
    // does not prove the player cannot play it. If it truly fails,
    // the player's failover / error overlay handles it.
    if (!options.length) {
      toast('No playable streams listed right now.');
      return;
    }
    first = 0;
  }
  // Open NOW — before the race settles. The player starts resolving
  // `first` immediately; the race fills in latencies behind it.
  playStreams(playCtx.title, playCtx.sub, playCtx.isLive, options, first);
  if (racePromise) {
    racePromise.catch(() => null).then((race) => {
      if (race && race.done) {
        race.done.then(() => { if (window.VertexPlayer) window.VertexPlayer.resortStreams(); });
      }
    });
  }
}

async function playEventFastest(ev) {
  const streams = Array.isArray(ev.streams) ? ev.streams : [];
  if (!streams.length) {
    toast('No streams listed for this match yet.');
    return;
  }
  const t1name = (ev.team1 && ev.team1.name) || '';
  const t2name = (ev.team2 && ev.team2.name) || '';
  const title = (t1name && t2name) ? `${t1name} vs ${t2name}`
    : ((ev.tournament && ev.tournament.name) || 'Live event');
  const playCtx = {
    title,
    sub: `${(ev.tournament && ev.tournament.name) || ''} · ${fmtTime(ev)}`,
    isLive: (ev.status || '').toLowerCase() === 'live',
  };
  if (!streams.some(streamAvailable)) {
    toast('No playable streams listed for this match yet.');
    return;
  }
  const hit = prefetchCache[ev.id];
  const fresh = hit && Date.now() - hit.at < 60000;
  const options = fresh ? hit.options : buildEventOptions(ev);
  const raceP = fresh ? hit.promise : raceStreams(options);
  await playOptions(options, playCtx, raceP);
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
  // Multi-stream channels play directly too (v0.3.1): race the
  // servers, play the fastest, fail over inside the player.
  playOptions(opts, { title: ch.name || 'Channel', sub: ch.category || '', isLive: true }, raceStreams(opts));
}

// The resolved server list is handed to the player whole (sorted by
// measured latency, winner first): server switching stays available
// inside the player settings, and its failover walks the same list.
// Opening the player is a history step (v0.3.2): the play arguments
// are stored on the stack so Forward re-opens this same stream.
function playStreams(title, sub, isLive, streams, index, opts) {
  pushNav({ kind: 'player', play: { title, sub, isLive, streams, index: index || 0, reconnect: !!(opts && opts.reconnect) } });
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
  const q = state.channelQuery.trim().toLowerCase();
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
      <span class="star ${fav ? 'fav' : ''}" data-star="${esc(key)}" title="Favourite">${starSvg(fav)}</span>
      <span class="logo-row">${logo}<span class="name">${esc(ch.name)}</span></span>
      <span class="meta">${ch.category ? `<span class="badge">${esc(ch.category)}</span>` : ''}<span>${esc(streamsLabel(streams))}</span></span>
      <span class="foot"><span class="play-hint">${PLAY_SVG} Play</span></span>`;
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
  const list = state.highlights;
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

// --- IPTV (v0.3.3) ------------------------------------------------------------
// The user's own M3U / Xtream Codes playlists. Playlists persist in
// the Rust app-data file (vertex_iptv.json) and survive restarts;
// channels are fetched fresh on open/refresh and live only in Rust
// memory. Playback reuses the existing player (playStreams) —
// resolve goes through iptv_resolve_channel, which registers a
// loopback proxy session exactly like resolve_channel. Passwords are
// never logged here: the form value is passed straight to the invoke
// and never stored in state or localStorage.

function fmtDateTime(ts) {
  if (!ts) return '';
  const d = new Date(ts * 1000);
  if (isNaN(d.getTime())) return '';
  return d.toLocaleString([], { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });
}

function showIptvSub(which) {
  els.iptvList.classList.toggle('hidden', which !== 'list');
  els.iptvFormM3u.classList.toggle('hidden', which !== 'm3u');
  els.iptvFormXtream.classList.toggle('hidden', which !== 'xtream');
  els.iptvBrowse.classList.toggle('hidden', which !== 'browse');
}

function iptvExpiryLine(pl) {
  const updated = pl.updated_at ? fmtDateTime(pl.updated_at) : '';
  const parts = [];
  if (updated) parts.push('Updated: ' + updated);
  if (pl.expires_at) parts.push('expires: ' + fmtDateTime(pl.expires_at));
  else if (pl.kind === 'xtream') parts.push('no expiry reported');
  return parts.join(', ');
}

function iptvStatusLine() {
  const n = state.iptv.playlists.length;
  return n
    ? `${n} playlist${n === 1 ? '' : 's'}${MOCK ? ' · demo data (no desktop shell)' : ''}`
    : 'No playlists yet.';
}

async function loadIptvPlaylists() {
  els.iptvError.classList.add('hidden');
  els.iptvStatus.textContent = 'Loading playlists…';
  try {
    const list = await invoke('iptv_list_playlists');
    state.iptv.playlists = Array.isArray(list) ? list : [];
    state.loaded.iptv = true;
    renderIptvList();
    els.iptvStatus.textContent = iptvStatusLine();
  } catch (e) {
    els.iptvError.textContent = 'Could not load playlists: ' + esc(e && e.message ? e.message : e);
    els.iptvError.classList.remove('hidden');
    els.iptvStatus.textContent = 'Playlists failed to load.';
  }
}

function renderIptvList() {
  const list = state.iptv.playlists;
  els.iptvEmpty.classList.toggle('hidden', list.length > 0);
  // Restore Free IPTV row: only while no playlist is the seeded one.
  // Rust flags it (is_free_iptv, matched by normalised URL), so a
  // renamed copy counts as present and is never duplicated. The row
  // starts hidden in the HTML and render only runs after a load, so
  // it never flashes before the playlists are known.
  els.iptvRestore.classList.toggle('hidden', list.some((p) => p.is_free_iptv));
  els.iptvListBody.innerHTML = '';
  list.forEach((pl) => {
    const row = document.createElement('div');
    row.className = 'iptv-row';
    row.setAttribute('role', 'button');
    row.tabIndex = 0;
    const expired = pl.status === 'expired';
    const inactive = pl.status === 'inactive';
    row.innerHTML = `
      <span class="iptv-row-main">
        <span class="iptv-row-name">${esc(pl.title)}
          ${pl.kind === 'xtream' ? '<span class="badge">Xtream</span>' : '<span class="badge">M3U</span>'}
          ${expired ? '<span class="iptv-badge-exp">Expired</span>' : ''}
          ${inactive ? '<span class="iptv-badge-exp">Inactive</span>' : ''}
          ${pl.enabled ? '' : '<span class="iptv-badge-off">Off</span>'}
        </span>
        <span class="iptv-row-sub">${esc(pl.url || 'File import')}</span>
        <span class="iptv-row-sub">${esc(iptvExpiryLine(pl))}${pl.count ? ` · ${pl.count} channel${pl.count === 1 ? '' : 's'}` : ''}${pl.movie_count ? ` · ${pl.movie_count} movies` : ''}${pl.series_count ? ` · ${pl.series_count} series` : ''}</span>
      </span>
      <button class="btn iptv-row-btn iptv-edit-btn" type="button" data-iptv-edit="${esc(pl.id)}"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/></svg>Edit</button>
      <button class="btn iptv-row-btn" type="button" data-iptv-refresh="${esc(pl.id)}">Refresh</button>
      <button class="btn iptv-row-btn" type="button" data-iptv-delete="${esc(pl.id)}">Delete</button>`;
    row.addEventListener('click', (e) => {
      if (e.target.closest('[data-iptv-edit], [data-iptv-refresh], [data-iptv-delete]')) return;
      openIptvBrowse(pl.id);
    });
    row.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.target.closest('button, input, label')) openIptvBrowse(pl.id);
    });
    row.querySelector('[data-iptv-edit]').addEventListener('click', (e) => {
      e.stopPropagation();
      openIptvEdit(pl);
    });
    row.querySelector('[data-iptv-refresh]').addEventListener('click', async (e) => {
      e.stopPropagation();
      const btn = e.currentTarget;
      btn.disabled = true;
      btn.textContent = 'Refreshing…';
      try {
        const updated = await invoke('iptv_refresh_playlist', { id: pl.id });
        Object.assign(pl, updated);
        renderIptvList();
        toast(`Refreshed — ${pl.count} channels.`);
      } catch (err) {
        btn.disabled = false;
        btn.textContent = 'Refresh';
        toast('Refresh failed: ' + (err && err.message ? err.message : err));
      }
    });
    const delBtn = row.querySelector('[data-iptv-delete]');
    delBtn.addEventListener('click', async (e) => {
      e.stopPropagation();
      // Two-step delete: first click arms, second confirms.
      if (!delBtn.dataset.armed) {
        delBtn.dataset.armed = '1';
        delBtn.textContent = 'Confirm delete?';
        setTimeout(() => { delete delBtn.dataset.armed; delBtn.textContent = 'Delete'; }, 4000);
        return;
      }
      try {
        await invoke('iptv_delete_playlist', { id: pl.id });
        state.iptv.playlists = state.iptv.playlists.filter((p) => p.id !== pl.id);
        renderIptvList();
        els.iptvStatus.textContent = iptvStatusLine();
        toast('Playlist deleted.');
      } catch (err) {
        toast('Delete failed: ' + (err && err.message ? err.message : err));
      }
    });
    els.iptvListBody.appendChild(row);
  });
}

async function openIptvBrowse(id) {
  els.iptvBrowseError.classList.add('hidden');
  els.iptvBrowseStatus.textContent = 'Loading channels…';
  els.iptvBrowseBody.innerHTML = '';
  showIptvSub('browse');
  try {
    const data = await invoke('iptv_browse', { id });
    state.iptv.browse = data;
    state.iptv.kind = 'live';
    state.iptv.query = '';
    clearPageSearch(els.iptvSearch, els.iptvSearchClear);
    state.iptv.openGroup = null;
    state.iptv.openSeries = null;
    state.iptv.episodes = {};
    renderIptvBrowse();
  } catch (e) {
    els.iptvBrowseError.textContent = 'Could not open playlist: ' + esc(e && e.message ? e.message : e);
    els.iptvBrowseError.classList.remove('hidden');
    els.iptvBrowseStatus.textContent = '';
  }
}

function iptvNowNext(progs) {
  if (!Array.isArray(progs) || !progs.length) return '';
  const now = Math.floor(Date.now() / 1000);
  const cur = progs.find((p) => p.start_timestamp <= now && now < p.end_timestamp);
  const next = progs.find((p) => p.start_timestamp > now);
  const parts = [];
  if (cur) parts.push('Now: ' + cur.title);
  if (next) parts.push('Next: ' + next.title);
  return parts.join(' · ');
}

function iptvChannelCard(ch, kind, playlistTitle) {
  const card = document.createElement('button');
  card.type = 'button';
  card.className = 'card';
  const letter = esc((ch.name || '?').trim().charAt(0).toUpperCase());
  const logo = ch.logo
    ? `<img class="logo" src="${esc(ch.logo)}" alt="" loading="lazy" onerror="this.outerHTML='<span class=&quot;logo logo-fallback&quot;>${letter}</span>'">`
    : `<span class="logo logo-fallback">${letter}</span>`;
  card.innerHTML = `
    <span class="logo-row">${logo}<span class="name">${esc(ch.name)}</span></span>
    <span class="meta">${ch.group ? `<span class="badge">${esc(ch.group)}</span>` : ''}<span>${PLAY_SVG} Play</span></span>
    <span class="iptv-epg" id="epg-${esc(ch.id)}"></span>`;
  card.addEventListener('click', () => playIptvItem(ch, kind, playlistTitle));
  return card;
}

function playIptvItem(item, kind, playlistTitle) {
  const isLive = kind === 'live';
  const sub = playlistTitle + (item.group ? ' · ' + item.group : '');
  // Custom IPTV is single-stream: no failover target exists, so the
  // player gets `reconnect` — a dropped stream re-resolves in place
  // with backoff (fresh proxy session) instead of dropping to the
  // error page until the user backs out and reopens it by hand.
  playStreams(item.name || 'Channel', sub, isLive,
    [{ label: item.name || 'Stream', resolve: () => invoke('iptv_resolve_channel', { playlistId: state.iptv.browse.playlist.id, itemId: item.id, kind }) }], 0,
    { reconnect: true });
}

// Fetch now/next EPG for the channels of one expanded group (Xtream
// only, load-EPG on): up to 8 channels, best-effort — a channel with
// no guide data simply shows no line. The spans are filled in place
// so the list does not re-render (and lose its scroll position).
async function fetchIptvEpgForGroup(groupChannels) {
  const browse = state.iptv.browse;
  if (!browse || browse.playlist.kind !== 'xtream' || !browse.playlist.load_epg) return;
  for (const ch of groupChannels.slice(0, 8)) {
    if (state.iptv.epg[ch.id]) continue;
    try {
      const progs = await invoke('iptv_epg', { playlistId: browse.playlist.id, channelId: ch.id });
      state.iptv.epg[ch.id] = Array.isArray(progs) ? progs : [];
      const span = document.getElementById('epg-' + ch.id);
      if (span) span.textContent = iptvNowNext(state.iptv.epg[ch.id]);
    } catch { /* no guide for this channel — leave the line empty */ }
  }
}

function renderIptvBrowse() {
  const browse = state.iptv.browse;
  if (!browse) return;
  const pl = browse.playlist;
  els.iptvBrowseTitle.textContent = pl.title;
  els.iptvSeg.querySelectorAll('.seg-btn').forEach((b) => b.classList.toggle('active', b.dataset.kind === state.iptv.kind));
  const q = state.iptv.query.trim().toLowerCase();
  const matchQ = (ch) => !q || (ch.name || '').toLowerCase().includes(q);
  els.iptvBrowseBody.innerHTML = '';
  if (state.iptv.kind === 'live') {
    els.iptvBrowseStatus.textContent = `${browse.total} channels · ${pl.kind === 'xtream' ? 'Xtream Codes' : 'M3U'}${pl.expires_at ? ' · expires ' + fmtDateTime(pl.expires_at) : ''}`;
    if (q) {
      const hits = browse.channels.filter(matchQ);
      if (!hits.length) {
        const p = document.createElement('p');
        p.className = 'muted empty';
        p.textContent = `No channels match “${state.iptv.query.trim()}”.`;
        els.iptvBrowseBody.appendChild(p);
      } else {
        const grid = document.createElement('div');
        grid.className = 'grid';
        const shown = hits.slice(0, 400);
        shown.forEach((ch) => grid.appendChild(iptvChannelCard(ch, 'live', pl.title)));
        els.iptvBrowseBody.appendChild(grid);
        fetchIptvEpgForGroup(shown);
        if (hits.length > 400) {
          const more = document.createElement('p');
          more.className = 'muted';
          more.textContent = `Showing 400 of ${hits.length} matches — keep typing to narrow the search.`;
          els.iptvBrowseBody.appendChild(more);
        }
      }
    } else {
      const allRow = document.createElement('button');
      allRow.type = 'button';
      allRow.className = 'iptv-cat' + (state.iptv.openGroup === '__all__' ? ' open' : '');
      allRow.innerHTML = `<span class="iptv-cat-name">All channels</span><span class="iptv-cat-count">${browse.total}</span><span class="iptv-cat-chev">›</span>`;
      allRow.addEventListener('click', () => {
        state.iptv.openGroup = state.iptv.openGroup === '__all__' ? null : '__all__';
        renderIptvBrowse();
      });
      els.iptvBrowseBody.appendChild(allRow);
      if (state.iptv.openGroup === '__all__') {
        const grid = document.createElement('div');
        grid.className = 'grid';
        grid.style.marginBottom = '12px';
        const chans = browse.channels.filter(matchQ).slice(0, 400);
        chans.forEach((ch) => grid.appendChild(iptvChannelCard(ch, 'live', pl.title)));
        els.iptvBrowseBody.appendChild(grid);
        fetchIptvEpgForGroup(chans);
      }
      browse.groups.forEach(([group, count]) => {
        const row = document.createElement('button');
        row.type = 'button';
        row.className = 'iptv-cat' + (state.iptv.openGroup === group ? ' open' : '');
        row.innerHTML = `<span class="iptv-cat-name">${esc(group)}</span><span class="iptv-cat-count">${count}</span><span class="iptv-cat-chev">›</span>`;
        row.addEventListener('click', () => {
          state.iptv.openGroup = state.iptv.openGroup === group ? null : group;
          renderIptvBrowse();
        });
        els.iptvBrowseBody.appendChild(row);
        if (state.iptv.openGroup === group) {
          const grid = document.createElement('div');
          grid.className = 'grid';
          grid.style.marginBottom = '12px';
          const chans = browse.channels.filter((ch) => ch.group === group && matchQ(ch));
          chans.forEach((ch) => grid.appendChild(iptvChannelCard(ch, 'live', pl.title)));
          els.iptvBrowseBody.appendChild(grid);
          fetchIptvEpgForGroup(chans);
        }
      });
      if (!browse.channels.length) {
        const p = document.createElement('p');
        p.className = 'muted empty';
        p.textContent = 'No channels in this playlist.';
        els.iptvBrowseBody.appendChild(p);
      }
    }
  } else if (state.iptv.kind === 'movie') {
    els.iptvBrowseStatus.textContent = `${browse.movies.length} movies`;
    if (!browse.movies.length) {
      const p = document.createElement('p');
      p.className = 'muted empty';
      p.textContent = pl.kind === 'xtream'
        ? 'No movies — the panel returned none, or movies are disabled for this playlist.'
        : 'M3U playlists have no movies section.';
      els.iptvBrowseBody.appendChild(p);
    } else {
      const hits = browse.movies.filter(matchQ);
      if (!hits.length) {
        const p = document.createElement('p');
        p.className = 'muted empty';
        p.textContent = `No movies match “${state.iptv.query.trim()}”.`;
        els.iptvBrowseBody.appendChild(p);
      } else {
        const grid = document.createElement('div');
        grid.className = 'grid';
        hits.forEach((m) => grid.appendChild(iptvChannelCard(m, 'movie', pl.title)));
        els.iptvBrowseBody.appendChild(grid);
      }
    }
  } else {
    els.iptvBrowseStatus.textContent = `${browse.series.length} series`;
    if (!browse.series.length) {
      const p = document.createElement('p');
      p.className = 'muted empty';
      p.textContent = pl.kind === 'xtream'
        ? 'No series — the panel returned none, or series are disabled for this playlist.'
        : 'M3U playlists have no series section.';
      els.iptvBrowseBody.appendChild(p);
    } else if (q && !browse.series.some(matchQ)) {
      const p = document.createElement('p');
      p.className = 'muted empty';
      p.textContent = `No series match “${state.iptv.query.trim()}”.`;
      els.iptvBrowseBody.appendChild(p);
    } else {
      browse.series.filter(matchQ).forEach((s) => {
        const row = document.createElement('button');
        row.type = 'button';
        row.className = 'iptv-cat' + (state.iptv.openSeries === s.id ? ' open' : '');
        row.innerHTML = `<span class="iptv-cat-name">${esc(s.name)}</span>${s.group ? `<span class="iptv-cat-count">${esc(s.group)}</span>` : ''}<span class="iptv-cat-chev">›</span>`;
        row.addEventListener('click', async () => {
          if (state.iptv.openSeries === s.id) {
            state.iptv.openSeries = null;
            renderIptvBrowse();
            return;
          }
          state.iptv.openSeries = s.id;
          renderIptvBrowse();
          try {
            const eps = await invoke('iptv_series_episodes', { playlistId: pl.id, seriesId: s.id });
            state.iptv.episodes[s.id] = Array.isArray(eps) ? eps : [];
          } catch {
            state.iptv.episodes[s.id] = [];
          }
          if (state.iptv.openSeries === s.id) renderIptvBrowse();
        });
        els.iptvBrowseBody.appendChild(row);
        if (state.iptv.openSeries === s.id) {
          const eps = state.iptv.episodes[s.id];
          const wrap = document.createElement('div');
          wrap.className = 'iptv-ep-list';
          if (!eps) {
            wrap.innerHTML = '<p class="muted">Loading episodes…</p>';
          } else if (!eps.length) {
            wrap.innerHTML = '<p class="muted">No episodes returned for this series.</p>';
          } else {
            eps.forEach((ep) => {
              const b = document.createElement('button');
              b.type = 'button';
              b.className = 'iptv-ep-row';
              b.innerHTML = `<span class="iptv-cat-name">S${ep.season} E${ep.episode} — ${esc(ep.title)}</span><span class="iptv-cat-chev"><svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="vertical-align:-3px"><path d="m9 6 6 6-6 6"/></svg></span>`;
              b.addEventListener('click', () => playIptvItem({ id: ep.id, name: `${s.name} — ${ep.title}`, group: `Season ${ep.season}` }, 'series', pl.title));
              wrap.appendChild(b);
            });
          }
          els.iptvBrowseBody.appendChild(wrap);
        }
      });
    }
  }
  // Restore already-fetched EPG lines after a re-render.
  Object.entries(state.iptv.epg).forEach(([id, progs]) => {
    const span = document.getElementById('epg-' + id);
    if (span) span.textContent = iptvNowNext(progs);
  });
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
  if (window.VertexPlayer) window.VertexPlayer.setQualityPref(state.qualityPref, state.forceLow);
}

// --- wiring -------------------------------------------------------------------

els.sideTabs.forEach((b) => b.addEventListener('click', () => goTab(b.dataset.tab)));
document.querySelectorAll('.side-match').forEach((b) => b.addEventListener('click', () => setStatusFilter(b.dataset.status)));
els.scoreSeg.querySelectorAll('.seg-btn').forEach((b) => b.addEventListener('click', () => {
  state.scoreSport = b.dataset.sport;
  els.scoreSeg.querySelectorAll('.seg-btn').forEach((x) => x.classList.toggle('active', x === b));
  loadScores(false);
}));
wirePageSearch(els.channelSearch, els.channelSearchClear, (value) => {
  state.channelQuery = value;
  renderChannels();
});
wirePageSearch(els.iptvSearch, els.iptvSearchClear, (value) => {
  state.iptv.query = value;
  if (state.iptv.browse) renderIptvBrowse();
});
els.favFilter.addEventListener('click', () => {
  // Favourites lives in the sidebar on every tab. From another tab it
  // jumps home and turns the filter on; on Home it toggles.
  const toHome = state.tab !== 'home';
  if (toHome) goTab('home');
  state.favOnly = toHome ? true : !state.favOnly;
  els.favFilter.classList.toggle('active', state.favOnly);
  els.favFilter.setAttribute('aria-pressed', String(state.favOnly));
  if (state.tab === 'home') renderEvents();
  else if (state.tab === 'channels') renderChannels();
});
els.refresh.addEventListener('click', refreshAll);
if (els.btnBack) els.btnBack.addEventListener('click', goBack);
if (els.btnForward) els.btnForward.addEventListener('click', goForward);
els.qualityPref.value = state.qualityPref;
els.forceLow.checked = state.forceLow;
els.qualityPref.addEventListener('change', () => {
  state.qualityPref = els.qualityPref.value;
  localStorage.setItem('vertex.quality', state.qualityPref);
  applySettingsToPlayer();
  toast('Preferred quality: ' + (state.qualityPref === 'auto' ? 'Auto' : state.qualityPref + 'p'));
});
els.forceLow.addEventListener('change', () => {
  state.forceLow = els.forceLow.checked;
  localStorage.setItem('vertex.forceLow', state.forceLow ? '1' : '0');
  applySettingsToPlayer();
  toast(state.forceLow ? 'Force low quality on' : 'Force low quality off');
});

// --- IPTV wiring (v0.3.3) -----------------------------------------------------
// The two "add" buttons open the matching form; the empty-state
// buttons do the same. Each playlist row's Edit button opens the SAME
// form prefilled (openIptvEdit) with editing wording — state.iptv
// .editing holds the playlist id, null when adding. Forms validate in
// Rust (M3U fetch + parse, Xtream get_account_info) and report the
// error inline — nothing is stored until the server answers, so a
// failed edit leaves the stored playlist untouched, and Cancel never
// invokes anything. The Xtream password is never sent to this
// frontend: the edit form starts it blank, blank keeps the stored
// password, a typed one replaces it. The typed value is passed
// straight to the invoke; it is never kept in state or localStorage.

function iptvSetSelect(el, value, fallback) {
  el.value = [...el.options].some((o) => o.value === value) ? value : fallback;
}

// Reset both forms to their "New" state: blank fields, default
// options, add wording. Runs before an add form opens (so a cancelled
// edit never leaks its prefill into a new playlist) and after a save.
function iptvResetForms() {
  state.iptv.editing = null;
  els.m3uName.value = '';
  els.m3uUrl.value = '';
  els.m3uUa.value = '';
  els.m3uEnabled.checked = true;
  els.m3uFile.value = '';
  $('m3uFileRow').classList.remove('hidden');
  $('m3uFormTitle').textContent = 'New M3U playlist';
  $('btnM3uSave').textContent = 'Add playlist';
  $('btnM3uCancel').textContent = 'Back';
  els.xtName.value = '';
  els.xtUser.value = '';
  els.xtPass.value = '';
  els.xtPass.placeholder = '';
  $('xtPassDesc').textContent = 'Stored on this computer only, never shown or logged.';
  els.xtServer.value = '';
  els.xtDefaultUa.checked = true;
  els.xtEnabled.checked = true;
  els.xtInterval.value = 'daily';
  els.xtEnableChannels.checked = true;
  els.xtEnableMovies.checked = true;
  els.xtEnableSeries.checked = true;
  els.xtStreamType.value = 'ts';
  els.xtArchive.value = 'auto';
  els.xtLoadEpg.checked = true;
  els.xtAllGuides.checked = true;
  $('xtFormTitle').textContent = 'New Xtream Codes playlist';
  $('btnXtreamSave').textContent = 'Check account & add playlist';
  $('btnXtreamCancel').textContent = 'Back';
}

function iptvShowForm(which) {
  iptvResetForms();
  els.m3uError.classList.add('hidden');
  els.xtError.classList.add('hidden');
  showIptvSub(which);
}

// Edit: the same form as New, prefilled from the playlist's public
// view (which never carries a password). Free IPTV edits like any
// other M3U playlist; if its URL is edited away from the seeded one,
// the Restore Free IPTV row may reappear — by design.
function openIptvEdit(pl) {
  iptvResetForms();
  state.iptv.editing = pl.id;
  els.m3uError.classList.add('hidden');
  els.xtError.classList.add('hidden');
  if (pl.kind === 'xtream') {
    els.xtName.value = pl.title || '';
    els.xtUser.value = pl.username || '';
    // Always blank: blank keeps the stored password on save.
    els.xtPass.value = '';
    els.xtPass.placeholder = 'Leave blank to keep current password';
    $('xtPassDesc').textContent = 'Leave blank to keep the current password. Stored on this computer only, never shown or logged.';
    els.xtServer.value = pl.url || '';
    els.xtDefaultUa.checked = pl.use_default_ua !== false;
    els.xtEnabled.checked = pl.enabled !== false;
    iptvSetSelect(els.xtInterval, pl.update_interval, 'daily');
    els.xtEnableChannels.checked = pl.enable_channels !== false;
    els.xtEnableMovies.checked = pl.enable_movies !== false;
    els.xtEnableSeries.checked = pl.enable_series !== false;
    iptvSetSelect(els.xtStreamType, pl.stream_type, 'ts');
    iptvSetSelect(els.xtArchive, pl.archive_duration, 'auto');
    els.xtLoadEpg.checked = pl.load_epg !== false;
    els.xtAllGuides.checked = pl.use_all_guides !== false;
    $('xtFormTitle').textContent = 'Edit Xtream Codes playlist';
    $('btnXtreamSave').textContent = 'Save changes';
    $('btnXtreamCancel').textContent = 'Cancel';
    showIptvSub('xtream');
  } else {
    els.m3uName.value = pl.title || '';
    els.m3uUrl.value = pl.url || '';
    els.m3uUa.value = pl.user_agent || '';
    els.m3uEnabled.checked = pl.enabled !== false;
    // Editing re-fetches the URL; the file picker is add-only.
    $('m3uFileRow').classList.add('hidden');
    $('m3uFormTitle').textContent = 'Edit M3U playlist';
    $('btnM3uSave').textContent = 'Save changes';
    $('btnM3uCancel').textContent = 'Cancel';
    showIptvSub('m3u');
  }
}

$('btnIptvAddM3u').addEventListener('click', () => iptvShowForm('m3u'));
$('btnIptvEmptyM3u').addEventListener('click', () => iptvShowForm('m3u'));
$('btnIptvAddXtream').addEventListener('click', () => iptvShowForm('xtream'));
$('btnIptvEmptyXtream').addEventListener('click', () => iptvShowForm('xtream'));
// Cancel/Back: no invoke, nothing stored — the playlist is untouched.
$('btnM3uCancel').addEventListener('click', () => { iptvResetForms(); showIptvSub('list'); loadIptvPlaylists(); });
$('btnXtreamCancel').addEventListener('click', () => { iptvResetForms(); showIptvSub('list'); loadIptvPlaylists(); });
$('btnIptvBack').addEventListener('click', () => { showIptvSub('list'); loadIptvPlaylists(); });
$('btnIptvRestore').addEventListener('click', async () => {
  const btn = $('btnIptvRestore');
  btn.disabled = true;
  btn.textContent = 'Restoring…';
  try {
    // Rust re-adds the seeded playlist (weekly, on) and refreshes it
    // before returning, so the channel count is already filled. It
    // is idempotent — an existing copy is returned, not duplicated.
    const restored = await invoke('iptv_restore_free_iptv');
    if (!state.iptv.playlists.some((p) => p.id === restored.id)) {
      state.iptv.playlists.unshift(restored);
    }
    renderIptvList();
    els.iptvStatus.textContent = iptvStatusLine();
    toast(restored.count
      ? `Free IPTV restored — ${restored.count} channels.`
      : 'Free IPTV restored. Its channels load on the next refresh.');
  } catch (e) {
    toast('Could not restore Free IPTV: ' + (e && e.message ? e.message : e));
  } finally {
    btn.disabled = false;
    btn.textContent = 'Restore Free IPTV';
  }
});
els.iptvSeg.querySelectorAll('.seg-btn').forEach((b) => b.addEventListener('click', () => {
  state.iptv.kind = b.dataset.kind;
  state.iptv.openGroup = null;
  state.iptv.openSeries = null;
  renderIptvBrowse();
}));

$('btnM3uSave').addEventListener('click', async () => {
  const btn = $('btnM3uSave');
  const editingId = state.iptv.editing;
  const name = els.m3uName.value.trim();
  const url = els.m3uUrl.value.trim();
  const ua = els.m3uUa.value.trim();
  els.m3uError.classList.add('hidden');
  btn.disabled = true;
  btn.textContent = editingId ? 'Saving…' : 'Adding…';
  try {
    let saved;
    const file = !editingId && els.m3uFile.files && els.m3uFile.files[0];
    if (editingId) {
      saved = await invoke('iptv_update_m3u', { id: editingId, title: name, url, userAgent: ua || null, enabled: els.m3uEnabled.checked });
    } else if (file) {
      const text = await file.text();
      saved = await invoke('iptv_add_m3u_text', { title: name, text, userAgent: ua || null, enabled: els.m3uEnabled.checked });
    } else {
      saved = await invoke('iptv_add_m3u', { title: name, url, userAgent: ua || null, enabled: els.m3uEnabled.checked });
    }
    toast(editingId ? `Playlist updated — ${saved.count} channels.` : `Playlist added — ${saved.count} channels.`);
    iptvResetForms();
    showIptvSub('list');
    await loadIptvPlaylists();
  } catch (e) {
    // Validation failed in Rust: the stored playlist is untouched and
    // the form (with its prefill) stays open for correction.
    els.m3uError.textContent = e && e.message ? e.message : String(e);
    els.m3uError.classList.remove('hidden');
  } finally {
    btn.disabled = false;
    btn.textContent = state.iptv.editing ? 'Save changes' : 'Add playlist';
  }
});

$('btnXtreamSave').addEventListener('click', async () => {
  const btn = $('btnXtreamSave');
  const editingId = state.iptv.editing;
  els.xtError.classList.add('hidden');
  btn.disabled = true;
  btn.textContent = 'Checking account…';
  try {
    const form = {
      title: els.xtName.value.trim(),
      username: els.xtUser.value.trim(),
      // Editing: blank keeps the stored password (Rust-side), a typed
      // password replaces it. Adding: required, checked in Rust.
      password: els.xtPass.value,
      server: els.xtServer.value.trim(),
      use_default_ua: els.xtDefaultUa.checked,
      enabled: els.xtEnabled.checked,
      update_interval: els.xtInterval.value,
      enable_channels: els.xtEnableChannels.checked,
      enable_movies: els.xtEnableMovies.checked,
      enable_series: els.xtEnableSeries.checked,
      stream_type: els.xtStreamType.value,
      archive_duration: els.xtArchive.value,
      load_epg: els.xtLoadEpg.checked,
      use_all_guides: els.xtAllGuides.checked,
    };
    const saved = editingId
      ? await invoke('iptv_update_xtream', { id: editingId, form })
      : await invoke('iptv_add_xtream', { form });
    const exp = saved.expires_at ? ' · expires ' + fmtDateTime(saved.expires_at) : ' · no expiry reported';
    toast(editingId ? `Playlist updated — ${saved.count} channels${exp}.` : `Playlist added — ${saved.count} channels${exp}.`);
    iptvResetForms();
    showIptvSub('list');
    await loadIptvPlaylists();
  } catch (e) {
    // Validation failed in Rust: the stored playlist is untouched and
    // the form (with its prefill) stays open for correction.
    els.xtError.textContent = e && e.message ? e.message : String(e);
    els.xtError.classList.remove('hidden');
  } finally {
    btn.disabled = false;
    btn.textContent = state.iptv.editing ? 'Save changes' : 'Check account & add playlist';
  }
});

// --- start --------------------------------------------------------------------

(async () => {
  try {
    state.version = await invoke('app_version');
  } catch { /* keep the default */ }
  els.aboutVersion.textContent = state.version;
  if (els.sideVersion) els.sideVersion.textContent = state.version;
  syncNavButtons();
  await loadEvents(false);
})();
