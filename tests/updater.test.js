// VertexTV — in-app update dialog tests.
// Run: node --test tests/updater.test.js   (no deps)
//
// Loads the REAL src/updater.js in a vm with a stub DOM and a
// programmable fake Tauri bridge, then drives the dialog through
// its states the way the UI does: available -> downloading
// (progress events) -> ready -> installing, plus cancel, error +
// Retry, non-Windows fallback, and snooze/manual-check behaviour.
// The Rust download/verify logic is covered by the fixture tests
// in src-tauri/src/update.rs.
'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

class El {
  constructor(tag) {
    this.tagName = String(tag || 'div').toUpperCase();
    this.children = [];
    this.dataset = {};
    this.style = {};
    this._className = '';
    this._listeners = {};
    this._text = '';
    this.hidden = false;
    this.disabled = false;
    this.id = '';
    this.type = '';
    this.parent = null;
  }
  set className(v) { this._className = String(v); }
  get className() { return this._className; }
  set textContent(v) {
    this._text = String(v);
    if (v === '') this.children = [];
  }
  get textContent() {
    if (this.children.length) return this.children.map((c) => c.textContent).join('');
    return this._text;
  }
  appendChild(child) {
    child.parent = this;
    this.children.push(child);
    return child;
  }
  remove() {
    if (this.parent) {
      this.parent.children = this.parent.children.filter((c) => c !== this);
      this.parent = null;
    }
  }
  addEventListener(type, fn) { (this._listeners[type] = this._listeners[type] || []).push(fn); }
  removeEventListener(type, fn) {
    this._listeners[type] = (this._listeners[type] || []).filter((f) => f !== fn);
  }
  click() { (this._listeners.click || []).forEach((fn) => fn({ target: this })); }
  setAttribute(k, v) { this['_attr_' + k] = v; }
  focus() { this.focused = true; }
  findAll(pred, out) {
    out = out || [];
    if (pred(this)) out.push(this);
    this.children.forEach((c) => c.findAll(pred, out));
    return out;
  }
}

function makeEnv(handlers) {
  const body = new El('body');
  const head = new El('head');
  const byId = {};
  const checkBtn = new El('button');
  checkBtn.id = 'updateCheckBtn';
  const status = new El('p');
  status.id = 'updateStatus';
  byId.updateCheckBtn = checkBtn;
  byId.updateStatus = status;
  const docListeners = {};
  const document = {
    body,
    head,
    activeElement: null,
    createElement: (tag) => new El(tag),
    getElementById: (id) => byId[id] || null,
    addEventListener: (type, fn) => { (docListeners[type] = docListeners[type] || []).push(fn); },
    removeEventListener: (type, fn) => {
      docListeners[type] = (docListeners[type] || []).filter((f) => f !== fn);
    },
  };
  const store = {};
  const localStorage = {
    getItem: (k) => (k in store ? store[k] : null),
    setItem: (k, v) => { store[k] = String(v); },
  };
  const calls = [];
  let progressHandler = null;
  const window = {
    document,
    localStorage,
    __TAURI__: {
      core: {
        invoke: (cmd, args) => {
          calls.push({ cmd, args });
          const h = handlers[cmd];
          if (!h) return Promise.reject(new Error('unknown ' + cmd));
          return h(args, api);
        },
      },
      event: {
        listen: (name, fn) => {
          assert.equal(name, 'update:progress');
          progressHandler = fn;
          return Promise.resolve(() => { progressHandler = null; });
        },
      },
    },
  };
  const api = {
    window, document, body, checkBtn, status, store, calls,
    emitProgress: (payload) => { if (progressHandler) progressHandler({ payload }); },
    hasProgressListener: () => !!progressHandler,
    keydown: (key) => {
      (docListeners.keydown || []).slice().forEach((fn) => fn({ key, preventDefault() {} }));
    },
    buttons: () => body.findAll((e) => e.tagName === 'BUTTON'),
    button: (label) => body.findAll((e) => e.tagName === 'BUTTON' && e.textContent === label)[0],
    text: () => body.textContent,
  };
  const sandbox = {
    window, document, localStorage, console, setTimeout, clearTimeout,
  };
  sandbox.globalThis = sandbox;
  vm.createContext(sandbox);
  const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'updater.js'), 'utf8');
  vm.runInContext(src, sandbox, { filename: 'updater.js' });
  api.Updater = window.Updater;
  return api;
}

