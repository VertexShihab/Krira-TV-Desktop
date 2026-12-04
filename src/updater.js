/* VertexTV update check.
 *
 * Pattern adapted from AniFam's updater (check-only + link; no
 * download/install in this round): the Rust `check_update` command
 * asks the public GitHub releases API for the latest
 * VertexShihab/VertexTV-Desktop release and compares it with the
 * running version. A newer release is offered in a small dialog
 * whose "View release" button opens the GitHub release page through
 * `open_external` (github.com URLs only, enforced in Rust).
 *
 *   window.Updater.check(manual)  -> Promise<UpdateInfo|null>
 *       manual=true when the user pressed #updateCheckBtn: the
 *       outcome is always reported in #updateStatus, and an
 *       available update opens the dialog even if that version was
 *       snoozed. manual=false/omitted is the quiet startup check:
 *       offline / up-to-date shows nothing, an available update
 *       opens the dialog unless that exact version was snoozed.
 *       UpdateInfo is the Rust shape, camelCase:
 *       { current, latest, available, url }.
 *       Resolves null when the check could not run.
 *   window.Updater.init()         wire #updateCheckBtn (once) and
 *                                 run the quiet check ~4s after boot.
 *
 * DOM contract (index.html): #updateCheckBtn, #updateStatus.
 * No emoji anywhere — plain text and the app's .btn classes only.
 * Dialog styles are injected once by this file (styles.css is owned
 * elsewhere) and use the existing AniStation tokens, monochrome.
 */
