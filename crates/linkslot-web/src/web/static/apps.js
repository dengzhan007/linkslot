/* linkSlot Web · 应用卡带页（/apps）
 * 只调用同源 /api/apps* 接口；写请求带 X-Slot-Web: 1（与主页一致）。 */
(function () {
  'use strict';

  var state = {
    apps: [],
    broken: [],
    current: '',
    running: null,
    fileMaxMb: 16,
    fileMaxBytes: 16 * 1024 * 1024,
    uploading: false,
    pendingUninstall: null,
    detailApp: null
  };

  var els = {
    currentVersion: document.getElementById('currentVersion'),
    refreshBtn: document.getElementById('refreshBtn'),
    dropZone: document.getElementById('dropZone'),
    fileInput: document.getElementById('fileInput'),
    uploadBar: document.getElementById('uploadBar'),
    uploadFill: document.getElementById('uploadFill'),
    uploadText: document.getElementById('uploadText'),
    uploadResult: document.getElementById('uploadResult'),
    appList: document.getElementById('appList'),
    appCount: document.getElementById('appCount'),
    emptyHint: document.getElementById('emptyHint'),
    runningBanner: document.getElementById('runningBanner'),
    brokenTitle: document.getElementById('brokenTitle'),
    brokenList: document.getElementById('brokenList'),
    uninstallDialog: document.getElementById('uninstallDialog'),
    uninstallText: document.getElementById('uninstallText'),
    deleteDataCheck: document.getElementById('deleteDataCheck'),
    uninstallConfirm: document.getElementById('uninstallConfirm'),
    logDialog: document.getElementById('logDialog'),
    logTitle: document.getElementById('logTitle'),
    logBody: document.getElementById('logBody'),
    logReload: document.getElementById('logReload'),
    detailDialog: document.getElementById('detailDialog'),
    detailCover: document.getElementById('detailCover'),
    detailName: document.getElementById('detailName'),
    detailMeta: document.getElementById('detailMeta'),
    detailDesc: document.getElementById('detailDesc'),
    detailPermissions: document.getElementById('detailPermissions'),
    detailLog: document.getElementById('detailLog'),
    detailUninstall: document.getElementById('detailUninstall'),
    detailClose: document.getElementById('detailClose'),
    detailConfigDefault: document.getElementById('detailConfigDefault'),
    detailConfigFrame: document.getElementById('detailConfigFrame')
  };

  function api(path, options) {
    options = options || {};
    var headers = options.headers || {};
    if (options.method && options.method !== 'GET') headers['X-Slot-Web'] = '1';
    return fetch(path, {
      method: options.method || 'GET',
      headers: headers,
      body: options.body
    }).then(function (res) {
      return res.text().then(function (text) {
        var data = null;
        try { data = text ? JSON.parse(text) : null; } catch (e) { data = null; }
        if (!res.ok) {
          var message = data && data.error ? data.error : ('请求失败：HTTP ' + res.status);
          var err = new Error(message);
          err.status = res.status;
          throw err;
        }
        return data;
      });
    });
  }

  function formatBytes(bytes) {
    if (typeof bytes !== 'number' || !isFinite(bytes) || bytes < 0) return '';
    if (bytes < 1024) return bytes + ' B';
    var units = ['KB', 'MB', 'GB'];
    var value = bytes / 1024;
    var index = 0;
    while (value >= 1024 && index < units.length - 1) {
      value /= 1024;
      index += 1;
    }
    return (value >= 100 ? value.toFixed(0) : value.toFixed(1)) + ' ' + units[index];
  }

  function placeholderColor(id) {
    var hash = 0;
    for (var i = 0; i < id.length; i += 1) hash = (hash * 31 + id.charCodeAt(i)) >>> 0;
    var hue = hash % 360;
    return 'hsl(' + hue + ', 55%, 62%)';
  }

  function el(tag, className, text) {
    var node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = text;
    return node;
  }

  function permissionText(list) {
    if (!list || !list.length) return '无';
    var map = { display: '显示', input: '输入', audio: '音频', storage: '存储' };
    return list.map(function (p) { return map[p] || p; }).join(' / ');
  }

  function coverNode(app) {
    var cover = el('div', 'cover');
    cover.style.background = placeholderColor(app.id || '?');
    if (app.cover) {
      var img = new Image();
      img.alt = app.name || app.id;
      img.loading = 'lazy';
      img.src = app.cover;
      img.onerror = function () {
        cover.textContent = firstChar(app.name || app.id);
      };
      cover.appendChild(img);
    } else {
      cover.textContent = firstChar(app.name || app.id);
    }
    return cover;
  }

  function firstChar(name) {
    var text = (name || '?').trim();
    return text ? text.charAt(0).toUpperCase() : '?';
  }

  function renderApps() {
    els.appList.textContent = '';
    var apps = state.apps || [];
    els.appCount.textContent = apps.length ? ('共 ' + apps.length + ' 个') : '';
    els.emptyHint.hidden = apps.length > 0;
    apps.forEach(function (app) {
      var card = el('div', 'app-card');
      card.tabIndex = 0;
      card.setAttribute('role', 'button');
      card.title = '查看详情与配置';
      card.addEventListener('click', function (event) {
        if (event.target.closest('button')) return;
        openDetail(app);
      });
      card.addEventListener('keydown', function (event) {
        if (event.target !== card) return;
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          openDetail(app);
        }
      });

      card.appendChild(coverNode(app));

      var body = el('div', 'app-body');
      var name = el('div', 'app-name');
      name.appendChild(el('span', '', app.name || app.id));
      if (app.version) name.appendChild(el('span', 'badge', 'v' + app.version));
      if (!app.compatible) {
        var warn = el('span', 'badge warn', '需升级 linkSlot');
        warn.title = app.min_app_version ? ('需要 linkSlot ' + app.min_app_version + ' 或更高版本') : '';
        name.appendChild(warn);
      }
      if (app.has_data) name.appendChild(el('span', 'badge ok', '含应用数据'));
      body.appendChild(name);

      var metaParts = [];
      if (app.author) metaParts.push(app.author);
      if (typeof app.size_bytes === 'number') metaParts.push(formatBytes(app.size_bytes));
      if (app.id) metaParts.push('id: ' + app.id);
      body.appendChild(el('div', 'app-meta', metaParts.join(' · ')));

      if (app.description) body.appendChild(el('div', 'app-desc', app.description));
      body.appendChild(el('div', 'app-meta', '声明权限：' + permissionText(app.permissions)));

      var actions = el('div', 'app-actions');
      var detailBtn = el('button', 'btn small primary', '详情');
      detailBtn.type = 'button';
      detailBtn.addEventListener('click', function () { openDetail(app); });
      actions.appendChild(detailBtn);
      if (app.has_config) {
        var configBadge = el('span', 'badge ok', '可配置');
        name.appendChild(configBadge);
        actions.appendChild(el('span', 'muted small', '内置配置页'));
      }
      body.appendChild(actions);

      card.appendChild(body);
      els.appList.appendChild(card);
    });

    els.brokenList.textContent = '';
    var broken = state.broken || [];
    els.brokenTitle.hidden = broken.length === 0;
    broken.forEach(function (item) {
      var row = el('li', '');
      var info = el('div', '');
      info.appendChild(el('strong', '', item.id));
      info.appendChild(el('div', 'muted small', item.error || '清单无效'));
      row.appendChild(info);
      var removeBtn = el('button', 'btn small danger', '删除');
      removeBtn.type = 'button';
      removeBtn.addEventListener('click', function () {
        askUninstall({ id: item.id, name: item.id, broken: true, has_data: false });
      });
      row.appendChild(removeBtn);
      els.brokenList.appendChild(row);
    });

    if (state.running) {
      els.runningBanner.hidden = false;
      els.runningBanner.textContent = '应用「' + state.running + '」正在掌机上运行。弹出卡带后才能安装或卸载。';
    } else {
      els.runningBanner.hidden = true;
    }
  }

  function refresh() {
    return api('/api/apps').then(function (data) {
      state.apps = data.apps || [];
      state.broken = data.broken || [];
      state.current = data.current || '';
      state.running = data.running || null;
      state.fileMaxMb = typeof data.app_file_max_mb === 'number' ? data.app_file_max_mb : 16;
      state.fileMaxBytes = typeof data.app_file_max_bytes === 'number'
        ? data.app_file_max_bytes : state.fileMaxMb * 1024 * 1024;
      els.currentVersion.textContent = state.current ? ('linkSlot v' + state.current) : '';
      renderApps();
    }).catch(function (err) {
      showResult(false, '读取应用列表失败：' + err.message);
    });
  }

  function showResult(ok, message) {
    els.uploadResult.hidden = false;
    els.uploadResult.className = 'result ' + (ok ? 'ok' : 'err');
    els.uploadResult.textContent = message;
  }

  function clearResult() {
    els.uploadResult.hidden = true;
    els.uploadResult.textContent = '';
  }

  function setUploadUi(active, percent, text) {
    els.uploadBar.hidden = !active;
    els.uploadText.hidden = !active;
    if (active) {
      els.uploadFill.style.width = Math.max(0, Math.min(100, percent)) + '%';
      els.uploadText.textContent = text || '';
    }
  }

  function uploadFile(file) {
    if (!file || state.uploading) return;
    if (!/\.lsa$/i.test(file.name)) {
      showResult(false, '请选择 .lsa 应用包（' + file.name + ' 不是 .lsa 文件）');
      return;
    }
    if (file.size > 2 * 1024 * 1024 * 1024) {
      showResult(false, '应用包超过 2 GB 限制');
      return;
    }
    state.uploading = true;
    clearResult();
    setUploadUi(true, 0, '正在上传 ' + file.name + '（' + formatBytes(file.size) + '）…');
    var xhr = new XMLHttpRequest();
    xhr.open('POST', '/api/apps/install', true);
    xhr.setRequestHeader('X-Slot-Web', '1');
    xhr.setRequestHeader('Content-Type', 'application/octet-stream');
    xhr.upload.onprogress = function (event) {
      if (!event.lengthComputable) return;
      var percent = (event.loaded / event.total) * 90;
      setUploadUi(true, percent, '正在上传 ' + Math.round((event.loaded / event.total) * 100) + '%（' + formatBytes(event.loaded) + ' / ' + formatBytes(event.total) + '）');
    };
    xhr.upload.onload = function () {
      setUploadUi(true, 94, '正在校验并安装…');
    };
    xhr.onerror = function () {
      state.uploading = false;
      setUploadUi(false);
      showResult(false, '上传失败：请确认掌机与电脑在同一 Wi-Fi，且 Web 服务仍在运行');
    };
    xhr.onload = function () {
      state.uploading = false;
      setUploadUi(false);
      var data = null;
      try { data = JSON.parse(xhr.responseText || 'null'); } catch (e) { data = null; }
      if (xhr.status >= 200 && xhr.status < 300 && data && data.ok) {
        var app = data.app || {};
        var title = app.name || data.id || '';
        var message = data.updated ? ('已更新：' + title + ' → v' + (app.version || '')) : ('安装成功：' + title + (app.version ? ' v' + app.version : ''));
        message += '（' + formatBytes(data.installed_bytes) + '）';
        showResult(true, message);
        refresh();
      } else {
        showResult(false, '安装失败：' + ((data && data.error) || ('HTTP ' + xhr.status)));
      }
    };
    xhr.send(file);
  }

  function askUninstall(app) {
    state.pendingUninstall = app;
    var label = app.name || app.id;
    if (app.broken) {
      els.uninstallText.textContent = '删除损坏的应用条目「' + label + '」？它的目录会从 linkSlot/apps 移除。';
    } else {
      els.uninstallText.textContent = '卸载应用「' + label + '」？';
    }
    els.deleteDataCheck.checked = false;
    els.deleteDataCheck.disabled = !!app.broken;
    els.uninstallDialog.returnValue = '';
    els.uninstallDialog.showModal();
  }

  els.uninstallDialog.addEventListener('close', function () {
    var app = state.pendingUninstall;
    state.pendingUninstall = null;
    if (els.uninstallDialog.returnValue !== 'ok' || !app) return;
    var deleteData = !app.broken && els.deleteDataCheck.checked;
    els.uninstallDialog.returnValue = '';
    api('/api/apps/uninstall', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id: app.id, delete_data: deleteData })
    }).then(function (data) {
      var name = app.name || app.id;
      var message = app.broken ? ('已删除损坏条目：' + name) : ('已卸载：' + name);
      if (data && data.removed_data) message += '（应用数据已删除）';
      else if (!app.broken && app.has_data) message += '（应用数据已保留）';
      clearResult();
      showResult(true, message);
      refresh();
    }).catch(function (err) {
      clearResult();
      showResult(false, '卸载失败：' + err.message);
    });
  });

  var logApp = null;
  function loadLog() {
    if (!logApp) return;
    els.logBody.textContent = '加载中…';
    api('/api/apps/log?id=' + encodeURIComponent(logApp.id) + '&tail=65536').then(function (data) {
      if (data && data.exists) {
        els.logBody.textContent = data.log || '（日志为空）';
        els.logBody.scrollTop = els.logBody.scrollHeight;
      } else {
        els.logBody.textContent = '（还没有日志：应用启动后，标准输出与错误会写入 logs/app.log）';
      }
    }).catch(function (err) {
      els.logBody.textContent = '读取日志失败：' + err.message;
    });
  }

  function openLog(app) {
    logApp = app;
    els.logTitle.textContent = '应用日志 · ' + (app.name || app.id);
    els.logDialog.showModal();
    loadLog();
  }

  els.logDialog.addEventListener('close', function () {
    logApp = null;
  });
  els.logReload.addEventListener('click', function () { loadLog(); });

  function renderDetailCover(app) {
    els.detailCover.textContent = '';
    els.detailCover.appendChild(coverNode(app));
  }

  function openDetail(app) {
    state.detailApp = app;
    renderDetailCover(app);
    els.detailName.textContent = app.name || app.id;
    var metaParts = [];
    if (app.version) metaParts.push('v' + app.version);
    if (app.author) metaParts.push(app.author);
    if (typeof app.size_bytes === 'number') metaParts.push('应用 ' + formatBytes(app.size_bytes));
    if (typeof app.data_bytes === 'number') metaParts.push('数据 ' + formatBytes(app.data_bytes));
    if (app.has_config) metaParts.push('配置页单文件上限 ' + state.fileMaxMb + ' MB');
    metaParts.push('id: ' + app.id);
    els.detailMeta.textContent = metaParts.join(' · ');
    els.detailDesc.textContent = app.description || '暂无简介';
    els.detailPermissions.textContent = '声明权限：' + permissionText(app.permissions);
    if (app.has_config && app.config_url) {
      els.detailConfigDefault.hidden = true;
      els.detailConfigDefault.textContent = '';
      els.detailConfigFrame.hidden = false;
      els.detailConfigFrame.src = app.config_url;
    } else {
      els.detailConfigFrame.hidden = true;
      els.detailConfigFrame.src = 'about:blank';
      els.detailConfigDefault.hidden = false;
      els.detailConfigDefault.textContent = '该应用未提供内置配置页面，使用默认设置。';
    }
    els.detailDialog.showModal();
  }

  function resetDetail() {
    state.detailApp = null;
    els.detailConfigFrame.src = 'about:blank';
    els.detailConfigFrame.hidden = true;
    els.detailConfigDefault.hidden = true;
    els.detailConfigDefault.textContent = '';
  }

  function closeDetail() {
    if (els.detailDialog.open) els.detailDialog.close();
    else resetDetail();
  }

  function postConfigInit() {
    var app = state.detailApp;
    var frame = els.detailConfigFrame;
    if (!app || frame.hidden || !frame.contentWindow) return;
    frame.contentWindow.postMessage({
      source: 'linkslot-host',
      type: 'init',
      info: {
        id: app.id,
        name: app.name || app.id,
        version: app.version || '',
        locale: 'zh-CN',
        limits: {
          file_max_mb: state.fileMaxMb,
          file_max_bytes: state.fileMaxBytes
        }
      }
    }, '*');
  }

  function handleConfigMessage(event) {
    var frame = els.detailConfigFrame;
    var app = state.detailApp;
    if (!app || !frame || frame.hidden || event.source !== frame.contentWindow) return;
    var message = event.data;
    if (!message || message.source !== 'linkslot-app' || message.type !== 'request') return;
    var id = message.id;
    var method = message.method;
    var params = message.params || {};
    var work;
    if (method === 'files.list') {
      work = api('/api/apps/files?id=' + encodeURIComponent(app.id) +
        '&dir=' + encodeURIComponent(params.path || ''));
    } else if (method === 'files.read') {
      work = api('/api/apps/file?id=' + encodeURIComponent(app.id) +
        '&path=' + encodeURIComponent(params.path || '') +
        '&encoding=' + encodeURIComponent(params.encoding || 'text'));
    } else if (method === 'files.write') {
      work = api('/api/apps/file', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          id: app.id,
          path: params.path || '',
          content: params.content === undefined || params.content === null ? '' : String(params.content),
          encoding: params.encoding || 'text'
        })
      });
    } else if (method === 'files.delete') {
      work = api('/api/apps/file/delete', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: app.id, path: params.path || '' })
      });
    } else {
      work = Promise.reject(new Error('不支持的方法：' + method));
    }
    work.then(function (data) {
      if (frame.contentWindow) {
        frame.contentWindow.postMessage({
          source: 'linkslot-host', type: 'response', id: id, ok: true, data: data
        }, '*');
      }
    }).catch(function (err) {
      if (frame.contentWindow) {
        frame.contentWindow.postMessage({
          source: 'linkslot-host', type: 'response', id: id, ok: false,
          error: (err && err.message) || '请求失败'
        }, '*');
      }
    });
  }

  els.detailDialog.addEventListener('click', function (event) {
    if (event.target === els.detailDialog) closeDetail();
  });
  els.detailDialog.addEventListener('close', resetDetail);
  els.detailConfigFrame.addEventListener('load', postConfigInit);
  els.detailClose.addEventListener('click', closeDetail);
  els.detailLog.addEventListener('click', function () {
    if (state.detailApp) openLog(state.detailApp);
  });
  els.detailUninstall.addEventListener('click', function () {
    var app = state.detailApp;
    if (!app) return;
    closeDetail();
    askUninstall(app);
  });
  window.addEventListener('message', handleConfigMessage);

  els.refreshBtn.addEventListener('click', function () { clearResult(); refresh(); });

  els.dropZone.addEventListener('click', function () {
    if (!state.uploading) els.fileInput.click();
  });
  els.dropZone.addEventListener('keydown', function (event) {
    if ((event.key === 'Enter' || event.key === ' ') && !state.uploading) {
      event.preventDefault();
      els.fileInput.click();
    }
  });
  els.fileInput.addEventListener('change', function () {
    var file = els.fileInput.files && els.fileInput.files[0];
    els.fileInput.value = '';
    if (file) uploadFile(file);
  });
  ['dragenter', 'dragover'].forEach(function (name) {
    els.dropZone.addEventListener(name, function (event) {
      event.preventDefault();
      els.dropZone.classList.add('drag');
    });
  });
  ['dragleave', 'drop'].forEach(function (name) {
    els.dropZone.addEventListener(name, function (event) {
      event.preventDefault();
      els.dropZone.classList.remove('drag');
    });
  });
  els.dropZone.addEventListener('drop', function (event) {
    var files = event.dataTransfer && event.dataTransfer.files;
    if (files && files[0]) uploadFile(files[0]);
  });

  refresh();
})();