const INFO = {
  current: '0.4.5',
  latest: '0.5.0',
  available: true,
  url: 'https://github.com/VertexShihab/VertexTV-Desktop/releases/tag/v0.5.0',
  asset: {
    name: 'VertexTV_0.5.0_x64-setup.exe',
    size: 4400000,
    downloadUrl: 'https://github.com/VertexShihab/VertexTV-Desktop/releases/download/v0.5.0/VertexTV_0.5.0_x64-setup.exe',
    sha256: 'a'.repeat(64),
  },
  os: 'windows',
};

test('available -> downloading (progress) -> ready -> install', async () => {
  let resolveDownload;
  const env = makeEnv({
    check_update: () => Promise.resolve(INFO),
    download_update: () => new Promise((r) => { resolveDownload = r; }),
    install_update: () => Promise.resolve(null),
    cancel_update_download: () => Promise.resolve(null),
    open_external: () => Promise.resolve(null),
  });
  await env.Updater.check(true);
  assert.match(env.status.textContent, /0\.5\.0 is available/);
  assert.ok(env.button('Download update'), 'download offered');
  assert.ok(env.button('View release'));
  assert.ok(env.button('Later'));
  assert.match(env.text(), /4\.2 MB/);

  env.button('Download update').click();
  await sleep(0);
  assert.ok(env.button('Cancel'), 'cancel while downloading');
  assert.match(env.text(), /Downloading update/);
  const dl = env.calls.find((c) => c.cmd === 'download_update');
  assert.equal(dl.args.version, '0.5.0');
  assert.equal(dl.args.asset.name, 'VertexTV_0.5.0_x64-setup.exe');

  env.emitProgress({ downloaded: 2200000, total: 4400000 });
  assert.match(env.text(), /50% \(2\.1 MB of 4\.2 MB\)/);
  env.emitProgress({ downloaded: 4400000, total: 4400000 });
  assert.match(env.text(), /100%.*verifying/);

  resolveDownload({ version: '0.5.0', name: INFO.asset.name, size: INFO.asset.size });
  await sleep(0);
  assert.match(env.text(), /Update ready/);
  assert.match(env.text(), /downloaded and verified/);
  assert.match(env.text(), /closes VertexTV/);
  assert.equal(env.hasProgressListener(), false, 'progress listener cleaned up');

  env.button('Install now').click();
  await sleep(0);
  assert.ok(env.calls.some((c) => c.cmd === 'install_update'));
  assert.match(env.text(), /Installer launched/);
});

test('cancel mid-download returns to available with a note', async () => {
  let rejectDownload;
  const env = makeEnv({
    download_update: () => new Promise((_, rej) => { rejectDownload = rej; }),
    cancel_update_download: () => { rejectDownload('cancelled'); return Promise.resolve(null); },
  });
  env.Updater.showDialog(INFO);
  env.button('Download update').click();
  await sleep(0);
  env.button('Cancel').click();
  await sleep(0);
  assert.ok(env.calls.some((c) => c.cmd === 'cancel_update_download'));
  assert.match(env.text(), /Download cancelled\./);
  assert.ok(env.button('Download update'), 'can start again');
  assert.equal(env.hasProgressListener(), false);
});

test('Esc while downloading cancels instead of closing', async () => {
  let rejectDownload;
  const env = makeEnv({
    download_update: () => new Promise((_, rej) => { rejectDownload = rej; }),
    cancel_update_download: () => { rejectDownload('cancelled'); return Promise.resolve(null); },
  });
  env.Updater.showDialog(INFO);
  env.button('Download update').click();
  await sleep(0);
  env.keydown('Escape');
  await sleep(0);
  assert.ok(env.calls.some((c) => c.cmd === 'cancel_update_download'));
  assert.match(env.text(), /Download cancelled\./);
  assert.ok(env.button('Later'), 'dialog still open');
});