(function () {
  'use strict';

  var SNOOZE_KEY = 'vertextv.updateSnoozedVersion';
  var AUTO_DELAY_MS = 4000;

  var inFlight = null;   // Promise<UpdateInfo|null> while a check runs
  var autoScheduled = false;
  var dialogOpen = false;

  function invoke(cmd, args) {
    var fn = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
    if (!fn) return Promise.reject(new Error('no-backend'));
    return fn(cmd, args || {});
  }

  function setStatus(text) {
    var n = document.getElementById('updateStatus');
    if (n) n.textContent = text;
  }

  function snoozedVersion() {
    try { return localStorage.getItem(SNOOZE_KEY) || ''; } catch (e) { return ''; }
  }

  function snooze(version) {
    try { localStorage.setItem(SNOOZE_KEY, version || ''); } catch (e) { /* ignore */ }
  }

  function errText(err) {
    if (err && err.message === 'no-backend') {
      return 'Update check is only available in the desktop app.';
    }
    var msg = (err && err.message) ? err.message : String(err || '');
    return msg || 'Could not check for updates — are you online?';
  }

  function ensureStyles() {
    if (document.getElementById('updater-style')) return;
    var style = document.createElement('style');
    style.id = 'updater-style';
    style.textContent = [
      '.upd-backdrop{position:fixed;inset:0;z-index:400;display:flex;',
      'align-items:center;justify-content:center;padding:24px;',
      'background:rgba(0,0,0,.45);}',
      '.upd-card{background:var(--card);color:var(--text);',
      'border:1px solid var(--line);border-radius:var(--radius);',
      'box-shadow:0 18px 48px var(--shadow);max-width:420px;width:100%;',
      'padding:22px 22px 18px;}',
      '.upd-title{margin:0 0 8px;font-size:18px;font-weight:800;}',
      '.upd-body{margin:0;color:var(--muted);font-size:14px;line-height:1.55;}',
      '.upd-error{margin:12px 0 0;color:var(--text);font-size:13.5px;line-height:1.5;}',
      '.upd-row{display:flex;gap:10px;justify-content:flex-end;margin-top:18px;}',
    ].join('');
    document.head.appendChild(style);
  }

  function showDialog(info) {
    if (dialogOpen || !info) return;
    ensureStyles();
    dialogOpen = true;

    var previouslyFocused = document.activeElement;

    var backdrop = document.createElement('div');
    backdrop.className = 'upd-backdrop';

    var card = document.createElement('div');
    card.className = 'upd-card';
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    card.setAttribute('aria-labelledby', 'upd-title');

    var title = document.createElement('h2');
    title.className = 'upd-title';
    title.id = 'upd-title';
    title.textContent = 'Update available';

    var body = document.createElement('p');
    body.className = 'upd-body';
    body.textContent =
      'VertexTV ' + (info.latest || '') + ' is available — you are on ' +
      (info.current || '') + '. Download it from the release page. ' +
      'The installer is unsigned, so Windows may show a SmartScreen prompt.';

    var error = document.createElement('p');
    error.className = 'upd-error';
    error.hidden = true;

    var row = document.createElement('div');
    row.className = 'upd-row';

    var laterBtn = document.createElement('button');
    laterBtn.className = 'btn';
    laterBtn.type = 'button';
    laterBtn.textContent = 'Later';

    var viewBtn = document.createElement('button');
    viewBtn.className = 'btn primary';
    viewBtn.type = 'button';
    viewBtn.textContent = 'View release';
    if (!info.url) viewBtn.disabled = true;

    function close() {
      document.removeEventListener('keydown', onKey, true);
      backdrop.remove();
      dialogOpen = false;
      if (previouslyFocused && previouslyFocused.focus) previouslyFocused.focus();
    }

    function dismiss() {
      // Snooze this exact version: the quiet startup check will not
      // nag about it again; a manual check still reports it, and a
      // newer release still prompts.
      snooze(info.latest);
      close();
    }

    function onKey(e) {
      if (e.key === 'Escape') { e.preventDefault(); dismiss(); }
    }

    laterBtn.addEventListener('click', dismiss);
    backdrop.addEventListener('click', function (e) {
      if (e.target === backdrop) dismiss();
    });
    viewBtn.addEventListener('click', function () {
      viewBtn.disabled = true;
      laterBtn.disabled = true;
      error.hidden = true;
      invoke('open_external', { url: info.url }).then(function () {
        snooze(info.latest);
        close();
      }).catch(function (err) {
        error.textContent = errText(err);
        error.hidden = false;
        viewBtn.disabled = false;
        laterBtn.disabled = false;
      });
    });

    row.appendChild(laterBtn);
    row.appendChild(viewBtn);
    card.appendChild(title);
    card.appendChild(body);
    card.appendChild(error);
    card.appendChild(row);
    backdrop.appendChild(card);
    document.body.appendChild(backdrop);
    document.addEventListener('keydown', onKey, true);
    viewBtn.focus();
  }

  function runCheck() {
    if (inFlight) return inFlight;
    inFlight = invoke('check_update').then(function (info) {
      inFlight = null;
      return info || null;
    }, function (err) {
      inFlight = null;
      throw err;
    });
    return inFlight;
  }

  function check(manual) {
    var btn = document.getElementById('updateCheckBtn');
    if (manual) {
      setStatus('Checking for updates…');
      if (btn) btn.disabled = true;
    }
    return runCheck().then(function (info) {
      if (btn) btn.disabled = false;
      if (!info) {
        if (manual) setStatus('Could not check for updates — are you online?');
        return null;
      }
      if (info.available) {
        if (manual) {
          setStatus('VertexTV ' + (info.latest || '') + ' is available.');
          showDialog(info);
        } else if (snoozedVersion() !== (info.latest || '')) {
          showDialog(info);
        }
      } else if (manual) {
        setStatus("You're up to date — VertexTV " + (info.current || '') + '.');
      }
      return info;
    }).catch(function (err) {
      if (btn) btn.disabled = false;
      if (manual) setStatus(errText(err));
      return null;
    });
  }

  function init() {
    var btn = document.getElementById('updateCheckBtn');
    if (btn && !btn.dataset.updaterWired) {
      btn.dataset.updaterWired = '1';
      btn.addEventListener('click', function () { check(true); });
    }
    if (autoScheduled) return;
    autoScheduled = true;
    setTimeout(function () { check(false); }, AUTO_DELAY_MS);
  }

  window.Updater = { check: check, init: init };
})();
