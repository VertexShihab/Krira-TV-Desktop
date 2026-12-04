/* VertexTV in-app update: check, download, verify, install.
 *
 * Ported from AniFam's updater (round 27 protections): the Rust
 * `check_update` command asks the public GitHub releases API for
 * the latest VertexShihab/VertexTV-Desktop release and resolves
 * the NSIS installer asset; `download_update` streams it in the
 * background (async in Rust, so this dialog and the window stay
 * responsive), emitting `update:progress` events, and resolves
 * only once the file is complete and verified (byte count +
 * SHA-256 when GitHub provides a digest — a partial or corrupt
 * installer is deleted in Rust and never launches);
 * `install_update` re-verifies, launches the installer and
 * closes the app. `cancel_update_download` stops an in-flight
 * download promptly, including on a stalled connection.
 *
 * Dialog states: available (Download update / View release /
 * Later) -> downloading (progress bar, % + MB, Cancel) -> ready
 * (Install now / Later) -> error (message, Retry / View release
 * / Close). Closing the dialog mid-download (Esc / backdrop)
 * cancels the download instead of letting it finish in the
 * background. On non-Windows, or when the release carries no
 * installer asset, only View release is offered.
 *
 *   window.Updater.check(manual)  -> Promise<UpdateInfo|null>
 *       manual=true when the user pressed #updateCheckBtn: the
 *       outcome is always reported in #updateStatus, and an
 *       available update opens the dialog even if that version
 *       was snoozed. manual=false/omitted is the quiet startup
 *       check: offline / up-to-date shows nothing, an available
 *       update opens the dialog unless that exact version was
 *       snoozed. UpdateInfo is the Rust shape, camelCase:
 *       { current, latest, available, url, asset, os } where
 *       asset is { name, size, downloadUrl, sha256 } or null.
 *       Resolves null when the check could not run.
 *   window.Updater.init()         wire #updateCheckBtn (once) and
 *                                 run the quiet check ~4s after boot.
 *   window.Updater.showDialog(info)  open the dialog for an
 *                                 available update (tests/tools).
 *
 * DOM contract (index.html): #updateCheckBtn, #updateStatus.
 * No emoji anywhere — plain text and the app's .btn classes only.
 * Dialog styles live in styles.css (.upd-*), AniStation
 * monochrome tokens.
 */
