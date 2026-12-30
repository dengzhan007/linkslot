/* ============================================================================
   linkSlot · Slot 掌机内置 Web 管理页
   ----------------------------------------------------------------------------
   原生 JavaScript：无第三方库、无外部字体 / CDN。所有写请求（上传、保存 WebDAV
   设置、执行同步、连接 WiFi）都带 X-Slot-Web: 1，服务端据此拒绝其它来源的误触。
   ========================================================================== */
(function () {
  'use strict';

  var WRITE_HEADERS = { 'X-Slot-Web': '1' };
  var MAX_UPLOAD_BYTES = 512 * 1024 * 1024;
  var MAX_UPLOAD_MB = 512;
  var UPGRADE_MAX_BYTES = 512 * 1024 * 1024;
  var UPGRADE_MAX_MB = 1024;
  var STATUS_POLL_MS = 30000;
  var TABS = ['overview', 'roms', 'saves', 'shots', 'sync', 'mods', 'files', 'settings'];
  // Old bookmarks keep working after the menu merge: #achievements opens the
  // library's achievements view, #network and #about open a settings sub-tab.
  var TAB_ALIASES = { achievements: 'roms', network: 'settings', about: 'settings' };
  var SETTINGS_TABS = ['startup', 'appearance', 'games', 'av', 'network', 'system', 'about'];
  var ROM_BATCH = 40;
  var SAVE_BATCH = 10;
  var EXPORT_PLAN_KEY = 'linkslot.exportPlan.v1';
  // The build identity embedded in this page's stamped CSS/JS URLs and meta tag.
  // /api/status reports the identity of the scripts the device is serving now.
  var PAGE_ASSET_VERSION = (function () {
    var meta = document.querySelector('meta[name="slot-asset-version"]');
    return meta ? String(meta.getAttribute('content') || '') : '';
  })();

  var state = {
    modGroupsClosed: {},
    romsView: 'library',
    settingsTab: 'startup',
    savesQuery: '',
    savesSort: 'recent',
    filesQuery: '',
    filesSort: 'name',
    fileMove: null,
    fileAction: null,
    fileSelected: {},
    fileLastSelected: null,
    status: null,
    overviewRomsCount: null,
    overviewPlatforms: null,
    saves: null,
    files: null,
    filesBusy: false,
    sync: null,
    // 云同步表单的低频选项（CA / 跳过校验 / keep_remote / 清除密码）默认折叠。
    syncAdvancedOpen: false,
    networks: null,
    savedNetworks: [],
    networkStatus: null,
    roms: null,
    romFilter: '',
    // 设置 → 游戏平台设置：当前子 tab（GBA / GB / … / ARCADE）。
    platformTab: 'GBA',
    backdropRows: [],
    // 「上传存档」：从游戏库里挑一个游戏，再传即时/电池存档进去。
    savePick: { games: [], platform: '', stem: '', title: '', file: null },
    romQuery: '',
    romView: null,
    exportPlan: null,
    exportPlanBusy: false,
    batchImport: null,
    addGameFiles: [],
    addGameBatch: null,
    savesView: null,
    selectedRom: null,
    frontEditor: null,
    frontCardTarget: null,
    frontImageSeq: 0,
    romAchToken: 0,
    romShaToken: 0,
    coverGame: null,
    coverImage: null,
    coverZoom: 1,
    coverX: 0,
    coverY: 0,
    coverPointer: null,
    coverBusy: false,
    // ROM path whose box front is being uploaded or removed right now.
    boxFrontBusyRom: null,
    upload: null,
    scanBusy: false,
    formFilled: false,
    profiles: [],
    activeStorage: '',
    selectedStorage: '',
    syncSwitchBusy: false,
    logLevel: 'info',
    mods: null,
    selectedMod: null,
    selectedAction: null,
    modUiMod: null,
    modsBusy: false,
    upgrade: null,
    upgradeBusy: false,
    packs: [],
    packsBusy: false,
    packFilter: 'all',
    packBatchFiles: [],
    upgradeXhr: null,
    uploadBusy: false,
    uploadInline: false,
    // A single-game export downloads itself once the pack is ready.
    gameExportPending: null,
    uploadXhr: null,
    toastTimer: null,
    offlineNotified: false,
    pageUpdateAvailable: false,
    achGame: null,
    achTab: 'public'
  };

  // ------------------------------------------------------------------ i18n
  // Config/language.txt is the source of truth.  This page fetches the same
  // dictionary the device renders from and only swaps the text it owns.
  var i18n = { lang: 'zh-CN', strings: {}, failed: false };

  function t(key, params) {
    var text = i18n.strings[key];
    if (typeof text !== 'string') return key;
    if (!params) return text;
    return text.replace(/\{(\w+)\}/g, function (whole, name) {
      return Object.prototype.hasOwnProperty.call(params, name)
        ? String(params[name])
        : whole;
    });
  }

  function loadI18n() {
    return fetch('/api/i18n', { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.json();
      })
      .then(function (data) {
        if (!data || !data.strings || typeof data.strings !== 'object') {
          throw new Error('bad payload');
        }
        i18n.strings = data.strings;
        i18n.lang = data.language === 'en-US' ? 'en-US' : 'zh-CN';
        i18n.failed = false;
      })
      .catch(function () {
        i18n.failed = true;
      });
  }

  function applyI18n() {
    if (i18n.failed) return;
    document.documentElement.lang = i18n.lang;
    var nodes = document.querySelectorAll('[data-i18n]');
    for (var i = 0; i < nodes.length; i++) {
      nodes[i].textContent = t(nodes[i].getAttribute('data-i18n'));
    }
    var placeholders = document.querySelectorAll('[data-i18n-placeholder]');
    for (var p = 0; p < placeholders.length; p++) {
      placeholders[p].setAttribute(
        'placeholder',
        t(placeholders[p].getAttribute('data-i18n-placeholder'))
      );
    }
    var titles = document.querySelectorAll('[data-i18n-title]');
    for (var ti = 0; ti < titles.length; ti++) {
      titles[ti].setAttribute('title', t(titles[ti].getAttribute('data-i18n-title')));
    }
    var arias = document.querySelectorAll('[data-i18n-aria]');
    for (var a = 0; a < arias.length; a++) {
      arias[a].setAttribute('aria-label', t(arias[a].getAttribute('data-i18n-aria')));
    }
    var alts = document.querySelectorAll('[data-i18n-alt]');
    for (var ai = 0; ai < alts.length; ai++) {
      alts[ai].setAttribute('alt', t(alts[ai].getAttribute('data-i18n-alt')));
    }
    var langSelect = $('webLanguage');
    if (langSelect) langSelect.value = i18n.lang;
    var brand = document.querySelector('.brand-sub');
    if (brand) brand.textContent = t('web.page.brandSub');
    var title = document.querySelector('title');
    if (title) title.textContent = t('web.page.title');
    if (state.exportPlan) renderExportPlanProgress();
    if (state.batchImport) renderBatchImport();
    updateExportPlanBanner();
  }

  function setLanguage(lang) {
    var status = $('webLanguageStatus');
    if (status) status.textContent = t('web.settings.languageSaving');
    return apiWrite('/api/settings', { language: lang })
      .then(function () {
        return loadI18n();
      })
      .then(function () {
        applyI18n();
        showTab(currentTab());
        if (status) status.textContent = t('web.settings.languageSaved');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.languageFailed', {
            message: error && error.message ? error.message : String(error)
          });
        }
      });
  }

  // --------------------------------------------------------------- 基础工具

  function $(id) {
    return document.getElementById(id);
  }

  function value(id) {
    var element = $(id);
    return element ? element.value : '';
  }

  function checked(id) {
    var element = $(id);
    return !!(element && element.checked);
  }

  function esc(value) {
    return String(value === null || value === undefined ? '' : value).replace(
      /[&<>"']/g,
      function (ch) {
        return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch];
      }
    );
  }

  function encodePath(path) {
    return encodeURIComponent(path);
  }

  function cacheBust(url) {
    return url + (String(url).indexOf('?') >= 0 ? '&' : '?') + 't=' + Date.now();
  }

  /// A front face keeps the same id and URL after its project is edited.  Even
  /// though the endpoint sends `no-store`, Chromium may reuse the old decoded
  /// PNG for a newly created <img> with that exact URL.  Give every rebuilt
  /// list fresh URLs so a saved edit is visible without reloading the page.
  function frontImageUrl(url) {
    state.frontImageSeq = (state.frontImageSeq || 0) + 1;
    return url + (url.indexOf('?') >= 0 ? '&' : '?') +
      'v=' + Date.now() + '-' + state.frontImageSeq;
  }

  /// The cover URL used by both the library tile and the detail dialog.  Reuse
  /// the file's mtime instead of Date.now() so opening a game hits the image
  /// the browser already cached for its tile instead of issuing (and possibly
  /// losing) a second request on the handheld.
  function romCoverUrl(game) {
    if (!game || !game.cover) return '';
    var url = String(game.cover);
    return (
      url +
      (url.indexOf('?') >= 0 ? '&' : '?') +
      't=' +
      encodeURIComponent(String(game.mtime || 0))
    );
  }

  /// The square box-front URL.  Its file mtime busts the cache after a
  /// replacement while the endpoint's ETag still allows a cheap 304.
  function romBoxFrontUrl(game) {
    if (!game || !game.has_box_front) return '';
    var url = String(
      game.box_front || '/api/rom/box-front?rom=' + encodePath(game.rom)
    );
    var stamp = game.box_front_mtime || game.mtime || 0;
    return (
      url +
      (url.indexOf('?') >= 0 ? '&' : '?') +
      't=' +
      encodeURIComponent(String(stamp))
    );
  }

  // The name shown for a game.  Cartridges are named by their file stem;
  // arcade sets get a display title from the server — the short Chinese name
  // on a Chinese page, the DAT title otherwise — so `nbbatman` reads as
  // 忍者棒球 instead of a set name.
  function gameName(game) {
    return (game && (game.title || game.stem)) || '';
  }

  function pad2(number) {
    return number < 10 ? '0' + number : String(number);
  }

  function fmtBytes(bytes) {
    if (!bytes && bytes !== 0) return '—';
    if (bytes < 1024) return bytes + ' B';
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KB';
    if (bytes < 1024 * 1024 * 1024) return (bytes / (1024 * 1024)).toFixed(2) + ' MB';
    return (bytes / (1024 * 1024 * 1024)).toFixed(1) + ' GB';
  }

  /// Compact duration for the overview rows: 12h 36m / 42m / 9s.
  function fmtDurationShort(seconds) {
    var value = Number(seconds) || 0;
    if (value <= 0) return '—';
    var hours = Math.floor(value / 3600);
    var minutes = Math.floor((value % 3600) / 60);
    if (hours > 0) return hours + 'h ' + minutes + 'm';
    if (minutes > 0) return minutes + 'm';
    return Math.max(1, Math.floor(value % 60)) + 's';
  }

  // 服务端读请求体是一次性进内存的，另有一道硬顶（http.rs 的 MAX_BODY_BYTES）。
  // 分块上传（游戏包 / 整合包）按块走，不受它影响；只有"整包一次 POST"的路径受。
  var MAX_BODY_MB = 256;
  var MAX_BODY_BYTES = MAX_BODY_MB * 1024 * 1024;

  // 单次请求路径真正能用到的上限。
  function singleUploadCap() {
    return Math.min(MAX_UPLOAD_BYTES, MAX_BODY_BYTES);
  }

  function singleUploadLimitText() {
    return Math.min(MAX_UPLOAD_MB, MAX_BODY_MB) + ' MB';
  }

  // Upgrade packages have their own disk-spooled route (upgrade.rs /
  // /api/upgrade), so they are not bound by the 256 MB whole-body RAM cap.
  function upgradeUploadCap() {
    return Math.min(MAX_UPLOAD_BYTES, UPGRADE_MAX_BYTES);
  }

  function upgradeUploadLimitText() {
    return Math.min(MAX_UPLOAD_MB, UPGRADE_MAX_MB) + ' MB';
  }

  function uploadLimitText() {
    return MAX_UPLOAD_MB + ' MB';
  }

  function useUploadLimit(mb, bodyMb, upgradeMb) {
    if (!mb || mb < 1) return;
    MAX_UPLOAD_MB = mb;
    MAX_UPLOAD_BYTES = mb * 1024 * 1024;
    // 服务端报的单次请求内存硬顶（分块上传不受它限制）。
    if (bodyMb && bodyMb > 0) {
      MAX_BODY_MB = bodyMb;
      MAX_BODY_BYTES = bodyMb * 1024 * 1024;
    }
    if (upgradeMb && upgradeMb > 0) {
      UPGRADE_MAX_MB = upgradeMb;
      UPGRADE_MAX_BYTES = upgradeMb * 1024 * 1024;
    }
  }

  function fmtTime(seconds) {
    if (!seconds) return '—';
    var date = new Date(seconds * 1000);
    return (
      date.getFullYear() +
      '-' +
      pad2(date.getMonth() + 1) +
      '-' +
      pad2(date.getDate()) +
      ' ' +
      pad2(date.getHours()) +
      ':' +
      pad2(date.getMinutes()) +
      ':' +
      pad2(date.getSeconds())
    );
  }

  // Uptime chip on the overview ("已运行 1 小时 2 分") keeps the seconds-level
  // detail of the boot duration.
  function fmtUptime(seconds) {
    seconds = Math.max(0, Math.floor(seconds || 0));
    var days = Math.floor(seconds / 86400);
    var hours = Math.floor((seconds % 86400) / 3600);
    var minutes = Math.floor((seconds % 3600) / 60);
    if (days > 0) return t('web.time.days_hours', { days: days, hours: hours });
    if (hours > 0) return t('web.time.hours_minutes', { hours: hours, minutes: minutes });
    if (minutes > 0) return t('web.time.minutes_seconds', { minutes: minutes, seconds: seconds % 60 });
    return t('web.time.seconds', { seconds: seconds });
  }

  // Game play time, from `playtime.json` via `/api/status` + `/api/saves`.
  // Always rendered as the requested "X 小时 Y 分"; 0 means the unit has never
  // recorded a play session ("暂无"), e.g. 3725 s -> "1 小时 2 分".
  function fmtDuration(seconds) {
    seconds = Math.max(0, Math.floor(seconds || 0));
    if (seconds <= 0) return t('web.time.none');
    var hours = Math.floor(seconds / 3600);
    var minutes = Math.floor((seconds % 3600) / 60);
    return t('web.time.hours_minutes', { hours: hours, minutes: minutes });
  }

  function fmtSyncTime(iso) {
    if (!iso) return '—';
    return String(iso).replace('T', ' ').replace(/\.\d+/, '').replace(/Z$/, '');
  }

  // 模态 <dialog> 打开时它整个在浏览器的顶层（top layer）里，普通元素的
  // z-index 再高也压不过它——提示会躲在弹窗后面，用户关掉弹窗才看得到。
  // 把提示节点挪进当前最上层的那个 dialog，它就落在同一个顶层里，画在弹窗之上。
  function toastHost() {
    var dialogs = document.querySelectorAll('dialog[open]');
    return dialogs.length ? dialogs[dialogs.length - 1] : document.body;
  }

  function toast(message, kind, duration) {
    var element = $('toast');
    if (!element) return;
    var host = toastHost();
    if (host && element.parentElement !== host) host.appendChild(element);
    element.textContent = message;
    element.className = 'toast ' + (kind || 'ok');
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
    var shown = duration || 3200;
    state.toastTimer = setTimeout(function () {
      element.classList.add('hidden');
      // 弹窗要是先关了，别把提示遗留在里面：下一条提示自己会挪回去，
      // 这里顺手挪回 body，免得一直挂在已关闭的 dialog 上。
      var home = toastHost();
      if (home && element.parentElement !== home) home.appendChild(element);
    }, shown);
  }

  function showError(error, fallback) {
    var message = error && error.message ? error.message : fallback || t('web.error.operation');
    toast(message, 'error', 6000);
  }

  // An already-open tab keeps running the JS it loaded with.  When the device is
  // upgraded underneath it, /api/status reports a different embedded asset
  // identity; show a persistent manual refresh action instead of reloading
  // under an in-progress upload/sync.
  function checkPageUpdate(status) {
    var latest = status && status.web && status.web.asset_version;
    if (!PAGE_ASSET_VERSION || !latest || latest === PAGE_ASSET_VERSION) return;
    if (state.pageUpdateAvailable) return;
    state.pageUpdateAvailable = true;
    var notice = $('webUpdateNotice');
    if (notice) notice.classList.remove('hidden');
    toast(t('web.update.available'), 'warn', 8000);
  }

  // --------------------------------------------------------------- 网络请求

  function api(path, options) {
    options = options || {};
    options.cache = 'no-store';
    return fetch(path, options).then(function (response) {
      return response.text().then(function (text) {
        var data = null;
        if (text) {
          try {
            data = JSON.parse(text);
          } catch (error) {
            data = null;
          }
        }
        if (!response.ok) {
          var message =
            data && data.error
              ? data.error
              : t('web.error.http', { status: response.status });
          var failure = new Error(message);
          failure.status = response.status;
          throw failure;
        }
        return data;
      });
    });
  }

  function apiWrite(path, body, method) {
    var options = {
      method: method || 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Slot-Web': '1' }
    };
    if (body !== undefined) options.body = JSON.stringify(body);
    return api(path, options);
  }

  function putFile(path, file) {
    return api('/api/file?path=' + encodePath(path), {
      method: 'PUT',
      headers: { 'Content-Type': 'application/octet-stream', 'X-Slot-Web': '1' },
      body: file
    });
  }

  function putBinary(url, body, contentType) {
    return api(url, {
      method: 'PUT',
      headers: {
        'Content-Type': contentType || 'application/octet-stream',
        'X-Slot-Web': '1'
      },
      body: body
    });
  }

  /// 同上，只是用 POST（存档上传是"新建一份"，不是覆盖某个确定路径）。
  function postBinary(url, body, contentType) {
    return api(url, {
      method: 'POST',
      headers: {
        'Content-Type': contentType || 'application/octet-stream',
        'X-Slot-Web': '1'
      },
      body: body
    });
  }

  // fetch() cannot report upload progress, so the version package goes through
  // XHR: `onProgress(loaded, total)` runs as the browser pushes the bytes, and
  // the same { error } shape as api() comes out the other end.
  // fetch() cannot report upload progress; every raw-file upload goes through
  // XHR so the browser can show how much has actually been sent.
  function uploadWithProgress(method, path, file, contentType, onProgress) {
    return new Promise(function (resolve, reject) {
      var xhr = new XMLHttpRequest();
      xhr.open(method, path, true);
      xhr.setRequestHeader('Content-Type', contentType || 'application/octet-stream');
      xhr.setRequestHeader('X-Slot-Web', '1');
      if (xhr.upload && onProgress) {
        xhr.upload.onprogress = function (event) {
          if (!event.lengthComputable) return;
          onProgress(event.loaded, event.total);
        };
      }
      xhr.onload = function () {
        var data = null;
        try {
          data = xhr.responseText ? JSON.parse(xhr.responseText) : null;
        } catch (error) {
          data = null;
        }
        if (xhr.status >= 200 && xhr.status < 300) {
          resolve(data);
          return;
        }
        var message =
          data && data.error ? data.error : t('web.error.http', { status: xhr.status });
        var failure = new Error(message);
        failure.status = xhr.status;
        reject(failure);
      };
      xhr.onerror = function () {
        reject(new Error(t('web.error.upload_interrupted')));
      };
      xhr.onabort = function () {
        reject(new Error(t('web.error.upload_cancelled')));
      };
      state.uploadXhr = xhr;
      xhr.send(file);
    }).then(
      function (data) {
        state.uploadXhr = null;
        return data;
      },
      function (error) {
        state.uploadXhr = null;
        throw error;
      }
    );
  }

  function uploadPercent(loaded, total) {
    return total > 0 ? Math.min(100, Math.floor((loaded / total) * 100)) : 0;
  }

  // Uploads started from a modal dialog draw their progress inside that dialog:
  // a modal <dialog> lives in the browser's top layer, so the full-screen
  // overlay can never paint above it.
  function inlineUploadRow() {
    var dialog = document.querySelector('dialog[open]');
    return dialog ? dialog.querySelector('[data-upload]') : null;
  }

  function uploadsInline() {
    return !!inlineUploadRow();
  }

  // Several dialogs own an inline [data-upload] row.  A finished or cancelled
  // upload must clear all of them: hiding only the first row in the document
  // leaves the add-game dialog's old progress line visible when it is reopened.
  function hideUploadRows() {
    var rows = document.querySelectorAll('[data-upload]');
    for (var i = 0; i < rows.length; i += 1) rows[i].classList.add('hidden');
  }

  function showUploadTargets(inline, title, fileLabel) {
    var row = inline ? inlineUploadRow() : null;
    if (row) {
      row.classList.remove('hidden');
      var label = row.querySelector('[data-upload-title]');
      if (label) label.textContent = title || t('web.upload.uploading');
      var file = row.querySelector('[data-upload-file]');
      if (file) file.textContent = fileLabel || '';
      var bar = row.querySelector('[data-upload-bar]');
      if (bar) bar.style.width = '0%';
      var text = row.querySelector('[data-upload-text]');
      if (text) text.textContent = '0%';
      if ($('uploadProgressOverlay')) $('uploadProgressOverlay').classList.add('hidden');
    } else {
      hideUploadRows();
      if ($('uploadProgressOverlay')) $('uploadProgressOverlay').classList.remove('hidden');
      if ($('uploadProgressTitle')) $('uploadProgressTitle').textContent = title || t('web.upload.uploading');
      if ($('uploadProgressFile')) $('uploadProgressFile').textContent = fileLabel || '';
    }
  }

  function beginUpload(title, fileLabel) {
    if (state.uploadBusy) {
      toast(t('web.upload.busy'), 'warn');
      return false;
    }
    if (state.upgradeBusy) {
      toast(t('web.upload.upgrade_busy'), 'warn');
      return false;
    }
    state.uploadBusy = true;
    state.uploadInline = uploadsInline();
    showUploadTargets(state.uploadInline, title, fileLabel);
    setUploadProgress(0, 0);
    return true;
  }

  function setUploadProgress(loaded, total) {
    var percent = uploadPercent(loaded, total);
    var text =
      total > 0 ? percent + '% · ' + fmtBytes(loaded) + ' / ' + fmtBytes(total) : '0%';
    // The dialog can be closed mid-upload; fall back to the overlay so the
    // progress never disappears entirely.
    if (state.uploadInline && !uploadsInline()) {
      state.uploadInline = false;
      hideUploadRows();
      if ($('uploadProgressOverlay')) $('uploadProgressOverlay').classList.remove('hidden');
    }
    if (state.uploadInline) {
      var row = inlineUploadRow();
      if (row) {
        var bar = row.querySelector('[data-upload-bar]');
        if (bar) bar.style.width = percent + '%';
        var label = row.querySelector('[data-upload-text]');
        if (label) label.textContent = text;
      }
    } else {
      if ($('uploadProgressBar')) $('uploadProgressBar').style.width = percent + '%';
      if ($('uploadProgressText')) $('uploadProgressText').textContent = text;
    }
  }

  // Batch pack installs reuse one progress overlay; only its title/file line
  // changes between files. Keep the bar itself where the last upload left it
  // and reset it explicitly when the next file starts.
  function setUploadLabels(title, fileLabel) {
    if (state.uploadInline) {
      var row = inlineUploadRow();
      if (!row) return;
      var label = row.querySelector('[data-upload-title]');
      if (label) label.textContent = title || t('web.upload.uploading');
      var file = row.querySelector('[data-upload-file]');
      if (file) file.textContent = fileLabel || '';
      return;
    }
    if ($('uploadProgressTitle')) {
      $('uploadProgressTitle').textContent = title || t('web.upload.uploading');
    }
    if ($('uploadProgressFile')) $('uploadProgressFile').textContent = fileLabel || '';
  }

  function endUpload() {
    var inline = state.uploadInline;
    state.uploadBusy = false;
    state.uploadXhr = null;
    state.uploadInline = false;
    var hide = function () {
      if (state.uploadBusy) return;
      hideUploadRows();
      if ($('uploadProgressOverlay')) $('uploadProgressOverlay').classList.add('hidden');
    };
    // Keep the finished bar visible for a beat, whichever row it was drawn in.
    void inline;
    setTimeout(hide, 450);
  }

  function isWritable() {
    return !!(state.status && state.status.writable);
  }

  // ------------------------------------------------------------------- Tab

  function hashName() {
    return (window.location.hash || '').replace(/^#/, '');
  }

  function currentTab() {
    var hash = hashName();
    if (Object.prototype.hasOwnProperty.call(TAB_ALIASES, hash)) {
      return TAB_ALIASES[hash];
    }
    return TABS.indexOf(hash) >= 0 ? hash : 'overview';
  }

  function currentRomsView() {
    var hash = hashName();
    if (hash === 'achievements') return 'achievements';
    if (hash === 'roms') return 'library';
    return state.romsView === 'achievements' ? 'achievements' : 'library';
  }

  function currentSettingsTab() {
    var hash = hashName();
    if (hash === 'network') return 'network';
    if (hash === 'about') return 'about';
    return SETTINGS_TABS.indexOf(state.settingsTab) >= 0 ? state.settingsTab : 'startup';
  }

  function showModPanel(name) {
    state.modTab = name === 'mods' ? 'mods' : 'packs';
    var panels = document.querySelectorAll('[data-modpanel]');
    for (var i = 0; i < panels.length; i += 1) {
      panels[i].hidden = panels[i].getAttribute('data-modpanel') !== state.modTab;
    }
    var tabs = document.querySelectorAll('[data-modtab]');
    for (var j = 0; j < tabs.length; j += 1) {
      var active = tabs[j].getAttribute('data-modtab') === state.modTab;
      tabs[j].classList.toggle('active', active);
      tabs[j].setAttribute('aria-selected', active ? 'true' : 'false');
    }
    if (state.modTab === 'mods') loadMods();
    else loadPacks();
  }

  function bindModTabs() {
    var tabs = document.querySelectorAll('[data-modtab]');
    for (var i = 0; i < tabs.length; i += 1) {
      tabs[i].addEventListener('click', function () {
        showModPanel(this.getAttribute('data-modtab'));
      });
    }
  }

  /// The library hosts two views: the game grid and the achievements page.
  /// Both are loaded lazily so opening the library never fetches achievements.
  function showRomsView(view) {
    var wanted = view === 'achievements' ? 'achievements' : 'library';
    state.romsView = wanted;
    var panels = document.querySelectorAll('[data-roms-panel]');
    for (var i = 0; i < panels.length; i += 1) {
      panels[i].hidden = panels[i].getAttribute('data-roms-panel') !== wanted;
    }
    var buttons = document.querySelectorAll('[data-roms-view]');
    for (var j = 0; j < buttons.length; j += 1) {
      var active = buttons[j].getAttribute('data-roms-view') === wanted;
      buttons[j].classList.toggle('active', active);
      buttons[j].setAttribute('aria-selected', active ? 'true' : 'false');
    }
    if (wanted === 'library') loadRoms();
    else showAchTab(state.achTab || 'public');
  }

  // ------------------------------------------------------ 设置页内小节导航
  // Long settings sub-tabs (游戏与模拟器 / 声音与灯效 / 系统) get a sticky row of
  // section jumps built from each visible card's heading. Conditional cards
  // (emulatorCard / fcSettingsCard) toggle `hidden` asynchronously, so the row
  // follows the panel through a MutationObserver instead of a fixed list.
  var settingsTocObserver = null;

  function settingsCardTitle(card) {
    var h2 = card.querySelector('h2');
    if (!h2) return '';
    var clone = h2.cloneNode(true);
    var badges = clone.querySelectorAll('.card-badge');
    for (var i = 0; i < badges.length; i += 1) {
      if (badges[i].parentNode) badges[i].parentNode.removeChild(badges[i]);
    }
    return (clone.textContent || '').trim();
  }

  function jumpToSettingsCard(item) {
    var id = item.getAttribute('data-toc-target');
    var target = id ? document.getElementById(id) : null;
    if (!target || target.hidden) return;
    var toc = item.parentNode;
    var items = toc.querySelectorAll('.settings-toc-item');
    for (var i = 0; i < items.length; i += 1) {
      items[i].classList.toggle('active', items[i] === item);
    }
    var header = document.querySelector('.app-header');
    var headH = header ? header.getBoundingClientRect().height : 64;
    var tocH = toc && !toc.hidden ? toc.getBoundingClientRect().height : 0;
    var y = target.getBoundingClientRect().top + window.pageYOffset - headH - tocH - 18;
    window.scrollTo({ top: y > 0 ? y : 0, behavior: 'smooth' });
  }

  function rebuildSettingsToc(panel) {
    if (!panel) return;
    var toc = panel.querySelector(':scope > .settings-toc');
    if (!toc) {
      toc = document.createElement('div');
      toc.className = 'settings-toc';
      toc.setAttribute('role', 'navigation');
      toc.setAttribute('data-bound', '1');
      toc.addEventListener('click', function (event) {
        var node = event.target;
        while (node && node !== toc && !(node.classList && node.classList.contains('settings-toc-item'))) {
          node = node.parentNode;
        }
        if (!node || node === toc) return;
        jumpToSettingsCard(node);
      });
      panel.insertBefore(toc, panel.firstChild);
    }
    toc.setAttribute('aria-label', t('web.settings.tocAria'));
    var grid = panel.querySelector(':scope > .grid');
    var cards = grid ? grid.querySelectorAll(':scope > section.card') : [];
    var visible = [];
    for (var i = 0; i < cards.length; i += 1) {
      if (!cards[i].hidden) visible.push(cards[i]);
    }
    toc.textContent = '';
    if (visible.length < 3) {
      toc.hidden = true;
      return;
    }
    toc.hidden = false;
    for (var j = 0; j < visible.length; j += 1) {
      var card = visible[j];
      var title = settingsCardTitle(card);
      if (!title) continue;
      if (!card.id) card.id = 'settingsCard_' + state.settingsTab + '_' + j;
      var button = document.createElement('button');
      button.type = 'button';
      button.className = 'settings-toc-item';
      button.setAttribute('data-toc-target', card.id);
      button.textContent = title;
      toc.appendChild(button);
    }
    if (!toc.children.length) toc.hidden = true;
  }

  function watchSettingsToc(panel) {
    if (settingsTocObserver) {
      settingsTocObserver.disconnect();
      settingsTocObserver = null;
    }
    if (!panel) return;
    rebuildSettingsToc(panel);
    if (!window.MutationObserver) return;
    settingsTocObserver = new MutationObserver(function (records) {
      for (var i = 0; i < records.length; i += 1) {
        var target = records[i].target;
        if (target && target.tagName === 'SECTION' && target.classList.contains('card')) {
          rebuildSettingsToc(panel);
          return;
        }
      }
    });
    settingsTocObserver.observe(panel, {
      subtree: true,
      attributes: true,
      attributeFilter: ['hidden']
    });
  }

  /// Settings sub-tabs pull their own data every time they become visible, so a
  /// value changed on the device (or elsewhere) is not shown stale.
  function showSettingsTab(name) {
    var wanted = SETTINGS_TABS.indexOf(name) >= 0 ? name : 'startup';
    state.settingsTab = wanted;
    var panels = document.querySelectorAll('[data-settings-panel]');
    var activePanel = null;
    for (var i = 0; i < panels.length; i += 1) {
      var isWanted = panels[i].getAttribute('data-settings-panel') === wanted;
      panels[i].hidden = !isWanted;
      if (isWanted) activePanel = panels[i];
    }
    var buttons = document.querySelectorAll('[data-settings-tab]');
    for (var j = 0; j < buttons.length; j += 1) {
      var active = buttons[j].getAttribute('data-settings-tab') === wanted;
      buttons[j].classList.toggle('active', active);
      buttons[j].setAttribute('aria-selected', active ? 'true' : 'false');
    }
    watchSettingsToc(activePanel);
    if (wanted === 'startup') {
      loadWebSettings();
    } else if (wanted === 'appearance') {
      loadBackdrops();
      loadMasks();
      loadBezel();
    } else if (wanted === 'games') {
      loadWebSettings();
      loadLinkTrust();
    } else if (wanted === 'av') {
      loadSwitchSfx();
      loadBgm();
      loadLedConfig();
    } else if (wanted === 'network') {
      loadNetworkStatus();
    } else if (wanted === 'system') {
      loadWebSettings();
      loadClock();
      loadUpgradeStatus();
      loadCryptoKeyStatus();
      loadSync();
    } else {
      renderAbout();
      loadUpgradeStatus();
    }
    if (!state.status) refreshStatus().catch(function () {});
  }

  function bindPageSwitches() {
    var romsButtons = document.querySelectorAll('[data-roms-view]');
    for (var i = 0; i < romsButtons.length; i += 1) {
      romsButtons[i].addEventListener('click', function () {
        var view = this.getAttribute('data-roms-view');
        var hash = view === 'achievements' ? '#achievements' : '#roms';
        if (window.location.hash !== hash) window.location.hash = hash;
        else showRomsView(view);
      });
    }
    var settingsButtons = document.querySelectorAll('[data-settings-tab]');
    for (var j = 0; j < settingsButtons.length; j += 1) {
      settingsButtons[j].addEventListener('click', function () {
        var tab = this.getAttribute('data-settings-tab');
        state.settingsTab = tab;
        // The menu has one #settings entry; the sub-tab lives in memory so the
        // back button does not walk through every settings section.
        try {
          window.history.replaceState(null, '', '#settings');
        } catch (error) {
          /* file:// or a locked history still keeps the in-memory state */
        }
        showSettingsTab(tab);
      });
    }
  }

  function showTab(tab) {
    if (tab !== 'mods') { closeModDetail(); closeModUi(); }
    if (tab !== 'files') {
      closeFilePreview();
      closeMoveDialog();
      closeFileAction();
    }
    if (tab !== 'shots') closeShot();
    var tabs = document.querySelectorAll('.tab');
    for (var index = 0; index < tabs.length; index += 1) {
      tabs[index].classList.toggle('active', tabs[index].getAttribute('data-tab') === tab);
    }
    var pages = document.querySelectorAll('.page');
    for (var pageIndex = 0; pageIndex < pages.length; pageIndex += 1) {
      pages[pageIndex].hidden = pages[pageIndex].getAttribute('data-page') !== tab;
    }
    if (tab === 'overview') {
      refreshStatus().then(loadOverview).catch(function () {});
    } else if (tab === 'roms') {
      showRomsView(currentRomsView());
    } else if (tab === 'saves') {
      loadSaves();
    } else if (tab === 'shots') {
      loadShots();
    } else if (tab === 'sync') {
      loadSync();
    } else if (tab === 'mods') {
      showModPanel(state.modTab || 'packs');
    } else if (tab === 'files') {
      loadFiles();
    } else if (tab === 'settings') {
      showSettingsTab(currentSettingsTab());
    }
  }

  // ---------------------------------------------------------------- 概览页

  function refreshStatus() {
    return api('/api/status')
      .then(function (status) {
        state.status = status;
        state.offlineNotified = false;
        checkPageUpdate(status);
        renderStatus();
        applyWritable();
        return status;
      })
      .catch(function (error) {
        state.status = null;
        var chip = $('statusChip');
        if (chip) chip.className = 'status-chip offline';
        var text = $('statusText');
        if (text) text.textContent = t('web.status.connection_lost');
        if (!state.offlineNotified) {
          state.offlineNotified = true;
          showError(error, t('web.error.device_status'));
        }
        throw error;
      });
  }

  function renderStatus() {
    var status = state.status;
    if (!status) return;

    var fileHint = $('fileHint');
    if (fileHint) {
      var fileHintKey = status.developer_mode ? 'web.files.hintDeveloper' : 'web.files.hint';
      fileHint.setAttribute('data-i18n', fileHintKey);
      fileHint.textContent = t(fileHintKey);
      fileHint.className = status.developer_mode ? 'hint warn' : 'hint';
    }

    var chip = $('statusChip');
    var chipText = $('statusText');
    if (chip && chipText) {
      if (!status.writable) {
        chip.className = 'status-chip readonly';
        chipText.textContent = t('web.overview.readonly_busy');
      } else if (status.network && status.network.connected) {
        chip.className = 'status-chip online';
        chipText.textContent = t('web.overview.online', {
          ssid: status.network.ssid || t('web.overview.wifi_connected')
        });
      } else {
        chip.className = 'status-chip offline';
        chipText.textContent = t('web.overview.wifi_off');
      }
    }

    $('slotVersion').textContent = slotVersionLabel(status, true);
    $('linkslotVersion').textContent = 'LinkSave ' + (status.linkslot || 'unknown');

    var network = status.network || {};
    var storage = status.storage || {};
    var web = status.web || {};

    var device = status.device || 'linkSlot';
    var wifiText = network.connected
      ? t('web.overview.wifi_connected')
      : t('web.overview.wifi_off');
    var ip = network.ip || t('web.overview.no_ipv4');
    var states = storage.states || 0;
    var battery = storage.battery || 0;
    var games = state.overviewRomsCount != null ? state.overviewRomsCount : (storage.games || 0);
    var platforms = state.overviewPlatforms || 0;

    $('ovDevice').textContent = device;
    $('ovDeviceSub').textContent = ip + ' · ' + wifiText;
    $('ovLibrary').textContent = String(games || 0);
    $('ovLibrarySub').textContent = platforms
      ? t('web.overview.librarySub', { count: platforms })
      : t('web.overview.scanned');
    $('ovSaves').textContent = String(states + battery);
    $('ovSavesSub').textContent = t('web.overview.states_saves', { states: states, battery: battery });
    $('ovPlaytime').textContent = fmtDurationShort(storage.playtime_seconds);
    $('ovStorage').textContent = status.disk
      ? t('web.overview.diskValue', { free: fmtBytes(status.disk.free), total: fmtBytes(status.disk.total) })
      : t('web.overview.states_saves', { states: states, battery: battery });
    $('ovVersion').textContent = slotVersionLabel(status, true);
    $('ovNetwork').textContent = network.connected
      ? 'WiFi · ' + (network.ip || ip)
      : t('web.overview.wifi_off');

    renderAbout();
  }

  function renderAbout() {
    var status = state.status;
    if (!status) return;
    var web = status.web || {};
    $('aboutSlot').textContent = slotVersionLabel(status, false);
    $('aboutLinkSlot').textContent = status.linkslot || 'unknown';
    $('aboutPaperPlane').textContent = status.paperplane_build || t('web.about.paperplaneUnknown');
    $('aboutWeb').textContent = t('web.overview.web_port', { port: web.port || '—' });
    $('aboutUrl').textContent = web.url || '—';
    var authorVersion = $('aboutAuthorVersion');
    if (authorVersion) authorVersion.textContent = slotVersionLabel(status, true);
    var authorDevice = $('aboutAuthorDevice');
    if (authorDevice) {
      authorDevice.textContent = status.device || t('web.about.paperplaneUnknown');
    }
    var authorBuild = $('aboutAuthorBuild');
    if (authorBuild) {
      var build = status.build || {};
      authorBuild.textContent = build.date
        ? String(build.serial || '').toUpperCase() + (build.dirty ? '*' : '') + ' · ' + build.date
        : '—';
    }
    renderUpgradeStatus();
  }

  // 正式包只有 1.4.6；DEV 包由后端校验 version.json 的版本和 commit 后
  // 给出 slot_dev（如 dev-004），Web 端统一显示为 1.4.6-dev-004 /
  // v1.4.6-dev-004。文件缺失或与运行中的二进制不匹配时不附加旧标签。
  function slotVersionLabel(status, leadingV) {
    var prefix = leadingV ? 'v' : '';
    if (!status || !status.slot) return prefix + '—';
    var dev = status.slot_dev ? '-' + status.slot_dev : '';
    return prefix + status.slot + dev;
  }

  // -------------------------------------------------------------- 概览数据

  function overviewCoverClass(platform) {
    return 'p-' + String(platform || '').toLowerCase().replace(/[^a-z0-9]/g, '');
  }

  function overviewUnitLatest(unit) {
    var latest = 0;
    var states = (unit && unit.states) || [];
    var battery = (unit && unit.battery) || [];
    for (var i = 0; i < states.length; i += 1) latest = Math.max(latest, states[i].mtime || 0);
    for (var j = 0; j < battery.length; j += 1) latest = Math.max(latest, battery[j].mtime || 0);
    return latest;
  }

  function overviewSyncKey(platform, emulator, game) {
    return String(platform || '') + '\u0000' + String(emulator || '') + '\u0000' + String(game || '');
  }

  function renderOverviewGames(roms, saves, sync) {
    var container = $('ovRecentGames');
    if (!container) return;
    var units = ((saves && saves.units) || []).slice();
    units.sort(function (a, b) {
      var byTime = overviewUnitLatest(b) - overviewUnitLatest(a);
      if (byTime) return byTime;
      return String(a.game || '').localeCompare(String(b.game || ''));
    });

    var synced = {};
    ((sync && sync.caches) || []).forEach(function (cache) {
      synced[overviewSyncKey(cache.platform, cache.emulator, cache.game)] = true;
    });

    var rows = [];
    if (units.length) {
      units.slice(0, 4).forEach(function (unit) {
        var key = overviewSyncKey(unit.platform, unit.emulator, unit.game);
        var meta = [unit.platform || '—', unit.emulator || '—'];
        meta.push(synced[key] ? t('web.overview.synced') : t('web.overview.local'));
        var time = unit.playtime_total_seconds || unit.playtime_seconds;
        rows.push(
          '<div class="ov-game">' +
            '<span class="ov-cover ' + overviewCoverClass(unit.platform) + '"></span>' +
            '<span><div class="ov-game-name">' + esc(unit.game || t('web.roms.unnamed')) + '</div>' +
            '<div class="ov-game-meta">' + esc(meta.join(' · ')) + '</div></span>' +
            '<span class="ov-game-time">' + esc(fmtDurationShort(time)) + '</span>' +
          '</div>'
        );
      });
    } else {
      ((roms && roms.games) || []).slice(0, 4).forEach(function (game) {
        rows.push(
          '<div class="ov-game">' +
            '<span class="ov-cover ' + overviewCoverClass(game.platform) + '"></span>' +
            '<span><div class="ov-game-name">' + esc(gameName(game) || t('web.roms.unnamed')) + '</div>' +
            '<div class="ov-game-meta">' + esc((game.platform || '—') + ' · ' + t('web.overview.local')) + '</div></span>' +
            '<span class="ov-game-time">' + esc(fmtBytes(game.size)) + '</span>' +
          '</div>'
        );
      });
    }
    container.innerHTML = rows.length ? rows.join('') : '<div class="empty">' + esc(t('web.overview.noGames')) + '</div>';
  }

  function renderOverviewSync(sync, saves) {
    var container = $('ovSyncReceipt');
    if (!container) return;
    var cache = ((sync && sync.caches) || [])[0];
    if (!cache) {
      container.innerHTML = '<div class="empty">' + esc(t('web.overview.noSync')) + '</div>';
      return;
    }
    var unit = ((saves && saves.units) || []).find(function (item) {
      return item.platform === cache.platform &&
        item.emulator === cache.emulator &&
        item.game === cache.game;
    });
    var stamp = String(cache.synced_at || '').replace('T', ' ').replace('Z', '').slice(0, 16);
    var sizeOf = function (items) {
      return (items || []).reduce(function (sum, item) { return sum + (item.size || 0); }, 0);
    };
    var fileCount = function (items) {
      return (items || []).length;
    };
    var rows;
    if (unit) {
      rows =
        '<div class="row"><span>' + esc(t('web.overview.statesLabel')) + '</span><span>' +
          esc(fmtBytes(sizeOf(unit.states))) + ' · ' + esc(t('web.overview.fileCount', { count: fileCount(unit.states) })) +
        '</span></div>' +
        '<div class="row"><span>' + esc(t('web.overview.battery')) + '</span><span>' +
          esc(fmtBytes(sizeOf(unit.battery))) + ' · ' + esc(t('web.overview.fileCount', { count: fileCount(unit.battery) })) +
        '</span></div>';
    } else {
      rows =
        '<div class="row"><span>' + esc(t('web.overview.syncVersion')) + '</span><span>v' + esc(String(cache.version || '—')) + '</span></div>';
    }
    rows += '<div class="row"><span>' + esc(t('web.overview.syncTime')) + '</span><span>' + esc(stamp || '—') + '</span></div>';
    container.innerHTML =
      '<div class="ov-receipt"><div class="ov-receipt-inner">' +
        '<span class="stamp">' + esc(t('web.overview.done')) + '</span>' +
        '<div class="micro">SYNC RECEIPT / ' + esc(t('web.overview.syncReceipt')) + '</div>' +
        '<div class="title">' + esc(t('web.overview.syncDone')) + '</div>' +
        '<div class="sub">' + esc((cache.game || '—') + ' · ' + (cache.platform || '—') + ' / ' + (cache.emulator || '—')) + '</div>' +
        '<div class="rule"></div>' + rows +
      '</div></div>';
  }

  function renderOverviewActivity(sync) {
    var container = $('ovActivity');
    if (!container) return;
    var lines = ((sync && sync.log_tail) || []).filter(function (line) { return String(line || '').trim(); });
    lines = lines.slice(-3);
    if (!lines.length) {
      container.innerHTML = '<div class="empty">' + esc(t('web.overview.noActivity')) + '</div>';
      return;
    }
    container.innerHTML = lines.map(function (line) {
      var text = String(line).trim();
      var match = text.match(/(\d{2}:\d{2}:\d{2})/);
      var time = match ? match[1] : '—';
      var rest = match ? text.replace(match[1], '').trim() : text;
      return '<div class="row"><b>' + esc(time) + '</b><span>' + esc(rest.slice(0, 140)) + '</span></div>';
    }).join('');
  }

  function loadOverview() {
    return Promise.all([
      api('/api/roms').catch(function () { return { games: [] }; }),
      api('/api/saves').catch(function () { return { units: [] }; }),
      api('/api/sync').catch(function () { return {}; })
    ]).then(function (results) {
      var roms = results[0] || {};
      var saves = results[1] || {};
      var sync = results[2] || {};
      state.sync = sync;
      var games = roms.games || [];
      var platforms = {};
      games.forEach(function (game) { platforms[game.platform] = true; });
      state.overviewRomsCount = games.length;
      state.overviewPlatforms = Object.keys(platforms).length;
      renderOverviewGames(roms, saves, sync);
      renderOverviewSync(sync, saves);
      renderOverviewActivity(sync);
      if (state.status) renderStatus();
    });
  }

  // -------------------------------------------------------------- 成就页

  var achGames = [];

  var ACH_ACCENTS = {
    'builtin:first-launch': '#7A5620',
    'builtin:play-1h': '#3F6B5A',
    'builtin:play-5h': '#B07123',
    'builtin:launch-10': '#6B5A8E',
    'builtin:launch-30': '#A8342F'
  };

  function showAchTab(tab) {
    var wanted = tab === 'pack' ? 'pack' : 'public';
    state.achTab = wanted;
    var tabs = document.querySelectorAll('[data-ach-tab]');
    for (var i = 0; i < tabs.length; i += 1) {
      var active = tabs[i].getAttribute('data-ach-tab') === wanted;
      tabs[i].classList.toggle('active', active);
      tabs[i].setAttribute('aria-selected', active ? 'true' : 'false');
    }
    var panels = document.querySelectorAll('[data-ach-panel]');
    for (var j = 0; j < panels.length; j += 1) {
      panels[j].hidden = panels[j].getAttribute('data-ach-panel') !== wanted;
    }
    if (wanted === 'public') {
      loadPublicAchievements();
    } else {
      loadAchievements();
    }
  }

  function loadPublicAchievements() {
    var list = $('publicAchList');
    if (!list) return;
    list.innerHTML = '<div class="muted small">' + t('web.common.reading') + '</div>';
    var summary = $('publicAchSummary');
    if (summary) summary.textContent = '';
    api('/api/achievements/public')
      .then(renderPublicAchievements)
      .catch(function (error) {
        list.textContent = t('web.achievements.publicLoadFailed');
        showError(error, t('web.achievements.publicLoadFailed'));
      });
  }

  function renderPublicAchievements(data) {
    var list = $('publicAchList');
    if (!list) return;
    var info = (data && data.summary) || {};
    var summary = $('publicAchSummary');
    if (summary) {
      summary.textContent = t('web.achievements.publicSummary', {
        games: info.games || 0,
        points: info.points || 0,
        total_points: info.total_points || 0
      });
    }
    var achievements = (data && data.achievements) || [];
    list.innerHTML = '';
    achievements.forEach(function (achievement) {
      var games = achievement.games || [];
      var card = document.createElement('div');
      card.className = 'public-ach-card';
      card.setAttribute('data-ach-id', achievement.id || '');
      card.style.borderLeftColor = ACH_ACCENTS[achievement.id] || 'var(--accent)';

      var head = document.createElement('div');
      head.className = 'public-ach-head';

      if (achievement.badge) {
        var badge = document.createElement('img');
        badge.className = 'public-ach-badge';
        badge.src = achievement.badge;
        badge.alt = '';
        badge.loading = 'lazy';
        badge.onerror = function () { badge.remove(); };
        head.appendChild(badge);
      }

      var body = document.createElement('div');
      body.className = 'public-ach-body';
      var name = document.createElement('div');
      name.className = 'public-ach-name';
      name.textContent = achievement.title || achievement.id || '';
      var desc = document.createElement('div');
      desc.className = 'public-ach-desc';
      desc.textContent = achievement.description || '';
      var meta = document.createElement('div');
      meta.className = 'public-ach-meta';
      meta.textContent = t('web.achievements.pointsValue', {
        points: achievement.points || 0
      });
      body.appendChild(name);
      body.appendChild(desc);
      body.appendChild(meta);
      head.appendChild(body);

      var count = document.createElement('span');
      count.className = 'public-ach-count';
      count.textContent = t('web.achievements.publicGames', { count: games.length });
      head.appendChild(count);
      card.appendChild(head);

      var gameList = document.createElement('div');
      gameList.className = 'public-ach-games';
      if (!games.length) {
        var empty = document.createElement('span');
        empty.className = 'muted small';
        empty.textContent = t('web.achievements.publicEmpty');
        gameList.appendChild(empty);
      } else {
        games.forEach(function (game, index) {
          var chip = document.createElement('span');
          chip.className = 'public-game' + (index >= 4 ? ' extra' : '');
          var platform = document.createElement('span');
          platform.className = 'public-game-platform';
          platform.textContent = game.platform || '';
          var title = document.createElement('span');
          title.className = 'public-game-title';
          title.textContent = game.title || game.stem || '';
          chip.appendChild(platform);
          chip.appendChild(title);
          gameList.appendChild(chip);
        });
        if (games.length > 4) {
          var more = document.createElement('button');
          more.type = 'button';
          more.className = 'public-ach-more';
          more.textContent = t('web.achievements.publicMore', { count: games.length });
          more.addEventListener('click', function () {
            var open = card.classList.toggle('show-all');
            more.textContent = open
              ? t('web.achievements.publicHide')
              : t('web.achievements.publicMore', { count: games.length });
          });
          gameList.appendChild(more);
        }
      }
      card.appendChild(gameList);
      list.appendChild(card);
    });
  }

  function loadAchievements() {
    var list = $('achList');
    var select = $('achGameSelect');
    if (!list || !select) return;
    list.innerHTML = '<div class="muted small">' + t('web.common.reading') + '</div>';
    $('achSummary').textContent = '';
    $('achGameHint').textContent = '';
    $('achBar').style.width = '0%';
    api('/api/achievements')
      .then(function (data) {
        achGames = (data && data.games) || [];
        if ($('achGameFilter')) $('achGameFilter').value = '';
        fillAchSelect('');
      })
      .catch(function (error) {
        list.textContent = t('web.achievements.loadFailed');
        showError(error, t('web.achievements.loadFailed'));
      });
  }

  function fillAchSelect(query) {
    var select = $('achGameSelect');
    var list = $('achList');
    var needle = (query || '').trim().toLowerCase();
    var games = achGames.filter(function (game) {
      if (!needle) return true;
      var title = (game.title || '').toLowerCase();
      var platform = (game.platform || '').toLowerCase();
      return title.indexOf(needle) >= 0 || platform.indexOf(needle) >= 0;
    });
    select.innerHTML = '';
    if (!games.length) {
      select.disabled = true;
      list.textContent = achGames.length
        ? t('web.achievements.noMatch')
        : t('web.achievements.noDefs');
      $('achSummary').textContent = '';
      $('achBar').style.width = '0%';
      return;
    }
    select.disabled = false;
    games.forEach(function (game) {
      var option = document.createElement('option');
      var identity = game.sha256 || game.stem;
      option.value = game.platform + '\u0000' + identity;
      option.textContent =
        game.title + ' (' + game.platform + ') ' +
        (game.unlocked || 0) + '/' + (game.total || 0);
      select.appendChild(option);
    });
    var same = function (game) {
      return game.platform + '\u0000' + (game.sha256 || game.stem) === state.achGame;
    };
    var chosen = games.some(same)
      ? state.achGame
      : games[0].platform + '\u0000' + (games[0].sha256 || games[0].stem);
    select.value = chosen;
    select.onchange = function () {
      loadAchievementGame(select.value);
    };
    loadAchievementGame(chosen);
  }

  function loadAchievementGame(value) {
    var list = $('achList');
    var parts = (value || '').split('\u0000');
    if (parts.length !== 2 || !parts[0] || !parts[1]) return;
    state.achGame = value;
    list.innerHTML = '<div class="muted small">' + t('web.common.reading') + '</div>';
    var identity = parts[1];
    var is_sha = /^[0-9a-fA-F]{64}$/.test(identity);
    api(
      '/api/achievements/game?platform=' +
        encodeURIComponent(parts[0]) +
        (is_sha ? '&sha256=' : '&stem=') +
        encodeURIComponent(identity)
    )
      .then(renderAchievementGame)
      .catch(function (error) {
        list.textContent = t('web.achievements.gameFailed');
        showError(error, t('web.achievements.gameFailed'));
      });
  }

  function renderAchievementGame(data) {
    var game = (data && data.game) || {};
    var summary = (data && data.summary) || {};
    var unlocked = summary.unlocked || 0;
    var total = summary.total || 0;
    var points = summary.points || 0;

    $('achSummary').textContent = t('web.achievements.summary', {
      unlocked: unlocked,
      total: total,
      points: points
    });
    $('achGameHint').textContent =
      (game.title || '') + (game.platform ? ' · ' + game.platform : '');
    $('achBar').style.width = (total ? Math.round((unlocked * 100) / total) : 0) + '%';

    var list = $('achList');
    list.innerHTML = '';
    var rows = (data && data.achievements) || [];
    if (!rows.length) {
      list.textContent = t('web.achievements.empty');
      return;
    }
    rows.forEach(function (achievement) {
      var row = document.createElement('div');
      row.className = 'ach-row' + (achievement.unlocked ? '' : ' locked');

      var mark = document.createElement('span');
      mark.className = 'ach-mark';
      mark.textContent = achievement.unlocked ? '✓' : '○';

      var body = document.createElement('div');
      body.className = 'ach-body';
      var name = document.createElement('div');
      name.className = 'ach-name';
      name.textContent = achievement.title || achievement.id || '';
      var desc = document.createElement('div');
      desc.className = 'ach-desc';
      desc.textContent = achievement.description || '';
      body.appendChild(name);
      body.appendChild(desc);

      var meta = document.createElement('div');
      meta.className = 'ach-meta';
      var pts = document.createElement('span');
      pts.textContent = t('web.achievements.pointsValue', { points: achievement.points });
      if (achievement.unlocked) pts.className = 'ok';
      meta.appendChild(pts);
      if (achievement.unlocked && achievement.at) {
        var when = document.createElement('span');
        when.textContent = new Date(achievement.at * 1000).toLocaleString();
        meta.appendChild(when);
      }

      row.appendChild(mark);
      if (achievement.badge) {
        var badge = document.createElement('img');
        badge.className = 'ach-badge';
        badge.src = achievement.badge;
        badge.alt = '';
        badge.loading = 'lazy';
        badge.onerror = function () {
          badge.remove();
        };
        row.appendChild(badge);
      }
      row.appendChild(body);
      row.appendChild(meta);
      list.appendChild(row);
    });
  }

  function renderUpgradeStatus() {
    var element = $('upgradeStatus');
    if (!element) return;
    var upgrade = state.upgrade || {};
    var stateName = upgrade.state || 'idle';
    var kind = upgrade.kind || 'app';
    var target = upgrade.target || '?';
    var current = upgrade.current_os_version || upgrade.current || '?';
    var isOs = kind === 'os';
    var button = $('upgradeUpload');
    if (button) {
      button.disabled = !isWritable() || !!state.upgradeBusy || stateName === 'applying' || stateName === 'rebooting';
    }
    if (!state.upgradeBusy) {
      if (stateName === 'applying') {
        showApplyProgress(upgrade.progress || 0);
      } else {
        hideUpgradeProgress();
      }
    }
    if (stateName === 'staged') {
      if (isOs && upgrade.compatible === false) {
        element.className = 'hint warn';
        element.textContent = t('web.upgrade.staged_os_incompat', {
          version: target,
          reason: upgrade.compat_error || ''
        });
      } else if (isOs) {
        element.className = 'hint ok';
        element.textContent = t('web.upgrade.staged_os', {
          version: target,
          current: current
        });
      } else {
        element.className = 'hint ok';
        element.textContent = upgrade.same_version
          ? t('web.upgrade.staged_same', { version: target })
          : t('web.upgrade.staged', {
              version: target,
              files: upgrade.files || 0
            });
      }
    } else if (stateName === 'failed') {
      element.className = 'hint error';
      element.textContent = isOs
        ? t('web.upgrade.failed_os', {
            current: current,
            message: upgrade.message || t('web.error.unknown')
          })
        : t('web.upgrade.failed', {
            message: upgrade.message || t('web.error.unknown')
          });
    } else if (stateName === 'applying') {
      element.className = 'hint warn';
      element.textContent = isOs
        ? t('web.upgrade.applying_os', {
            version: target,
            from: upgrade.from_os_version || current,
            step: upgradeStageText(upgrade.stage_step),
            progress: upgrade.progress || 0
          })
        : t('web.upgrade.applying');
    } else if (stateName === 'rebooting') {
      element.className = 'hint warn';
      element.textContent = isOs
        ? t('web.upgrade.rebooting_os', { version: target })
        : t('web.upgrade.applying');
    } else if (stateName === 'done') {
      element.className = 'hint ok';
      element.textContent = isOs
        ? t('web.upgrade.done_os', { version: target })
        : t('web.upgrade.done', { version: target });
    } else if (stateName === 'rolled_back') {
      element.className = 'hint warn';
      element.textContent = t('web.upgrade.rolled_back', {
        current: upgrade.current_os_version || '?',
        message: upgrade.message || ''
      });
    } else {
      element.className = 'hint';
      element.textContent = t('web.upgrade.empty');
    }
  }

  function upgradeStageText(code) {
    if (code === 'app') return t('web.upgrade.step_l2');
    if (code === 'system') return t('web.upgrade.step_l1');
    if (code === 'finalize') return t('web.upgrade.step_finalize');
    return t('web.upgrade.step_l2');
  }

  function showApplyProgress(percent) {
    var box = $('upgradeProgress');
    var bar = $('upgradeProgressBar');
    var text = $('upgradeProgressText');
    if (!box || !bar || !text) return;
    var p = Math.max(0, Math.min(100, Math.floor(Number(percent) || 0)));
    box.classList.remove('hidden');
    box.classList.remove('is-verifying');
    box.setAttribute('aria-valuenow', String(p));
    bar.style.width = p + '%';
    text.textContent = p + '%';
  }

  function scheduleUpgradePoll() {
    if (state.upgradeTimer) {
      clearTimeout(state.upgradeTimer);
      state.upgradeTimer = null;
    }
    var upgrade = state.upgrade || {};
    if (upgrade.state !== 'applying' && upgrade.state !== 'rebooting') {
      state.upgradePollDeadline = 0;
      return;
    }
    if (!state.upgradePollDeadline) {
      state.upgradePollDeadline = Date.now() + 10 * 60 * 1000;
    }
    if (Date.now() > state.upgradePollDeadline) return;
    state.upgradeTimer = setTimeout(function () {
      state.upgradeTimer = null;
      pollUpgradeTick();
    }, 1500);
  }

  function pollUpgradeTick() {
    var prevState = (state.upgrade && state.upgrade.state) || '';
    api('/api/upgrade/status')
      .then(function (upgrade) {
        state.upgrade = upgrade || {};
        var nextState = state.upgrade.state || '';
        renderUpgradeStatus();
        if (nextState === 'done' && (prevState === 'applying' || prevState === 'rebooting')) {
          toast(t('web.upgrade.done_os', { version: state.upgrade.target || '?' }), 'ok', 10000);
          refreshStatus().catch(function () {});
        } else if (nextState === 'rolled_back' && (prevState === 'applying' || prevState === 'rebooting')) {
          toast(t('web.upgrade.rolled_back_short', { current: state.upgrade.current_os_version || '?' }), 'warn', 10000);
          refreshStatus().catch(function () {});
        } else if (nextState === 'failed' && (prevState === 'applying' || prevState === 'rebooting')) {
          toast(t('web.upgrade.upload_failed'), 'error', 8000);
        }
        scheduleUpgradePoll();
      })
      .catch(function () {
        // Device is rebooting (or web daemon is restarting): keep the
        // rebooting indicator and keep polling until it comes back.
        if (state.upgrade && (state.upgrade.state === 'applying' || state.upgrade.state === 'rebooting')) {
          state.upgrade.state = 'rebooting';
          renderUpgradeStatus();
        }
        scheduleUpgradePoll();
      });
  }

  function loadUpgradeStatus() {
    return api('/api/upgrade/status')
      .then(function (upgrade) {
        state.upgrade = upgrade;
        renderUpgradeStatus();
        scheduleUpgradePoll();
      })
      .catch(function (error) {
        var element = $('upgradeStatus');
        if (element) {
          element.className = 'hint error';
          element.textContent = t('web.error.upgrade_status', {
            message: error.message || error
          });
        }
      });
  }

  function uploadUpgrade() {
    if (state.upgradeBusy) return;
    if (state.uploadBusy) {
      toast(t('web.upload.busy'), 'warn');
      return;
    }
    if (!isWritable()) {
      toast(t('web.upgrade.readonly'), 'warn');
      return;
    }
    var curUpgrade = state.upgrade || {};
    if (curUpgrade.state === 'applying' || curUpgrade.state === 'rebooting') {
      toast(t('web.upgrade.busy_install'), 'warn', 6000);
      return;
    }
    var input = $('upgradeFile');
    var file = input && input.files && input.files[0] ? input.files[0] : null;
    if (!file) {
      toast(t('web.upgrade.choose'), 'warn');
      return;
    }
    if (!/\.zip$/i.test(file.name || '')) {
      toast(t('web.upgrade.not_zip'), 'error');
      return;
    }
    if (file.size > upgradeUploadCap()) {
      toast(t('web.upgrade.too_large', { limit: upgradeUploadLimitText() }), 'error');
      return;
    }
    var button = $('upgradeUpload');
    state.upgradeBusy = true;
    if (button) {
      button.disabled = true;
      button.textContent = t('web.upgrade.uploading');
    }
    var element = $('upgradeStatus');
    if (element) {
      element.className = 'hint';
      element.textContent = t('web.upgrade.verifying');
    }
    showUpgradeProgress(0, file.size);
    uploadWithProgress('POST', '/api/upgrade', file, 'application/zip', function (loaded, total) {
      showUpgradeProgress(loaded, total);
    })
      .then(function (result) {
        state.upgrade = Object.assign({}, result, {
          state: result.state || 'staged'
        });
        renderUpgradeStatus();
        if (result.kind === 'os' && result.compatible === false) {
          toast(t('web.upgrade.staged_os_incompat', {
            version: result.target || '?',
            reason: result.compat_error || ''
          }), 'warn', 10000);
        } else if (result.kind === 'os') {
          toast(t('web.upgrade.uploaded_os', { version: result.target || '?' }), 'ok', 8000);
        } else {
          toast(t('web.upgrade.uploaded', { version: result.target || '?' }), 'ok', 7000);
        }
      })
      .catch(function (error) {
        showError(error, t('web.upgrade.upload_failed'));
        loadUpgradeStatus();
      })
      .then(function () {
        state.upgradeBusy = false;
        hideUpgradeProgress();
        if (button) {
          button.disabled = !isWritable();
          button.textContent = t('web.about.upgradeUpload');
        }
        if (input) input.value = '';
      });
  }

  // The bar fills as the bytes go out, then shimmers while the device unpacks
  // and verifies the package (the upload itself is already done).
  function showUpgradeProgress(loaded, total) {
    var box = $('upgradeProgress');
    var bar = $('upgradeProgressBar');
    var text = $('upgradeProgressText');
    if (!box || !bar || !text) return;
    box.classList.remove('hidden');
    var percent = total > 0 ? Math.min(100, Math.floor((loaded / total) * 100)) : 0;
    box.setAttribute('aria-valuenow', String(percent));
    var done = total > 0 && loaded >= total;
    box.classList.toggle('is-verifying', done);
    bar.style.width = percent + '%';
    if (done) {
      text.textContent = t('web.upgrade.sent', { size: fmtBytes(total) });
    } else {
      text.textContent =
        percent + '% · ' + fmtBytes(loaded) + ' / ' + fmtBytes(total);
    }
  }

  function hideUpgradeProgress() {
    var box = $('upgradeProgress');
    if (!box) return;
    box.classList.add('hidden');
    box.classList.remove('is-verifying');
    var bar = $('upgradeProgressBar');
    if (bar) bar.style.width = '0%';
    var text = $('upgradeProgressText');
    if (text) text.textContent = '0%';
  }

  function applyWritable() {
    var writable = isWritable();
    var romBusy =
      collectionBusy ||
      state.exportPlanBusy ||
      !!(state.batchImport && state.batchImport.running);
    var banner = $('writeBanner');
    if (banner) banner.classList.toggle('hidden', writable);
    document.body.classList.toggle('readonly', !writable);
    var saveButton = $('saveWebdav');
    if (saveButton) saveButton.disabled = !writable;
    var testButton = $('testWebdav');
    if (testButton) testButton.disabled = !writable;
    var connectButton = $('connectBtn');
    if (connectButton) connectButton.disabled = !writable;
    var syncClock = $('syncWebClock');
    if (syncClock) syncClock.disabled = !writable;
    var bgmInput = $('webBgmInput');
    if (bgmInput) bgmInput.disabled = !writable || bgmState.uploading;
    var romCover = $('romReplaceCover');
    if (romCover) romCover.disabled = !writable;
    var boxFrontBusy = !!(
      state.selectedRom && state.boxFrontBusyRom === state.selectedRom.rom
    );
    var boxFrontPick = $('romBoxFrontPick');
    if (boxFrontPick) boxFrontPick.disabled = !writable || boxFrontBusy;
    var boxFrontRemove = $('romBoxFrontRemove');
    if (boxFrontRemove) {
      boxFrontRemove.disabled =
        !writable || boxFrontBusy || !(state.selectedRom && state.selectedRom.has_box_front);
    }
    var introPick = $('romIntroPick');
    if (introPick) introPick.disabled = !writable;
    var videoPick = $('romVideoPick');
    if (videoPick) videoPick.disabled = !writable;
    var romReplace = $('romReplaceRom');
    if (romReplace) romReplace.disabled = !writable || romBusy;
    var romRename = $('romRename');
    if (romRename) romRename.disabled = !writable || romBusy;
    var romDelete = $('romDelete');
    if (romDelete) romDelete.disabled = !writable || romBusy;
    applyPlayWebGate(writable);
    var romExport = $('romExport');
    if (romExport) romExport.disabled = !writable || romBusy;
    ['romGuidePath', 'romGuideSave', 'romGuidePick'].forEach(function (id) {
      var control = $(id);
      if (control) control.disabled = !writable;
    });
    ['romColor', 'romColorHex', 'romColorRandom', 'romColorSave', 'romCheatPath', 'romCheatSave', 'romCheatUpload', 'romModel', 'romModelSave', 'frontAdd', 'frontNew', 'frontImport', 'frontModel', 'frontQuickCover', 'frontQuickUpload', 'frontQuickBatch', 'frontAddMore'].forEach(function (id) {
      var control = $(id);
      if (control) control.disabled = !writable;
    });
    var frontCardDelete = $('frontCardDelete');
    if (frontCardDelete) frontCardDelete.disabled = !writable;
    var frontCardCopy = $('frontCardCopy');
    if (frontCardCopy) frontCardCopy.disabled = !writable;
    var addGame = $('addGame');
    if (addGame) addGame.disabled = !writable || romBusy;
    var collectionImport = $('collectionImport');
    if (collectionImport) collectionImport.disabled = !writable || romBusy;
    var batchExport = $('batchExport');
    if (batchExport) batchExport.disabled = !writable || romBusy;
    var coverSave = $('coverSave');
    if (coverSave) coverSave.disabled = !writable || state.coverBusy;
    var dynamic = document.querySelectorAll('[data-action="upload"],[data-action="sync"],[data-action="delete-save"]');
    for (var index = 0; index < dynamic.length; index += 1) {
      dynamic[index].disabled = !writable;
    }
    var forgetButtons = document.querySelectorAll('[data-action="forget-wifi"]');
    for (var forgetIndex = 0; forgetIndex < forgetButtons.length; forgetIndex += 1) {
      // The connected network stays disabled even when the card is writable.
      forgetButtons[forgetIndex].disabled =
        !writable || forgetButtons[forgetIndex].getAttribute('data-network-current') === '1';
    }
    var fileWrites = document.querySelectorAll('[data-file-write]');
    for (var fileIndex = 0; fileIndex < fileWrites.length; fileIndex += 1) {
      fileWrites[fileIndex].disabled = !writable || state.filesBusy;
    }
    // Pack installs write to the card too; grey them out with the rest of the
    // page instead of only rejecting the click with a toast.
    ['packInstall', 'packFolderPick', 'packFile', 'packFolder'].forEach(function (id) {
      var control = $(id);
      if (control) control.disabled = !writable || state.packsBusy;
    });
    var packWrites = document.querySelectorAll('[data-pack-write]');
    for (var packIndex = 0; packIndex < packWrites.length; packIndex += 1) {
      packWrites[packIndex].disabled = !writable || state.packsBusy;
    }
    var moveConfirm = $('fileMoveConfirm');
    if (moveConfirm) moveConfirm.disabled = !writable || moveIsInvalid();
    var moveNewFolder = $('fileMoveNewFolder');
    if (moveNewFolder) moveNewFolder.disabled = !writable;
    frontQuickBusy(state.frontQuickBusy || false);
    if ($('fileUpload')) $('fileUpload').disabled = !writable || state.filesBusy;
    if ($('upgradeUpload')) {
      $('upgradeUpload').disabled = !writable || state.upgradeBusy;
    }
    var storageRadios = document.querySelectorAll('input[name="storageActive"]');
    for (var radioIndex = 0; radioIndex < storageRadios.length; radioIndex += 1) {
      storageRadios[radioIndex].disabled = !writable || state.syncSwitchBusy;
    }
    if (document.getElementById('modList')) renderModsControls();
  }

  function loadRecentLog() {
    return loadOverview().catch(function () {});
  }

  // ---------------------------------------------------------------- 游戏库

  function loadRoms() {
    var summary = $('romsSummary');
    if (summary) summary.textContent = t('web.common.reading');
    return api('/api/roms')
      .then(function (data) {
        state.roms = (data && data.games) || [];
        renderRoms();
      })
      .catch(function (error) {
        detachListMore(state.romView);
        state.romView = null;
        if (summary) summary.textContent = t('web.overview.read_failed');
        $('romList').innerHTML =
          '<div class="empty">' + esc(t('web.error.library_retry')) + '</div>';
        showError(error, t('web.error.library_read'));
      });
  }

  function filteredRoms() {
    var query = state.romQuery.trim().toLowerCase();
    return (state.roms || []).filter(function (game) {
      if (state.romFilter && game.platform !== state.romFilter) return false;
      if (!query) return true;
      return (
        String(game.title || '').toLowerCase().indexOf(query) >= 0 ||
        String(game.stem || '').toLowerCase().indexOf(query) >= 0 ||
        String(game.file || '').toLowerCase().indexOf(query) >= 0
      );
    });
  }

  function listMoreHtml(label, shown, total) {
    return (
      '<div class="list-more">' +
      '<button class="btn ghost" type="button">' +
      esc(label) +
      ' <span class="muted small">' +
      shown +
      ' / ' +
      total +
      '</span></button>' +
      '</div>'
    );
  }

  function detachListMore(view) {
    if (!view) return;
    if (view.observer) {
      view.observer.disconnect();
      view.observer = null;
    }
    if (view.onScroll) {
      window.removeEventListener('scroll', view.onScroll);
      view.onScroll = null;
    }
    if (view.onResize) {
      window.removeEventListener('resize', view.onResize);
      view.onResize = null;
    }
  }

  function watchListMore(container, view, loadMore) {
    detachListMore(view);
    var sentinel = container.querySelector('.list-more');
    if (!sentinel) return;
    var button = sentinel.querySelector('button');
    if (button) {
      button.addEventListener('click', function () {
        loadMore(view);
      });
    }
    // The scroll listener is the compatibility path: some WebViews expose
    // IntersectionObserver but do not deliver callbacks reliably.
    view.onScroll = function () {
      var current = container.querySelector('.list-more');
      if (!current) return;
      var rect = current.getBoundingClientRect();
      if (rect.top <= window.innerHeight + 800) loadMore(view);
    };
    window.addEventListener('scroll', view.onScroll, { passive: true });
    view.onResize = view.onScroll;
    window.addEventListener('resize', view.onResize, { passive: true });
    if (!('IntersectionObserver' in window)) {
      window.setTimeout(view.onScroll, 0);
      return;
    }
    view.observer = new IntersectionObserver(
      function (entries) {
        for (var index = 0; index < entries.length; index += 1) {
          if (entries[index].isIntersecting) {
            loadMore(view);
            return;
          }
        }
      },
      { root: null, rootMargin: '800px 0px', threshold: 0 }
    );
    view.observer.observe(sentinel);
    window.setTimeout(view.onScroll, 0);
  }

  function romCardHtml(game, index) {
    var ratio = (game.cover_width || 532) + ' / ' + (game.cover_height || 276);
    var cover = game.has_cover
      ? '<img loading="lazy" decoding="async" alt="' +
        esc(t('web.roms.cover_alt', { name: gameName(game) })) +
        '" src="' +
        esc(romCoverUrl(game)) +
        '">'
      : '<span class="rom-cover-empty">' + esc(game.platform) + '</span>';
    return (
      '<button class="rom-card" type="button" data-rom-index="' +
      index +
      '">' +
      '<span class="rom-cover" style="aspect-ratio:' +
      ratio +
      '">' +
      cover +
      '</span>' +
      '<span class="rom-card-info">' +
      '<strong>' +
      esc(gameName(game) || t('web.roms.unnamed')) +
      '</strong>' +
      '<span class="rom-meta">' +
      '<span class="pill">' +
      esc(game.platform) +
      '</span>' +
      '<span>' +
      fmtBytes(game.size) +
      '</span>' +
      '</span>' +
      '</span>' +
      '</button>'
    );
  }

  function romSummary(all, view) {
    var text = t('web.roms.count', { total: all.length, matched: view.total });
    if (view.rendered < view.total) {
      text += ' · ' + t('web.roms.shown', { shown: view.rendered });
    }
    $('romsSummary').textContent = text;
  }

  function renderRomBatch(view) {
    if (state.romView !== view) return;
    var container = $('romList');
    if (!container) return;
    detachListMore(view);
    var end = Math.min(view.rendered + ROM_BATCH, view.total);
    var html = [];
    for (var index = view.rendered; index < end; index += 1) {
      var game = view.list[index];
      html.push(romCardHtml(game, view.indexMap.get(game)));
    }
    var more = container.querySelector('.list-more');
    if (more) more.insertAdjacentHTML('beforebegin', html.join(''));
    else container.insertAdjacentHTML('beforeend', html.join(''));
    if (more) more.remove();
    view.rendered = end;
    romSummary(view.all, view);
    if (view.rendered < view.total) {
      container.insertAdjacentHTML(
        'beforeend',
        listMoreHtml(t('web.roms.load_more'), view.rendered, view.total)
      );
      watchListMore(container, view, renderRomBatch);
    }
    applyWritable();
  }

  function renderRoms() {
    var container = $('romList');
    if (!container) return;
    var all = state.roms || [];
    var list = filteredRoms();
    detachListMore(state.romView);
    state.romView = null;
    // 计数按筛选项自身的 data-platform 初始化：Arcade / NeoGeo 要装了平台包才
    // 会出现，写死一份固定机种表会让这两个 chip 永远没有数量。
    var counts = { '': all.length };
    var filters = $('romFilters');
    var buttons = filters ? filters.querySelectorAll('[data-platform]') : [];
    var b;
    for (b = 0; b < buttons.length; b += 1) {
      var platform = buttons[b].getAttribute('data-platform');
      if (platform) counts[platform] = 0;
    }
    for (var n = 0; n < all.length; n += 1) {
      if (counts[all[n].platform] !== undefined) counts[all[n].platform] += 1;
    }
    for (b = 0; b < buttons.length; b += 1) {
      var key = buttons[b].getAttribute('data-platform');
      buttons[b].classList.toggle('active', key === state.romFilter);
      buttons[b].textContent = (key || t('web.common.all')) + ' ' + counts[key || ''];
    }
    if (!all.length) {
      $('romsSummary').textContent = t('web.roms.empty_count');
      container.innerHTML =
        '<div class="empty">' + esc(t('web.roms.no_roms')) + '</div>';
      applyWritable();
      return;
    }
    if (!list.length) {
      $('romsSummary').textContent = t('web.roms.count_none', { total: all.length });
      container.innerHTML = '<div class="empty">' + esc(t('web.roms.none_match')) + '</div>';
      applyWritable();
      return;
    }
    var indexMap = new Map();
    for (var index = 0; index < all.length; index += 1) {
      indexMap.set(all[index], index);
    }
    var view = {
      all: all,
      list: list,
      indexMap: indexMap,
      total: list.length,
      rendered: 0,
      observer: null
    };
    state.romView = view;
    container.innerHTML = '';
    renderRomBatch(view);
  }

  function renderRomDialogCover(game) {
    var image = $('romDialogCover');
    var empty = $('romDialogNoCover');
    if (!image || !empty) return;
    // A broken/missing cover must show the same placeholder as the tile
    // instead of leaving an empty dark box.
    image.onload = function () {
      image.hidden = false;
      empty.hidden = true;
    };
    image.onerror = function () {
      image.hidden = true;
      empty.hidden = false;
    };
    if (game && game.has_cover) {
      image.hidden = false;
      empty.hidden = true;
      image.src = romCoverUrl(game);
    } else {
      image.hidden = true;
      empty.hidden = false;
      image.removeAttribute('src');
    }
  }

  function renderRomDialogBoxFront(game) {
    var image = $('romDialogBoxFront');
    var empty = $('romDialogNoBoxFront');
    if (!image || !empty) return;
    var has = !!(game && game.has_box_front);
    var busy = !!(game && state.boxFrontBusyRom === game.rom);
    var pick = $('romBoxFrontPick');
    if (pick) {
      pick.textContent = busy
        ? t('web.rom.boxFrontUploading')
        : t(has ? 'web.rom.boxFrontReplace' : 'web.rom.boxFrontUpload');
      pick.disabled = !isWritable() || busy;
    }
    var remove = $('romBoxFrontRemove');
    if (remove) {
      remove.hidden = !has;
      remove.disabled = !isWritable() || busy;
    }
    // Only the picture belonging to the currently open game may flip the
    // placeholder; a late load from the previously viewed game is ignored.
    image.onload = function () {
      if (state.selectedRom !== game || !game.has_box_front) return;
      image.hidden = false;
      empty.hidden = true;
    };
    image.onerror = function () {
      if (state.selectedRom !== game) return;
      image.hidden = true;
      empty.hidden = false;
    };
    if (has) {
      var url = romBoxFrontUrl(game);
      if (image.getAttribute('src') !== url) {
        // Keep the placeholder up until the square picture has loaded.
        image.hidden = true;
        empty.hidden = false;
        image.setAttribute('src', url);
      }
    } else {
      image.hidden = true;
      empty.hidden = false;
      image.removeAttribute('src');
    }
  }

  var BOX_FRONT_SIZE = 512;

  /// Centre-crop the chosen picture to a square and encode it as PNG.  The
  /// browser's decoder accepts PNG / JPEG / WebP (and anything else the
  /// browser can draw); the server then stores the fixed 512x512 square PNG.
  function boxFrontImageBlob(file) {
    return new Promise(function (resolve, reject) {
      var url = URL.createObjectURL(file);
      var image = new Image();
      image.onload = function () {
        try {
          var width = image.naturalWidth || image.width;
          var height = image.naturalHeight || image.height;
          if (!width || !height) throw new Error(t('web.rom.boxFrontUnreadable'));
          var side = Math.min(width, height);
          var canvas = document.createElement('canvas');
          canvas.width = BOX_FRONT_SIZE;
          canvas.height = BOX_FRONT_SIZE;
          var ctx = canvas.getContext('2d');
          if (!ctx) throw new Error(t('web.rom.boxFrontUploadFailed'));
          ctx.imageSmoothingEnabled = true;
          ctx.imageSmoothingQuality = 'high';
          ctx.drawImage(
            image,
            Math.floor((width - side) / 2),
            Math.floor((height - side) / 2),
            side,
            side,
            0,
            0,
            BOX_FRONT_SIZE,
            BOX_FRONT_SIZE
          );
          URL.revokeObjectURL(url);
          canvas.toBlob(function (blob) {
            if (blob) resolve(blob);
            else reject(new Error(t('web.rom.boxFrontUploadFailed')));
          }, 'image/png');
        } catch (error) {
          URL.revokeObjectURL(url);
          reject(error);
        }
      };
      image.onerror = function () {
        URL.revokeObjectURL(url);
        reject(new Error(t('web.rom.boxFrontUnreadable')));
      };
      image.src = url;
    });
  }

  function uploadBoxFront(game, file) {
    if (!game || !file || !state.selectedRom) return;
    if (!isWritable()) {
      toast(t('web.rom.boxFrontReadonly'), 'warn');
      return;
    }
    if (state.boxFrontBusyRom === game.rom) return;
    if (file.size > 16 * 1024 * 1024) {
      toast(t('web.rom.boxFrontTooLarge'), 'error', 5000);
      return;
    }
    state.boxFrontBusyRom = game.rom;
    if (state.selectedRom === game) renderRomDialogBoxFront(game);
    applyWritable();
    boxFrontImageBlob(file)
      .then(function (blob) {
        return putBinary(
          '/api/rom/box-front?rom=' + encodePath(game.rom),
          blob,
          'image/png'
        );
      })
      .then(function (data) {
        game.has_box_front = true;
        if (data && data.url) game.box_front = data.url;
        // Date.now() also separates two replacements inside the same second.
        game.box_front_mtime = Date.now();
        if (state.selectedRom === game) {
          renderRomDialogBoxFront(game);
          toast(t('web.rom.boxFrontSaved'), 'ok');
        }
      })
      .catch(function (error) {
        if (state.selectedRom === game) {
          showError(error, t('web.rom.boxFrontUploadFailed'));
        }
      })
      .then(function () {
        if (state.boxFrontBusyRom === game.rom) state.boxFrontBusyRom = null;
        if (state.selectedRom === game) renderRomDialogBoxFront(game);
        applyWritable();
      });
  }

  function removeBoxFront() {
    var game = state.selectedRom;
    if (!game || !game.has_box_front) return;
    if (!isWritable()) {
      toast(t('web.rom.boxFrontReadonly'), 'warn');
      return;
    }
    if (state.boxFrontBusyRom === game.rom) return;
    if (!window.confirm(t('web.rom.boxFrontRemoveConfirm'))) return;
    state.boxFrontBusyRom = game.rom;
    renderRomDialogBoxFront(game);
    applyWritable();
    apiWrite('/api/rom/box-front/delete?rom=' + encodePath(game.rom), {}, 'POST')
      .then(function () {
        game.has_box_front = false;
        game.box_front_mtime = 0;
        if (state.selectedRom === game) {
          renderRomDialogBoxFront(game);
          toast(t('web.rom.boxFrontRemoved'), 'ok');
        }
      })
      .catch(function (error) {
        if (state.selectedRom === game) {
          showError(error, t('web.rom.boxFrontRemoveFailed'));
        }
      })
      .then(function () {
        if (state.boxFrontBusyRom === game.rom) state.boxFrontBusyRom = null;
        if (state.selectedRom === game) renderRomDialogBoxFront(game);
        applyWritable();
      });
  }

  function clearRomAchievements() {
    state.romAchToken += 1;
    var box = $('romAchievements');
    if (box) box.hidden = true;
    var icons = $('romAchIcons');
    if (icons) icons.textContent = '';
    var count = $('romAchCount');
    if (count) count.textContent = '';
  }

  function loadRomAchievements(game) {
    clearRomAchievements();
    var box = $('romAchievements');
    var icons = $('romAchIcons');
    var count = $('romAchCount');
    if (!box || !icons || !count || !game || !game.platform || !game.stem) return;
    var token = state.romAchToken;
    var identity = game.sha256
      ? '&sha256=' + encodeURIComponent(game.sha256)
      : '&stem=' + encodeURIComponent(game.stem);
    fetch(
      '/api/achievements/game?platform=' +
        encodeURIComponent(game.platform) +
        identity,
      { cache: 'no-store' }
    )
      .then(function (response) {
        return response.ok ? response.json() : null;
      })
      .then(function (data) {
        if (token !== state.romAchToken || !data) return;
        renderRomAchievements(data);
      })
      .catch(function () {});
  }

  function renderRomAchievements(data) {
    var box = $('romAchievements');
    var icons = $('romAchIcons');
    var count = $('romAchCount');
    if (!box || !icons || !count) return;
    var summary = (data && data.summary) || {};
    var total = summary.total || 0;
    var unlocked = summary.unlocked || 0;
    if (!total) {
      box.hidden = true;
      return;
    }
    count.textContent = unlocked + ' / ' + total;
    var list = ((data && data.achievements) || []).filter(function (achievement) {
      return achievement.unlocked;
    });
    list.sort(function (left, right) {
      return (right.at || 0) - (left.at || 0);
    });
    icons.textContent = '';
    if (!list.length) {
      var empty = document.createElement('span');
      empty.className = 'rom-ach-empty';
      empty.textContent = t('web.rom.achNoneUnlocked');
      icons.appendChild(empty);
      box.hidden = false;
      return;
    }
    var shown = list.slice(0, 12);
    shown.forEach(function (achievement) {
      var icon = document.createElement('span');
      icon.className = 'rom-ach-icon';
      var label = achievement.title || achievement.id || '';
      var points = achievement.points;
      icon.title = points
        ? label + ' · ' + t('web.achievements.pointsValue', { points: points })
        : label;
      icon.setAttribute('aria-label', icon.title);
      if (achievement.badge) {
        var image = document.createElement('img');
        image.src = achievement.badge;
        image.alt = '';
        image.loading = 'lazy';
        image.onerror = function () {
          image.remove();
          icon.textContent = '✓';
        };
        icon.appendChild(image);
      } else {
        icon.textContent = '✓';
      }
      icons.appendChild(icon);
    });
    if (list.length > shown.length) {
      var more = document.createElement('span');
      more.className = 'rom-ach-more';
      more.textContent = '+' + (list.length - shown.length);
      more.title = t('web.rom.achMoreTitle', { count: list.length - shown.length });
      icons.appendChild(more);
    }
    box.hidden = false;
  }

  function clearRomSha256() {
    state.romShaToken += 1;
    var input = $('romDialogSha256');
    if (input) {
      input.value = '';
      input.placeholder = '—';
    }
    var button = $('romCopySha256');
    if (button) button.disabled = true;
  }

  function renderRomSha256(game) {
    var input = $('romDialogSha256');
    var button = $('romCopySha256');
    if (!input) return;
    state.romShaToken += 1;
    var token = state.romShaToken;
    input.value = (game && game.sha256) || '';
    input.placeholder = t('web.rom.sha256Loading');
    if (button) button.disabled = !input.value;
    if (!game || game.sha256 || !game.rom) return;
    fetch('/api/rom/sha256?rom=' + encodePath(game.rom), { cache: 'no-store' })
      .then(function (response) {
        return response.ok ? response.json() : null;
      })
      .then(function (data) {
        if (token !== state.romShaToken) return;
        var digest = (data && data.sha256) || '';
        if (!digest) {
          input.placeholder = t('web.rom.sha256Failed');
          return;
        }
        game.sha256 = digest;
        input.value = digest;
        if (button) button.disabled = false;
      })
      .catch(function () {
        if (token === state.romShaToken) input.placeholder = t('web.rom.sha256Failed');
      });
  }

  function copyRomSha256() {
    var input = $('romDialogSha256');
    if (!input || !input.value) return;
    copyPlainText(input.value)
      .then(function () {
        toast(t('web.rom.sha256Copied'));
      })
      .catch(function () {
        toast(t('web.files.copyFailed'), 'warn');
      });
  }

  function renderRomAssets(game) {
    var intro = $('romIntroState');
    var video = $('romVideoState');
    var guide = $('romGuideState');
    if (intro) intro.textContent = game && game.has_intro ? t('web.rom.uploaded') : t('web.rom.noDescription');
    if (video) video.textContent = game && game.has_video ? t('web.rom.uploaded') : t('web.rom.noVideo');
    if (guide) guide.textContent = game && game.has_guide ? t('web.rom.configured') : t('web.rom.noGuide');
    loadRomIntro(game);
  }

  /// The intro text lives beside the cover as a .txt; show it in the dialog so
  /// the player does not need to boot the game to read it.
  function loadRomIntro(game) {
    var body = $('romIntroBody');
    if (!body) return;
    body.hidden = true;
    body.textContent = '';
    body.classList.remove('is-loading');
    if (!game || !game.has_intro) return;
    body.hidden = false;
    body.classList.add('is-loading');
    body.textContent = t('web.rom.reading_intro');
    api('/api/rom/intro?rom=' + encodePath(game.rom))
      .then(function (data) {
        body.classList.remove('is-loading');
        var text = (data && data.text) || '';
        body.textContent = text.trim() ? text : t('web.rom.intro_empty');
        body.scrollTop = 0;
      })
      .catch(function () {
        body.hidden = true;
        body.classList.remove('is-loading');
        body.textContent = '';
      });
  }

  function normalizeRomColor(value) {
    var hex = String(value || '').trim();
    if (hex.charAt(0) !== '#') hex = '#' + hex;
    return /^#[0-9a-fA-F]{6}$/.test(hex) ? hex.toLowerCase() : null;
  }

  function setRomColor(value) {
    var hex = normalizeRomColor(value) || '#8fd6c4';
    var picker = $('romColor');
    var input = $('romColorHex');
    if (picker) picker.value = hex;
    if (input) input.value = hex;
  }

  function randomRomColor() {
    var bytes = new Uint8Array(3);
    if (window.crypto && window.crypto.getRandomValues) {
      window.crypto.getRandomValues(bytes);
    } else {
      for (var index = 0; index < 3; index += 1) {
        bytes[index] = Math.floor(Math.random() * 256);
      }
    }
    var parts = [];
    for (var channel = 0; channel < 3; channel += 1) {
      parts.push((bytes[channel] + 0x100).toString(16).slice(-2));
    }
    return '#' + parts.join('');
  }

  function saveRomColor() {
    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_color'), 'warn');
      return;
    }
    var hex = normalizeRomColor($('romColorHex').value);
    if (!hex) {
      toast(t('web.rom.color_invalid'), 'warn');
      return;
    }
    apiWrite('/api/rom/color?rom=' + encodePath(game.rom), { color: hex }, 'PUT')
      .then(function (data) {
        game.color = (data && data.color) || hex;
        setRomColor(game.color);
        toast(t('web.rom.color_saved'));
      })
      .catch(function (error) {
        toast((error && error.message) || t('web.rom.color_save_failed'), 'warn');
      });
  }

  function saveRomModel() {
    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.rom.modelReadonly'), 'warn');
      return;
    }
    var model = $('romModel').value || 'famicom';
    apiWrite('/api/rom/model?rom=' + encodePath(game.rom), { model: model }, 'PUT')
      .then(function (data) {
        game.model = (data && data.model) || model;
        toast(t('web.rom.modelSaved'));
        loadFronts(game);
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.modelFailed'));
      });
  }

  function loadFronts(game) {
    var box = $('frontList');
    if (!box || !game) return;
    box.textContent = t('web.common.reading');
    fetch('/api/rom/fronts?rom=' + encodePath(game.rom), { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.json();
      })
      .then(function (data) {
        box.textContent = '';
        var faces = (data && data.faces) || [];
        faces = faces.filter(function (face) {
          if ((game.platform || '') !== 'FC') return face.model === 'any' || !face.model;
          if (face.model === 'any' || !face.model) return true;
          return face.model === frontFaceModel(game);
        });
        state.frontCount = faces.length;
        state.frontCountRom = game.rom;
        frontQuickUpdateCount();
        frontQuickRefreshPreview(game);
        // The default shell is always the first card: it is what the device
        // draws when no custom front is selected.  It is display-only — no
        // edit/select/more buttons, so it cannot be operated.  A face kept for
        // another model does not count as "in use" here.
        var selectedVisible = !!data.selected && faces.some(function (face) {
          return face.id === data.selected;
        });
        var defaultCard = document.createElement('div');
        defaultCard.className = 'front-card front-default' + (selectedVisible ? '' : ' selected');
        var defaultImage = document.createElement('img');
        defaultImage.src = frontImageUrl('/api/rom/front/default?rom=' + encodePath(game.rom));
        defaultImage.alt = t('web.rom.frontDefault');
        defaultCard.appendChild(defaultImage);
        var defaultName = document.createElement('strong');
        defaultName.textContent = t('web.rom.frontDefault');
        defaultCard.appendChild(defaultName);
        var defaultNote = document.createElement('span');
        defaultNote.className = 'muted small';
        defaultNote.textContent = selectedVisible
          ? t('web.rom.frontDefaultNote')
          : t('web.rom.frontSelected');
        defaultCard.appendChild(defaultNote);
        if (selectedVisible) {
          // Switching back to the default look is the one thing this card can
          // do; it still has no edit/delete/more actions.
          var defaultActions = document.createElement('div');
          defaultActions.className = 'row-actions';
          var useDefault = document.createElement('button');
          useDefault.type = 'button';
          useDefault.className = 'btn ghost small';
          useDefault.textContent = t('web.rom.frontSelect');
          useDefault.addEventListener('click', function () {
            selectDefaultFront(game);
          });
          defaultActions.appendChild(useDefault);
          defaultCard.appendChild(defaultActions);
        }
        box.appendChild(defaultCard);
        if (!faces.length) {
          var empty = document.createElement('p');
          empty.className = 'hint';
          empty.textContent = t('web.rom.frontNone');
          box.appendChild(empty);
          return;
        }
        faces.forEach(function (face) {
          var card = document.createElement('div');
          card.className = 'front-card' + (face.id === data.selected ? ' selected' : '');
          var image = document.createElement('img');
          image.src = frontImageUrl(face.url);
          image.alt = face.name;
          card.appendChild(image);
          var title = document.createElement('strong');
          title.textContent = face.name;
          card.appendChild(title);
          var meta = document.createElement('span');
          meta.className = 'muted small';
          meta.textContent =
            face.id === data.selected
              ? t('web.rom.frontSelected')
              : (face.model === 'any' ? '' : face.model);
          card.appendChild(meta);
          var actions = document.createElement('div');
          actions.className = 'row-actions';
          var edit = document.createElement('button');
          edit.type = 'button';
          edit.className = 'btn ghost small';
          edit.textContent = t('web.rom.frontEdit');
          edit.addEventListener('click', function () {
            openFrontEditor(game, face);
          });
          actions.appendChild(edit);
          if (face.id !== data.selected) {
            var use = document.createElement('button');
            use.type = 'button';
            use.className = 'btn ghost small';
            use.textContent = t('web.rom.frontSelect');
            use.addEventListener('click', function () {
              selectFront(game, face.id);
            });
            actions.appendChild(use);
          }
          var more = document.createElement('button');
          more.type = 'button';
          more.className = 'btn ghost small file-more';
          more.textContent = '⋯';
          more.title = t('web.files.more');
          more.setAttribute('aria-label', t('web.files.more'));
          more.addEventListener('click', function () {
            openFrontCardDialog(game, face);
          });
          actions.appendChild(more);
          card.appendChild(actions);
          box.appendChild(card);
        });
      })
      .catch(function (error) {
        box.textContent = (error && error.message) || String(error);
      });
  }

  function exportFront(game, face) {
    fetch(
      '/api/rom/fronts/export?rom=' + encodePath(game.rom) + '&id=' + encodeURIComponent(face.id),
      { cache: 'no-store' }
    )
      .then(function (response) {
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.blob();
      })
      .then(function (blob) {
        var url = URL.createObjectURL(blob);
        var link = document.createElement('a');
        link.href = url;
        link.download = (face.name || 'front').replace(/[\\/:*?"<>|]+/g, '_') + '.front.json';
        document.body.appendChild(link);
        link.click();
        document.body.removeChild(link);
        setTimeout(function () { URL.revokeObjectURL(url); }, 10000);
        toast(t('web.rom.frontExported'));
      })
      .catch(function (error) {
        showError(error, t('web.rom.frontUploadFailed'));
      });
  }

  function importFront(game, file) {
    if (!file) return;
    if (file.size > 24 * 1024 * 1024) {
      toast(t('web.rom.frontTooLarge'), 'error');
      return;
    }
    var reader = new FileReader();
    reader.onload = function () {
      fetch('/api/rom/fronts/import?rom=' + encodePath(game.rom), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-Slot-Web': '1' },
        body: reader.result
      })
        .then(function (response) {
          return response.json().then(function (body) {
            if (!response.ok) throw new Error((body && body.error) || 'HTTP ' + response.status);
            return body;
          });
        })
        .then(function () {
          toast(t('web.rom.frontImported'));
          loadFronts(game);
          loadRoms();
        })
        .catch(function (error) {
          showError(error, t('web.rom.frontUploadFailed'));
        });
    };
    reader.onerror = function () { toast(t('web.rom.frontUploadFailed'), 'error'); };
    reader.readAsText(file);
  }

  function copyFront(game, face) {    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    apiWrite(
      '/api/rom/fronts/copy?rom=' + encodePath(game.rom) +
        '&id=' + encodeURIComponent(face.id) +
        '&name=' + encodeURIComponent((face.name || game.stem || '') + ' ' + t('web.frontEditor.copySuffix')),
      {},
      'POST'
    )
      .then(function () {
        toast(t('web.rom.frontCopied'));
        loadFronts(game);
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.frontUploadFailed'));
      });
  }

  function selectFront(game, id) {    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    apiWrite(
      '/api/rom/fronts/select?rom=' + encodePath(game.rom) + '&id=' + encodeURIComponent(id),
      {},
      'PUT'
    )
      .then(function () {
        loadFronts(game);
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.frontUploadFailed'));
      });
  }

  function selectDefaultFront(game) {
    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    // No `id` asks the server to clear the custom front and fall back to the
    // cartridge's own shell.
    apiWrite('/api/rom/fronts/select?rom=' + encodePath(game.rom), {}, 'PUT')
      .then(function () {
        toast(t('web.rom.frontDefaultUsed'));
        loadFronts(game);
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.frontUploadFailed'));
      });
  }

  function deleteFront(game, id) {
    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    apiWrite(
      '/api/rom/fronts/delete?rom=' + encodePath(game.rom) + '&id=' + encodeURIComponent(id),
      {},
      'POST'
    )
      .then(function () {
        toast(t('web.rom.frontDeleted'));
        loadFronts(game);
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.frontUploadFailed'));
      });
  }

  function frontCanvasSize(game) {
    var platform = (game && game.platform) || 'GBA';
    if (platform === 'GBA') return [360, 202];
    if (platform === 'GB' || platform === 'GBC') return [240, 276];
    if (platform === 'FC') return [360, 299];
    if (platform === 'SFC') return [360, 252];
    if (platform === 'MD') return [360, 244];
    return [360, 299];
  }

  function frontQuickModel(game) {
    var select = $('frontModel');
    if (select && !select.hidden && select.offsetParent !== null) return select.value;
    return frontFaceModel(game);
  }

  function frontQuickRoundRect(ctx, x, y, w, h, r) {
    r = Math.max(0, Math.min(r, w / 2, h / 2));
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.lineTo(x + w - r, y);
    ctx.quadraticCurveTo(x + w, y, x + w, y + r);
    ctx.lineTo(x + w, y + h - r);
    ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
    ctx.lineTo(x + r, y + h);
    ctx.quadraticCurveTo(x, y + h, x, y + h - r);
    ctx.lineTo(x, y + r);
    ctx.quadraticCurveTo(x, y, x + r, y);
    ctx.closePath();
  }

  /// Compose a cover-only sticker in the current model's label window.  The
  /// shell is deliberately not baked into this PNG: the device keeps drawing
  /// its own shell and only the label/cover layer changes.
  function frontQuickSticker(game, image, fit) {
    var size = frontCanvasSize(game);
    var guide = frontGuideRect(game);
    var canvas = document.createElement('canvas');
    canvas.width = size[0];
    canvas.height = size[1];
    var ctx = canvas.getContext('2d');
    var x = guide[0], y = guide[1], w = guide[2], h = guide[3];
    var radius = Math.max(4, Math.min(12, Math.min(w, h) * 0.06));
    frontQuickRoundRect(ctx, x, y, w, h, radius);
    ctx.fillStyle = '#f3ead9';
    ctx.fill();
    ctx.save();
    frontQuickRoundRect(ctx, x, y, w, h, radius);
    ctx.clip();
    if (fit === 'fill') {
      var scale = Math.max(w / image.width, h / image.height);
      var sw = w / scale;
      var sh = h / scale;
      ctx.drawImage(image, (image.width - sw) / 2, (image.height - sh) / 2, sw, sh, x, y, w, h);
    } else {
      var pad = 5;
      var scale2 = Math.min((w - pad * 2) / image.width, (h - pad * 2) / image.height);
      var iw = Math.max(1, image.width * scale2);
      var ih = Math.max(1, image.height * scale2);
      ctx.drawImage(image, x + (w - iw) / 2, y + (h - ih) / 2, iw, ih);
    }
    ctx.restore();
    frontQuickRoundRect(ctx, x + 0.5, y + 0.5, w - 1, h - 1, radius);
    ctx.strokeStyle = 'rgba(25, 22, 18, 0.7)';
    ctx.lineWidth = 2;
    ctx.stroke();
    return canvas;
  }

  function frontQuickImage(src) {
    return new Promise(function (resolve, reject) {
      var image = new Image();
      image.onload = function () { resolve(image); };
      image.onerror = function () { reject(new Error('image decode failed')); };
      image.src = src;
    });
  }

  function frontQuickDataUrl(blob) {
    if (blob.size > 4 * 1024 * 1024) {
      toast(t('web.frontEditor.imageTooLarge'), 'error');
      return Promise.reject(new Error('image too large'));
    }
    return new Promise(function (resolve) {
      frontFileToDataUrl(blob, resolve);
    });
  }

  function frontQuickRefreshPreview(game) {
    var img = $('frontQuickPreview');
    if (!img || !game) return;
    var token = (state.quickPreviewToken || 0) + 1;
    state.quickPreviewToken = token;
    var size = frontCanvasSize(game);
    var fit = $('frontQuickFit') ? $('frontQuickFit').value : 'contain';
    var template = fetch('/api/rom/front/template?rom=' + encodePath(game.rom), { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.blob();
      })
      .then(frontQuickDataUrl)
      .then(frontQuickImage);
    var cover = fetch('/api/rom/cover?rom=' + encodePath(game.rom), { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) return null;
        return response.blob();
      })
      .then(function (blob) { return blob ? frontQuickDataUrl(blob) : null; })
      .then(function (src) { return src ? frontQuickImage(src) : null; })
      .catch(function () { return null; });
    Promise.all([template, cover])
      .then(function (result) {
        if (state.quickPreviewToken !== token || state.frontEditor) return;
        var shell = result[0];
        var artwork = result[1];
        var canvas = document.createElement('canvas');
        canvas.width = size[0];
        canvas.height = size[1];
        var ctx = canvas.getContext('2d');
        ctx.drawImage(shell, 0, 0, size[0], size[1]);
        if (artwork) {
          ctx.drawImage(frontQuickSticker(game, artwork, fit), 0, 0);
        }
        img.src = canvas.toDataURL('image/png');
      })
      .catch(function () {
        if (state.quickPreviewToken === token) img.removeAttribute('src');
      });
  }

  function frontQuickProject(game, name, sticker, model) {
    var size = frontCanvasSize(game);
    var project = frontNewProject(game);
    project.name = name;
    project.model = model;
    project.background = 'rgba(0,0,0,0)';
    project.layers = [{
      id: frontNewId('img'),
      type: 'image',
      name: name,
      src: sticker,
      x: 0,
      y: 0,
      w: size[0],
      h: size[1],
      fit: 'stretch',
      rotation: 0,
      opacity: 1,
      visible: true,
      locked: false
    }];
    return project;
  }

  function frontQuickSave(game, name, sticker, model) {
    var project = frontQuickProject(game, name, sticker, model);
    var query = '?rom=' + encodePath(game.rom) +
      '&name=' + encodeURIComponent(name) +
      '&model=' + encodeURIComponent(model);
    return fetch('/api/rom/fronts/project' + query, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json', 'X-Slot-Web': '1' },
      body: JSON.stringify({ revision: 0, project: project, render: sticker })
    }).then(function (response) {
      return response.json().then(function (body) {
        if (!response.ok) throw new Error((body && body.error) || 'HTTP ' + response.status);
        return body;
      });
    });
  }

  function frontQuickSelect(game, id) {
    return fetch('/api/rom/fronts/select?rom=' + encodePath(game.rom) + '&id=' + encodeURIComponent(id), {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json', 'X-Slot-Web': '1' },
      body: '{}'
    }).then(function (response) {
      if (!response.ok) throw new Error('HTTP ' + response.status);
    });
  }

  function frontQuickRemaining(game) {
    if (state.frontCountRom !== game.rom) return 5;
    return Math.max(0, 5 - (state.frontCount || 0));
  }

  function frontQuickBusy(busy) {
    state.frontQuickBusy = !!busy;
    var game = state.selectedRom;
    var remaining = game ? frontQuickRemaining(game) : 5;
    ['frontQuickCover', 'frontQuickUpload', 'frontQuickBatch', 'frontAddMore'].forEach(function (id) {
      var button = $(id);
      if (button) button.disabled = !!busy || remaining <= 0 || !isWritable();
    });
  }

  function frontQuickUpdateCount() {
    var count = state.frontCountRom === (state.selectedRom && state.selectedRom.rom)
      ? (state.frontCount || 0) : 0;
    var label = $('frontQuickCount');
    if (label) label.textContent = count + ' / 5';
    frontQuickBusy(state.frontQuickBusy || false);
  }

  function frontQuickFinish(game, count) {
    frontQuickBusy(false);
    loadFronts(game);
    loadRoms();
    if (count > 1) toast(t('web.rom.quickFrontBatchDone', { count: count }));
    else toast(t('web.rom.quickFrontCreated'));
  }

  function frontQuickCreateOne(game, image, name, fit, model) {
    var sticker = frontQuickSticker(game, image, fit).toDataURL('image/png');
    return frontQuickSave(game, name, sticker, model);
  }

  function frontQuickAddCover(game) {
    if (!game || state.frontQuickBusy) return;
    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    if (frontQuickRemaining(game) <= 0) {
      toast(t('web.rom.quickFrontLimit'), 'warn');
      return;
    }
    frontQuickBusy(true);
    var fit = $('frontQuickFit') ? $('frontQuickFit').value : 'contain';
    var model = frontQuickModel(game);
    var name = (t('web.rom.quickFrontName') + ' - ' + (game.stem || '')).slice(0, 80);
    fetch('/api/rom/cover?rom=' + encodePath(game.rom), { cache: 'no-store' })
      .then(function (response) {
        if (response.status === 404) throw new Error(t('web.rom.quickFrontNoCover'));
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.blob();
      })
      .then(frontQuickDataUrl)
      .then(frontQuickImage)
      .then(function (image) {
        return frontQuickCreateOne(game, image, name, fit, model);
      })
      .then(function (data) {
        return frontQuickSelect(game, data.id).then(function () {
          frontQuickFinish(game, 1);
        });
      })
      .catch(function (error) {
        frontQuickBusy(false);
        showError(error, t('web.rom.quickFrontFailed'));
      });
  }

  function frontQuickAddFiles(game, files) {
    if (!game || state.frontQuickBusy) return;
    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    var list = Array.prototype.slice.call(files || []);
    if (!list.length) return;
    var remaining = frontQuickRemaining(game);
    if (remaining <= 0) {
      toast(t('web.rom.quickFrontLimit'), 'warn');
      return;
    }
    if (list.length > remaining) {
      list = list.slice(0, remaining);
      toast(t('web.rom.quickFrontLimit'), 'warn');
    }
    var fit = $('frontQuickFit') ? $('frontQuickFit').value : 'contain';
    var model = frontQuickModel(game);
    var created = 0;
    var lastId = null;
    var failed = 0;
    frontQuickBusy(true);
    var chain = Promise.resolve();
    list.forEach(function (file) {
      chain = chain.then(function () {
        return frontQuickDataUrl(file)
          .then(frontQuickImage)
          .then(function (image) {
            var name = file.name.replace(/\.[^.]+$/, '').slice(0, 80) || t('web.rom.quickFrontName');
            return frontQuickCreateOne(game, image, name, fit, model);
          })
          .then(function (data) {
            created += 1;
            lastId = data.id;
          })
          .catch(function () { failed += 1; });
      });
    });
    chain.then(function () {
      if (lastId) {
        return frontQuickSelect(game, lastId).then(function () {
          frontQuickFinish(game, created);
        });
      }
      frontQuickBusy(false);
      if (failed) toast(t('web.rom.quickFrontFailed'), 'error');
    });
  }

  function frontBlob(file, game) {
    return new Promise(function (resolve, reject) {
      var size = frontCanvasSize(game);
      var url = URL.createObjectURL(file);
      var image = new Image();
      image.onload = function () {
        try {
          var canvas = document.createElement('canvas');
          canvas.width = size[0];
          canvas.height = size[1];
          var ctx = canvas.getContext('2d');
          var scale = Math.min(size[0] / image.width, size[1] / image.height);
          var w = Math.round(image.width * scale);
          var h = Math.round(image.height * scale);
          ctx.drawImage(image, Math.round((size[0] - w) / 2), Math.round((size[1] - h) / 2), w, h);
          URL.revokeObjectURL(url);
          canvas.toBlob(function (blob) {
            if (blob) resolve(blob);
            else reject(new Error('PNG conversion failed'));
          }, 'image/png');
        } catch (error) {
          URL.revokeObjectURL(url);
          reject(error);
        }
      };
      image.onerror = function () {
        URL.revokeObjectURL(url);
        reject(new Error('image decode failed'));
      };
      image.src = url;
    });
  }

  function uploadFront(game) {
    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    var input = $('frontFile');
    if (!input || !input.files || !input.files[0]) return;
    var file = input.files[0];
    input.value = '';
    var name = window.prompt(t('web.rom.frontNamePrompt'), file.name.replace(/\.[^.]+$/, ''));
    if (name === null) return;
    name = name.trim();
    if (!name) return;
    var model = $('frontModel') && !$('frontModel').hidden ? $('frontModel').value : 'any';
    var query =
      '?rom=' + encodePath(game.rom) +
      '&name=' + encodeURIComponent(name) +
      '&model=' + encodeURIComponent(model);
    frontBlob(file, game)
      .then(function (blob) {
        return fetch('/api/rom/fronts' + query, {
          method: 'POST',
          headers: { 'Content-Type': 'image/png', 'X-Slot-Web': '1' },
          body: blob
        });
      })
      .then(function (response) {
        return response.json().then(function (body) {
          if (!response.ok) throw new Error((body && body.error) || 'HTTP ' + response.status);
          return body;
        });
      })
      .then(function () {
        toast(t('web.rom.frontSaved'));
        loadFronts(game);
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.frontUploadFailed'));
      });
  }

  // ---------------------------------------------------------- front editor
  function openFrontAddDialog() {
    var dialog = $('frontAddDialog');
    if (dialog && !dialog.open) dialog.showModal();
  }

  function closeFrontAddDialog() {
    var dialog = $('frontAddDialog');
    if (dialog && dialog.open) dialog.close();
  }

  function openFrontCardDialog(game, face) {
    state.frontCardTarget = { game: game, face: face };
    $('frontCardTitle').textContent = face.name || t('web.rom.fronts');
    $('frontCardSource').textContent =
      (game.stem || game.file || '') +
      (face.model && face.model !== 'any' ? ' · ' + face.model : '');
    var dialog = $('frontCardDialog');
    if (dialog && !dialog.open) dialog.showModal();
  }

  function closeFrontCardDialog() {
    var dialog = $('frontCardDialog');
    if (dialog && dialog.open) dialog.close();
    state.frontCardTarget = null;
  }

  function runFrontCardAction(action) {
    var target = state.frontCardTarget;
    if (!target) return;
    closeFrontCardDialog();
    if (action === 'copy') copyFront(target.game, target.face);
    else if (action === 'export') exportFront(target.game, target.face);
    else if (action === 'delete') {
      if (!window.confirm(t('web.rom.frontDelete') + '?')) return;
      deleteFront(target.game, target.face.id);
    }
  }

  function frontNewProject(game) {
    var size = frontCanvasSize(game);
    var model = frontFaceModel(game);
    return {
      schema: 1,
      revision: 0,
      canvas: { width: size[0], height: size[1] },
      platform: game.platform,
      model: model,
      name: t('web.rom.frontDefaultName', { name: game.stem || '' }),
      background: '#202028',
      layers: []
    };
  }

  function frontNewId(prefix) {
    return prefix + '-' + Date.now().toString(36) + '-' + Math.floor(Math.random() * 10000).toString(36);
  }

  function frontRemember(editor) {
    if (!editor) return;
    var snapshot = JSON.stringify(editor.project);
    if (editor.historyIndex >= 0 && editor.history[editor.historyIndex] === snapshot) return;
    editor.history = editor.history.slice(0, editor.historyIndex + 1);
    editor.history.push(snapshot);
    if (editor.history.length > 30) editor.history.shift();
    editor.historyIndex = editor.history.length - 1;
  }

  function frontRestore(editor, snapshot) {
    try {
      editor.project = JSON.parse(snapshot);
      editor.selected = null;
      editor.dirty = true;
      editor.images = {};
      editor.project.layers.forEach(function (layer) {
        if (layer.type === 'image' || layer.type === 'label') {
          frontLoadLayerImage(editor, layer);
        }
      });
      renderFrontEditor(editor);
    } catch (error) {
      showError(error, t('web.frontEditor.loadFailed'));
    }
  }

  function frontUndo() {
    var editor = state.frontEditor;
    if (!editor || editor.historyIndex <= 0) return;
    editor.historyIndex -= 1;
    frontRestore(editor, editor.history[editor.historyIndex]);
  }

  function frontRedo() {
    var editor = state.frontEditor;
    if (!editor || editor.historyIndex >= editor.history.length - 1) return;
    editor.historyIndex += 1;
    frontRestore(editor, editor.history[editor.historyIndex]);
  }

  function frontLoadLayerImage(editor, layer) {
    if (!layer || !layer.src) return;
    if (editor.images[layer.id]) return;
    var image = new Image();
    image.onload = function () {
      editor.images[layer.id] = image;
      renderFrontEditor(editor);
    };
    image.onerror = function () {
      toast(t('web.frontEditor.imageFailed'), 'error');
    };
    image.src = layer.src;
  }

  function frontContainRect(image, canvas) {
    var scale = Math.min(canvas.width / image.width, canvas.height / image.height);
    var width = Math.max(1, Math.round(image.width * scale));
    var height = Math.max(1, Math.round(image.height * scale));
    return {
      x: Math.round((canvas.width - width) / 2),
      y: Math.round((canvas.height - height) / 2),
      w: width,
      h: height
    };
  }

  function frontAddImageLayer(editor, src, image, name, locked) {
    var rect = frontContainRect(image, editor.project.canvas);
    frontRemember(editor);
    var layer = {
      id: frontNewId('img'),
      type: 'image',
      name: name || t('web.frontEditor.imageLayer'),
      src: src,
      x: rect.x,
      y: rect.y,
      w: rect.w,
      h: rect.h,
      fit: 'contain',
      rotation: 0,
      opacity: 1,
      visible: true,
      locked: !!locked
    };
    editor.images[layer.id] = image;
    editor.scaleBases[layer.id] = { w: layer.w, h: layer.h };
    editor.project.layers.push(layer);
    editor.selected = layer.id;
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontAddShapeLayer(editor, kind) {
    frontRemember(editor);
    var canvas = editor.project.canvas;
    var width = kind === 'line' ? Math.round(canvas.width * 0.55) : Math.round(canvas.width * 0.28);
    var height = kind === 'line' ? 0 : Math.round(canvas.height * 0.22);
    var layer = {
      id: frontNewId('shape'),
      type: 'shape',
      name: t('web.frontEditor.shape_' + kind),
      kind: kind,
      x: Math.round((canvas.width - width) / 2),
      y: Math.round((canvas.height - height) / 2),
      w: width,
      h: height,
      colour: '#00b894',
      stroke: '#00b894',
      stroke_width: kind === 'line' ? 3 : 0,
      fill: kind !== 'line',
      rotation: 0,
      opacity: 1,
      visible: true,
      locked: false
    };
    editor.project.layers.push(layer);
    editor.selected = layer.id;
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontApplyTemplate(editor, kind) {
    frontRemember(editor);
    var canvas = editor.project.canvas;
    if (kind === 'title') {
      editor.project.background = {
        type: 'linear',
        from: '#1b2330',
        to: '#080b12',
        angle: 90
      };
      var text = String(editor.game.stem || editor.project.name || '').slice(0, 40);
      editor.project.layers.push({
        id: frontNewId('text'),
        type: 'text',
        name: t('web.frontEditor.titleTemplateLayer'),
        text: text,
        x: Math.round(canvas.width * 0.08),
        y: Math.round(canvas.height * 0.68),
        w: Math.round(canvas.width * 0.84),
        h: 44,
        size: Math.max(16, Math.round(canvas.height / 13)),
        weight: 800,
        colour: '#f1eddf',
        stroke: '#080b12',
        stroke_width: 2,
        align: 'center',
        rotation: 0,
        opacity: 1,
        visible: true,
        locked: false
      });
    } else if (kind === 'frame') {
      editor.project.background = '#101014';
      editor.project.layers.push({
        id: frontNewId('shape'),
        type: 'shape',
        name: t('web.frontEditor.frameTemplateLayer'),
        kind: 'rect',
        x: 8,
        y: 8,
        w: canvas.width - 16,
        h: canvas.height - 16,
        colour: '#00b894',
        stroke: '#00b894',
        stroke_width: 4,
        fill: false,
        rotation: 0,
        opacity: 1,
        visible: true,
        locked: false
      });
    }
    editor.selected = null;
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontAddTextLayer(editor) {
    var text = window.prompt(t('web.frontEditor.textPrompt'), t('web.frontEditor.defaultText'));
    if (text === null) return;
    text = text.trim();
    if (!text) return;
    frontRemember(editor);
    var canvas = editor.project.canvas;
    var size = Math.max(16, Math.round(canvas.height / 11));
    var layer = {
      id: frontNewId('text'),
      type: 'text',
      name: t('web.frontEditor.textLayer'),
      text: text,
      x: Math.round(canvas.width * 0.16),
      y: Math.round(canvas.height * 0.55),
      w: Math.round(canvas.width * 0.68),
      h: Math.round(size * 1.4),
      size: size,
      weight: 700,
      colour: '#f1eddf',
      stroke: '#101014',
      stroke_width: 2,
      align: 'center',
      rotation: 0,
      opacity: 1,
      visible: true,
      locked: false
    };
    editor.project.layers.push(layer);
    editor.selected = layer.id;
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontSelectedLayer(editor) {
    if (!editor || !editor.selected) return null;
    for (var i = 0; i < editor.project.layers.length; i++) {
      if (editor.project.layers[i].id === editor.selected) return editor.project.layers[i];
    }
    return null;
  }

  function frontLoadImages(editor) {
    if (!editor.scaleBases) editor.scaleBases = {};
    editor.project.layers.forEach(function (layer) {
      if (layer.type === 'image' || layer.type === 'label') {
        if (!editor.scaleBases[layer.id]) {
          editor.scaleBases[layer.id] = {
            w: Math.max(1, Number(layer.w) || 1),
            h: Math.max(1, Number(layer.h) || 1)
          };
        }
        frontLoadLayerImage(editor, layer);
      }
    });
  }

  function frontLoadTemplate(editor) {
    fetch('/api/rom/front/template?rom=' + encodePath(editor.game.rom), { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.blob();
      })
      .then(function (blob) {
        frontFileToDataUrl(blob, function (src) {
          var image = new Image();
          image.onload = function () {
            if (state.frontEditor !== editor) return;
            editor.templateImage = image;
            renderFrontEditor(editor);
          };
          image.onerror = function () {
            if (state.frontEditor === editor) toast(t('web.frontEditor.templateFailed'), 'error');
          };
          image.src = src;
        });
      })
      .catch(function () {
        if (state.frontEditor === editor) toast(t('web.frontEditor.templateFailed'), 'error');
      });
  }

  function frontApplyMask(ctx, editor) {
    if (!editor.templateImage || !editor.templateImage.complete) return false;
    var canvas = editor.project.canvas;
    var mask = document.createElement('canvas');
    mask.width = canvas.width;
    mask.height = canvas.height;
    var maskContext = mask.getContext('2d');
    maskContext.drawImage(editor.templateImage, 0, 0, canvas.width, canvas.height);
    ctx.save();
    ctx.globalCompositeOperation = 'destination-in';
    ctx.drawImage(mask, 0, 0);
    ctx.restore();
    return true;
  }

  function frontRenderContent(editor) {
    var canvas = document.createElement('canvas');
    canvas.width = editor.project.canvas.width;
    canvas.height = editor.project.canvas.height;
    var ctx = canvas.getContext('2d');
    frontDrawLayers(ctx, editor);
    frontApplyMask(ctx, editor);
    return canvas;
  }

  function frontGuideRect(game) {
    var platform = (game && game.platform) || 'GBA';
    if (platform === 'GBA') return [25, 20, 310, 160];
    if (platform === 'GB' || platform === 'GBC') return [30, 32, 180, 180];
    if (platform === 'FC') {
      // The classic and 66SLOT mouldings sit their label windows differently;
      // the guide follows the model the game will actually render.
      var slot66 = String(game.model || '').indexOf('66slot') === 0;
      if (frontFaceModel(game) === 'nes') {
        return slot66 ? [154, 0, 121, 201] : [154, 2, 121, 200];
      }
      return slot66 ? [28, 99, 304, 141] : [31, 31, 296, 202];
    }
    if (platform === 'SFC') return [80, 30, 200, 190];
    if (platform === 'MD') return [50, 20, 260, 200];
    return [20, 20, 320, 240];
  }

  function frontBackgroundFields(editor) {
    var background = editor.project.background;
    if (background && typeof background === 'object') {
      return {
        gradient: true,
        from: background.from || '#202028',
        to: background.to || '#08080c',
        angle: Number(background.angle) || 90
      };
    }
    return {
      gradient: false,
      from: background || '#202028',
      to: '#08080c',
      angle: 90
    };
  }

  function frontSetBackgroundControls(editor) {
    var fields = frontBackgroundFields(editor);
    if ($('frontBackground')) $('frontBackground').value = fields.from;
    if ($('frontGradient')) $('frontGradient').checked = fields.gradient;
    if ($('frontBackground2')) $('frontBackground2').value = fields.to;
    if ($('frontGradientAngle')) $('frontGradientAngle').value = String(fields.angle);
  }

  function frontPaintBackground(ctx, editor) {
    var canvas = editor.project.canvas;
    var background = editor.project.background;
    var fields = frontBackgroundFields(editor);
    if (background && typeof background === 'object') {
      var angle = (fields.angle || 90) * Math.PI / 180;
      var cx = canvas.width / 2;
      var cy = canvas.height / 2;
      var half = Math.max(canvas.width, canvas.height);
      var dx = Math.cos(angle) * half;
      var dy = Math.sin(angle) * half;
      var gradient = ctx.createLinearGradient(cx - dx, cy - dy, cx + dx, cy + dy);
      gradient.addColorStop(0, fields.from);
      gradient.addColorStop(1, fields.to);
      ctx.fillStyle = gradient;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
    } else {
      ctx.fillStyle = fields.from;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
    }
  }

  function frontDrawLayers(ctx, editor) {
    var canvas = editor.project.canvas;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    frontPaintBackground(ctx, editor);
    editor.project.layers.forEach(function (layer) {
      if (layer.visible === false) return;
      var alpha = typeof layer.opacity === 'number' ? layer.opacity : 1;
      ctx.save();
      ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
      var rotation = Number(layer.rotation) || 0;
      if (rotation) {
        var centreX = Number(layer.x) + (Number(layer.w) || 0) / 2;
        var centreY = Number(layer.y) + (Number(layer.h) || 0) / 2;
        ctx.translate(centreX, centreY);
        ctx.rotate(rotation * Math.PI / 180);
        ctx.translate(-centreX, -centreY);
      }
      if (layer.type === 'image' || layer.type === 'label') {
        var image = editor.images[layer.id];
        if (image && image.complete) {
          ctx.drawImage(image, layer.x, layer.y, layer.w, layer.h);
        }
      } else if (layer.type === 'text') {
        var size = Math.max(6, Number(layer.size) || 24);
        ctx.font = (layer.weight || 700) + ' ' + size + 'px ' + (layer.font || 'system-ui, sans-serif');
        ctx.textAlign = layer.align || 'center';
        ctx.textBaseline = 'top';
        var lines = String(layer.text || '').split('\n');
        var lineHeight = size * 1.18;
        lines.forEach(function (line, index) {
          var tx = layer.x;
          if (ctx.textAlign === 'center') tx = layer.x + layer.w / 2;
          if (ctx.textAlign === 'right') tx = layer.x + layer.w;
          var ty = layer.y + index * lineHeight;
          if (layer.stroke_width > 0 && layer.stroke) {
            ctx.lineWidth = Number(layer.stroke_width) || 1;
            ctx.strokeStyle = layer.stroke;
            ctx.strokeText(line, tx, ty);
          }
          ctx.fillStyle = layer.colour || '#f1eddf';
          ctx.fillText(line, tx, ty);
        });
      } else if (layer.type === 'shape') {
        var sx = Number(layer.x) || 0;
        var sy = Number(layer.y) || 0;
        var sw = Number(layer.w) || 1;
        var sh = Number(layer.h) || 1;
        var stroke = Number(layer.stroke_width) || 0;
        ctx.fillStyle = layer.colour || '#C9A45C';
        ctx.strokeStyle = layer.stroke || layer.colour || '#C9A45C';
        ctx.lineWidth = Math.max(1, stroke);
        ctx.beginPath();
        if (layer.kind === 'ellipse') {
          ctx.ellipse(sx + sw / 2, sy + sh / 2, Math.abs(sw) / 2, Math.abs(sh) / 2, 0, 0, Math.PI * 2);
          if (layer.fill !== false) ctx.fill();
          if (stroke > 0) ctx.stroke();
        } else if (layer.kind === 'line') {
          ctx.moveTo(sx, sy);
          ctx.lineTo(sx + sw, sy + sh);
          ctx.stroke();
        } else {
          if (layer.fill !== false) ctx.fillRect(sx, sy, sw, sh);
          if (stroke > 0) ctx.strokeRect(sx, sy, sw, sh);
        }
      }
      ctx.restore();
    });
  }

  function renderFrontCanvas(editor) {
    var canvas = $('frontCanvas');
    if (!canvas) return;
    var size = editor.project.canvas;
    if (canvas.width !== size.width || canvas.height !== size.height) {
      canvas.width = size.width;
      canvas.height = size.height;
    }
    var ctx = canvas.getContext('2d');
    ctx.clearRect(0, 0, size.width, size.height);
    var content = frontRenderContent(editor);
    if (editor.showMask !== false && editor.templateImage) {
      ctx.save();
      ctx.globalAlpha = 0.55;
      ctx.drawImage(editor.templateImage, 0, 0, size.width, size.height);
      ctx.restore();
    }
    ctx.drawImage(content, 0, 0);
    if (editor.showGuides) {
      var guide = frontGuideRect(editor.game);
      ctx.save();
      ctx.setLineDash([4, 4]);
      ctx.strokeStyle = 'rgba(255, 210, 90, 0.8)';
      ctx.lineWidth = 1;
      ctx.strokeRect(guide[0], guide[1], guide[2], guide[3]);
      ctx.restore();
    }
    var selected = frontSelectedLayer(editor);
    if (selected && selected.type !== 'background') {
      // A full-bleed image's selection rectangle sits on the canvas edge and
      // visually competes with the cartridge outline.  The layer list already
      // shows what is selected, so keep the artwork and its contour clear.
      var bleed = selected.type === 'image' &&
        selected.x <= 10 && selected.y <= 10 &&
        selected.x + (selected.w || 0) >= size.width - 10 &&
        selected.y + (selected.h || 0) >= size.height - 10;
      if (!bleed) {
        ctx.save();
        ctx.strokeStyle = '#C9A45C';
        ctx.lineWidth = 1;
        var centreX = selected.x + (selected.w || 0) / 2;
        var centreY = selected.y + (selected.h || 0) / 2;
        if (selected.rotation) {
          ctx.translate(centreX, centreY);
          ctx.rotate(Number(selected.rotation) * Math.PI / 180);
          ctx.translate(-centreX, -centreY);
        }
        ctx.strokeRect(selected.x - 1, selected.y - 1, (selected.w || 0) + 2, (selected.h || 0) + 2);
        ctx.restore();
      }
    }
  }

  function renderFrontLayers(editor) {
    var box = $('frontLayerList');
    if (!box) return;
    box.textContent = '';
    if (!editor.project.layers.length) {
      var empty = document.createElement('p');
      empty.className = 'hint';
      empty.textContent = t('web.frontEditor.noLayers');
      box.appendChild(empty);
      return;
    }
    var layers = editor.project.layers.slice().reverse();
    layers.forEach(function (layer) {
      var row = document.createElement('div');
      row.className = 'front-layer-row' + (layer.id === editor.selected ? ' selected' : '');
      row.addEventListener('click', function () {
        editor.selected = layer.id;
        renderFrontEditor(editor);
      });
      var kind = document.createElement('span');
      kind.className = 'front-layer-kind';
      kind.textContent = layer.type === 'text' ? 'T' : '▣';
      row.appendChild(kind);
      var name = document.createElement('span');
      name.className = 'front-layer-name';
      name.textContent = layer.name || layer.type;
      row.appendChild(name);
      var eye = document.createElement('button');
      eye.type = 'button';
      eye.textContent = layer.visible === false ? '○' : '●';
      eye.title = t('web.frontEditor.visible');
      eye.addEventListener('click', function (event) {
        event.stopPropagation();
        frontRemember(editor);
        layer.visible = layer.visible === false;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      row.appendChild(eye);
      var lock = document.createElement('button');
      lock.type = 'button';
      lock.textContent = layer.locked ? '🔒' : '🔓';
      lock.title = t('web.frontEditor.locked');
      lock.addEventListener('click', function (event) {
        event.stopPropagation();
        frontRemember(editor);
        layer.locked = !layer.locked;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      row.appendChild(lock);
      var duplicate = document.createElement('button');
      duplicate.type = 'button';
      duplicate.textContent = '⧉';
      duplicate.title = t('web.frontEditor.duplicate');
      duplicate.addEventListener('click', function (event) {
        event.stopPropagation();
        frontDuplicateLayer(editor, layer);
      });
      row.appendChild(duplicate);
      var up = document.createElement('button');
      up.type = 'button';
      up.textContent = '↑';
      up.title = t('web.frontEditor.up');
      up.addEventListener('click', function (event) {
        event.stopPropagation();
        frontReorderLayer(editor, layer, 1);
      });
      row.appendChild(up);
      var down = document.createElement('button');
      down.type = 'button';
      down.textContent = '↓';
      down.title = t('web.frontEditor.down');
      down.addEventListener('click', function (event) {
        event.stopPropagation();
        frontReorderLayer(editor, layer, -1);
      });
      row.appendChild(down);
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = '×';
      remove.title = t('web.frontEditor.delete');
      remove.addEventListener('click', function (event) {
        event.stopPropagation();
        frontDeleteLayer(editor, layer);
      });
      row.appendChild(remove);
      box.appendChild(row);
    });
  }

  function frontReorderLayer(editor, layer, direction) {
    var index = editor.project.layers.indexOf(layer);
    var target = index + direction;
    if (index < 0 || target < 0 || target >= editor.project.layers.length) return;
    frontRemember(editor);
    editor.project.layers.splice(index, 1);
    editor.project.layers.splice(target, 0, layer);
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontDuplicateLayer(editor, layer) {
    frontRemember(editor);
    var copy = JSON.parse(JSON.stringify(layer));
    copy.id = frontNewId(copy.type === 'shape' ? 'shape' : copy.type === 'text' ? 'text' : 'img');
    copy.name = (layer.name || layer.type) + ' ' + t('web.frontEditor.copySuffix');
    copy.x = (Number(layer.x) || 0) + 8;
    copy.y = (Number(layer.y) || 0) + 8;
    if (layer.type === 'image' || layer.type === 'label') {
      var image = editor.images[layer.id];
      if (image) editor.images[copy.id] = image;
      editor.scaleBases[copy.id] = { w: copy.w, h: copy.h };
    }
    editor.project.layers.push(copy);
    editor.selected = copy.id;
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontDeleteLayer(editor, layer) {
    frontRemember(editor);
    editor.project.layers = editor.project.layers.filter(function (item) {
      return item.id !== layer.id;
    });
    if (editor.selected === layer.id) editor.selected = null;
    editor.dirty = true;
    renderFrontEditor(editor);
  }

  function frontField(labelText, input) {
    var label = document.createElement('label');
    var span = document.createElement('span');
    span.textContent = labelText;
    label.appendChild(span);
    label.appendChild(input);
    return label;
  }

  function frontNumber(editor, layer, key, labelText) {
    var input = document.createElement('input');
    input.type = 'number';
    input.step = '1';
    input.value = Math.round(Number(layer[key]) || 0);
    input.addEventListener('change', function () {
      frontRemember(editor);
      layer[key] = Number(input.value) || 0;
      if ((key === 'w' || key === 'h') && editor.scaleBases && editor.scaleBases[layer.id]) {
        editor.scaleBases[layer.id] = {
          w: Math.max(1, Number(layer.w) || 1),
          h: Math.max(1, Number(layer.h) || 1)
        };
      }
      editor.dirty = true;
      renderFrontEditor(editor);
    });
    return frontField(labelText, input);
  }

  function frontScaleField(editor, layer) {
    if (!editor.scaleBases) editor.scaleBases = {};
    var base = editor.scaleBases[layer.id];
    if (!base) {
      base = {
        w: Math.max(1, Number(layer.w) || 1),
        h: Math.max(1, Number(layer.h) || 1)
      };
      editor.scaleBases[layer.id] = base;
    }
    var group = document.createElement('div');
    group.className = 'front-scale-group';

    var rows = {};
    var currentPercent = function (value, total) {
      return Math.round(Math.max(1, Number(value) || 1) / Math.max(1, Number(total) || 1) * 100);
    };
    var updateReadouts = function () {
      rows.scale.range.value = String(Math.max(10, Math.min(500, currentPercent(layer.w, base.w))));
      rows.scale.value.textContent = rows.scale.range.value + '%';
      rows.x.range.value = String(Math.max(10, Math.min(500, currentPercent(layer.w, base.w))));
      rows.x.value.textContent = rows.x.range.value + '%';
      rows.y.range.value = String(Math.max(10, Math.min(500, currentPercent(layer.h, base.h))));
      rows.y.value.textContent = rows.y.range.value + '%';
    };
    var addRow = function (key, labelKey, onChange) {
      var wrap = document.createElement('label');
      var head = document.createElement('span');
      head.className = 'front-scale-head';
      var title = document.createElement('span');
      title.textContent = t(labelKey);
      var value = document.createElement('b');
      var range = document.createElement('input');
      range.type = 'range';
      range.min = '10';
      range.max = '500';
      range.step = '1';
      head.appendChild(title);
      head.appendChild(value);
      wrap.appendChild(head);
      wrap.appendChild(range);
      range.addEventListener('pointerdown', function () { frontRemember(editor); });
      range.addEventListener('focus', function () { frontRemember(editor); });
      range.addEventListener('input', function () {
        var scale = Math.max(10, Math.min(500, Number(range.value) || 100)) / 100;
        onChange(scale);
        value.textContent = Math.round(scale * 100) + '%';
        updateReadouts();
        editor.dirty = true;
        renderFrontCanvas(editor);
      });
      range.addEventListener('change', function () {
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      group.appendChild(wrap);
      rows[key] = { range: range, value: value };
    };

    addRow('scale', 'web.frontEditor.layerScale', function (scale) {
      var cx = (Number(layer.x) || 0) + (Number(layer.w) || 0) / 2;
      var cy = (Number(layer.y) || 0) + (Number(layer.h) || 0) / 2;
      layer.w = Math.max(8, Math.round(base.w * scale));
      layer.h = Math.max(8, Math.round(base.h * scale));
      layer.x = Math.round(cx - layer.w / 2);
      layer.y = Math.round(cy - layer.h / 2);
    });
    addRow('x', 'web.frontEditor.stretchX', function (scale) {
      var cx = (Number(layer.x) || 0) + (Number(layer.w) || 0) / 2;
      layer.w = Math.max(8, Math.round(base.w * scale));
      layer.x = Math.round(cx - layer.w / 2);
    });
    addRow('y', 'web.frontEditor.stretchY', function (scale) {
      var cy = (Number(layer.y) || 0) + (Number(layer.h) || 0) / 2;
      layer.h = Math.max(8, Math.round(base.h * scale));
      layer.y = Math.round(cy - layer.h / 2);
    });
    updateReadouts();
    return group;
  }

  function renderFrontInspector(editor) {
    var box = $('frontInspector');
    if (!box) return;
    box.textContent = '';
    var layer = frontSelectedLayer(editor);
    if (!layer) {
      var empty = document.createElement('p');
      empty.className = 'front-inspector-empty';
      empty.textContent = t('web.frontEditor.pickLayer');
      box.appendChild(empty);
      return;
    }
    var name = document.createElement('input');
    name.type = 'text';
    name.maxLength = 80;
    name.value = layer.name || '';
    name.addEventListener('change', function () {
      frontRemember(editor);
      layer.name = name.value;
      editor.dirty = true;
      renderFrontEditor(editor);
    });
    box.appendChild(frontField(t('web.frontEditor.layerName'), name));
    if (layer.type === 'image' || layer.type === 'label') {
      var fit = document.createElement('select');
      ['contain', 'cover', 'stretch'].forEach(function (key) {
        var option = document.createElement('option');
        option.value = key;
        option.textContent = t('web.frontEditor.fit_' + key);
        if ((layer.fit || 'contain') === key) option.selected = true;
        fit.appendChild(option);
      });
      fit.addEventListener('change', function () {
        frontRemember(editor);
        layer.fit = fit.value;
        frontApplyFit(editor, layer);
        if (editor.scaleBases) {
          editor.scaleBases[layer.id] = {
            w: Math.max(1, Number(layer.w) || 1),
            h: Math.max(1, Number(layer.h) || 1)
          };
        }
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.fit'), fit));
      var grid = document.createElement('div');
      grid.className = 'front-grid-2';
      grid.appendChild(frontNumber(editor, layer, 'x', 'X'));
      grid.appendChild(frontNumber(editor, layer, 'y', 'Y'));
      box.appendChild(grid);
      var grid2 = document.createElement('div');
      grid2.className = 'front-grid-2';
      grid2.appendChild(frontNumber(editor, layer, 'w', 'W'));
      grid2.appendChild(frontNumber(editor, layer, 'h', 'H'));
      box.appendChild(grid2);
      box.appendChild(frontScaleField(editor, layer));
    } else if (layer.type === 'text') {
      var text = document.createElement('textarea');
      text.maxLength = 160;
      text.value = layer.text || '';
      text.addEventListener('change', function () {
        frontRemember(editor);
        layer.text = text.value;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.text'), text));
      var size = document.createElement('input');
      size.type = 'number';
      size.min = '6';
      size.max = '300';
      size.value = layer.size || 24;
      size.addEventListener('change', function () {
        frontRemember(editor);
        layer.size = Number(size.value) || 24;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.size'), size));
      var colour = document.createElement('input');
      colour.type = 'color';
      colour.value = layer.colour || '#f1eddf';
      colour.addEventListener('change', function () {
        frontRemember(editor);
        layer.colour = colour.value;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.textColour'), colour));
      var weight = document.createElement('select');
      [400, 700, 800].forEach(function (value) {
        var option = document.createElement('option');
        option.value = String(value);
        option.textContent = String(value);
        if (Number(layer.weight || 700) === value) option.selected = true;
        weight.appendChild(option);
      });
      weight.addEventListener('change', function () {
        frontRemember(editor);
        layer.weight = Number(weight.value) || 700;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.weight'), weight));
      var align = document.createElement('select');
      ['left', 'center', 'right'].forEach(function (value) {
        var option = document.createElement('option');
        option.value = value;
        option.textContent = t('web.frontEditor.align_' + value);
        if ((layer.align || 'center') === value) option.selected = true;
        align.appendChild(option);
      });
      align.addEventListener('change', function () {
        frontRemember(editor);
        layer.align = align.value;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.align'), align));
      var textStroke = document.createElement('input');
      textStroke.type = 'color';
      textStroke.value = layer.stroke || '#101014';
      textStroke.addEventListener('change', function () {
        frontRemember(editor);
        layer.stroke = textStroke.value;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.textStroke'), textStroke));
      var textStrokeWidth = document.createElement('input');
      textStrokeWidth.type = 'number';
      textStrokeWidth.min = '0';
      textStrokeWidth.max = '20';
      textStrokeWidth.value = layer.stroke_width || 0;
      textStrokeWidth.addEventListener('change', function () {
        frontRemember(editor);
        layer.stroke_width = Math.max(0, Number(textStrokeWidth.value) || 0);
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.strokeWidth'), textStrokeWidth));
      var grid = document.createElement('div');
      grid.className = 'front-grid-2';
      grid.appendChild(frontNumber(editor, layer, 'x', 'X'));
      grid.appendChild(frontNumber(editor, layer, 'y', 'Y'));
      box.appendChild(grid);
    } else if (layer.type === 'shape') {
      var kind = document.createElement('select');
      ['rect', 'ellipse', 'line'].forEach(function (value) {
        var option = document.createElement('option');
        option.value = value;
        option.textContent = t('web.frontEditor.shape_' + value);
        if ((layer.kind || 'rect') === value) option.selected = true;
        kind.appendChild(option);
      });
      kind.addEventListener('change', function () {
        frontRemember(editor);
        layer.kind = kind.value;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.shape'), kind));
      var grid = document.createElement('div');
      grid.className = 'front-grid-2';
      grid.appendChild(frontNumber(editor, layer, 'x', 'X'));
      grid.appendChild(frontNumber(editor, layer, 'y', 'Y'));
      grid.appendChild(frontNumber(editor, layer, 'w', 'W'));
      grid.appendChild(frontNumber(editor, layer, 'h', 'H'));
      box.appendChild(grid);
      var shapeColour = document.createElement('input');
      shapeColour.type = 'color';
      shapeColour.value = layer.colour || '#00b894';
      shapeColour.addEventListener('change', function () {
        frontRemember(editor);
        layer.colour = shapeColour.value;
        layer.stroke = shapeColour.value;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.shapeColour'), shapeColour));
      var strokeWidth = document.createElement('input');
      strokeWidth.type = 'number';
      strokeWidth.min = '0';
      strokeWidth.max = '20';
      strokeWidth.value = layer.stroke_width || 0;
      strokeWidth.addEventListener('change', function () {
        frontRemember(editor);
        layer.stroke_width = Math.max(0, Number(strokeWidth.value) || 0);
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      box.appendChild(frontField(t('web.frontEditor.strokeWidth'), strokeWidth));
      var fill = document.createElement('label');
      fill.className = 'front-check';
      var fillInput = document.createElement('input');
      fillInput.type = 'checkbox';
      fillInput.checked = layer.fill !== false;
      fillInput.addEventListener('change', function () {
        frontRemember(editor);
        layer.fill = fillInput.checked;
        editor.dirty = true;
        renderFrontEditor(editor);
      });
      var fillText = document.createElement('span');
      fillText.textContent = t('web.frontEditor.fill');
      fill.appendChild(fillInput);
      fill.appendChild(fillText);
      box.appendChild(fill);
    }
    var opacity = document.createElement('input');
    opacity.type = 'range';
    opacity.min = '0';
    opacity.max = '1';
    opacity.step = '0.01';
    opacity.value = String(typeof layer.opacity === 'number' ? layer.opacity : 1);
    opacity.addEventListener('change', function () {
      frontRemember(editor);
      layer.opacity = Number(opacity.value);
      editor.dirty = true;
      renderFrontEditor(editor);
    });
    box.appendChild(frontField(t('web.frontEditor.opacity'), opacity));
    box.appendChild(frontNumber(editor, layer, 'rotation', t('web.frontEditor.rotation')));
  }

  function renderFrontEditor(editor) {
    if (!editor) return;
    var meta = $('frontEditorMeta');
    if (meta) {
      meta.textContent = (editor.game.stem || '') + ' · ' +
        editor.project.canvas.width + ' × ' + editor.project.canvas.height +
        (editor.faceId ? ' · ' + t('web.frontEditor.saved') : ' · ' + t('web.frontEditor.unsaved'));
    }
    $('frontNameInput').value = editor.project.name || editor.name || '';
    frontSetBackgroundControls(editor);
    renderFrontLayers(editor);
    renderFrontInspector(editor);
    renderFrontCanvas(editor);
  }

  function frontApplyFit(editor, layer) {
    var image = editor.images[layer.id];
    var canvas = editor.project.canvas;
    if (!image) return;
    if (layer.fit === 'stretch') {
      layer.x = 0;
      layer.y = 0;
      layer.w = canvas.width;
      layer.h = canvas.height;
      return;
    }
    var scale = layer.fit === 'cover'
      ? Math.max(canvas.width / image.width, canvas.height / image.height)
      : Math.min(canvas.width / image.width, canvas.height / image.height);
    layer.w = Math.max(1, Math.round(image.width * scale));
    layer.h = Math.max(1, Math.round(image.height * scale));
    layer.x = Math.round((canvas.width - layer.w) / 2);
    layer.y = Math.round((canvas.height - layer.h) / 2);
  }

  function frontFileToDataUrl(file, callback) {
    if (file.size > 4 * 1024 * 1024) {
      toast(t('web.frontEditor.imageTooLarge'), 'error');
      return;
    }
    var reader = new FileReader();
    reader.onload = function () { callback(reader.result); };
    reader.onerror = function () { toast(t('web.frontEditor.imageFailed'), 'error'); };
    reader.readAsDataURL(file);
  }

  function frontAddImageFile(editor, file) {
    if (!file) return;
    frontFileToDataUrl(file, function (src) {
      var image = new Image();
      image.onload = function () {
        frontAddImageLayer(editor, src, image, file.name.replace(/\.[^.]+$/, ''));
      };
      image.onerror = function () { toast(t('web.frontEditor.imageFailed'), 'error'); };
      image.src = src;
    });
  }

  /// Insert the bare cartridge shell (the platform/current-model front with no
  /// cover artwork) as the bottom image layer.  It gives users a neutral shell
  /// to paint on, without having to upload an external image first.
  function frontAddShellLayer(editor) {
    if (!editor.templateImage || !editor.templateImage.complete) {
      toast(t('web.frontEditor.templatePending'), 'warn');
      return;
    }
    var canvas = editor.project.canvas;
    var shell = document.createElement('canvas');
    shell.width = canvas.width;
    shell.height = canvas.height;
    var ctx = shell.getContext('2d');
    ctx.drawImage(editor.templateImage, 0, 0, canvas.width, canvas.height);
    var src = shell.toDataURL('image/png');
    var image = new Image();
    image.onload = function () {
      if (state.frontEditor === editor) {
        frontAddImageLayer(editor, src, image, t('web.frontEditor.shellLayer'));
      }
    };
    image.onerror = function () { toast(t('web.frontEditor.imageFailed'), 'error'); };
    image.src = src;
  }

  function frontAddCurrentCover(editor) {
    fetch('/api/rom/cover?rom=' + encodePath(editor.game.rom), { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) throw new Error('HTTP ' + response.status);
        return response.blob();
      })
      .then(function (blob) {
        frontFileToDataUrl(blob, function (src) {
          var image = new Image();
          image.onload = function () {
            frontAddImageLayer(editor, src, image, t('web.frontEditor.coverLayer'));
          };
          image.onerror = function () { toast(t('web.frontEditor.imageFailed'), 'error'); };
          image.src = src;
        });
      })
      .catch(function () {
        toast(t('web.frontEditor.noCover'), 'warn');
      });
  }

  function frontCanvasPoint(event) {
    var canvas = $('frontCanvas');
    var rect = canvas.getBoundingClientRect();
    return {
      x: (event.clientX - rect.left) * canvas.width / Math.max(1, rect.width),
      y: (event.clientY - rect.top) * canvas.height / Math.max(1, rect.height)
    };
  }

  function frontHitLayer(editor, point) {
    var layers = editor.project.layers;
    for (var i = layers.length - 1; i >= 0; i--) {
      var layer = layers[i];
      if (layer.visible === false || layer.locked) continue;
      if (layer.type !== 'image' && layer.type !== 'label' &&
          layer.type !== 'text' && layer.type !== 'shape') continue;
      var cx = layer.x + (layer.w || 0) / 2;
      var cy = layer.y + (layer.h || 0) / 2;
      var dx = point.x - cx;
      var dy = point.y - cy;
      var angle = -(Number(layer.rotation) || 0) * Math.PI / 180;
      var cos = Math.cos(angle);
      var sin = Math.sin(angle);
      var localX = cx + dx * cos - dy * sin;
      var localY = cy + dx * sin + dy * cos;
      if (localX >= layer.x && localX <= layer.x + layer.w &&
          localY >= layer.y && localY <= layer.y + layer.h) {
        return layer;
      }
    }
    return null;
  }

  function bindFrontCanvas() {
    var canvas = $('frontCanvas');
    if (!canvas) return;
    canvas.addEventListener('pointerdown', function (event) {
      var editor = state.frontEditor;
      if (!editor) return;
      event.preventDefault();
      var point = frontCanvasPoint(event);
      var layer = frontHitLayer(editor, point);
      if (!layer) {
        editor.selected = null;
        renderFrontEditor(editor);
        return;
      }
      editor.selected = layer.id;
      frontRemember(editor);
      editor.drag = { layer: layer, dx: point.x - layer.x, dy: point.y - layer.y };
      renderFrontEditor(editor);
      canvas.setPointerCapture(event.pointerId);
    });
    canvas.addEventListener('pointermove', function (event) {
      var editor = state.frontEditor;
      if (!editor || !editor.drag) return;
      event.preventDefault();
      var point = frontCanvasPoint(event);
      editor.drag.layer.x = Math.round(point.x - editor.drag.dx);
      editor.drag.layer.y = Math.round(point.y - editor.drag.dy);
      editor.dirty = true;
      renderFrontCanvas(editor);
    });
    var release = function () {
      var editor = state.frontEditor;
      if (editor) editor.drag = null;
    };
    canvas.addEventListener('pointerup', release);
    canvas.addEventListener('pointercancel', release);
  }

  function frontFitZoom() {
    var canvas = $('frontCanvas');
    var wrap = document.querySelector('.front-canvas-wrap');
    if (!canvas || !wrap || !canvas.width || !canvas.height) return 1;
    // Leave the stage padding, artboard border/padding and a little breathing
    // room on every side.  The canvas may still be zoomed beyond this and
    // scrolled.
    var width = Math.max(1, wrap.clientWidth - 68);
    var height = Math.max(1, wrap.clientHeight - 68);
    return Math.max(0.4, Math.min(5.0, Math.min(
      width / canvas.width,
      height / canvas.height
    )));
  }

  function setFrontZoom(value) {
    var editor = state.frontEditor;
    if (!editor) return;
    editor.zoom = Math.max(0.4, Math.min(5.0, Number(value) || 1));
    var canvas = $('frontCanvas');
    // Grow the canvas itself and let .front-canvas-wrap scroll.  Previously
    // the width was clipped to the wrapper, and the wrapper was sized by the
    // canvas: after zooming out, the wrapper shrank too, so zooming back in
    // could never pass the new, smaller wrapper width.
    var width = editor.project.canvas.width * editor.zoom;
    canvas.style.width = Math.round(width) + 'px';
    canvas.style.height = 'auto';
    $('frontZoom').value = String(editor.zoom);
    $('frontZoomText').textContent = Math.round(editor.zoom * 100) + '%';
  }

  function frontEditorClose(force) {
    var editor = state.frontEditor;
    if (!editor) return;
    if (!force && editor.dirty && !window.confirm(t('web.frontEditor.discard'))) return;
    var dialog = $('frontEditorDialog');
    if (dialog && dialog.open) dialog.close();
    if (dialog) dialog.classList.remove('inspector-open');
    var inspectorToggle = $('frontInspectorToggle');
    if (inspectorToggle) inspectorToggle.setAttribute('aria-pressed', 'false');
    state.frontEditor = null;
  }

  function frontRenderPng(editor) {
    return frontRenderContent(editor).toDataURL('image/png');
  }

  function saveFrontEditor() {
    var editor = state.frontEditor;
    if (!editor) return;
    if (!isWritable()) {
      toast(t('web.frontEditor.readonly'), 'warn');
      return;
    }
    var name = $('frontNameInput').value.trim();
    if (!name) {
      toast(t('web.frontEditor.nameRequired'), 'warn');
      return;
    }
    if (!editor.project.layers.length) {
      toast(t('web.frontEditor.empty'), 'warn');
      return;
    }
    if (!editor.templateImage) {
      toast(t('web.frontEditor.templatePending'), 'warn');
      return;
    }
    editor.project.name = name;
    editor.project.layers.forEach(function (layer) {
      if (layer.type === 'text') layer.text = String(layer.text || '').slice(0, 160);
    });
    var render = frontRenderPng(editor);
    var query = '?rom=' + encodePath(editor.game.rom) +
      '&name=' + encodeURIComponent(name) +
      '&model=' + encodeURIComponent(editor.project.model || 'any');
    if (editor.faceId) query += '&id=' + encodeURIComponent(editor.faceId);
    var body = {
      revision: editor.revision || 0,
      project: editor.project,
      render: render
    };
    editor.busy = true;
    $('frontEditorSave').disabled = true;
    fetch('/api/rom/fronts/project' + query, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json', 'X-Slot-Web': '1' },
      body: JSON.stringify(body)
    })
      .then(function (response) {
        return response.json().then(function (data) {
          if (!response.ok) {
            var error = new Error((data && data.error) || 'HTTP ' + response.status);
            error.status = response.status;
            throw error;
          }
          return data;
        });
      })
      .then(function (data) {
        editor.faceId = data.id;
        editor.revision = data.revision;
        editor.dirty = false;
        toast(t('web.frontEditor.savedToast'));
        frontEditorClose(true);
        if (state.selectedRom) {
          loadFronts(state.selectedRom);
          loadRoms();
        }
      })
      .catch(function (error) {
        showError(error, t('web.frontEditor.saveFailed'));
      })
      .finally(function () {
        editor.busy = false;
        $('frontEditorSave').disabled = false;
      });
  }

  function openFrontEditor(game, face) {
    if (!isWritable()) {
      toast(t('web.rom.frontReadonly'), 'warn');
      return;
    }
    var editor = {
      game: game,
      faceId: null,
      project: frontNewProject(game),
      revision: 0,
      selected: null,
      images: {},
      scaleBases: {},
      history: [],
      historyIndex: 0,
      dirty: false,
      busy: false,
      showMask: true,
      showGuides: false,
      zoom: 1,
      origin: face ? (face.source === 'project' ? 'project' : 'copy') : 'new'
    };
    state.frontEditor = editor;
    editor.history = [JSON.stringify(editor.project)];
    editor.historyIndex = 0;
    frontLoadTemplate(editor);
    var dialog = $('frontEditorDialog');
    if (dialog) {
      dialog.classList.remove('is-maximized');
      dialog.classList.remove('inspector-open');
      var inspectorToggle = $('frontInspectorToggle');
      if (inspectorToggle) inspectorToggle.setAttribute('aria-pressed', 'false');
      var focus = $('frontEditorFocus');
      if (focus) {
        focus.textContent = t('web.frontEditor.focus');
        focus.setAttribute('aria-pressed', 'false');
      }
      if (!dialog.open) dialog.showModal();
    }
    renderFrontEditor(editor);
    setFrontZoom(frontFitZoom());
    if (!face) {
      editor.project.name = t('web.rom.frontDefaultName', { name: game.stem || '' });
      $('frontNameInput').value = editor.project.name;
      return;
    }
    if (face.source === 'project' || face.project) {
      editor.faceId = face.id;
      fetch('/api/rom/fronts/project?rom=' + encodePath(game.rom) + '&id=' + encodeURIComponent(face.id), {
        cache: 'no-store'
      })
        .then(function (response) {
          if (!response.ok) throw new Error('HTTP ' + response.status);
          return response.json();
        })
        .then(function (data) {
          var project = data.project || {};
          editor.project = project;
          editor.revision = project.revision || 0;
          editor.project.revision = editor.revision;
          editor.origin = 'project';
          editor.dirty = false;
          editor.history = [JSON.stringify(editor.project)];
          editor.historyIndex = 0;
          $('frontNameInput').value = editor.project.name || face.name || '';
          frontLoadImages(editor);
          renderFrontEditor(editor);
        })
        .catch(function (error) {
          showError(error, t('web.frontEditor.loadFailed'));
        });
    } else {
      // Phase A uploads have no layer project.  Open a baked copy and save it
      // as a new front so the original upload stays untouched.
      editor.faceId = null;
      editor.revision = 0;
      editor.project.name = (face.name || game.stem || '') + ' ' + t('web.frontEditor.copySuffix');
      $('frontNameInput').value = editor.project.name;
      fetch(face.url, { cache: 'no-store' })
        .then(function (response) {
          if (!response.ok) throw new Error('HTTP ' + response.status);
          return response.blob();
        })
        .then(function (blob) {
          frontFileToDataUrl(blob, function (src) {
            var image = new Image();
            image.onload = function () {
              editor.project.layers = [];
              editor.images = {};
              frontAddImageLayer(editor, src, image, t('web.frontEditor.bakedLayer'), true);
              editor.project.layers[0].locked = false;
              editor.dirty = true;
              renderFrontEditor(editor);
            };
            image.onerror = function () { toast(t('web.frontEditor.imageFailed'), 'error'); };
            image.src = src;
          });
        })
        .catch(function (error) {
          showError(error, t('web.frontEditor.loadFailed'));
        });
    }
  }

  function bindFrontEditor() {
    var close = $('frontEditorClose');
    if (close) close.addEventListener('click', function () { frontEditorClose(false); });
    var cancel = $('frontEditorCancel');
    if (cancel) cancel.addEventListener('click', function () { frontEditorClose(false); });
    var save = $('frontEditorSave');
    if (save) save.addEventListener('click', saveFrontEditor);
    var undo = $('frontUndo');
    if (undo) undo.addEventListener('click', frontUndo);
    var redo = $('frontRedo');
    if (redo) redo.addEventListener('click', frontRedo);
    // Below 900px the inspector is a drawer; the button is hidden on desktop.
    var inspectorToggle = $('frontInspectorToggle');
    if (inspectorToggle) {
      inspectorToggle.addEventListener('click', function () {
        var dialog = $('frontEditorDialog');
        if (!dialog) return;
        var open = dialog.classList.toggle('inspector-open');
        inspectorToggle.setAttribute('aria-pressed', open ? 'true' : 'false');
      });
    }
    var frontFilePickerOpenUntil = 0;
    var addImage = $('frontAddImage');
    if (addImage) addImage.addEventListener('click', function () {
      var input = $('frontImageInput');
      if (input) {
        // Cancelling the native file picker produces a `cancel` event that can
        // bubble as a dialog cancel; keep the editor open until the picker is
        // really done.
        frontFilePickerOpenUntil = Date.now() + 2000;
        input.value = '';
        input.click();
      }
    });
    var file = $('frontImageInput');
    if (file) {
      file.addEventListener('click', function (event) { event.stopPropagation(); });
      file.addEventListener('cancel', function (event) {
        // Do not clear the guard immediately: the dialog's own `cancel` event
        // can arrive right after this one.  It expires shortly anyway.
        event.stopPropagation();
        setTimeout(function () { frontFilePickerOpenUntil = 0; }, 500);
      });
      file.addEventListener('change', function () {
        frontFilePickerOpenUntil = 0;
        if (state.frontEditor) frontAddImageFile(state.frontEditor, file.files[0]);
      });
    }
    var addCover = $('frontAddCover');
    if (addCover) addCover.addEventListener('click', function () {
      if (state.frontEditor) frontAddCurrentCover(state.frontEditor);
    });
    var addShell = $('frontAddShell');
    if (addShell) addShell.addEventListener('click', function () {
      if (state.frontEditor) frontAddShellLayer(state.frontEditor);
    });
    var addText = $('frontAddText');
    if (addText) addText.addEventListener('click', function () {
      if (state.frontEditor) frontAddTextLayer(state.frontEditor);
    });
    var addRect = $('frontAddRect');
    if (addRect) addRect.addEventListener('click', function () {
      if (state.frontEditor) frontAddShapeLayer(state.frontEditor, 'rect');
    });
    var addEllipse = $('frontAddEllipse');
    if (addEllipse) addEllipse.addEventListener('click', function () {
      if (state.frontEditor) frontAddShapeLayer(state.frontEditor, 'ellipse');
    });
    var addLine = $('frontAddLine');
    if (addLine) addLine.addEventListener('click', function () {
      if (state.frontEditor) frontAddShapeLayer(state.frontEditor, 'line');
    });
    var templateTitle = $('frontTemplateTitle');
    if (templateTitle) templateTitle.addEventListener('click', function () {
      if (state.frontEditor) frontApplyTemplate(state.frontEditor, 'title');
    });
    var templateFrame = $('frontTemplateFrame');
    if (templateFrame) templateFrame.addEventListener('click', function () {
      if (state.frontEditor) frontApplyTemplate(state.frontEditor, 'frame');
    });
    var updateBackground = function () {
      var editor = state.frontEditor;
      if (!editor) return;
      frontRemember(editor);
      var from = $('frontBackground').value || '#202028';
      var to = $('frontBackground2').value || '#08080c';
      var angle = Math.max(0, Math.min(360, Number($('frontGradientAngle').value) || 90));
      editor.project.background = $('frontGradient').checked
        ? { type: 'linear', from: from, to: to, angle: angle }
        : from;
      editor.dirty = true;
      renderFrontEditor(editor);
    };
    var bg = $('frontBackground');
    if (bg) bg.addEventListener('change', updateBackground);
    var bg2 = $('frontBackground2');
    if (bg2) bg2.addEventListener('change', updateBackground);
    var bgAngle = $('frontGradientAngle');
    if (bgAngle) bgAngle.addEventListener('change', updateBackground);
    var gradient = $('frontGradient');
    if (gradient) gradient.addEventListener('change', updateBackground);
    var mask = $('frontShowMask');
    if (mask) mask.addEventListener('change', function () {
      var editor = state.frontEditor;
      if (!editor) return;
      editor.showMask = mask.checked;
      renderFrontCanvas(editor);
    });
    var guides = $('frontShowGuides');
    if (guides) guides.addEventListener('change', function () {
      var editor = state.frontEditor;
      if (!editor) return;
      editor.showGuides = guides.checked;
      renderFrontCanvas(editor);
    });
    var zoom = $('frontZoom');
    if (zoom) zoom.addEventListener('input', function () { setFrontZoom(zoom.value); });
    var focus = $('frontEditorFocus');
    if (focus) focus.addEventListener('click', function () {
      var dialog = $('frontEditorDialog');
      if (!dialog) return;
      var on = !dialog.classList.contains('is-maximized');
      dialog.classList.toggle('is-maximized', on);
      focus.textContent = t(on ? 'web.frontEditor.focusOff' : 'web.frontEditor.focus');
      focus.setAttribute('aria-pressed', on ? 'true' : 'false');
      // The stage changes width/height class-side; wait for layout before
      // recalculating the artboard fit.
      requestAnimationFrame(function () { setFrontZoom(frontFitZoom()); });
    });
    var name = $('frontNameInput');
    if (name) name.addEventListener('change', function () {
      var editor = state.frontEditor;
      if (!editor) return;
      editor.project.name = name.value.trim();
      editor.dirty = true;
      renderFrontEditor(editor);
    });
    bindFrontCanvas();
    var dialog = $('frontEditorDialog');
    if (dialog) dialog.addEventListener('cancel', function (event) {
      event.preventDefault();
      if (frontFilePickerOpenUntil && Date.now() < frontFilePickerOpenUntil) {
        frontFilePickerOpenUntil = 0;
        return;
      }
      frontEditorClose(false);
    });
    document.addEventListener('keydown', function (event) {
      if (!state.frontEditor) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'z') {
        event.preventDefault();
        if (event.shiftKey) frontRedo(); else frontUndo();
      } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'y') {
        event.preventDefault();
        frontRedo();
      }
    });
  }

  function saveRomCheat() {    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_cheat'), 'warn');
      return;
    }
    var input = $('romCheatPath');
    var path = input ? input.value.trim() : '';
    apiWrite('/api/rom/cheat?rom=' + encodePath(game.rom), { cheat: path }, 'PUT')
      .then(function (data) {
        game.cheat = (data && data.cheat) || null;
        game.has_cheat = !!game.cheat;
        if (input) input.value = game.cheat || '';
        toast(game.cheat ? t('web.rom.cheat_saved') : t('web.rom.cheat_reset'));
      })
      .catch(function (error) {
        toast((error && error.message) || t('web.rom.cheat_save_failed'), 'warn');
      });
  }

  function uploadRomAsset(kind) {
    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_asset'), 'warn');
      return;
    }
    var isVideo = kind === 'video';
    var input = $(isVideo ? 'romVideoInput' : 'romIntroInput');
    if (!input || !input.files || !input.files.length) return;
    var file = input.files[0];
    input.value = '';
    var name = file.name || '';
    if (isVideo) {
      if (!/\.mp4$/i.test(name)) {
        toast(t('web.rom.video_must_mp4'), 'warn');
        return;
      }
      if (file.size > singleUploadCap()) {
        toast(t('web.rom.video_too_large', { limit: singleUploadLimitText() }), 'warn');
        return;
      }
    } else {
      if (!/\.txt$/i.test(name)) {
        toast(t('web.rom.intro_must_txt'), 'warn');
        return;
      }
      if (file.size > 256 * 1024) {
        toast(t('web.rom.intro_too_large'), 'warn');
        return;
      }
    }
    var url = '/api/rom/' + (isVideo ? 'video' : 'intro') + '?rom=' + encodePath(game.rom);
    if (!beginUpload(isVideo ? t('web.rom.uploading_video') : t('web.rom.uploading_intro'), file.name)) return;
    uploadWithProgress(
      'PUT',
      url,
      file,
      isVideo ? 'video/mp4' : 'text/plain; charset=utf-8',
      setUploadProgress
    )
      .then(function () {
        if (isVideo) {
          game.has_video = true;
        } else {
          game.has_intro = true;
        }
        renderRomAssets(game);
        toast(isVideo ? t('web.rom.video_uploaded') : t('web.rom.intro_uploaded'));
        endUpload();
      })
      .catch(function (error) {
        // The server's rejection is a specific sentence (codec, profile,
        // resolution, frame rate).  Show that sentence instead of a generic
        // "upload failed", and clear the progress overlay first so it is not
        // hidden behind the bar.
        endUpload();
        showError(
          error,
          isVideo ? t('web.rom.video_upload_failed') : t('web.rom.intro_upload_failed')
        );
      });
  }


  function saveRomGuide() {
    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_guide'), 'warn');
      return;
    }
    var input = $('romGuidePath');
    var path = input ? input.value.trim() : '';
    apiWrite('/api/rom/guide?rom=' + encodePath(game.rom), { guide: path })
      .then(function (data) {
        game.guide = (data && data.guide) || null;
        game.has_guide = !!game.guide;
        if (input) input.value = game.guide || '';
        renderRomAssets(game);
        toast(game.guide ? t('web.rom.guide_saved') : t('web.rom.guide_reset'));
      })
      .catch(function (error) {
        toast((error && error.message) || t('web.rom.guide_save_failed'), 'warn');
      });
  }

  function uploadRomGuide() {
    var game = state.selectedRom;
    var input = $('romGuideInput');
    if (!game || !input || !input.files || !input.files.length) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_guide_upload'), 'warn');
      return;
    }
    var file = input.files[0];
    input.value = '';
    var match = /\.(txt|epub)$/i.exec(file.name || '');
    if (!match) {
      toast(t('web.rom.guide_must_txt_epub'), 'warn');
      return;
    }
    var extension = match[1].toLowerCase();
    if (file.size > 32 * 1024 * 1024) {
      toast(t('web.rom.guide_too_large'), 'warn');
      return;
    }
    if (!beginUpload(t('web.rom.uploading_guide'), file.name)) return;
    uploadWithProgress(
      'PUT',
      '/api/rom/guide?rom=' + encodePath(game.rom) + '&ext=' + extension,
      file,
      extension === 'epub' ? 'application/epub+zip' : 'text/plain; charset=utf-8',
      setUploadProgress
    )
      .then(function (data) {
        game.guide = (data && data.guide) || null;
        game.has_guide = !!game.guide;
        var pathInput = $('romGuidePath');
        if (pathInput) pathInput.value = game.guide || '';
        renderRomAssets(game);
        toast(t('web.rom.guide_uploaded'));
      })
      .catch(function (error) {
        toast((error && error.message) || t('web.rom.guide_upload_failed'), 'warn');
      })
      .then(endUpload);
  }

  function uploadRomCheat() {
    var game = state.selectedRom;
    var input = $('romCheatFile');
    if (!game || !input || !input.files || !input.files.length) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_cheat'), 'warn');
      return;
    }
    var file = input.files[0];
    input.value = '';
    if (!/\.cht$/i.test(file.name || '')) {
      toast(t('web.rom.cheat_must_cht'), 'warn');
      return;
    }
    if (file.size > 1024 * 1024) {
      toast(t('web.rom.cheat_too_large'), 'warn');
      return;
    }
    var pathInput = $('romCheatPath');
    var customPath = pathInput ? pathInput.value.trim() : '';
    var query =
      '?rom=' +
      encodePath(game.rom) +
      (customPath ? '&path=' + encodeURIComponent(customPath) : '');
    if (!beginUpload(t('web.rom.uploading_cheat'), file.name)) return;
    uploadWithProgress(
      'PUT',
      '/api/rom/cheat/upload' + query,
      file,
      'text/plain; charset=utf-8',
      setUploadProgress
    )
      .then(function (data) {
        game.cheat = (data && data.cheat) || null;
        game.has_cheat = !!game.cheat;
        if (pathInput) pathInput.value = game.cheat || '';
        toast(t('web.rom.cheat_uploaded'));
      })
      .catch(function (error) {
        toast((error && error.message) || t('web.rom.cheat_upload_failed'), 'warn');
      })
      .then(endUpload);
  }

  // ------------------------------------------------------------ 添加游戏
  var ADD_GAME_PLATFORMS = {
    GBA: { accept: '.gba', dir: 'GBA', hint: '.gba' },
    GB: { accept: '.gb,.gbc', dir: 'GB', hint: '.gb / .gbc' },
    GBC: { accept: '.gb,.gbc', dir: 'GBC', hint: '.gb / .gbc' },
    FC: { accept: '.nes', dir: 'FC', hint: '.nes' },
    SFC: { accept: '.sfc,.smc,.fig', dir: 'SFC', hint: '.sfc / .smc / .fig' },
    MD: { accept: '.md,.gen,.smd,.bin', dir: 'MD', hint: '.md / .gen / .smd / .bin' },
    // FBNeo sets are ZIPs; the cabinet itself only shows up once the arcade
    // platform pack (core + BIOS + DAT) is installed.
    Arcade: { accept: '.zip', dir: 'Arcade', hint: '.zip', arcade: true },
    NeoGeo: { accept: '.zip', dir: 'NeoGeo', hint: '.zip', arcade: true }
  };

  function addGamePlatform() {
    var select = $('addGamePlatform');
    var value = select ? select.value : 'GBA';
    return ADD_GAME_PLATFORMS[value] ? value : 'GBA';
  }

  /// 没装街机平台包就别把 Arcade / NeoGeo 列进「添加游戏」。
  ///
  /// 那两个目录只有平台包激活后才会被扫描，没装时传进去也上不了书架，列出来
  /// 只会让人白传一次。宿主列表来自 `/api/settings` 的 `hosted_platforms`。
  function applyHostedPlatforms(hosted) {
    state.hostedPlatforms = Array.isArray(hosted) ? hosted : [];
    var select = $('addGamePlatform');
    if (!select) return;
    var options = select.options;
    for (var i = 0; i < options.length; i += 1) {
      var option = options[i];
      if (option.value !== 'Arcade' && option.value !== 'NeoGeo') continue;
      var on = state.hostedPlatforms.indexOf(option.value) >= 0;
      option.hidden = !on;
      option.disabled = !on;
      if (!on && select.value === option.value) select.value = 'GBA';
    }
  }

  function syncAddGamePlatform() {
    var platform = addGamePlatform();
    var spec = ADD_GAME_PLATFORMS[platform];
    var input = $('addGameFile');
    if (input) input.accept = spec.accept;
    var hint = $('addGameHint');
    if (hint) {
      hint.textContent = t(spec.arcade ? 'web.addGame.hint_arcade' : 'web.addGame.hint_for', {
        ext: spec.hint,
        dir: spec.dir
      });
    }
    // A file picked for the previous platform may not fit the new one.
    state.addGameFiles = [];
    if ($('addGameName')) $('addGameName').value = '';
    if (input) input.value = '';
    if ($('addGameSubmit')) $('addGameSubmit').disabled = true;
  }

  function openAddGame() {
    if (!isWritable()) {
      toast(t('web.addGame.readonly'), 'warn');
      return;
    }
    var dialog = $('addGameDialog');
    // 每次打开都读一次：用户可能刚在设置里导入了街机包，不必刷新页面。
    var show = function () {
      syncAddGamePlatform();
      if (dialog && dialog.showModal) dialog.showModal();
    };
    api('/api/settings')
      .then(function (data) {
        if (data) applyHostedPlatforms(data.hosted_platforms);
        show();
      })
      .catch(show);
  }

  function closeAddGame() {
    cancelAddGameBatch();
    var dialog = $('addGameDialog');
    if (dialog && dialog.open) dialog.close();
  }

  /// The add-game dialog closes on cancel/close/Esc, but its multi-file queue
  /// lives in this script.  Mark the batch cancelled and abort the request in
  /// flight so the chain neither finishes that upload nor starts the next one.
  function cancelAddGameBatch() {
    var batch = state.addGameBatch;
    if (!batch || batch.cancelled) return false;
    batch.cancelled = true;
    var xhr = state.uploadXhr;
    if (xhr) {
      try {
        xhr.abort();
      } catch (error) {
        // The request may already have finished; the batch flag still stops
        // every remaining file.
      }
    }
    return true;
  }

  // 一个机种可以一次选多个 ROM：选中项存成数组，名栏显示"已选 N 个文件"。
  function pickAddGameFiles(files) {
    state.addGameFiles = files || [];
    var name = $('addGameName');
    if (name) {
      if (!state.addGameFiles.length) {
        name.value = '';
      } else if (state.addGameFiles.length === 1) {
        name.value = state.addGameFiles[0].name;
      } else {
        name.value = t('web.addGame.selected_many', { count: state.addGameFiles.length });
      }
    }
    if ($('addGameSubmit')) $('addGameSubmit').disabled = !state.addGameFiles.length;
  }

  function submitAddGame() {
    var files = state.addGameFiles;
    if (!files || !files.length) return;
    // 一个文件超限就整批拒绝：比"悄悄少传几个"更好预期。
    for (var i = 0; i < files.length; i += 1) {
      if (files[i].size > singleUploadCap()) {
        toast(t('web.addGame.too_large', { limit: singleUploadLimitText() }), 'warn');
        return;
      }
    }
    var platform = addGamePlatform();
    var title =
      files.length === 1
        ? t('web.addGame.uploading', { platform: platform })
        : t('web.addGame.uploading_many', { count: files.length, platform: platform });
    if (!beginUpload(title, files[0].name)) return;
    if ($('addGameSubmit')) $('addGameSubmit').disabled = true;
    var batch = { cancelled: false };
    state.addGameBatch = batch;
    var ok = 0;
    var failed = 0;
    var failures = [];
    var firstAdded = '';
    var lastError = '';
    var chain = Promise.resolve();
    files.forEach(function (file, index) {
      chain = chain.then(function () {
        if (batch.cancelled) return;
        // 一次只传一个；进度条复用它自己的那两个节点，文件名换成"第 i/N 个"。
        var row = inlineUploadRow();
        if (row) {
          var label = row.querySelector('[data-upload-file]');
          if (label) {
            label.textContent =
              files.length === 1
                ? file.name
                : t('web.addGame.uploading_nth', {
                    index: index + 1,
                    total: files.length,
                    name: file.name
                  });
          }
        }
        setUploadProgress(0, 0);
        return uploadWithProgress(
          'POST',
          '/api/rom/add?platform=' + encodeURIComponent(platform) + '&name=' + encodePath(file.name),
          file,
          'application/octet-stream',
          setUploadProgress
        ).then(
          function (data) {
            ok += 1;
            if (index === 0) firstAdded = (data && (data.stem || data.rom)) || file.name;
          },
          function (error) {
            if (batch.cancelled) return;
            failed += 1;
            lastError = (error && error.message) || t('web.addGame.failed');
            failures.push(file.name + ': ' + lastError);
          }
        );
      });
    });
    chain
      .then(function () {
        if (state.addGameBatch === batch) state.addGameBatch = null;
        if (batch.cancelled) {
          if (ok > 0) {
            toast(t('web.addGame.cancelledPartial', { ok: ok }), 'warn', 5000);
          } else {
            toast(t('web.addGame.cancelled'), 'warn');
          }
          loadRoms();
          return;
        }
        if (files.length === 1) {
          // 单文件保留原来的报错文案（服务端会说清是重名还是格式不对）。
          if (failed) toast(lastError || t('web.addGame.failed'), 'warn', 12000);
          else toast(t('web.addGame.added', { name: firstAdded || files[0].name }));
        } else {
          var summary = t('web.addGame.added_many', { ok: ok, failed: failed });
          if (failures.length) summary += ' ' + failures.join('；');
          toast(summary, failed ? 'warn' : 'ok', failed ? 12000 : 3200);
        }
        if (!ok) {
          // 一个都没成功：留着对话框，换个文件就能重试。
          if ($('addGameSubmit')) $('addGameSubmit').disabled = false;
          return;
        }
        closeAddGame();
        state.romFilter = '';
        return loadRoms();
      })
      .then(endUpload);
  }

  var collectionPoll = null;
  var collectionBusy = false;
  var collectionRefreshed = false;
  var collectionUploadCancelled = false;

  function fmtBytesShort(bytes) {
    bytes = Number(bytes) || 0;
    if (bytes < 1024) return bytes + ' B';
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KB';
    if (bytes < 1024 * 1024 * 1024) return (bytes / (1024 * 1024)).toFixed(1) + ' MB';
    return (bytes / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
  }

  function setCollectionBusy(busy) {
    collectionBusy = busy;
    applyWritable();
  }

  function showCollectionPanel() {
    var panel = $('collectionStatus');
    if (panel) panel.hidden = false;
  }

  // A platform export that outgrows one ZIP lands on the card as numbered
  // volumes; each is a standalone package, so each gets its own download link.
  function renderCollectionVolumes(first, volumes) {
    var host = first.parentNode;
    if (!host) return;
    var old = host.querySelectorAll('[data-collection-volume]');
    for (var i = 0; i < old.length; i += 1) old[i].parentNode.removeChild(old[i]);
    first.hidden = volumes.length > 1;
    volumes.forEach(function (path, index) {
      var link = document.createElement('a');
      link.className = 'btn ghost small';
      link.setAttribute('data-collection-volume', '1');
      link.href = '/api/files/download?path=' + encodePath(path);
      var name = path.split('/').pop();
      link.setAttribute('download', name);
      link.textContent = volumes.length > 1 ? (index + 1) + '/' + volumes.length + ' · ' + name : name;
      host.insertBefore(link, first);
      if (index === 0) {
        first.href = link.href;
        first.setAttribute('download', name);
        if (state.gameExportPending) {
          state.gameExportPending = null;
          downloadPackage(link.href, name);
          toast(t('web.collection.download_started'));
        }
      }
    });
  }

  function renderCollectionStatus(data) {
    data = data || {};
    showCollectionPanel();
    var stage = $('collectionStage');
    var count = $('collectionCount');
    var bar = $('collectionBar');
    var cancel = $('collectionCancel');
    var download = $('collectionDownload');
    var errors = $('collectionError');
    if (stage) stage.textContent = data.stage || '—';
    if (count) {
      var text = '';
      if (data.total) text = (data.done || 0) + ' / ' + data.total;
      if (data.kind === 'export' && data.bytes) text += ' · ' + fmtBytesShort(data.bytes);
      if (data.kind === 'import' && data.imported) text += ' · ' + t('web.collection.imported', { count: data.imported });
      if (data.kind === 'import' && data.duplicates) text += ' · ' + t('web.collection.duplicates', { count: data.duplicates });
      if (data.kind === 'import' && data.skipped) text += ' · ' + t('web.collection.skipped', { count: data.skipped });
      count.textContent = text;
    }
    if (bar) {
      var pct = data.total ? Math.min(100, ((data.done || 0) / data.total) * 100) : 0;
      bar.style.width = pct + '%';
    }
    if (cancel) cancel.disabled = !data.running;
    if (download) {
      var volumes = (!data.running && data.kind === 'export') ? (data.files || []) : [];
      if (!volumes.length && data.file && !data.running && data.kind === 'export') {
        volumes = [data.file];
      }
      if (volumes.length) {
        download.hidden = false;
        renderCollectionVolumes(download, volumes);
      } else {
        download.hidden = true;
        download.removeAttribute('href');
        if (!data.running) state.gameExportPending = null;
      }
    }
    if (errors) {
      errors.textContent = (data.errors || []).join('\n');
    }
    if (!data.running && data.finished) {
      if (collectionPoll) {
        clearInterval(collectionPoll);
        collectionPoll = null;
      }
      setCollectionBusy(false);
      if (data.kind === 'import' && !collectionRefreshed) {
        collectionRefreshed = true;
        loadRoms();
      }
    }
  }

  function pollCollection() {
    api('/api/collection/status')
      .then(renderCollectionStatus)
      .catch(function (error) {
        showError(error, t('web.collection.read_failed'));
      });
  }

  function startCollectionPolling() {
    if (collectionPoll) clearInterval(collectionPoll);
    collectionRefreshed = false;
    collectionPoll = setInterval(pollCollection, 900);
    pollCollection();
  }

  /// Hand a finished archive to the browser without another click.
  function downloadPackage(url, name) {
    var link = document.createElement('a');
    link.href = url;
    if (name) link.download = name;
    link.rel = 'noopener';
    link.style.display = 'none';
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);
  }

  function startCollectionExport(rom) {
    if (typeof rom !== 'string' || !rom) return;
    if (!isWritable()) {
      toast(t('web.collection.readonly_export'), 'warn');
      return;
    }
    if (
      collectionBusy ||
      state.exportPlanBusy ||
      (state.batchImport && state.batchImport.running)
    ) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    setCollectionBusy(true);
    showCollectionPanel();
    var panel = $('collectionStatus');
    if (panel && panel.scrollIntoView) panel.scrollIntoView({ block: 'nearest' });
    state.gameExportPending = rom;
    $('collectionStage').textContent = t('web.collection.exporting_game');
    $('collectionCount').textContent = '';
    $('collectionError').textContent = '';
    $('collectionDownload').hidden = true;
    apiWrite('/api/collection/export', { rom: rom })
      .then(function (data) {
        renderCollectionStatus(data);
        startCollectionPolling();
      })
      .catch(function (error) {
        setCollectionBusy(false);
        state.gameExportPending = null;
        $('collectionStage').textContent = t('web.collection.export_failed');
        $('collectionError').textContent = (error && error.message) || String(error);
      });
  }

  function cancelCollection() {
    collectionUploadCancelled = true;
    var upload = $('collectionImportFile');
    if (upload) upload.value = '';
    setCollectionBusy(false);
    apiWrite('/api/collection/upload/cancel', {})
      .catch(function () {})
      .then(function () {
        return apiWrite('/api/collection/cancel', {});
      })
      .then(function (data) {
        renderCollectionStatus(data);
      })
      .catch(function (error) {
        showError(error, t('web.collection.cancel_failed'));
      });
  }

  function uploadCollection(file) {
    if (!file) return;
    if (!/\.zip$/i.test(file.name || '')) {
      toast(t('web.collection.must_zip'), 'warn');
      return;
    }
    if (!isWritable()) {
      toast(t('web.collection.readonly_import'), 'warn');
      return;
    }
    if (
      collectionBusy ||
      state.exportPlanBusy ||
      (state.batchImport && state.batchImport.running)
    ) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    if (
      !window.confirm(t('web.collection.import_confirm'))
    ) {
      return;
    }
    setCollectionBusy(true);
    collectionRefreshed = false;
    collectionUploadCancelled = false;
    showCollectionPanel();
    $('collectionStage').textContent = t('web.upload.collection');
    $('collectionCount').textContent = '0%';
    $('collectionError').textContent = '';
    $('collectionDownload').hidden = true;
    // The server rejects a chunk above the configured upload limit.  A user
    // may lower that limit below 8 MiB, so the slice must follow it.
    var chunkSize = Math.min(8 * 1024 * 1024, MAX_UPLOAD_BYTES);
    var offset = 0;
    function chunk() {
      if (collectionUploadCancelled) return Promise.reject(new Error(t('web.collection.cancelled')));
      if (offset >= file.size) return Promise.resolve();
      var end = Math.min(file.size, offset + chunkSize);
      var blob = file.slice(offset, end);
      return api('/api/collection/upload?offset=' + offset, {
        method: 'PUT',
        headers: {
          'Content-Type': 'application/octet-stream',
          'X-Slot-Web': '1'
        },
        body: blob
      }).then(function (data) {
        offset = (data && data.offset) || end;
        var pct = Math.round((offset / file.size) * 100);
        $('collectionCount').textContent = pct + '%';
        $('collectionBar').style.width = pct + '%';
        return chunk();
      });
    }

    apiWrite('/api/collection/upload/start', {})
      .then(function () {
        return chunk();
      })
      .then(function () {
        $('collectionStage').textContent = t('web.upload.importing');
        return apiWrite('/api/collection/upload/finish', { overwrite: true });
      })
      .then(function (data) {
        renderCollectionStatus(data);
        startCollectionPolling();
      })
      .catch(function (error) {
        setCollectionBusy(false);
        $('collectionStage').textContent = t('web.collection.import_failed');
        $('collectionError').textContent = (error && error.message) || String(error);
        apiWrite('/api/collection/upload/cancel', {}).catch(function () {});
      });
  }

  // ------------------------------------------------------- 导出计划
  var exportPlanSelection = null;

  function closeModal(id) {
    var dialog = $(id);
    if (dialog && dialog.open) dialog.close();
  }

  function exportPlanDoneCount(plan) {
    if (!plan || !plan.items) return 0;
    var count = 0;
    for (var i = 0; i < plan.items.length; i += 1) {
      if (plan.items[i].state === 'done') count += 1;
    }
    return count;
  }

  function exportPlanFailedCount(plan) {
    if (!plan || !plan.items) return 0;
    var count = 0;
    for (var i = 0; i < plan.items.length; i += 1) {
      if (plan.items[i].state === 'failed') count += 1;
    }
    return count;
  }

  function exportPlanPendingCount(plan) {
    if (!plan || !plan.items) return 0;
    var count = 0;
    for (var i = 0; i < plan.items.length; i += 1) {
      if (plan.items[i].state === 'pending') count += 1;
    }
    return count;
  }

  function loadStoredExportPlan() {
    var raw = null;
    try {
      raw = window.localStorage.getItem(EXPORT_PLAN_KEY);
    } catch (error) {
      return null;
    }
    if (!raw) return null;
    try {
      var plan = JSON.parse(raw);
      if (!plan || !Array.isArray(plan.items) || !plan.items.length) return null;
      return plan;
    } catch (error) {
      return null;
    }
  }

  function storeExportPlan(plan) {
    try {
      if (plan) window.localStorage.setItem(EXPORT_PLAN_KEY, JSON.stringify(plan));
      else window.localStorage.removeItem(EXPORT_PLAN_KEY);
    } catch (error) {
      // Private mode / quota: the in-memory plan still works for this page.
    }
  }

  function restoreExportPlan() {
    var plan = loadStoredExportPlan();
    if (!plan) {
      state.exportPlan = null;
      updateExportPlanBanner();
      return;
    }
    var changed = false;
    for (var i = 0; i < plan.items.length; i += 1) {
      var item = plan.items[i];
      if (item.state === 'exporting' || item.state === 'downloading') {
        item.state = 'pending';
        item.error = null;
        changed = true;
      }
    }
    if (plan.status === 'running') {
      plan.status = 'paused';
      changed = true;
    }
    var total = plan.items.length;
    var done = exportPlanDoneCount(plan);
    if (plan.status !== 'cancelled' && done >= total && plan.status !== 'done') {
      plan.status = 'done';
      changed = true;
    } else if (plan.status === 'done' && done < total) {
      plan.status = 'paused';
      changed = true;
    }
    state.exportPlan = plan;
    if (changed) storeExportPlan(plan);
    updateExportPlanBanner();
  }

  function updateExportPlanBanner() {
    var banner = $('exportPlanBanner');
    var text = $('exportPlanBannerText');
    if (!banner || !text) return;
    var plan = state.exportPlan;
    if (!plan || plan.status === 'done' || plan.status === 'cancelled') {
      banner.hidden = true;
      return;
    }
    var total = plan.items.length;
    var done = exportPlanDoneCount(plan);
    if (done >= total) {
      banner.hidden = true;
      return;
    }
    banner.hidden = false;
    text.textContent = t('web.roms.exportPlanBanner', { done: done, total: total });
  }

  function safePlanFileName(value) {
    var name = String(value || '')
      .replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_')
      .replace(/\s+/g, ' ')
      .replace(/^[. ]+|[. ]+$/g, '')
      .slice(0, 120);
    return name || 'game';
  }

  function exportPackFileName(game) {
    var parts = String((game && game.rom) || '')
      .split('/')
      .filter(function (part) { return part.length > 0; });
    var platform = parts.length > 1 ? parts[1] : ((game && game.platform) || 'ROM');
    var rest = parts.length > 2
      ? parts.slice(2).join('-')
      : ((game && game.stem) || 'game');
    rest = rest.replace(/\.(gba|gb|gbc|nes|sfc|smc|fig|md|gen|smd|bin)$/i, '');
    return safePlanFileName(platform + '-' + rest) + '.zip';
  }

  function selectedExportGames() {
    var all = state.roms || [];
    return all.filter(function (game) {
      return !!(exportPlanSelection && exportPlanSelection[game.rom]);
    });
  }

  function updateExportPlanSelectionSummary() {
    var games = selectedExportGames();
    var bytes = 0;
    for (var i = 0; i < games.length; i += 1) bytes += Number(games[i].size) || 0;
    var label = $('exportPlanSelected');
    if (label) {
      label.textContent = t('web.roms.exportPlanSelected', {
        count: games.length,
        size: fmtBytesShort(bytes)
      });
    }
    var start = $('exportPlanStart');
    if (start) start.disabled = !games.length || !isWritable();
  }

  // ------------------------------------------------------- 批量删除
  // A self-contained picker: its own platform filter and search, its own
  // selection set, and a second dialog that lists exactly what will go.
  var bulkDeleteSelection = {};

  function bulkDeleteFiltered() {
    var platform = $('bulkDeletePlatform') ? $('bulkDeletePlatform').value : '';
    var query = $('bulkDeleteSearch') ? $('bulkDeleteSearch').value.trim().toLowerCase() : '';
    return (state.roms || []).filter(function (game) {
      if (platform && game.platform !== platform) return false;
      if (!query) return true;
      return (
        String(game.title || '').toLowerCase().indexOf(query) >= 0 ||
        String(game.stem || '').toLowerCase().indexOf(query) >= 0 ||
        String(game.file || '').toLowerCase().indexOf(query) >= 0 ||
        String(game.rom || '').toLowerCase().indexOf(query) >= 0
      );
    });
  }

  function selectedBulkDeleteRoms() {
    return Object.keys(bulkDeleteSelection).filter(function (rom) {
      return bulkDeleteSelection[rom];
    });
  }

  function updateBulkDeleteSummary() {
    var selected = $('bulkDeleteSelected');
    if (selected) {
      selected.textContent = t('web.roms.bulkDeleteSelected', {
        count: selectedBulkDeleteRoms().length,
        total: bulkDeleteFiltered().length
      });
    }
    var confirm = $('bulkDeleteConfirm');
    if (confirm) confirm.disabled = selectedBulkDeleteRoms().length === 0;
  }

  function renderBulkDeleteList() {
    var container = $('bulkDeleteList');
    if (!container) return;
    var list = bulkDeleteFiltered();
    if (!list.length) {
      container.innerHTML = '<div class="empty">' + esc(t('web.roms.bulkDeleteEmpty')) + '</div>';
      updateBulkDeleteSummary();
      return;
    }
    var html = [];
    for (var i = 0; i < list.length; i += 1) {
      var game = list[i];
      var checked = bulkDeleteSelection[game.rom] ? ' checked' : '';
      html.push(
        '<label class="export-plan-row">' +
          '<input type="checkbox" data-bulk-delete-rom="' + esc(game.rom) + '"' + checked + '>' +
          '<span class="plan-name">' + esc(gameName(game) || game.rom) + '</span>' +
          '<span class="plan-meta">' + esc(game.platform) + ' · ' + esc(fmtBytes(game.size)) + '</span>' +
        '</label>'
      );
    }
    container.innerHTML = html.join('');
    updateBulkDeleteSummary();
  }

  // The filter offers only the platforms that are actually present.
  function fillBulkDeletePlatforms() {
    var select = $('bulkDeletePlatform');
    if (!select) return;
    var seen = {};
    (state.roms || []).forEach(function (game) {
      if (game.platform) seen[game.platform] = true;
    });
    var order = ['GBA', 'GB', 'GBC', 'FC', 'SFC', 'MD', 'Arcade', 'NeoGeo'];
    var platforms = Object.keys(seen).sort(function (a, b) {
      var ai = order.indexOf(a);
      var bi = order.indexOf(b);
      if (ai < 0) ai = order.length;
      if (bi < 0) bi = order.length;
      return ai - bi || a.localeCompare(b);
    });
    var html = ['<option value="">' + esc(t('web.roms.bulkDeleteAllPlatforms')) + '</option>'];
    platforms.forEach(function (platform) {
      html.push('<option value="' + esc(platform) + '">' + esc(platform) + '</option>');
    });
    select.innerHTML = html.join('');
    select.value = '';
  }

  function openBulkDelete() {
    if (!isWritable()) {
      toast(t('web.collection.readonly_export'), 'warn');
      return;
    }
    if (collectionBusy) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    if (!state.roms) {
      loadRoms().then(function () {
        if (state.roms) openBulkDelete();
      });
      return;
    }
    bulkDeleteSelection = {};
    fillBulkDeletePlatforms();
    if ($('bulkDeleteSearch')) $('bulkDeleteSearch').value = '';
    renderBulkDeleteList();
    var dialog = $('bulkDeleteDialog');
    if (dialog && dialog.showModal) dialog.showModal();
  }

  function closeBulkDelete() {
    var dialog = $('bulkDeleteDialog');
    if (dialog && dialog.open) dialog.close();
  }

  function closeBulkDeleteConfirm() {
    var dialog = $('bulkDeleteConfirmDialog');
    if (dialog && dialog.open) dialog.close();
  }

  function openBulkDeleteConfirm() {
    var roms = selectedBulkDeleteRoms();
    if (!roms.length) {
      toast(t('web.roms.bulkDeleteEmptySelection'), 'warn');
      return;
    }
    var hint = $('bulkDeleteConfirmHint');
    if (hint) {
      hint.textContent = t('web.roms.bulkDeleteConfirmHint', { count: roms.length });
    }
    var list = $('bulkDeleteConfirmList');
    if (list) {
      list.innerHTML = roms
        .map(function (rom) {
          var game = (state.roms || []).filter(function (item) {
            return item.rom === rom;
          })[0];
          return (
            '<div class="export-plan-row">' +
            '<span class="plan-name">' + esc((game && gameName(game)) || rom) + '</span>' +
            '<span class="plan-meta">' + esc(rom) + '</span>' +
            '</div>'
          );
        })
        .join('');
    }
    var dialog = $('bulkDeleteConfirmDialog');
    if (dialog && dialog.showModal) dialog.showModal();
  }

  function submitBulkDelete() {
    var roms = selectedBulkDeleteRoms();
    if (!roms.length) return;
    var button = $('bulkDeleteDo');
    if (button) button.disabled = true;
    apiWrite('/api/roms/delete', { roms: roms })
      .then(function (data) {
        var count = (data && data.count) || 0;
        var failed = (data && data.failed) || [];
        if (failed.length) {
          toast(
            t('web.roms.bulkDeletePartial', { count: count, failed: failed.length }),
            'warn'
          );
          failed.slice(0, 5).forEach(function (row) {
            showError(new Error(row.error || ''), row.rom || '');
          });
        } else {
          toast(t('web.roms.bulkDeleteDone', { count: count }), 'ok');
        }
        bulkDeleteSelection = {};
        closeBulkDeleteConfirm();
        closeBulkDelete();
        return loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.roms.bulkDeleteFailed'));
      })
      .then(function () {
        if (button) button.disabled = false;
      });
  }

  function renderExportPlanSelection() {
    var container = $('exportPlanList');
    if (!container) return;
    var list = filteredRoms();
    if (!list.length) {
      container.innerHTML = '<div class="empty">' + esc(t('web.roms.exportPlanEmpty')) + '</div>';
      updateExportPlanSelectionSummary();
      return;
    }
    var html = [];
    for (var i = 0; i < list.length; i += 1) {
      var game = list[i];
      var checked = exportPlanSelection && exportPlanSelection[game.rom] ? ' checked' : '';
      html.push(
        '<label class="export-plan-row">' +
          '<input type="checkbox" data-plan-rom="' + esc(game.rom) + '"' + checked + '>' +
          '<span class="plan-name">' + esc(gameName(game) || game.rom) + '</span>' +
          '<span class="plan-meta">' + esc(game.platform) + ' · ' + esc(fmtBytes(game.size)) + '</span>' +
        '</label>'
      );
    }
    container.innerHTML = html.join('');
    updateExportPlanSelectionSummary();
  }

  function openExportPlanDialog() {
    if (
      collectionBusy ||
      state.exportPlanBusy ||
      (state.batchImport && state.batchImport.running)
    ) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    var active = state.exportPlan;
    if (active && active.status !== 'done' && active.status !== 'cancelled') {
      toast(t('web.roms.exportPlanExists'), 'warn');
      openExportPlanProgress();
      return;
    }
    if (!state.roms) {
      loadRoms().then(function () {
        if (state.roms) openExportPlanDialog();
      });
      return;
    }
    if (active) {
      if (!window.confirm(t('web.roms.exportPlanConfirmReplace'))) return;
      state.exportPlan = null;
      storeExportPlan(null);
      updateExportPlanBanner();
    }
    exportPlanSelection = {};
    renderExportPlanSelection();
    var dialog = $('exportPlanDialog');
    if (dialog && dialog.showModal) dialog.showModal();
  }

  function selectAllExportPlan() {
    var list = filteredRoms();
    exportPlanSelection = exportPlanSelection || {};
    for (var i = 0; i < list.length; i += 1) {
      exportPlanSelection[list[i].rom] = true;
    }
    renderExportPlanSelection();
  }

  function startSelectedExportPlan() {
    var games = selectedExportGames();
    if (!games.length) {
      toast(t('web.roms.exportPlanNoSelection'), 'warn');
      return;
    }
    if (!isWritable()) {
      toast(t('web.collection.readonly_export'), 'warn');
      return;
    }
    if (state.exportPlan && state.exportPlan.status !== 'done' && state.exportPlan.status !== 'cancelled') {
      toast(t('web.roms.exportPlanExists'), 'warn');
      return;
    }
    var used = {};
    var items = [];
    for (var i = 0; i < games.length; i += 1) {
      var game = games[i];
      var base = exportPackFileName(game);
      var name = base;
      var suffix = 2;
      while (used[name.toLowerCase()]) {
        name = base.replace(/\.zip$/i, '') + '-' + suffix + '.zip';
        suffix += 1;
      }
      used[name.toLowerCase()] = true;
      items.push({
        rom: game.rom,
        platform: game.platform,
        stem: game.stem,
        size: Number(game.size) || 0,
        name: name,
        state: 'pending',
        error: null,
        serverFile: null
      });
    }
    state.exportPlan = {
      version: 1,
      id: Date.now(),
      created: new Date().toISOString(),
      status: 'running',
      items: items
    };
    storeExportPlan(state.exportPlan);
    closeModal('exportPlanDialog');
    runExportPlan();
  }

  function openExportPlanProgress() {
    if (!state.exportPlan) return;
    renderExportPlanProgress();
    var dialog = $('exportPlanProgressDialog');
    if (dialog && dialog.showModal && !dialog.open) dialog.showModal();
  }

  function renderExportPlanProgress() {
    var plan = state.exportPlan;
    var stage = $('exportPlanProgressStage');
    var count = $('exportPlanProgressCount');
    var bar = $('exportPlanProgressBar');
    var list = $('exportPlanProgressItems');
    var pause = $('exportPlanPause');
    var abort = $('exportPlanAbort');
    var close = $('exportPlanProgressClose');
    if (!plan) {
      if (stage) stage.textContent = '—';
      if (count) count.textContent = '';
      if (list) list.innerHTML = '';
      updateExportPlanBanner();
      return;
    }
    var total = plan.items.length;
    var done = exportPlanDoneCount(plan);
    var failed = exportPlanFailedCount(plan);
    var current = null;
    var currentIndex = 0;
    for (var i = 0; i < total; i += 1) {
      if (plan.items[i].state === 'exporting' || plan.items[i].state === 'downloading') {
        current = plan.items[i];
        currentIndex = i + 1;
        break;
      }
    }
    if (stage) {
      if (current) {
        stage.textContent = current.state === 'downloading'
          ? t('web.roms.exportPlanDownloading', {
              name: current.name,
              index: currentIndex,
              total: total
            })
          : t('web.roms.exportPlanPacking', {
              name: current.name,
              index: currentIndex,
              total: total
            });
      } else if (plan.status === 'done') {
        stage.textContent = t('web.roms.exportPlanDone', { done: done, total: total, failed: failed });
      } else if (plan.status === 'cancelled') {
        stage.textContent = t('web.roms.exportPlanAborted');
      } else {
        stage.textContent = t('web.roms.exportPlanPaused');
      }
    }
    if (count) {
      count.textContent =
        t('web.roms.exportPlanCount', { done: done, total: total }) +
        (failed ? ' · ' + t('web.roms.exportPlanFailedCount', { failed: failed }) : '');
    }
    if (bar) bar.style.width = (total ? Math.round((done / total) * 100) : 0) + '%';
    if (list) {
      var html = [];
      for (var j = 0; j < total; j += 1) {
        var item = plan.items[j];
        var mark = item.state === 'done'
          ? '✓'
          : item.state === 'failed'
            ? '✕'
            : item.state === 'exporting' || item.state === 'downloading'
              ? '…'
              : '•';
        var rowClass = item.state === 'done' ? ' done' : item.state === 'failed' ? ' failed' : '';
        html.push(
          '<div class="export-plan-item' + rowClass + '">' +
            '<span class="plan-state">' + mark + '</span>' +
            '<span class="plan-name">' + esc(item.name) + '</span>' +
            (item.error ? '<span class="plan-error">' + esc(item.error) + '</span>' : '') +
          '</div>'
        );
      }
      list.innerHTML = html.join('');
    }
    if (pause) {
      var canResume = !state.exportPlanBusy && plan.status === 'paused' &&
        (exportPlanPendingCount(plan) + exportPlanFailedCount(plan)) > 0;
      pause.disabled =
        !(state.exportPlanBusy || canResume) ||
        state.exportPlanAbort ||
        plan.status === 'cancelled';
      pause.textContent = state.exportPlanBusy
        ? t('web.roms.exportPlanPause')
        : t('web.roms.exportPlanResumeRun');
    }
    if (abort) abort.disabled = plan.status === 'done' || plan.status === 'cancelled';
    if (close) close.hidden = state.exportPlanBusy;
    updateExportPlanBanner();
  }

  function waitCollectionIdle(onStatus) {
    return new Promise(function (resolve, reject) {
      function check() {
        api('/api/collection/status')
          .then(function (status) {
            if (typeof onStatus === 'function') onStatus(status);
            if (status && !status.running) {
              resolve(status);
              return;
            }
            window.setTimeout(check, 900);
          })
          .catch(reject);
      }
      check();
    });
  }

  function runExportPlan() {
    var plan = state.exportPlan;
    if (!plan || state.exportPlanBusy) return;
    if (plan.status === 'done' || plan.status === 'cancelled') return;
    if (!isWritable()) {
      toast(t('web.collection.readonly_export'), 'warn');
      return;
    }
    if (collectionBusy || (state.batchImport && state.batchImport.running)) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    for (var i = 0; i < plan.items.length; i += 1) {
      if (plan.items[i].state === 'failed') {
        plan.items[i].state = 'pending';
        plan.items[i].error = null;
      }
    }
    state.exportPlanBusy = true;
    state.exportPlanAbort = false;
    state.exportPlanPaused = false;
    plan.status = 'running';
    storeExportPlan(plan);
    var panel = $('collectionStatus');
    if (panel) panel.hidden = true;
    applyWritable();
    openExportPlanProgress();
    exportPlanNext();
  }

  function exportPlanNext() {
    var plan = state.exportPlan;
    if (!plan) {
      finishExportPlan();
      return;
    }
    if (state.exportPlanAbort || state.exportPlanPaused) {
      finishExportPlan();
      return;
    }
    if (!isWritable()) {
      state.exportPlanPaused = true;
      plan.status = 'paused';
      storeExportPlan(plan);
      toast(t('web.collection.readonly_export'), 'warn');
      finishExportPlan();
      return;
    }
    var item = null;
    for (var i = 0; i < plan.items.length; i += 1) {
      if (plan.items[i].state === 'pending') {
        item = plan.items[i];
        break;
      }
    }
    if (!item) {
      finishExportPlan();
      return;
    }
    var leftover = item.serverFile;
    item.serverFile = null;
    item.state = 'exporting';
    item.error = null;
    storeExportPlan(plan);
    renderExportPlanProgress();
    var start = leftover
      ? apiWrite('/api/files/delete', { path: leftover }).catch(function () {})
      : Promise.resolve();
    start
      .then(function () {
        return apiWrite('/api/collection/export', { rom: item.rom });
      })
      .then(waitCollectionIdle)
      .then(function (status) {
        if (state.exportPlanAbort) throw new Error(t('web.roms.exportPlanAborted'));
        status = status || {};
        if (status.errors && status.errors.length) throw new Error(status.errors[0]);
        if (!status.file) throw new Error(t('web.roms.exportPlanPackFailed'));
        item.serverFile = status.file;
        item.state = 'downloading';
        storeExportPlan(plan);
        renderExportPlanProgress();
        return fetch('/api/files/download?path=' + encodePath(status.file)).then(function (response) {
          if (!response.ok) throw new Error(t('web.error.http', { status: response.status }));
          return response.blob();
        }).then(function (blob) {
          return apiWrite('/api/files/delete', { path: status.file })
            .catch(function () {})
            .then(function () {
              item.serverFile = null;
              downloadBlob(item.name, blob);
              item.state = 'done';
              item.error = null;
              storeExportPlan(plan);
              renderExportPlanProgress();
            });
        });
      })
      .catch(function (error) {
        if (state.exportPlanAbort) {
          item.state = 'pending';
        } else {
          item.state = 'failed';
          item.error = (error && error.message) || t('web.error.unknown');
        }
        if (item.serverFile) {
          apiWrite('/api/files/delete', { path: item.serverFile }).catch(function () {});
          item.serverFile = null;
        }
        storeExportPlan(plan);
        renderExportPlanProgress();
        if (error && error.status === 409) {
          state.exportPlanPaused = true;
          plan.status = 'paused';
          storeExportPlan(plan);
          toast(t('web.collection.readonly_export'), 'warn');
        }
      })
      .then(function () {
        if (state.exportPlanAbort || state.exportPlanPaused) {
          finishExportPlan();
          return;
        }
        window.setTimeout(exportPlanNext, 700);
      });
  }

  function finishExportPlan() {
    var plan = state.exportPlan;
    var aborted = state.exportPlanAbort;
    var paused = state.exportPlanPaused;
    state.exportPlanBusy = false;
    state.exportPlanAbort = false;
    state.exportPlanPaused = false;
    if (plan) {
      var total = plan.items.length;
      var done = exportPlanDoneCount(plan);
      var failed = exportPlanFailedCount(plan);
      if (aborted) plan.status = 'cancelled';
      else if (done >= total) plan.status = 'done';
      else plan.status = 'paused';
      storeExportPlan(plan);
      if (plan.status === 'done') {
        toast(
          t('web.roms.exportPlanDone', { done: done, total: total, failed: failed }),
          failed ? 'warn' : 'ok',
          5000
        );
      } else if (!aborted && !paused) {
        toast(t('web.roms.exportPlanPaused'), 'warn');
      }
    }
    applyWritable();
    renderExportPlanProgress();
    updateExportPlanBanner();
  }

  function pauseExportPlan() {
    var plan = state.exportPlan;
    if (!plan) return;
    if (state.exportPlanBusy) {
      state.exportPlanPaused = true;
      plan.status = 'paused';
      storeExportPlan(plan);
      renderExportPlanProgress();
      updateExportPlanBanner();
      toast(t('web.roms.exportPlanPaused'));
      return;
    }
    if (
      plan.status === 'paused' &&
      (exportPlanPendingCount(plan) + exportPlanFailedCount(plan)) > 0
    ) {
      runExportPlan();
    }
  }

  function abortExportPlan() {
    var plan = state.exportPlan;
    if (!plan) return;
    if (!window.confirm(t('web.roms.exportPlanAbortConfirm'))) return;
    state.exportPlanAbort = true;
    state.exportPlanPaused = false;
    plan.status = 'cancelled';
    storeExportPlan(plan);
    if (state.exportPlanBusy) {
      apiWrite('/api/collection/cancel', {}).catch(function () {});
    }
    updateExportPlanBanner();
    renderExportPlanProgress();
    toast(t('web.roms.exportPlanAborted'), 'warn');
    if (!state.exportPlanBusy) {
      state.exportPlanAbort = false;
      applyWritable();
    }
  }

  function discardExportPlan() {
    var plan = state.exportPlan;
    if (!plan) return;
    if (state.exportPlanBusy) {
      toast(t('web.roms.exportPlanDiscardBusy'), 'warn');
      return;
    }
    if (!window.confirm(t('web.roms.exportPlanAbortConfirm'))) return;
    state.exportPlan = null;
    storeExportPlan(null);
    updateExportPlanBanner();
    renderExportPlanProgress();
    applyWritable();
  }


  // ------------------------------------------------------- 整合包批量导入
  function openBatchImportPick() {
    if (!isWritable()) {
      toast(t('web.collection.readonly_import'), 'warn');
      return;
    }
    if (
      collectionBusy ||
      state.exportPlanBusy ||
      (state.batchImport && state.batchImport.running)
    ) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    if (state.batchImport && !state.batchImport.running) {
      closeModal('batchImportDialog');
      state.batchImport = null;
      applyWritable();
    }
    var dialog = $('batchImportPickDialog');
    if (dialog && dialog.showModal) dialog.showModal();
  }

  function pickBatchImportFolder() {
    closeModal('batchImportPickDialog');
    var input = $('batchImportFolder');
    if (input) {
      input.value = '';
      input.click();
    }
  }

  function pickBatchImportZips() {
    closeModal('batchImportPickDialog');
    // 复用「导入游戏包」那个多选输入：选 1 个走单包，选多个走批量。
    var input = $('collectionImportFile');
    if (input) {
      input.value = '';
      input.click();
    }
  }

  function batchImportFilesChanged(input) {
    var files = input && input.files ? Array.prototype.slice.call(input.files) : [];
    if (input) input.value = '';
    startBatchImport(files);
  }

  function resetBatchImportDialog() {
    var stage = $('batchImportStage');
    if (stage) stage.textContent = '—';
    var count = $('batchImportCount');
    if (count) count.textContent = '';
    var bar = $('batchImportBar');
    if (bar) bar.style.width = '0%';
    var results = $('batchImportResults');
    if (results) results.innerHTML = '';
    var cancel = $('batchImportCancel');
    if (cancel) cancel.disabled = false;
    var close = $('batchImportClose');
    if (close) close.hidden = true;
  }

  function startBatchImport(files) {
    var zips = (files || []).filter(function (file) {
      return file && /\.zip$/i.test(file.name || '');
    });
    zips.sort(function (left, right) {
      var a = left.webkitRelativePath || left.name || '';
      var b = right.webkitRelativePath || right.name || '';
      return a.localeCompare(b);
    });
    if (!zips.length) {
      toast(t('web.roms.batchImportEmpty'), 'warn');
      return;
    }
    if (!isWritable()) {
      toast(t('web.collection.readonly_import'), 'warn');
      return;
    }
    if (
      collectionBusy ||
      state.exportPlanBusy ||
      (state.batchImport && state.batchImport.running)
    ) {
      toast(t('web.roms.exportPlanBusy'), 'warn');
      return;
    }
    if (!window.confirm(t('web.roms.batchImportConfirm', { count: zips.length }))) {
      return;
    }
    state.batchImport = {
      files: zips,
      index: 0,
      running: true,
      cancelled: false,
      cancelling: false,
      cancelledServer: false,
      results: [],
      totals: { imported: 0, skipped: 0, duplicates: 0, failed: 0 },
      currentPercent: 0,
      currentDone: 0,
      currentTotal: 0,
      currentPhase: 'upload',
      currentName: ''
    };
    resetBatchImportDialog();
    var panel = $('collectionStatus');
    if (panel) panel.hidden = true;
    var dialog = $('batchImportDialog');
    if (dialog && dialog.showModal) dialog.showModal();
    applyWritable();
    renderBatchImport();
    batchImportNext();
  }

  function batchImportNext() {
    var batch = state.batchImport;
    if (!batch) return;
    if (batch.cancelled) {
      finishBatchImport(true);
      return;
    }
    if (batch.index >= batch.files.length) {
      finishBatchImport(false);
      return;
    }
    var file = batch.files[batch.index];
    batch.currentName = file.webkitRelativePath || file.name || '—';
    batch.currentPercent = 0;
    batch.currentDone = 0;
    batch.currentTotal = 0;
    batch.currentPhase = 'upload';
    renderBatchImport();
    importCollectionFile(file)
      .then(function (status) {
        if (batch.cancelled) {
          finishBatchImport(true);
          return;
        }
        var imported = Number(status && status.imported) || 0;
        var skipped = Number(status && status.skipped) || 0;
        var duplicates = Number(status && status.duplicates) || 0;
        batch.results.push({
          name: batch.currentName,
          ok: true,
          imported: imported,
          skipped: skipped,
          duplicates: duplicates,
          error: ''
        });
        batch.totals.imported += imported;
        batch.totals.skipped += skipped;
        batch.totals.duplicates += duplicates;
        batch.index += 1;
        batch.currentPhase = 'upload';
        batch.currentPercent = 0;
        batch.currentDone = 0;
        batch.currentTotal = 0;
        renderBatchImport();
        batchImportNext();
      })
      .catch(function (error) {
        if (batch.cancelled) {
          finishBatchImport(true);
          return;
        }
        batch.results.push({
          name: batch.currentName,
          ok: false,
          imported: 0,
          skipped: 0,
          duplicates: 0,
          error: (error && error.message) || t('web.error.unknown')
        });
        batch.totals.failed += 1;
        batch.index += 1;
        batch.currentPhase = 'upload';
        batch.currentPercent = 0;
        batch.currentDone = 0;
        batch.currentTotal = 0;
        apiWrite('/api/collection/upload/cancel', {}).catch(function () {});
        apiWrite('/api/collection/cancel', {}).catch(function () {});
        renderBatchImport();
        if (error && error.status === 409) {
          finishBatchImport(false);
          return;
        }
        batchImportNext();
      });
  }

  function importCollectionFile(file) {
    var batch = state.batchImport;
    if (!batch) return Promise.reject(new Error(t('web.error.unknown')));
    var chunkSize = Math.min(8 * 1024 * 1024, MAX_UPLOAD_BYTES);
    var offset = 0;
    var total = Math.max(1, Number(file.size) || 0);
    return apiWrite('/api/collection/upload/start', {})
      .then(function () {
        function chunk() {
          if (!batch || batch.cancelled) {
            return Promise.reject(new Error(t('web.collection.cancelled')));
          }
          if (offset >= file.size) return Promise.resolve();
          var end = Math.min(file.size, offset + chunkSize);
          var blob = file.slice(offset, end);
          return api('/api/collection/upload?offset=' + offset, {
            method: 'PUT',
            headers: {
              'Content-Type': 'application/octet-stream',
              'X-Slot-Web': '1'
            },
            body: blob
          }).then(function (data) {
            offset = (data && data.offset) || end;
            batch.currentPhase = 'upload';
            batch.currentPercent = Math.min(100, Math.round((offset / total) * 100));
            renderBatchImport();
            return chunk();
          });
        }
        return chunk();
      })
      .then(function () {
        if (!batch || batch.cancelled) {
          throw new Error(t('web.collection.cancelled'));
        }
        batch.currentPhase = 'import';
        batch.currentPercent = 100;
        renderBatchImport();
        var finishPayload = { overwrite: true };
        if (file && file.webkitRelativePath) {
          finishPayload.relative_path = file.webkitRelativePath;
        }
        return apiWrite('/api/collection/upload/finish', finishPayload);
      })
      .then(function () {
        return waitCollectionIdle(function (status) {
          if (!batch) return;
          batch.currentDone = Number(status && status.done) || 0;
          batch.currentTotal = Number(status && status.total) || 0;
          renderBatchImport();
          if (batch.cancelled && !batch.cancelledServer) {
            batch.cancelledServer = true;
            apiWrite('/api/collection/cancel', {}).catch(function () {});
          }
        });
      })
      .then(function (status) {
        if (!batch || batch.cancelled) {
          throw new Error(t('web.collection.cancelled'));
        }
        if (status && status.cancelled) {
          throw new Error(t('web.collection.cancelled'));
        }
        if (status && status.errors && status.errors.length) {
          throw new Error(status.errors[0]);
        }
        return status;
      });
  }

  function renderBatchImport() {
    var batch = state.batchImport;
    if (!batch) return;
    var total = batch.files.length;
    var stage = $('batchImportStage');
    var count = $('batchImportCount');
    var bar = $('batchImportBar');
    var results = $('batchImportResults');
    var cancel = $('batchImportCancel');
    var close = $('batchImportClose');
    if (stage) {
      if (!batch.running) {
        if (batch.cancelled) {
          stage.textContent = t('web.roms.batchImportCancelled');
        } else {
          var okCount = Math.max(0, batch.index - batch.totals.failed);
          stage.textContent = t('web.roms.batchImportDone', {
            ok: okCount,
            failed: batch.totals.failed
          });
        }
      } else if (batch.cancelling) {
        stage.textContent = t('web.roms.batchImportCancelling');
      } else {
        var current = t('web.roms.batchImportCurrent', {
          index: Math.min(batch.index + 1, total),
          total: total,
          name: batch.currentName || '—'
        });
        if (batch.currentPhase === 'import') {
          current += ' · ' + t('web.roms.batchImportImporting', {
            done: batch.currentDone,
            total: batch.currentTotal || '—'
          });
        } else {
          current += ' · ' + t('web.roms.batchImportUpload', {
            percent: batch.currentPercent || 0
          });
        }
        stage.textContent = current;
      }
    }
    if (count) {
      count.textContent = t('web.roms.batchImportCount', {
        done: Math.min(batch.index, total),
        total: total,
        imported: batch.totals.imported,
        failed: batch.totals.failed
      });
    }
    if (bar) {
      var fraction = 0;
      if (batch.currentPhase === 'import') {
        var importFraction = batch.currentTotal
          ? Math.min(1, batch.currentDone / batch.currentTotal)
          : 0;
        fraction = 0.5 + importFraction * 0.5;
      } else {
        fraction = Math.min(0.5, (batch.currentPercent || 0) / 200);
      }
      var percent = total
        ? Math.min(100, Math.round(((batch.index + fraction) / total) * 100))
        : 0;
      bar.style.width = percent + '%';
    }
    if (cancel) cancel.disabled = !batch.running || batch.cancelling;
    if (close) close.hidden = batch.running;
    if (results) {
      var html = [];
      for (var i = 0; i < batch.results.length; i += 1) {
        var result = batch.results[i];
        var detail = result.ok
          ? t('web.roms.batchImportResult', {
              imported: result.imported,
              duplicates: result.duplicates,
              skipped: result.skipped
            })
          : result.error || '';
        html.push(
          '<div class="batch-import-result ' + (result.ok ? 'ok' : 'failed') + '">' +
            '<span class="result-state">' + (result.ok ? '✓' : '✕') + '</span>' +
            '<span class="result-name">' + esc(result.name) + '</span>' +
            '<span class="result-detail">' + esc(detail) + '</span>' +
          '</div>'
        );
      }
      results.innerHTML = html.join('');
      if (results.scrollHeight) results.scrollTop = results.scrollHeight;
    }
  }

  function finishBatchImport(cancelled) {
    var batch = state.batchImport;
    if (!batch || !batch.running) return;
    batch.running = false;
    batch.cancelled = !!cancelled;
    batch.cancelling = false;
    renderBatchImport();
    applyWritable();
    loadRoms();
    if (cancelled) {
      toast(t('web.roms.batchImportCancelled'), 'warn');
    } else {
      var okCount = Math.max(0, batch.index - batch.totals.failed);
      toast(
        t('web.roms.batchImportDone', { ok: okCount, failed: batch.totals.failed }),
        batch.totals.failed ? 'warn' : 'ok',
        5000
      );
    }
  }

  function cancelBatchImport() {
    var batch = state.batchImport;
    if (!batch || !batch.running) return;
    batch.cancelled = true;
    batch.cancelling = true;
    if (batch.currentPhase === 'upload') {
      apiWrite('/api/collection/upload/cancel', {}).catch(function () {});
    } else {
      apiWrite('/api/collection/cancel', {}).catch(function () {});
    }
    renderBatchImport();
  }

  // Browser play needs a writable card only for the save write-back; the ROM
  // itself is read-only.  GBA first: it is the one core shipped in the page.
  function applyPlayWebGate(writable) {
    var play = $('romPlayWeb');
    if (!play) return;
    var game = state.selectedRom;
    var name = game ? String(game.platform || '').toUpperCase() : '';
    var playable =
      name === 'GBA' || name === 'GB' || name === 'GBC' || name === 'FC';
    var ready = !!game && playable && !!writable;
    play.disabled = !ready;
    play.title = !game
      ? t('web.rom.play_select')
      : !playable
        ? t('web.rom.play_unsupported')
        : !writable
          ? t('web.rom.play_readonly')
          : t('web.rom.playTitle');
  }

  function playInBrowser() {
    var game = state.selectedRom;
    if (!game || !game.rom) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_play'), 'warn');
      return;
    }
    window.open('/play?rom=' + encodePath(game.rom), '_blank', 'noopener');
  }

  function renameSelectedRom() {
    var game = state.selectedRom;
    if (!game || !game.rom) return;
    if (!isWritable()) {
      toast(t('web.rom.renameReadonly'), 'warn');
      return;
    }
    var current = game.stem || '';
    var name = window.prompt(t('web.rom.renamePrompt'), current);
    if (name === null) return;
    name = name.trim();
    if (!name || name === current) return;
    apiWrite('/api/rom/rename', { rom: game.rom, name: name })
      .then(function (data) {
        toast(t('web.rom.renamed', { name: (data && data.stem) || name }));
        closeRomDialog();
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.renameFailed'));
      });
  }

  function deleteSelectedRom() {
    var game = state.selectedRom;
    if (!game || !game.rom) return;
    if (!isWritable()) {
      toast(t('web.rom.deleteReadonly'), 'warn');
      return;
    }
    var name = game.stem || game.file || game.rom;
    if (!window.confirm(t('web.rom.deleteConfirm', { name: name }))) return;
    apiWrite('/api/rom/delete?rom=' + encodePath(game.rom), {})
      .then(function () {
        toast(t('web.rom.deleted', { name: name }), 'ok');
        closeRomDialog();
        loadRoms();
      })
      .catch(function (error) {
        showError(error, t('web.rom.deleteFailed'));
      });
  }

  function showRomPanel(name) {
    if (name !== 'appearance') {
      closeFrontAddDialog();
      closeFrontCardDialog();
    }
    var panels = document.querySelectorAll('[data-rom-panel]');
    for (var i = 0; i < panels.length; i += 1) {
      panels[i].hidden = panels[i].getAttribute('data-rom-panel') !== name;
    }
    var tabs = document.querySelectorAll('[data-rom-tab]');
    for (var j = 0; j < tabs.length; j += 1) {
      var active = tabs[j].getAttribute('data-rom-tab') === name;
      tabs[j].classList.toggle('active', active);
      tabs[j].setAttribute('aria-selected', active ? 'true' : 'false');
    }
  }

  function bindRomTabs() {
    var tabs = document.querySelectorAll('[data-rom-tab]');
    for (var i = 0; i < tabs.length; i += 1) {
      tabs[i].addEventListener('click', function () {
        showRomPanel(this.getAttribute('data-rom-tab'));
      });
    }
  }

  // The classic shells stay the default; the 66SLOT mouldings are an opt-in
  // model per game.  `famicom` doubles as "this platform's default shell" so a
  // record without a model still maps to the classic art.
  function romModelOptions(platform) {
    var p = String(platform || '').toUpperCase();
    if (p === 'FC') {
      return [
        { value: 'famicom', label: t('web.rom.modelFamicom') },
        { value: 'nes', label: t('web.rom.modelNes') },
        { value: '66slot', label: t('web.rom.model66slot') },
        { value: '66slot-nes', label: t('web.rom.model66slotNes') }
      ];
    }
    if (p === 'SFC') {
      return [
        { value: 'famicom', label: t('web.rom.modelSfc') },
        { value: '66slot', label: t('web.rom.model66slotSfc') },
        { value: '66slot-snes', label: t('web.rom.model66slotSnes') }
      ];
    }
    if (p === 'GBA' || p === 'GB' || p === 'GBC' || p === 'MD') {
      return [
        { value: 'famicom', label: t('web.rom.modelClassic') },
        { value: '66slot', label: t('web.rom.model66slot') }
      ];
    }
    return [];
  }

  // Front faces are keyed on the physical model, not on the art style: a front
  // drawn for a Famicom shell still fits the 66SLOT one.
  function frontFaceModel(game) {
    if ((game.platform || '') !== 'FC') return 'any';
    var model = String(game.model || '');
    return model === 'nes' || model === '66slot-nes' ? 'nes' : 'famicom';
  }

  function openRomDialog(game) {
    if (!game) return;
    state.selectedRom = game;
    $('romDialogPlatform').textContent = game.platform;
    $('romDialogTitle').textContent = gameName(game) || t('web.rom.detail');
    $('romDialogPlatformText').value = game.platform;
    $('romDialogFile').value = game.file || '';
    $('romDialogPath').value = game.rom || '';
    $('romDialogSize').value = fmtBytes(game.size);
    renderRomSha256(game);
    var platUpper = String(game.platform || '').toUpperCase();
    var isFc = platUpper === 'FC';
    var modelOptions = romModelOptions(game.platform);
    var modelField = $('romModelField');
    if (modelField) modelField.hidden = modelOptions.length === 0;
    var romModelSel = $('romModel');
    if (romModelSel && modelOptions.length) {
      romModelSel.innerHTML = modelOptions.map(function (option) {
        return '<option value="' + option.value + '">' + option.label + '</option>';
      }).join('');
      var wanted = String(game.model || 'famicom');
      var known = modelOptions.some(function (option) { return option.value === wanted; });
      romModelSel.value = known ? wanted : modelOptions[0].value;
    }
    var frontModel = $('frontModel');
    if (frontModel) {
      frontModel.hidden = !isFc;
      frontModel.value = isFc && frontFaceModel(game) === 'nes' ? 'nes' : 'any';
    }
    var frontModelRow = $('frontModelRow');
    if (frontModelRow) frontModelRow.hidden = !isFc;
    loadFronts(game);
    setRomColor(game.color || '#8fd6c4');
    var cheatInput = $('romCheatPath');
    if (cheatInput) cheatInput.value = game.cheat || '';
    var guideInput = $('romGuidePath');
    if (guideInput) guideInput.value = game.guide || '';
    renderRomDialogCover(game);
    renderRomDialogBoxFront(game);
    renderRomAssets(game);
    loadRomAchievements(game);
    applyWritable();
    applyPlayWebGate(isWritable());
    showRomPanel('overview');
    $('romDialog').showModal();
  }

  function closeRomDialog() {
    closeFrontAddDialog();
    closeFrontCardDialog();
    clearRomAchievements();
    clearRomSha256();
    var dialog = $('romDialog');
    if (dialog && dialog.open) dialog.close();
    state.selectedRom = null;
  }

  function openCoverEditor() {
    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.cover.readonly_edit'), 'warn');
      return;
    }
    state.coverGame = game;
    state.coverImage = null;
    state.coverZoom = 1;
    state.coverX = 0;
    state.coverY = 0;
    state.coverPointer = null;
    state.coverBusy = false;
    var canvas = $('coverCanvas');
    canvas.width = game.cover_width || 532;
    canvas.height = game.cover_height || 276;
    canvas.style.backgroundColor = game.color || '#8fd6c4';
    $('coverTargetHint').textContent =
      (game.stem || '') + ' · ' + canvas.width + ' × ' + canvas.height;
    $('coverZoom').value = '1';
    $('coverZoomText').textContent = '100%';
    $('coverEmpty').hidden = !game.has_cover;
    if (game.has_cover) {
      loadCoverImage(romCoverUrl(game));
    } else {
      state.coverImage = null;
      $('coverEmpty').hidden = false;
      drawCover();
    }
    $('coverDialog').showModal();
  }

  function closeCoverEditor() {
    var dialog = $('coverDialog');
    if (dialog && dialog.open) dialog.close();
    state.coverGame = null;
    state.coverImage = null;
    state.coverPointer = null;
  }

  function loadCoverImage(source) {
    var img = new Image();
    img.onload = function () {
      state.coverImage = img;
      state.coverZoom = 1;
      state.coverX = 0;
      state.coverY = 0;
      $('coverEmpty').hidden = true;
      $('coverZoom').value = '1';
      $('coverZoomText').textContent = '100%';
      coverApplyZoomBounds();
      drawCover();
    };
    img.onerror = function () {
      state.coverImage = null;
      $('coverEmpty').hidden = false;
      drawCover();
    };
    img.src = source;
  }

  function loadCoverFile(file) {
    if (!file) return;
    if (file.size > 16 * 1024 * 1024) {
      toast(t('web.cover.too_large'), 'error', 5000);
      return;
    }
    var url = URL.createObjectURL(file);
    var img = new Image();
    img.onload = function () {
      state.coverImage = img;
      state.coverZoom = 1;
      state.coverX = 0;
      state.coverY = 0;
      $('coverEmpty').hidden = true;
      $('coverZoom').value = '1';
      $('coverZoomText').textContent = '100%';
      coverApplyZoomBounds();
      drawCover();
      URL.revokeObjectURL(url);
    };
    img.onerror = function () {
      URL.revokeObjectURL(url);
      toast(t('web.cover.unreadable'), 'error');
    };
    img.src = url;
  }

  /// The scale that fills the canvas (the old baseline), and the one that
  /// fits the whole picture inside it.  The slider is a multiplier of the
  /// fill scale, so fitting is always <= 100%.
  function coverBaseScale() {
    var canvas = $('coverCanvas');
    var img = state.coverImage;
    if (!canvas || !img) return 1;
    return Math.max(canvas.width / img.width, canvas.height / img.height);
  }

  function coverFitZoom() {
    var canvas = $('coverCanvas');
    var img = state.coverImage;
    if (!canvas || !img) return 1;
    return Math.min(canvas.width / img.width, canvas.height / img.height) /
      coverBaseScale();
  }

  /// The slider bottom follows the picture, so it can always reach "整图显示".
  function coverApplyZoomBounds() {
    var zoom = $('coverZoom');
    if (!zoom) return;
    var fit = Math.floor(coverFitZoom() * 100) / 100;
    zoom.min = String(Math.min(1, Math.max(0.05, fit)));
  }

  function fitCover() {
    if (!state.coverImage) return;
    state.coverX = 0;
    state.coverY = 0;
    var zoom = Math.min(1, coverFitZoom());
    state.coverZoom = zoom;
    $('coverZoom').value = String(zoom);
    $('coverZoomText').textContent = Math.round(zoom * 100) + '%';
    drawCover();
  }

  function coverClamp() {
    var canvas = $('coverCanvas');
    var img = state.coverImage;
    if (!img) return;
    var scale =
      Math.max(canvas.width / img.width, canvas.height / img.height) *
      state.coverZoom;
    var maxX = Math.max(0, (img.width * scale - canvas.width) / 2);
    var maxY = Math.max(0, (img.height * scale - canvas.height) / 2);
    state.coverX = Math.max(-maxX, Math.min(maxX, state.coverX));
    state.coverY = Math.max(-maxY, Math.min(maxY, state.coverY));
  }

  function drawCover() {
    var canvas = $('coverCanvas');
    if (!canvas) return;
    var ctx = canvas.getContext('2d');
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    // Keep the uncovered part transparent: the cartridge colour is painted by
    // CSS behind the canvas, and the saved PNG stays transparent so the device
    // shows the shell colour through it too.  Never paint a black matte here.
    if (state.coverGame && state.coverGame.color) {
      canvas.style.backgroundColor = state.coverGame.color;
    }
    var img = state.coverImage;
    if (!img) {
      $('coverEmpty').hidden = false;
      return;
    }
    $('coverEmpty').hidden = true;
    coverClamp();
    var scale =
      Math.max(canvas.width / img.width, canvas.height / img.height) *
      state.coverZoom;
    ctx.save();
    ctx.translate(canvas.width / 2 + state.coverX, canvas.height / 2 + state.coverY);
    ctx.drawImage(
      img,
      (-img.width * scale) / 2,
      (-img.height * scale) / 2,
      img.width * scale,
      img.height * scale
    );
    ctx.restore();
  }

  function setCoverZoom(value) {
    var zoom = $('coverZoom');
    var min = zoom ? Number(zoom.min) || 0.05 : 0.2;
    state.coverZoom = Math.max(Math.min(1, min), Math.min(3, Number(value) || 1));
    $('coverZoom').value = String(state.coverZoom);
    $('coverZoomText').textContent = Math.round(state.coverZoom * 100) + '%';
    drawCover();
  }

  function coverPointerPosition(event) {
    var canvas = $('coverCanvas');
    var rect = canvas.getBoundingClientRect();
    return {
      x: (event.clientX - rect.left) * canvas.width / Math.max(1, rect.width),
      y: (event.clientY - rect.top) * canvas.height / Math.max(1, rect.height)
    };
  }

  function bindCoverPointer() {
    var canvas = $('coverCanvas');
    if (!canvas) return;
    canvas.addEventListener('pointerdown', function (event) {
      if (!state.coverImage) return;
      event.preventDefault();
      canvas.setPointerCapture(event.pointerId);
      state.coverPointer = coverPointerPosition(event);
    });
    canvas.addEventListener('pointermove', function (event) {
      if (!state.coverPointer) return;
      event.preventDefault();
      var point = coverPointerPosition(event);
      state.coverX += point.x - state.coverPointer.x;
      state.coverY += point.y - state.coverPointer.y;
      state.coverPointer = point;
      drawCover();
    });
    var release = function () {
      state.coverPointer = null;
    };
    canvas.addEventListener('pointerup', release);
    canvas.addEventListener('pointercancel', release);
  }

  function saveCover() {
    var game = state.coverGame;
    if (!game || state.coverBusy) return;
    if (!state.coverImage) {
      toast(t('web.cover.select_first'), 'warn');
      return;
    }
    if (!isWritable()) {
      toast(t('web.cover.readonly_save'), 'warn');
      return;
    }
    var canvas = $('coverCanvas');
    var button = $('coverSave');
    state.coverBusy = true;
    if (button) button.disabled = true;
    canvas.toBlob(function (blob) {
      if (!blob) {
        state.coverBusy = false;
        if (button) button.disabled = !isWritable();
        toast(t('web.cover.generate_failed'), 'error');
        return;
      }
      if (blob.size > 8 * 1024 * 1024) {
        state.coverBusy = false;
        if (button) button.disabled = !isWritable();
        toast(t('web.cover.file_too_large'), 'error', 5000);
        return;
      }
      putBinary('/api/rom/cover?rom=' + encodePath(game.rom), blob, 'image/png')
        .then(function () {
          game.has_cover = true;
          game.mtime = Math.floor(Date.now() / 1000);
          renderRomDialogCover(game);
          renderRoms();
          closeCoverEditor();
          toast(t('web.cover.saved'), 'ok');
        })
        .catch(function (error) {
          showError(error, t('web.cover.save_failed'));
        })
        .then(function () {
          state.coverBusy = false;
          if (button) button.disabled = !isWritable();
        });
    }, 'image/png');
  }

  function chooseRomFile() {
    var game = state.selectedRom;
    if (!game) return;
    if (!isWritable()) {
      toast(t('web.rom.readonly_replace'), 'warn');
      return;
    }
    var input = $('romFileInput');
    input.accept = romAccept(game.platform);
    input.value = '';
    input.click();
  }

  // One table for the cart types each shelf takes, so the file picker, the
  // extension check and the empty-library hint cannot disagree about what a
  // platform reads. FC is fceumm's `.nes`; its `.fds` is deliberately absent
  // (the frontend ships no disk-swap keys yet).
  var ROM_EXTENSIONS = {
    GBA: ['gba'],
    GB: ['gb', 'gbc'],
    GBC: ['gb', 'gbc'],
    FC: ['nes'],
    SFC: ['sfc', 'smc', 'fig'],
    MD: ['md', 'gen', 'smd', 'bin'],
    // FBNeo sets are ZIPs; the server flattens a multi-set container on import.
    Arcade: ['zip'],
    NeoGeo: ['zip'],
  };

  function romExtensions(platform) {
    return ROM_EXTENSIONS[platform] || [];
  }

  function romAccept(platform) {
    var exts = romExtensions(platform);
    if (!exts.length) return '';
    var out = [];
    for (var i = 0; i < exts.length; i += 1) out.push('.' + exts[i]);
    return out.join(',');
  }

  function replaceRom(file) {
    var game = state.selectedRom;
    if (!game || !file) return;
    if (file.size > singleUploadCap()) {
      toast(t('web.rom.replace_too_large', { limit: singleUploadLimitText() }), 'error', 5000);
      return;
    }
    var extension = String(file.name || '').split('.').pop().toLowerCase();
    var allowed = romExtensions(game.platform);
    if (allowed.indexOf(extension) < 0) {
      toast(t('web.rom.type_mismatch', { platform: game.platform }), 'error', 5000);
      return;
    }
    if (
      !window.confirm(
        t('web.rom.replace_confirm', {
          file: file.name,
          target: game.file || game.stem
        })
      )
    ) {
      return;
    }
    if (!beginUpload(t('web.upload.replacing'), file.name)) return;
    var button = $('romReplaceRom');
    if (button) {
      button.disabled = true;
      button.textContent = t('web.rom.replacing');
    }
    uploadWithProgress(
      'PUT',
      '/api/rom?rom=' + encodePath(game.rom),
      file,
      'application/octet-stream',
      setUploadProgress
    )
      .then(function (result) {
        game.size = (result && result.size) || file.size;
        game.sha256 = (result && result.sha256) || null;
        $('romDialogSize').value = fmtBytes(game.size);
        renderRomSha256(game);
        loadRomAchievements(game);
        renderRoms();
        toast(t('web.rom.replaced'), 'ok');
      })
      .catch(function (error) {
        showError(error, t('web.rom.replace_failed'));
      })
      .then(function () {
        if (button) {
          button.disabled = !isWritable();
          button.textContent = t('web.rom.replaceRom');
        }
        endUpload();
      });
  }

  function bindRoms() {
    var refresh = $('refreshRoms');
    if (!refresh) return;
    $('refreshRoms').addEventListener('click', function () {
      loadRoms();
    });
    var addGame = $('addGame');
    if (addGame) addGame.addEventListener('click', openAddGame);
    var closeAdd = $('closeAddGame');
    if (closeAdd) closeAdd.addEventListener('click', closeAddGame);
    var addCancel = $('addGameCancel');
    if (addCancel) addCancel.addEventListener('click', closeAddGame);
    var addDialog = $('addGameDialog');
    if (addDialog) {
      addDialog.addEventListener('cancel', function (event) {
        event.preventDefault();
        closeAddGame();
      });
    }
    var addPlatform = $('addGamePlatform');
    if (addPlatform) addPlatform.addEventListener('change', syncAddGamePlatform);
    var addPick = $('addGamePick');
    if (addPick) {
      addPick.addEventListener('click', function () {
        var input = $('addGameFile');
        if (input) {
          input.value = '';
          input.click();
        }
      });
    }
    var addFile = $('addGameFile');
    if (addFile) {
      addFile.addEventListener('change', function () {
        var files = this.files ? Array.prototype.slice.call(this.files) : [];
        this.value = '';
        pickAddGameFiles(files);
      });
    }
    var addSubmit = $('addGameSubmit');
    if (addSubmit) addSubmit.addEventListener('click', submitAddGame);
    var collectionImport = $('collectionImport');
    if (collectionImport) {
      // 一个按钮两件事：先问「文件夹还是 ZIP」，选完之后 1 个走单包装导入、
      // 多个自动进批量流程（见 collectionImportFile 的 change）。
      collectionImport.addEventListener('click', openBatchImportPick);
    }
    var collectionImportFile = $('collectionImportFile');
    if (collectionImportFile) {
      collectionImportFile.addEventListener('change', function () {
        var files = this.files ? Array.prototype.slice.call(this.files) : [];
        this.value = '';
        // 一个就是普通的单包导入（走列表下方的进度条）；多选直接交给批量导入，
        // 逐个上传、逐个导入，每个文件都有自己的结果。
        if (files.length > 1) {
          startBatchImport(files);
        } else {
          uploadCollection(files[0]);
        }
      });
    }
    var collectionCancel = $('collectionCancel');
    if (collectionCancel) {
      collectionCancel.addEventListener('click', cancelCollection);
    }
    $('romSearch').addEventListener('input', function () {
      state.romQuery = this.value;
      renderRoms();
    });
    $('romFilters').addEventListener('click', function (event) {
      var button = event.target.closest('[data-platform]');
      if (!button) return;
      state.romFilter = button.getAttribute('data-platform') || '';
      renderRoms();
    });
    $('romList').addEventListener('click', function (event) {
      var card = event.target.closest('[data-rom-index]');
      if (!card) return;
      var index = Number(card.getAttribute('data-rom-index'));
      if (index >= 0 && state.roms && state.roms[index]) openRomDialog(state.roms[index]);
    });
    $('closeRomDialog').addEventListener('click', closeRomDialog);
    $('romDialog').addEventListener('close', function () {
      closeFrontAddDialog();
      closeFrontCardDialog();
      clearRomAchievements();
      clearRomSha256();
      state.selectedRom = null;
    });
    var romColor = $('romColor');
    if (romColor) {
      romColor.addEventListener('input', function () {
        setRomColor(this.value);
      });
    }
    var romColorHex = $('romColorHex');
    if (romColorHex) {
      romColorHex.addEventListener('input', function () {
        var hex = normalizeRomColor(this.value);
        if (hex) setRomColor(hex);
      });
    }
    var romColorRandom = $('romColorRandom');
    if (romColorRandom) {
      romColorRandom.addEventListener('click', function () {
        setRomColor(randomRomColor());
      });
    }
    var romColorSave = $('romColorSave');
    if (romColorSave) {
      romColorSave.addEventListener('click', saveRomColor);
    }
    var romModelSave = $('romModelSave');
    if (romModelSave) {
      romModelSave.addEventListener('click', saveRomModel);
    }
    var frontAdd = $('frontAdd');
    if (frontAdd) {
      frontAdd.addEventListener('click', function () {
        var input = $('frontFile');
        if (input) {
          input.value = '';
          input.click();
        }
      });
    }
    var frontQuickCover = $('frontQuickCover');
    if (frontQuickCover) {
      frontQuickCover.addEventListener('click', function () {
        if (state.selectedRom) frontQuickAddCover(state.selectedRom);
      });
    }
    var frontQuickUpload = $('frontQuickUpload');
    if (frontQuickUpload) {
      frontQuickUpload.addEventListener('click', function () {
        var input = $('frontQuickImage');
        if (input) {
          input.value = '';
          input.click();
        }
      });
    }
    var frontQuickImageInput = $('frontQuickImage');
    if (frontQuickImageInput) {
      frontQuickImageInput.addEventListener('change', function () {
        var files = frontQuickImageInput.files ? Array.prototype.slice.call(frontQuickImageInput.files) : [];
        frontQuickImageInput.value = '';
        if (state.selectedRom && files.length) frontQuickAddFiles(state.selectedRom, [files[0]]);
      });
    }
    var frontQuickBatch = $('frontQuickBatch');
    if (frontQuickBatch) {
      frontQuickBatch.addEventListener('click', function () {
        var input = $('frontQuickFile');
        if (input) {
          input.value = '';
          input.click();
        }
      });
    }
    var frontAddMore = $('frontAddMore');
    if (frontAddMore) frontAddMore.addEventListener('click', openFrontAddDialog);
    var frontAddClose = $('frontAddClose');
    if (frontAddClose) frontAddClose.addEventListener('click', closeFrontAddDialog);
    var frontAddDialog = $('frontAddDialog');
    if (frontAddDialog) {
      frontAddDialog.addEventListener('click', function (event) {
        if (event.target === frontAddDialog) closeFrontAddDialog();
      });
      frontAddDialog.querySelectorAll('.front-add-row').forEach(function (row) {
        row.addEventListener('click', function () {
          window.setTimeout(closeFrontAddDialog, 0);
        });
      });
    }
    var frontCardClose = $('frontCardClose');
    if (frontCardClose) frontCardClose.addEventListener('click', closeFrontCardDialog);
    var frontCardDialog = $('frontCardDialog');
    if (frontCardDialog) {
      frontCardDialog.addEventListener('click', function (event) {
        if (event.target === frontCardDialog) closeFrontCardDialog();
      });
    }
    ['frontCardCopy', 'frontCardExport', 'frontCardDelete'].forEach(function (id) {
      var button = $(id);
      if (button) {
        button.addEventListener('click', function () {
          runFrontCardAction(id === 'frontCardCopy' ? 'copy' : id === 'frontCardExport' ? 'export' : 'delete');
        });
      }
    });
    var frontQuickFit = $('frontQuickFit');
    if (frontQuickFit) {
      frontQuickFit.addEventListener('change', function () {
        if (state.selectedRom) frontQuickRefreshPreview(state.selectedRom);
      });
    }
    var frontQuickFile = $('frontQuickFile');
    if (frontQuickFile) {
      frontQuickFile.addEventListener('change', function () {
        var files = frontQuickFile.files ? Array.prototype.slice.call(frontQuickFile.files) : [];
        frontQuickFile.value = '';
        if (state.selectedRom && files.length) frontQuickAddFiles(state.selectedRom, files);
      });
    }
    var frontNew = $('frontNew');
    if (frontNew) {
      frontNew.addEventListener('click', function () {
        if (state.selectedRom) openFrontEditor(state.selectedRom, null);
      });
    }
    var frontImport = $('frontImport');
    if (frontImport) {
      frontImport.addEventListener('click', function () {
        var input = $('frontImportFile');
        if (input) { input.value = ''; input.click(); }
      });
    }
    var frontImportFile = $('frontImportFile');
    if (frontImportFile) {
      frontImportFile.addEventListener('change', function () {
        if (state.selectedRom) importFront(state.selectedRom, frontImportFile.files[0]);
      });
    }
    var frontFile = $('frontFile');
    if (frontFile) {
      frontFile.addEventListener('change', function () {
        if (state.selectedRom) uploadFront(state.selectedRom);
      });
    }
    var romCheatSave = $('romCheatSave');
    if (romCheatSave) romCheatSave.addEventListener('click', saveRomCheat);
    var romCheatUpload = $('romCheatUpload');
    if (romCheatUpload) {
      romCheatUpload.addEventListener('click', function () {
        var input = $('romCheatFile');
        if (input) {
          input.value = '';
          input.click();
        }
      });
    }
    var romCheatFile = $('romCheatFile');
    if (romCheatFile) romCheatFile.addEventListener('change', uploadRomCheat);
    var romCopySha256 = $('romCopySha256');
    if (romCopySha256) romCopySha256.addEventListener('click', copyRomSha256);
    var romGuideSave = $('romGuideSave');
    if (romGuideSave) romGuideSave.addEventListener('click', saveRomGuide);
    var romGuidePick = $('romGuidePick');
    if (romGuidePick) {
      romGuidePick.addEventListener('click', function () {
        $('romGuideInput').click();
      });
    }
    var romGuideInput = $('romGuideInput');
    if (romGuideInput) romGuideInput.addEventListener('change', uploadRomGuide);
    $('romReplaceCover').addEventListener('click', openCoverEditor);
    var boxFrontPick = $('romBoxFrontPick');
    if (boxFrontPick) {
      boxFrontPick.addEventListener('click', function () {
        var game = state.selectedRom;
        if (!game) return;
        if (!isWritable()) {
          toast(t('web.rom.boxFrontReadonly'), 'warn');
          return;
        }
        if (state.boxFrontBusyRom === game.rom) return;
        var input = $('romBoxFrontInput');
        if (input) {
          input.value = '';
          input.click();
        }
      });
    }
    var boxFrontInput = $('romBoxFrontInput');
    if (boxFrontInput) {
      boxFrontInput.addEventListener('change', function () {
        var file = this.files && this.files[0] ? this.files[0] : null;
        this.value = '';
        var game = state.selectedRom;
        if (game && file) uploadBoxFront(game, file);
      });
    }
    var boxFrontRemove = $('romBoxFrontRemove');
    if (boxFrontRemove) boxFrontRemove.addEventListener('click', removeBoxFront);
    $('romReplaceRom').addEventListener('click', chooseRomFile);
    var rename = $('romRename');
    if (rename) rename.addEventListener('click', renameSelectedRom);
    var remove = $('romDelete');
    if (remove) remove.addEventListener('click', deleteSelectedRom);
    var playWeb = $('romPlayWeb');
    if (playWeb) playWeb.addEventListener('click', playInBrowser);
    var romExport = $('romExport');
    if (romExport) {
      romExport.addEventListener('click', function () {
        var game = state.selectedRom;
        if (!game) return;
        closeRomDialog();
        startCollectionExport(game.rom);
      });
    }
    $('romFileInput').addEventListener('change', function () {
      var file = this.files && this.files[0] ? this.files[0] : null;
      this.value = '';
      if (file) replaceRom(file);
    });
    $('closeCoverDialog').addEventListener('click', closeCoverEditor);
    $('coverCancel').addEventListener('click', closeCoverEditor);
    $('coverPick').addEventListener('click', function () {
      var input = $('coverFileInput');
      input.value = '';
      input.click();
    });
    $('coverFileInput').addEventListener('change', function () {
      var file = this.files && this.files[0] ? this.files[0] : null;
      this.value = '';
      if (file) loadCoverFile(file);
    });
    $('coverZoom').addEventListener('input', function () {
      setCoverZoom(this.value);
    });
    $('coverReset').addEventListener('click', function () {
      state.coverZoom = 1;
      state.coverX = 0;
      state.coverY = 0;
      $('coverZoom').value = '1';
      $('coverZoomText').textContent = '100%';
      drawCover();
    });
    var coverFit = $('coverFit');
    if (coverFit) coverFit.addEventListener('click', fitCover);
    var introPick = $('romIntroPick');
    if (introPick) {
      introPick.addEventListener('click', function () {
        $('romIntroInput').click();
      });
    }
    var videoPick = $('romVideoPick');
    if (videoPick) {
      videoPick.addEventListener('click', function () {
        $('romVideoInput').click();
      });
    }
    var introInput = $('romIntroInput');
    if (introInput) {
      introInput.addEventListener('change', function () {
        uploadRomAsset('intro');
      });
    }
    var videoInput = $('romVideoInput');
    if (videoInput) {
      videoInput.addEventListener('change', function () {
        uploadRomAsset('video');
      });
    }

    $('coverSave').addEventListener('click', saveCover);
    bindCoverPointer();
  }

  // ---------------------------------------------------------------- 存档页

  function loadSaves() {
    return api('/api/saves')
      .then(function (data) {
        state.saves = data;
        renderSaves();
      })
      .catch(function (error) {
        detachListMore(state.savesView);
        state.savesView = null;
        $('savesList').innerHTML =
          '<div class="empty">' + esc(t('web.error.saves_retry')) + '</div>';
        $('savesSummary').textContent = t('web.overview.read_failed');
        showError(error, t('web.error.saves_read'));
      });
  }

  // ---------------------------------------------------------------- 文件页

  var FILE_IMAGE_EXT = { png: 1, jpg: 1, jpeg: 1, gif: 1, webp: 1, bmp: 1, svg: 1 };
  var FILE_TEXT_EXT = {
    txt: 1, md: 1, log: 1, json: 1, lua: 1, ini: 1, toml: 1, cfg: 1,
    csv: 1, xml: 1, yml: 1, yaml: 1, js: 1, css: 1, html: 1
  };

  function fileExt(entry) {
    return (entry && entry.ext ? String(entry.ext) : '').toLowerCase();
  }

  function fileIsImage(entry) {
    return !!(entry && !entry.is_dir && FILE_IMAGE_EXT[fileExt(entry)]);
  }

  function fileIsText(entry) {
    return !!(entry && !entry.is_dir && FILE_TEXT_EXT[fileExt(entry)]);
  }

  function fileDownloadUrl(path) {
    return '/api/files/download?path=' + encodePath(path);
  }

  function findFileEntry(path) {
    var entries = state.files && state.files.entries ? state.files.entries : [];
    for (var index = 0; index < entries.length; index += 1) {
      if (entries[index].path === path) return entries[index];
    }
    return null;
  }

  function loadFiles(path) {
    var prevPath = state.files ? (state.files.path || '') : '';
    var target = path === undefined ? prevPath : path;
    return api('/api/files?path=' + encodePath(target || ''))
      .then(function (data) {
        var nextPath = (data && data.path) || '';
        if (nextPath !== prevPath) {
          state.fileSelected = {};
          state.fileLastSelected = null;
        } else {
          var existing = {};
          var entries = (data && data.entries) || [];
          for (var i = 0; i < entries.length; i += 1) existing[entries[i].path] = true;
          var kept = {};
          Object.keys(state.fileSelected || {}).forEach(function (k) {
            if (existing[k]) kept[k] = true;
          });
          state.fileSelected = kept;
        }
        state.files = data;
        renderFiles();
      })
      .catch(function (error) {
        var list = $('fileList');
        if (list) {
          list.innerHTML =
            '<tr><td colspan="5" class="empty">' + esc(t('web.error.files_retry')) + '</td></tr>';
        }
        if ($('fileSummary')) $('fileSummary').textContent = t('web.overview.read_failed');
        showError(error, t('web.error.files_read'));
      });
  }

  function renderFileBreadcrumb() {
    var path = state.files && state.files.path ? state.files.path : '';
    var html =
      '<button class="file-crumb" type="button" data-file-path="">' +
      esc(t('web.files.card')) +
      '</button>';
    var parts = path ? path.split('/') : [];
    var accumulated = '';
    for (var index = 0; index < parts.length; index += 1) {
      accumulated = accumulated ? accumulated + '/' + parts[index] : parts[index];
      html += '<span class="file-crumb-sep">/</span>';
      html +=
        '<button class="file-crumb" type="button" data-file-path="' +
        esc(accumulated) +
        '">' +
        esc(parts[index]) +
        '</button>';
    }
    $('fileBreadcrumb').innerHTML = html;
  }

  function fileEntryMatches(entry) {
    var needle = (state.filesQuery || '').trim().toLowerCase();
    if (!needle) return true;
    return String(entry.name || '').toLowerCase().indexOf(needle) >= 0;
  }

  function sortedFileEntries(entries) {
    var sort = state.filesSort;
    entries.sort(function (left, right) {
      if (left.is_dir !== right.is_dir) return left.is_dir ? -1 : 1;
      if (sort === 'size') return (Number(right.size) || 0) - (Number(left.size) || 0);
      if (sort === 'modified') {
        return (Number(right.modified) || 0) - (Number(left.modified) || 0);
      }
      return String(left.name || '').localeCompare(String(right.name || ''), undefined, {
        numeric: true,
        sensitivity: 'base'
      });
    });
    return entries;
  }

  function renderFiles() {
    var data = state.files;
    if (!data) return;
    renderFileBreadcrumb();
    var all = data.entries || [];
    var entries = sortedFileEntries(all.filter(fileEntryMatches));
    var filtered = entries.length !== all.length;
    $('fileUp').disabled = data.parent === null || data.parent === undefined;
    if (filtered) {
      $('fileSummary').textContent = t('web.files.summary_filtered', {
        shown: entries.length,
        total: all.length,
        path: data.path || t('web.files.root')
      });
    } else {
      $('fileSummary').textContent = t('web.files.summary', {
        count: all.length,
        path: data.path || t('web.files.root')
      });
    }
    $('fileNotice').hidden = !data.truncated;
    $('fileNotice').textContent = data.truncated
      ? t('web.files.too_many', { count: data.max_entries || all.length })
      : '';
    var root = $('fileList');
    if (!entries.length) {
      var emptyText = all.length
        ? t('web.files.none_match')
        : t('web.files.empty');
      root.innerHTML =
        '<tr><td colspan="5" class="empty">' + esc(emptyText) + '</td></tr>';
      syncFileBatchBar(entries);
      applyWritable();
      return;
    }
    var html = '';
    for (var index = 0; index < entries.length; index += 1) {
      var entry = entries[index];
      var size = entry.is_dir ? esc(t('web.files.folder')) : fmtBytes(entry.size);
      var previewable = entry.is_dir || fileIsImage(entry) || fileIsText(entry);
      var actions = '';
      // One visible primary action plus the "more" sheet: the rename / move /
      // delete buttons no longer crowd every row.
      if (entry.is_dir) {
        actions +=
          '<button class="btn ghost small" type="button" data-file-open="' +
          esc(entry.path) +
          '">' + esc(t('web.files.open')) + '</button>';
      } else if (previewable) {
        actions +=
          '<button class="btn ghost small" type="button" data-file-open="' +
          esc(entry.path) +
          '">' + esc(t('web.files.preview_download')) + '</button>';
      } else {
        actions +=
          '<button class="btn ghost small" type="button" data-file-download="' +
          esc(entry.path) +
          '">' + esc(t('web.files.download')) + '</button>';
      }
      actions +=
        '<button class="btn ghost small file-more" type="button" data-file-menu="' +
        esc(entry.path) +
        '" title="' + esc(t('web.files.more')) + '" aria-label="' + esc(t('web.files.more')) +
        '">⋯</button>';
      var checked = !!(state.fileSelected && state.fileSelected[entry.path]);
      var rowClass = (entry.is_dir ? 'is-dir' : '') + (checked ? ' is-selected' : '');
      html +=
        '<tr class="' +
        rowClass.trim() +
        '" data-file-row="' +
        esc(entry.path) +
        '">' +
        '<td class="file-check-col"><input class="file-check" type="checkbox" data-file-select="' +
        esc(entry.path) +
        '"' +
        (checked ? ' checked' : '') +
        ' aria-label="' +
        esc(t('web.files.selectItem', { name: entry.name })) +
        '"></td>' +
        '<td><button class="file-open" type="button" data-file-open="' +
        esc(entry.path) +
        '"><span class="file-icon">' +
        (entry.is_dir ? '📁' : '📄') +
        '</span>' +
        esc(entry.name) +
        '</button></td>' +
        '<td class="mono small">' +
        size +
        '</td>' +
        '<td class="muted small">' +
        (entry.modified ? fmtTime(entry.modified) : '—') +
        '</td>' +
        '<td><div class="file-actions">' +
        actions +
        '</div></td>' +
        '</tr>';
    }
    root.innerHTML = html;
    syncFileBatchBar(entries);
    applyWritable();
  }

  function visibleFileEntries() {
    var all = (state.files && state.files.entries) || [];
    return sortedFileEntries(all.filter(fileEntryMatches));
  }

  function selectedFileEntries() {
    var all = (state.files && state.files.entries) || [];
    var selected = state.fileSelected || {};
    var result = [];
    for (var i = 0; i < all.length; i += 1) {
      if (selected[all[i].path]) result.push(all[i]);
    }
    return result;
  }

  function syncFileBatchBar(visible) {
    var entries = visible || visibleFileEntries();
    var selected = selectedFileEntries();
    var bar = $('fileBatchBar');
    if (bar) bar.hidden = selected.length === 0;
    var countEl = $('fileBatchCount');
    if (countEl) countEl.textContent = t('web.files.selectedCount', { count: selected.length });
    var dlBtn = $('fileBatchDownload');
    if (dlBtn) {
      var hasFile = selected.some(function (e) { return !e.is_dir; });
      dlBtn.disabled = !hasFile || state.filesBusy;
    }
    var selectAll = $('fileSelectAll');
    if (selectAll) {
      var visibleSelected = 0;
      for (var i = 0; i < entries.length; i += 1) {
        if (state.fileSelected && state.fileSelected[entries[i].path]) visibleSelected += 1;
      }
      selectAll.disabled = entries.length === 0;
      selectAll.checked = entries.length > 0 && visibleSelected === entries.length;
      selectAll.indeterminate = visibleSelected > 0 && visibleSelected < entries.length;
    }
  }

  function clearFileSelection() {
    state.fileSelected = {};
    state.fileLastSelected = null;
    renderFiles();
  }

  function toggleFileSelection(path, checked, shiftKey) {
    if (!state.fileSelected) state.fileSelected = {};
    var entries = visibleFileEntries();
    if (shiftKey && state.fileLastSelected && state.fileLastSelected !== path) {
      var start = -1;
      var end = -1;
      for (var i = 0; i < entries.length; i += 1) {
        if (entries[i].path === state.fileLastSelected) start = i;
        if (entries[i].path === path) end = i;
      }
      if (start >= 0 && end >= 0) {
        var lo = Math.min(start, end);
        var hi = Math.max(start, end);
        for (var j = lo; j <= hi; j += 1) {
          if (checked) state.fileSelected[entries[j].path] = true;
          else delete state.fileSelected[entries[j].path];
        }
        state.fileLastSelected = path;
        renderFiles();
        return;
      }
    }
    if (checked) state.fileSelected[path] = true;
    else delete state.fileSelected[path];
    state.fileLastSelected = path;
    var row = $('fileList') && $('fileList').querySelector('tr[data-file-row="' + CSS.escape(path) + '"]');
    if (row) row.classList.toggle('is-selected', !!checked);
    syncFileBatchBar(entries);
  }

  function toggleSelectAllFiles(checked) {
    if (!state.fileSelected) state.fileSelected = {};
    var entries = visibleFileEntries();
    for (var i = 0; i < entries.length; i += 1) {
      if (checked) state.fileSelected[entries[i].path] = true;
      else delete state.fileSelected[entries[i].path];
    }
    state.fileLastSelected = null;
    renderFiles();
  }

  function downloadBrowserFile(path) {
    var link = document.createElement('a');
    link.href = fileDownloadUrl(path);
    link.download = path.split('/').pop() || 'file';
    document.body.appendChild(link);
    link.click();
    link.remove();
  }

  /// Copy the entry path for pasting into a mod config or a terminal.  The
  /// page runs on plain HTTP, so `navigator.clipboard` is often unavailable and
  /// the textarea fallback is the normal path on the handheld LAN.
  function copyPlainText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      return navigator.clipboard.writeText(text);
    }
    return new Promise(function (resolve, reject) {
      var area = document.createElement('textarea');
      area.value = text;
      area.setAttribute('readonly', 'readonly');
      area.style.position = 'fixed';
      area.style.left = '-9999px';
      document.body.appendChild(area);
      area.select();
      try {
        if (document.execCommand('copy')) resolve();
        else reject(new Error('copy failed'));
      } catch (error) {
        reject(error);
      } finally {
        document.body.removeChild(area);
      }
    });
  }

  function closeFilePreview() {
    var dialog = $('filePreviewDialog');
    if (dialog && dialog.open) dialog.close();
  }

  function openFilePreview(entry) {
    if (!entry || entry.is_dir) return;
    var dialog = $('filePreviewDialog');
    if (!dialog) return;
    $('filePreviewTitle').textContent = entry.name || t('web.files.preview_title');
    $('filePreviewMeta').textContent =
      entry.path + ' · ' + fmtBytes(entry.size) + ' · ' + (entry.modified ? fmtTime(entry.modified) : '—');
    $('filePreviewDownload').href = fileDownloadUrl(entry.path);
    $('filePreviewDownload').setAttribute('download', entry.name || 'file');
    var image = $('filePreviewImage');
    var text = $('filePreviewText');
    image.hidden = true;
    image.removeAttribute('src');
    text.hidden = true;
    text.textContent = '';
    if (fileIsImage(entry)) {
      image.hidden = false;
      image.alt = entry.name || '';
      image.src = cacheBust('/api/files/view?path=' + encodePath(entry.path));
    } else {
      text.hidden = false;
      text.textContent = t('web.common.reading');
      api('/api/files/text?path=' + encodePath(entry.path))
        .then(function (data) {
          text.textContent = data.binary
            ? t('web.files.binary')
            : data.content || '';
        })
        .catch(function (error) {
          text.textContent = t('web.files.preview_failed', {
            message: error.message || t('web.error.unknown')
          });
        });
    }
    if (!dialog.open) {
      if (dialog.showModal) dialog.showModal();
      else dialog.setAttribute('open', 'open');
    }
  }

  function openBrowserFile(path) {
    var entry = findFileEntry(path);
    if (!entry) {
      loadFiles(path);
      return;
    }
    if (entry.is_dir) {
      loadFiles(entry.path);
    } else if (fileIsImage(entry) || fileIsText(entry)) {
      openFilePreview(entry);
    } else {
      downloadBrowserFile(entry.path);
    }
  }

  function renameBrowserFile(path) {
    var entry = findFileEntry(path);
    if (!entry) return;
    var name = window.prompt(t('web.files.rename_prompt'), entry.name || '');
    if (!name || name === entry.name) return;
    apiWrite('/api/files/rename', { path: entry.path, name: name })
      .then(function () {
        toast(t('web.files.renamed'), 'ok');
        loadFiles();
      })
      .catch(function (error) {
        showError(error, t('web.error.rename_failed'));
      });
  }

  function moveSourceParent(path) {
    var parts = String(path || '').split('/');
    parts.pop();
    return parts.join('/');
  }

  /// A move to the current folder is a no-op, and a folder cannot move into
  /// itself; both would be rejected by the API, so disable the button first.
  function moveIsInvalid() {
    var move = state.fileMove;
    if (!move) return true;
    var items = move.items && move.items.length
      ? move.items
      : [{ path: move.path, isDir: move.isDir }];
    for (var i = 0; i < items.length; i += 1) {
      var item = items[i];
      if (move.dir === moveSourceParent(item.path)) return true;
      if (item.isDir && (move.dir === item.path || move.dir.indexOf(item.path + '/') === 0)) {
        return true;
      }
    }
    return false;
  }

  function renderMoveBreadcrumb(path) {
    var html =
      '<button class="file-crumb" type="button" data-move-path="">' +
      esc(t('web.files.card')) +
      '</button>';
    var parts = path ? path.split('/') : [];
    var accumulated = '';
    for (var index = 0; index < parts.length; index += 1) {
      accumulated = accumulated ? accumulated + '/' + parts[index] : parts[index];
      html += '<span class="file-crumb-sep">/</span>';
      html +=
        '<button class="file-crumb" type="button" data-move-path="' +
        esc(accumulated) +
        '">' +
        esc(parts[index]) +
        '</button>';
    }
    $('fileMoveBreadcrumb').innerHTML = html;
  }

  function renderMoveList(data) {
    var move = state.fileMove;
    if (!move) return;
    var dirs = (data.entries || []).filter(function (entry) {
      return entry.is_dir;
    });
    var list = $('fileMoveList');
    if (!dirs.length) {
      list.innerHTML =
        '<tr><td colspan="2" class="empty">' + esc(t('web.files.moveEmpty')) + '</td></tr>';
    } else {
      list.innerHTML = dirs
        .map(function (entry) {
          return (
            '<tr><td><button class="file-open" type="button" data-move-enter="' +
            esc(entry.path) +
            '"><span class="file-icon">📁</span>' +
            esc(entry.name) +
            '</button></td>' +
            '<td><div class="file-actions"><button class="btn ghost small" type="button" data-move-enter="' +
            esc(entry.path) +
            '">' +
            esc(t('web.files.open')) +
            '</button></div></td></tr>'
          );
        })
        .join('');
    }
    $('fileMoveUp').disabled = data.parent === null || data.parent === undefined;
    $('fileMoveNewFolder').disabled = !isWritable();
    $('fileMoveSummary').textContent = t('web.files.moveTarget', {
      path: data.path || t('web.files.root')
    });
    var invalid = moveIsInvalid();
    $('fileMoveConfirm').disabled = invalid || !isWritable();
    $('fileMoveHint').textContent = invalid ? t('web.files.moveInvalid') : '';
  }

  function loadMoveDir(path) {
    var move = state.fileMove;
    if (!move) return;
    move.dir = path || '';
    $('fileMoveList').innerHTML =
      '<tr><td colspan="2" class="empty">' + esc(t('web.common.reading')) + '</td></tr>';
    api('/api/files?path=' + encodePath(move.dir))
      .then(function (data) {
        if (state.fileMove !== move) return;
        move.dir = (data && data.path) || '';
        move.parent = data ? data.parent : null;
        renderMoveBreadcrumb(move.dir);
        renderMoveList(data || {});
      })
      .catch(function (error) {
        if (state.fileMove !== move) return;
        $('fileMoveList').innerHTML =
          '<tr><td colspan="2" class="empty">' + esc(t('web.error.files_retry')) + '</td></tr>';
        showError(error, t('web.error.files_read'));
      });
  }

  function openMoveDialog(path) {
    var entry = findFileEntry(path);
    if (!entry) return;
    if (!isWritable()) {
      toast(t('web.files.readonly_move'), 'warn');
      return;
    }
    state.fileMove = {
      path: entry.path,
      name: entry.name,
      isDir: !!entry.is_dir,
      dir: '',
      parent: null
    };
    $('fileMoveSource').textContent = t('web.files.moveSource', { name: entry.name });
    $('fileMoveHint').textContent = '';
    $('fileMoveConfirm').disabled = true;
    var dialog = $('fileMoveDialog');
    if (dialog && !dialog.open) dialog.showModal();
    loadMoveDir((state.files && state.files.path) || '');
  }

  function closeMoveDialog() {
    var dialog = $('fileMoveDialog');
    if (dialog && dialog.open) dialog.close();
    state.fileMove = null;
  }

  function openBatchMoveDialog() {
    var items = selectedFileEntries();
    if (!items.length) return;
    if (!isWritable()) {
      toast(t('web.files.readonly_move'), 'warn');
      return;
    }
    state.fileMove = {
      path: items[0].path,
      name: items[0].name,
      isDir: !!items[0].is_dir,
      items: items.map(function (e) { return { path: e.path, name: e.name, isDir: !!e.is_dir }; }),
      dir: '',
      parent: null
    };
    $('fileMoveSource').textContent = items.length === 1
      ? t('web.files.moveSource', { name: items[0].name })
      : t('web.files.batchMoveSource', { count: items.length });
    $('fileMoveHint').textContent = '';
    $('fileMoveConfirm').disabled = true;
    var dialog = $('fileMoveDialog');
    if (dialog && !dialog.open) dialog.showModal();
    loadMoveDir((state.files && state.files.path) || '');
  }

  function confirmMove() {
    var move = state.fileMove;
    if (!move || moveIsInvalid()) return;
    if (!isWritable()) {
      toast(t('web.files.readonly_move'), 'warn');
      return;
    }
    var button = $('fileMoveConfirm');
    if (button) button.disabled = true;
    var items = move.items && move.items.length
      ? move.items
      : [{ path: move.path, name: move.name, isDir: move.isDir }];
    if (items.length === 1) {
      apiWrite('/api/files/move', { path: items[0].path, dest: move.dir })
        .then(function () {
          if (state.fileSelected) delete state.fileSelected[items[0].path];
          toast(t('web.files.moved'), 'ok');
          closeMoveDialog();
          loadFiles();
        })
        .catch(function (error) {
          showError(error, t('web.error.move_failed'));
          if (button) button.disabled = moveIsInvalid() || !isWritable();
        });
      return;
    }
    state.filesBusy = true;
    applyWritable();
    var done = 0;
    var failed = 0;
    var lastError = null;
    var chain = Promise.resolve();
    items.forEach(function (item) {
      chain = chain.then(function () {
        return apiWrite('/api/files/move', { path: item.path, dest: move.dir })
          .then(function () {
            done += 1;
            if (state.fileSelected) delete state.fileSelected[item.path];
          })
          .catch(function (err) {
            failed += 1;
            lastError = err;
          });
      });
    });
    chain.then(function () {
      state.filesBusy = false;
      closeMoveDialog();
      if (failed === 0) {
        toast(t('web.files.batchMoved', { count: done }), 'ok');
      } else if (done > 0) {
        toast(t('web.files.batchMovePartial', { done: done, total: items.length, failed: failed }), 'warn');
      } else {
        showError(lastError, t('web.error.move_failed'));
      }
      loadFiles();
    });
  }

  function openFileAction(path) {
    var entry = findFileEntry(path);
    if (!entry) return;
    state.fileAction = entry;
    var isDir = !!entry.is_dir;
    var previewable = !isDir && (fileIsImage(entry) || fileIsText(entry));
    $('fileActionSource').textContent = entry.path;
    $('fileActionOpen').hidden = !isDir;
    $('fileActionPreview').hidden = !previewable;
    $('fileActionDownload').hidden = isDir;
    var dialog = $('fileActionDialog');
    if (dialog && !dialog.open) dialog.showModal();
  }

  function closeFileAction() {
    var dialog = $('fileActionDialog');
    if (dialog && dialog.open) dialog.close();
    state.fileAction = null;
  }

  function runFileAction(action) {
    var entry = state.fileAction;
    if (!entry || !action) return;
    var path = entry.path;
    closeFileAction();
    if (action === 'open') openBrowserFile(path);
    else if (action === 'preview') openFilePreview(entry);
    else if (action === 'download') downloadBrowserFile(path);
    else if (action === 'copy') {
      copyPlainText(path)
        .then(function () {
          toast(t('web.files.copiedPath', { path: path }), 'ok');
        })
        .catch(function () {
          toast(t('web.files.copyFailed'), 'warn');
        });
    } else if (action === 'rename') renameBrowserFile(path);
    else if (action === 'move') moveBrowserFile(path);
    else if (action === 'delete') deleteBrowserFile(path);
  }

  function createMoveFolder() {
    var move = state.fileMove;
    if (!move) return;
    if (!isWritable()) {
      toast(t('web.files.readonly_mkdir'), 'warn');
      return;
    }
    var name = window.prompt(t('web.files.mkdir_prompt'));
    if (!name) return;
    apiWrite('/api/files/mkdir', { path: move.dir || '', name: name })
      .then(function () {
        return loadMoveDir(move.dir);
      })
      .catch(function (error) {
        showError(error, t('web.error.mkdir_failed'));
      });
  }

  function moveBrowserFile(path) {
    openMoveDialog(path);
  }

  function deleteBrowserFile(path) {
    var entry = findFileEntry(path);
    if (!entry) return;
    var message = entry.is_dir
      ? t('web.files.delete_confirm_dir', { name: entry.name })
      : t('web.files.delete_confirm', { name: entry.name });
    if (!window.confirm(message)) return;
    apiWrite('/api/files/delete', { path: entry.path, recursive: !!entry.is_dir })
      .then(function () {
        toast(t('web.files.deleted'), 'ok');
        loadFiles();
      })
      .catch(function (error) {
        showError(error, t('web.error.delete_failed'));
      });
  }

  function downloadSelectedFiles() {
    var files = selectedFileEntries().filter(function (e) { return !e.is_dir; });
    if (!files.length) {
      toast(t('web.files.batchDownloadNone'), 'warn');
      return;
    }
    files.forEach(function (entry, idx) {
      window.setTimeout(function () {
        downloadBrowserFile(entry.path);
      }, idx * 180);
    });
  }

  function copySelectedFilePaths() {
    var items = selectedFileEntries();
    if (!items.length) return;
    var text = items.map(function (e) { return e.path; }).join('\n');
    copyPlainText(text)
      .then(function () {
        toast(t('web.files.batchCopied', { count: items.length }), 'ok');
      })
      .catch(function () {
        toast(t('web.files.copyFailed'), 'warn');
      });
  }

  function deleteSelectedFiles() {
    var items = selectedFileEntries();
    if (!items.length) return;
    if (!isWritable()) {
      toast(t('web.files.readonly_delete'), 'warn');
      return;
    }
    var hasDir = items.some(function (e) { return !!e.is_dir; });
    var message = hasDir
      ? t('web.files.batchDeleteConfirmDir', { count: items.length })
      : t('web.files.batchDeleteConfirm', { count: items.length });
    if (!window.confirm(message)) return;
    state.filesBusy = true;
    applyWritable();
    var done = 0;
    var failed = 0;
    var lastError = null;
    var chain = Promise.resolve();
    items.forEach(function (entry) {
      chain = chain.then(function () {
        return apiWrite('/api/files/delete', { path: entry.path, recursive: !!entry.is_dir })
          .then(function () {
            done += 1;
            if (state.fileSelected) delete state.fileSelected[entry.path];
          })
          .catch(function (err) {
            failed += 1;
            lastError = err;
          });
      });
    });
    chain.then(function () {
      state.filesBusy = false;
      if (failed === 0) {
        toast(t('web.files.batchDeleted', { count: done }), 'ok');
      } else if (done > 0) {
        toast(t('web.files.batchDeletePartial', { done: done, total: items.length, failed: failed }), 'warn');
      } else {
        showError(lastError, t('web.error.delete_failed'));
      }
      loadFiles();
    });
  }

  function createBrowserFolder() {
    if (!isWritable()) {
      toast(t('web.files.readonly_mkdir'), 'warn');
      return;
    }
    var name = window.prompt(t('web.files.mkdir_prompt'));
    if (!name) return;
    apiWrite('/api/files/mkdir', { path: state.files.path || '', name: name })
      .then(function () {
        toast(t('web.files.created'), 'ok');
        loadFiles();
      })
      .catch(function (error) {
        showError(error, t('web.error.mkdir_failed'));
      });
  }

  function uploadBrowserFile(file, onProgress) {
    if (file.size > singleUploadCap()) {
      return Promise.reject(new Error(t('web.files.too_large', {
        name: file.name,
        limit: singleUploadLimitText()
      })));
    }
    var target = (state.files.path ? state.files.path + '/' : '') + file.name;
    return uploadWithProgress(
      'POST',
      '/api/files/upload?path=' + encodePath(target),
      file,
      'application/octet-stream',
      onProgress
    );
  }

  function uploadBrowserFiles(files) {
    if (!isWritable()) {
      toast(t('web.files.readonly_upload'), 'warn');
      return;
    }
    var list = Array.prototype.slice.call(files || []).filter(function (file) {
      return file && file.name;
    });
    if (!list.length) return;
    var current = (state.files && state.files.entries) || [];
    var conflicts = list.filter(function (file) {
      for (var index = 0; index < current.length; index += 1) {
        if (!current[index].is_dir && current[index].name === file.name) return true;
      }
      return false;
    });
    if (conflicts.length && !window.confirm(
      t('web.files.conflict_confirm', {
        names: conflicts
          .map(function (file) { return file.name; })
          .join(t('web.common.name_separator'))
      })
    )) {
      $('fileUploadInput').value = '';
      return;
    }
    if (!beginUpload(
      t('web.files.uploading_files'),
      t('web.files.file_count', { count: list.length })
    )) {
      $('fileUploadInput').value = '';
      return;
    }
    state.filesBusy = true;
    applyWritable();
    var totalBytes = list.reduce(function (sum, file) {
      return sum + (file.size || 0);
    }, 0);
    var doneBytes = 0;
    var index = 0;
    var chain = Promise.resolve();
    list.forEach(function (file) {
      chain = chain.then(function () {
        index += 1;
        if ($('uploadProgressTitle')) {
          $('uploadProgressTitle').textContent = t('web.files.uploading_index', {
            index: index,
            total: list.length
          });
        }
        if ($('uploadProgressFile')) $('uploadProgressFile').textContent = file.name;
        return uploadBrowserFile(file, function (loaded, total) {
          setUploadProgress(doneBytes + loaded, totalBytes || total);
        }).then(function (data) {
          doneBytes += file.size || 0;
          setUploadProgress(doneBytes, totalBytes);
          return data;
        });
      });
    });
    chain
      .then(function () {
        toast(t('web.files.uploaded_count', { count: list.length }), 'ok');
        loadFiles();
      })
      .catch(function (error) {
        showError(error, t('web.error.upload_failed'));
      })
      .then(function () {
        state.filesBusy = false;
        applyWritable();
        $('fileUploadInput').value = '';
        endUpload();
      });
  }

  function bindFileBrowser() {
    $('fileList').addEventListener('click', function (event) {
      var check = event.target.closest('[data-file-select]');
      if (check) {
        toggleFileSelection(check.getAttribute('data-file-select'), check.checked, !!event.shiftKey);
        return;
      }
      var target = event.target.closest('[data-file-open],[data-file-download],[data-file-menu]');
      if (!target) return;
      var open = target.getAttribute('data-file-open');
      var download = target.getAttribute('data-file-download');
      var menu = target.getAttribute('data-file-menu');
      if (open) openBrowserFile(open);
      else if (download) downloadBrowserFile(download);
      else if (menu) openFileAction(menu);
    });
    $('fileBreadcrumb').addEventListener('click', function (event) {
      var target = event.target.closest('[data-file-path]');
      if (!target) return;
      var path = target.getAttribute('data-file-path');
      if (path !== null) loadFiles(path);
    });
    $('fileUp').addEventListener('click', function () {
      if (state.files && state.files.parent !== null && state.files.parent !== undefined) {
        loadFiles(state.files.parent);
      }
    });
    $('fileRefresh').addEventListener('click', function () {
      loadFiles();
    });
    $('fileSearch').addEventListener('input', function () {
      state.filesQuery = this.value;
      renderFiles();
    });
    $('fileSort').addEventListener('change', function () {
      state.filesSort = this.value;
      renderFiles();
    });
    if ($('fileSelectAll')) {
      $('fileSelectAll').addEventListener('change', function () {
        toggleSelectAllFiles(this.checked);
      });
    }
    if ($('fileBatchDownload')) $('fileBatchDownload').addEventListener('click', downloadSelectedFiles);
    if ($('fileBatchCopy')) $('fileBatchCopy').addEventListener('click', copySelectedFilePaths);
    if ($('fileBatchMove')) $('fileBatchMove').addEventListener('click', openBatchMoveDialog);
    if ($('fileBatchDelete')) $('fileBatchDelete').addEventListener('click', deleteSelectedFiles);
    if ($('fileBatchClear')) $('fileBatchClear').addEventListener('click', clearFileSelection);
    $('fileNewFolder').addEventListener('click', createBrowserFolder);
    $('fileUpload').addEventListener('click', function () {
      if (!isWritable()) {
        toast(t('web.files.readonly_upload'), 'warn');
        return;
      }
      $('fileUploadInput').click();
    });
    $('fileUploadInput').addEventListener('change', function () {
      uploadBrowserFiles(this.files);
    });
    $('filePreviewClose').addEventListener('click', closeFilePreview);
    $('filePreviewDialog').addEventListener('click', function (event) {
      if (event.target === this) closeFilePreview();
    });
    $('fileMoveClose').addEventListener('click', closeMoveDialog);
    $('fileMoveCancel').addEventListener('click', closeMoveDialog);
    $('fileMoveConfirm').addEventListener('click', confirmMove);
    $('fileMoveDialog').addEventListener('click', function (event) {
      if (event.target === this) closeMoveDialog();
    });
    $('fileMoveDialog').addEventListener('close', function () {
      state.fileMove = null;
    });
    $('fileMoveUp').addEventListener('click', function () {
      if (state.fileMove && state.fileMove.parent !== null && state.fileMove.parent !== undefined) {
        loadMoveDir(state.fileMove.parent);
      }
    });
    $('fileMoveNewFolder').addEventListener('click', createMoveFolder);
    $('fileMoveBreadcrumb').addEventListener('click', function (event) {
      var target = event.target.closest('[data-move-path]');
      if (!target) return;
      var path = target.getAttribute('data-move-path');
      if (path !== null) loadMoveDir(path);
    });
    $('fileMoveList').addEventListener('click', function (event) {
      var target = event.target.closest('[data-move-enter]');
      if (!target) return;
      var path = target.getAttribute('data-move-enter');
      if (path !== null) loadMoveDir(path);
    });
    $('fileActionClose').addEventListener('click', closeFileAction);
    $('fileActionDialog').addEventListener('click', function (event) {
      if (event.target === this) closeFileAction();
    });
    $('fileActionDialog').addEventListener('close', function () {
      state.fileAction = null;
    });
    var actionButtons = document.querySelectorAll('[data-file-action]');
    for (var actionIndex = 0; actionIndex < actionButtons.length; actionIndex += 1) {
      actionButtons[actionIndex].addEventListener('click', function () {
        runFileAction(this.getAttribute('data-file-action'));
      });
    }
  }

  function stateUrl(unit, name, extension) {
    return (
      '/api/file?path=' +
      encodePath(
        'States/' +
          unit.platform +
          '/' +
          unit.emulator +
          '/' +
          unit.game +
          '/' +
          name +
          '.' +
          extension
      )
    );
  }

  function deleteSave(path, label) {
    if (!isWritable()) {
      toast(t('web.saves.readonly_delete'), 'warn');
      return;
    }
    if (!path) return;
    var message = t('web.saves.delete_confirm', { label: label });
    if (!window.confirm(message)) return;
    apiWrite('/api/saves/delete?path=' + encodePath(path))
      .then(function () {
        toast(t('web.saves.deleted', { label: label }), 'ok', 6000);
        return loadSaves();
      })
      .catch(function (error) {
        showError(error, t('web.saves.delete_failed'));
      });
  }

  /// Newest state/battery timestamp of one unit, used by "recent activity".
  function saveActivity(unit) {
    var latest = 0;
    var groups = [unit.states || [], unit.battery || []];
    for (var groupIndex = 0; groupIndex < groups.length; groupIndex += 1) {
      for (var index = 0; index < groups[groupIndex].length; index += 1) {
        var stamp = Number(groups[groupIndex][index].mtime) || 0;
        if (stamp > latest) latest = stamp;
      }
    }
    return latest;
  }

  function savedSortValue(unit) {
    return {
      name: String(unit.game || ''),
      platform: String(unit.platform || '') + '\u0000' + String(unit.game || ''),
      playtime: Number(unit.playtime_total_seconds) || 0,
      activity: saveActivity(unit)
    };
  }

  /// Client-side filter + sort over the scan result; the API returns every
  /// unit at once, so this stays instant and never re-reads the card.
  function filteredSaves(units) {
    var needle = (state.savesQuery || '').trim().toLowerCase();
    var list = units.filter(function (unit) {
      if (!needle) return true;
      return [unit.game, unit.platform, unit.emulator]
        .join(' ')
        .toLowerCase()
        .indexOf(needle) >= 0;
    });
    var sort = state.savesSort;
    list.sort(function (left, right) {
      var a = savedSortValue(left);
      var b = savedSortValue(right);
      if (sort === 'name') return a.name.localeCompare(b.name, undefined, { numeric: true });
      if (sort === 'platform') {
        return a.platform.localeCompare(b.platform, undefined, { numeric: true });
      }
      if (sort === 'playtime') return b.playtime - a.playtime;
      return b.activity - a.activity;
    });
    return list;
  }

  function savesSummary(view) {
    if (view.total !== view.allTotal) {
      $('savesSummary').textContent = t('web.saves.summary_filtered', {
        shown: view.total,
        all: view.allTotal,
        states: view.states,
        battery: view.battery
      });
      return;
    }
    var text = t('web.saves.summary_rendered', {
      rendered: view.rendered,
      total: view.total,
      states: view.states,
      battery: view.battery
    });
    if (view.rendered >= view.total) {
      text = t('web.saves.summary', {
        total: view.total,
        states: view.states,
        battery: view.battery
      });
    }
    $('savesSummary').textContent = text;
  }

  function renderSavesBatch(view) {
    if (state.savesView !== view) return;
    var container = $('savesList');
    if (!container) return;
    detachListMore(view);
    var end = Math.min(view.rendered + SAVE_BATCH, view.total);
    var html = [];
    for (var index = view.rendered; index < end; index += 1) {
      html.push(renderUnit(view.units[index]));
    }
    var more = container.querySelector('.list-more');
    if (more) more.insertAdjacentHTML('beforebegin', html.join(''));
    else container.insertAdjacentHTML('beforeend', html.join(''));
    if (more) more.remove();
    view.rendered = end;
    savesSummary(view);
    if (view.rendered < view.total) {
      container.insertAdjacentHTML(
        'beforeend',
        listMoreHtml(t('web.saves.load_more'), view.rendered, view.total)
      );
      watchListMore(container, view, renderSavesBatch);
    }
    applyWritable();
  }

  function renderSaves() {
    var container = $('savesList');
    var all = (state.saves && state.saves.units) || [];
    detachListMore(state.savesView);
    state.savesView = null;
    if (!all.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.saves.none')) + '</div>';
      $('savesSummary').textContent = t('web.saves.summary_zero');
      return;
    }
    var units = filteredSaves(all);
    if (!units.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.saves.none_match')) + '</div>';
      $('savesSummary').textContent = t('web.saves.summary_filtered', {
        shown: 0,
        all: all.length,
        states: 0,
        battery: 0
      });
      return;
    }
    var states = 0;
    var battery = 0;
    for (var index = 0; index < units.length; index += 1) {
      states += (units[index].states || []).length;
      battery += (units[index].battery || []).length;
    }
    var view = {
      units: units,
      total: units.length,
      allTotal: all.length,
      rendered: 0,
      states: states,
      battery: battery,
      observer: null
    };
    state.savesView = view;
    container.innerHTML = '';
    renderSavesBatch(view);
  }

  function renderUnit(unit) {
    var writable = isWritable();
    var disabled = writable ? '' : ' disabled';
    var emulator = unit.emulator || t('web.saves.unknown_core');
    var playtimeLabel = fmtDuration(unit.playtime_total_seconds);
    var playtimeTitle = t('web.saves.playtime_title', {
      local: fmtDuration(unit.playtime_seconds),
      total: fmtDuration(unit.playtime_total_seconds)
    });
    var head =
      '<header class="unit-head">' +
      '<div class="unit-title">' +
      '<b>' +
      esc(unit.game) +
      '</b>' +
      '<span class="pill">' +
      esc(unit.platform) +
      ' · ' +
      esc(emulator) +
      '</span>' +
      '<span class="unit-playtime" title="' +
      esc(playtimeTitle) +
      '">' +
      esc(t('web.saves.playtime', { duration: playtimeLabel })) +
      '</span>' +
      '</div>' +
      '<div class="row-actions" style="margin:0 0 0 auto">' +
      '<button class="btn small" type="button" data-action="upload-save" ' +
      'data-platform="' +
      esc(unit.platform) +
      '" data-emulator="' +
      esc(unit.emulator) +
      '" data-game="' +
      esc(unit.game) +
      '"' +
      disabled +
      '>' +
      esc(t('web.saves.upload_new')) +
      '</button>' +
      '<button class="btn primary small" type="button" data-action="sync" ' +
      'data-platform="' +
      esc(unit.platform) +
      '" data-emulator="' +
      esc(unit.emulator) +
      '" data-game="' +
      esc(unit.game) +
      '"' +
      disabled +
      '>' + esc(t('web.saves.sync_now')) + '</button>' +
      '</div>' +
      '</header>';

    var stateCards = (unit.states || [])
      .map(function (item) {
        return renderStateCard(unit, item, writable);
      })
      .join('');
    if (!stateCards) {
      stateCards = '<div class="empty">' + esc(t('web.saves.no_states')) + '</div>';
    }

    var batteryBlock = '';
    if ((unit.battery || []).length) {
      var rows = unit.battery
        .map(function (file) {
          return (
            '<div class="battery-item">' +
            '<span class="pill battery">' + esc(t('web.saves.battery')) + '</span>' +
            '<div class="grow"><b>' +
            esc(file.name) +
            '</b><div class="muted">' +
            fmtBytes(file.size) +
            ' · ' +
            fmtTime(file.mtime) +
            '</div></div>' +
            '<a class="btn small" href="/api/file?path=' +
            encodePath(file.path) +
            '" download>' + esc(t('web.files.download')) + '</a>' +
            '<button class="btn small" type="button" data-action="upload" ' +
            'data-path="' +
            esc(file.path) +
            '" data-label="' +
            esc(file.name) +
            '"' +
            disabled +
            '>' + esc(t('web.saves.upload')) + '</button>' +
            '<button class="btn danger small" type="button" data-action="delete-save" ' +
            'data-path="' +
            esc(file.path) +
            '" data-label="' +
            esc(file.name) +
            '"' +
            disabled +
            '>' + esc(t('web.files.delete')) + '</button>' +
            '</div>'
          );
        })
        .join('');
      batteryBlock =
        '<div class="battery-block"><h3>' + esc(t('web.overview.battery')) + '</h3><div class="battery-list">' +
        rows +
        '</div></div>';
    }

    return (
      '<article class="unit">' +
      head +
      '<div class="unit-body"><div class="states">' +
      stateCards +
      '</div>' +
      batteryBlock +
      '</div></article>'
    );
  }

  function renderStateCard(unit, item, writable) {
    var disabled = writable ? '' : ' disabled';
    var thumb;
    if (item.thumb) {
      thumb =
        '<img class="thumb" loading="lazy" alt="' +
        esc(t('web.saves.thumb_alt', { name: item.name })) +
        '" src="' +
        esc(item.thumb) +
        '">';
    } else {
      thumb = '<div class="thumb-placeholder">' + esc(t('web.saves.no_thumb')) + '</div>';
    }
    var name = item.resume ? t('web.saves.resume') : item.name;
    var tag = item.resume
      ? ''
      : '<span class="pill dim">' + esc(t('web.saves.history')) + '</span>';
    var statePath = stateUrl(unit, item.name, 'state');
    return (
      '<div class="state-card">' +
      thumb +
      '<div class="state-info">' +
      '<div class="state-name"><b>' +
      esc(name) +
      '</b>' +
      tag +
      '</div>' +
      '<div class="state-meta">' +
      fmtBytes(item.size) +
      ' · ' +
      fmtTime(item.mtime) +
      '</div>' +
      '<div class="state-actions">' +
      '<a class="btn small" href="' +
      statePath +
      '" download>' + esc(t('web.files.download')) + '</a>' +
      '<button class="btn small" type="button" data-action="upload" ' +
      'data-path="' +
      esc('States/' + unit.platform + '/' + unit.emulator + '/' + unit.game + '/' + item.name + '.state') +
      '" data-label="' +
      esc(unit.game + ' / ' + name + '.state') +
      '"' +
      disabled +
      '>' + esc(t('web.saves.upload')) + '</button>' +
      '<button class="btn danger small" type="button" data-action="delete-save" ' +
      'data-path="' +
      esc('States/' + unit.platform + '/' + unit.emulator + '/' + unit.game + '/' + item.name + '.state') +
      '" data-label="' +
      esc(unit.game + ' / ' + name + '.state') +
      '"' +
      disabled +
      '>' + esc(t('web.files.delete')) + '</button>' +
      '</div>' +
      '</div>' +
      '</div>'
    );
  }

  // -------------------------------------------------------------- 云同步页

  function loadSync() {
    return api('/api/sync')
      .then(function (info) {
        state.sync = info;
        if (!state.formFilled) {
          fillStorages(info);
          state.formFilled = true;
        }
        renderCaches(info);
        renderSyncLog(info.log_tail || []);
        if (info && info.log_level) {
          state.logLevel = info.log_level;
          var select = $('logLevel');
          if (select) select.value = info.log_level;
        }
      })
      .catch(function (error) {
        $('cacheList').innerHTML =
          '<div class="empty">' + esc(t('web.sync.read_failed')) + '</div>';
        showError(error, t('web.sync.read_failed'));
      });
  }

  function fillStorages(info) {
    var profiles = (info && info.storages) || [];
    if (!profiles.length) {
      var webdav = (info && info.webdav) || {};
      profiles = [{
        id: 'default',
        name: t('web.sync.default_name'),
        kind: webdav.kind || 'webdav',
        url: webdav.url || '',
        remote_root: webdav.remote_root || '',
        username: webdav.username || '',
        password_set: !!webdav.password_set,
        ca_cert: webdav.ca_cert || '',
        insecure: !!webdav.insecure
      }];
    }
    state.profiles = profiles.map(function (profile) {
      return {
        id: profile.id,
        name: profile.name || profile.id,
        kind: profile.kind || 'webdav',
        url: profile.url || '',
        remote_root: profile.remote_root || '',
        username: profile.username || '',
        password_set: !!profile.password_set,
        ca_cert: profile.ca_cert || '',
        insecure: !!profile.insecure,
        password: '',
        clear_password: false
      };
    });
    state.activeStorage = (info && info.active_storage) || state.profiles[0].id;
    if (!byStorageId(state.activeStorage)) state.activeStorage = state.profiles[0].id;
    state.selectedStorage = state.activeStorage;
    $('wdKeepRemote').checked = !!(info && info.keep_remote);
    renderStorageList();
    fillWebdavForm(byStorageId(state.selectedStorage));
    var warning = $('storageWarning');
    if (warning) {
      warning.hidden = !(info && info.storages_warning);
      warning.textContent = (info && info.storages_warning) || '';
    }
  }

  function byStorageId(id) {
    for (var index = 0; index < state.profiles.length; index += 1) {
      if (state.profiles[index].id === id) return state.profiles[index];
    }
    return null;
  }

  function selectedProfile() {
    var profile = byStorageId(state.selectedStorage);
    return profile || state.profiles[0] || null;
  }

  function syncConfigPayload() {
    return {
      active: state.activeStorage,
      keep_remote: checked('wdKeepRemote'),
      profiles: state.profiles.map(function (profile) {
        var item = {
          id: profile.id,
          name: profile.name,
          kind: profile.kind || 'webdav',
          url: profile.url,
          remote_root: profile.remote_root,
          username: profile.username,
          ca_cert: profile.ca_cert,
          insecure: !!profile.insecure,
          clear_password: !!profile.clear_password
        };
        if (profile.password) item.password = profile.password;
        return item;
      })
    };
  }

  function switchActiveStorage(id) {
    if (state.syncSwitchBusy || !id) return;
    if (id === state.activeStorage) return;
    if (!isWritable()) {
      toast(t('web.sync.readonly_switch'), 'warn');
      renderStorageList();
      return;
    }
    captureWebdavForm();
    var previousActive = state.activeStorage;
    var previousSelected = state.selectedStorage;
    var profile = byStorageId(id);
    if (!profile) return;
    state.activeStorage = id;
    state.selectedStorage = id;
    renderStorageList();
    fillWebdavForm(profile);
    state.syncSwitchBusy = true;
    applyWritable();
    apiWrite('/api/sync/config', syncConfigPayload())
      .then(function () {
        toast(t('web.sync.switched', { name: profile.name || id }), 'ok', 5000);
        state.formFilled = false;
        return loadSync();
      })
      .catch(function (error) {
        state.activeStorage = previousActive;
        state.selectedStorage = previousSelected;
        renderStorageList();
        fillWebdavForm(byStorageId(previousSelected));
        showError(error, t('web.sync.switch_failed'));
      })
      .then(function () {
        state.syncSwitchBusy = false;
        applyWritable();
      });
  }

  function kindLabel(kind) {
    return kind === 'http' ? t('web.sync.kind_http') : t('web.sync.kind_webdav');
  }

  function updateKindHint() {
    var kind = value('wdKind') || 'webdav';
    var hint = $('wdKindHint');
    if (hint) hint.textContent = kind === 'http'
      ? t('web.sync.kind_hint_http')
      : t('web.sync.kind_hint_webdav');
    var url = $('wdUrl');
    if (url) {
      url.placeholder = kind === 'http'
        ? 'http://192.168.1.10:8788/v1'
        : 'https://nas.example.com/dav';
    }
  }

  function captureWebdavForm() {
    var profile = selectedProfile();
    if (!profile) return;
    profile.kind = value('wdKind') || 'webdav';
    profile.name = value('wdName').trim();
    profile.url = value('wdUrl').trim();
    profile.remote_root = value('wdRemoteRoot').trim();
    profile.username = value('wdUsername').trim();
    profile.ca_cert = value('wdCaCert').trim();
    profile.insecure = checked('wdInsecure');
    profile.clear_password = checked('wdClearPassword');
    var password = value('wdPassword');
    if (password) profile.password = password;
  }

  function hasAdvancedValues(profile) {
    return !!(
      (profile && String(profile.ca_cert || '').trim()) ||
      (profile && profile.insecure) ||
      checked('wdKeepRemote')
    );
  }

  function setAdvanced(open) {
    state.syncAdvancedOpen = !!open;
    var box = $('advancedFields');
    var button = $('toggleAdvanced');
    if (box) box.hidden = !state.syncAdvancedOpen;
    if (button) {
      button.setAttribute('aria-expanded', state.syncAdvancedOpen ? 'true' : 'false');
      button.textContent = t(
        state.syncAdvancedOpen ? 'web.sync.advancedHide' : 'web.sync.advanced'
      );
    }
  }

  function fillWebdavForm(profile) {
    profile = profile || selectedProfile();
    if (!profile) return;
    $('wdKind').value = profile.kind === 'http' ? 'http' : 'webdav';
    updateKindHint();
    $('wdName').value = profile.name || '';
    $('wdUrl').value = profile.url || '';
    $('wdRemoteRoot').value = profile.remote_root || '';
    $('wdUsername').value = profile.username || '';
    $('wdCaCert').value = profile.ca_cert || '';
    $('wdInsecure').checked = !!profile.insecure;
    $('wdClearPassword').checked = !!profile.clear_password;
    $('wdPassword').value = '';
    profile.clear_password = !!profile.clear_password;
    $('wdPasswordState').textContent = profile.password_set
      ? t('web.sync.password_saved')
      : t('web.sync.password_empty');
    // Keep the advanced section open when this profile already carries
    // advanced values (a hidden keep_remote / CA / insecure flag would come
    // back on save without the user seeing it), or when the user opened it.
    setAdvanced(state.syncAdvancedOpen || hasAdvancedValues(profile));
  }

  function storageId() {
    return 'p-' + Date.now().toString(36) + '-' + Math.floor(Math.random() * 1679616).toString(36);
  }

  function renderStorageList() {
    var container = $('storageList');
    if (!container) return;
    if (!state.profiles.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.sync.no_storages')) + '</div>';
      return;
    }
    var rows = [];
    for (var index = 0; index < state.profiles.length; index += 1) {
      var profile = state.profiles[index];
      var active = profile.id === state.activeStorage;
      var selected = profile.id === state.selectedStorage;
      rows.push(
        '<div class="storage-item' + (selected ? ' selected' : '') + '" data-storage-id="' + esc(profile.id) + '">' +
          '<label class="check storage-active"><input type="radio" name="storageActive" value="' +
          esc(profile.id) + '"' + (active ? ' checked' : '') + '><span>' +
          (active ? esc(t('web.sync.active')) : esc(t('web.sync.use_this'))) + '</span></label>' +
          '<button class="btn ghost small" type="button" data-edit-storage="' + esc(profile.id) + '">' +
          esc(t('web.sync.edit_button')) + '</button>' +
          '<div class="storage-meta"><strong>' + esc(profile.name || profile.id) + '</strong>' +
          '<span class="storage-kind storage-kind-' + esc(profile.kind === 'http' ? 'http' : 'webdav') + '">' +
          esc(kindLabel(profile.kind)) + '</span>' +
          '<span class="storage-url">' + esc(profile.url || t('web.sync.no_url')) + '</span></div>' +
        '</div>'
      );
    }
    container.innerHTML = rows.join('');
  }

  function renderCaches(info) {
    var caches = (info && info.caches) || [];
    var container = $('cacheList');
    if (!caches.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.sync.no_caches')) + '</div>';
      return;
    }
    var rows = [];
    for (var index = 0; index < caches.length; index += 1) {
      var cache = caches[index];
      var unitLabel =
        esc(cache.game || t('web.sync.unknown_unit')) +
        ' <span class="muted">· ' +
        esc((cache.platform || '?') + ' / ' + (cache.emulator || t('web.saves.unknown_core'))) +
        '</span>';
      var remote = cache.remote_match
        ? '<span class="pill resume">' + esc(t('web.sync.remote_match')) + '</span>'
        : '<span class="pill warn">' + esc(t('web.sync.remote_moved')) + '</span>';
      var action = '';
      if (cache.platform && cache.emulator && cache.game) {
        action =
          '<button class="btn small" type="button" data-action="sync" ' +
          'data-platform="' +
          esc(cache.platform) +
          '" data-emulator="' +
          esc(cache.emulator) +
          '" data-game="' +
          esc(cache.game) +
          '"' +
          (isWritable() ? '' : ' disabled') +
          '>' + esc(t('web.saves.sync_now')) + '</button>';
      }
      rows.push(
        '<tr><td class="unit-cell">' +
          unitLabel +
          '</td><td>' +
          esc(String(cache.version || 0)) +
          '</td><td>' +
          esc(fmtSyncTime(cache.synced_at)) +
          '</td><td>' +
          remote +
          '</td><td>' +
          action +
          '</td></tr>'
      );
    }
    container.innerHTML =
      '<table class="sync-cache-table"><thead><tr><th>' + esc(t('web.sync.table_unit')) +
      '</th><th>' + esc(t('web.sync.table_version')) +
      '</th><th>' + esc(t('web.sync.table_synced')) +
      '</th><th>' + esc(t('web.sync.table_remote')) +
      '</th><th></th></tr></thead><tbody>' +
      rows.join('') +
      '</tbody></table>';
    applyWritable();
  }

  function renderSyncLog(lines) {
    $('syncLog').textContent = lines.length ? lines.join('\n') : t('web.common.noLog');
  }

  function showSyncOutput(result) {
    var lines = [];
    if (result && typeof result.code === 'number') {
      lines.push(result.ok
        ? t('web.sync.exit_ok', { code: result.code })
        : t('web.sync.exit_fail', { code: result.code }));
    }
    if (result && result.hint) lines.push(result.hint);
    if (result && result.output) lines.push('', result.output);
    $('syncOutput').textContent = lines.length ? lines.join('\n') : '—';
    var card = $('syncOutput');
    if (card && card.scrollIntoView) card.scrollIntoView({ block: 'nearest' });
  }

  function runSync(unit, button) {
    if (!isWritable()) {
      toast(t('web.sync.readonly_run'), 'warn');
      return;
    }
    if (!unit || !unit.platform || !unit.emulator || !unit.game) {
      toast(t('web.sync.missing_unit'), 'error');
      return;
    }
    var label = unit.game;
    if (button) {
      button.disabled = true;
      button.textContent = t('web.sync.syncing');
    }
    toast(t('web.sync.running', { name: label }), 'ok', 1800);
    apiWrite('/api/sync/run', {
      platform: unit.platform,
      emulator: unit.emulator,
      game: unit.game
    })
      .then(function (result) {
        showSyncOutput(result);
        if (result && result.ok) {
          toast(t('web.sync.done', { name: label }), 'ok');
        } else if (result && result.code === 2) {
          toast(result.hint || t('web.sync.conflict'), 'warn', 8000);
        } else if (result && result.code === 3) {
          toast(result.hint || t('web.sync.config_error'), 'error', 8000);
        } else {
          toast(t('web.sync.failed', { code: result ? result.code : '?' }), 'error', 6000);
        }
        loadSync();
      })
      .catch(function (error) {
        showSyncOutput({ hint: error.message });
        showError(error, t('web.sync.request_failed'));
      })
      .then(function () {
        if (button) {
          button.disabled = !isWritable();
          button.textContent = t('web.saves.sync_now');
        }
      });
  }

  function modsList() {
    return (state.mods && state.mods.mods) || [];
  }

  function modsTimestamp() {
    function pad(value) {
      return (value < 10 ? '0' : '') + value;
    }
    var now = new Date();
    return (
      now.getFullYear() +
      pad(now.getMonth() + 1) +
      pad(now.getDate()) +
      '-' +
      pad(now.getHours()) +
      pad(now.getMinutes()) +
      pad(now.getSeconds())
    );
  }

  function downloadBlob(filename, blob) {
    var url = URL.createObjectURL(blob);
    var anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    document.body.appendChild(anchor);
    anchor.click();
    document.body.removeChild(anchor);
    window.setTimeout(function () {
      URL.revokeObjectURL(url);
    }, 1500);
  }

  var MOD_TIMINGS = [
    'before_upload',
    'after_upload',
    'before_download',
    'after_download',
    'after_sync',
    'after_boot',
    'manual'
  ];
  var MOD_IMPORT_MAX_BYTES = 24 * 1024 * 1024;
  var MOD_MAX_SCRIPT_BYTES = 262144;
  var MOD_VERSION_PATTERN = /^[A-Za-z0-9._+-]{1,32}$/;
  var MOD_ACTION_ID_PATTERN = /^[a-z0-9][a-z0-9_-]{0,63}$/;

  function modVersionProblem(version) {
    var text = String(version || '').trim();
    if (!text) return t('web.mod.version_empty');
    if (!MOD_VERSION_PATTERN.test(text)) {
      return t('web.mod.version_invalid');
    }
    return '';
  }

  function utf8Bytes(text) {
    if (window.Blob) {
      try {
        return new Blob([text]).size;
      } catch (error) {
        /* fall through */
      }
    }
    try {
      return unescape(encodeURIComponent(text)).length;
    } catch (error) {
      return String(text).length;
    }
  }

  function loadMods() {
    var summary = $('modsSummary');
    if (summary) summary.textContent = t('web.common.reading');
    return api('/api/mods')
      .then(function (data) {
        state.mods = data || {};
        renderMods();
        renderModsRuntime();
        if (state.selectedMod && state.selectedMod.id) {
          openModDetail(state.selectedMod.id, true).catch(function () {});
        }
      })
      .catch(function (error) {
        if (summary) summary.textContent = t('web.overview.read_failed');
        var list = $('modList');
        if (list) {
          list.innerHTML =
            '<tr><td colspan="2" class="empty">' + esc(t('web.mod.read_retry')) + '</td></tr>';
        }
        showError(error, t('web.mod.read_failed'));
      });
  }

  function findMod(id) {
    var list = modsList();
    for (var index = 0; index < list.length; index += 1) {
      if (list[index].id === id) return list[index];
    }
    return null;
  }

  var MOD_GROUPS = [
    { key: 'sync', labelKey: 'web.mod.category.sync' },
    { key: 'info', labelKey: 'web.mod.category.info' },
    { key: 'tool', labelKey: 'web.mod.category.tool' },
    { key: 'theme', labelKey: 'web.mod.category.theme' },
    { key: 'config', labelKey: 'web.mod.category.config' },
    { key: 'other', labelKey: 'web.mod.category.other' }
  ];

  function modGroups(list) {
    var buckets = {};
    list.forEach(function (entry) {
      var key = entry.category || 'other';
      if (!buckets[key]) buckets[key] = [];
      buckets[key].push(entry);
    });
    var out = [];
    MOD_GROUPS.forEach(function (group) {
      if (buckets[group.key] && buckets[group.key].length) {
        out.push({
          key: group.key,
          label: t(group.labelKey),
          entries: buckets[group.key]
        });
      }
    });
    return out;
  }

  function renderMods() {
    var container = $('modList');
    if (!container) return;
    var list = modsList();
    var enabled = 0;
    for (var n = 0; n < list.length; n += 1) {
      if (list[n].enabled) enabled += 1;
    }
    var summary = $('modsSummary');
    if (summary) {
      summary.textContent = list.length
        ? t('web.mods.summary', { total: list.length, enabled: enabled })
        : t('web.mods.empty_summary');
    }
    if (!list.length) {
      container.innerHTML =
        '<tr><td colspan="3" class="empty">' + esc(t('web.mods.empty')) + '</td></tr>';
      renderModsControls();
      return;
    }
    var groups = modGroups(list);
    var rows = [];
    for (var g = 0; g < groups.length; g += 1) {
      var group = groups[g];
      var closed = state.modGroupsClosed[group.key] === true;
      rows.push(
        '<tr class="mod-group-row" data-mod-group="' +
          esc(group.key) +
          '"><td colspan="3"><span class="mod-group-toggle">' +
          (closed ? '\u25b6' : '\u25bc') +
          '</span><span class="mod-group-name">' +
          esc(group.label) +
          '</span><span class="pill dim">' +
          group.entries.length +
          '</span></td></tr>'
      );
      if (closed) continue;
      for (var index = 0; index < group.entries.length; index += 1) {
        var entry = group.entries[index];
      var warnings = [];
      if (entry.error) {
        warnings.push(
          '<span class="pill warn" title="' +
            esc(entry.error) +
            '">' + esc(t('web.mod.needs_fix')) + '</span>'
        );
      }
      if (!entry.has_ui) {
        warnings.push(
          '<span class="pill warn" title="' + esc(t('web.mod.no_ui_title')) + '">' +
            esc(t('web.mod.no_ui')) + '</span>'
        );
      }
      if (entry.legacy_actions > 0) {
        warnings.push(
          '<span class="pill warn" title="' + esc(t('web.mod.legacy_caps_title')) + '">' +
            esc(t('web.mod.legacy_caps', { count: entry.legacy_actions })) + '</span>'
        );
      } else if (entry.action_count > 0) {
        warnings.push(
          '<span class="pill ok" title="' + esc(t('web.mod.caps_declared_title')) + '">' +
            esc(t('web.mod.caps_declared')) + '</span>'
        );
      }
      var warning = warnings.length
        ? '<div class="mod-sub mod-error">' + warnings.join(' ') + '</div>'
        : '';
      rows.push(
        '<tr data-mod-id="' +
          esc(entry.id) +
          '"' +
          (entry.error ? ' data-mod-error="1"' : '') +
          (!entry.has_ui ? ' data-mod-no-ui="1"' : '') +
          '>' +
          '<td class="unit-cell mod-name"><strong>' +
          esc(entry.name || entry.id) +
          '</strong><div class="mod-sub mono">v' +
          esc(entry.version || '1.0.0') +
          '</div>' +
          warning +
          '</td>' +
          '<td class="mod-author muted small">' +
          esc(entry.author || t('web.mod.noAuthor')) +
          '</td>' +
          '<td><label class="check mod-enable"><input type="checkbox" data-mod-toggle="' +
          esc(entry.id) +
          '"' +
          (entry.enabled ? ' checked' : '') +
          (entry.error ? ' data-mod-error="1"' : '') +
          (!entry.has_ui ? ' data-mod-no-ui="1"' : '') +
          '><span>' +
          (entry.enabled ? esc(t('web.mod.enabled')) : esc(t('web.mod.disabled'))) +
          '</span></label></td>' +
          '</tr>'
        );
      }
    }
    container.innerHTML = rows.join('');
    renderModsControls();
  }

  function renderModsRuntime() {
    var data = state.mods || {};
    var runtime = $('modsRuntimeBanner');
    if (runtime) {
      runtime.hidden = !!data.runtime_supported;
      if (!data.runtime_supported) {
        runtime.textContent =
          data.runtime_hint || t('web.mods.runtime_missing');
      }
    }
  }

  function openModDetail(id, quiet) {
    return api('/api/mods/item?id=' + encodeURIComponent(id))
      .then(function (detail) {
        state.selectedMod = detail;
        fillModDetail(detail);
        var dialog = $('modDetailDialog');
        if (dialog && !dialog.open) dialog.showModal();
        return loadModDetailViews(detail);
      })
      .catch(function (error) {
        showError(error, t('web.mod.detail_failed'));
        if (error && error.status === 404) {
          state.selectedMod = null;
          closeModDetail();
          loadMods().catch(function () {});
        }
        if (!quiet) throw error;
      });
  }

  function fillModDetail(detail) {
    detail = detail || {};
    $('modDetailTitle').textContent = detail.name || t('web.mod.detail');
    $('modDetailId').textContent = detail.id || '';
    $('modDetailVersion').textContent = 'v' + (detail.version || '1.0.0');
    $('modDetailAuthor').textContent = detail.author || t('web.mod.noAuthor');
    var status = detail.has_ui ? t('web.mod.ui_ready') : t('web.mod.ui_missing');
    if (detail.error) {
      status = t('web.mod.status_error', { status: status, message: detail.error });
    }
    $('modDetailStatus').textContent = status;
    $('modReadme').textContent = t('web.mod.readingReadme');
    if ($('modPermissionStatus')) $('modPermissionStatus').textContent = '';
    renderModPermissions(detail);
    renderModsControls();
  }

  function capabilityLabel(capability) {
    return t('web.mod.cap.' + capability, {}) || capability;
  }

  function renderModPermissions(detail) {
    var list = $('modPermissionList');
    if (!list) return;
    list.textContent = '';
    var declared = Array.isArray(detail && detail.declared_capabilities)
      ? detail.declared_capabilities
      : [];
    var granted = Array.isArray(detail && detail.granted_capabilities)
      ? detail.granted_capabilities
      : [];
    var grantAll = $('grantDeclaredPermissions');
    if (grantAll) grantAll.disabled = !declared.length;
    if (!declared.length) {
      var empty = document.createElement('p');
      empty.className = 'hint';
      empty.textContent = t('web.mod.noPermissions');
      list.appendChild(empty);
      return;
    }
    declared.forEach(function (capability) {
      var label = document.createElement('label');
      label.className = 'check';
      var input = document.createElement('input');
      input.type = 'checkbox';
      input.setAttribute('data-mod-capability', capability);
      input.checked = granted.indexOf(capability) >= 0;
      var text = document.createElement('span');
      text.textContent = capabilityLabel(capability) + ' (' + capability + ')';
      label.appendChild(input);
      label.appendChild(text);
      list.appendChild(label);
    });
  }

  function grantDeclaredPermissions() {
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    var inputs = document.querySelectorAll('[data-mod-capability]');
    if (!inputs.length) return;
    for (var i = 0; i < inputs.length; i += 1) inputs[i].checked = true;
    var status = $('modPermissionStatus');
    if (status) status.textContent = t('web.mod.grantedPending');
  }

  function saveModPermissions() {
    if (!state.selectedMod) return;
    var status = $('modPermissionStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    var granted = [];
    var inputs = document.querySelectorAll('[data-mod-capability]');
    for (var i = 0; i < inputs.length; i += 1) {
      if (inputs[i].checked) granted.push(inputs[i].getAttribute('data-mod-capability'));
    }
    if (status) status.textContent = t('web.settings.saving');
    apiWrite('/api/mods/permissions', {
      id: state.selectedMod.id,
      granted: granted
    })
      .then(function (data) {
        state.selectedMod.granted_capabilities = (data && data.granted) || granted;
        if (status) status.textContent = t('web.mod.permissionsSaved');
        toast(t('web.mod.permissionsSaved'), 'ok');
        return loadMods();
      })
      .catch(function (error) {
        if (status) status.textContent = error && error.message ? error.message : t('web.settings.save_failed');
        showError(error, t('web.settings.save_error'));
      });
  }

  function modCapabilityFor(method, path) {
    var clean = String(path || '').split('?')[0];
    method = String(method || 'GET').toUpperCase();
    if (clean === '/api/status' || clean === '/api/roms' || clean === '/api/saves' ||
        clean === '/api/i18n' || clean.indexOf('/api/achievements') === 0) {
      return method === 'GET' ? 'context:read' : null;
    }
    if (clean === '/api/network' || clean === '/api/network/scan') {
      return method === 'GET' ? 'network:read' : null;
    }
    if (clean === '/api/network/connect') {
      return method === 'POST' ? 'network:connect' : null;
    }
    if (clean === '/api/crypto/encrypt' || clean === '/api/crypto/decrypt') {
      return method === 'POST' ? 'crypto:use' : null;
    }
    if (clean === '/api/sync') {
      return method === 'GET' ? 'sync:read' : null;
    }
    if (clean === '/api/sync/run') {
      return method === 'POST' ? 'sync:run' : null;
    }
    if (clean.indexOf('/api/files') === 0 || clean === '/api/file') {
      return 'files:any';
    }
    if (clean === '/api/packs/install') {
      return method === 'POST' ? 'packs:install' : null;
    }
    if (clean === '/api/rom/add' || clean === '/api/rom/rename' ||
        clean === '/api/rom/zip/list' || clean === '/api/rom/zip/extract' ||
        (clean === '/api/rom' && method === 'PUT')) {
      return (clean === '/api/rom/zip/list' ? method === 'GET' : method === 'POST' || method === 'PUT')
        ? 'rom:manage'
        : null;
    }
    if (clean === '/api/rom/cover' || clean === '/api/rom/intro' ||
        clean === '/api/rom/video' || clean === '/api/rom/color' ||
        clean === '/api/rom/model' || clean === '/api/rom/cheat' ||
        clean === '/api/rom/guide' || clean === '/api/play/save') {
      return method === 'GET' ? 'context:read' : 'game:write';
    }
    if (clean === '/api/rom/front' || clean === '/api/rom/front/template') {
      return method === 'GET' ? 'context:read' : null;
    }
    if (clean.indexOf('/api/rom/fronts') === 0) {
      return method === 'GET' ? 'context:read' : 'game:write';
    }
    return null;
  }

  function modHasCapability(mod, capability) {
    return !!(mod && Array.isArray(mod.granted_capabilities) &&
      mod.granted_capabilities.indexOf(capability) >= 0);
  }

  function requireModCapability(mod, capability) {
    if (!modHasCapability(mod, capability)) {
      throw new Error(t('web.mod.permissionDenied', { capability: capability }));
    }
  }

  function modApiRequest(mod, params) {
    var method = String((params && params.method) || 'GET').toUpperCase();
    var path = String((params && params.path) || '');
    if (!/^\/api\//.test(path)) return Promise.reject(new Error('invalid API path'));
    var capability = modCapabilityFor(method, path);
    if (!capability) return Promise.reject(new Error(t('web.mod.api_unknown', { method: method + ' ' + path })));
    try {
      requireModCapability(mod, capability);
    } catch (error) {
      return Promise.reject(error);
    }
    var headers = { 'X-Slot-Web': '1' };
    if (/^\/api\/crypto\//.test(path)) headers['X-Slot-Mod'] = mod.id;
    var body = params && params.body;
    if (params && typeof params.body_base64 === 'string') {
      var binary = atob(params.body_base64);
      var bytes = new Uint8Array(binary.length);
      for (var i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
      body = bytes;
      headers['Content-Type'] = params.content_type || 'application/octet-stream';
    } else if (body !== undefined && body !== null && method !== 'GET' && method !== 'HEAD') {
      if (typeof body === 'string') {
        headers['Content-Type'] = (params && params.content_type) || 'text/plain;charset=utf-8';
      } else {
        headers['Content-Type'] = 'application/json';
        body = JSON.stringify(body);
      }
    } else {
      body = undefined;
    }
    return fetch(path, { method: method, headers: headers, body: body }).then(function (response) {
      var type = response.headers.get('Content-Type') || '';
      return (type.indexOf('application/json') >= 0 ? response.json() : response.text()).then(function (data) {
        if (!response.ok) {
          throw new Error((data && data.error) || ('HTTP ' + response.status));
        }
        return data;
      });
    });
  }

  function loadModDetailViews(detail) {
    var id = detail.id;
    // The file browser already owns directory listing.  Read only the README
    // here so opening a mod detail is one small request instead of a full tree
    // listing plus a second file request.
    return api(
      '/api/mods/file?id=' +
        encodeURIComponent(id) +
        '&path=' +
        encodeURIComponent('README.md')
    )
      .then(function (file) {
        $('modReadme').textContent =
          (file && file.content) || t('web.mod.no_readme');
      })
      .catch(function (error) {
        if (error && error.status === 404) {
          $('modReadme').textContent = t('web.mod.no_readme');
          return;
        }
        $('modReadme').textContent = t('web.mod.readme_failed');
        showError(error, t('web.mod.readme_read_failed'));
      });
  }

  function closeModDetail() {
    var dialog = $('modDetailDialog');
    if (dialog && dialog.open) dialog.close();
    state.selectedMod = null;
  }

  function uninstallMod() {
    if (!state.selectedMod) return;
    if (!isWritable()) {
      toast(t('web.mod.readonly_uninstall'), 'warn');
      return;
    }
    if (state.modsBusy) return;
    var name = state.selectedMod.name || state.selectedMod.id;
    if (
      !window.confirm(t('web.mod.uninstall_confirm', {
        name: name,
        id: state.selectedMod.id
      }))
    ) {
      return;
    }
    state.modsBusy = true;
    renderModsControls();
    apiWrite('/api/mods/uninstall', { id: state.selectedMod.id })
      .then(function () {
        state.selectedMod = null;
        closeModDetail();
        toast(t('web.mod.uninstalled'), 'ok', 5000);
        return loadMods();
      })
      .catch(function (error) {
        showError(error, t('web.mod.uninstall_failed'));
      })
      .then(function () {
        state.modsBusy = false;
        renderModsControls();
      });
  }

  function toggleMod(id, enabled, checkbox) {
    if (!isWritable()) {
      toast(t('web.mod.readonly_toggle'), 'warn');
      return;
    }
    if (state.modsBusy) return;
    state.modsBusy = true;
    if (checkbox) checkbox.disabled = true;
    renderModsControls();
    apiWrite('/api/mods/toggle', { id: id, enabled: enabled })
      .then(function (detail) {
        toast(enabled ? t('web.mod.enabled_toast') : t('web.mod.disabled_toast'), 'ok');
        if (state.selectedMod && state.selectedMod.id === id) {
          state.selectedMod = detail;
          fillModDetail(detail);
          loadModDetailViews(detail).catch(function () {});
        }
        return loadMods();
      })
      .catch(function (error) {
        if (checkbox) checkbox.checked = !enabled;
        showError(error, t('web.mod.toggle_failed'));
      })
      .then(function () {
        state.modsBusy = false;
        renderModsControls();
      });
  }

  function openModUi() {
    if (!state.selectedMod) return;
    if (!state.selectedMod.has_ui) {
      toast(t('web.mod.ui_missing_toast'), 'warn');
      return;
    }
    state.modUiMod = state.selectedMod;
    $('modUiTitle').textContent = t('web.mod.ui_title', {
      name: state.selectedMod.name || state.selectedMod.id
    });
    $('modUiStatus').textContent = t('web.mod.ui_loading');
    var frame = $('modUiFrame');
    frame.src =
      '/mod-ui/' +
      encodeURIComponent(state.selectedMod.id) +
      '/web/index.html';
    var dialog = $('modUiDialog');
    if (dialog && !dialog.open) dialog.showModal();
  }

  function closeModUi() {
    var frame = $('modUiFrame');
    if (frame) frame.src = 'about:blank';
    var dialog = $('modUiDialog');
    if (dialog && dialog.open) dialog.close();
    state.modUiMod = null;
  }

  function sendModUiInit() {
    if (!state.modUiMod) return;
    var frame = $('modUiFrame');
    if (!frame || !frame.contentWindow) return;
    frame.contentWindow.postMessage(
      {
        source: 'linkslot-host',
        type: 'init',
        info: {
          id: state.modUiMod.id,
          name: state.modUiMod.name,
          version: state.modUiMod.version,
          locale: i18n.lang
        }
      },
      '*'
    );
    $('modUiStatus').textContent = t('web.mod.ui_connected');
  }

  function handleModUiMessage(event) {
    var frame = $('modUiFrame');
    if (!frame || event.source !== frame.contentWindow) return;
    var message = event.data;
    if (!message || message.source !== 'linkslot-mod' || message.type !== 'request') {
      return;
    }
    var mod = state.modUiMod;
    if (!mod || !state.selectedMod || state.selectedMod.id !== mod.id) return;
    dispatchModUiRequest(mod, message.method, message.params || {})
      .then(function (data) {
        replyModUi(message.id, true, data, null);
      })
      .catch(function (error) {
        replyModUi(
          message.id,
          false,
          null,
          (error && error.message) || t('web.mod.api_failed')
        );
      });
  }

  function replyModUi(id, ok, data, error) {
    var frame = $('modUiFrame');
    if (!frame || !frame.contentWindow) return;
    frame.contentWindow.postMessage(
      {
        source: 'linkslot-host',
        type: 'response',
        id: id,
        ok: ok,
        data: data === undefined ? null : data,
        error: error
      },
      '*'
    );
  }

  function dispatchModUiRequest(mod, method, params) {
    var id = mod.id;
    if (method === 'api') {
      return modApiRequest(mod, params || {});
    }
    if (method === 'files.list') {
      return api('/api/mods/files?id=' + encodeURIComponent(id));
    }
    if (method === 'files.read') {
      return api(
        '/api/mods/file?id=' +
          encodeURIComponent(id) +
          '&path=' +
          encodeURIComponent(params.path || '')
      );
    }
    if (method === 'files.write') {
      return apiWrite('/api/mods/file', {
        id: id,
        path: params.path || '',
        content: params.content || '',
        revision: params.revision || undefined
      });
    }
    if (method === 'actions.list') {
      return api('/api/mods/item?id=' + encodeURIComponent(id)).then(function (detail) {
        return { actions: (detail && detail.actions) || [] };
      });
    }
    if (method === 'actions.get') {
      return api(
        '/api/mods/action?id=' +
          encodeURIComponent(id) +
          '&action=' +
          encodeURIComponent(params.action || '')
      );
    }
    if (method === 'actions.save') {
      return apiWrite('/api/mods/action', {
        id: id,
        action_id: params.action_id || undefined,
        name: params.name || '',
        timing: params.timing || '',
        enabled: params.enabled !== false,
        order: params.order,
        boot_delay_minutes: params.boot_delay_minutes || 0,
        content: params.content || '',
        ui: params.ui || undefined,
        capabilities: params.capabilities,
        revision: params.revision || undefined
      });
    }
    if (method === 'actions.toggle') {
      return apiWrite('/api/mods/action/toggle', {
        id: id,
        action: params.action || '',
        enabled: !!params.enabled
      });
    }
    if (method === 'actions.delete') {
      return apiWrite('/api/mods/action/delete', {
        id: id,
        action: params.action || ''
      });
    }
    if (method === 'actions.check') {
      return apiWrite('/api/mods/check', {
        id: id,
        action: params.action || undefined
      });
    }
    if (id === 'gba-cover-fronts' && method === 'fronts.games') {
      return api('/api/roms').then(function (data) {
        return {
          games: ((data && data.games) || [])
            .filter(function (game) { return game.platform === 'GBA'; })
            .map(function (game) {
              return {
                rom: game.rom,
                stem: game.stem,
                name: game.name || game.stem || game.rom
              };
            })
        };
      });
    }
    if (id === 'gba-cover-fronts' && method === 'fronts.list') {
      return api('/api/rom/fronts?rom=' + encodePath(params.rom || ''));
    }
    if (id === 'gba-cover-fronts' && method === 'fronts.index') {
      return api('/api/rom/fronts/index');
    }
    if (id === 'gba-cover-fronts' && method === 'fronts.save') {
      if (!isWritable()) return Promise.reject(new Error(t('web.files.readonly_upload')));
      var png = String(params.png || '');
      var pngMatch = /^data:image\/png;base64,([A-Za-z0-9+/=]+)$/.exec(png);
      if (!pngMatch) return Promise.reject(new Error('invalid PNG'));
      var binary = atob(pngMatch[1]);
      var bytes = new Uint8Array(binary.length);
      for (var i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
      var body = new Blob([bytes], { type: 'image/png' });
      var query = '?rom=' + encodePath(params.rom || '') +
        '&name=' + encodeURIComponent(String(params.name || t('web.rom.frontCoverName')).slice(0, 80)) +
        '&model=any';
      return fetch('/api/rom/fronts' + query, {
        method: 'POST',
        headers: { 'Content-Type': 'image/png', 'X-Slot-Web': '1' },
        body: body
      }).then(function (response) {
        return response.json().then(function (data) {
          if (!response.ok) throw new Error((data && data.error) || ('HTTP ' + response.status));
          return data;
        });
      });
    }
    if (id === 'gba-cover-fronts' && method === 'fronts.select') {
      return apiWrite(
        '/api/rom/fronts/select?rom=' + encodePath(params.rom || '') +
          '&id=' + encodeURIComponent(params.id || ''),
        {},
        'PUT'
      );
    }
    if (id === 'gba-cover-fronts' && method === 'fronts.delete') {
      if (!isWritable()) return Promise.reject(new Error(t('web.files.readonly_delete')));
      return apiWrite(
        '/api/rom/fronts/delete?rom=' + encodePath(params.rom || '') +
          '&id=' + encodeURIComponent(params.id || ''),
        {}
      );
    }
    if (id === 'gba-zip-import' && method === 'zip.list') {
      return api('/api/rom/zip/list');
    }
    if (id === 'gba-zip-import' && method === 'zip.extract') {
      return apiWrite('/api/rom/zip/extract', { path: params.path || '' });
    }
    if (method === 'context.saves') {
      return api('/api/saves');
    }
    if (method === 'library.migrateSidecars') {
      return apiWrite('/api/library/migrate', {});
    }
    if (method === 'context.storages') {
      return api('/api/mods').then(function (data) {
        return {
          storages: (data && data.storages) || [],
          timings: (data && data.timings) || []
        };
      });
    }
    if (method === 'tianma.start') {
      return apiWrite('/api/tianma/start', {
        path: params.path || 'Imports/TianmaG',
        overwrite: !!params.overwrite
      });
    }
    if (method === 'tianma.status') {
      return api('/api/tianma/status');
    }
    if (method === 'tianma.cancel') {
      return apiWrite('/api/tianma/cancel', {});
    }
    if (method.indexOf('gbastation.') === 0 && id !== 'gbastation-rom-sync') {
      return Promise.reject(new Error(t('web.mod.gbastation_only')));
    }
    if (method === 'gbastation.games') {
      return apiWrite('/api/gbastation/games', {
        base_url: params.base_url || ''
      });
    }
    if (method === 'gbastation.start') {
      return apiWrite('/api/gbastation/start', {
        base_url: params.base_url || '',
        keys: Array.isArray(params.keys) ? params.keys : [],
        overwrite: !!params.overwrite
      });
    }
    if (method === 'gbastation.status') {
      return api('/api/gbastation/status');
    }
    if (method === 'gbastation.cancel') {
      return apiWrite('/api/gbastation/cancel', {});
    }
    return Promise.reject(new Error(t('web.mod.api_unknown', { method: method })));
  }

  function showModsOutput(elementId, result) {
    var element = $(elementId);
    if (!element) return;
    var lines = [];
    if (result && typeof result.code === 'number') {
      lines.push(result.ok
        ? t('web.sync.exit_ok', { code: result.code })
        : t('web.sync.exit_fail', { code: result.code }));
    }
    if (result && result.timed_out) lines.push(t('web.mod.timed_out'));
    if (result && result.hint) lines.push(result.hint);
    if (result && result.detail) lines.push(t('web.mod.detail_line', { detail: result.detail }));
    if (result && result.output) lines.push('', result.output);
    element.textContent = lines.length ? lines.join('\n') : '—';
  }

  function renderModsControls() {
    var writable = isWritable();
    var busy = state.modsBusy;
    var importButton = $('modImport');
    if (importButton) importButton.disabled = !writable || busy;
    var exportButton = $('modExport');
    if (exportButton) exportButton.disabled = busy || !modsList().length;
    var toggles = document.querySelectorAll('[data-mod-toggle]');
    for (var i = 0; i < toggles.length; i += 1) {
      toggles[i].disabled =
        !writable ||
        busy ||
        toggles[i].getAttribute('data-mod-error') === '1' ||
        toggles[i].getAttribute('data-mod-no-ui') === '1';
    }
    var openButton = $('openModUi');
    if (openButton) {
      openButton.disabled =
        !state.selectedMod || !state.selectedMod.has_ui || busy;
    }
    var uninstall = $('uninstallMod');
    if (uninstall) uninstall.disabled = !writable || busy || !state.selectedMod;
  }

  function exportMods() {
    if (state.modsBusy) return;
    var list = modsList();
    if (!list.length) {
      toast(t('web.mods.nothing_to_export'), 'warn');
      return;
    }
    state.modsBusy = true;
    renderModsControls();
    var entries = [];
    var manifestMods = [];
    var usedFolders = {};
    var skipped = 0;

    function modUrl(id) {
      return '/api/mods/item?id=' + encodeURIComponent(id);
    }

    function actionUrl(modId, actionId) {
      return (
        '/api/mods/action?id=' +
        encodeURIComponent(modId) +
        '&action=' +
        encodeURIComponent(actionId)
      );
    }

    function fileUrl(modId, path) {
      return (
        '/api/mods/file?id=' +
        encodeURIComponent(modId) +
        '&path=' +
        encodeURIComponent(path)
      );
    }

    var chain = Promise.resolve();
    list.forEach(function (entry, modIndex) {
      if (entry.error || !entry.has_ui) {
        skipped += 1;
        return;
      }
      chain = chain.then(function () {
        return api(modUrl(entry.id)).then(function (mod) {
          var folder = zipModFolder(mod.id, modIndex, usedFolders);
          var root = 'mods/' + folder;
          entries.push({
            name: root + '/mod.json',
            data: JSON.stringify(
              {
                schema: 2,
                id: mod.id,
                name: mod.name,
                version: mod.version || '1.0.0',
                enabled: !!mod.enabled
              },
              null,
              2
            )
          });
          var actions = mod.actions || [];
          var manifestActions = [];
          var usedActions = {};
          var actionChain = Promise.resolve();
          actions.forEach(function (action, actionIndex) {
            actionChain = actionChain.then(function () {
              return api(actionUrl(mod.id, action.id)).then(function (detail) {
                var actionFolder = zipModFolder(
                  detail.id,
                  actionIndex,
                  usedActions
                );
                var actionRoot = root + '/actions/' + actionFolder;
                entries.push({
                  name: actionRoot + '/action.json',
                  data: JSON.stringify(
                    {
                      schema: 1,
                      id: detail.id,
                      name: detail.name,
                      timing: detail.timing,
                      enabled: !!detail.enabled,
                      order: detail.order,
                      boot_delay_minutes: detail.boot_delay_minutes || 0,
                      ui: detail.ui || undefined,
                      capabilities: detail.capabilities
                    },
                    null,
                    2
                  )
                });
                entries.push({
                  name: actionRoot + '/main.lua',
                  data: detail.content || ''
                });
                manifestActions.push({
                  id: detail.id,
                  path: actionRoot,
                  name: detail.name,
                  timing: detail.timing,
                  enabled: !!detail.enabled,
                  order: detail.order
                });
              });
            });
          });

          var manifestFiles = [];
          var fileChain = api(
            '/api/mods/files?id=' + encodeURIComponent(mod.id)
          ).then(function (data) {
            var files = (data && data.files) || [];
            var textFiles = files.filter(function (file) {
              return (
                !file.is_dir &&
                file.editable &&
                file.path !== 'mod.json' &&
                file.path.indexOf('actions/') !== 0
              );
            });
            var hasIndex = textFiles.some(function (file) {
              return file.path === 'web/index.html';
            });
            if (!hasIndex) {
              throw new Error(
                t('web.mod.export_missing_index', { id: mod.id })
              );
            }
            var fileListChain = Promise.resolve();
            textFiles.forEach(function (file) {
              fileListChain = fileListChain.then(function () {
                return api(fileUrl(mod.id, file.path)).then(function (detail) {
                  entries.push({
                    name: root + '/' + file.path,
                    data: detail.content || ''
                  });
                  manifestFiles.push({ path: file.path });
                });
              });
            });
            return fileListChain;
          });

          return Promise.all([actionChain, fileChain]).then(function () {
            manifestMods.push({
              id: mod.id,
              path: root,
              name: mod.name,
              version: mod.version || '1.0.0',
              author: mod.author || t('web.mod.noAuthor'),
              enabled: !!mod.enabled,
              actions: manifestActions,
              files: manifestFiles
            });
          });
        }).catch(function (error) {
          skipped += 1;
          showError(error, t('web.mods.export_one_failed', { id: entry.id }));
        });
      });
    });

    chain
      .then(function () {
        if (!manifestMods.length) {
          toast(t('web.mods.nothing_complete'), 'warn', 9000);
          return;
        }
        var manifest = {
          schema: 2,
          kind: 'linkSlot.mods.zip',
          exported_at: new Date().toISOString(),
          mods: manifestMods
        };
        entries.unshift({
          name: 'manifest.json',
          data: JSON.stringify(manifest, null, 2)
        });
        downloadBlob(
          'linkSlot-mods-' + modsTimestamp() + '.zip',
          buildStoreZip(entries)
        );
        var extra = skipped
          ? t('web.mods.export_skipped', { count: skipped })
          : '';
        toast(
          t('web.mods.exported', { count: manifestMods.length }) + extra,
          'ok',
          6000
        );
      })
      .catch(function (error) {
        showError(error, t('web.mods.export_failed'));
      })
      .then(function () {
        state.modsBusy = false;
        renderModsControls();
      });
  }

  function manifestFromBareModZip(map) {
    var mods = [];
    Object.keys(map).forEach(function (entryName) {
      var match = /^mods\/([^/]+)\/mod\.json$/.exec(entryName);
      if (!match || !zipSafePath(entryName)) return;
      var path = 'mods/' + match[1];
      var meta;
      try {
        meta = JSON.parse(zipText(map[entryName]));
      } catch (error) {
        return;
      }
      var actions = [];
      Object.keys(map).forEach(function (actionName) {
        var actionMatch = new RegExp(
          '^' +
            path.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') +
            '/actions/([^/]+)/action\\.json$'
        ).exec(actionName);
        if (!actionMatch) return;
        var actionPath = path + '/actions/' + actionMatch[1];
        if (!map[actionPath + '/main.lua']) return;
        actions.push({
          path: actionPath,
          id: MOD_ACTION_ID_PATTERN.test(actionMatch[1]) ? actionMatch[1] : undefined
        });
      });
      mods.push({
        path: path,
        name: meta.name,
        version: meta.version,
        enabled: meta.enabled === true,
        actions: actions,
        files: []
      });
    });
    if (!mods.length) {
      throw new Error(t('web.mod.zip_no_manifest'));
    }
    return {
      schema: 2,
      kind: 'linkSlot.mods.zip',
      mods: mods
    };
  }

  // Import writes web/ files through /api/files/upload, whose parent must
  // already exist.  Create every intermediate mod directory first; an existing
  // directory (409) is fine.
  function ensureModDirs(id, files) {
    var dirs = {};
    (files || []).forEach(function (file) {
      var parts = String(file.path || '').split('/');
      parts.pop();
      for (var i = 1; i <= parts.length; i += 1) {
        dirs[parts.slice(0, i).join('/')] = true;
      }
    });
    var chain = Promise.resolve();
    Object.keys(dirs)
      .sort()
      .forEach(function (relative) {
        var parts = relative.split('/');
        var parent =
          'linkSlot/mods/' +
          id +
          (parts.length > 1 ? '/' + parts.slice(0, -1).join('/') : '');
        chain = chain.then(function () {
          return apiWrite('/api/files/mkdir', {
            path: parent,
            name: parts[parts.length - 1]
          }).catch(function () {});
        });
      });
    return chain;
  }

  function importMods(file) {
    if (!isWritable()) {
      toast(t('web.mod.readonly_import'), 'warn');
      return;
    }
    if (state.modsBusy || !file) return;
    if (file.size > MOD_IMPORT_MAX_BYTES) {
      toast(t('web.mod.import_too_big'), 'warn');
      return;
    }
    var name = String(file.name || '').toLowerCase();
    if (name.slice(-5) === '.json' || file.type === 'application/json') {
      toast(t('web.mod.legacy_json'), 'error', 9000);
      return;
    }
    var read = file.arrayBuffer
      ? file.arrayBuffer()
      : new Promise(function (resolve, reject) {
          var reader = new FileReader();
          reader.onload = function () {
            resolve(reader.result);
          };
          reader.onerror = function () {
            reject(new Error(t('web.mod.zip_read_failed')));
          };
          reader.readAsArrayBuffer(file);
        });

    read
      .then(readZipEntries)
      .then(function (entries) {
        var map = zipEntryMap(entries);
        var used = {};
        used['manifest.json'] = true;
        var manifestEntry = map['manifest.json'];
        var manifest;
        if (!manifestEntry) {
          manifest = manifestFromBareModZip(map);
        } else {
          try {
            manifest = JSON.parse(zipText(manifestEntry));
          } catch (error) {
            throw new Error(t('web.mod.manifest_invalid'));
          }
          if (manifest.schema !== 2 || manifest.kind !== 'linkSlot.mods.zip') {
            throw new Error(t('web.mod.manifest_schema'));
          }
          if (!Array.isArray(manifest.mods)) {
            throw new Error(t('web.mod.manifest_no_mods'));
          }
          if (manifest.mods.length > 64) {
            throw new Error(t('web.mod.import_too_many'));
          }
        }

        var imported = [];
        var invalid = 0;
        manifest.mods.forEach(function (raw) {
          var path =
            typeof raw.path === 'string' ? raw.path.replace(/\/+$/, '') : '';
          if (!zipSafePath(path) || path.indexOf('mods/') !== 0) {
            invalid += 1;
            return;
          }
          var modEntry = map[path + '/mod.json'];
          if (!modEntry) {
            invalid += 1;
            return;
          }
          var modMeta;
          try {
            modMeta = JSON.parse(zipText(modEntry));
          } catch (error) {
            invalid += 1;
            return;
          }
          var modName =
            typeof modMeta.name === 'string' ? modMeta.name.trim() : '';
          var modVersion =
            typeof modMeta.version === 'string' && modMeta.version.trim()
              ? modMeta.version.trim()
              : '1.0.0';
          var modAuthor =
            typeof modMeta.author === 'string' ? modMeta.author.trim() : '';
          if (
            !modName ||
            modName.length > 64 ||
            Number(modMeta.schema) !== 2 ||
            modVersionProblem(modVersion)
          ) {
            invalid += 1;
            return;
          }
          if (!map[path + '/web/index.html']) {
            invalid += 1;
            return;
          }
          var declaredId =
            typeof modMeta.id === 'string'
              ? modMeta.id.trim()
              : typeof raw.id === 'string'
                ? raw.id.trim()
                : '';
          var pathId = path.slice('mods/'.length);
          if (declaredId && !MOD_ACTION_ID_PATTERN.test(declaredId)) {
            invalid += 1;
            return;
          }
          var modId = declaredId || pathId;
          if (!MOD_ACTION_ID_PATTERN.test(modId)) {
            invalid += 1;
            return;
          }
          var existing = null;
          var knownMods = state.mods || [];
          for (var known = 0; known < knownMods.length; known += 1) {
            if (knownMods[known].id === modId) {
              existing = knownMods[known];
              break;
            }
          }

          var rawActions = Array.isArray(raw.actions) ? raw.actions : [];
          var actions = [];
          rawActions.forEach(function (actionRaw) {
            var actionPath =
              typeof actionRaw.path === 'string'
                ? actionRaw.path.replace(/\/+$/, '')
                : '';
            if (
              !zipSafePath(actionPath) ||
              actionPath.indexOf(path + '/actions/') !== 0
            ) {
              invalid += 1;
              return;
            }
            var actionEntry = map[actionPath + '/action.json'];
            var mainEntry = map[actionPath + '/main.lua'];
            if (!actionEntry || !mainEntry) {
              invalid += 1;
              return;
            }
            var actionId =
              typeof actionRaw.id === 'string' ? actionRaw.id.trim() : '';
            if (!MOD_ACTION_ID_PATTERN.test(actionId)) {
              actionId = actionPath.split('/').pop();
            }
            if (!MOD_ACTION_ID_PATTERN.test(actionId)) {
              invalid += 1;
              return;
            }
            var actionMeta;
            try {
              actionMeta = JSON.parse(zipText(actionEntry));
            } catch (error) {
              invalid += 1;
              return;
            }
            var actionName =
              typeof actionMeta.name === 'string'
                ? actionMeta.name.trim()
                : '';
            var timing = actionMeta.timing;
            var content = zipText(mainEntry);
            var order = Number(actionMeta.order);
            if (!isFinite(order) || Math.floor(order) !== order) order = 100;
            var bootDelay = Number(actionMeta.boot_delay_minutes);
            if (
              !isFinite(bootDelay) ||
              Math.floor(bootDelay) !== bootDelay ||
              bootDelay < 0 ||
              bootDelay > 1440
            ) {
              bootDelay = 0;
            }
            if (
              !actionName ||
              actionName.length > 64 ||
              MOD_TIMINGS.indexOf(timing) < 0 ||
              Number(actionMeta.schema) !== 1 ||
              utf8Bytes(content) > MOD_MAX_SCRIPT_BYTES ||
              order < -9999 ||
              order > 9999
            ) {
              invalid += 1;
              return;
            }
            used[actionPath + '/action.json'] = true;
            used[actionPath + '/main.lua'] = true;
            actions.push({
              id: actionId,
              name: actionName,
              timing: timing,
              enabled: actionMeta.enabled !== false,
              order: order,
              boot_delay_minutes: bootDelay,
              content: content,
              ui: actionMeta.ui || null,
              capabilities: Array.isArray(actionMeta.capabilities)
                ? actionMeta.capabilities
                : undefined
            });
          });

          var declaredFiles = Array.isArray(raw.files) ? raw.files : [];
          var filePaths = [];
          declaredFiles.forEach(function (fileRaw) {
            if (!fileRaw || typeof fileRaw.path !== 'string') return;
            if (fileRaw.path === 'config.json' && existing) return;
            filePaths.push(fileRaw.path);
          });
          Object.keys(map).forEach(function (entryName) {
            if (entryName.slice(-1) === '/') return;
            if (entryName.indexOf(path + '/') !== 0) return;
            var relative = entryName.slice(path.length + 1);
            if (relative === 'mod.json') {
              return;
            }
            if (isBinaryRelative(relative)) {
              filePaths.push(relative);
              return;
            }
            if (relative.indexOf('actions/') === 0) {
              return;
            }
            if (relative === 'config.json') {
              // Keep the user's settings when upgrading an existing id.  A new
              // mod still gets the package's initial config.
              if (!existing) filePaths.push(relative);
              return;
            }
            if (
              relative === 'web/index.html' ||
              relative.indexOf('web/') === 0 ||
              relative === 'README.md' ||
              relative === 'readme.md' ||
              relative === 'sync-chip.png' ||
              relative === 'theme.txt' ||
              isBinaryRelative(relative)
            ) {
              filePaths.push(relative);
            }
          });
          var files = [];
          var seen = {};
          filePaths.forEach(function (relative) {
            if (!zipSafePath(relative) || seen[relative]) return;
            seen[relative] = true;
            var entry = map[path + '/' + relative];
            if (!entry) return;
            used[path + '/' + relative] = true;
            if (isBinaryRelative(relative)) {
              files.push({ path: relative, image: entry.data });
            } else {
              files.push({ path: relative, content: zipText(entry) });
            }
          });
          used[path + '/mod.json'] = true;
          imported.push({
            id: modId,
            existing: existing,
            name: modName,
            version: modVersion,
            author: modAuthor,
            enabled: modMeta.enabled === true,
            actions: actions,
            files: files
          });
        });

        if (!imported.length) {
          throw new Error(t('web.mod.zip_no_mod'));
        }
        var updates = 0;
        for (var updateIndex = 0; updateIndex < imported.length; updateIndex += 1) {
          if (imported[updateIndex].existing) updates += 1;
        }
        var intro = updates
          ? t('web.mod.import_confirm_update', {
              count: imported.length,
              updates: updates
            })
          : t('web.mod.import_confirm_new', { count: imported.length });
        if (invalid) {
          intro += t('web.mod.import_confirm_invalid', { count: invalid });
        }
        if (!window.confirm(intro)) return;

        state.modsBusy = true;
        renderModsControls();
        var ok = 0;
        var failed = 0;
        var actionOk = 0;
        var fileOk = 0;
        var stickerOk = 0;
        var firstError = null;
        var chain = Promise.resolve();
        imported.forEach(function (mod) {
          chain = chain.then(function () {
            return apiWrite('/api/mods/item', {
              id: mod.id,
              allow_create: true,
              name: mod.name,
              version: mod.version,
              author: mod.author || '',
              enabled: mod.existing ? mod.existing.enabled : mod.enabled
            })
              .then(function (created) {
                var childChain = Promise.resolve();
                mod.actions.forEach(function (action) {
                  childChain = childChain
                    .then(function () {
                      return apiWrite('/api/mods/action', {
                        id: created.id,
                        action_id: action.id || undefined,
                        name: action.name,
                        timing: action.timing,
                        enabled: action.enabled,
                        order: action.order,
                        boot_delay_minutes: action.boot_delay_minutes || 0,
                        content: action.content,
                        ui: action.ui || undefined,
                        capabilities: action.capabilities
                      }).then(function () {
                        actionOk += 1;
                      });
                    })
                    .catch(function (error) {
                      failed += 1;
                      if (!firstError) firstError = error;
                    });
                });
                childChain = childChain.then(function () {
                  return ensureModDirs(created.id, mod.files);
                });
                mod.files.forEach(function (file) {
                  childChain = childChain
                    .then(function () {
                      // The raw upload endpoint overwrites an existing page or
                      // sticker without requiring a revision.  The text-file
                      // revision path is for the editable Files page, and using
                      // it here broke every upgrade of an existing mod.
                      var body = file.image
                        ? file.image
                        : new TextEncoder().encode(file.content || '');
                      return fetch(
                        '/api/files/upload?path=' +
                          encodePath('linkSlot/mods/' + created.id + '/' + file.path),
                        {
                          method: 'POST',
                          headers: { 'X-Slot-Web': '1' },
                          body: body
                        }
                      ).then(function (response) {
                        if (!response.ok) {
                          return response.text().then(function (text) {
                            throw new Error(text || t('web.mod.file_save_failed'));
                          });
                        }
                        if (file.image) stickerOk += 1;
                        fileOk += 1;
                      });
                    })
                    .catch(function (error) {
                      failed += 1;
                      if (!firstError) firstError = error;
                    });
                });
                return childChain.then(function () {
                  ok += 1;
                });
              })
              .catch(function (error) {
                failed += 1;
                if (!firstError) firstError = error;
              });
          });
        });
        return chain
          .then(function () {
            var parts = [
              t('web.mod.import_ok', { count: ok }),
              t('web.mod.import_actions', { count: actionOk }),
              t('web.mod.import_files', { count: fileOk }),
              t('web.mod.import_stickers', { count: stickerOk })
            ];
            if (invalid) parts.push(t('web.mod.import_skipped', { count: invalid }));
            if (failed) parts.push(t('web.mod.import_failed', { count: failed }));
            toast(
              t('web.mod.import_done', {
                parts: parts.join(t('web.common.list_separator'))
              }),
              failed ? 'warn' : 'ok',
              9000
            );
            if (failed && firstError) {
              showError(firstError, t('web.mod.import_partial_failed'));
            }
            return loadMods();
          })
          .then(function () {
            state.modsBusy = false;
            renderModsControls();
          });
      })
      .catch(function (error) {
        state.modsBusy = false;
        renderModsControls();
        showError(error, t('web.mod.zip_import_failed'));
      });
  }


  var MOD_ZIP_MAX_ENTRIES = 512;
  var MOD_ZIP_MAX_ENTRY = 16 * 1024 * 1024;
  var MOD_ZIP_MAX_TOTAL = 64 * 1024 * 1024;
  var zipCrcTable = null;

  function zipCrc32(bytes) {
    if (!zipCrcTable) {
      zipCrcTable = new Uint32Array(256);
      for (var n = 0; n < 256; n += 1) {
        var c = n;
        for (var k = 0; k < 8; k += 1) {
          c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        }
        zipCrcTable[n] = c >>> 0;
      }
    }
    var crc = 0xffffffff;
    for (var i = 0; i < bytes.length; i += 1) {
      crc = zipCrcTable[(crc ^ bytes[i]) & 0xff] ^ (crc >>> 8);
    }
    return (crc ^ 0xffffffff) >>> 0;
  }

  function zipDosTime(date) {
    var year = date.getFullYear();
    if (year < 1980) return { time: 0, date: 0x21 };
    if (year > 2107) year = 2107;
    return {
      time:
        (date.getHours() << 11) |
        (date.getMinutes() << 5) |
        Math.floor(date.getSeconds() / 2),
      date: ((year - 1980) << 9) | ((date.getMonth() + 1) << 5) | date.getDate()
    };
  }

  function zipUtf8(text) {
    return new TextEncoder().encode(String(text));
  }

  function buildStoreZip(entries) {
    var encoder = new TextEncoder();
    var parts = [];
    var central = [];
    var offset = 0;
    var stamp = zipDosTime(new Date());
    entries.forEach(function (entry) {
      var name = encoder.encode(entry.name);
      var data =
        entry.data instanceof Uint8Array ? entry.data : encoder.encode(String(entry.data || ''));
      var crc = zipCrc32(data);
      var local = new Uint8Array(30 + name.length + data.length);
      var view = new DataView(local.buffer);
      view.setUint32(0, 0x04034b50, true);
      view.setUint16(4, 20, true);
      view.setUint16(6, 0x0800, true);
      view.setUint16(8, 0, true);
      view.setUint16(10, stamp.time, true);
      view.setUint16(12, stamp.date, true);
      view.setUint32(14, crc, true);
      view.setUint32(18, data.length, true);
      view.setUint32(22, data.length, true);
      view.setUint16(26, name.length, true);
      view.setUint16(28, 0, true);
      local.set(name, 30);
      local.set(data, 30 + name.length);
      parts.push(local);
      central.push({ name: name, crc: crc, size: data.length, offset: offset });
      offset += local.length;
    });

    var centralOffset = offset;
    var centralParts = [];
    central.forEach(function (item) {
      var entry = new Uint8Array(46 + item.name.length);
      var view = new DataView(entry.buffer);
      view.setUint32(0, 0x02014b50, true);
      view.setUint16(4, 20, true);
      view.setUint16(6, 20, true);
      view.setUint16(8, 0x0800, true);
      view.setUint16(10, 0, true);
      view.setUint16(12, stamp.time, true);
      view.setUint16(14, stamp.date, true);
      view.setUint32(16, item.crc, true);
      view.setUint32(20, item.size, true);
      view.setUint32(24, item.size, true);
      view.setUint16(28, item.name.length, true);
      view.setUint16(30, 0, true);
      view.setUint16(32, 0, true);
      view.setUint16(34, 0, true);
      view.setUint16(36, 0, true);
      view.setUint32(38, 0, true);
      view.setUint32(42, item.offset, true);
      entry.set(item.name, 46);
      centralParts.push(entry);
    });

    var centralSize = centralParts.reduce(function (sum, part) {
      return sum + part.length;
    }, 0);
    var eocd = new Uint8Array(22);
    var end = new DataView(eocd.buffer);
    end.setUint32(0, 0x06054b50, true);
    end.setUint16(4, 0, true);
    end.setUint16(6, 0, true);
    end.setUint16(8, central.length, true);
    end.setUint16(10, central.length, true);
    end.setUint32(12, centralSize, true);
    end.setUint32(16, centralOffset, true);
    end.setUint16(20, 0, true);

    return new Blob(parts.concat(centralParts, [eocd]), { type: 'application/zip' });
  }

  function zipU16(view, pos) {
    if (pos + 2 > view.byteLength) throw new Error(t('web.mod.zip_damaged'));
    return view.getUint16(pos, true);
  }

  function zipU32(view, pos) {
    if (pos + 4 > view.byteLength) throw new Error(t('web.mod.zip_damaged'));
    return view.getUint32(pos, true);
  }

  function zipSafePath(name) {
    if (!name || name.charAt(0) === '/' || name.indexOf('\\') >= 0 || name.indexOf('\0') >= 0) {
      return false;
    }
    var parts = name.split('/');
    for (var i = 0; i < parts.length; i += 1) {
      if (parts[i] === '.' || parts[i] === '..') return false;
    }
    return true;
  }

  function zipInflateEntry(bytes) {
    return new Promise(function (resolve, reject) {
      if (typeof DecompressionStream !== 'function') {
        reject(
          new Error(
            t('web.mod.zip_deflate_unsupported')
          )
        );
        return;
      }
      var stream;
      try {
        stream = new Blob([bytes])
          .stream()
          .pipeThrough(new DecompressionStream('deflate-raw'));
      } catch (error) {
        reject(
          new Error(
            t('web.mod.zip_raw_unsupported')
          )
        );
        return;
      }
      new Response(stream)
        .arrayBuffer()
        .then(function (buffer) {
          resolve(new Uint8Array(buffer));
        })
        .catch(function () {
          reject(new Error(t('web.mod.zip_inflate_failed')));
        });
    });
  }

  function readZipEntries(buffer) {
    try {
      var bytes = new Uint8Array(buffer);
      if (bytes.length > MOD_IMPORT_MAX_BYTES) {
        throw new Error(t('web.mod.zip_too_big'));
      }
      if (bytes.length < 22) throw new Error(t('web.mod.zip_not_zip'));
      var view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
      var eocd = -1;
      var first = Math.max(0, bytes.length - 22 - 0xffff);
      for (var pos = bytes.length - 22; pos >= first; pos -= 1) {
        if (zipU32(view, pos) === 0x06054b50) {
          eocd = pos;
          break;
        }
      }
      if (eocd < 0) throw new Error(t('web.mod.zip_no_eocd'));
      var disk = zipU16(view, eocd + 4);
      var cdDisk = zipU16(view, eocd + 6);
      var entriesThisDisk = zipU16(view, eocd + 8);
      var total = zipU16(view, eocd + 10);
      var cdSize = zipU32(view, eocd + 12);
      var cdOffset = zipU32(view, eocd + 16);
      if (disk !== 0 || cdDisk !== 0 || entriesThisDisk !== total) {
        throw new Error(t('web.mod.zip_multi_volume'));
      }
      if (total > MOD_ZIP_MAX_ENTRIES) throw new Error(t('web.mod.zip_too_many_entries'));
      if (cdOffset + cdSize > eocd) throw new Error(t('web.mod.zip_central_out_of_bounds'));

      var metas = [];
      var centralPos = cdOffset;
      var totalSize = 0;
      for (var i = 0; i < total; i += 1) {
        if (zipU32(view, centralPos) !== 0x02014b50) {
          throw new Error(t('web.mod.zip_central_signature'));
        }
        var flags = zipU16(view, centralPos + 8);
        var method = zipU16(view, centralPos + 10);
        var crc = zipU32(view, centralPos + 16);
        var compressedSize = zipU32(view, centralPos + 20);
        var uncompressedSize = zipU32(view, centralPos + 24);
        var nameLength = zipU16(view, centralPos + 28);
        var extraLength = zipU16(view, centralPos + 30);
        var commentLength = zipU16(view, centralPos + 32);
        var localOffset = zipU32(view, centralPos + 42);
        if (flags & 1) throw new Error(t('web.mod.zip_encrypted'));
        if (method !== 0 && method !== 8) throw new Error(t('web.mod.zip_method_unsupported'));
        if (uncompressedSize > MOD_ZIP_MAX_ENTRY) throw new Error(t('web.mod.zip_entry_too_big'));
        totalSize += uncompressedSize;
        if (totalSize > MOD_ZIP_MAX_TOTAL) throw new Error(t('web.mod.zip_total_too_big'));
        var nameStart = centralPos + 46;
        var nameEnd = nameStart + nameLength;
        if (nameEnd > bytes.length) throw new Error(t('web.mod.zip_name_out_of_bounds'));
        var name = new TextDecoder('utf-8', { fatal: false }).decode(
          bytes.subarray(nameStart, nameEnd)
        );
        if (!zipSafePath(name)) throw new Error(t('web.mod.zip_unsafe_path'));

        if (localOffset + 30 > bytes.length) throw new Error(t('web.mod.zip_local_out_of_bounds'));
        if (zipU32(view, localOffset) !== 0x04034b50) {
          throw new Error(t('web.mod.zip_local_signature'));
        }
        var localNameLength = zipU16(view, localOffset + 26);
        var localExtraLength = zipU16(view, localOffset + 28);
        var dataStart = localOffset + 30 + localNameLength + localExtraLength;
        var dataEnd = dataStart + compressedSize;
        if (dataEnd > bytes.length) throw new Error(t('web.mod.zip_data_out_of_bounds'));
        metas.push({
          name: name,
          method: method,
          crc: crc,
          size: uncompressedSize,
          data: bytes.subarray(dataStart, dataEnd)
        });
        centralPos += 46 + nameLength + extraLength + commentLength;
      }

      var chain = Promise.resolve([]);
      metas.forEach(function (meta) {
        chain = chain.then(function (out) {
          var content =
            meta.method === 0 ? Promise.resolve(meta.data) : zipInflateEntry(meta.data);
          return content.then(function (data) {
            if (data.length !== meta.size) throw new Error(t('web.mod.zip_size_mismatch'));
            if (zipCrc32(data) !== meta.crc) throw new Error(t('web.mod.zip_crc_mismatch'));
            out.push({ name: meta.name, data: data });
            return out;
          });
        });
      });
      return chain;
    } catch (error) {
      return Promise.reject(error);
    }
  }

  function zipText(entry) {
    return new TextDecoder('utf-8', { fatal: false }).decode(entry.data);
  }

  function isBinaryRelative(relative) {
    return (
      relative === 'sticker.png' ||
      relative === 'sync-chip.png' ||
      /^sync-pcb-[a-z0-9-]+\.png$/.test(relative) ||
      relative === 'wallpaper.png' ||
      /^slot_back_[a-z0-9]+\.png$/.test(relative) ||
      /^font\.(otf|ttf|ttc)$/.test(relative) ||
      /^actions\/[^/]+\/sticker\.png$/.test(relative)
    );
  }

  function zipEntryMap(entries) {
    var map = {};
    entries.forEach(function (entry) {
      map[entry.name] = entry;
    });
    return map;
  }

  function zipModFolder(id, index, used) {
    var base = String(id || '')
      .replace(/[^A-Za-z0-9._-]/g, '_')
      .replace(/^\.+$/, '');
    if (!base) base = 'mod-' + (index + 1);
    var folder = base;
    var suffix = 1;
    while (used[folder]) {
      suffix += 1;
      folder = base + '-' + suffix;
    }
    used[folder] = true;
    return folder;
  }

  function bindMods() {
    if (!$('modList')) return;

    $('closeModDetail').addEventListener('click', closeModDetail);
    $('uninstallMod').addEventListener('click', uninstallMod);
    $('openModUi').addEventListener('click', openModUi);
    $('closeModUi').addEventListener('click', closeModUi);
    var uiDialog = $('modUiDialog');
    if (uiDialog) {
      uiDialog.addEventListener('click', function (event) {
        if (event.target === uiDialog) closeModUi();
      });
      uiDialog.addEventListener('close', function () {
        state.modUiMod = null;
      });
    }
    var uiFrame = $('modUiFrame');
    if (uiFrame) {
      uiFrame.addEventListener('load', sendModUiInit);
    }
    var detailDialog = $('modDetailDialog');
    if (detailDialog) {
      detailDialog.addEventListener('click', function (event) {
        if (event.target === detailDialog) closeModDetail();
      });
      detailDialog.addEventListener('close', function () {
        state.selectedMod = null;
        closeModUi();
      });
    }

    $('modImport').addEventListener('click', function () {
      if (state.modsBusy) return;
      $('modImportFile').click();
    });
    $('modImportFile').addEventListener('change', function () {
      var file = this.files && this.files[0];
      this.value = '';
      if (file) importMods(file);
    });
    $('modExport').addEventListener('click', exportMods);
    $('refreshMods').addEventListener('click', function () {
      loadMods();
    });

    $('modList').addEventListener('click', function (event) {
      // Group headers fold their section instead of opening a mod.
      var group = event.target.closest('[data-mod-group]');
      if (group) {
        var key = group.getAttribute('data-mod-group');
        state.modGroupsClosed[key] = !state.modGroupsClosed[key];
        renderMods();
        return;
      }
      if (event.target.closest('input[data-mod-toggle]')) return;
      if (event.target.closest('label')) return;
      var row = event.target.closest('[data-mod-id]');
      if (!row) return;
      openModDetail(row.getAttribute('data-mod-id')).catch(function () {});
    });
    $('modList').addEventListener('change', function (event) {
      var checkbox = event.target.closest('[data-mod-toggle]');
      if (!checkbox) return;
      toggleMod(
        checkbox.getAttribute('data-mod-toggle'),
        checkbox.checked,
        checkbox
      );
    });

    window.addEventListener('message', handleModUiMessage);
    renderModsControls();
  }


  // ---------------------------------------------------------------- 网络页

  function loadNetworkStatus() {
    return api('/api/network')
      .then(function (network) {
        renderNetworkStatus(network);
        state.networkStatus = network;
        state.savedNetworks = (network && network.saved) || [];
        renderSavedNetworks();
        if (state.networks) renderNetworks();
      })
      .catch(function (error) {
        renderNetworkStatus({ connected: false, ssid: null, ip: null });
        $('netState').textContent = t('web.overview.read_failed');
        $('netState').className = 'danger';
        showError(error, t('web.network.read_failed'));
      });
  }

  function renderNetworkStatus(network) {
    network = network || {};
    if (network.connected) {
      $('netState').textContent = t('web.overview.connected');
      $('netState').className = 'ok';
      $('netSsid').textContent = network.ssid || '—';
      $('netIp').textContent = network.ip || t('web.overview.no_ipv4');
    } else {
      $('netState').textContent = t('web.overview.disconnected');
      $('netState').className = 'warn';
      $('netSsid').textContent = '—';
      $('netIp').textContent = '—';
    }
  }

  // ------------------------------------------------------------ 跨版本联机
  //
  // The device asks; this block is where the player changes the policy and
  // repairs the list.  Both sides read-modify-write the same file, so a verdict
  // written mid-session and a change here cannot undo each other.

  function linkTrustTime(stamp) {
    if (!stamp) return '—';
    var date = new Date(Number(stamp) * 1000);
    if (isNaN(date.getTime())) return '—';
    return (
      date.getFullYear() +
      '-' +
      pad2(date.getMonth() + 1) +
      '-' +
      pad2(date.getDate()) +
      ' ' +
      pad2(date.getHours()) +
      ':' +
      pad2(date.getMinutes())
    );
  }

  function loadLinkTrust() {
    if (!$('linkTrustList')) return Promise.resolve();
    return api('/api/link/trust')
      .then(renderLinkTrust)
      .catch(function (error) {
        showError(error, t('web.settings.linkError'));
      });
  }

  function renderLinkTrust(data) {
    var trust = data || { policy: 'ask', pairs: [] };
    state.linkTrust = trust;
    if ($('linkPolicy')) $('linkPolicy').value = trust.policy || 'ask';
    var container = $('linkTrustList');
    if (!container) return;
    var pairs = trust.pairs || [];
    if (!pairs.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.settings.linkEmpty')) + '</div>';
      return;
    }
    var html = [];
    for (var index = 0; index < pairs.length; index += 1) {
      var pair = pairs[index];
      var stateLabel =
        pair.state === 'allowed'
          ? t('web.settings.linkAllowed')
          : pair.state === 'blocked'
            ? t('web.settings.linkBlocked')
            : t('web.settings.linkPending');
      var evidence;
      if (pair.outcome === 'data') {
        evidence = t('web.settings.linkData', {
          kb: Math.max(1, Math.round((Number(pair.last_bytes) || 0) / 1024))
        });
      } else if (pair.outcome) {
        evidence = t('web.settings.linkNoData');
      } else {
        evidence = t('web.settings.linkNoAttempt');
      }
      var label = pair.note || pair.a.slice(0, 8) + ' ↔ ' + pair.b.slice(0, 8);
      var key = pair.a + ':' + pair.b;
      var actions = '';
      if (pair.state !== 'allowed') {
        actions +=
          '<button class="btn small" type="button" data-link-pair="' +
          esc(key) +
          '" data-link-state="allowed">' +
          esc(t('web.settings.linkAllow')) +
          '</button>';
      }
      if (pair.state !== 'blocked') {
        actions +=
          '<button class="btn ghost small danger" type="button" data-link-pair="' +
          esc(key) +
          '" data-link-state="blocked">' +
          esc(t('web.settings.linkBlock')) +
          '</button>';
      }
      actions +=
        '<button class="btn ghost small danger" type="button" data-link-pair="' +
        esc(key) +
        '" data-link-state="delete">' +
        esc(t('web.settings.linkDelete')) +
        '</button>';
      html.push(
        '<div class="net-item"><div class="grow"><b>' +
          esc(label) +
          '</b><div class="net-sub">' +
          esc(stateLabel) +
          ' · ' +
          esc(evidence) +
          ' · ' +
          esc(linkTrustTime(pair.last_at)) +
          ' · ' +
          esc(t('web.settings.linkAttempts', { n: pair.attempts || 0 })) +
          '</div></div><span class="net-actions">' +
          actions +
          '</span></div>'
      );
    }
    container.innerHTML = html.join('');
  }

  function saveLinkPolicy() {
    var select = $('linkPolicy');
    if (!select) return;
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    apiWrite('/api/link/trust', { policy: select.value }, 'PUT')
      .then(function (data) {
        renderLinkTrust(data);
        toast(t('web.settings.linkSaved'), 'ok');
      })
      .catch(function (error) {
        showError(error, t('web.settings.linkError'));
      });
  }

  function saveLinkPair(key, action) {
    var parts = (key || '').split(':');
    if (parts.length !== 2) return;
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    apiWrite('/api/link/trust/entry', {
      a: parts[0],
      b: parts[1],
      state: action
    })
      .then(function (data) {
        renderLinkTrust(data);
        toast(t('web.settings.linkSaved'), 'ok');
      })
      .catch(function (error) {
        showError(error, t('web.settings.linkError'));
      });
  }

  function bindLinkTrust() {
    var select = $('linkPolicy');
    if (select) select.addEventListener('change', saveLinkPolicy);
    var list = $('linkTrustList');
    if (!list) return;
    list.addEventListener('click', function (event) {
      var button = event.target.closest
        ? event.target.closest('[data-link-pair]')
        : null;
      if (!button) return;
      saveLinkPair(
        button.getAttribute('data-link-pair'),
        button.getAttribute('data-link-state')
      );
    });
  }

  function signalBars(signal) {
    var strength = 1;
    if (signal >= -55) strength = 5;
    else if (signal >= -65) strength = 4;
    else if (signal >= -75) strength = 3;
    else if (signal >= -85) strength = 2;
    var color = strength <= 2 ? ' bad' : strength === 3 ? ' weak' : '';
    var html = '<span class="signal" title="' + esc(String(signal)) + ' dBm">';
    for (var index = 1; index <= 5; index += 1) {
      html +=
        '<i class="' + (index <= strength ? 'on' + color : '') + '"></i>';
    }
    return html + '</span>';
  }

  function renderSavedNetworks() {
    var saved = state.savedNetworks || [];
    var container = $('savedList');
    if (!container) return;
    if (!saved.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.network.savedEmpty')) + '</div>';
      return;
    }
    var currentSsid =
      state.networkStatus && state.networkStatus.connected
        ? state.networkStatus.ssid
        : '';
    var html = [];
    for (var index = 0; index < saved.length; index += 1) {
      var network = saved[index];
      var isCurrent = !!(network.ssid && network.ssid === currentSsid);
      var current = isCurrent ? ' · ' + esc(t('web.network.connected_tag')) : '';
      var ssid = esc(network.ssid || '');
      html.push(
        '<div class="net-item' +
          (isCurrent ? ' connected' : '') +
          '"><div class="grow"><b>' +
          ssid +
          '</b><div class="net-sub">' + esc(t('web.network.saved_label')) + ' · ' +
          esc(network.password_set ? t('web.network.secure') : t('web.network.open')) +
          current +
          '</div></div><span class="net-actions">' +
          '<button class="btn small" type="button" data-action="pick-saved-wifi" data-ssid="' +
          ssid +
          '">' + esc(t('web.network.connect')) + '</button>' +
          '<button class="btn ghost small danger" type="button" data-action="forget-wifi" data-ssid="' +
          ssid + '"' +
          (isCurrent ? ' data-network-current="1" disabled' : '') +
          ' title="' + esc(isCurrent ? t('web.network.forgetCurrent') : t('web.network.forget')) +
          '">' + esc(t('web.network.forget')) + '</button>' +
          '</span></div>'
      );
    }
    container.innerHTML = html.join('');
  }

  function renderNetworks() {    var networks = state.networks || [];
    var container = $('netList');
    if (!networks.length) {
      container.innerHTML =
        '<div class="empty">' + esc(t('web.network.none')) + '</div>';
      return;
    }
    var currentSsid = state.status && state.status.network ? state.status.network.ssid : '';
    var html = [];
    for (var index = 0; index < networks.length; index += 1) {
      var network = networks[index];
      var connectedClass = network.ssid && network.ssid === currentSsid ? ' connected' : '';
      html.push(
        '<div class="net-item' +
          connectedClass +
          '">' +
          signalBars(network.signal) +
          '<div class="grow"><b>' +
          esc(network.ssid || t('web.network.hidden')) +
          '</b><div class="net-sub">' +
          esc(network.secured ? t('web.network.secured') : t('web.network.open_network')) +
          ' · ' +
          esc(String(network.signal)) +
          ' dBm' +
          (connectedClass ? ' · ' + esc(t('web.network.connected_tag')) : '') +
          '</div></div>' +
          '<button class="btn small" type="button" data-action="pick-wifi" data-ssid="' +
          esc(network.ssid || '') +
          '">' + esc(t('web.network.choose')) + '</button>' +
          '</div>'
      );
    }
    container.innerHTML = html.join('');
  }

  function bindScan() {
    $('scanBtn').addEventListener('click', function () {
      if (state.scanBusy) return;
      var button = $('scanBtn');
      state.scanBusy = true;
      button.disabled = true;
      button.textContent = t('web.network.scanning');
      $('scanHint').textContent = t('web.network.scanning_hint');
      api('/api/network/scan')
        .then(function (data) {
          state.networks = (data && data.networks) || [];
          renderNetworks();
          $('scanHint').textContent = t('web.network.found', {
            count: state.networks.length
          });
        })
        .catch(function (error) {
          $('scanHint').textContent = t('web.network.scan_failed');
          showError(error, t('web.network.scan_error'));
        })
        .then(function () {
          state.scanBusy = false;
          button.disabled = false;
          button.textContent = t('web.network.scan');
        });
    });
  }

  // ---------------------------------------------------------------- 事件

  /// 当前子 tab 的平台（背景图/遮罩/以后别的机种设置都按它取）。
  function platformNow() {
    return state.platformTab || 'GBA';
  }

  /// 平台子 tab 的来源：/api/masks 的机种列表（装了街机包才会出现 ARCADE /
  /// NEOGEO），加载失败时退回内置六台。
  function platformTabs() {
    var list = (masks.rows || []).map(function (row) { return row.platform; });
    return list.length ? list : ['GBA', 'GB', 'GBC', 'FC', 'SFC', 'MD'];
  }

  function renderPlatformTabs() {
    var host = $('platformTabs');
    if (!host) return;
    host.textContent = '';
    platformTabs().forEach(function (platform) {
      var button = document.createElement('button');
      button.className = 'btn small';
      button.type = 'button';
      button.setAttribute('role', 'tab');
      button.setAttribute('data-platform-tab', platform);
      button.setAttribute('aria-selected', platformNow() === platform ? 'true' : 'false');
      button.textContent = platform;
      host.appendChild(button);
    });
    renderFcSettingsCard();
  }

  /// FC 专属的模拟器设置（无精灵限制）：只有平台子 tab 选中 FC 时出现。
  function renderFcSettingsCard() {
    var card = $('fcSettingsCard');
    if (card) card.hidden = platformNow() !== 'FC';
  }

  function selectPlatformTab(platform) {
    state.platformTab = platform;
    masks.platform = platform;
    var work = maskWork(platform);
    if (!work.name) work.name = maskNextName(platform);
    renderPlatformTabs();
    renderBackdropCard();
    renderMaskEditor();
  }

  /// 只画当前平台那一行背景图（上传/删除按钮沿用 data-backdrop-* 委托）。
  function renderBackdropCard() {
    var container = $('backdropList');
    if (!container) return;
    var platform = platformNow();
    var rows = state.backdropRows || [];
    var row = null;
    for (var i = 0; i < rows.length; i += 1) {
      if (rows[i].platform === platform) { row = rows[i]; break; }
    }
    container.textContent = '';
    if (!row) {
      var empty = document.createElement('div');
      empty.className = 'empty';
      empty.textContent = t('web.settings.backdropsEmpty', { platform: platform });
      container.appendChild(empty);
      return;
    }
    var item = document.createElement('div');
    item.className = 'net-item';
    var preview = document.createElement('div');
    preview.className = 'grow';
    var title = document.createElement('b');
    title.textContent = row.platform;
    var stateEl = document.createElement('div');
    stateEl.className = 'net-sub';
    stateEl.textContent = row.configured
      ? t('web.settings.backdropsSet')
      : t('web.settings.backdropsDefault');
    preview.appendChild(title);
    preview.appendChild(stateEl);
    item.appendChild(preview);
    if (row.configured) {
      var image = document.createElement('img');
      image.alt = row.platform;
      image.className = 'backdrop-thumb';
      image.src = '/api/files/view?path=' + encodePath(row.path) + '&v=' + Date.now();
      item.appendChild(image);
    }
    var upload = document.createElement('button');
    upload.className = 'btn small';
    upload.type = 'button';
    upload.textContent = t('web.settings.backdropsUpload');
    upload.setAttribute('data-backdrop-upload', row.platform);
    item.appendChild(upload);
    if (row.configured) {
      var remove = document.createElement('button');
      remove.className = 'btn danger small';
      remove.type = 'button';
      remove.textContent = t('web.settings.backdropsDelete');
      remove.setAttribute('data-backdrop-delete', row.platform);
      item.appendChild(remove);
    }
    container.appendChild(item);
  }

  function renderBackdrops(data) {
    var container = $('backdropList');
    if (!container) return;
    state.backdropRows = (data && data.platforms) || [];
    renderBackdropCard();
  }

  function loadBackdrops() {
    var container = $('backdropList');
    if (!container) return Promise.resolve();
    return api('/api/backdrops')
      .then(renderBackdrops)
      .catch(function (error) {
        container.textContent = t('web.settings.backdropsFailed', {
          message: (error && error.message) || ''
        });
      });
  }

  function uploadBackdrop(file) {
    var platform = state.backdropPlatform;
    if (!platform || !file) return;
    var status = t('web.settings.backdropsUploaded', { platform: platform });
    putBinary('/api/backdrops?platform=' + encodeURIComponent(platform), file, file.type || 'image/png')
      .then(function () {
        toast(status, 'ok');
        return loadBackdrops();
      })
      .catch(function (error) {
        showError(error, t('web.settings.backdropsFailed', { message: '' }));
      });
  }

  function deleteBackdrop(platform) {
    if (!platform) return;
    if (!window.confirm(t('web.settings.backdropsDeleteConfirm', { platform: platform }))) {
      return;
    }
    apiWrite('/api/backdrops/delete', { platform: platform })
      .then(function () {
        toast(t('web.settings.backdropsDeleted', { platform: platform }), 'ok');
        return loadBackdrops();
      })
      .catch(function (error) {
        showError(error, t('web.settings.backdropsFailed', { message: '' }));
      });
  }

  function resetBackdrops() {
    if (!window.confirm(t('web.settings.backdropsResetConfirm'))) {
      return;
    }
    apiWrite('/api/backdrops/reset', {})
      .then(function () {
        toast(t('web.settings.backdropsResetDone'), 'ok');
        return loadBackdrops();
      })
      .catch(function (error) {
        showError(error, t('web.settings.backdropsResetFailed', { message: '' }));
      });
  }

  function loadBezel() {
    var status = $('bezelStatus');
    if (!status) return Promise.resolve();
    return api('/api/bezel')
      .then(renderBezel)
      .catch(function (error) {
        status.textContent = t('web.settings.bezelFailed', {
          message: (error && error.message) || ''
        });
      });
  }

  function renderBezel(data) {
    var status = $('bezelStatus');
    var reset = $('bezelReset');
    var preview = $('bezelPreview');
    if (!status) return;
    var configured = !!(data && data.configured);
    status.textContent = configured
      ? t('web.settings.bezelSet', { width: data.width, height: data.height })
      : t('web.settings.bezelDefault');
    if (reset) reset.hidden = !configured;
    if (preview) {
      preview.hidden = !configured;
      if (configured && data.path) {
        preview.src = '/api/files/view?path=' + encodePath(data.path) + '&v=' + Date.now();
      } else {
        preview.removeAttribute('src');
      }
    }
  }

  function uploadBezel(file) {
    if (!file) return;
    putBinary('/api/bezel', file, 'image/png')
      .then(function () {
        toast(t('web.settings.bezelUploaded'), 'ok');
        return loadBezel();
      })
      .catch(function (error) {
        showError(error, t('web.settings.bezelFailed', { message: '' }));
      });
  }

  function resetBezel() {
    if (!window.confirm(t('web.settings.bezelDeleteConfirm'))) {
      return;
    }
    apiWrite('/api/bezel/delete', {})
      .then(function () {
        toast(t('web.settings.bezelDeleted'), 'ok');
        return loadBezel();
      })
      .catch(function (error) {
        showError(error, t('web.settings.bezelFailed', { message: '' }));
      });
  }

  // -------------------------------------------------- 机种遮罩（Overlay/<机种>/）
  //
  // The device draws one canvas-sized PNG over the game picture and cycles
  // through whatever is in Overlay/<machine>/.  The editor below previews that,
  // lets the player pan/zoom, and bakes the result into the PNG before upload —
  // so the handheld needs no transform of its own.

  // The picture rect comes from the server (`/api/masks` -> `game`), because it
  // depends on the canvas class and on the 主机画面比例 setting: FC is 4:3 by
  // default now, and 8:7 only when the player asks for it.  The fallback below
  // is the old 8:7-era table, used only if an older server omits the field.
  var MASK_GAME_ASPECT = {
    GBA: 240 / 160,
    GB: 160 / 144,
    GBC: 160 / 144,
    FC: 256 / 224,
    SFC: 256 / 224,
    MD: 320 / 224
  };

  var masks = {
    loaded: false,
    canvas: { width: 720, height: 480 },
    platform: 'GBA',
    rows: [],
    work: {},
    backdrops: {},
    drag: null
  };

  function maskPlatforms() {
    var list = (masks.rows || []).map(function (row) { return row.platform; });
    return list.length ? list : ['GBA', 'GB', 'GBC', 'FC', 'SFC', 'MD'];
  }

  function maskRow(platform) {
    for (var i = 0; i < masks.rows.length; i++) {
      if (masks.rows[i].platform === platform) return masks.rows[i];
    }
    return null;
  }

  function maskWork(platform) {
    if (!masks.work[platform]) {
      masks.work[platform] = {
        image: null,
        name: '',
        zoom: 1,
        dx: 0,
        dy: 0,
        frame: null,
        target: 'mask',
        dirtyImage: false,
        cardName: ''
      };
    }
    return masks.work[platform];
  }

  function maskCanvasEl() {
    return $('maskCanvas');
  }

  // The scale that makes the image cover the canvas, before the zoom slider.
  function maskCoverScale(image) {
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    return Math.max(cw / image.naturalWidth, ch / image.naturalHeight);
  }

  function maskDrawImage(ctx, image, zoom, dx, dy) {
    var scale = maskCoverScale(image) * zoom;
    var w = image.naturalWidth * scale;
    var h = image.naturalHeight * scale;
    ctx.drawImage(
      image,
      masks.canvas.width / 2 + dx - w / 2,
      masks.canvas.height / 2 + dy - h / 2,
      w,
      h
    );
  }

  function maskFit(platform) {
    var work = maskWork(platform);
    work.zoom = 1;
    work.dx = 0;
    work.dy = 0;
  }

  function maskBackdrop(platform) {
    if (masks.backdrops[platform] !== undefined) {
      return masks.backdrops[platform];
    }
    masks.backdrops[platform] = null;
    var image = new Image();
    image.onload = function () {
      masks.backdrops[platform] = image;
      if (masks.platform === platform) drawMaskStage();
    };
    image.onerror = function () {
      masks.backdrops[platform] = null;
    };
    // Only machines with an uploaded backdrop have one; the shelf otherwise
    // uses its built-in ground.
    image.src =
      '/api/files/view?path=' +
      encodePath('linkSlot/Backdrops/' + platform.toLowerCase() + '.png');
    return null;
  }

  function maskDrawBackdrop(ctx) {
    var image = maskBackdrop(masks.platform);
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    if (image && image.naturalWidth) {
      var scale = Math.max(cw / image.naturalWidth, ch / image.naturalHeight);
      var w = image.naturalWidth * scale;
      var h = image.naturalHeight * scale;
      ctx.drawImage(image, (cw - w) / 2, (ch - h) / 2, w, h);
      return;
    }
    var ground = ctx.createLinearGradient(0, 0, 0, ch);
    ground.addColorStop(0, '#2a2a31');
    ground.addColorStop(1, '#121216');
    ctx.fillStyle = ground;
    ctx.fillRect(0, 0, cw, ch);
  }

  /// The rect the machine's picture takes on the device's canvas when a mask
  /// has no custom picture window.
  ///
  /// Prefers the server's `game` rect, which uses the same rules the handheld
  /// does; falls back to fitting the machine's source aspect into the canvas.
  function maskDefaultGameRect() {
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    var row = maskRow(masks.platform);
    var game = row && row.game;
    if (game && game.w > 0 && game.h > 0) {
      return {
        x: Math.round(game.x),
        y: Math.round(game.y),
        w: Math.round(game.w),
        h: Math.round(game.h)
      };
    }
    var aspect = MASK_GAME_ASPECT[masks.platform] || 4 / 3;
    var w = cw;
    var h = Math.round(w / aspect);
    if (h > ch) {
      h = ch;
      w = Math.round(h * aspect);
    }
    return {
      x: Math.round((cw - w) / 2),
      y: Math.round((ch - h) / 2),
      w: w,
      h: h
    };
  }

  /// 当前画面窗口：有自定义窗口用自定义的，否则用服务端给的自动矩形。
  function maskGameRect() {
    var work = maskWork(masks.platform);
    if (work.frame) {
      return {
        x: work.frame.x,
        y: work.frame.y,
        w: work.frame.w,
        h: work.frame.h
      };
    }
    return maskDefaultGameRect();
  }

  function maskWindowSupported(platform) {
    var row = maskRow(platform);
    return !!(row && row.window_supported);
  }

  function maskClampFrame(frame) {
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    var minSide = 48;
    var w = Math.max(minSide, Math.min(Math.round(frame.w), cw));
    var h = Math.max(minSide, Math.min(Math.round(frame.h), ch));
    var x = Math.max(0, Math.min(Math.round(frame.x), cw - w));
    var y = Math.max(0, Math.min(Math.round(frame.y), ch - h));
    return { x: x, y: y, w: w, h: h };
  }

  function maskFrameCorners(frame) {
    return [
      { name: 'nw', x: frame.x, y: frame.y },
      { name: 'ne', x: frame.x + frame.w, y: frame.y },
      { name: 'sw', x: frame.x, y: frame.y + frame.h },
      { name: 'se', x: frame.x + frame.w, y: frame.y + frame.h }
    ];
  }

  function maskOppositeCorner(frame, handle) {
    var left = handle.indexOf('w') >= 0;
    var top = handle.indexOf('n') >= 0;
    return {
      x: left ? frame.x + frame.w : frame.x,
      y: top ? frame.y + frame.h : frame.y
    };
  }

  /// 拖四角等比缩放：以对角为锚点，比例取默认矩形（源画面）的宽/高。
  function maskScaleFrameFromDrag(drag, point) {
    var start = drag.startFrame;
    var anchor = drag.anchor;
    var handle = drag.handle;
    var ratio = start.w / start.h;
    var d0x = handle.indexOf('e') >= 0 ? start.w : -start.w;
    var d0y = handle.indexOf('s') >= 0 ? start.h : -start.h;
    var vx = point.x - anchor.x;
    var vy = point.y - anchor.y;
    var scale = (vx * d0x + vy * d0y) / (d0x * d0x + d0y * d0y);
    var minScale = Math.max(48 / start.w, 48 / start.h);
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    var freeW = handle.indexOf('w') >= 0 ? anchor.x : cw - anchor.x;
    var freeH = handle.indexOf('n') >= 0 ? anchor.y : ch - anchor.y;
    var maxScale = Math.max(minScale, Math.min(freeW / start.w, freeH / start.h));
    scale = Math.max(minScale, Math.min(scale, maxScale));
    var w = Math.max(48, Math.round(start.w * scale));
    var h = Math.max(48, Math.round(w / ratio));
    var x = handle.indexOf('w') >= 0 ? anchor.x - w : anchor.x;
    var y = handle.indexOf('n') >= 0 ? anchor.y - h : anchor.y;
    return maskClampFrame({ x: x, y: y, w: w, h: h });
  }

  // The picture rect, drawn under the mask so the player can see what stays
  // visible through the transparent part of their PNG.
  function maskDrawGameFrame(ctx) {
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    var game = maskGameRect();
    var x = game.x;
    var y = game.y;
    var w = game.w;
    var h = game.h;
    ctx.save();
    ctx.fillStyle = 'rgba(8, 8, 10, 0.55)';
    ctx.fillRect(x, y, w, h);
    ctx.fillStyle = 'rgba(255, 255, 255, 0.45)';
    ctx.font = '600 ' + Math.max(12, Math.round(ch / 30)) + 'px system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(t('web.settings.masksGameFrame'), x + w / 2, y + h / 2);
    ctx.restore();
  }

  /// 画面窗口的虚线轮廓与四角手柄：画在最上层，黑底栏上也能看清边界。
  function maskDrawWindowOverlay(ctx) {
    var work = maskWork(masks.platform);
    var frame = maskGameRect();
    var editing = work.target === 'frame' && maskWindowSupported(masks.platform);
    var x = frame.x;
    var y = frame.y;
    var w = frame.w;
    var h = frame.h;
    ctx.save();
    if (editing) {
      ctx.strokeStyle = 'rgba(255, 214, 102, 0.95)';
      ctx.lineWidth = 2;
      ctx.setLineDash([10, 6]);
    } else {
      ctx.strokeStyle = 'rgba(255, 255, 255, 0.35)';
      ctx.lineWidth = 1;
      ctx.setLineDash([6, 6]);
    }
    ctx.strokeRect(x + 0.5, y + 0.5, Math.max(0, w - 1), Math.max(0, h - 1));
    ctx.setLineDash([]);
    if (editing) {
      ctx.fillStyle = 'rgba(255, 214, 102, 0.95)';
      maskFrameCorners(frame).forEach(function (corner) {
        ctx.fillRect(corner.x - 4, corner.y - 4, 8, 8);
      });
    }
    ctx.restore();
  }

  function drawMaskStage() {
    var canvas = maskCanvasEl();
    if (!canvas) return;
    var cw = masks.canvas.width;
    var ch = masks.canvas.height;
    if (canvas.width !== cw || canvas.height !== ch) {
      canvas.width = cw;
      canvas.height = ch;
    }
    var ctx = canvas.getContext('2d');
    ctx.clearRect(0, 0, cw, ch);
    maskDrawBackdrop(ctx);
    maskDrawGameFrame(ctx);
    var work = maskWork(masks.platform);
    if (work.image) maskDrawImage(ctx, work.image, work.zoom, work.dx, work.dy);
    maskDrawWindowOverlay(ctx);
  }

  /// 把一个像素级别的位移加到当前工作对象上：遮罩模式下挪遮罩图，画面
  /// 模式下挪画面窗口。
  ///
  /// 拖动适合粗调，最后一两个像素总对不准；这里给按钮和方向键用，步长默认 1
  /// 像素（画布像素，不是屏幕像素），按住 Shift 变 10。
  function maskNudge(dx, dy) {
    var work = maskWork(masks.platform);
    if (maskWindowSupported(masks.platform) && work.target === 'frame') {
      var frame = work.frame || maskDefaultGameRect();
      work.frame = maskClampFrame({
        x: frame.x + dx,
        y: frame.y + dy,
        w: frame.w,
        h: frame.h
      });
      renderMaskWindow();
      drawMaskStage();
      return;
    }
    if (!work.image) return;
    work.dx += dx;
    work.dy += dy;
    work.dirtyImage = true;
    drawMaskStage();
  }

  /// 刷新「调整遮罩 / 调整画面」与画面窗口读数；不支持的机种锁在遮罩模式。
  function renderMaskWindow() {
    var work = maskWork(masks.platform);
    var supported = maskWindowSupported(masks.platform);
    if (!supported) {
      work.target = 'mask';
      work.frame = null;
    }
    var maskButton = $('maskTargetMask');
    if (maskButton) {
      maskButton.setAttribute('aria-pressed', work.target === 'mask' ? 'true' : 'false');
    }
    var pictureButton = $('maskTargetPicture');
    if (pictureButton) {
      pictureButton.hidden = !supported;
      pictureButton.setAttribute('aria-pressed', work.target === 'frame' ? 'true' : 'false');
    }
    var reset = $('maskWindowReset');
    if (reset) {
      reset.hidden = !supported;
      reset.disabled = !work.frame;
    }
    var value = $('maskWindowValue');
    if (value) {
      if (!supported) {
        value.textContent = t('web.settings.masksWindowUnsupported');
      } else if (work.frame) {
        var frame = maskClampFrame(work.frame);
        value.textContent = '(' + frame.x + ', ' + frame.y + ') ' + frame.w + '×' + frame.h;
      } else {
        value.textContent = t('web.settings.masksWindowAuto');
      }
    }
    var hint = $('maskWindowHint');
    if (hint) hint.hidden = !supported;
    var zoom = $('maskZoom');
    if (zoom) zoom.disabled = work.target === 'frame';
    var canvas = maskCanvasEl();
    if (canvas) canvas.classList.toggle('mask-frame-mode', work.target === 'frame' && supported);
  }

  /// 鼠标悬停在画面模式下的画布上时，按角/框给出对应的光标。
  function maskFrameCursor(event) {
    var canvas = maskCanvasEl();
    var work = maskWork(masks.platform);
    if (!canvas || !maskWindowSupported(masks.platform) || work.target !== 'frame') {
      return '';
    }
    var rect = canvas.getBoundingClientRect();
    var ratio = rect.width ? masks.canvas.width / rect.width : 1;
    var point = {
      x: (event.clientX - rect.left) * ratio,
      y: (event.clientY - rect.top) * ratio
    };
    var corners = maskFrameCorners(maskGameRect());
    for (var index = 0; index < corners.length; index++) {
      var corner = corners[index];
      if (Math.hypot(point.x - corner.x, point.y - corner.y) <= 14) {
        return corner.name === 'nw' || corner.name === 'se'
          ? 'nwse-resize'
          : 'nesw-resize';
      }
    }
    return 'move';
  }

  // 机种 tab 就是面板顶部那条平台子 tab，这里只保持两边平台一致。
  function renderMaskTabs() {
    renderPlatformTabs();
    renderBackdropCard();
  }

  function renderMaskList() {
    var host = $('maskList');
    if (!host) return;
    var row = maskRow(masks.platform);
    var list = (row && row.masks) || [];
    host.textContent = '';
    if (!list.length) {
      var empty = document.createElement('div');
      empty.className = 'empty';
      empty.textContent = t('web.settings.masksEmpty');
      host.appendChild(empty);
      return;
    }
    list.forEach(function (mask) {
      var item = document.createElement('div');
      item.className = 'net-item';
      var info = document.createElement('div');
      info.className = 'grow';
      var title = document.createElement('b');
      title.textContent = mask.name;
      info.appendChild(title);
      if (row.selected === mask.name) {
        var active = document.createElement('div');
        active.className = 'net-sub';
        active.textContent = t('web.settings.masksActive');
        info.appendChild(active);
      }
      item.appendChild(info);
      var load = document.createElement('button');
      load.className = 'btn small';
      load.type = 'button';
      load.textContent = t('web.settings.masksEdit');
      load.setAttribute('data-mask-edit', mask.name);
      item.appendChild(load);
      var remove = document.createElement('button');
      remove.className = 'btn danger small';
      remove.type = 'button';
      remove.textContent = t('web.settings.masksDelete');
      remove.setAttribute('data-mask-delete', mask.name);
      item.appendChild(remove);
      host.appendChild(item);
    });
  }

  function maskNextName(platform) {
    var row = maskRow(platform);
    var taken = {};
    ((row && row.masks) || []).forEach(function (mask) {
      taken[mask.name.toLowerCase()] = true;
    });
    for (var index = 1; index < 100; index++) {
      var name = platform + (index < 10 ? '0' + index : String(index)) + '.png';
      if (!taken[name.toLowerCase()]) return name;
    }
    return platform + '.png';
  }

  function renderMaskStatus(message) {
    var info = $('maskCanvasInfo');
    var status = $('maskStatus');
    if (info) {
      info.textContent = t('web.settings.masksCanvas', {
        width: masks.canvas.width,
        height: masks.canvas.height
      });
    }
    if (status) status.textContent = message || '';
  }

  function renderMaskEditor(message) {
    renderMaskTabs();
    renderMaskList();
    var name = $('maskName');
    var work = maskWork(masks.platform);
    if (name && document.activeElement !== name) {
      name.value = work.name || maskNextName(masks.platform);
    }
    var zoom = $('maskZoom');
    if (zoom) zoom.value = String(Math.round(work.zoom * 100));
    renderMaskStatus(message);
    renderMaskWindow();
    drawMaskStage();
  }

  function loadMasks() {
    var host = $('maskCanvas');
    if (!host) return Promise.resolve();
    return api('/api/masks')
      .then(function (data) {
        masks.loaded = true;
        masks.rows = (data && data.platforms) || [];
        if (data && data.canvas) {
          masks.canvas.width = data.canvas.width || masks.canvas.width;
          masks.canvas.height = data.canvas.height || masks.canvas.height;
        }
        if (maskPlatforms().indexOf(masks.platform) < 0) masks.platform = maskPlatforms()[0];
        // 子 tab 的来源就是这份机种列表；默认停在 GBA，列表里没有就取第一台。
        if (platformTabs().indexOf(state.platformTab) < 0) {
          state.platformTab = maskPlatforms()[0];
        }
        masks.platform = state.platformTab;
        var work = maskWork(masks.platform);
        if (!work.name) work.name = maskNextName(masks.platform);
        renderPlatformTabs();
        renderBackdropCard();
        renderMaskEditor();
      })
      .catch(function (error) {
        host.textContent = t('web.settings.masksFailed', {
          message: (error && error.message) || ''
        });
      });
  }

  function maskLoadImage(src, platform, name, message, picture, fresh) {
    var image = new Image();
    image.onload = function () {
      var work = maskWork(platform);
      work.image = image;
      work.name = name;
      work.frame = picture
        ? { x: picture.x, y: picture.y, w: picture.w, h: picture.h }
        : null;
      work.target = 'mask';
      work.cardName = fresh ? '' : name;
      work.dirtyImage = !!fresh;
      maskFit(platform);
      if (masks.platform === platform) {
        var input = $('maskName');
        if (input) input.value = name;
        renderMaskEditor(message);
      }
    };
    image.onerror = function () {
      renderMaskStatus(t('web.settings.masksBadImage'));
    };
    // Same-origin GET; cache-bust so a replaced mask does not show old bytes.
    image.src = src;
  }

  function maskPickFile(file) {
    if (!file) return;
    var platform = masks.platform;
    var reader = new FileReader();
    reader.onload = function () {
      maskLoadImage(
        reader.result,
        platform,
        maskNextName(platform),
        t('web.settings.masksLoaded', { name: '' }),
        null,
        true
      );
    };
    reader.readAsDataURL(file);
  }

  function maskCompositeBlob() {
    var work = maskWork(masks.platform);
    if (!work.image) return Promise.resolve(null);
    var canvas = document.createElement('canvas');
    canvas.width = masks.canvas.width;
    canvas.height = masks.canvas.height;
    var ctx = canvas.getContext('2d');
    // Transparent background: only the mask itself is uploaded, never the
    // preview's backdrop or placeholder.
    maskDrawImage(ctx, work.image, work.zoom, work.dx, work.dy);
    if (!canvas.toBlob) return Promise.resolve(null);
    return new Promise(function (resolve) {
      canvas.toBlob(function (blob) {
        resolve(blob);
      }, 'image/png');
    });
  }

  function maskCleanName(raw) {
    var name = (raw || '').trim();
    if (!name) return '';
    name = name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, '').trim();
    if (!name) return '';
    if (!/\.png$/i.test(name)) name += '.png';
    return name;
  }

  /// 保存当前遮罩。图没改过、名字没变、卡上已有同名遮罩时只改画面窗口
  /// （`POST /api/masks/window`），省掉重传 PNG。
  function saveMask() {
    var platform = masks.platform;
    var work = maskWork(platform);
    var input = $('maskName');
    var name = maskCleanName(input && input.value);
    if (!name) {
      renderMaskStatus(t('web.settings.masksNameRequired'));
      return Promise.resolve();
    }
    if (!work.image) {
      renderMaskStatus(t('web.settings.masksNoImage'));
      return Promise.resolve();
    }
    var supported = maskWindowSupported(platform);
    var frame = work.frame && supported ? maskClampFrame(work.frame) : null;
    if (frame) work.frame = frame;
    var row = maskRow(platform);
    var existing = null;
    ((row && row.masks) || []).forEach(function (mask) {
      if (mask.name.toLowerCase() === name.toLowerCase()) existing = mask.name;
    });
    var windowOnly =
      !work.dirtyImage &&
      !!work.cardName &&
      work.cardName.toLowerCase() === name.toLowerCase() &&
      !!existing;
    if (windowOnly) {
      return apiWrite('/api/masks/window', {
        platform: platform,
        name: existing,
        picture: frame
      })
        .then(function () {
          work.name = existing;
          work.cardName = existing;
          work.dirtyImage = false;
          toast(t('web.settings.masksSaved', { name: existing }), 'ok');
          return loadMasks();
        })
        .catch(function (error) {
          showError(error, t('web.settings.masksFailed', { message: '' }));
        });
    }
    var pictureQuery = frame
      ? '&picture=' + [frame.x, frame.y, frame.w, frame.h].join(',')
      : '';
    return maskCompositeBlob()
      .then(function (blob) {
        if (!blob) {
          renderMaskStatus(t('web.settings.masksBadImage'));
          return null;
        }
        return putBinary(
          '/api/masks?platform=' +
            encodeURIComponent(platform) +
            '&name=' +
            encodeURIComponent(name) +
            pictureQuery,
          blob,
          'image/png'
        ).then(function () {
          work.name = name;
          work.cardName = name;
          work.dirtyImage = false;
          toast(t('web.settings.masksSaved', { name: name }), 'ok');
          return loadMasks();
        });
      })
      .catch(function (error) {
        showError(error, t('web.settings.masksFailed', { message: '' }));
      });
  }

  function deleteMask(name) {
    if (!window.confirm(t('web.settings.masksDeleteConfirm', { name: name }))) {
      return Promise.resolve();
    }
    return apiWrite('/api/masks/delete', { platform: masks.platform, name: name })
      .then(function () {
        toast(t('web.settings.masksDeleted', { name: name }), 'ok');
        return loadMasks();
      })
      .catch(function (error) {
        showError(error, t('web.settings.masksFailed', { message: '' }));
      });
  }

  function bindMaskEditor() {
    var tabs = $('platformTabs');
    if (tabs) {
      tabs.addEventListener('click', function (event) {
        var button = event.target.closest('[data-platform-tab]');
        if (button) selectPlatformTab(button.getAttribute('data-platform-tab'));
      });
    }
    var pick = $('maskPick');
    var input = $('maskInput');
    if (pick && input) {
      pick.addEventListener('click', function () {
        input.click();
      });
      input.addEventListener('change', function () {
        if (input.files && input.files[0]) maskPickFile(input.files[0]);
        input.value = '';
      });
    }
    var list = $('maskList');
    if (list) {
      list.addEventListener('click', function (event) {
        var remove = event.target.closest('[data-mask-delete]');
        if (remove) {
          deleteMask(remove.getAttribute('data-mask-delete'));
          return;
        }
        var edit = event.target.closest('[data-mask-edit]');
        if (!edit) return;
        var name = edit.getAttribute('data-mask-edit');
        var row = maskRow(masks.platform);
        if (!row) return;
        var entry = null;
        (row.masks || []).forEach(function (mask) {
          if (mask.name === name) entry = mask;
        });
        maskLoadImage(
          '/api/files/view?path=' + encodePath(row.dir + '/' + name) + '&v=' + Date.now(),
          masks.platform,
          name,
          t('web.settings.masksLoaded', { name: name }),
          entry && entry.picture ? entry.picture : null,
          false
        );
      });
    }
    var zoom = $('maskZoom');
    if (zoom) {
      zoom.addEventListener('input', function () {
        var work = maskWork(masks.platform);
        work.zoom = Math.max(0.1, Math.min(3, Number(zoom.value) / 100 || 1));
        work.dirtyImage = true;
        drawMaskStage();
      });
    }
    var fit = $('maskFit');
    if (fit) {
      fit.addEventListener('click', function () {
        maskFit(masks.platform);
        maskWork(masks.platform).dirtyImage = true;
        var range = $('maskZoom');
        if (range) range.value = '100';
        drawMaskStage();
      });
    }
    // 「调整遮罩 / 调整画面」：切换当前拖动和方向键作用的对象。
    var bindTarget = function (id, target) {
      var button = $(id);
      if (!button) return;
      button.addEventListener('click', function () {
        var work = maskWork(masks.platform);
        if (target === 'frame' && !maskWindowSupported(masks.platform)) return;
        work.target = target;
        renderMaskWindow();
        drawMaskStage();
      });
    };
    bindTarget('maskTargetMask', 'mask');
    bindTarget('maskTargetPicture', 'frame');
    var resetWindow = $('maskWindowReset');
    if (resetWindow) {
      resetWindow.addEventListener('click', function () {
        maskWork(masks.platform).frame = null;
        renderMaskWindow();
        drawMaskStage();
      });
    }
    var save = $('maskSave');
    if (save) save.addEventListener('click', saveMask);

    var nudge = function (id, dx, dy) {
      var button = $(id);
      if (!button) return;
      button.addEventListener('click', function (event) {
        maskNudge(dx * (event.shiftKey ? 10 : 1), dy * (event.shiftKey ? 10 : 1));
      });
    };
    nudge('maskNudgeUp', 0, -1);
    nudge('maskNudgeDown', 0, 1);
    nudge('maskNudgeLeft', -1, 0);
    nudge('maskNudgeRight', 1, 0);

    var canvas = maskCanvasEl();
    if (canvas) {
      canvas.addEventListener('pointerdown', function (event) {
        var work = maskWork(masks.platform);
        var rect = canvas.getBoundingClientRect();
        // Screen pixels per canvas pixel: the canvas is CSS-scaled down.
        var ratio = rect.width ? masks.canvas.width / rect.width : 1;
        if (maskWindowSupported(masks.platform) && work.target === 'frame') {
          var point = {
            x: (event.clientX - rect.left) * ratio,
            y: (event.clientY - rect.top) * ratio
          };
          var frame = maskGameRect();
          var startFrame = { x: frame.x, y: frame.y, w: frame.w, h: frame.h };
          var handle = '';
          var corners = maskFrameCorners(startFrame);
          for (var index = 0; index < corners.length; index++) {
            var corner = corners[index];
            if (Math.hypot(point.x - corner.x, point.y - corner.y) <= 14) {
              handle = corner.name;
              break;
            }
          }
          masks.drag = {
            kind: handle ? 'scale' : 'move',
            handle: handle,
            x: event.clientX,
            y: event.clientY,
            ratio: ratio,
            startFrame: startFrame,
            anchor: handle ? maskOppositeCorner(startFrame, handle) : null
          };
          canvas.classList.add('dragging');
          if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
          event.preventDefault();
          return;
        }
        if (!work.image) return;
        masks.drag = {
          kind: 'mask',
          x: event.clientX,
          y: event.clientY,
          dx: work.dx,
          dy: work.dy,
          ratio: ratio
        };
        canvas.classList.add('dragging');
        if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
      });
      canvas.addEventListener('pointermove', function (event) {
        if (!masks.drag) {
          canvas.style.cursor = maskFrameCursor(event);
          return;
        }
        var work = maskWork(masks.platform);
        if (masks.drag.kind === 'move') {
          work.frame = maskClampFrame({
            x: masks.drag.startFrame.x + (event.clientX - masks.drag.x) * masks.drag.ratio,
            y: masks.drag.startFrame.y + (event.clientY - masks.drag.y) * masks.drag.ratio,
            w: masks.drag.startFrame.w,
            h: masks.drag.startFrame.h
          });
          renderMaskWindow();
          drawMaskStage();
          return;
        }
        if (masks.drag.kind === 'scale') {
          var rect = canvas.getBoundingClientRect();
          var ratio = rect.width ? masks.canvas.width / rect.width : 1;
          var point = {
            x: (event.clientX - rect.left) * ratio,
            y: (event.clientY - rect.top) * ratio
          };
          work.frame = maskScaleFrameFromDrag(masks.drag, point);
          renderMaskWindow();
          drawMaskStage();
          return;
        }
        work.dx = masks.drag.dx + (event.clientX - masks.drag.x) * masks.drag.ratio;
        work.dy = masks.drag.dy + (event.clientY - masks.drag.y) * masks.drag.ratio;
        work.dirtyImage = true;
        drawMaskStage();
      });
      var endDrag = function (event) {
        if (!masks.drag) return;
        masks.drag = null;
        canvas.classList.remove('dragging');
        canvas.style.cursor = '';
        if (canvas.releasePointerCapture && event.pointerId !== undefined) {
          try {
            canvas.releasePointerCapture(event.pointerId);
          } catch (error) {
            // The pointer may already be gone.
          }
        }
      };
      canvas.addEventListener('pointerup', endDrag);
      canvas.addEventListener('pointercancel', endDrag);
      canvas.addEventListener('pointerleave', function () {
        if (!masks.drag) canvas.style.cursor = '';
      });
      // 方向键微调：canvas 带 tabindex，点一下就能聚焦；不拦默认行为会滚动页面。
      canvas.addEventListener('keydown', function (event) {
        var step = event.shiftKey ? 10 : 1;
        var move = null;
        if (event.key === 'ArrowUp') move = [0, -step];
        else if (event.key === 'ArrowDown') move = [0, step];
        else if (event.key === 'ArrowLeft') move = [-step, 0];
        else if (event.key === 'ArrowRight') move = [step, 0];
        if (!move) return;
        event.preventDefault();
        maskNudge(move[0], move[1]);
      });
    }
  }

  function loadCryptoKeyStatus() {
    var status = $('webCryptoStatus');
    if (!status) return Promise.resolve();
    return api('/api/crypto/user-key')
      .then(function (data) {
        state.cryptoConfigured = !!(data && data.configured);
        status.textContent = state.cryptoConfigured
          ? t('web.settings.cryptoConfigured')
          : t('web.settings.cryptoDefault');
      })
      .catch(function (error) {
        status.textContent = error && error.message ? error.message : t('web.settings.cryptoFailed', { message: '' });
      });
  }

  function saveCryptoKey(clear) {
    var status = $('webCryptoStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var input = $('webCryptoKey');
    var key = clear ? '' : (input ? input.value : '').trim();
    if (!clear && !key) {
      toast(t('web.settings.cryptoKeyRequired'), 'warn');
      return Promise.resolve();
    }
    if (state.cryptoConfigured && !window.confirm(t('web.settings.cryptoChangeConfirm'))) {
      return Promise.resolve();
    }
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/crypto/user-key', { key: key })
      .then(function (data) {
        state.cryptoConfigured = !!(data && data.configured);
        if (input) input.value = '';
        if (status) {
          status.textContent = state.cryptoConfigured
            ? t('web.settings.cryptoConfigured')
            : t('web.settings.cryptoDefault');
        }
        toast(state.cryptoConfigured
          ? t('web.settings.cryptoSaved')
          : t('web.settings.cryptoCleared'), 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.cryptoFailed', {
            message: (error && error.message) || ''
          });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  // ---- OS wave boot animation: toggle + live canvas preview ----
  // The preview mirrors the device-side recipe baked into slot-quickboot:
  // a pure 16-phase loop (20 fps, 50 ms / phase) plus a 120 ms smoothstep
  // start-up from the flat rest waterline.  Everything is drawn in the
  // original 640x480 bootlogo source coordinates (cover-cropped to 3:2).
  var WAVE_FRAME_MS = 50;
  var WAVE_RAMP_MS = 120;
  var WAVE_SRC_W = 640;
  var WAVE_SRC_H = 480;
  var WAVE_PATCH = { x0: 266, y0: 347, w: 108, h: 49 };
  var WAVE_DARK = [20, 9, 13];
  var WAVE_LIQUID_LUT = (function () {
    var lut = [];
    for (var y = 374; y <= 391; y += 1) {
      var t = Math.max(0, Math.min(1, (y - 378) / 13));
      lut[y] = [
        Math.round(239 + (214 - 239) * t),
        Math.round(20 + (8 - 20) * t),
        Math.round(31 + (18 - 31) * t)
      ];
    }
    return lut;
  })();
  var wavePreview = { raf: 0, t0: 0, phase: -1, running: false };
  var wavePatchCanvas = null;
  var wavePatchCtx = null;
  var wavePatchImage = null;

  function waveRamp(ms) {
    var u = Math.max(0, Math.min(WAVE_RAMP_MS, ms)) / WAVE_RAMP_MS;
    return u * u * (3 - 2 * u);
  }

  function waveRoundRect(ctx, x, y, w, h, r) {
    r = Math.min(r, w / 2, h / 2);
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.lineTo(x + w - r, y);
    ctx.arcTo(x + w, y, x + w, y + r, r);
    ctx.lineTo(x + w, y + h - r);
    ctx.arcTo(x + w, y + h, x + w - r, y + h, r);
    ctx.lineTo(x + r, y + h);
    ctx.arcTo(x, y + h, x, y + h - r, r);
    ctx.lineTo(x, y + r);
    ctx.arcTo(x, y, x + r, y, r);
    ctx.closePath();
  }

  // Centered text with manual tracking fitted to a target source-px width.
  function waveSpacedText(ctx, text, cx, baseline, fontPx, weight, targetW, color) {
    ctx.save();
    ctx.font = weight + ' ' + fontPx + 'px Arial, "Helvetica Neue", Helvetica, sans-serif';
    ctx.fillStyle = color;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'alphabetic';
    var widths = [];
    var sum = 0;
    var i;
    for (i = 0; i < text.length; i += 1) {
      var w = ctx.measureText(text.charAt(i)).width;
      widths.push(w);
      sum += w;
    }
    var gap = text.length > 1 ? (targetW - sum) / (text.length - 1) : 0;
    var x = cx - targetW / 2;
    for (i = 0; i < text.length; i += 1) {
      ctx.fillText(text.charAt(i), x, baseline);
      x += widths[i] + gap;
    }
    ctx.restore();
  }

  // Paint the capsule interior (108x49 source px) for one phase. `env` is the
  // 0..1 start-up ramp; env = 0 gives the flat rest waterline of the static
  // boot logo.
  function paintWavePatch(phase, env) {
    if (!wavePatchCanvas) {
      wavePatchCanvas = document.createElement('canvas');
      wavePatchCanvas.width = WAVE_PATCH.w;
      wavePatchCanvas.height = WAVE_PATCH.h;
      wavePatchCtx = wavePatchCanvas.getContext('2d');
      wavePatchImage = wavePatchCtx.createImageData(WAVE_PATCH.w, WAVE_PATCH.h);
    }
    var data = wavePatchImage.data;
    var tau = Math.PI * 2;
    var s1 = tau * ((phase % 16) / 16);
    var tilt = 1.15 * Math.sin(s1);
    var x0 = WAVE_PATCH.x0;
    var y0 = WAVE_PATCH.y0;
    var inner2 = 19.92 * 19.92;
    for (var py = 0; py < WAVE_PATCH.h; py += 1) {
      var y = y0 + py;
      var dyc = y - 371.5;
      for (var px = 0; px < WAVE_PATCH.w; px += 1) {
        var x = x0 + px;
        var o = (py * WAVE_PATCH.w + px) * 4;
        var dxc = Math.abs(x - 319.5) - 29;
        if (dxc < 0) dxc = 0;
        if (dxc * dxc + dyc * dyc >= inner2) {
          data[o] = 0;
          data[o + 1] = 0;
          data[o + 2] = 0;
          data[o + 3] = 0;
          continue;
        }
        var wave = 3.3 * Math.sin(tau * (x - 319.5) / 124 - s1)
          + 1.0 * Math.sin(tau * (x - 319.5) / 58 + s1 + 1.1)
          + tilt * ((x - 319.5) / 48);
        var ys = 373.5 + env * (0.35 + wave);
        var dy = y - ys;
        var hi = Math.exp(-Math.pow((dy - 0.15) / 0.52, 2));
        var r;
        var g;
        var b;
        if (dy < -1.1 && hi < 0.08) {
          r = WAVE_DARK[0];
          g = WAVE_DARK[1];
          b = WAVE_DARK[2];
        } else {
          var ly = Math.max(374, Math.min(391, Math.round(y)));
          var lc = WAVE_LIQUID_LUT[ly];
          var cov = Math.max(0, Math.min(1, (dy + 0.75) / 1.5));
          r = WAVE_DARK[0] + (lc[0] - WAVE_DARK[0]) * cov;
          g = WAVE_DARK[1] + (lc[1] - WAVE_DARK[1]) * cov;
          b = WAVE_DARK[2] + (lc[2] - WAVE_DARK[2]) * cov;
          var ha = Math.min(0.88, hi * 1.05);
          r += (255 - r) * ha;
          g += (106 - g) * ha;
          b += (107 - b) * ha;
        }
        data[o] = Math.round(r);
        data[o + 1] = Math.round(g);
        data[o + 2] = Math.round(b);
        data[o + 3] = 255;
      }
    }
    wavePatchCtx.putImageData(wavePatchImage, 0, 0);
  }

  function drawWavePreview(phase, env) {
    var canvas = $('webWaveAnimPreview');
    if (!canvas || !canvas.getContext) return;
    var ctx = canvas.getContext('2d');
    var cssW = 306;
    var cssH = 204;
    var dpr = Math.min(window.devicePixelRatio || 1, 2);
    var bw = Math.round(cssW * dpr);
    var bh = Math.round(cssH * dpr);
    if (canvas.width !== bw || canvas.height !== bh) {
      canvas.width = bw;
      canvas.height = bh;
    }
    var bg = ctx.createRadialGradient(bw * 0.5, bh * 0.42, 8 * dpr, bw * 0.5, bh * 0.5, bw * 0.72);
    bg.addColorStop(0, '#1d070b');
    bg.addColorStop(0.55, '#160609');
    bg.addColorStop(1, '#0c0507');
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, bw, bh);

    // 640x480 source cover-cropped to the 3:2 panel (y in [26.67, 453.33]).
    var s = cssW / WAVE_SRC_W;
    var cropY = (WAVE_SRC_H - WAVE_SRC_W * 2 / 3) / 2;
    ctx.setTransform(dpr * s, 0, 0, dpr * s, 0, -cropY * dpr * s);
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    var white = '#f4f4f4';
    var red = '#e60012';

    // Two pill marks above the wordmark.
    ctx.lineWidth = 2.4;
    ctx.strokeStyle = white;
    waveRoundRect(ctx, 278.2, 93.2, 31.6, 109.6, 15.8);
    ctx.stroke();
    ctx.fillStyle = white;
    ctx.beginPath();
    ctx.arc(292.4, 105.0, 4.4, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = red;
    waveRoundRect(ctx, 330, 93, 32, 111, 16);
    ctx.fill();
    ctx.fillStyle = white;
    ctx.beginPath();
    ctx.arc(345.3, 104.4, 4.4, 0, Math.PI * 2);
    ctx.fill();

    // linkSlot wordmark: "link" white + "Slot" red, fitted to 186..459.
    ctx.font = '800 86px Arial, "Helvetica Neue", Helvetica, sans-serif';
    ctx.textAlign = 'left';
    ctx.textBaseline = 'alphabetic';
    var wLink = ctx.measureText('link').width;
    var wSlot = ctx.measureText('Slot').width;
    var wScale = 273 / Math.max(1, wLink + wSlot);
    ctx.save();
    ctx.translate(186, 296);
    ctx.scale(wScale, 1);
    ctx.fillStyle = white;
    ctx.fillText('link', 0, 0);
    ctx.fillStyle = red;
    ctx.fillText('Slot', wLink, 0);
    ctx.restore();

    waveSpacedText(ctx, 'LINK PLAY STATION', 320, 326, 13, 600, 207, 'rgba(172, 164, 168, 0.78)');
    waveSpacedText(ctx, 'PLEASE WAIT', 320, 427.5, 9.5, 500, 134, 'rgba(126, 120, 124, 0.8)');

    // Thin connector line + end dots behind the capsule.
    ctx.strokeStyle = 'rgba(160, 14, 24, 0.85)';
    ctx.lineWidth = 1.2;
    ctx.beginPath();
    ctx.moveTo(184, 371.5);
    ctx.lineTo(456, 371.5);
    ctx.stroke();
    ctx.fillStyle = '#f00e1a';
    ctx.beginPath();
    ctx.arc(182, 371.5, 2.8, 0, Math.PI * 2);
    ctx.fill();
    ctx.beginPath();
    ctx.arc(458, 371.5, 2.8, 0, Math.PI * 2);
    ctx.fill();

    // OS capsule: dark chamber, animated liquid patch, red rim, white glyph.
    ctx.fillStyle = '#14090d';
    waveRoundRect(ctx, 268.5, 349.5, 102, 44, 22);
    ctx.fill();
    paintWavePatch(phase, env);
    ctx.drawImage(wavePatchCanvas, WAVE_PATCH.x0, WAVE_PATCH.y0);
    ctx.strokeStyle = '#ef141f';
    ctx.lineWidth = 2.2;
    waveRoundRect(ctx, 268.5, 349.5, 102, 44, 22);
    ctx.stroke();
    ctx.font = '800 38px Arial, "Helvetica Neue", Helvetica, sans-serif';
    var gw = ctx.measureText('OS').width;
    ctx.save();
    ctx.translate(320, 385);
    ctx.scale(46 / Math.max(1, gw), 1);
    ctx.fillStyle = '#ffffff';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'alphabetic';
    ctx.fillText('OS', 0, 0);
    ctx.restore();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
  }

  function wavePreviewActive() {
    var toggle = $('webWaveAnimToggle');
    return !!(toggle && toggle.checked && bootIntroAvailable);
  }

  function stopWavePreviewLoop() {
    wavePreview.running = false;
    wavePreview.phase = -1;
    if (wavePreview.raf) {
      cancelAnimationFrame(wavePreview.raf);
      wavePreview.raf = 0;
    }
  }

  function startWavePreviewLoop() {
    stopWavePreviewLoop();
    wavePreview.t0 = (window.performance && window.performance.now)
      ? window.performance.now()
      : Date.now();
    wavePreview.running = true;
    var tick = function (now) {
      if (!wavePreview.running) return;
      if (document.hidden) {
        wavePreview.raf = 0;
        return;
      }
      var elapsed = Math.max(0, now - wavePreview.t0);
      var phase = Math.floor(elapsed / WAVE_FRAME_MS) % 16;
      if (phase !== wavePreview.phase) {
        wavePreview.phase = phase;
        drawWavePreview(phase, waveRamp(elapsed));
      }
      wavePreview.raf = requestAnimationFrame(tick);
    };
    wavePreview.raf = requestAnimationFrame(tick);
  }

  // Recompute the wave block's look (switch, tags, notes, live preview) from
  // the current mode select, toggle and availability.
  function syncWavePreviewUi() {
    var toggle = $('webWaveAnimToggle');
    if (!toggle) return;
    var modeSel = $('webBootIntroMode');
    var isGba = !!(modeSel && modeSel.value === 'gba_bios');
    var ok = !!bootIntroAvailable;
    // Mutually exclusive with the GBA BIOS animation: picking that mode
    // clears the wave switch; turning the wave on while in GBA mode is
    // handled in the change listener (auto-switch back to static).
    if (isGba) toggle.checked = false;
    toggle.disabled = !ok;
    var on = ok && !!toggle.checked;
    var box = $('webWaveAnimBox');
    if (box) {
      box.classList.toggle('on', on);
      box.classList.toggle('disabled', !ok);
    }
    var sw = $('webWaveAnimSwitchLabel');
    if (sw) {
      sw.classList.toggle('on', on);
      sw.classList.toggle('dis', !ok);
    }
    var tag = $('webWaveStatusTag');
    if (tag) {
      tag.className = 'wtag ' + (on ? 'on-tag' : (isGba ? 'off-muted' : 'off-tag'));
      tag.textContent = on ? '当前：已开启' : (isGba ? '开启将替换 GBA 动画' : '当前：关闭');
    }
    var noteOk = $('webWaveNoteOk');
    if (noteOk) noteOk.hidden = !on;
    var noteWarn = $('webWaveNoteWarn');
    if (noteWarn) noteWarn.hidden = !(ok && isGba && !on);
    var badge = $('webWavePreviewBadge');
    if (badge) {
      badge.className = on ? 'pv-badge live' : 'pv-badge';
      badge.innerHTML = on ? '<i></i>动态预览 · 20 fps' : '静态预览';
    }
    if (on) {
      if (!wavePreview.running) startWavePreviewLoop();
    } else {
      stopWavePreviewLoop();
      drawWavePreview(0, 0);
    }
  }

  function syncBootIntroUi() {
    var mode = $('webBootIntroMode') ? $('webBootIntroMode').value : 'static';
    var opts = $('webBootBiosOptions');
    if (opts) opts.hidden = mode !== 'gba_bios';
    var volMode = $('webBootIntroVolMode') ? $('webBootIntroVolMode').value : 'system';
    var volWrap = $('webBootIntroVolWrap');
    if (volWrap) volWrap.hidden = volMode !== 'fixed';
    var volInput = $('webBootIntroVol');
    var volLabel = $('webBootIntroVolLabel');
    if (volInput && volLabel) volLabel.textContent = String(volInput.value) + '%';
    syncWavePreviewUi();
  }

  function populateBootIntroMaskOptions(data) {
    var sel = $('webBootIntroMask');
    if (!sel) return;
    sel.innerHTML = '';
    var addOpt = function (value, label) {
      var opt = document.createElement('option');
      opt.value = value;
      opt.textContent = label;
      sel.appendChild(opt);
    };
    addOpt('none', '无遮罩（默认）');
    var followLabel = data.active_gba_mask
      ? '跟随当前 GBA 遮罩（' + data.active_gba_mask + '）'
      : '跟随当前 GBA 遮罩（当前未开启）';
    addOpt('follow_gba', followLabel);
    if (data.custom_mask_present) {
      addOpt('custom', '自定义开机遮罩（已上传 PNG）');
    }
    var masks = Array.isArray(data.gba_masks) ? data.gba_masks : [];
    for (var i = 0; i < masks.length; i += 1) {
      addOpt('gba:' + masks[i], 'GBA 遮罩：' + masks[i]);
    }
    var wanted = typeof data.mask === 'string' && data.mask ? data.mask : 'none';
    sel.value = wanted;
    if (sel.value !== wanted) sel.value = 'none';
  }

  var bootIntroAvailable = true;

  function syncBootIntroAvailability() {
    var card = $('webBootIntroCard');
    if (!card) return;
    var ok = !!bootIntroAvailable;
    card.classList.toggle('is-unavailable', !ok);
    if ($('webBootIntroUnavailableBanner')) $('webBootIntroUnavailableBanner').hidden = ok;
    card.querySelectorAll('input, select, button').forEach(function (el) {
      el.disabled = !ok;
    });
    // The wave switch is re-evaluated after the blanket disable so it stays
    // clickable in GBA BIOS mode (picking it auto-switches to static) but is
    // disabled when the card itself is unavailable.
    syncWavePreviewUi();
  }

  function applyBootIntroData(data) {
    if (!data) return;
    bootIntroAvailable = data.available !== false;
    if ($('webBootIntroMode')) {
      $('webBootIntroMode').value = data.mode === 'gba_bios' ? 'gba_bios' : 'static';
    }
    if ($('webBootIntroFastResumeOnly')) {
      $('webBootIntroFastResumeOnly').checked = !!data.fast_resume_only;
    }
    if ($('webBootIntroNintendo')) {
      $('webBootIntroNintendo').value = data.nintendo === false ? '0' : '1';
    }
    if ($('webBootIntroShader')) {
      var sh = typeof data.shader === 'string' ? data.shader : 'none';
      $('webBootIntroShader').value = sh;
      if ($('webBootIntroShader').value !== sh) $('webBootIntroShader').value = 'none';
    }
    if ($('webBootIntroColorCorr')) {
      $('webBootIntroColorCorr').checked = !!data.color_correction;
    }
    if ($('webBootIntroVolMode')) {
      $('webBootIntroVolMode').value = data.volume_mode === 'fixed' ? 'fixed' : 'system';
    }
    if ($('webBootIntroVol')) {
      var v = Number(data.volume);
      $('webBootIntroVol').value = String(Number.isFinite(v) ? Math.max(0, Math.min(100, Math.round(v))) : 50);
    }
    populateBootIntroMaskOptions(data);
    if ($('webWaveAnimToggle')) {
      // Older backends omit wave_anim: fall back to the current default (on).
      $('webWaveAnimToggle').checked = data.wave_anim !== false && data.mode !== 'gba_bios';
    }
    if ($('webBootBiosState')) {
      $('webBootBiosState').textContent = data.bios_present
        ? '已就绪（' + (data.bios_path || 'BIOS/gba_bios.bin') + '）'
        : '未放置（需要 16 KB gba_bios.bin）';
    }
    syncBootIntroUi();
    syncBootIntroAvailability();
  }

  function loadBootIntro() {
    return api('/api/boot-intro')
      .then(function (data) {
        applyBootIntroData(data);
      })
      .catch(function (error) {
        if ($('webBootIntroStatus')) {
          $('webBootIntroStatus').textContent = '读取开机画面设置失败：' + error.message;
        }
      });
  }

  function saveBootIntro() {
    if (!bootIntroAvailable) return Promise.resolve();
    var status = $('webBootIntroStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var mode = $('webBootIntroMode') && $('webBootIntroMode').value === 'gba_bios' ? 'gba_bios' : 'static';
    var nintendo = !($('webBootIntroNintendo') && $('webBootIntroNintendo').value === '0');
    var fastResumeOnly = !!($('webBootIntroFastResumeOnly') && $('webBootIntroFastResumeOnly').checked);
    var shader = $('webBootIntroShader') && $('webBootIntroShader').value ? $('webBootIntroShader').value : 'none';
    var colorCorrection = !!($('webBootIntroColorCorr') && $('webBootIntroColorCorr').checked);
    var volumeMode = $('webBootIntroVolMode') && $('webBootIntroVolMode').value === 'fixed' ? 'fixed' : 'system';
    var volume = $('webBootIntroVol') ? parseInt($('webBootIntroVol').value, 10) : 50;
    if (!Number.isFinite(volume)) volume = 50;
    volume = Math.max(0, Math.min(100, volume));
    var mask = $('webBootIntroMask') && $('webBootIntroMask').value ? $('webBootIntroMask').value : 'none';
    var waveAnim = !!($('webWaveAnimToggle') && $('webWaveAnimToggle').checked) && mode !== 'gba_bios';
    if (status) {
      status.textContent = mode === 'gba_bios' ? '正在生成 GBA BIOS 动画缓存并保存…' : '正在保存…';
    }
    return apiWrite('/api/boot-intro', {
      mode: mode,
      nintendo: nintendo,
      fast_resume_only: fastResumeOnly,
      shader: shader,
      color_correction: colorCorrection,
      volume_mode: volumeMode,
      volume: volume,
      mask: mask,
      wave_anim: waveAnim
    })
      .then(function (data) {
        applyBootIntroData(data);
        var msg;
        if (data && data.mode === 'gba_bios') {
          msg = data.baked ? '已生成 GBA BIOS 动画缓存并保存，重启掌机后生效。' : '开机画面设置已保存，重启掌机后生效。';
        } else if (data && data.wave_anim === true) {
          msg = '已开启 OS 波浪开机动画，重启掌机后生效。';
        } else {
          msg = '已切回静态 Logo，重启掌机后生效。';
        }
        if (status) status.textContent = msg;
        toast(msg, 'ok');
      })
      .catch(function (error) {
        if (status) status.textContent = '保存失败：' + error.message;
        showError(error, '保存开机画面设置失败');
      });
  }

  function uploadBootBios(file) {
    if (!bootIntroAvailable) return;
    if (!file) return;
    var status = $('webBootIntroStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    if (status) status.textContent = '正在上传 gba_bios.bin…';
    putBinary('/api/boot-intro/bios', file, 'application/octet-stream')
      .then(function (data) {
        applyBootIntroData(data);
        var msg = data && data.baked
          ? 'BIOS 上传成功，已重新生成 GBA BIOS 动画缓存。'
          : 'BIOS 上传成功（BIOS/gba_bios.bin），现在可以选择 GBA BIOS 开机动画并保存。';
        if (status) status.textContent = msg;
        toast(msg, 'ok');
      })
      .catch(function (error) {
        if (status) status.textContent = '上传 BIOS 失败：' + error.message;
        showError(error, '上传 GBA BIOS 失败');
      });
  }

  function uploadBootMask(file) {
    if (!bootIntroAvailable) return;
    if (!file) return;
    var status = $('webBootIntroStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    if (status) status.textContent = '正在上传并生成开机遮罩…';
    putBinary('/api/boot-intro/mask', file, 'image/png')
      .then(function (data) {
        applyBootIntroData(data);
        var msg = '自定义开机遮罩已上传并启用，重启掌机后生效。';
        if (status) status.textContent = msg;
        toast(msg, 'ok');
      })
      .catch(function (error) {
        if (status) status.textContent = '上传开机遮罩失败：' + error.message;
        showError(error, '上传开机遮罩失败');
      });
  }


  var ledState = {
    available: false,
    config: null,
    defaults: null,
    runtime: null,
  };

  var LED_ACTIONS_GPIO = [
    ['keep', '不干预'],
    ['auto', '系统自动'],
    ['on', '常亮'],
    ['off', '熄灭'],
    ['blink_slow', '慢闪'],
    ['blink_fast', '快闪'],
    ['breathe', '呼吸'],
  ];

  var LED_ACTIONS_CHG = [
    ['keep', '不干预'],
    ['auto', '系统自动'],
    ['on', '常亮'],
    ['off', '熄灭'],
    ['blink_slow', '慢闪 (1Hz)'],
    ['blink_fast', '快闪 (4Hz)'],
    ['breathe', '硬件呼吸'],
  ];

  var LED_SCENE_LABELS = {
    achievement: '成就解锁 (2.5s)',
    save_state: '即时存档 (0.5s)',
    sleep: '休眠待机',
    low_bat_3: '极低电量 3 档',
    low_bat_2: '低电量 2 档',
    low_bat_1: '低电量 1 档',
    charge_full: '已充满',
    charging: '充电中',
    link_active: '联机 / 传卡中',
    syncing: '云存档同步中',
    web_active: 'Web 服务开启中',
    quick_menu: '快捷菜单 / 暂停',
    in_game: '进入游戏',
    shelf: '货架 / 主界面',
  };

  var LED_DEFAULT_ORDER = [
    'achievement', 'save_state', 'sleep',
    'low_bat_3', 'low_bat_2', 'low_bat_1',
    'charge_full', 'charging',
    'link_active', 'syncing', 'web_active',
    'quick_menu', 'in_game', 'shelf',
  ];

  var LED_SIMPLE_GROUPS = [
    {
      title: '绿灯（界面、游玩与事件）',
      slot: 'work',
      dot: 'led-dot-green',
      actions: LED_ACTIONS_GPIO,
      allowMs: true,
      keys: ['shelf', 'in_game', 'quick_menu', 'sleep', 'syncing', 'link_active', 'achievement', 'save_state', 'web_active'],
    },
    {
      title: '红灯（低电量梯度提醒）',
      slot: 'lowpwr',
      dot: 'led-dot-red',
      actions: LED_ACTIONS_GPIO,
      allowMs: true,
      keys: ['low_bat_1', 'low_bat_2', 'low_bat_3'],
    },
    {
      title: '橙灯（充电指示）',
      slot: 'chg',
      dot: 'led-dot-orange',
      actions: LED_ACTIONS_CHG,
      allowMs: false,
      keys: ['charging', 'charge_full'],
    },
  ];

  var LED_STATE_NAMES = {
    any: '',
    shelf: '货架',
    in_game: '游戏中',
    quick_menu: '快捷菜单',
    sleep: '休眠',
  };

  var LED_POWER_NAMES = {
    any: '',
    charging: '充电中',
    discharging: '未充电',
    full: '已充满',
  };

  function ledFmtMin(m) {
    var hh = String(Math.floor(m / 60)).padStart(2, '0');
    var mm = String(m % 60).padStart(2, '0');
    return hh + ':' + mm;
  }

  function ledCustomCondSummary(c) {
    var parts = [];
    if (c.state && c.state !== 'any' && LED_STATE_NAMES[c.state]) parts.push(LED_STATE_NAMES[c.state]);
    if (c.power && c.power !== 'any' && LED_POWER_NAMES[c.power]) parts.push(LED_POWER_NAMES[c.power]);
    if (c.bat_min != null && c.bat_max != null) {
      parts.push(c.bat_min + '%–' + c.bat_max + '%');
    } else if (c.bat_min != null) {
      parts.push('≥' + c.bat_min + '%');
    } else if (c.bat_max != null) {
      parts.push('≤' + c.bat_max + '%');
    }
    if (c.time_start_min != null && c.time_end_min != null) {
      parts.push(ledFmtMin(c.time_start_min) + '–' + ledFmtMin(c.time_end_min));
    }
    return parts.length ? parts.join(' · ') : '始终命中';
  }

  function ledEnsureOrder(rules) {
    rules.custom_scenes = Array.isArray(rules.custom_scenes) ? rules.custom_scenes : [];
    var validCustom = {};
    rules.custom_scenes.forEach(function (c) { validCustom[c.id] = c; });
    var raw = Array.isArray(rules.scene_order) && rules.scene_order.length ? rules.scene_order : LED_DEFAULT_ORDER.slice();
    var out = [];
    var seen = {};
    raw.forEach(function (k) {
      if ((LED_SCENE_LABELS[k] || validCustom[k]) && !seen[k]) {
        seen[k] = true;
        out.push(k);
      }
    });
    LED_DEFAULT_ORDER.forEach(function (k) {
      if (!seen[k]) { seen[k] = true; out.push(k); }
    });
    rules.custom_scenes.forEach(function (c) {
      if (!seen[c.id]) { seen[c.id] = true; out.push(c.id); }
    });
    rules.scene_order = out;
    return validCustom;
  }

  function ledActionSupportsPeriod(act) {
    return act === 'breathe' || act === 'blink_slow' || act === 'blink_fast';
  }

  function ledDefaultPeriod(act) {
    if (act === 'breathe') return 2400;
    if (act === 'blink_slow') return 1000;
    if (act === 'blink_fast') return 250;
    return 1000;
  }

  function ledFillSelect(sel, options, selectedVal) {
    if (!sel) return;
    sel.innerHTML = '';
    options.forEach(function (pair) {
      var opt = document.createElement('option');
      opt.value = pair[0];
      opt.textContent = pair[1];
      if (pair[0] === selectedVal) opt.selected = true;
      sel.appendChild(opt);
    });
  }

  function ledActiveProfile() {
    if (!ledState.config || !ledState.config.profiles || !ledState.config.profiles.length) return null;
    var id = ledState.config.active_profile_id;
    for (var i = 0; i < ledState.config.profiles.length; i++) {
      if (ledState.config.profiles[i].id === id) return ledState.config.profiles[i];
    }
    return ledState.config.profiles[0];
  }

  function ledFmtEffect(eff) {
    if (!eff) return 'auto';
    var name = eff.action || 'auto';
    return eff.period_ms ? (name + '(' + eff.period_ms + 'ms)') : name;
  }

  function ledMakeSlotCell(ruleObj, slotName, dotClass, actions, allowMs) {
    var cell = document.createElement('div');
    cell.className = 'led-scene-cell';
    var dot = document.createElement('span');
    dot.className = 'led-dot ' + dotClass;
    cell.appendChild(dot);

    var slotObj = ruleObj[slotName] || { action: 'keep' };
    ruleObj[slotName] = slotObj;

    var sel = document.createElement('select');
    ledFillSelect(sel, actions, slotObj.action || 'keep');
    sel.classList.toggle('is-keep', (slotObj.action || 'keep') === 'keep');
    cell.appendChild(sel);

    var msWrap = null;
    var msInput = null;
    if (allowMs) {
      msWrap = document.createElement('span');
      msWrap.className = 'led-ms-wrap';
      msWrap.hidden = !ledActionSupportsPeriod(slotObj.action);
      msInput = document.createElement('input');
      msInput.type = 'number';
      msInput.className = 'led-ms-input';
      msInput.min = slotObj.action === 'breathe' ? '300' : '100';
      msInput.max = '20000';
      msInput.step = '50';
      msInput.value = slotObj.period_ms != null ? String(slotObj.period_ms) : String(ledDefaultPeriod(slotObj.action));
      msInput.addEventListener('change', function () {
        var v = parseInt(msInput.value, 10);
        if (!isNaN(v)) slotObj.period_ms = v;
      });
      var msUnit = document.createElement('span');
      msUnit.className = 'led-ms-unit';
      msUnit.textContent = 'ms';
      msWrap.appendChild(msInput);
      msWrap.appendChild(msUnit);
      cell.appendChild(msWrap);
    }

    sel.addEventListener('change', function () {
      slotObj.action = sel.value;
      sel.classList.toggle('is-keep', sel.value === 'keep');
      if (msInput && msWrap) {
        var show = ledActionSupportsPeriod(sel.value);
        msWrap.hidden = !show;
        if (show) {
          msInput.min = sel.value === 'breathe' ? '300' : '100';
          if (!slotObj.period_ms) {
            slotObj.period_ms = ledDefaultPeriod(sel.value);
          }
          msInput.value = String(slotObj.period_ms);
        } else {
          delete slotObj.period_ms;
        }
      }
    });

    return cell;
  }

  function renderLedCard() {
    var cfg = ledState.config;
    if (!cfg) return;
    if ($('webLedEnabled')) $('webLedEnabled').checked = !!cfg.enabled;
    if ($('webLedSchedEnabled')) $('webLedSchedEnabled').checked = !!cfg.schedule_enabled;

    var viewMode = cfg.rule_view_mode === 'by_scene' ? 'by_scene' : 'by_led';
    document.querySelectorAll('[data-led-view]').forEach(function (b) {
      b.classList.toggle('active', b.getAttribute('data-led-view') === viewMode);
    });
    if ($('webLedOpenCustom')) $('webLedOpenCustom').hidden = (viewMode !== 'by_scene');
    if ($('webLedBgmRhythmBar')) $('webLedBgmRhythmBar').hidden = (viewMode !== 'by_scene');
    if (viewMode !== 'by_scene' && $('webLedCustomForm')) $('webLedCustomForm').hidden = true;

    var rt = ledState.runtime || {};
    if ($('webLedRuntime')) {
      var availTxt = ledState.available ? '指示灯接口已就绪' : '未检测到可用的 sysfs 指示灯';
      var batTxt = rt.battery_percent != null ? ('电量 ' + rt.battery_percent + '%' + (rt.charge_full ? ' (已满)' : rt.charging ? ' (充电中)' : '')) : '';
      var effTxt = '绿:' + ledFmtEffect(rt.effective_work) + ' 红:' + ledFmtEffect(rt.effective_lowpwr) + ' 橙:' + ledFmtEffect(rt.effective_chg);
      $('webLedRuntime').textContent = [availTxt, batTxt, effTxt].filter(Boolean).join(' · ');
    }

    // Preview dropdowns (populate once)
    if ($('webLedPrevWork') && !$('webLedPrevWork').options.length) {
      ledFillSelect($('webLedPrevWork'), LED_ACTIONS_GPIO, 'breathe');
      ledFillSelect($('webLedPrevLowpwr'), LED_ACTIONS_GPIO, 'keep');
      ledFillSelect($('webLedPrevChg'), LED_ACTIONS_CHG, 'keep');
    }

    // Profile chips
    var chips = $('webLedProfileChips');
    if (chips) {
      chips.innerHTML = '';
      (cfg.profiles || []).forEach(function (prof) {
        var btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'chip' + (prof.id === cfg.active_profile_id ? ' active' : '');
        btn.textContent = prof.name;
        btn.addEventListener('click', function () {
          switchLedMode(prof.id);
        });
        chips.appendChild(btn);
      });
    }

    // Schedule list
    var schedList = $('webLedSchedList');
    if (schedList) {
      schedList.innerHTML = '';
      if (!cfg.schedules || !cfg.schedules.length) {
        var empty = document.createElement('p');
        empty.className = 'hint';
        empty.textContent = '暂无定时切换规则，点击上方「+ 添加」。';
        schedList.appendChild(empty);
      } else {
        cfg.schedules.forEach(function (item, idx) {
          var row = document.createElement('div');
          row.className = 'led-sched-row';

          var chk = document.createElement('input');
          chk.type = 'checkbox';
          chk.checked = !!item.enabled;
          chk.addEventListener('change', function () { item.enabled = chk.checked; });

          var timeInput = document.createElement('input');
          timeInput.type = 'time';
          var hh = String(item.hour || 0).padStart(2, '0');
          var mm = String(item.minute || 0).padStart(2, '0');
          timeInput.value = hh + ':' + mm;
          timeInput.addEventListener('change', function () {
            var parts = (timeInput.value || '00:00').split(':');
            item.hour = Math.min(23, Math.max(0, parseInt(parts[0], 10) || 0));
            item.minute = Math.min(59, Math.max(0, parseInt(parts[1], 10) || 0));
          });

          var arrow = document.createElement('span');
          arrow.textContent = '→ 切换为';
          arrow.className = 'hint';

          var sel = document.createElement('select');
          (cfg.profiles || []).forEach(function (p) {
            var opt = document.createElement('option');
            opt.value = p.id;
            opt.textContent = p.name;
            if (p.id === item.profile_id) opt.selected = true;
            sel.appendChild(opt);
          });
          sel.addEventListener('change', function () { item.profile_id = sel.value; });

          var del = document.createElement('button');
          del.type = 'button';
          del.className = 'btn danger';
          del.textContent = '删除';
          del.addEventListener('click', function () {
            cfg.schedules.splice(idx, 1);
            renderLedCard();
          });

          row.appendChild(chk);
          row.appendChild(timeInput);
          row.appendChild(arrow);
          row.appendChild(sel);
          row.appendChild(del);
          schedList.appendChild(row);
        });
      }
    }

    // Active profile rules
    var prof = ledActiveProfile();
    if (!prof || !prof.rules) return;
    var rules = prof.rules;
    var validCustom = ledEnsureOrder(rules);

    if ($('webLedEditingName')) $('webLedEditingName').textContent = prof.name;
    if ($('webLedPreviewModeName')) $('webLedPreviewModeName').textContent = prof.name;
    if ($('webLedSuppressCharge')) $('webLedSuppressCharge').checked = !!rules.suppress_low_battery_while_charging;
    if ($('webLedSuppressOrangeGame')) $('webLedSuppressOrangeGame').checked = !!rules.suppress_orange_in_game;
    if ($('webLedLow1')) $('webLedLow1').value = String(rules.low_bat_1_pct);
    if ($('webLedLow2')) $('webLedLow2').value = String(rules.low_bat_2_pct);
    if ($('webLedLow3')) $('webLedLow3').value = String(rules.low_bat_3_pct);
    if ($('webLedBgmRhythm')) $('webLedBgmRhythm').value = rules.bgm_rhythm_led || 'off';
    if ($('webLedDeleteProfile')) $('webLedDeleteProfile').disabled = (cfg.profiles.length <= 1);

    var ruleHint = $('webLedRuleHint');
    if (ruleHint) {
      ruleHint.textContent = viewMode === 'by_led'
        ? '常规视图按灯颜色分栏，互不冲突；如需调整跨场景优先级或添加自定义条件，可切换到「高级」。'
        : '高级视图优先级从上到下：命中后仅覆盖非「不干预」的灯，点 ↑ ↓ 调整顺序，也可添加自定义场景。';
    }

    var table = $('webLedSceneTable');
    if (!table) return;
    table.innerHTML = '';

    if (viewMode === 'by_led') {
      LED_SIMPLE_GROUPS.forEach(function (group) {
        var title = document.createElement('div');
        title.className = 'led-group-title';
        title.textContent = group.title;
        table.appendChild(title);

        group.keys.forEach(function (key) {
          var rule = rules[key];
          if (!rule) return;
          var row = document.createElement('div');
          row.className = 'led-simple-row';

          var lbl = document.createElement('label');
          lbl.className = 'check';
          var chk = document.createElement('input');
          chk.type = 'checkbox';
          chk.checked = !!rule.enabled;
          chk.addEventListener('change', function () { rule.enabled = chk.checked; });
          var sp = document.createElement('span');
          sp.textContent = LED_SCENE_LABELS[key] || key;
          lbl.appendChild(chk);
          lbl.appendChild(sp);
          row.appendChild(lbl);

          row.appendChild(ledMakeSlotCell(rule, group.slot, group.dot, group.actions, group.allowMs));
          table.appendChild(row);
        });
      });

      if (rules.custom_scenes.length) {
        var ctitle = document.createElement('div');
        ctitle.className = 'led-group-title';
        ctitle.textContent = '自定义场景（在「高级」中调整顺序或删除）';
        table.appendChild(ctitle);
        rules.custom_scenes.forEach(function (c) {
          var crow = document.createElement('div');
          crow.className = 'led-simple-row';
          var clbl = document.createElement('label');
          clbl.className = 'check';
          var cchk = document.createElement('input');
          cchk.type = 'checkbox';
          cchk.checked = !!c.enabled;
          cchk.addEventListener('change', function () { c.enabled = cchk.checked; });
          var csp = document.createElement('span');
          csp.textContent = c.name;
          clbl.appendChild(cchk);
          clbl.appendChild(csp);
          crow.appendChild(clbl);

          var ctag = document.createElement('span');
          ctag.className = 'led-cond-tag';
          ctag.textContent = ledCustomCondSummary(c);
          crow.appendChild(ctag);
          table.appendChild(crow);
        });
      }
      syncLedAvailability();
      return;
    }

    // Advanced ("高级"): flat priority list top-to-bottom with ↑ ↓ reorder & custom scenes
    rules.scene_order.forEach(function (key, idx) {
      var customObj = validCustom[key] || null;
      var rule = customObj || rules[key];
      if (!rule) return;

      var row = document.createElement('div');
      row.className = 'led-scene-row';

      var head = document.createElement('div');
      head.className = 'led-scene-head';

      var titleWrap = document.createElement('div');
      titleWrap.className = 'led-scene-title';

      var rank = document.createElement('span');
      rank.className = 'led-rank';
      rank.textContent = '#' + (idx + 1);
      titleWrap.appendChild(rank);

      var lbl = document.createElement('label');
      lbl.className = 'check';
      var chk = document.createElement('input');
      chk.type = 'checkbox';
      chk.checked = !!rule.enabled;
      chk.addEventListener('change', function () { rule.enabled = chk.checked; });
      var sp = document.createElement('span');
      sp.textContent = customObj ? customObj.name : (LED_SCENE_LABELS[key] || key);
      lbl.appendChild(chk);
      lbl.appendChild(sp);
      titleWrap.appendChild(lbl);

      if (customObj) {
        var ctag = document.createElement('span');
        ctag.className = 'led-cond-tag';
        ctag.textContent = ledCustomCondSummary(customObj);
        titleWrap.appendChild(ctag);
      }
      head.appendChild(titleWrap);

      var btns = document.createElement('div');
      btns.className = 'led-order-btns';

      var upBtn = document.createElement('button');
      upBtn.type = 'button';
      upBtn.className = 'btn';
      upBtn.textContent = '↑';
      upBtn.title = '提高优先级';
      upBtn.disabled = idx === 0;
      upBtn.addEventListener('click', function () {
        if (idx <= 0) return;
        var tmp = rules.scene_order[idx - 1];
        rules.scene_order[idx - 1] = rules.scene_order[idx];
        rules.scene_order[idx] = tmp;
        renderLedCard();
      });
      btns.appendChild(upBtn);

      var dnBtn = document.createElement('button');
      dnBtn.type = 'button';
      dnBtn.className = 'btn';
      dnBtn.textContent = '↓';
      dnBtn.title = '降低优先级';
      dnBtn.disabled = idx === rules.scene_order.length - 1;
      dnBtn.addEventListener('click', function () {
        if (idx >= rules.scene_order.length - 1) return;
        var tmp = rules.scene_order[idx + 1];
        rules.scene_order[idx + 1] = rules.scene_order[idx];
        rules.scene_order[idx] = tmp;
        renderLedCard();
      });
      btns.appendChild(dnBtn);

      if (customObj) {
        var delBtn = document.createElement('button');
        delBtn.type = 'button';
        delBtn.className = 'btn danger';
        delBtn.textContent = '×';
        delBtn.title = '删除自定义场景';
        delBtn.addEventListener('click', function () {
          rules.custom_scenes = rules.custom_scenes.filter(function (c) { return c.id !== customObj.id; });
          rules.scene_order = rules.scene_order.filter(function (k) { return k !== customObj.id; });
          renderLedCard();
        });
        btns.appendChild(delBtn);
      }

      head.appendChild(btns);
      row.appendChild(head);

      var slotsWrap = document.createElement('div');
      slotsWrap.className = 'led-scene-slots';
      slotsWrap.appendChild(ledMakeSlotCell(rule, 'work', 'led-dot-green', LED_ACTIONS_GPIO, true));
      slotsWrap.appendChild(ledMakeSlotCell(rule, 'lowpwr', 'led-dot-red', LED_ACTIONS_GPIO, true));
      slotsWrap.appendChild(ledMakeSlotCell(rule, 'chg', 'led-dot-orange', LED_ACTIONS_CHG, false));
      row.appendChild(slotsWrap);
      table.appendChild(row);
    });
    syncLedAvailability();
  }

  function syncLedAvailability() {
    var card = $('webLedCard');
    if (!card) return;
    var ok = !!ledState.available;
    card.classList.toggle('is-unavailable', !ok);
    if ($('webLedUnavailableBanner')) $('webLedUnavailableBanner').hidden = ok;
    if (!ok) {
      card.querySelectorAll('input, select, button').forEach(function (el) {
        el.disabled = true;
      });
    } else {
      card.querySelectorAll('input, select, button').forEach(function (el) {
        if (el.id === 'webLedDeleteProfile') return;
        if (el.classList.contains('btn') && (el.textContent === '↑' || el.textContent === '↓')) return;
        el.disabled = false;
      });
    }
  }

  function loadLedConfig() {
    if (!$('webLedCard')) return Promise.resolve();
    return api('/api/led')
      .then(function (data) {
        if (!data) return;
        ledState.available = !!data.available;
        ledState.config = data.config;
        ledState.defaults = data.defaults;
        ledState.runtime = data.runtime || {};
        renderLedCard();
      })
      .catch(function (error) {
        if ($('webLedStatus')) $('webLedStatus').textContent = '读取指示灯配置失败：' + error.message;
      });
  }

  function collectLedTopFields() {
    var cfg = ledState.config;
    if (!cfg) return null;
    if ($('webLedEnabled')) cfg.enabled = $('webLedEnabled').checked;
    if ($('webLedSchedEnabled')) cfg.schedule_enabled = $('webLedSchedEnabled').checked;
    var prof = ledActiveProfile();
    if (prof && prof.rules) {
      if ($('webLedSuppressCharge')) prof.rules.suppress_low_battery_while_charging = $('webLedSuppressCharge').checked;
      if ($('webLedSuppressOrangeGame')) prof.rules.suppress_orange_in_game = $('webLedSuppressOrangeGame').checked;
      if ($('webLedLow1')) prof.rules.low_bat_1_pct = parseInt($('webLedLow1').value, 10) || 20;
      if ($('webLedLow2')) prof.rules.low_bat_2_pct = parseInt($('webLedLow2').value, 10) || 10;
      if ($('webLedLow3')) prof.rules.low_bat_3_pct = parseInt($('webLedLow3').value, 10) || 5;
      if ($('webLedBgmRhythm')) prof.rules.bgm_rhythm_led = $('webLedBgmRhythm').value || 'off';
    }
    return cfg;
  }

  function saveLedConfig() {
    if (!ledState.available) return;
    var cfg = collectLedTopFields();
    if (!cfg) return;
    var status = $('webLedStatus');
    if (status) status.textContent = '正在保存指示灯配置…';
    apiWrite('/api/led', cfg)
      .then(function (data) {
        if (data && data.config) ledState.config = data.config;
        renderLedCard();
        if (status) status.textContent = '已保存并实时应用到掌机。';
        setTimeout(loadLedConfig, 600);
      })
      .catch(function (error) {
        if (status) status.textContent = '保存失败：' + error.message;
        showError(error, '保存指示灯配置失败');
      });
  }

  function switchLedMode(profileId) {
    if (!ledState.available) return;
    if (!ledState.config) return;
    ledState.config.active_profile_id = profileId;
    renderLedCard();
    var status = $('webLedStatus');
    if (status) status.textContent = '正在切换模式…';
    apiWrite('/api/led/mode', { profile_id: profileId })
      .then(function (data) {
        if (data && data.config) ledState.config = data.config;
        renderLedCard();
        if (status) status.textContent = '已切换模式并实时生效。';
        setTimeout(loadLedConfig, 600);
      })
      .catch(function (error) {
        if (status) status.textContent = '切换模式失败：' + error.message;
        showError(error, '切换模式失败');
      });
  }

  function runLedPreview(stop) {
    if (!ledState.available) return;
    var status = $('webLedStatus');
    var payload = stop ? { stop: true } : {
      stop: false,
      duration_secs: 5,
      work: {
        action: $('webLedPrevWork') ? $('webLedPrevWork').value : 'keep',
        period_ms: $('webLedPrevWorkMs') ? (parseInt($('webLedPrevWorkMs').value, 10) || 2400) : 2400,
      },
      lowpwr: {
        action: $('webLedPrevLowpwr') ? $('webLedPrevLowpwr').value : 'keep',
        period_ms: $('webLedPrevLowpwrMs') ? (parseInt($('webLedPrevLowpwrMs').value, 10) || 1600) : 1600,
      },
      chg: {
        action: $('webLedPrevChg') ? $('webLedPrevChg').value : 'keep',
      },
    };
    apiWrite('/api/led/preview', payload)
      .then(function () {
        if (status) status.textContent = stop ? '已停止预览，恢复当前模式。' : '已发送 5 秒试灯预览到掌机。';
      })
      .catch(function (error) {
        if (status) status.textContent = '预览失败：' + error.message;
      });
  }

  function parseLedTimeMin(str) {
    if (!str || str.indexOf(':') < 0) return null;
    var parts = str.split(':');
    var h = parseInt(parts[0], 10);
    var m = parseInt(parts[1], 10);
    if (isNaN(h) || isNaN(m)) return null;
    return Math.min(23, Math.max(0, h)) * 60 + Math.min(59, Math.max(0, m));
  }

  function bindLedEvents() {
    document.querySelectorAll('[data-led-tab]').forEach(function (btn) {
      btn.addEventListener('click', function () {
        var target = btn.getAttribute('data-led-tab');
        document.querySelectorAll('[data-led-tab]').forEach(function (b) {
          b.classList.toggle('active', b.getAttribute('data-led-tab') === target);
        });
        document.querySelectorAll('[data-led-panel]').forEach(function (panel) {
          panel.hidden = panel.getAttribute('data-led-panel') !== target;
        });
      });
    });
    document.querySelectorAll('[data-led-view]').forEach(function (btn) {
      btn.addEventListener('click', function () {
        if (!ledState.config) return;
        ledState.config.rule_view_mode = btn.getAttribute('data-led-view') === 'by_scene' ? 'by_scene' : 'by_led';
        renderLedCard();
      });
    });
    if ($('webLedOpenCustom') && $('webLedCustomForm')) {
      $('webLedOpenCustom').addEventListener('click', function () {
        $('webLedCustomForm').hidden = !$('webLedCustomForm').hidden;
        if (!$('webLedCustomForm').hidden && $('webLedCustomName')) $('webLedCustomName').focus();
      });
    }
    if ($('webLedCustomCancel') && $('webLedCustomForm')) {
      $('webLedCustomCancel').addEventListener('click', function () {
        $('webLedCustomForm').hidden = true;
      });
    }
    if ($('webLedCustomAdd')) {
      $('webLedCustomAdd').addEventListener('click', function () {
        var prof = ledActiveProfile();
        if (!prof || !prof.rules) return;
        var name = ($('webLedCustomName') && $('webLedCustomName').value || '').trim() || '自定义场景';
        var stateVal = $('webLedCustomState') ? $('webLedCustomState').value : 'any';
        var powerVal = $('webLedCustomPower') ? $('webLedCustomPower').value : 'any';
        var bMinRaw = $('webLedCustomBatMin') ? $('webLedCustomBatMin').value.trim() : '';
        var bMaxRaw = $('webLedCustomBatMax') ? $('webLedCustomBatMax').value.trim() : '';
        var tStart = parseLedTimeMin($('webLedCustomTimeStart') ? $('webLedCustomTimeStart').value : '');
        var tEnd = parseLedTimeMin($('webLedCustomTimeEnd') ? $('webLedCustomTimeEnd').value : '');
        var id = 'custom_' + Date.now();
        var item = {
          id: id,
          name: name,
          enabled: true,
          state: stateVal,
          power: powerVal,
          work: { action: 'keep' },
          lowpwr: { action: 'keep' },
          chg: { action: 'keep' },
        };
        if (bMinRaw !== '' && !isNaN(parseInt(bMinRaw, 10))) item.bat_min = Math.min(100, Math.max(0, parseInt(bMinRaw, 10)));
        if (bMaxRaw !== '' && !isNaN(parseInt(bMaxRaw, 10))) item.bat_max = Math.min(100, Math.max(0, parseInt(bMaxRaw, 10)));
        if (tStart != null && tEnd != null) {
          item.time_start_min = tStart;
          item.time_end_min = tEnd;
        }
        ledEnsureOrder(prof.rules);
        prof.rules.custom_scenes.push(item);
        prof.rules.scene_order.unshift(id);
        if ($('webLedCustomName')) $('webLedCustomName').value = '';
        if ($('webLedCustomBatMin')) $('webLedCustomBatMin').value = '';
        if ($('webLedCustomBatMax')) $('webLedCustomBatMax').value = '';
        if ($('webLedCustomTimeStart')) $('webLedCustomTimeStart').value = '';
        if ($('webLedCustomTimeEnd')) $('webLedCustomTimeEnd').value = '';
        if ($('webLedCustomForm')) $('webLedCustomForm').hidden = true;
        renderLedCard();
      });
    }
    if ($('webLedBgmRhythm')) {
      $('webLedBgmRhythm').addEventListener('change', function () {
        var prof = ledActiveProfile();
        if (prof && prof.rules) prof.rules.bgm_rhythm_led = $('webLedBgmRhythm').value || 'off';
      });
    }
    if ($('webLedSave')) $('webLedSave').addEventListener('click', saveLedConfig);
    if ($('webLedReset')) {
      $('webLedReset').addEventListener('click', function () {
        if (!ledState.defaults) return;
        if (!window.confirm('确认将所有 LED 模式与定时规则恢复为默认配置吗？')) return;
        ledState.config = JSON.parse(JSON.stringify(ledState.defaults));
        renderLedCard();
        saveLedConfig();
      });
    }
    if ($('webLedNewProfile')) {
      $('webLedNewProfile').addEventListener('click', function () {
        var cur = ledActiveProfile();
        if (!cur || !ledState.config) return;
        var name = window.prompt('请输入新模式名称：', cur.name + ' 副本');
        if (!name || !name.trim()) return;
        var id = 'mode_' + Date.now();
        ledState.config.profiles.push({
          id: id,
          name: name.trim(),
          rules: JSON.parse(JSON.stringify(cur.rules)),
        });
        ledState.config.active_profile_id = id;
        renderLedCard();
        saveLedConfig();
      });
    }
    if ($('webLedRenameProfile')) {
      $('webLedRenameProfile').addEventListener('click', function () {
        var cur = ledActiveProfile();
        if (!cur) return;
        var name = window.prompt('重命名当前模式：', cur.name);
        if (!name || !name.trim()) return;
        cur.name = name.trim();
        renderLedCard();
        saveLedConfig();
      });
    }
    if ($('webLedDeleteProfile')) {
      $('webLedDeleteProfile').addEventListener('click', function () {
        var cfg = ledState.config;
        var cur = ledActiveProfile();
        if (!cfg || !cur || cfg.profiles.length <= 1) return;
        if (!window.confirm('确认删除模式「' + cur.name + '」吗？')) return;
        cfg.profiles = cfg.profiles.filter(function (p) { return p.id !== cur.id; });
        cfg.active_profile_id = cfg.profiles[0].id;
        cfg.schedules = (cfg.schedules || []).filter(function (s) { return s.profile_id !== cur.id; });
        renderLedCard();
        saveLedConfig();
      });
    }
    if ($('webLedAddSched')) {
      $('webLedAddSched').addEventListener('click', function () {
        if (!ledState.config || !ledState.config.profiles.length) return;
        ledState.config.schedules = ledState.config.schedules || [];
        ledState.config.schedules.push({
          id: 'sched_' + Date.now(),
          enabled: true,
          hour: 22,
          minute: 0,
          profile_id: ledState.config.profiles[0].id,
        });
        renderLedCard();
      });
    }
    if ($('webLedPrevWork') && $('webLedPrevWorkMsWrap')) {
      $('webLedPrevWork').addEventListener('change', function () {
        $('webLedPrevWorkMsWrap').hidden = !ledActionSupportsPeriod($('webLedPrevWork').value);
      });
    }
    if ($('webLedPrevLowpwr') && $('webLedPrevLowpwrMsWrap')) {
      $('webLedPrevLowpwr').addEventListener('change', function () {
        $('webLedPrevLowpwrMsWrap').hidden = !ledActionSupportsPeriod($('webLedPrevLowpwr').value);
      });
    }
    if ($('webLedPreviewRun')) $('webLedPreviewRun').addEventListener('click', function () { runLedPreview(false); });
    if ($('webLedPreviewStop')) $('webLedPreviewStop').addEventListener('click', function () { runLedPreview(true); });
  }


  // --- Platform-switch SFX settings ---
  var switchSfxState = {
    config: null,
    targets: [],
    builtinSounds: [],
    customFiles: [],
    uploadTargetKey: null,
    audioEl: null
  };

  function sfxLabelForSpec(spec) {
    if (!spec) return '默认';
    for (var i = 0; i < switchSfxState.builtinSounds.length; i++) {
      if (switchSfxState.builtinSounds[i].spec === spec) {
        return switchSfxState.builtinSounds[i].label;
      }
    }
    if (spec.indexOf('file:') === 0) {
      return '自定义 · ' + spec.slice(5);
    }
    return spec;
  }

  function sfxActiveProfile() {
    var cfg = switchSfxState.config;
    if (!cfg || !Array.isArray(cfg.profiles)) return null;
    for (var i = 0; i < cfg.profiles.length; i++) {
      if (cfg.profiles[i].id === cfg.active_profile_id) return cfg.profiles[i];
    }
    return cfg.profiles[0] || null;
  }

  function sfxPlayPreview(spec) {
    if (!spec || spec === 'none') return;
    try {
      if (!switchSfxState.audioEl) {
        switchSfxState.audioEl = new Audio();
      }
      var el = switchSfxState.audioEl;
      el.pause();
      el.src = '/api/sfx/preview?spec=' + encodeURIComponent(spec) + '&t=' + Date.now();
      var vol = switchSfxState.config ? Number(switchSfxState.config.volume || 75) : 75;
      el.volume = Math.max(0.1, Math.min(1.0, vol / 100));
      el.play().catch(function () {});
    } catch (_) {}
  }

  function renderSwitchSfx() {
    var cfg = switchSfxState.config;
    if (!cfg || !$('webSwitchSfxCard')) return;

    if ($('webSfxEnabled')) $('webSfxEnabled').checked = !!cfg.enabled;
    var vol = Number(cfg.volume || 75);
    if ($('webSfxVolume')) $('webSfxVolume').value = String(vol);
    if ($('webSfxVolumeVal')) $('webSfxVolumeVal').textContent = vol + '%';
    var cartSel = $('webSfxCartSound');
    if (cartSel) {
      var cartSound = cfg.cart_sfx || 'cart_tick';
      cartSel.value = cartSound;
      if (cartSel.value !== cartSound) cartSel.value = 'cart_tick';
    }

    var sel = $('webSfxProfile');
    if (sel) {
      sel.innerHTML = '';
      (cfg.profiles || []).forEach(function (p) {
        var opt = document.createElement('option');
        opt.value = p.id;
        opt.textContent = p.builtin ? p.name : ('自定义 · ' + p.name);
        if (p.id === cfg.active_profile_id) opt.selected = true;
        sel.appendChild(opt);
      });
    }

    var active = sfxActiveProfile();
    if (!active) return;
    if ($('webSfxProfileDesc')) {
      $('webSfxProfileDesc').textContent = active.description || '';
    }
    if ($('webSfxDelBtn')) {
      $('webSfxDelBtn').hidden = !!active.builtin;
    }
    if ($('webSfxCustomMeta')) {
      $('webSfxCustomMeta').hidden = !!active.builtin;
    }
    if (!active.builtin) {
      if ($('webSfxCustomName')) $('webSfxCustomName').value = active.name || '';
      if ($('webSfxCustomDesc')) $('webSfxCustomDesc').value = active.description || '';
    }
    if ($('webSfxListTitle')) {
      $('webSfxListTitle').textContent = active.builtin
        ? '当前方案音效试听（内置方案不可直接修改，可点「复制方案」自定义）'
        : '自定义各平台音效（支持混搭内置音效或上传 WAV/OGG/MP3）';
    }

    var rowsEl = $('webSfxRows');
    if (!rowsEl) return;
    rowsEl.innerHTML = '';

    var targets = switchSfxState.targets || [];
    // For mechanical built-in scheme, show one concise row; for platform/custom, show all targets.
    var displayTargets = (active.builtin && active.kind === 'mechanical')
      ? targets.filter(function (item) { return item.key === 'default'; })
      : targets;

    displayTargets.forEach(function (item) {
      var row = document.createElement('div');
      row.className = 'sfx-row';

      var label = document.createElement('span');
      label.className = 'sfx-row-label';
      label.textContent = item.label;
      row.appendChild(label);

      var sounds = active.sounds || {};
      var currentSpec = sounds[item.key] || sounds['default'] || 'builtin:mechanical';
      var explicitSpec = sounds[item.key] || '';

      if (active.builtin) {
        var specText = document.createElement('span');
        specText.className = 'sfx-row-spec';
        specText.textContent = sfxLabelForSpec(currentSpec);
        row.appendChild(specText);

        var playBtn = document.createElement('button');
        playBtn.type = 'button';
        playBtn.className = 'btn';
        playBtn.textContent = '▶ 试听';
        playBtn.addEventListener('click', function () {
          sfxPlayPreview(currentSpec);
        });
        row.appendChild(playBtn);

        var spacer = document.createElement('span');
        row.appendChild(spacer);
      } else {
        var select = document.createElement('select');
        if (item.key !== 'default') {
          var inheritOpt = document.createElement('option');
          inheritOpt.value = '';
          inheritOpt.textContent = '跟随通用兜底';
          select.appendChild(inheritOpt);
        }
        var builtGroup = document.createElement('optgroup');
        builtGroup.label = '内置音效';
        (switchSfxState.builtinSounds || []).forEach(function (b) {
          var o = document.createElement('option');
          o.value = b.spec;
          o.textContent = b.label;
          builtGroup.appendChild(o);
        });
        select.appendChild(builtGroup);

        if (switchSfxState.customFiles && switchSfxState.customFiles.length) {
          var customGroup = document.createElement('optgroup');
          customGroup.label = '已上传音频';
          switchSfxState.customFiles.forEach(function (fname) {
            var o = document.createElement('option');
            o.value = 'file:' + fname;
            o.textContent = '自定义 · ' + fname;
            customGroup.appendChild(o);
          });
          select.appendChild(customGroup);
        }

        select.value = item.key === 'default' ? (explicitSpec || 'builtin:mechanical') : explicitSpec;
        select.addEventListener('change', function () {
          if (!active.sounds) active.sounds = {};
          if (!select.value && item.key !== 'default') {
            delete active.sounds[item.key];
          } else {
            active.sounds[item.key] = select.value || 'builtin:mechanical';
          }
        });
        row.appendChild(select);

        var playBtn2 = document.createElement('button');
        playBtn2.type = 'button';
        playBtn2.className = 'btn';
        playBtn2.textContent = '▶';
        playBtn2.title = '试听当前音效';
        playBtn2.addEventListener('click', function () {
          var s = (active.sounds && active.sounds[item.key])
            || (active.sounds && active.sounds['default'])
            || 'builtin:mechanical';
          sfxPlayPreview(s);
        });
        row.appendChild(playBtn2);

        var upBtn = document.createElement('button');
        upBtn.type = 'button';
        upBtn.className = 'btn';
        upBtn.textContent = '上传';
        upBtn.title = '上传自定义 WAV/OGG/MP3';
        upBtn.addEventListener('click', function () {
          switchSfxState.uploadTargetKey = item.key;
          var fi = $('webSfxFileInput');
          if (fi) {
            fi.value = '';
            fi.click();
          }
        });
        row.appendChild(upBtn);
      }

      rowsEl.appendChild(row);
    });
  }

  function loadSwitchSfx() {
    if (!$('webSwitchSfxCard')) return Promise.resolve();
    return api('/api/sfx')
      .then(function (data) {
        if (!data || !data.config) return;
        switchSfxState.config = data.config;
        switchSfxState.targets = data.targets || [];
        switchSfxState.builtinSounds = data.builtin_sounds || [];
        switchSfxState.customFiles = data.custom_files || [];
        renderSwitchSfx();
      })
      .catch(function (err) {
        if ($('webSfxStatus')) $('webSfxStatus').textContent = '读取切换音效配置失败：' + (err.message || err);
      });
  }

  function saveSwitchSfx(statusMsg) {
    if (!switchSfxState.config) return Promise.resolve();
    var active = sfxActiveProfile();
    if (active && !active.builtin) {
      if ($('webSfxCustomName')) {
        var nm = $('webSfxCustomName').value.trim();
        if (nm) active.name = nm;
      }
      if ($('webSfxCustomDesc')) {
        active.description = $('webSfxCustomDesc').value.trim();
      }
    }
    if ($('webSfxStatus')) $('webSfxStatus').textContent = '正在保存…';
    return apiWrite('/api/sfx', switchSfxState.config)
      .then(function (res) {
        if (res && res.config) switchSfxState.config = res.config;
        if (res && res.custom_files) switchSfxState.customFiles = res.custom_files;
        renderSwitchSfx();
        if ($('webSfxStatus')) $('webSfxStatus').textContent = statusMsg || '已保存并即时生效';
      })
      .catch(function (err) {
        if ($('webSfxStatus')) $('webSfxStatus').textContent = '保存失败：' + (err.message || err);
      });
  }

  function bindSwitchSfxEvents() {
    if (!$('webSwitchSfxCard')) return;
    if ($('webSfxEnabled')) {
      $('webSfxEnabled').addEventListener('change', function () {
        if (!switchSfxState.config) return;
        switchSfxState.config.enabled = !!$('webSfxEnabled').checked;
      });
    }
    if ($('webSfxVolume')) {
      $('webSfxVolume').addEventListener('input', function () {
        var v = Number($('webSfxVolume').value || 75);
        if ($('webSfxVolumeVal')) $('webSfxVolumeVal').textContent = v + '%';
        if (switchSfxState.config) switchSfxState.config.volume = v;
      });
    }
    if ($('webSfxCartSound')) {
      $('webSfxCartSound').addEventListener('change', function () {
        if (!switchSfxState.config) return;
        switchSfxState.config.cart_sfx = $('webSfxCartSound').value || 'cart_tick';
        if ($('webSfxStatus')) $('webSfxStatus').textContent = '已选择卡带音效，点击「保存音效设置」生效';
      });
    }
    if ($('webSfxCartPlayBtn')) {
      $('webSfxCartPlayBtn').addEventListener('click', function () {
        var key = $('webSfxCartSound') ? $('webSfxCartSound').value : 'cart_tick';
        var spec = key === 'cart_slide' ? 'builtin:cart_slide'
          : key === 'cart_blip' ? 'builtin:cart_blip'
          : key === 'cart_tick' ? 'builtin:cart_tick' : 'none';
        sfxPlayPreview(spec);
      });
    }
    if ($('webSfxProfile')) {
      $('webSfxProfile').addEventListener('change', function () {
        if (!switchSfxState.config) return;
        switchSfxState.config.active_profile_id = $('webSfxProfile').value;
        renderSwitchSfx();
      });
    }
    if ($('webSfxNewBtn')) {
      $('webSfxNewBtn').addEventListener('click', function () {
        if (!switchSfxState.config) return;
        var id = 'custom_' + Date.now().toString(36);
        var p = {
          id: id,
          name: '我的音效方案 ' + (switchSfxState.config.profiles.length - 1),
          builtin: false,
          kind: 'custom',
          description: '自定义混搭或上传音效方案',
          sounds: { default: 'builtin:mechanical' }
        };
        switchSfxState.config.profiles.push(p);
        switchSfxState.config.active_profile_id = id;
        renderSwitchSfx();
        if ($('webSfxStatus')) $('webSfxStatus').textContent = '已新建自定义方案，配置后请点击「保存音效设置」';
      });
    }
    if ($('webSfxDupBtn')) {
      $('webSfxDupBtn').addEventListener('click', function () {
        var active = sfxActiveProfile();
        if (!switchSfxState.config || !active) return;
        var id = 'custom_' + Date.now().toString(36);
        var clonedSounds = {};
        Object.keys(active.sounds || {}).forEach(function (k) {
          clonedSounds[k] = active.sounds[k];
        });
        var p = {
          id: id,
          name: (active.name || '方案') + ' (副本)',
          builtin: false,
          kind: 'custom',
          description: active.description || '',
          sounds: clonedSounds
        };
        switchSfxState.config.profiles.push(p);
        switchSfxState.config.active_profile_id = id;
        renderSwitchSfx();
        if ($('webSfxStatus')) $('webSfxStatus').textContent = '已复制为自定义方案，修改后请点击「保存音效设置」';
      });
    }
    if ($('webSfxDelBtn')) {
      $('webSfxDelBtn').addEventListener('click', function () {
        var active = sfxActiveProfile();
        if (!switchSfxState.config || !active || active.builtin) return;
        if (!confirm('确定删除自定义方案「' + active.name + '」吗？')) return;
        switchSfxState.config.profiles = switchSfxState.config.profiles.filter(function (p) {
          return p.id !== active.id;
        });
        switchSfxState.config.active_profile_id = 'platform';
        saveSwitchSfx('已删除方案并切回默认方案 2');
      });
    }
    if ($('webSfxFileInput')) {
      $('webSfxFileInput').addEventListener('change', function () {
        var file = $('webSfxFileInput').files && $('webSfxFileInput').files[0];
        var targetKey = switchSfxState.uploadTargetKey;
        if (!file || !targetKey) return;
        if (file.size > 1024 * 1024) {
          if ($('webSfxStatus')) $('webSfxStatus').textContent = '文件超过 1 MB，请选择更短的提示音';
          return;
        }
        if ($('webSfxStatus')) $('webSfxStatus').textContent = '正在上传 ' + file.name + '…';
        var url = '/api/sfx/upload?name=' + encodeURIComponent(file.name);
        fetch(url, {
          method: 'PUT',
          headers: {
            'X-Slot-Web': '1',
            'Content-Type': file.type || 'application/octet-stream'
          },
          body: file
        })
          .then(function (resp) { return resp.json().then(function (j) { return { ok: resp.ok, json: j }; }); })
          .then(function (r) {
            if (!r.ok || !r.json || !r.json.ok) {
              throw new Error((r.json && r.json.error) || '上传失败');
            }
            if (r.json.custom_files) switchSfxState.customFiles = r.json.custom_files;
            var active = sfxActiveProfile();
            if (active && !active.builtin) {
              if (!active.sounds) active.sounds = {};
              active.sounds[targetKey] = r.json.spec;
            }
            renderSwitchSfx();
            sfxPlayPreview(r.json.spec);
            if ($('webSfxStatus')) $('webSfxStatus').textContent = '已上传 ' + r.json.filename + '，点击「保存音效设置」生效';
          })
          .catch(function (err) {
            if ($('webSfxStatus')) $('webSfxStatus').textContent = '上传失败：' + (err.message || err);
          });
      });
    }
    if ($('webSfxSaveBtn')) {
      $('webSfxSaveBtn').addEventListener('click', function () {
        saveSwitchSfx('音效设置已保存并在掌机即时生效');
      });
    }
  }

  // --- Background-music settings and playlist ---
  var bgmState = {
    data: null,
    uploading: false,
    uploadingName: '',
    previewPath: null
  };

  function bgmTracks() {
    return bgmState.data && Array.isArray(bgmState.data.tracks)
      ? bgmState.data.tracks
      : [];
  }

  function bgmFormatBytes(bytes) {
    var value = Number(bytes) || 0;
    if (value < 1024) return value + ' B';
    if (value < 1024 * 1024) return (value / 1024).toFixed(1) + ' KB';
    return (value / (1024 * 1024)).toFixed(1) + ' MB';
  }

  function bgmSetStatus(message) {
    if ($('webBgmStatus')) $('webBgmStatus').textContent = message || '';
  }

  function bgmStopPreview() {
    var audio = $('webBgmPlayer');
    bgmState.previewPath = null;
    if (!audio) return;
    audio.pause();
    audio.removeAttribute('src');
    try {
      audio.load();
    } catch (_) {}
    audio.hidden = true;
  }

  function bgmTogglePreview(track) {
    var audio = $('webBgmPlayer');
    if (!audio || !track || !track.path) return;
    if (bgmState.previewPath === track.path && !audio.paused) {
      audio.pause();
      bgmState.previewPath = null;
      return;
    }
    bgmState.previewPath = track.path;
    audio.hidden = false;
    audio.src = '/api/bgm/file?path=' + encodeURIComponent(track.path) + '&t=' + Date.now();
    audio.volume = 0.85;
    var playing = audio.play();
    if (playing && typeof playing.catch === 'function') {
      playing.catch(function (error) {
        bgmState.previewPath = null;
        bgmSetStatus(t('web.bgm.previewFailed', { message: (error && error.message) || 'playback failed' }));
      });
    }
  }

  function bgmTrackRow(track) {
    var row = document.createElement('div');
    row.className = 'bgm-track';

    var main = document.createElement('div');
    main.className = 'bgm-track-main';
    var name = document.createElement('span');
    name.className = 'bgm-track-name';
    name.textContent = track.name || track.path;
    name.title = track.path || '';
    var meta = document.createElement('span');
    meta.className = 'bgm-track-meta';
    var parts = [];
    if (track.folder) parts.push(track.folder);
    parts.push(String(track.format || '').toUpperCase());
    parts.push(bgmFormatBytes(track.size));
    meta.textContent = parts.join(' · ');
    main.appendChild(name);
    main.appendChild(meta);
    row.appendChild(main);

    var preview = document.createElement('button');
    preview.type = 'button';
    preview.className = 'btn';
    preview.textContent = t('web.bgm.preview');
    preview.addEventListener('click', function () { bgmTogglePreview(track); });
    row.appendChild(preview);

    var remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'btn danger';
    remove.textContent = t('web.bgm.delete');
    remove.disabled = !isWritable() || bgmState.uploading;
    remove.addEventListener('click', function () { bgmDeleteTrack(track); });
    row.appendChild(remove);
    return row;
  }

  function bgmRender() {
    var data = bgmState.data;
    if (!data || !$('webBgmCard')) return;
    var settings = data.state || {};
    if ($('webBgmEnabled')) $('webBgmEnabled').checked = !!settings.enabled;
    if ($('webBgmMode')) {
      var mode = settings.mode || 'folder';
      $('webBgmMode').value = mode;
      if ($('webBgmMode').value !== mode) $('webBgmMode').value = 'folder';
    }
    if ($('webBgmVolume')) {
      var volume = settings.volume === null || settings.volume === undefined
        ? 'default'
        : String(settings.volume);
      $('webBgmVolume').value = volume;
      if ($('webBgmVolume').value !== volume) $('webBgmVolume').value = 'default';
    }
    var maxMb = Number(data.max_mb) || 32;
    if ($('webBgmUploadHint')) $('webBgmUploadHint').textContent = t('web.bgm.uploadHint', { mb: maxMb });
    var tracks = bgmTracks();
    if ($('webBgmSummary')) {
      $('webBgmSummary').textContent = tracks.length
        ? t('web.bgm.summary', { count: tracks.length, size: bgmFormatBytes(data.total_bytes || 0) })
        : '';
    }
    if ($('webBgmEmpty')) $('webBgmEmpty').hidden = tracks.length > 0;
    var list = $('webBgmTracks');
    if (list) {
      list.innerHTML = '';
      tracks.forEach(function (track) { list.appendChild(bgmTrackRow(track)); });
    }
    if (bgmState.previewPath && !tracks.some(function (track) {
      return track.path === bgmState.previewPath;
    })) {
      bgmStopPreview();
    }
  }

  function loadBgm() {
    if (!$('webBgmCard')) return Promise.resolve();
    return api('/api/bgm')
      .then(function (data) {
        if (!data) return;
        bgmState.data = data;
        bgmRender();
      })
      .catch(function (error) {
        bgmSetStatus(t('web.bgm.readFailed', { message: (error && error.message) || error }));
      });
  }

  function bgmSetTracks(tracks, totalBytes) {
    if (!bgmState.data || !Array.isArray(tracks)) return;
    bgmState.data.tracks = tracks;
    bgmState.data.track_count = tracks.length;
    bgmState.data.total_bytes = Number.isFinite(Number(totalBytes))
      ? Number(totalBytes)
      : tracks.reduce(function (sum, track) { return sum + (Number(track.size) || 0); }, 0);
  }

  function saveBgmSettings(event) {
    if (event) event.preventDefault();
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    if (!bgmState.data) return Promise.resolve();
    var rawVolume = $('webBgmVolume') ? $('webBgmVolume').value : 'default';
    var payload = {
      enabled: !!($('webBgmEnabled') && $('webBgmEnabled').checked),
      mode: $('webBgmMode') ? $('webBgmMode').value : 'folder',
      volume: rawVolume === 'default' ? null : Number(rawVolume)
    };
    var status = $('webBgmSettingsStatus');
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/bgm/settings', payload)
      .then(function (result) {
        if (result && result.state) bgmState.data.state = result.state;
        bgmRender();
        var message = t('web.bgm.saved');
        if (status) status.textContent = message;
        toast(message, 'ok');
      })
      .catch(function (error) {
        var message = t('web.bgm.saveFailed', { message: (error && error.message) || error });
        if (status) status.textContent = message;
        showError(error, t('web.bgm.saveFailed', { message: '' }));
      });
  }

  function bgmUploadAt(files, index, uploaded) {
    if (index >= files.length) return Promise.resolve(uploaded);
    var file = files[index];
    var existing = bgmTracks().some(function (track) { return track.path === file.name; });
    if (existing && !window.confirm(t('web.bgm.replaceConfirm', { name: file.name }))) {
      return bgmUploadAt(files, index + 1, uploaded);
    }
    bgmState.uploadingName = file.name;
    bgmSetStatus(t('web.bgm.uploading', {
      current: index + 1,
      total: files.length,
      name: file.name
    }));
    return api('/api/bgm/upload?name=' + encodeURIComponent(file.name), {
      method: 'PUT',
      headers: {
        'X-Slot-Web': '1',
        'Content-Type': file.type || 'application/octet-stream'
      },
      body: file
    }).then(function (result) {
      if (result && result.tracks) bgmSetTracks(result.tracks);
      return bgmUploadAt(files, index + 1, uploaded + 1);
    });
  }

  function uploadBgmFiles(input) {
    if (!input || !input.files || !input.files.length || bgmState.uploading) return;
    var files = Array.prototype.slice.call(input.files);
    input.value = '';
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return;
    }
    var maxMb = Number(bgmState.data && bgmState.data.max_mb) || 32;
    var maxBytes = (Number(bgmState.data && bgmState.data.max_bytes) || maxMb * 1024 * 1024);
    for (var i = 0; i < files.length; i += 1) {
      if (files[i].size > maxBytes) {
        var tooLarge = t('web.bgm.tooLarge', { name: files[i].name, mb: maxMb });
        bgmSetStatus(tooLarge);
        toast(tooLarge, 'warn', 5000);
        return;
      }
    }
    bgmState.uploading = true;
    bgmState.uploadingName = '';
    bgmRender();
    applyWritable();
    bgmUploadAt(files, 0, 0)
      .then(function (uploaded) {
        bgmState.uploading = false;
        return loadBgm().then(function () {
          applyWritable();
          if (uploaded > 0) {
            var message = t('web.bgm.uploaded', { count: uploaded });
            bgmSetStatus(message);
            toast(message, 'ok');
          }
        });
      })
      .catch(function (error) {
        var failedName = bgmState.uploadingName || '';
        bgmState.uploading = false;
        return loadBgm().then(function () {
          applyWritable();
          var message = t('web.bgm.uploadFailed', {
            name: failedName,
            message: (error && error.message) || error
          });
          bgmSetStatus(message);
          showError(error, message);
        });
      });
  }

  function bgmDeleteTrack(track) {
    if (!isWritable() || bgmState.uploading || !track || !track.path) return;
    if (!window.confirm(t('web.bgm.deleteConfirm', { name: track.path }))) return;
    bgmSetStatus(t('web.settings.saving'));
    apiWrite('/api/bgm/delete', { path: track.path })
      .then(function (result) {
        if (bgmState.previewPath === track.path) bgmStopPreview();
        if (result && result.tracks) bgmSetTracks(result.tracks);
        bgmRender();
        var message = t('web.bgm.deleted', { name: track.name || track.path });
        bgmSetStatus(message);
        toast(message, 'ok');
      })
      .catch(function (error) {
        var message = t('web.bgm.deleteFailed', { message: (error && error.message) || error });
        bgmSetStatus(message);
        showError(error, message);
      });
  }

  function bindBgmEvents() {
    if (!$('webBgmCard')) return;
    var form = $('webBgmSettingsForm');
    if (form) form.addEventListener('submit', saveBgmSettings);
    if ($('webBgmInput')) {
      $('webBgmInput').addEventListener('change', function () { uploadBgmFiles(this); });
    }
    if ($('webBgmPlayer')) {
      $('webBgmPlayer').addEventListener('ended', function () { bgmState.previewPath = null; });
    }
  }

  function loadWebSettings() {
    loadBootIntro();
    loadLedConfig();
    return api('/api/settings')
      .then(function (data) {
        if (!data) return;
        useUploadLimit(Number(data.max_upload_mb), Number(data.max_body_mb), Number(data.upgrade_max_mb));
        applyHostedPlatforms(data.hosted_platforms);
        if ($('webUploadMb')) $('webUploadMb').value = String(data.max_upload_mb);
        if ($('appFileMaxMb')) $('appFileMaxMb').value = String(data.app_file_max_mb);
        if ($('webAutoTime')) $('webAutoTime').checked = data.auto_sync_time !== false;
        if ($('webForceTime')) $('webForceTime').checked = !!data.force_network_time;
        updateClockControls();
        if ($('webFcNoSpriteLimit')) $('webFcNoSpriteLimit').checked = !!data.fc_no_sprite_limit;
        if ($('webAutoWifi')) $('webAutoWifi').checked = !!data.auto_connect_on_boot;
        if ($('webWallpaperParallax')) $('webWallpaperParallax').checked = data.wallpaper_parallax !== false;
        if ($('webWallpaperVignette')) $('webWallpaperVignette').checked = data.wallpaper_vignette !== false;
        if ($('webHostShowFps')) $('webHostShowFps').checked = !!data.host_show_fps;
        if ($('webFastRomCache')) $('webFastRomCache').checked = data.fastrom_cache !== false;
        if ($('webFcSettingsStatus')) {
          $('webFcSettingsStatus').textContent = t('web.settings.fcCurrent', {
            state: t(data.fc_no_sprite_limit ? 'web.settings.fcOn' : 'web.settings.fcOff')
          });
        }
        // 主机画面比例只对 4:3 的屏有意义，页面按服务端报的画布尺寸决定显示。
        var pictureForm = $('webPictureForm');
        if (pictureForm) {
          var canvas = data.canvas || {};
          var fourThree = !!(canvas.width && canvas.height && canvas.width * 3 === canvas.height * 4);
          pictureForm.hidden = !fourThree;
          // 卡片里现在只剩画面比例，比例不可用时整张卡片一起收起来。
          var emulatorCard = $('emulatorCard');
          if (emulatorCard) emulatorCard.hidden = !fourThree;
          if (fourThree && $('webPictureAspect')) {
            $('webPictureAspect').value = data.picture_aspect === '8:7' ? '8:7' : '4:3';
          }
        }
        if ($('webSettingsStatus')) {
          $('webSettingsStatus').textContent = t('web.settings.current_limit', {
            max: data.max_upload_mb,
            min: data.min_upload_mb,
            maxLimit: data.max_limit_mb
          });
        }
      })
      .catch(function (error) {
        if ($('webSettingsStatus')) {
          $('webSettingsStatus').textContent = t('web.settings.read_failed', {
            message: error.message
          });
        }
      });
  }

  function saveWebSettings(mb, appFileMb) {
    var status = $('webSettingsStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    if (!Number.isInteger(mb) || mb < 1 || mb > 4096) {
      toast(t('web.settings.invalid_limit'), 'warn');
      return Promise.resolve();
    }
    if (appFileMb === undefined || appFileMb === null) {
      appFileMb = $('appFileMaxMb') ? parseInt(value('appFileMaxMb'), 10) : 16;
    }
    if (!Number.isInteger(appFileMb) || appFileMb < 1 || appFileMb > 256) {
      toast(t('web.settings.invalid_app_file_limit'), 'warn');
      return Promise.resolve();
    }
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', { max_upload_mb: mb, app_file_max_mb: appFileMb })
      .then(function (data) {
        useUploadLimit(
          Number(data.max_upload_mb),
          Number(data.max_body_mb),
          Number(data.upgrade_max_mb)
        );
        if ($('webUploadMb')) $('webUploadMb').value = String(data.max_upload_mb);
        if ($('appFileMaxMb')) $('appFileMaxMb').value = String(data.app_file_max_mb);
        if (status) {
          status.textContent = t('web.settings.saved_both', {
            max: data.max_upload_mb,
            appMax: data.app_file_max_mb
          });
        }
        toast(t('web.settings.saved_both_toast', {
          max: data.max_upload_mb,
          appMax: data.app_file_max_mb
        }), 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.save_failed', {
            message: error.message
          });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  /// 主机画面比例（FC/SFC/MD 铺 4:3 还是按源像素）：写卡上的 picture_aspect.txt，
  /// 掌机在开局时读一次。只有 4:3 的屏会显示这个表单。
  function saveWebPicture() {
    var status = $('webPictureStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var select = $('webPictureAspect');
    var aspect = select && select.value === '8:7' ? '8:7' : '4:3';
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', { picture_aspect: aspect })
      .then(function (data) {
        var saved = data && data.picture_aspect === '8:7' ? '8:7' : '4:3';
        if (select) select.value = saved;
        var text = t('web.settings.pictureAspectSaved', {
          aspect: t(saved === '8:7' ? 'web.settings.pictureAspectPixel' : 'web.settings.pictureAspectCrt')
        });
        if (status) status.textContent = text;
        toast(text, 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.save_failed', { message: error.message });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  /// FC 的「无精灵限制」：写卡上的 core-options.txt，掌机进入游戏时读取，
  /// 正在跑的 fceumm 约一秒内也会切换（它每帧看 GET_VARIABLE_UPDATE）。
  function saveWebFcSettings() {
    var status = $('webFcSettingsStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var on = !!($('webFcNoSpriteLimit') && $('webFcNoSpriteLimit').checked);
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', { fc_no_sprite_limit: on })
      .then(function (data) {
        var savedOn = !!(data && data.fc_no_sprite_limit);
        if ($('webFcNoSpriteLimit')) $('webFcNoSpriteLimit').checked = savedOn;
        var state = t(savedOn ? 'web.settings.fcOn' : 'web.settings.fcOff');
        var text = t('web.settings.fcSaved', { state: state });
        if (status) status.textContent = text;
        toast(text, 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.save_failed', { message: error.message });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  /// 主机模式设置的「显示 FPS」开关：写卡上的 host.toml，下次 `slot --host`
  /// 启动主机模式时读取；掌机模式和 Web 预览不受影响。
  function saveWebHostSettings() {
    var status = $('webHostSettingsStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var on = !!($('webHostShowFps') && $('webHostShowFps').checked);
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', { host_show_fps: on })
      .then(function (data) {
        var savedOn = !!(data && data.host_show_fps);
        if ($('webHostShowFps')) $('webHostShowFps').checked = savedOn;
        var state = t(savedOn ? 'web.settings.fcOn' : 'web.settings.fcOff');
        var text = t('web.settings.hostShowFpsSaved', { state: state });
        if (status) status.textContent = text;
        toast(text, 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.save_failed', { message: error.message });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  /// Fast-Resume sparse ROM cache: default on; the device watcher applies a
  /// saved toggle within about a second, and turning it off also removes the
  /// existing cache file from the card.
  function saveWebFastRomCache() {
    var status = $('webFastRomCacheStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var on = !!($('webFastRomCache') && $('webFastRomCache').checked);
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', { fastrom_cache: on })
      .then(function (data) {
        var savedOn = !!(data && data.fastrom_cache !== false);
        if ($('webFastRomCache')) $('webFastRomCache').checked = savedOn;
        var state = t(savedOn ? 'web.settings.fcOn' : 'web.settings.fcOff');
        var text = t('web.settings.fastRomCacheSaved', { state: state });
        if (status) status.textContent = text;
        toast(text, 'ok');
      })
      .catch(function (error) {
        if (status) status.textContent = t('web.settings.save_failed', { message: error.message });
        showError(error, t('web.settings.save_error'));
      });
  }

  /// 开机进书架时后台自动连 WiFi：写 config.toml 的 `[wifi] auto_connect_on_boot`，
  /// 掌机启动时读取；Fast-Resume 直接进游戏的那次不连。
  function saveWebAutoWifi() {
    var status = $('webAutoWifiStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    var on = !!($('webAutoWifi') && $('webAutoWifi').checked);
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', { auto_connect_on_boot: on })
      .then(function (data) {
        var savedOn = !!(data && data.auto_connect_on_boot);
        if ($('webAutoWifi')) $('webAutoWifi').checked = savedOn;
        var state = t(savedOn ? 'web.settings.fcOn' : 'web.settings.fcOff');
        var text = t('web.network.autoConnectSaved', { state: state });
        if (status) status.textContent = text;
        toast(text, 'ok');
      })
      .catch(function (error) {
        if (status) status.textContent = t('web.settings.save_failed', { message: error.message });
        showError(error, t('web.settings.save_error'));
      });
  }

  /// Format the device's wall clock from UTC + its chosen offset.  Using the
  /// UTC getters after shifting avoids the browser's own time zone.
  function fmtClockTime(utc, offsetMin) {
    var date = new Date((Number(utc) + Number(offsetMin) * 60) * 1000);
    if (isNaN(date.getTime())) return '—';
    return (
      date.getUTCFullYear() +
      '-' +
      pad2(date.getUTCMonth() + 1) +
      '-' +
      pad2(date.getUTCDate()) +
      ' ' +
      pad2(date.getUTCHours()) +
      ':' +
      pad2(date.getUTCMinutes())
    );
  }

  function fmtClockZone(offsetMin) {
    var offset = Number(offsetMin) || 0;
    var sign = offset < 0 ? '-' : '+';
    var abs = Math.abs(offset);
    return 'UTC' + sign + pad2(Math.floor(abs / 60)) + ':' + pad2(abs % 60);
  }

  function renderClock(info) {
    info = info || {};
    if ($('webClockNow')) $('webClockNow').textContent = fmtClockTime(info.utc, info.offset_min);
    if ($('webClockZone')) $('webClockZone').textContent = fmtClockZone(info.offset_min);
  }

  function loadClock() {
    return api('/api/clock')
      .then(renderClock)
      .catch(function () {
        if ($('webClockNow')) $('webClockNow').textContent = t('web.settings.clockReadFailed');
        if ($('webClockZone')) $('webClockZone').textContent = '—';
      });
  }

  /// Send the browser's clock and offset; the app applies them on its next
  /// frame with the live Power/state (direct slot.state writes would race).
  function syncWebClock() {
    if (!isWritable()) {
      toast(t('web.settings.clockReadonly'), 'warn');
      return;
    }
    var button = $('syncWebClock');
    if (button) button.disabled = true;
    var utc = Math.floor(Date.now() / 1000);
    var offsetMin = -new Date().getTimezoneOffset();
    apiWrite('/api/clock', { utc: utc, offset_min: offsetMin })
      .then(function (data) {
        renderClock(data || { utc: utc, offset_min: offsetMin });
        toast(t('web.settings.clockSynced'), 'ok');
        window.setTimeout(function () {
          loadClock();
        }, 600);
      })
      .catch(function (error) {
        showError(error, t('web.settings.clockSyncFailed'));
      })
      .then(function () {
        if (button) button.disabled = !isWritable();
      });
  }

  /// Forced timezone overwrite is a mode of automatic network time sync.
  /// Turning automatic sync off clears and hides that subordinate option.
  function updateClockControls() {
    var auto = !!($('webAutoTime') && $('webAutoTime').checked);
    var force = $('webForceTime');
    if (!auto && force) force.checked = false;
    if (force) force.disabled = !auto;
    var field = $('webForceTimeField');
    if (field) field.hidden = !auto;
  }

  function saveWebClock() {
    var status = $('webClockStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    if (status) status.textContent = t('web.settings.saving');
    var auto = !!($('webAutoTime') && $('webAutoTime').checked);
    return apiWrite('/api/settings', {
      auto_sync_time: auto,
      force_network_time: auto && !!($('webForceTime') && $('webForceTime').checked)
    })
      .then(function (data) {
        if (data && $('webAutoTime')) {
          $('webAutoTime').checked = data.auto_sync_time !== false;
        }
        if (data && $('webForceTime')) {
          $('webForceTime').checked = !!data.force_network_time;
        }
        updateClockControls();
        if (status) status.textContent = t('web.settings.forceTimeSaved');
        toast(t('web.settings.forceTimeSaved'), 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.forceTimeFailed', { message: error.message });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  function saveWebWallpaperEffects() {
    var status = $('webWallpaperEffectsStatus');
    if (!isWritable()) {
      toast(t('web.settings.readonly'), 'warn');
      return Promise.resolve();
    }
    if (status) status.textContent = t('web.settings.saving');
    return apiWrite('/api/settings', {
      wallpaper_parallax: !!($('webWallpaperParallax') && $('webWallpaperParallax').checked),
      wallpaper_vignette: !!($('webWallpaperVignette') && $('webWallpaperVignette').checked)
    })
      .then(function () {
        if (status) status.textContent = t('web.settings.wallpaperEffectsSaved');
        toast(t('web.settings.wallpaperEffectsSaved'), 'ok');
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.settings.wallpaperEffectsFailed', { message: error.message });
        }
        showError(error, t('web.settings.save_error'));
      });
  }

  function bindSettings() {
    var wpForm = $('webWallpaperEffectsForm');
    if (wpForm) {
      wpForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebWallpaperEffects();
      });
    }
    var clockForm = $('webClockForm');
    if (clockForm) {
      clockForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebClock();
      });
    }
    var autoTime = $('webAutoTime');
    if (autoTime) autoTime.addEventListener('change', updateClockControls);
    var syncClock = $('syncWebClock');
    if (syncClock) syncClock.addEventListener('click', syncWebClock);
    var cryptoForm = $('webCryptoForm');
    if (cryptoForm) {
      cryptoForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveCryptoKey(false);
      });
    }
    var clearCrypto = $('clearWebCrypto');
    if (clearCrypto) {
      clearCrypto.addEventListener('click', function () {
        saveCryptoKey(true);
      });
    }
    var backdropInput = $('backdropInput');
    if (backdropInput) {
      backdropInput.addEventListener('change', function () {
        var file = this.files && this.files[0] ? this.files[0] : null;
        this.value = '';
        uploadBackdrop(file);
      });
    }
    var backdropList = $('backdropList');
    if (backdropList) {
      backdropList.addEventListener('click', function (event) {
        var upload = event.target.closest('[data-backdrop-upload]');
        if (upload) {
          state.backdropPlatform = upload.getAttribute('data-backdrop-upload');
          $('backdropInput').click();
          return;
        }
        var remove = event.target.closest('[data-backdrop-delete]');
        if (remove) {
          deleteBackdrop(remove.getAttribute('data-backdrop-delete'));
        }
      });
    }
    var backdropReset = $('backdropReset');
    if (backdropReset) backdropReset.addEventListener('click', resetBackdrops);
    var bezelUpload = $('bezelUpload');
    if (bezelUpload) {
      bezelUpload.addEventListener('click', function () {
        var input = $('bezelInput');
        if (input) input.click();
      });
    }
    var bezelInput = $('bezelInput');
    if (bezelInput) {
      bezelInput.addEventListener('change', function () {
        var file = this.files && this.files[0] ? this.files[0] : null;
        this.value = '';
        uploadBezel(file);
      });
    }
    var bezelReset = $('bezelReset');
    if (bezelReset) bezelReset.addEventListener('click', resetBezel);
    var bulkDelete = $('bulkDelete');
    if (bulkDelete) bulkDelete.addEventListener('click', openBulkDelete);
    var bulkDeleteClose = $('closeBulkDelete');
    if (bulkDeleteClose) bulkDeleteClose.addEventListener('click', closeBulkDelete);
    var bulkDeleteCancel = $('bulkDeleteCancel');
    if (bulkDeleteCancel) bulkDeleteCancel.addEventListener('click', closeBulkDelete);
    var bulkDeletePlatform = $('bulkDeletePlatform');
    if (bulkDeletePlatform) {
      bulkDeletePlatform.addEventListener('change', renderBulkDeleteList);
    }
    var bulkDeleteSearch = $('bulkDeleteSearch');
    if (bulkDeleteSearch) {
      bulkDeleteSearch.addEventListener('input', renderBulkDeleteList);
    }
    var bulkDeleteList = $('bulkDeleteList');
    if (bulkDeleteList) {
      bulkDeleteList.addEventListener('change', function (event) {
        var box = event.target.closest('[data-bulk-delete-rom]');
        if (!box) return;
        bulkDeleteSelection[box.getAttribute('data-bulk-delete-rom')] = box.checked;
        updateBulkDeleteSummary();
      });
    }
    var bulkDeleteSelectAll = $('bulkDeleteSelectAll');
    if (bulkDeleteSelectAll) {
      bulkDeleteSelectAll.addEventListener('click', function () {
        bulkDeleteFiltered().forEach(function (game) {
          bulkDeleteSelection[game.rom] = true;
        });
        renderBulkDeleteList();
      });
    }
    var bulkDeleteClear = $('bulkDeleteClear');
    if (bulkDeleteClear) {
      bulkDeleteClear.addEventListener('click', function () {
        bulkDeleteSelection = {};
        renderBulkDeleteList();
      });
    }
    var bulkDeleteConfirm = $('bulkDeleteConfirm');
    if (bulkDeleteConfirm) {
      bulkDeleteConfirm.addEventListener('click', openBulkDeleteConfirm);
    }
    var bulkDeleteDo = $('bulkDeleteDo');
    if (bulkDeleteDo) bulkDeleteDo.addEventListener('click', submitBulkDelete);
    var bulkDeleteBack = $('bulkDeleteBack');
    if (bulkDeleteBack) bulkDeleteBack.addEventListener('click', closeBulkDeleteConfirm);
    var bulkDeleteConfirmClose = $('bulkDeleteConfirmClose');
    if (bulkDeleteConfirmClose) {
      bulkDeleteConfirmClose.addEventListener('click', closeBulkDeleteConfirm);
    }
    var form = $('webSettingsForm');
    if (form) {
      form.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebSettings(
          parseInt(value('webUploadMb'), 10),
          parseInt(value('appFileMaxMb'), 10)
        );
      });
    }
    var fcForm = $('webFcSettingsForm');
    if (fcForm) {
      fcForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebFcSettings();
      });
    }
    var pictureForm = $('webPictureForm');
    if (pictureForm) {
      pictureForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebPicture();
      });
    }
    var hostForm = $('webHostSettingsForm');
    if (hostForm) {
      hostForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebHostSettings();
      });
    }
    var fastRomForm = $('webFastRomCacheForm');
    if (fastRomForm) {
      fastRomForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebFastRomCache();
      });
    }
    bindLedEvents();
    bindSwitchSfxEvents();
    bindBgmEvents();
    var bootIntroForm = $('webBootIntroForm');
    if (bootIntroForm) {
      bootIntroForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveBootIntro();
      });
    }
    if ($('webBootIntroMode')) $('webBootIntroMode').addEventListener('change', syncBootIntroUi);
    if ($('webBootIntroVolMode')) $('webBootIntroVolMode').addEventListener('change', syncBootIntroUi);
    if ($('webBootIntroVol')) $('webBootIntroVol').addEventListener('input', syncBootIntroUi);
    if ($('webWaveAnimToggle')) {
      $('webWaveAnimToggle').addEventListener('change', function () {
        if (!bootIntroAvailable) return;
        var modeSel = $('webBootIntroMode');
        // Mutually exclusive with the GBA BIOS animation: turning the wave on
        // while GBA mode is selected switches the mode back to static Logo.
        if (this.checked && modeSel && modeSel.value === 'gba_bios') {
          modeSel.value = 'static';
          toast('已切换为静态 Logo + OS 波浪动画', 'ok');
        }
        syncBootIntroUi();
      });
    }
    document.addEventListener('visibilitychange', function () {
      if (document.hidden) {
        stopWavePreviewLoop();
      } else if (wavePreviewActive()) {
        startWavePreviewLoop();
      }
    });
    syncWavePreviewUi();
    var bootBiosBtn = $('webBootBiosUpload');
    var bootBiosInput = $('webBootBiosInput');
    if (bootBiosBtn && bootBiosInput) {
      bootBiosBtn.addEventListener('click', function () {
        if (!isWritable()) {
          toast(t('web.settings.readonly'), 'warn');
          return;
        }
        bootBiosInput.value = '';
        bootBiosInput.click();
      });
      bootBiosInput.addEventListener('change', function () {
        var file = bootBiosInput.files && bootBiosInput.files[0];
        if (file) uploadBootBios(file);
      });
    }
    var bootMaskBtn = $('webBootMaskUpload');
    var bootMaskInput = $('webBootMaskInput');
    if (bootMaskBtn && bootMaskInput) {
      bootMaskBtn.addEventListener('click', function () {
        if (!isWritable()) {
          toast(t('web.settings.readonly'), 'warn');
          return;
        }
        bootMaskInput.value = '';
        bootMaskInput.click();
      });
      bootMaskInput.addEventListener('change', function () {
        var file = bootMaskInput.files && bootMaskInput.files[0];
        if (file) uploadBootMask(file);
      });
    }
    var autoWifiForm = $('webAutoWifiForm');
    if (autoWifiForm) {
      autoWifiForm.addEventListener('submit', function (event) {
        event.preventDefault();
        saveWebAutoWifi();
      });
    }
    var savePermissions = $('saveModPermissions');
    if (savePermissions) {
      savePermissions.addEventListener('click', saveModPermissions);
    }
    var grantAll = $('grantDeclaredPermissions');
    if (grantAll) {
      grantAll.addEventListener('click', grantDeclaredPermissions);
    }
    var exportDocs = document.querySelectorAll('[data-export-mod-docs]');
    for (var i = 0; i < exportDocs.length; i += 1) {
      exportDocs[i].addEventListener('click', function () {
        window.location.href = '/api/mods/docs.zip';
      });
    }
    var reset = $('resetWebSettings');
    if (reset) {
      reset.addEventListener('click', function () {
        if ($('webUploadMb')) $('webUploadMb').value = '32';
        if ($('appFileMaxMb')) $('appFileMaxMb').value = '16';
        saveWebSettings(32, 16);
      });
    }
    var langSelect = $('webLanguage');
    if (langSelect) {
      langSelect.addEventListener('change', function () {
        setLanguage(this.value);
      });
    }
  }

  function bindSearchFields() {
    var fields = document.querySelectorAll('.search-field');
    Array.prototype.forEach.call(fields, function (field) {
      var input = field.querySelector('input');
      var clear = field.querySelector('.search-clear');
      if (!input || !clear) return;
      clear.addEventListener('click', function () {
        input.value = '';
        input.dispatchEvent(new Event('input', { bubbles: true }));
        input.focus();
      });
      input.addEventListener('keydown', function (event) {
        if (event.key === 'Escape' && input.value) {
          input.value = '';
          input.dispatchEvent(new Event('input', { bubbles: true }));
        }
      });
    });
  }

  function bindTabs() {
    window.addEventListener('hashchange', function () {
      showTab(currentTab());
    });
    if (!window.location.hash) {
      window.location.replace('#overview');
    }
  }

  function bindUpload() {
    $('uploadInput').addEventListener('change', function () {
      var input = this;
      var file = input.files && input.files[0] ? input.files[0] : null;
      var target = state.upload;
      state.upload = null;
      input.value = '';
      if (!file || !target) return;
      if (!isWritable()) {
        toast(t('web.files.readonly_upload'), 'warn');
        return;
      }
      if (target.save) {
        var unit = target.save;
        var name = String(file.name || '').replace(/[\\/]/g, '');
        if (target.kind === 'state') {
          if (!/\.state$/i.test(name)) name += '.state';
          target.path = 'States/' + unit.platform + '/' + unit.emulator + '/' +
            unit.game + '/' + name;
          target.label = unit.game + ' / ' + name;
        } else {
          var extension = (name.split('.').pop() || '').toLowerCase();
          if (extension !== 'sav' && extension !== 'srm') extension = 'sav';
          target.path = 'Saves/' + unit.platform + '/' + unit.game + '.' + extension;
          target.label = unit.game + ' / ' + extension;
        }
        target.save = null;
      }
      if (file.size > singleUploadCap()) {
        toast(
          t('web.saves.upload_too_large', { limit: singleUploadLimitText() }),
          'error',
          5000
        );
        return;
      }
      var confirmText = target.kind
        ? t('web.saves.new_confirm', { file: file.name, target: target.label })
        : t('web.saves.overwrite_confirm', { file: file.name, target: target.label });
      if (!window.confirm(confirmText)) {
        return;
      }
      if (!beginUpload(t('web.saves.uploading'), file.name)) return;
      uploadWithProgress(
        'PUT',
        '/api/file?path=' + encodePath(target.path),
        file,
        'application/octet-stream',
        setUploadProgress
      )
        .then(function () {
          toast(target.kind
            ? t('web.saves.uploaded_new', { file: file.name })
            : t('web.saves.overwritten', { file: file.name }), 'ok');
          loadSaves();
          if (currentTab() === 'sync') loadSync();
        })
        .catch(function (error) {
          showError(error, t('web.error.upload_failed'));
        })
        .then(endUpload);
    });
  }

  function bindDelegatedActions() {
    document.addEventListener('click', function (event) {
      var target = event.target;
      while (target && target !== document) {
        if (target.getAttribute && target.getAttribute('data-action')) break;
        target = target.parentNode;
      }
      if (!target || target === document || !target.getAttribute) return;
      var action = target.getAttribute('data-action');
      if (action === 'upload') {
        if (!isWritable()) {
          toast(t('web.files.readonly_upload'), 'warn');
          return;
        }
        state.upload = {
          path: target.getAttribute('data-path') || '',
          label: target.getAttribute('data-label') || target.getAttribute('data-path') || ''
        };
        $('uploadInput').click();
      } else if (action === 'upload-save') {
        if (!isWritable()) {
          toast(t('web.files.readonly_upload'), 'warn');
          return;
        }
        state.saveUpload = {
          platform: target.getAttribute('data-platform') || '',
          emulator: target.getAttribute('data-emulator') || '',
          game: target.getAttribute('data-game') || ''
        };
        var stateUpload = $('saveUploadState');
        if (stateUpload) {
          var hasStateFolder = !!state.saveUpload.emulator;
          stateUpload.hidden = !hasStateFolder;
          stateUpload.disabled = !hasStateFolder;
        }
        $('saveUploadGame').textContent =
          state.saveUpload.game + ' · ' + state.saveUpload.platform;
        var saveDialog = $('saveUploadDialog');
        if (saveDialog && !saveDialog.open) saveDialog.showModal();
      } else if (action === 'sync') {
        runSync(
          {
            platform: target.getAttribute('data-platform') || '',
            emulator: target.getAttribute('data-emulator') || '',
            game: target.getAttribute('data-game') || ''
          },
          target
        );
      } else if (action === 'delete-save') {
        deleteSave(
          target.getAttribute('data-path') || '',
          target.getAttribute('data-label') || target.getAttribute('data-path') || ''
        );
      } else if (action === 'pick-wifi') {
        var ssid = target.getAttribute('data-ssid') || '';
        $('ssidInput').value = ssid;
        // The old password belongs to the previous network; do not carry it
        // over to a different SSID.
        $('pskInput').value = '';
        var form = $('wifiForm');
        if (form && form.scrollIntoView) {
          form.scrollIntoView({ behavior: 'smooth', block: 'center' });
        }
        $('pskInput').focus();
        toast(t('web.network.picked', { ssid: ssid }), 'ok', 3000);
      } else if (action === 'pick-saved-wifi') {
        connectSavedWifi(target.getAttribute('data-ssid') || '', target);
      } else if (action === 'forget-wifi') {
        forgetSavedWifi(target.getAttribute('data-ssid') || '', target);
      }
    });
  }

  function bindWebdavForm() {
    $('toggleAdvanced').addEventListener('click', function () {
      setAdvanced(!state.syncAdvancedOpen);
    });
    $('wdKind').addEventListener('change', updateKindHint);
    $('addStorage').addEventListener('click', function () {
      captureWebdavForm();
      var profile = {
        id: storageId(),
        name: t('web.sync.new_name'),
        kind: 'webdav',
        url: '',
        remote_root: '/linkSlot',
        username: '',
        password_set: false,
        ca_cert: '',
        insecure: false,
        password: '',
        clear_password: false
      };
      state.profiles.push(profile);
      state.selectedStorage = profile.id;
      if (!state.activeStorage) state.activeStorage = profile.id;
      renderStorageList();
      fillWebdavForm(profile);
      $('wdName').focus();
    });
    $('removeStorage').addEventListener('click', function () {
      if (state.profiles.length <= 1) {
        toast(t('web.sync.keep_one'), 'warn');
        return;
      }
      captureWebdavForm();
      var at = -1;
      for (var index = 0; index < state.profiles.length; index += 1) {
        if (state.profiles[index].id === state.selectedStorage) at = index;
      }
      if (at < 0) return;
      var victim = state.profiles[at];
      // Deleting a sync method is destructive (and the active one may switch
      // under the user), so ask once before dropping it from the list.
      if (!window.confirm(t('web.sync.deleteConfirm', { name: victim.name || victim.id }))) {
        return;
      }
      var removed = victim.id;
      state.profiles.splice(at, 1);
      if (state.activeStorage === removed) state.activeStorage = state.profiles[0].id;
      state.selectedStorage = state.activeStorage;
      renderStorageList();
      fillWebdavForm(selectedProfile());
    });
    $('storageList').addEventListener('click', function (event) {
      var button = event.target.closest('[data-edit-storage]');
      if (!button) return;
      captureWebdavForm();
      state.selectedStorage = button.getAttribute('data-edit-storage');
      renderStorageList();
      fillWebdavForm(selectedProfile());
    });
    $('storageList').addEventListener('change', function (event) {
      if (!event.target.matches('input[name="storageActive"]')) return;
      switchActiveStorage(event.target.value);
    });
    $('testWebdav').addEventListener('click', function () {
      if (!isWritable()) {
        toast(t('web.sync.readonly_test'), 'warn');
        return;
      }
      var button = $('testWebdav');
      if (button) {
        button.disabled = true;
        button.textContent = t('web.sync.testing');
      }
      captureWebdavForm();
      var current = selectedProfile();
      if (!current || !current.url) {
        if (button) {
          button.disabled = !isWritable();
          button.textContent = t('web.sync.test');
        }
        toast(t('web.sync.test_required'), 'warn');
        return;
      }
      toast(t('web.sync.testing_toast'), 'ok', 1800);
      apiWrite('/api/sync/test', {
        id: current.id,
        kind: current.kind || 'webdav',
        url: current.url,
        remote_root: current.remote_root,
        username: current.username,
        password: current.password || '',
        clear_password: !!current.clear_password,
        ca_cert: current.ca_cert,
        insecure: !!current.insecure
      })
        .then(function (result) {
          showSyncOutput(result);
          if (result && result.ok) {
            toast(result.hint || t('web.sync.test_ok'), 'ok', 5000);
          } else {
            toast((result && result.hint) || t('web.sync.test_failed'), 'error', 8000);
          }
        })
        .catch(function (error) {
          showError(error, t('web.sync.test_error'));
        })
        .then(function () {
          if (button) {
            button.disabled = !isWritable();
            button.textContent = t('web.sync.test');
          }
        });
    });
    $('webdavForm').addEventListener('submit', function (event) {
      event.preventDefault();
      if (!isWritable()) {
        toast(t('web.sync.readonly_save'), 'warn');
        return;
      }
      var url = value('wdUrl').trim();
      if (!url) {
        toast(t('web.sync.url_required'), 'warn');
        return;
      }
      captureWebdavForm();
      var selected = selectedProfile();
      if (selected) selected.password = value('wdPassword');
      var payload = syncConfigPayload();
      var button = $('saveWebdav');
      if (button) {
        button.disabled = true;
        button.textContent = t('web.sync.saving');
      }
      apiWrite('/api/sync/config', payload)
        .then(function () {
          toast(t('web.sync.saved'), 'ok');
          state.formFilled = false;
          loadSync();
        })
        .catch(function (error) {
          showError(error, t('web.sync.save_failed'));
        })
        .then(function () {
          if (button) {
            button.disabled = !isWritable();
            button.textContent = t('web.common.save');
          }
        });
    });

    function syncMaintenance(dryRun) {
      if (!isWritable()) {
        toast(t('web.sync.readonly_maint'), 'warn');
        return;
      }
      if (!dryRun && !window.confirm(t('web.sync.migrateConfirm'))) return;
      var button = $(dryRun ? 'migratePreview' : 'migrateApply');
      var status = $('migrateStatus');
      if (button) button.disabled = true;
      if (status) status.textContent = t('web.sync.migrateRunning');
      apiWrite('/api/sync/migrate', { dry_run: dryRun })
        .then(function (result) {
          var data = (result && result.data) || {};
          var renamed = (data.renamed || []).length;
          var skipped = (data.skipped || []).length;
          var text;
          if (result && result.ok) {
            text = t(
              dryRun ? 'web.sync.migratePreviewDone' : 'web.sync.migrateDone',
              { renamed: renamed, skipped: skipped }
            );
          } else {
            text = (result && result.detail) || t('web.sync.migrateFailed');
          }
          if (status) status.textContent = text;
          if (result && result.ok) {
            toast(text, 'ok', 6000);
            loadSync();
          } else {
            toast(text, 'error', 8000);
          }
        })
        .catch(function (error) {
          showError(error, t('web.sync.migrateFailed'));
          if (status) status.textContent = '';
        })
        .then(function () {
          if (button) button.disabled = !isWritable();
        });
    }
    $('migratePreview').addEventListener('click', function () {
      syncMaintenance(true);
    });
    $('migrateApply').addEventListener('click', function () {
      syncMaintenance(false);
    });
    $('showProfile').addEventListener('click', function () {
      var output = $('profileOutput');
      if (output) output.textContent = t('web.common.reading');
      api('/api/sync/profile')
        .then(function (result) {
          if (!output) return;
          var data = result && result.data;
          output.textContent = data
            ? JSON.stringify(data, null, 2)
            : (result && result.detail) || t('web.sync.profileEmpty');
        })
        .catch(function (error) {
          showError(error, t('web.sync.profileFailed'));
        });
    });
  }

  /// Remove saved credentials. The device refuses to forget the SSID it is
  /// currently connected to; everything else only touches the saved list.
  function forgetSavedWifi(ssid, button) {
    if (!ssid) return;
    if (!isWritable()) {
      toast(t('web.network.readonly_forget'), 'warn');
      return;
    }
    if (!window.confirm(t('web.network.forgetConfirm', { ssid: ssid }))) return;
    if (button) button.disabled = true;
    apiWrite('/api/network/forget', { ssid: ssid })
      .then(function () {
        toast(t('web.network.forgotten', { ssid: ssid }), 'ok');
        return loadNetworkStatus();
      })
      .catch(function (error) {
        showError(error, t('web.network.forgetFailed'));
        if (button) button.disabled = false;
      });
  }

  function connectSavedWifi(ssid, button) {
    if (!ssid) return;
    if (!isWritable()) {
      toast(t('web.network.readonly_switch'), 'warn');
      return;
    }
    var current = state.networkStatus || {};
    if (current.connected && current.ssid !== ssid) {
      if (!window.confirm(t('web.network.switch_confirm'))) {
        return;
      }
    }
    if (button) {
      button.disabled = true;
      button.textContent = t('web.network.connecting');
    }
    toast(t('web.network.connecting_saved', { ssid: ssid }), 'ok', 2000);
    apiWrite('/api/network/connect', { ssid: ssid, saved: true })
      .then(function (result) {
        toast(t('web.network.connected_to', {
          ssid: (result && result.ssid) || ssid
        }), 'ok', 4000);
        setTimeout(function () {
          refreshStatus().catch(function () {});
          loadNetworkStatus().catch(function () {});
        }, 2500);
      })
      .catch(function (error) {
        showError(error, t('web.network.connect_saved_failed'));
      })
      .then(function () {
        if (button) {
          button.disabled = !isWritable();
          button.textContent = t('web.network.connect');
        }
      });
  }

  function bindWifiForm() {
    $('wifiForm').addEventListener('submit', function (event) {
      event.preventDefault();
      if (!isWritable()) {
        toast(t('web.network.readonly_switch'), 'warn');
        return;
      }
      var ssid = value('ssidInput').trim();
      if (!ssid) {
        toast(t('web.network.ssid_required'), 'warn');
        return;
      }
      var button = $('connectBtn');
      if (button) {
        button.disabled = true;
        button.textContent = t('web.network.saving');
      }
      apiWrite('/api/network/save', { ssid: ssid, psk: value('pskInput') })
        .then(function (result) {
          $('pskInput').value = '';
          toast(t('web.network.saved_to', {
            ssid: (result && result.ssid) || ssid
          }), 'ok', 3500);
          return loadNetworkStatus();
        })
        .catch(function (error) {
          showError(error, t('web.network.save_failed'));
        })
        .then(function () {
          if (button) {
            button.disabled = !isWritable();
            button.textContent = t('web.network.save');
          }
        });
    });
  }

  function bindLogLevel() {
    var select = $('logLevel');
    var button = $('saveLogLevel');
    var status = $('logLevelStatus');
    if (!select && !button) return;

    function levelLabel(level) {
      if (!select) return level;
      for (var index = 0; index < select.options.length; index += 1) {
        if (select.options[index].value === level) {
          return select.options[index].textContent;
        }
      }
      return level;
    }

    function apply(level) {
      state.logLevel = level;
      if (select) select.value = level;
    }

    function setStatus(text) {
      if (status) status.textContent = text;
    }

    // A change saves at once: the old separate button was easy to miss, and
    // an unsaved select looked like it had taken effect.
    function save() {
      if (!select) return;
      var level = select.value;
      if (!isWritable()) {
        setStatus(t('web.sync.readonly_level'));
        apply(state.logLevel);
        toast(t('web.sync.readonly_level'), 'warn');
        return;
      }
      setStatus(t('web.sync.levelSaving'));
      if (button) button.disabled = true;
      select.disabled = true;
      apiWrite('/api/log/level', { level: level })
        .then(function (result) {
          var saved = (result && result.level) || level;
          apply(saved);
          setStatus(t('web.sync.level_saved', { level: levelLabel(saved) }));
          toast(t('web.sync.level_saved', { level: levelLabel(saved) }), 'ok');
        })
        .catch(function (error) {
          setStatus(t('web.sync.level_failed') + ': ' + error.message);
          apply(state.logLevel);
          showError(error, t('web.sync.level_failed'));
        })
        .then(function () {
          select.disabled = false;
          if (button) button.disabled = !isWritable();
        });
    }

    if (select) select.addEventListener('change', save);
    if (button) button.addEventListener('click', save);
  }

  // -------------------------------------------------- 上传存档（选游戏）
  //
  // 存档页顶栏那个按钮：玩家手上有一份别处来的存档，想塞进库里已有的游戏。
  // 游戏列表来自 `/api/roms`，机种 + 搜索在前端过滤；真正写入交给
  // `POST /api/saves/upload`——核心名由服务端按"这张卡当前选中的核心"解析，
  // 前端不需要知道 mGBA / gpSP 这些目录名。

  function savePickState() {
    return state.savePick;
  }

  function renderSavePickList() {
    var pick = savePickState();
    var host = $('savePickList');
    if (!host) return;
    host.textContent = '';
    var query = ($('savePickSearch') && $('savePickSearch').value || '').trim().toLowerCase();
    var rows = pick.games.filter(function (game) {
      if (pick.platform && game.platform !== pick.platform) return false;
      if (!query) return true;
      return (
        String(game.title || '').toLowerCase().indexOf(query) >= 0 ||
        String(game.stem || '').toLowerCase().indexOf(query) >= 0
      );
    });
    if (!rows.length) {
      var empty = document.createElement('div');
      empty.className = 'empty';
      // 库是空的和"筛不出来"要分开说：前者该去添加游戏，后者是搜索词的问题。
      empty.textContent = pick.games.length
        ? t('web.saves.pick_empty')
        : t('web.saves.pick_library_empty');
      host.appendChild(empty);
      return;
    }
    rows.slice(0, 400).forEach(function (game) {
      var item = document.createElement('button');
      item.type = 'button';
      item.className = 'net-item' + (game.stem === pick.stem ? ' connected' : '');
      item.setAttribute('role', 'option');
      item.setAttribute('aria-selected', game.stem === pick.stem ? 'true' : 'false');
      var grow = document.createElement('div');
      grow.className = 'grow';
      var title = document.createElement('b');
      title.textContent = game.title || game.stem;
      var sub = document.createElement('div');
      sub.className = 'net-sub';
      sub.textContent = game.platform + ' · ' + game.file;
      grow.appendChild(title);
      grow.appendChild(sub);
      item.appendChild(grow);
      item.addEventListener('click', function () {
        pick.stem = game.stem;
        pick.platform = game.platform;
        pick.title = game.title || game.stem;
        var chosen = $('savePickChosen');
        if (chosen) {
          chosen.textContent = t('web.saves.pick_chosen', {
            game: pick.title,
            platform: pick.platform
          });
        }
        renderSavePickList();
        syncSavePickSubmit();
      });
      host.appendChild(item);
    });
  }

  function syncSavePickSubmit() {
    var pick = savePickState();
    var submit = $('savePickSubmit');
    if (submit) submit.disabled = !(pick.stem && pick.file);
  }

  function renderSavePickPlatforms() {
    var select = $('savePickPlatform');
    if (!select) return;
    var pick = savePickState();
    select.textContent = '';
    var all = document.createElement('option');
    all.value = '';
    all.textContent = t('web.common.all');
    select.appendChild(all);
    var seen = [];
    pick.games.forEach(function (game) {
      if (seen.indexOf(game.platform) >= 0) return;
      seen.push(game.platform);
      var option = document.createElement('option');
      option.value = game.platform;
      option.textContent = game.platform;
      select.appendChild(option);
    });
    select.value = pick.platform;
  }

  function openSavePick() {
    if (!isWritable()) {
      toast(t('web.files.readonly_upload'), 'warn');
      return;
    }
    state.savePick = { games: [], platform: '', stem: '', title: '', file: null };
    var search = $('savePickSearch');
    if (search) search.value = '';
    var name = $('savePickName');
    if (name) name.value = '';
    var chosen = $('savePickChosen');
    if (chosen) chosen.textContent = t('web.saves.pick_none');
    var status = $('savePickStatus');
    if (status) status.textContent = '';
    var dialog = $('savePickDialog');
    if (dialog && dialog.showModal) dialog.showModal();
    syncSavePickSubmit();
    api('/api/roms')
      .then(function (data) {
        state.savePick.games = (data && data.games) || [];
        renderSavePickPlatforms();
        renderSavePickList();
      })
      .catch(function (error) {
        var host = $('savePickList');
        if (host) {
          host.textContent = '';
          var empty = document.createElement('div');
          empty.className = 'empty';
          empty.textContent = t('web.saves.pick_failed', {
            message: (error && error.message) || ''
          });
          host.appendChild(empty);
        }
      });
  }

  function submitSavePick() {
    var pick = savePickState();
    if (!pick.stem || !pick.file) return;
    if (!isWritable()) {
      toast(t('web.files.readonly_upload'), 'warn');
      return;
    }
    var status = $('savePickStatus');
    var kind = ($('savePickKind') && $('savePickKind').value) || 'state';
    var query =
      'platform=' + encodeURIComponent(pick.platform) +
      '&stem=' + encodeURIComponent(pick.stem) +
      '&kind=' + encodeURIComponent(kind);
    if (status) status.textContent = t('web.saves.pick_uploading');
    postBinary('/api/saves/upload?' + query, pick.file, 'application/octet-stream')
      .then(function () {
        var dialog = $('savePickDialog');
        if (dialog) dialog.close();
        toast(
          t('web.saves.pick_done', { game: pick.title, kind: t(kind === 'state' ? 'web.saves.upload_state' : 'web.saves.upload_battery') }),
          'ok'
        );
        loadSaves();
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.saves.pick_error', {
            message: (error && error.message) || ''
          });
        }
      });
  }

  function bindSavePick() {
    var button = $('uploadSave');
    if (button) button.addEventListener('click', openSavePick);
    var close = $('closeSavePick');
    if (close) close.addEventListener('click', function () {
      $('savePickDialog').close();
    });
    var cancel = $('savePickCancel');
    if (cancel) cancel.addEventListener('click', function () {
      $('savePickDialog').close();
    });
    var platform = $('savePickPlatform');
    if (platform) platform.addEventListener('change', function () {
      savePickState().platform = platform.value;
      renderSavePickList();
    });
    var search = $('savePickSearch');
    if (search) search.addEventListener('input', renderSavePickList);
    var pickFile = $('savePickFile');
    if (pickFile) pickFile.addEventListener('click', function () {
      var input = $('savePickInput');
      if (input) {
        input.value = '';
        input.click();
      }
    });
    var input = $('savePickInput');
    if (input) input.addEventListener('change', function () {
      var file = input.files && input.files[0] ? input.files[0] : null;
      if (!file) return;
      savePickState().file = file;
      var name = $('savePickName');
      if (name) name.value = file.name;
      syncSavePickSubmit();
    });
    var submit = $('savePickSubmit');
    if (submit) submit.addEventListener('click', submitSavePick);
    var dialog = $('savePickDialog');
    if (dialog) dialog.addEventListener('close', function () {
      state.savePick.file = null;
    });
  }

  function bindSaveUpload() {
    var dialog = $('saveUploadDialog');
    if (!dialog) return;
    document.querySelectorAll('[data-save-upload]').forEach(function (button) {
      button.addEventListener('click', function () {
        var unit = state.saveUpload;
        if (!unit) return;
        var kind = button.getAttribute('data-save-upload');
        dialog.close();
        state.upload = {
          kind: kind,
          save: unit,
          path: '',
          label: unit.game + ' / ' + kind
        };
        $('uploadInput').accept = kind === 'state' ? '.state' : '.sav,.srm';
        $('uploadInput').click();
      });
    });
    $('closeSaveUpload').addEventListener('click', function () {
      state.saveUpload = null;
      dialog.close();
    });
    $('cancelSaveUpload').addEventListener('click', function () {
      state.saveUpload = null;
      dialog.close();
    });
    dialog.addEventListener('close', function () {
      state.saveUpload = null;
    });
  }

  // ------------------------------------------------------------------ 截图
  // 掌机端把整屏存进 `Screenshots/<机种>/<游戏>/`；这里只负责看：分组缩略图、
  // 大图翻页、下载、删除。缩略图是设备侧的私有缓存，接口缺失时回退加载原图。

  function shotState() {
    if (!state.shotsView) {
      state.shotsView = { query: '', sort: 'recent', flat: [], at: -1 };
    }
    return state.shotsView;
  }

  function loadShots() {
    return api('/api/shots')
      .then(function (data) {
        state.shots = data || { total: 0, bytes: 0, groups: [] };
        renderShots();
      })
      .catch(function (error) {
        showError(error, t('web.shots.loadError'));
      });
  }

  // `2026-12-13_22-31-05` → `2026-12-13 22:31`；文件名本身就是设备本地时间。
  function fmtShotStamp(stamp) {
    var text = String(stamp || '');
    var at = text.indexOf('_');
    if (at < 0) return text;
    return text.slice(0, at) + ' ' + text.slice(at + 1, at + 6);
  }

  function shotGroups() {
    var view = shotState();
    var source = (state.shots && state.shots.groups) || [];
    var query = view.query.trim().toLowerCase();
    var groups = [];
    for (var index = 0; index < source.length; index += 1) {
      var group = source[index];
      if (query) {
        var haystack = String(group.platform + ' ' + group.game).toLowerCase();
        if (haystack.indexOf(query) < 0) continue;
      }
      groups.push(group);
    }
    if (view.sort === 'game') {
      groups.sort(function (left, right) {
        return String(left.game).localeCompare(String(right.game)) ||
          String(left.platform).localeCompare(String(right.platform));
      });
    } else if (view.sort === 'platform') {
      groups.sort(function (left, right) {
        return String(left.platform).localeCompare(String(right.platform)) ||
          String(left.game).localeCompare(String(right.game));
      });
    }
    return groups;
  }

  function renderShots() {
    var container = $('shotsList');
    if (!container) return;
    var summary = $('shotsSummary');
    var all = (state.shots && state.shots.groups) || [];
    var total = (state.shots && state.shots.total) || 0;
    var bytes = (state.shots && state.shots.bytes) || 0;
    if (summary) {
      summary.textContent = total
        ? t('web.shots.summary', { total: total, size: fmtBytes(bytes) })
        : t('web.shots.empty');
    }
    if (!all.length) {
      container.innerHTML = '<div class="empty">' + esc(t('web.shots.empty')) + '</div>';
      shotState().flat = [];
      return;
    }
    var groups = shotGroups();
    if (!groups.length) {
      container.innerHTML = '<div class="empty">' + esc(t('web.shots.noneMatch')) + '</div>';
      shotState().flat = [];
      return;
    }
    var flat = [];
    var html = '';
    if (state.shots && state.shots.truncated) {
      html += '<p class="hint">' + esc(t('web.shots.truncated')) + '</p>';
    }
    for (var groupIndex = 0; groupIndex < groups.length; groupIndex += 1) {
      var group = groups[groupIndex];
      html +=
        '<section class="shot-group">' +
        '<header class="shot-group-head">' +
        '<span class="pill">' + esc(group.platform) + '</span>' +
        '<b class="shot-group-title">' + esc(group.game) + '</b>' +
        '<span class="muted small">' +
        esc(t('web.shots.groupCount', { count: group.count, size: fmtBytes(group.bytes) })) +
        '</span>' +
        '</header><div class="shot-grid">';
      for (var shotIndex = 0; shotIndex < group.shots.length; shotIndex += 1) {
        var shot = group.shots[shotIndex];
        flat.push({ shot: shot, platform: group.platform, game: group.game });
        var stamp = fmtShotStamp(shot.stamp);
        html +=
          '<button class="shot-tile" type="button" data-shot="' + (flat.length - 1) +
          '" title="' + esc(stamp) + '">' +
          '<img loading="lazy" decoding="async" src="' + esc(shot.thumb) +
          '" data-full="' + esc(shot.url) + '" alt="">' +
          '<span class="shot-stamp">' + esc(stamp) + '</span>' +
          '</button>';
      }
      html += '</div></section>';
    }
    container.innerHTML = html;
    shotState().flat = flat;
  }

  function openShot(index) {
    var view = shotState();
    if (index < 0 || index >= view.flat.length) return;
    var entry = view.flat[index];
    var viewer = $('shotViewer');
    var image = $('shotViewerImage');
    if (!viewer || !image) return;
    view.at = index;
    image.src = entry.shot.url;
    image.alt = entry.game + ' ' + entry.shot.stamp;
    var meta = $('shotViewerMeta');
    if (meta) {
      meta.textContent =
        entry.platform + ' · ' + entry.game + ' · ' + fmtShotStamp(entry.shot.stamp) +
        ' · ' + fmtBytes(entry.shot.size);
    }
    var download = $('shotDownload');
    if (download) {
      download.href = entry.shot.url;
      download.setAttribute('download', entry.shot.name);
    }
    var remove = $('shotDelete');
    if (remove) remove.disabled = !isWritable();
    viewer.classList.remove('hidden');
    document.body.classList.add('shot-open');
  }

  function closeShot() {
    var viewer = $('shotViewer');
    if (!viewer || viewer.classList.contains('hidden')) return;
    viewer.classList.add('hidden');
    document.body.classList.remove('shot-open');
    shotState().at = -1;
  }

  function stepShot(delta) {
    var view = shotState();
    if (view.at < 0) return;
    var next = view.at + delta;
    if (next < 0 || next >= view.flat.length) return;
    openShot(next);
  }

  function deleteShot() {
    var view = shotState();
    var entry = view.flat[view.at];
    if (!entry || !isWritable()) return;
    if (!window.confirm(t('web.shots.deleteConfirm'))) return;
    apiWrite('/api/shots/delete', { paths: [entry.shot.path] })
      .then(function (body) {
        if (body && body.deleted) {
          toast(t('web.shots.deleteDone'), 'ok');
          closeShot();
          loadShots();
          return;
        }
        var reason = body && body.failed && body.failed[0] ? body.failed[0].error : '';
        toast(reason || t('web.shots.loadError'), 'error', 6000);
      })
      .catch(function (error) {
        showError(error, t('web.shots.loadError'));
      });
  }

  function bindShots() {
    var refresh = $('refreshShots');
    if (refresh) {
      refresh.addEventListener('click', function () {
        loadShots();
      });
    }
    var search = $('shotsSearch');
    if (search) {
      search.addEventListener('input', function () {
        shotState().query = this.value;
        renderShots();
      });
    }
    var sort = $('shotsSort');
    if (sort) {
      sort.addEventListener('change', function () {
        shotState().sort = this.value;
        renderShots();
      });
    }
    var list = $('shotsList');
    if (list) {
      list.addEventListener('click', function (event) {
        var tile = event.target.closest ? event.target.closest('[data-shot]') : null;
        if (!tile) return;
        openShot(Number(tile.getAttribute('data-shot')));
      });
      // 缩略图只是缓存：404 的时候回退加载原图。error 事件不冒泡，用捕获。
      list.addEventListener(
        'error',
        function (event) {
          var image = event.target;
          if (!image || image.tagName !== 'IMG') return;
          var full = image.getAttribute('data-full');
          if (!full || image.getAttribute('src') === full) return;
          image.src = full;
        },
        true
      );
    }
    var viewer = $('shotViewer');
    if (viewer) {
      viewer.addEventListener('click', function (event) {
        if (event.target && event.target.getAttribute && event.target.getAttribute('data-shot-close')) {
          closeShot();
        }
      });
    }
    var previous = $('shotPrev');
    if (previous) {
      previous.addEventListener('click', function () {
        stepShot(-1);
      });
    }
    var next = $('shotNext');
    if (next) {
      next.addEventListener('click', function () {
        stepShot(1);
      });
    }
    var remove = $('shotDelete');
    if (remove) remove.addEventListener('click', deleteShot);
    document.addEventListener('keydown', function (event) {
      var panel = $('shotViewer');
      if (!panel || panel.classList.contains('hidden')) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        closeShot();
      } else if (event.key === 'ArrowLeft') {
        event.preventDefault();
        stepShot(-1);
      } else if (event.key === 'ArrowRight') {
        event.preventDefault();
        stepShot(1);
      }
    });
  }

  function bindRefreshButtons() {
    $('refreshSaves').addEventListener('click', function () {
      $('savesSummary').textContent = t('web.common.reading');
      loadSaves();
    });
    $('savesSearch').addEventListener('input', function () {
      state.savesQuery = this.value;
      renderSaves();
    });
    $('savesSort').addEventListener('change', function () {
      state.savesSort = this.value;
      renderSaves();
    });
    if ($('ovRefresh')) {
      $('ovRefresh').addEventListener('click', function () {
        refreshStatus().then(loadOverview).catch(function () {});
      });
    }
    if ($('ovStartServer')) {
      $('ovStartServer').addEventListener('click', function () {
        toast(t('web.overview.serverRunning'), 'ok');
      });
    }
    if ($('ovUploadGame')) {
      $('ovUploadGame').addEventListener('click', function () { showTab('files'); });
    }
    if ($('ovImportCollection')) {
      $('ovImportCollection').addEventListener('click', function () {
        showTab('roms');
        var button = $('collectionImport');
        if (button) button.click();
      });
    }
    if ($('ovOpenFiles')) {
      $('ovOpenFiles').addEventListener('click', function () { showTab('files'); });
    }
    if ($('ovAllGames')) {
      $('ovAllGames').addEventListener('click', function () { showTab('roms'); });
    }
    if ($('ovSyncHistory')) {
      $('ovSyncHistory').addEventListener('click', function () { showTab('sync'); });
    }
    if ($('ovAllLogs')) {
      $('ovAllLogs').addEventListener('click', function () { showTab('sync'); });
    }
    $('refreshSync').addEventListener('click', function () {
      // Refreshing the cache/log only: do not reset formFilled, or unsaved
      // WebDAV edits would be silently replaced by the server copy.
      loadSync();
    });
    if ($('refreshAchievements')) {
      $('refreshAchievements').addEventListener('click', function () {
        if (state.achTab === 'pack') loadAchievements();
        else loadPublicAchievements();
      });
    }
    document.querySelectorAll('[data-ach-tab]').forEach(function (button) {
      button.addEventListener('click', function () {
        showAchTab(button.getAttribute('data-ach-tab'));
      });
    });
    if ($('achGameFilter')) {
      $('achGameFilter').addEventListener('input', function () {
        fillAchSelect(this.value);
      });
    }
  }

  function refreshNetworkIfVisible() {
    if (!document.hidden && currentTab() === 'settings' && state.settingsTab === 'network') {
      loadNetworkStatus().catch(function () {});
    }
  }

  /// Keep the "device time" line roughly current while the settings page is
  /// open; the clock only needs minute precision, so the 30 s status poll is
  /// enough and does not add another timer.
  function refreshClockIfVisible() {
    if (!document.hidden && currentTab() === 'settings' && state.settingsTab === 'system') {
      loadClock().catch(function () {});
    }
  }

  function startPolling() {
    // The status chip needs a modest heartbeat; the network page is refreshed
    // only when it becomes visible, after an action, or when the tab regains
    // focus.  There is no background network-script polling.
    setInterval(function () {
      if (!document.hidden) {
        refreshStatus().catch(function () {});
        refreshClockIfVisible();
      }
    }, STATUS_POLL_MS);
    document.addEventListener('visibilitychange', function () {
      if (!document.hidden) {
        refreshStatus().catch(function () {});
        refreshNetworkIfVisible();
        refreshClockIfVisible();
      }
    });
    window.addEventListener('focus', function () {
      refreshStatus().catch(function () {});
      refreshNetworkIfVisible();
      refreshClockIfVisible();
    });
  }

  // ---------------------------------------------------------------- 启动

  function bindUpgrade() {
    if ($('upgradeUpload')) $('upgradeUpload').addEventListener('click', uploadUpgrade);
  }

  function bindPageUpdate() {
    var button = $('webUpdateRefresh');
    if (!button) return;
    button.addEventListener('click', function () {
      window.location.reload();
    });
  }

  // ------------------------------------------------------------- 扩展包

  function loadPacks() {
    return api('/api/packs')
      .then(function (result) {
        state.packs = (result && result.packs) || [];
        renderPackFilters();
        renderPacks();
      })
      .catch(function (error) {
        var status = $('packStatus');
        if (status) {
          status.className = 'hint error';
          status.textContent = t('web.about.packsLoadFailed', { message: error.message });
        }
      });
  }

  function packKind(pack) {
    var kind = String((pack && pack.kind) || 'other');
    return kind === 'core' || kind === 'platform' ? kind : 'other';
  }

  function packKindLabel(kind) {
    if (kind === 'core') return t('web.about.packsKindCore');
    if (kind === 'platform') return t('web.about.packsKindPlatform');
    return t('web.about.packsKindOther');
  }

  function packFilterLabel(kind) {
    if (kind === 'core') return t('web.about.packsFilterCore');
    if (kind === 'platform') return t('web.about.packsFilterPlatform');
    return t('web.about.packsFilterAll');
  }

  function renderPackFilters() {
    var box = $('packFilters');
    if (!box) return;
    box.textContent = '';
    var packs = state.packs || [];
    var counts = { all: packs.length, core: 0, platform: 0 };
    packs.forEach(function (pack) {
      var kind = packKind(pack);
      if (kind === 'core') counts.core += 1;
      else if (kind === 'platform') counts.platform += 1;
    });
    var filter = state.packFilter === 'core' || state.packFilter === 'platform'
      ? state.packFilter
      : 'all';
    ['all', 'core', 'platform'].forEach(function (kind) {
      var button = document.createElement('button');
      button.type = 'button';
      button.className = 'chip' + (filter === kind ? ' active' : '');
      button.textContent = packFilterLabel(kind) + ' ' + counts[kind];
      button.addEventListener('click', function () {
        state.packFilter = kind;
        renderPackFilters();
        renderPacks();
      });
      box.appendChild(button);
    });
  }

  function renderPacks() {
    var list = $('packList');
    var status = $('packStatus');
    if (!list) return;
    list.textContent = '';
    var packs = (state.packs || []).slice().sort(function (left, right) {
      var a = (left.name || left.id || '').toLowerCase();
      var b = (right.name || right.id || '').toLowerCase();
      return a < b ? -1 : a > b ? 1 : 0;
    });
    var filter = state.packFilter === 'core' || state.packFilter === 'platform'
      ? state.packFilter
      : 'all';
    var visible = packs.filter(function (pack) {
      return filter === 'all' || packKind(pack) === filter;
    });
    if (status) {
      status.className = 'hint';
      status.textContent = visible.length
        ? t('web.about.packsCount', { count: visible.length })
        : filter === 'all'
          ? t('web.about.packsEmpty')
          : t('web.about.packsNoneInFilter');
    }
    if (!visible.length) return;
    var lastKind = '';
    visible.forEach(function (pack) {
      var kind = packKind(pack);
      if (kind !== lastKind) {
        lastKind = kind;
        var heading = document.createElement('div');
        heading.className = 'pack-group';
        heading.textContent = packKindLabel(kind);
        list.appendChild(heading);
      }
      var row = document.createElement('div');
      row.className = 'pack-row';
      var text = document.createElement('div');
      text.className = 'pack-text';
      var name = document.createElement('b');
      name.textContent = pack.name || pack.id;
      var badge = document.createElement('span');
      badge.className = 'pack-kind';
      badge.textContent = packKindLabel(kind);
      var detail = document.createElement('span');
      detail.className = 'muted small';
      detail.textContent = t('web.about.packsVersion', {
        id: pack.id,
        version: pack.version
      });
      text.appendChild(name);
      text.appendChild(document.createTextNode(' '));
      text.appendChild(badge);
      text.appendChild(document.createElement('br'));
      text.appendChild(detail);
      // Provenance is recorded in installed.json from pack.json; show it when
      // present so "only install trusted packs" has something to check.
      var provenance = [];
      if (pack.license) provenance.push(t('web.about.packsLicense', { license: pack.license }));
      if (pack.source) provenance.push(t('web.about.packsSource', { source: pack.source }));
      if (pack.min_app) {
        provenance.push(t('web.about.packsMinApp', { version: pack.min_app }));
      }
      if (provenance.length) {
        var provenanceLine = document.createElement('span');
        provenanceLine.className = 'muted small';
        provenanceLine.textContent = provenance.join(' · ');
        text.appendChild(document.createElement('br'));
        text.appendChild(provenanceLine);
      }
      if (pack.files && pack.files.length) {
        var filesBox = document.createElement('details');
        filesBox.className = 'pack-files';
        var filesSummary = document.createElement('summary');
        filesSummary.textContent = t('web.about.packsFiles', { count: pack.files.length });
        filesBox.appendChild(filesSummary);
        var filesList = document.createElement('ul');
        pack.files.forEach(function (filePath) {
          var item = document.createElement('li');
          item.textContent = filePath;
          filesList.appendChild(item);
        });
        filesBox.appendChild(filesList);
        text.appendChild(filesBox);
        var adopted = pack.adopted || [];
        if (adopted.length || pack.kind === 'platform') {
          var adoptedNote = document.createElement('p');
          adoptedNote.className = 'muted small';
          adoptedNote.textContent = adopted.length
            ? t('web.about.packsAdopted', { count: adopted.length })
            : t('web.about.packsBiosKept');
          text.appendChild(adoptedNote);
        }
      }
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'btn danger small';
      remove.setAttribute('data-pack-write', '1');
      remove.disabled = !isWritable();
      remove.textContent = t('web.about.packsRemove');
      remove.addEventListener('click', function () {
        removePack(pack.id);
      });
      row.appendChild(text);
      row.appendChild(remove);
      list.appendChild(row);
    });
  }

  function setPackBusy(busy) {
    state.packsBusy = !!busy;
    ['packInstall', 'packBatch', 'packFolderPick', 'packFile', 'packFolder'].forEach(function (id) {
      var element = $(id);
      if (!element) return;
      element.disabled = busy || !isWritable() || (id === 'packBatch' && !(state.packBatchFiles || []).length);
    });
    var install = $('packInstall');
    if (install) install.textContent = busy ? t('web.about.packsInstalling') : t('web.about.packsInstall');
    var writes = document.querySelectorAll('[data-pack-write]');
    for (var i = 0; i < writes.length; i += 1) {
      writes[i].disabled = !!busy || !isWritable();
    }
  }

  function validPackFile(file) {
    if (!file || !/\.lsp$/i.test(file.name || '')) {
      toast(t('web.about.packsNotLsp'), 'error');
      return false;
    }
    if (file.size > MAX_UPLOAD_BYTES) {
      toast(t('web.about.packsTooLarge', { limit: uploadLimitText() }), 'error');
      return false;
    }
    return true;
  }

  function installPackFile(file) {
    // The bar is the actual byte upload; the server-side unzip/validation
    // finishes after the XHR has already hit 100%.
    return uploadWithProgress(
      'POST',
      '/api/packs/install',
      file,
      'application/zip',
      setUploadProgress
    );
  }

  function installPack() {
    if (!isWritable()) {
      toast(t('web.about.packsReadonly'), 'warn');
      return;
    }
    var input = $('packFile');
    var file = input && input.files && input.files[0] ? input.files[0] : null;
    if (!file) {
      toast(t('web.about.packsChoose'), 'warn');
      return;
    }
    if (!validPackFile(file)) return;
    if (!beginUpload(t('web.about.packsInstalling'), file.name)) return;
    var status = $('packStatus');
    if (status) {
      status.className = 'hint';
      status.textContent = t('web.about.packsInstalling');
    }
    setPackBusy(true);
    installPackFile(file)
      .then(function (result) {
        var pack = (result && result.pack) || {};
        toast(
          t('web.about.packsInstalled', {
            id: pack.id || '?',
            version: pack.version || '?'
          }),
          'ok',
          7000
        );
        return loadPacks();
      })
      .catch(function (error) {
        showError(error, t('web.about.packsFailed'));
        loadPacks();
      })
      .then(function () {
        endUpload();
        setPackBusy(false);
        if (input) input.value = '';
      });
  }

  function packFolderFiles() {
    var input = $('packFolder');
    return Array.prototype.slice.call((input && input.files) || [])
      .filter(function (file) {
        return /\.lsp$/i.test(file.name || '');
      })
      .sort(function (left, right) {
        return (left.webkitRelativePath || left.name).localeCompare(
          right.webkitRelativePath || right.name
        );
      });
  }

  function pickPackFolder() {
    if (!isWritable()) {
      toast(t('web.about.packsReadonly'), 'warn');
      return;
    }
    var input = $('packFolder');
    if (input) input.click();
  }

  function packFolderChanged() {
    state.packBatchFiles = packFolderFiles();
    var status = $('packBatchStatus');
    if (status) {
      status.className = 'hint';
      status.textContent = state.packBatchFiles.length
        ? t('web.about.packsBatchFound', { count: state.packBatchFiles.length })
        : t('web.about.packsBatchChoose');
    }
    setPackBusy(false);
  }

  function installPackBatch() {
    if (!isWritable()) {
      toast(t('web.about.packsReadonly'), 'warn');
      return;
    }
    var files = state.packBatchFiles || [];
    if (!files.length) {
      toast(t('web.about.packsBatchChoose'), 'warn');
      return;
    }
    var status = $('packBatchStatus');
    var ok = 0;
    var failed = [];
    var total = files.length;
    if (!beginUpload(
      t('web.about.packsBatchRunning', {
        index: 1,
        total: total,
        name: files[0].name
      }),
      files[0].name
    )) {
      return;
    }
    setPackBusy(true);
    var next = function (index) {
      if (index >= total) {
        endUpload();
        if (status) {
          status.className = failed.length ? 'hint warn' : 'hint';
          status.textContent =
            t('web.about.packsBatchDone', { ok: ok, failed: failed.length }) +
            (failed.length
              ? ' ' + t('web.about.packsBatchFailures', { names: failed.join(', ') })
              : '');
        }
        state.packBatchFiles = [];
        var input = $('packFolder');
        if (input) input.value = '';
        return loadPacks().then(function () {
          setPackBusy(false);
        });
      }
      var file = files[index];
      if (status) {
        status.className = 'hint';
        status.textContent = t('web.about.packsBatchRunning', {
          index: index + 1,
          total: total,
          name: file.name
        });
      }
      setUploadLabels(
        t('web.about.packsBatchRunning', {
          index: index + 1,
          total: total,
          name: file.name
        }),
        file.name
      );
      setUploadProgress(0, file.size);
      if (!validPackFile(file)) {
        failed.push(file.name);
        return next(index + 1);
      }
      return installPackFile(file)
        .then(function () {
          ok += 1;
          next(index + 1);
        })
        .catch(function (error) {
          failed.push(file.name);
          showError(error, t('web.about.packsFailed') + ' ' + file.name);
          next(index + 1);
        });
    };
    next(0);
  }

  function removePack(id) {
    if (!isWritable()) {
      toast(t('web.about.packsReadonly'), 'warn');
      return;
    }
    if (!window.confirm(t('web.about.packsRemoveConfirm', { id: id }))) return;
    apiWrite('/api/packs/remove', { id: id })
      .then(function () {
        toast(t('web.about.packsRemoved', { id: id }), 'ok');
        return loadPacks();
      })
      .catch(function (error) {
        showError(error, t('web.about.packsRemoveFailed'));
      });
  }

  function bindPacks() {
    if ($('packInstall')) $('packInstall').addEventListener('click', installPack);
    if ($('packFolderPick')) $('packFolderPick').addEventListener('click', pickPackFolder);
    if ($('packBatch')) $('packBatch').addEventListener('click', installPackBatch);
    if ($('packFolder')) $('packFolder').addEventListener('change', packFolderChanged);
  }

  // One zip with Logs/ (including crash/) and version.json, named after the
  // machine and the local time, so a report can be handed over in one file.
  function exportLogs() {
    var status = $('exportLogsStatus');
    if (status) status.textContent = t('web.about.export_packing');
    fetch('/api/logs/export', { cache: 'no-store' })
      .then(function (response) {
        if (!response.ok) {
          return response.json().then(
            function (body) {
              throw new Error((body && body.error) || 'HTTP ' + response.status);
            },
            function () {
              throw new Error('HTTP ' + response.status);
            }
          );
        }
        var disposition = response.headers.get('Content-Disposition') || '';
        var match = /filename="([^"]+)"/.exec(disposition);
        return response.blob().then(function (blob) {
          return { blob: blob, name: match ? match[1] : 'logs.zip' };
        });
      })
      .then(function (got) {
        var url = URL.createObjectURL(got.blob);
        var link = document.createElement('a');
        link.href = url;
        link.download = got.name;
        document.body.appendChild(link);
        link.click();
        document.body.removeChild(link);
        setTimeout(function () {
          URL.revokeObjectURL(url);
        }, 10000);
        if (status) status.textContent = t('web.about.exported', { name: got.name });
      })
      .catch(function (error) {
        if (status) status.textContent = t('web.about.export_failed', {
          message: error.message
        });
      });
  }

  function bindLogExport() {
    if ($('exportLogs')) $('exportLogs').addEventListener('click', exportLogs);
    if ($('clearLogs')) $('clearLogs').addEventListener('click', clearLogs);
  }

  // Truncate every stored log in one go.  The files stay so the running
  // processes keep appending; the server reports how many were cleared.
  function clearLogs() {
    var status = $('clearLogsStatus');
    if (!window.confirm(t('web.about.logClearConfirm'))) return;
    if (status) status.textContent = t('web.about.logClearBusy');
    apiWrite('/api/logs/clear')
      .then(function (body) {
        var files = body && typeof body.cleared === 'number' ? body.cleared : 0;
        var freed = body && typeof body.freed === 'number' ? body.freed : 0;
        var failed = body && typeof body.failed === 'number' ? body.failed : 0;
        if (status) {
          status.textContent = failed
            ? t('web.about.logClearPartial', {
                files: files,
                failed: failed,
                freed: fmtBytes(freed)
              })
            : t('web.about.logClearDone', { files: files, freed: fmtBytes(freed) });
        }
        renderSyncLog([]);
        loadRecentLog();
      })
      .catch(function (error) {
        if (status) {
          status.textContent = t('web.about.logClearFailed', { message: error.message });
        }
      });
  }

  function bindBatchTools() {
    var batchExport = $('batchExport');
    if (batchExport) batchExport.addEventListener('click', openExportPlanDialog);
    var pickFolder = $('batchImportPickFolder');
    if (pickFolder) pickFolder.addEventListener('click', pickBatchImportFolder);
    var pickZips = $('batchImportPickZips');
    if (pickZips) pickZips.addEventListener('click', pickBatchImportZips);
    var closePick = $('closeBatchImportPick');
    if (closePick) closePick.addEventListener('click', function () {
      closeModal('batchImportPickDialog');
    });
    var folderInput = $('batchImportFolder');
    if (folderInput) {
      folderInput.addEventListener('change', function () {
        batchImportFilesChanged(folderInput);
      });
    }
    var batchCancel = $('batchImportCancel');
    if (batchCancel) batchCancel.addEventListener('click', cancelBatchImport);
    var batchClose = $('batchImportClose');
    if (batchClose) {
      batchClose.addEventListener('click', function () {
        if (state.batchImport && state.batchImport.running) return;
        closeModal('batchImportDialog');
        state.batchImport = null;
        applyWritable();
      });
    }
    var batchDialog = $('batchImportDialog');
    if (batchDialog) {
      batchDialog.addEventListener('cancel', function (event) {
        if (state.batchImport && state.batchImport.running) event.preventDefault();
      });
    }
    var pickDialog = $('batchImportPickDialog');
    if (pickDialog) {
      pickDialog.addEventListener('click', function (event) {
        if (event.target === pickDialog) pickDialog.close();
      });
    }

    var closePlan = $('closeExportPlan');
    if (closePlan) closePlan.addEventListener('click', function () {
      closeModal('exportPlanDialog');
    });
    var planCancel = $('exportPlanCancel');
    if (planCancel) planCancel.addEventListener('click', function () {
      closeModal('exportPlanDialog');
    });
    var planDialog = $('exportPlanDialog');
    if (planDialog) {
      planDialog.addEventListener('click', function (event) {
        if (event.target === planDialog) planDialog.close();
      });
    }
    var planList = $('exportPlanList');
    if (planList) {
      planList.addEventListener('change', function (event) {
        var input = event.target.closest('input[data-plan-rom]');
        if (!input) return;
        var rom = input.getAttribute('data-plan-rom');
        exportPlanSelection = exportPlanSelection || {};
        if (input.checked) exportPlanSelection[rom] = true;
        else delete exportPlanSelection[rom];
        updateExportPlanSelectionSummary();
      });
    }
    var selectAll = $('exportPlanSelectAll');
    if (selectAll) selectAll.addEventListener('click', selectAllExportPlan);
    var clearPlan = $('exportPlanClear');
    if (clearPlan) {
      clearPlan.addEventListener('click', function () {
        exportPlanSelection = {};
        renderExportPlanSelection();
      });
    }
    var planStart = $('exportPlanStart');
    if (planStart) planStart.addEventListener('click', startSelectedExportPlan);

    var closeProgress = $('closeExportPlanProgress');
    if (closeProgress) closeProgress.addEventListener('click', function () {
      closeModal('exportPlanProgressDialog');
    });
    var progressClose = $('exportPlanProgressClose');
    if (progressClose) progressClose.addEventListener('click', function () {
      closeModal('exportPlanProgressDialog');
    });
    var pause = $('exportPlanPause');
    if (pause) pause.addEventListener('click', pauseExportPlan);
    var abort = $('exportPlanAbort');
    if (abort) abort.addEventListener('click', abortExportPlan);

    var resume = $('exportPlanResume');
    if (resume) {
      resume.addEventListener('click', function () {
        openExportPlanProgress();
        runExportPlan();
      });
    }
    var discard = $('exportPlanDiscard');
    if (discard) discard.addEventListener('click', discardExportPlan);
  }

  function start() {
    if (!window.fetch) {
      var banner = $('writeBanner');
      if (banner) {
        banner.className = 'banner danger';
        banner.textContent = t('web.shell.old_browser');
      }
      return;
    }
    bindTabs();
    bindPageSwitches();
    bindRomTabs();
    bindSearchFields();
    bindRoms();
    bindBatchTools();
    bindFrontEditor();
    bindUpload();
    bindSaveUpload();
    bindSavePick();
    bindFileBrowser();
    bindDelegatedActions();
    bindWebdavForm();
    bindModTabs();
    bindMods();
    bindWifiForm();
    bindLinkTrust();
    bindLogLevel();
    bindRefreshButtons();
    bindShots();
    bindScan();
    bindUpgrade();
    bindPageUpdate();
    bindLogExport();
    bindPacks();
    bindSettings();
    bindMaskEditor();
    loadI18n().then(function () {
      applyI18n();
      restoreExportPlan();
      showTab(currentTab());
      refreshStatus().catch(function () {});
      loadWebSettings();
      loadCryptoKeyStatus();
      loadBackdrops();
      loadUpgradeStatus();
      startPolling();
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start);
  } else {
    start();
  }
})();
