// Replaces the Electron preload: window.electronAPI is backed by the Rust server (/__ipc/<command>).
(() => {
  const J = window.__JEEM__ || {};
  const token = J.token || '';
  try { delete window.__JEEM__; } catch (_) {}

  // Strip one-time bootstrap nonce (?__jeem_boot=...) immediately so it never lingers in location.href.
  try {
    if (location.search && location.search.includes('__jeem_boot')) {
      const bootUrl = new URL(location.href);
      if (bootUrl.searchParams.has('__jeem_boot')) {
        bootUrl.searchParams.delete('__jeem_boot');
        const cleanSearch = bootUrl.searchParams.toString();
        const nextRel = bootUrl.pathname + (cleanSearch ? '?' + cleanSearch : '') + bootUrl.hash;
        history.replaceState(history.state, '', nextRel);
      }
    }
  } catch (_) {}

  const base = location.origin;
  const headers = { 'Content-Type': 'application/json', 'X-Jeem-Token': token };
  const listeners = {};
  let zoom = 1;

  const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/;
  const DATA_IMAGE_RE = /^data:image\/(png|jpe?g|webp|gif|avif|bmp);base64,[a-z0-9+/=\s]+$/i;
  const SCHEME_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

  function isAllowedLocalImagePath(pathname) {
    if (typeof pathname !== 'string' || pathname.includes('..')) return false;
    return (
      pathname.startsWith('/assets/') ||
      pathname === '/__file' ||
      pathname.startsWith('/__file/') ||
      pathname === '/api/image-proxy'
    );
  }

  function isForbiddenExternalHost(rawHost) {
    if (typeof rawHost !== 'string') return true;
    const h = rawHost.trim().toLowerCase().replace(/\.$/, '');
    if (!h) return true;
    if (
      h === 'localhost' ||
      h.endsWith('.localhost') ||
      h.endsWith('.local') ||
      h.endsWith('.internal') ||
      h.endsWith('.home.arpa')
    ) {
      return true;
    }
    // IPv6 literals (e.g. [::1], [::ffff:127.0.0.1], fe80::, fc00::/fd00::)
    if (h.startsWith('[') || h.includes(':')) {
      const v6 = h.replace(/^\[|\]$/g, '');
      if (
        v6 === '::1' ||
        v6 === '::' ||
        /^(0+:){7}0*1$/.test(v6) ||
        /^(0+:){7}0+$/.test(v6) ||
        v6.startsWith('::ffff:') ||
        /^f[cd][0-9a-f]{2}:/.test(v6) ||
        /^fe[89ab][0-9a-f]:/.test(v6) ||
        v6.startsWith('64:ff9b:') ||
        v6.startsWith('2002:') ||
        v6.startsWith('2001:db8:') ||
        v6.startsWith('2001:0:') ||
        v6.startsWith('2001::')
      ) {
        return true;
      }
      return false;
    }
    const ipv4 = h.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
    if (ipv4) {
      const a = Number(ipv4[1]);
      const b = Number(ipv4[2]);
      const c = Number(ipv4[3]);
      const d = Number(ipv4[4]);
      if (a > 255 || b > 255 || c > 255 || d > 255) return true;
      if (a === 127 || a === 10 || a === 0 || a >= 224) return true;
      if (a === 169 && b === 254) return true;
      if (a === 192 && b === 168) return true;
      if (a === 172 && b >= 16 && b <= 31) return true;
      if (a === 100 && b >= 64 && b <= 127) return true;
      return false;
    }
    // Reject single-label unqualified hosts or raw numeric/hex IP forms not normalized
    if (!h.includes('.') || /^\d+$/.test(h) || /^0x[0-9a-f]+$/i.test(h)) return true;
    return false;
  }

  function isSamePortLoopback(u) {
    if (!u) return false;
    if (u.origin === base) return true;
    return (
      u.protocol === (location.protocol || 'http:') &&
      u.port === location.port &&
      (u.hostname === '127.0.0.1' || u.hostname === 'localhost')
    );
  }

  window.jeemSafeImageUrl = function (raw, opts) {
    if (typeof raw !== 'string') return '';
    const trimmed = raw.trim();
    if (!trimmed || CONTROL_CHAR_RE.test(trimmed)) return '';
    const externalOnly = Boolean(opts && opts.externalOnly);

    if (!externalOnly) {
      if (trimmed.startsWith('data:')) {
        return DATA_IMAGE_RE.test(trimmed) ? trimmed.replace(/\s+/g, '') : '';
      }
      if (trimmed.startsWith('blob:')) {
        return trimmed.startsWith('blob:' + base + '/') && !/\s/.test(trimmed) ? trimmed : '';
      }
      if (!SCHEME_RE.test(trimmed) && !trimmed.startsWith('//')) {
        try {
          const relBase = trimmed.startsWith('/') ? base : location.href;
          const u = new URL(trimmed, relBase);
          if (u.origin === base && isAllowedLocalImagePath(u.pathname)) {
            return u.pathname + u.search + u.hash;
          }
        } catch (_) {}
        return '';
      }
    }

    let parsed;
    try {
      parsed = new URL(trimmed);
    } catch (_) {
      return '';
    }
    if (parsed.username || parsed.password) return '';

    if (!externalOnly && isSamePortLoopback(parsed)) {
      if (!isAllowedLocalImagePath(parsed.pathname)) return '';
      return base + parsed.pathname + parsed.search + parsed.hash;
    }

    if (parsed.protocol !== 'https:') return '';
    if (isForbiddenExternalHost(parsed.hostname)) return '';
    return parsed.href;
  };

  window.jeemSafeCssUrl = function (raw, opts) {
    const safe = window.jeemSafeImageUrl(raw, opts);
    if (!safe) return '';
    return safe.replace(/['"()\\\s]/g, (ch) => {
      switch (ch) {
        case "'": return '%27';
        case '"': return '%22';
        case '(': return '%28';
        case ')': return '%29';
        case '\\': return '%5C';
        default: return encodeURIComponent(ch);
      }
    });
  };

  // Attach X-Jeem-Token automatically to same-origin / same-port loopback /api/ requests without exposing token on window.
  if (token && typeof window.fetch === 'function' && !window.__jeemFetchPatched) {
    const origFetch = window.fetch.bind(window);
    window.__jeemFetchPatched = true;
    window.fetch = function (input, init) {
      try {
        const raw = typeof input === 'string'
          ? input
          : (typeof URL !== 'undefined' && input instanceof URL ? input.href : (input && input.url) || '');
        if (raw) {
          const parsed = new URL(raw, base);
          const sameLoopback =
            parsed.origin === base ||
            ((parsed.hostname === '127.0.0.1' || parsed.hostname === 'localhost') &&
              parsed.port === location.port &&
              parsed.protocol === (location.protocol || 'http:'));
          if (sameLoopback && parsed.pathname.startsWith('/api/')) {
            const opts = Object.assign({}, init || {});
            const h = new Headers(opts.headers || (input && input.headers) || undefined);
            h.set('X-Jeem-Token', token);
            opts.headers = h;
            if (parsed.origin !== base) {
              const rewritten = base + parsed.pathname + parsed.search + parsed.hash;
              const nextInput = (typeof Request !== 'undefined' && input instanceof Request)
                ? new Request(rewritten, input)
                : rewritten;
              return origFetch(nextInput, opts);
            }
            return origFetch(input, opts);
          }
        }
      } catch (_) {}
      return origFetch(input, init);
    };
  }

  const call = (cmd, args) =>
    fetch(`${base}/__ipc/${cmd}`, { method: 'POST', headers, body: JSON.stringify({ args: args || [] }) })
      .then((r) => r.json())
      .then((j) => (j ? j.result : null))
      .catch(() => null);

  const sync = (cmd, args) => {
    try {
      const x = new XMLHttpRequest();
      x.open('POST', `${base}/__ipc/${cmd}`, false);
      Object.entries(headers).forEach(([k, v]) => x.setRequestHeader(k, v));
      x.send(JSON.stringify({ args: args || [] }));
      return JSON.parse(x.responseText).result;
    } catch (_) {
      return null;
    }
  };

  window.__jeemWindowVisible = !document.hidden;
  const visibilityCallbacks = [];
  const notifyVisibility = (visible) => {
    const next = visible === true || visible === 'true';
    if (next === window.__jeemWindowVisible) return;
    window.__jeemWindowVisible = next;
    visibilityCallbacks.forEach((cb) => { try { cb(next); } catch (_) {} });
  };
  document.addEventListener('visibilitychange', () => notifyVisibility(!document.hidden));

  let storageGeneration = 0;
  let storageRevision = 0;
  function storageInitSync() {
    const result = sync('storageInitSync');
    storageGeneration = result?.generation || 0;
    storageRevision = 0;
    return result?.data ?? null;
  }
  function storageArgs(data) {
    if (!storageGeneration) storageInitSync();
    return [data, storageGeneration, ++storageRevision];
  }

  let closing = false;
  async function requestClose(quit = false) {
    if (closing) return;
    closing = true;
    try {
      let saved = false;
      try {
        window.__jeemSnapshotPlayback?.();
        saved = window.__jeemFlushStorageSync?.() !== false;
      } catch (_) {}
      if (!saved) {
        await call('showWindow');
        const ru = document.documentElement.lang === 'ru' || localStorage.getItem('jeem_ui_lang') === 'ru';
        const title = ru ? 'Изменения не сохранены' : 'Changes not saved';
        const message = ru ? 'Не удалось записать профиль. Закрыть Jeem и потерять последние изменения?' :
          'Jeem could not save your profile. Close and lose the latest changes?';
        const confirmLabel = ru ? 'Закрыть без сохранения' : 'Close without saving';
        const confirmed = window.confirmChain
          ? await window.confirmChain({ title, message, confirmLabel, seconds: 1 })
          : window.confirm(message);
        if (!confirmed) return;
      }
      return await call('closeWindow', [quit]);
    } finally {
      closing = false;
    }
  }

  const own = {
    isWindows: true,
    platform: 'win32',
    serverToken: '',
    getServerPort: async () => Number(location.port),
    pickMedia: async () => {
      const result = await call('pickMedia');
      if (result?.success === false) window.showToast?.(result.error, 'error');
      return typeof result === 'string' ? result : null;
    },
    storageInitSync,
    storageSaveSync: (data) => sync('storageSaveSync', storageArgs(data)),
    storageSaveBatch: (data) => call('storageSaveBatch', storageArgs(data)),
    setZoomFactor: (f) => {
      const n = Number(f);
      zoom = Number.isFinite(n) && n > 0 ? Math.min(3, Math.max(0.5, n)) : 1;
      document.documentElement.style.zoom = String(zoom);
    },
    getZoomFactor: () => zoom,
    clearWebFrameCache: () => call('trimWebviewMemory'),
    minimizeWindow: () => call('minimizeWindow'),
    maximizeWindow: () => call('maximizeWindow'),
    closeWindow: () => requestClose(),
    onWindowVisibility: (cb) => {
      if (typeof cb !== 'function') return () => {};
      visibilityCallbacks.push(cb);
      return () => {
        const i = visibilityCallbacks.indexOf(cb);
        if (i >= 0) visibilityCallbacks.splice(i, 1);
      };
    },
    onWelcomeResult: (cb) => {
      if (typeof cb !== 'function') return;
      call('takeWelcomeResult').then((r) => r && cb(r));
    },
  };

  window.__jeemEmit = (name, data) => {
    if (name === 'onBeforeClose') {
      requestClose(data === 'quit');
      return;
    }
    if (name === 'onWindowVisibility') {
      notifyVisibility(data);
      return;
    }
    (listeners[name] || []).slice().forEach((cb) => { try { cb(data); } catch (_) {} });
  };

  window.electronAPI = new Proxy(own, {
    get(target, prop) {
      if (prop in target) return target[prop];
      if (typeof prop !== 'string') return undefined;
      if (
        prop === 'then' ||
        prop === 'toJSON' ||
        prop === 'valueOf' ||
        prop === 'toString' ||
        prop.startsWith('__')
      ) {
        return undefined;
      }
      if (/^on[A-Z]/.test(prop)) {
        return (cb) => {
          if (typeof cb !== 'function') return () => {};
          const list = (listeners[prop] = listeners[prop] || []);
          list.push(cb);
          return () => {
            const idx = list.indexOf(cb);
            if (idx >= 0) list.splice(idx, 1);
          };
        };
      }
      return (...args) => call(prop, args);
    },
    has: (target, prop) => prop in target || (typeof prop === 'string' && prop !== 'then' && !prop.startsWith('__')),
  });

  // The interface runs in a web view; hide what would make it feel like a browser page.
  const isEditable = (t) => !!(t && t.closest && t.closest('input, textarea, [contenteditable="true"]'));
  window.addEventListener('contextmenu', (e) => {
    if (!e.defaultPrevented && !isEditable(e.target)) e.preventDefault();
  });
  window.addEventListener('keydown', (e) => {
    const k = (e.key || '').toLowerCase();
    const ctrl = e.ctrlKey || e.metaKey;
    const browserKey =
      k === 'f5' || k === 'f3' || k === 'f7' ||
      (ctrl && ['r', 'p', 's', 'u', 'g', 'j', 'h'].includes(k)) ||
      (ctrl && !isEditable(e.target) && ['=', '+', '-', '0'].includes(k));
    if (browserKey) e.preventDefault();
  }, true);
  window.addEventListener('wheel', (e) => { if (e.ctrlKey) e.preventDefault(); }, { passive: false, capture: true });
  window.addEventListener('dragstart', (e) => {
    if (e.target && e.target.closest && e.target.closest('img, a') && !e.target.closest('[draggable="true"]')) e.preventDefault();
  });

  // Bind top-right window controls immediately in <head> so Minimize / Maximize / Close
  // always work even during boot skeleton, slow external assets, or renderer startup errors.
  document.addEventListener('click', (e) => {
    const t = e.target && e.target.nodeType === 1 ? e.target : (e.target && e.target.parentElement);
    if (!t || typeof t.closest !== 'function') return;
    const btn = t.closest('#btn-close, #winCloseBtn, #btn-minimize, #winMinBtn, #btn-maximize');
    if (!btn) return;
    e.__jeemWinCtrlHandled = true;
    if (btn.id === 'btn-close' || btn.id === 'winCloseBtn') own.closeWindow();
    else if (btn.id === 'btn-minimize' || btn.id === 'winMinBtn') own.minimizeWindow();
    else if (btn.id === 'btn-maximize') own.maximizeWindow();
  }, true);

  // Frameless window: elements marked `-webkit-app-region: drag` move the window (respecting interactive/no-drag descendants).
  const NO_DRAG_SEL = 'button, a, input, select, textarea, [role="button"], [role="slider"], [contenteditable="true"]';
  document.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return;
    let cur = e.target && e.target.nodeType === 1 ? e.target : (e.target && e.target.parentElement);
    if (cur && cur.closest && cur.closest(NO_DRAG_SEL)) return;
    while (cur && cur !== document.documentElement) {
      const region = getComputedStyle(cur).getPropertyValue('-webkit-app-region').trim();
      if (region === 'no-drag') return;
      if (region === 'drag') {
        call(e.detail === 2 ? 'maximizeWindow' : 'windowDrag');
        return;
      }
      cur = cur.parentElement;
    }
  });
})();