test('download error shows Retry / View release / Close; Retry re-downloads', async () => {
  let attempts = 0;
  const env = makeEnv({
    download_update: () => {
      attempts += 1;
      return attempts === 1
        ? Promise.reject('The connection was lost during the download. Check your connection and try again.')
        : Promise.resolve({ version: '0.5.0', name: INFO.asset.name, size: INFO.asset.size });
    },
    open_external: () => Promise.resolve(null),
  });
  env.Updater.showDialog(INFO);
  env.button('Download update').click();
  await sleep(0);
  assert.match(env.text(), /Download failed/);
  assert.match(env.text(), /connection was lost/);
  assert.ok(env.button('Retry'));
  assert.ok(env.button('View release'));
  assert.ok(env.button('Close'));

  env.button('Retry').click();
  await sleep(0);
  assert.equal(attempts, 2);
  assert.match(env.text(), /Update ready/);
});

test('install failure errors with Retry that re-installs', async () => {
  let installs = 0;
  const env = makeEnv({
    download_update: () => Promise.resolve({ version: '0.5.0', name: INFO.asset.name, size: INFO.asset.size }),
    install_update: () => {
      installs += 1;
      return installs === 1
        ? Promise.reject('Could not launch the installer: denied')
        : Promise.resolve(null);
    },
    open_external: () => Promise.resolve(null),
  });
  env.Updater.showDialog(INFO);
  env.button('Download update').click();
  await sleep(0);
  env.button('Install now').click();
  await sleep(0);
  assert.match(env.text(), /Could not start the installer/);
  assert.match(env.text(), /Could not launch the installer/);
  env.button('Retry').click();
  await sleep(0);
  assert.equal(installs, 2);
  assert.match(env.text(), /Installer launched/);
});

test('non-Windows / no asset: View release only, no download', async () => {
  const env = makeEnv({ open_external: () => Promise.resolve(null) });
  env.Updater.showDialog({ ...INFO, os: 'linux' });
  assert.equal(env.button('Download update'), undefined);
  assert.ok(env.button('View release'));
  env.button('Later').click();
  assert.equal(env.store['vertextv.updateSnoozedVersion'], '0.5.0');

  const env2 = makeEnv({ open_external: () => Promise.resolve(null) });
  env2.Updater.showDialog({ ...INFO, asset: null });
  assert.equal(env2.button('Download update'), undefined);
  assert.ok(env2.button('View release'));
});

test('snooze: quiet check suppressed, manual check still opens', async () => {
  const env = makeEnv({
    check_update: () => Promise.resolve(INFO),
    open_external: () => Promise.resolve(null),
  });
  env.store['vertextv.updateSnoozedVersion'] = '0.5.0';
  await env.Updater.check(false);
  assert.equal(env.buttons().length, 0, 'quiet check snoozed');
  await env.Updater.check(true);
  assert.ok(env.button('Download update'), 'manual check opens despite snooze');
});

test('ready state is restored when the dialog reopens in-session', async () => {
  const env = makeEnv({
    download_update: () => Promise.resolve({ version: '0.5.0', name: INFO.asset.name, size: INFO.asset.size }),
    install_update: () => Promise.resolve(null),
  });
  env.Updater.showDialog(INFO);
  env.button('Download update').click();
  await sleep(0);
  assert.match(env.text(), /Update ready/);
  env.button('Later').click();
  assert.equal(env.buttons().length, 0, 'dialog closed');
  env.Updater.showDialog(INFO);
  assert.match(env.text(), /Update ready/, 'no re-download needed');
  assert.ok(env.button('Install now'));
});

test('pure helpers', () => {
  const env = makeEnv({});
  const { canDownload, formatMB, progressPct, isCancelled } = env.Updater._internals;
  assert.equal(canDownload(INFO), true);
  assert.equal(canDownload({ ...INFO, os: 'linux' }), false);
  assert.equal(canDownload({ ...INFO, asset: null }), false);
  assert.equal(formatMB(4400000), '4.2 MB');
  assert.equal(progressPct(1, 4), 25);
  assert.equal(progressPct(10, 4), 100);
  assert.equal(progressPct(1, 0), 0);
  assert.equal(isCancelled('cancelled'), true);
  assert.equal(isCancelled(new Error('cancelled')), true);
  assert.equal(isCancelled('boom'), false);
});