(function () {
  'use strict';

  var SNOOZE_KEY = 'vertextv.updateSnoozedVersion';
  var AUTO_DELAY_MS = 4000;
  var PROGRESS_EVENT = 'update:progress';

  var inFlight = null;   // Promise<UpdateInfo|null> while a check runs
  var autoScheduled = false;
  var dialogOpen = false;
  // Version whose installer is downloaded + verified in Rust this
  // session, so reopening the dialog returns to the ready state
  // instead of downloading again.
  var readyVersion = '';

  function invoke(cmd, args) {
    var fn = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
    if (!fn) return Promise.reject(new Error('no-backend'));
    return fn(cmd, args || {});
  }

  function listenProgress(handler) {
    var fn = window.__TAURI__ && window.__TAURI__.event && window.__TAURI__.event.listen;
    if (!fn) return Promise.resolve(null);
    return fn(PROGRESS_EVENT, function (e) { handler(e && e.payload); });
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

  // Rust Err(String) rejects with the string itself, not an Error.
  function errText(err) {
    if (err && err.message === 'no-backend') {
      return 'Update check is only available in the desktop app.';
    }
    var msg = (typeof err === 'string') ? err : (err && err.message) ? err.message : '';
    return msg || 'Could not check for updates — are you online?';
  }

  function isCancelled(err) {
    return err === 'cancelled' || (err && err.message === 'cancelled');
  }

  function formatMB(bytes) {
    return (Math.max(0, bytes || 0) / 1048576).toFixed(1) + ' MB';
  }

  function progressPct(downloaded, total) {
    if (!total) return 0;
    return Math.min(100, Math.round(((downloaded || 0) / total) * 100));
  }

  // The in-app flow is offered only when Rust resolved an
  // installer asset and this is Windows (the installer cannot
  // run elsewhere); otherwise View release is the path.
  function canDownload(info) {
    return !!(info && info.os === 'windows' && info.asset &&
      info.asset.name && info.asset.downloadUrl && info.asset.size > 0);
  }

  function showDialog(info) {
    if (dialogOpen || !info) return;
    dialogOpen = true;

    var previouslyFocused = document.activeElement;
    var state = 'available'; // available|downloading|ready|error|installing
    var errorPhase = 'download'; // which step Retry repeats
    var unlisten = null;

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

    var bar = document.createElement('div');
    bar.className = 'upd-bar';
    bar.hidden = true;
    var fill = document.createElement('div');
    fill.className = 'upd-fill';
    bar.appendChild(fill);

    var prog = document.createElement('p');
    prog.className = 'upd-status';
    prog.hidden = true;

    var error = document.createElement('p');
    error.className = 'upd-error';
    error.hidden = true;

    var row = document.createElement('div');
    row.className = 'upd-row';

    function makeBtn(label, primary, onClick) {
      var b = document.createElement('button');
      b.className = primary ? 'btn primary' : 'btn';
      b.type = 'button';
      b.textContent = label;
      b.addEventListener('click', onClick);
      return b;
    }

    function setButtons(buttons) {
      row.textContent = '';
      buttons.forEach(function (b) { row.appendChild(b); });
      var focusBtn = buttons[buttons.length - 1];
      if (focusBtn && focusBtn.focus) focusBtn.focus();
    }

    function close() {
      document.removeEventListener('keydown', onKey, true);
      if (unlisten) { try { unlisten(); } catch (e) { /* ignore */ } unlisten = null; }
      backdrop.remove();
      dialogOpen = false;
      if (previouslyFocused && previouslyFocused.focus) previouslyFocused.focus();
    }

    function dismiss() {
      // Snooze this exact version: the quiet startup check will
      // not nag about it again; a manual check still reports it,
      // and a newer release still prompts.
      snooze(info.latest);
      close();
    }

    function cancelDownload() {
      // The download promise then rejects with 'cancelled' and
      // the dialog returns to the available state.
      invoke('cancel_update_download').catch(function () { /* ignore */ });
    }

    function onKey(e) {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      if (state === 'downloading') { cancelDownload(); return; }
      if (state === 'installing') return;
      dismiss();
    }

    function openRelease() {
      if (!info.url) return;
      invoke('open_external', { url: info.url }).then(function () {
        snooze(info.latest);
        close();
      }).catch(function (err) {
        error.textContent = errText(err);
        error.hidden = false;
      });
    }

    function renderAvailable(note) {
      state = 'available';
      title.textContent = 'Update available';
      body.textContent =
        'VertexTV ' + (info.latest || '') + ' is available — you are on ' +
        (info.current || '') + '.' +
        (canDownload(info)
          ? ' Download it here (' + formatMB(info.asset.size) + '), or from the release page.' +
            ' The installer is unsigned, so Windows may show a SmartScreen prompt.'
          : ' Download it from the release page.' +
            ' The installer is unsigned, so Windows may show a SmartScreen prompt.');
      bar.hidden = true;
      prog.hidden = !note;
      prog.textContent = note || '';
      error.hidden = true;
      var buttons = [makeBtn('Later', false, dismiss)];
      if (info.url) buttons.push(makeBtn('View release', !canDownload(info), openRelease));
      if (canDownload(info)) buttons.push(makeBtn('Download update', true, startDownload));
      setButtons(buttons);
    }

    function renderDownloading() {
      state = 'downloading';
      title.textContent = 'Downloading update';
      body.textContent =
        'VertexTV ' + (info.latest || '') + ' is downloading. You can keep using the app.';
      bar.hidden = false;
      fill.style.width = '0%';
      prog.hidden = false;
      prog.textContent = 'Downloading installer… 0% (0.0 MB of ' +
        formatMB(info.asset && info.asset.size) + ')';
      error.hidden = true;
      setButtons([makeBtn('Cancel', false, cancelDownload)]);
    }

    function renderReady() {
      state = 'ready';
      readyVersion = info.latest || '';
      title.textContent = 'Update ready';
      body.textContent =
        'VertexTV ' + (info.latest || '') + ' is downloaded and verified. ' +
        'Install now opens the installer and closes VertexTV so it can update. ' +
        'The installer is unsigned, so Windows may show a SmartScreen prompt.';
      bar.hidden = true;
      prog.hidden = true;
      error.hidden = true;
      setButtons([
        makeBtn('Later', false, dismiss),
        makeBtn('Install now', true, startInstall),
      ]);
    }

    function renderError(message, phase) {
      state = 'error';
      errorPhase = phase;
      title.textContent = phase === 'install' ? 'Could not start the installer' : 'Download failed';
      body.textContent =
        'VertexTV ' + (info.latest || '') + ' could not be ' +
        (phase === 'install' ? 'installed.' : 'downloaded.');
      bar.hidden = true;
      prog.hidden = true;
      error.textContent = message;
      error.hidden = false;
      var buttons = [makeBtn('Close', false, dismiss)];
      if (info.url) buttons.push(makeBtn('View release', false, openRelease));
      buttons.push(makeBtn('Retry', true, function () {
        if (errorPhase === 'install') startInstall();
        else startDownload();
      }));
      setButtons(buttons);
    }

    function onProgress(p) {
      if (state !== 'downloading' || !p) return;
      var total = p.total || (info.asset && info.asset.size) || 0;
      var done = p.downloaded || 0;
      var pct = progressPct(done, total);
      fill.style.width = pct + '%';
      prog.textContent = 'Downloading installer… ' + pct + '% (' +
        formatMB(done) + ' of ' + formatMB(total) + ')' +
        (pct >= 100 ? ' — verifying…' : '');
    }

    function startDownload() {
      if (state === 'downloading' || !canDownload(info)) return;
      renderDownloading();
      listenProgress(onProgress).then(function (fn) {
        unlisten = (typeof fn === 'function') ? fn : null;
      }).catch(function () { unlisten = null; });
      invoke('download_update', { asset: info.asset, version: info.latest }).then(function () {
        if (unlisten) { try { unlisten(); } catch (e) { /* ignore */ } unlisten = null; }
        if (!dialogOpen) return;
        renderReady();
      }).catch(function (err) {
        if (unlisten) { try { unlisten(); } catch (e) { /* ignore */ } unlisten = null; }
        if (!dialogOpen) return;
        if (isCancelled(err)) {
          renderAvailable('Download cancelled.');
        } else {
          renderError(errText(err), 'download');
        }
      });
    }

    function startInstall() {
      if (state === 'installing') return;
      state = 'installing';
      title.textContent = 'Launching installer';
      body.textContent =
        'The installer is opening and VertexTV will close so it can update.';
      bar.hidden = true;
      prog.hidden = true;
      error.hidden = true;
      var btn = makeBtn('Launching…', true, function () { /* busy */ });
      btn.disabled = true;
      setButtons([btn]);
      invoke('install_update').then(function () {
        // The app closes itself once the installer launches;
        // reaching here means the launch already happened.
        body.textContent = 'Installer launched — VertexTV will close now.';
      }).catch(function (err) {
        if (!dialogOpen) return;
        renderError(errText(err), 'install');
      });
    }

    backdrop.addEventListener('click', function (e) {
      if (e.target !== backdrop) return;
      if (state === 'downloading') { cancelDownload(); return; }
      if (state === 'installing') return;
      dismiss();
    });

    card.appendChild(title);
    card.appendChild(body);
    card.appendChild(bar);
    card.appendChild(prog);
    card.appendChild(error);
    card.appendChild(row);
    backdrop.appendChild(card);
    document.body.appendChild(backdrop);
    document.addEventListener('keydown', onKey, true);

    if (readyVersion && readyVersion === (info.latest || '') && canDownload(info)) {
      renderReady();
    } else {
      renderAvailable('');
    }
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

  window.Updater = {
    check: check,
    init: init,
    showDialog: showDialog,
    // Pure helpers, exposed for tests.
    _internals: {
      canDownload: canDownload,
      formatMB: formatMB,
      progressPct: progressPct,
      isCancelled: isCancelled,
    },
  };
})();
