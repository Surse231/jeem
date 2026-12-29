import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const readRepoFile = (rel) => readFileSync(new URL(`../${rel}`, import.meta.url), 'utf8');

const appJs = readRepoFile('web/src/renderer/app.js');
const shimJs = readRepoFile('web/src/renderer/jeem-shim.js');
const audioJs = readRepoFile('web/src/renderer/audio.js');
const rtlJs = readRepoFile('web/src/renderer/lyrics-rtl.js');
const indexHtml = readRepoFile('web/src/renderer/index.html');
const stylesCss = readRepoFile('web/src/renderer/styles.css');
const uiPolishCss = readRepoFile('web/src/renderer/ui-polish.css');
const accountCss = readRepoFile('web/src/renderer/account.css');

function extractBlock(src, startMarker, endMarker) {
  const s = src.indexOf(startMarker);
  assert.notEqual(s, -1, `Missing start marker: ${startMarker}`);
  const e = src.indexOf(endMarker, s);
  assert.notEqual(e, -1, `Missing end marker: ${endMarker}`);
  return src.slice(s, e);
}

test('SEC-01/SEC-03/SEC-06: jeem-shim strips __jeem_boot, guards electronAPI proxy, and blocks SSRF/CSRF/CSS breakout URLs', () => {
  let replacedUrl = null;
  const ctx = {
    URL,
    Headers,
    encodeURIComponent,
    XMLHttpRequest: function () {},
    location: {
      href: 'http://127.0.0.1:38472/src/renderer/index.html?__jeem_boot=secretNonce123&view=wave#top',
      origin: 'http://127.0.0.1:38472',
      protocol: 'http:',
      port: '38472',
      pathname: '/src/renderer/index.html',
      search: '?__jeem_boot=secretNonce123&view=wave',
      hash: '#top'
    },
    history: {
      state: { ok: 1 },
      replaceState(_st, _title, url) {
        replacedUrl = url;
      }
    },
    document: {
      hidden: false,
      documentElement: { style: {} },
      addEventListener() {}
    },
    getComputedStyle: () => ({ getPropertyValue: () => '' })
  };
  ctx.window = ctx;
  ctx.window.__JEEM__ = { port: 38472, token: 'secretApiToken' };
  ctx.window.fetch = async (input, init) => ({ input, init });
  ctx.window.addEventListener = () => {};

  vm.runInNewContext(shimJs, ctx);

  assert.equal(ctx.window.__JEEM__, undefined, '__JEEM__ bootstrap object must be deleted');
  assert.equal(replacedUrl, '/src/renderer/index.html?view=wave#top', '__jeem_boot nonce must be stripped immediately');
  assert.equal(ctx.window.electronAPI.serverToken, '', 'serverToken must be empty string, not a Proxy IPC function');
  assert.equal(ctx.window.electronAPI.then, undefined, 'electronAPI must not be Thenable');

  const safeImg = ctx.window.jeemSafeImageUrl;
  const safeCss = ctx.window.jeemSafeCssUrl;

  // Blocked CSRF / SSRF / XSS image vectors
  assert.equal(safeImg('http://127.0.0.1:38472/api/clear-offline-library'), '');
  assert.equal(safeImg('/api/spotify-logout'), '');
  assert.equal(safeImg('/__ipc/storageSaveSync'), '');
  assert.equal(safeImg('http://i.ytimg.com/vi/abcDEF12345/hqdefault.jpg'), '');
  assert.equal(safeImg('https://127.0.0.1/a.png'), '');
  assert.equal(safeImg('https://localhost/a.png'), '');
  assert.equal(safeImg('https://192.168.1.10/a.png'), '');
  assert.equal(safeImg('https://10.0.0.5/a.png'), '');
  assert.equal(safeImg('https://172.20.0.1/a.png'), '');
  assert.equal(safeImg('https://[::1]/a.png'), '');
  assert.equal(safeImg('javascript:alert(1)'), '');
  assert.equal(safeImg('data:image/svg+xml;base64,PHN2Zz48L3N2Zz4='), '');

  // Allowed image vectors
  assert.equal(safeImg('https://i.ytimg.com/vi/abcDEF12345/hqdefault.jpg'), 'https://i.ytimg.com/vi/abcDEF12345/hqdefault.jpg');
  assert.equal(safeImg('../../assets/icon.png'), '/assets/icon.png');
  assert.equal(safeImg('/api/image-proxy?url=https%3A%2F%2Fi.ytimg.com%2Fa.jpg'), '/api/image-proxy?url=https%3A%2F%2Fi.ytimg.com%2Fa.jpg');

  // CSS url(...) breakout neutralization
  const cssEscaped = safeCss("https://example.com/cover'\"()\\.jpg");
  assert.ok(!/['"()\\]/.test(cssEscaped), `Expected no raw quotes/parens/backslash in CSS URL, got: ${cssEscaped}`);
});

test('SEC-04: JeemSocialHost.playTrack blocks local platform and untrusted URLs from peer profiles', () => {
  const block = extractBlock(
    appJs,
    '  window.JeemSocialHost = {',
    '  var profileSubKind ='
  );
  const fallbackBlock = extractBlock(
    appJs,
    'function jeemFallbackSafeImageUrl(raw, opts) {',
    'if (typeof window !== \'undefined\') {'
  );
  let played = null;
  const env = {
    window: {},
    URL,
    Math,
    Array,
    Set,
    String,
    Boolean,
    Number,
    encodeURIComponent,
    playTrack: (track, queue, idx, source) => {
      played = { track, queue, idx, source };
    }
  };
  vm.runInNewContext(`${fallbackBlock}\n${block}`, env);

  env.window.JeemSocialHost.playTrack({
    id: '../../Windows/System32/calc.exe',
    title: 'Malicious Peer Track',
    artist: 'Attacker',
    platform: 'local',
    url: 'file:///C:/Windows/win.ini',
    thumb: 'http://127.0.0.1:38472/api/clear-offline-library'
  });

  assert.ok(played, 'JeemSocialHost.playTrack should forward a sanitized track');
  assert.equal(played.track.platform, 'ytmusic', 'platform="local" must be rejected');
  assert.equal(played.track.url, '', 'file:// or non-YT/SC URLs must be stripped');
  assert.equal(played.track.id, '', 'non-11-char YouTube IDs must be cleared');
  assert.equal(played.track.thumbnail, '', 'local/HTTP thumbnail URLs must be stripped');
});

test('REC-01 & AUD-19: Cyrillic/CJK artist blocking does not block all non-Latin artists and empty failed keys never poison playback', () => {
  const normKeyBlock = extractBlock(
    appJs,
    '  function getTitleOnlyKey(title) {',
    '  function getCoreTitleRoot(title) {'
  );
  const failedBlock = extractBlock(
    appJs,
    '  const WAVE_SKIPS_KEY = \'jeem_wave_skips\';',
    '  /* ---------- My Vibe learns from the listener'
  );
  const blockedBlock = extractBlock(
    appJs,
    '  let _blockedArtistsRaw = null;',
    '  function syncArtistBlockButtonUI() {'
  );

  const store = new Map();
  const env = {
    String,
    Array,
    Set,
    JSON,
    Boolean,
    localStorage: {
      getItem: (k) => store.get(k) ?? null,
      setItem: (k, v) => store.set(k, String(v))
    },
    window: { dispatchEvent() {}, HomeCache: null },
    Event: function (name) { this.name = name; },
    state: { currentView: 'discover', vibeTracks: [] },
    myWaveCurrentTracks: [],
    safeJson: (k, fb) => {
      const v = store.get(k);
      return v ? JSON.parse(v) : fb;
    },
    showToast() {},
    renderBlockedItemsSettings() {},
    syncArtistBlockButtonUI() {},
    refreshWaveHome() {}
  };

  vm.runInNewContext(`${normKeyBlock}\n${failedBlock}\n${blockedBlock}\nthis.api = { normalizeArtistName, isArtistBlocked, toggleBlockArtist, isTrackBlocked, toggleBlockTrack, recordFailedTrack, isTrackFailedOrUnavailable, getFailedTracks };`, env);
  const { api } = env;

  assert.equal(api.normalizeArtistName('Баста - Topic'), 'баста');
  assert.equal(api.normalizeArtistName('Алёна Швец.'), 'алена швец');
  assert.equal(api.normalizeArtistName('???'), '');
  assert.equal(api.toggleBlockArtist('???'), false, 'Punctuation-only artist must not be added to blocklist');

  api.toggleBlockArtist('Баста');
  assert.equal(api.isArtistBlocked('Баста'), true);
  assert.equal(api.isArtistBlocked('Баста - Topic'), true);
  assert.equal(api.isArtistBlocked('Скриптонит'), false, 'Other Cyrillic artists must NOT be blocked');
  assert.equal(api.isArtistBlocked('米津玄師'), false, 'CJK artists must NOT be blocked');
  assert.equal(api.isArtistBlocked('방탄소년단'), false, 'Korean artists must NOT be blocked');

  // Empty / half-empty failed track keys must never poison unrelated tracks
  api.recordFailedTrack({ id: '', artist: '', title: '' });
  api.recordFailedTrack({ id: '', artist: '', title: 'Intro' });
  assert.deepEqual(JSON.parse(JSON.stringify(api.getFailedTracks())), { ids: [], keys: [] });
  assert.equal(api.isTrackFailedOrUnavailable({ id: 'ok1', artist: '', title: 'Another Local File' }), false);
});

test('INT-01 & REC-08 & REC-17: cleanLastFmMeta preserves non-noise parentheses, getLineStartTime is not shifted, and isRtlText handles leading tags', () => {
  const lfmBlock = extractBlock(
    appJs,
    '  function cleanLastFmMeta(track) {',
    '  function syncLastFmUI() {'
  );
  const lineStartBlock = extractBlock(
    appJs,
    '  function getLineStartTime(idx) {',
    '  function getLineEndTime(idx) {'
  );
  const sampleLines = [
    { time: 12.5, text: 'Line 1' },
    { time: 18.0, text: 'Line 2' }
  ];
  const env = {
    String,
    Number,
    Math,
    RegExp,
    window: {},
    state: { syncedLyrics: sampleLines },
    stripYoutubeTopic: (s) => String(s || '').replace(/\s*-\s*Topic$/i, '').trim()
  };
  vm.runInNewContext(`${lfmBlock}\n${lineStartBlock}\n${rtlJs}\nthis.api = { cleanLastFmMeta, getLineStartTime, isRtlText: window.isRtlText };`, env);
  const { api } = env;

  const meta1 = api.cleanLastFmMeta({ artist: 'Pink Floyd - Topic', title: 'Shine On You Crazy Diamond (Pts. 1-5) (Official Audio)' });
  assert.equal(meta1.artist, 'Pink Floyd');
  assert.equal(meta1.title, 'Shine On You Crazy Diamond (Pts. 1-5)');

  const meta2 = api.cleanLastFmMeta({ artist: 'Daft Punk VEVO', title: 'Around the World (Live 1997) [Official Music Video]' });
  assert.equal(meta2.artist, 'Daft Punk');
  assert.equal(meta2.title, 'Around the World (Live 1997)');

  assert.equal(api.getLineStartTime(0), 12.5);
  assert.equal(api.getLineStartTime(1), 18.0);

  assert.equal(api.isRtlText('[Chorus] مرحبا بالعالم'), true);
  assert.equal(api.isRtlText('(x2) שלום עולם'), true);
  assert.equal(api.isRtlText('[Chorus] Hello world'), false);
});

test('AUD-01: audio.js syncs crossfade tail element volume and mute state with primary audio element', () => {
  const windowObj = {
    AudioContext: function () {},
    addEventListener() {}
  };
  const env = {
    window: windowObj,
    localStorage: { getItem: () => null, setItem() {} },
    console,
    Math,
    Number,
    Array,
    Float32Array,
    Uint8Array,
    WeakMap,
    Set,
    Map,
    Promise,
    setTimeout,
    clearTimeout
  };
  vm.runInNewContext(audioJs, env);

  const engine = new windowObj.JeemAudioEngine();
  const makeFakeAudio = (vol, muted) => ({
    volume: vol,
    muted,
    listeners: {},
    addEventListener(ev, fn) { this.listeners[ev] = fn; }
  });
  const mainEl = makeFakeAudio(0.12, false);
  const tailEl = makeFakeAudio(1.0, false);

  engine._attachedElement = mainEl;
  engine._tailAttachedEl = tailEl;
  engine.syncVolume(0.12, false);
  assert.ok(Math.abs(tailEl.volume - 0.12 * 0.12) < 1e-6, `Expected quadratic perceptual volume 0.0144 instead of 1.0, got ${tailEl.volume}`);
  assert.equal(tailEl.muted, false);

  engine.syncVolume(0.12, true);
  assert.equal(tailEl.volume, 0, 'Crossfade tail audio element must silence volume when muted');
  assert.equal(tailEl.muted, true, 'Crossfade tail audio element must inherit mute state');
});

test('DATA-01 & REC-02: gsyncPush blocks accidental empty wipe and renderTrending populates cache without #sp-trend DOM', async () => {
  // Verify gsync empty-wipe guard in source and VM
  const gsyncBlock = extractBlock(
    appJs,
    '  /* ---------- Google account sync (Google Drive hidden app folder) ---------- */',
    '  async function gsyncApplyCloud('
  );
  let pushCalls = 0;
  const store = new Map([
    ['jeem_gsync_last', JSON.stringify({ hash: 'deadbeef:1250', cloudModified: '2026-12-17T00:00:00Z', at: 1000 })],
    ['jeem_ui_lang', 'ru']
  ]);
  const gsyncEnv = {
    Set,
    Object,
    String,
    Date,
    JSON,
    localStorage: {
      get length() { return store.size; },
      key: (i) => Array.from(store.keys())[i] ?? null,
      getItem: (k) => store.get(k) ?? null,
      setItem: (k, v) => store.set(k, String(v))
    },
    safeJson: (k, fb) => (store.has(k) ? JSON.parse(store.get(k)) : fb),
    t: (s) => s,
    escapeHtml: (s) => s,
    showToast() {},
    document: { getElementById: () => null },
    window: {
      electronAPI: {
        gsyncStatus: async () => ({ configured: true, loggedIn: true, email: 'u@test' }),
        gsyncPush: async () => { pushCalls++; return { success: true }; }
      }
    }
  };
  vm.runInNewContext(readRepoFile('web/src/renderer/profile-store.js'), gsyncEnv);
  vm.runInNewContext(`${gsyncBlock}\ngsyncState.loggedIn = true;\nthis.gsyncPush = gsyncPush;`, gsyncEnv);

  const autoRes = await gsyncEnv.gsyncPush(false);
  assert.equal(autoRes, false, 'Automatic gsyncPush must refuse to overwrite non-empty cloud backup with <=3 keys');
  assert.equal(pushCalls, 0);

  // Verify renderTrending works in home-wave mode when #sp-trend-sec / #sp-trend do not exist
  const trendBlock = extractBlock(
    appJs,
    '  async function renderTrending(force = false) {',
    '  /* ---------- New releases:'
  );
  const tStore = new Map();
  const homeCacheStore = {};
  let homeUpdatedFired = 0;
  const trendEnv = {
    Map,
    Array,
    Date,
    JSON,
    AbortSignal: { timeout: () => undefined },
    CustomEvent: function (name) { this.type = name; },
    encodeURIComponent,
    document: {
      body: { classList: { contains: (c) => c === 'home-wave' } },
      getElementById: () => null
    },
    window: {
      HomeCache: {
        store: homeCacheStore,
        get: (k) => homeCacheStore[k]?.data ?? null,
        set: (k, v) => { homeCacheStore[k] = { ts: Date.now(), data: v }; }
      },
      dispatchEvent: (ev) => { if (ev.type === 'jeem:homeupdated') homeUpdatedFired++; }
    },
    localStorage: {
      getItem: (k) => tStore.get(k) ?? null,
      setItem: (k, v) => tStore.set(k, String(v))
    },
    safeJson: (k, fb) => (tStore.has(k) ? JSON.parse(tStore.get(k)) : fb),
    getAdv: () => true,
    detectUserMusicRegion: () => 'US',
    state: { favorites: [], history: [] },
    fetch: async () => ({
      json: async () => ({
        success: true,
        chart: 'US',
        source: 'ytmusic',
        tracks: [{ id: 'abcDEF12345', title: 'Chart Hit', artist: 'Top Star' }]
      })
    }),
    renderTrendingCards() {}
  };
  vm.runInNewContext(`${trendBlock}\nthis.renderTrending = renderTrending;`, trendEnv);
  const tracks = await trendEnv.renderTrending(false);
  assert.equal(tracks.length, 1);
  assert.equal(homeCacheStore.home_trending.data[0].title, 'Chart Hit');
  assert.equal(homeUpdatedFired, 1);
});

test('UI-01/UI-02/UI-03/UI-04/UI-07 & PERF-05: CSS @layer removed, titlebar z-index above modals, narrow sidebar rail & paused scrubber preserved, and i18n shards have 0 duplicate keys', () => {
  assert.equal(/@layer\s+polish\b/.test(uiPolishCss), false, 'ui-polish.css must not wrap rules in @layer polish');
  assert.equal(/@layer\s+account\b/.test(accountCss), false, 'account.css must not wrap rules in @layer account');

  const tbMatch = stylesCss.match(/\.titlebar\s*\{[^}]*z-index:\s*(\d+)/);
  assert.ok(tbMatch && Number(tbMatch[1]) >= 100025, 'Frameless .titlebar z-index must sit above modal backdrops (99999)');

  assert.equal(/id="update-progress-wrap"[^>]*display:\s*none\s*!important/i.test(indexHtml), false, '#update-progress-wrap must not have inline display:none !important');
  assert.equal(/const\s+isAlpha\s*=\s*false\s*;/.test(appJs), false, 'renderSidebarLibraryFeed must not hardcode isAlpha = false');

  // Verify narrow sidebar rail lock: legacy saved widths (260/288) must never activate .sidebar-expanded while #sidebar-library-wrap is retired
  const sidebarBlock = extractBlock(
    appJs,
    '    const RAIL_WIDTH = 84;',
    '    let startX = 0, startW = 84, dragging = false;'
  );
  const cssVars = new Map();
  const bodyClasses = new Set(['sidebar-expanded']);
  const sbStore = new Map([['jeem_sidebar_width', '288']]);
  const sbEnv = {
    String,
    localStorage: {
      getItem: (k) => sbStore.get(k) ?? null,
      setItem: (k, v) => sbStore.set(k, String(v))
    },
    document: {
      documentElement: { style: { setProperty: (k, v) => cssVars.set(k, v) } },
      body: {
        classList: {
          add: (c) => bodyClasses.add(c),
          remove: (c) => bodyClasses.delete(c),
          contains: (c) => bodyClasses.has(c)
        }
      },
      getElementById: () => null
    },
    requestAnimationFrame: (fn) => fn(),
    updateNavIndicator() {},
    resizeCanvases() {}
  };
  vm.runInNewContext(`${sidebarBlock}\nthis.applySidebarWidth = applySidebarWidth;`, sbEnv);
  assert.equal(cssVars.get('--sidebar-w'), '84px', 'Sidebar width must initialize to 84px narrow rail');
  assert.equal(bodyClasses.has('sidebar-expanded'), false, 'body must never enter broken .sidebar-expanded state');
  sbEnv.applySidebarWidth(288, true);
  assert.equal(cssVars.get('--sidebar-w'), '84px', 'applySidebarWidth(288) must stay clamped to 84px rail');
  assert.equal(bodyClasses.has('sidebar-expanded'), false);
  assert.equal(sbStore.get('jeem_sidebar_width'), '84');

  // Verify paused scrubber redraw after canvas resize and restored _pendingResumeTime fallback
  const resizeBlock = extractBlock(
    appJs,
    '  function resizeCanvases() {',
    '  window.addEventListener(\'resize\', resizeCanvases);'
  );
  assert.match(resizeBlock, /if\s*\(!animationFrameId\s*&&\s*typeof\s+startVisualizers\s*===\s*'function'\)\s*\{\s*startVisualizers\(\);\s*\}/);
  assert.match(appJs, /if\s*\(!cur\s*&&\s*!state\.isPlaying\s*&&\s*state\._pendingResumeTime\s*>\s*0\)\s*\{\s*cur\s*=\s*state\._pendingResumeTime;\s*\}/);

  // Verify 0 duplicate keys across i18n-ru-1..4.js and "Pop (karaoke)" separation
  const seenKeys = new Map();
  const duplicates = [];
  const dictEnv = { window: { JEEM_RU_DICT: {} } };
  for (let n = 1; n <= 4; n++) {
    const file = `web/src/renderer/i18n-ru-${n}.js`;
    const content = readRepoFile(file);
    for (const m of content.matchAll(/^\s*"((?:\\.|[^"\\])*)"\s*:/gm)) {
      const key = JSON.parse(`"${m[1]}"`);
      if (seenKeys.has(key)) {
        duplicates.push(`${key} (${seenKeys.get(key)} & i18n-ru-${n}.js)`);
      } else {
        seenKeys.set(key, `i18n-ru-${n}.js`);
      }
    }
    vm.runInNewContext(content, dictEnv);
  }
  assert.deepEqual(duplicates, [], `Duplicate i18n keys found: ${duplicates.slice(0, 10).join(', ')}`);
  assert.equal(dictEnv.window.JEEM_RU_DICT['Pop (karaoke)'], 'Всплытие');
  assert.notEqual(dictEnv.window.JEEM_RU_DICT['Pop'], 'Всплытие');
});

test('Cover-only mini-player overlay removes square card background and border across CSS and Win32 chrome', () => {
  const stylesCss = readRepoFile('web/src/renderer/styles.css');
  const shellRs = readRepoFile('src-tauri/src/shell.rs');

  assert.match(
    stylesCss,
    /html:has\(body\.mini\.mini-overlay\.mini-overlay-cover\),\s*body\.mini\.mini-overlay\.mini-overlay-cover\s*\{[^}]*background:\s*transparent\s*!important/
  );
  assert.match(
    stylesCss,
    /body\.mini\.mini-overlay\.mini-overlay-cover\s+\.mini-overlay-disc\s*\{[^}]*background:\s*transparent\s*!important;[^}]*box-shadow:\s*none\s*!important;/
  );
  assert.match(
    stylesCss,
    /\.overlay-preview-card\.is-cover\s*\{[^}]*background:\s*transparent;[^}]*box-shadow:\s*none;/
  );

  assert.match(shellRs, /fn\s+set_webview_transparent_bg\(/);
  assert.match(shellRs, /fn\s+apply_dwm_cover_chrome\(/);
  assert.match(shellRs, /DWMWA_COLOR_NONE/);
  assert.match(shellRs, /let\s+cover_transparent\s*=\s*on\s*&&\s*overlay_config\(&ctx_clone\)\.0\s*==\s*"cover";/);
});

test('Avatar crop modal stacks above profile-edit-modal and takes top-modal Escape priority', () => {
  const idxProfileEdit = indexHtml.indexOf('id="profile-edit-modal"');
  const idxAvatarCrop = indexHtml.indexOf('id="avatar-crop-modal"');
  assert.notEqual(idxProfileEdit, -1);
  assert.notEqual(idxAvatarCrop, -1);
  assert.ok(idxAvatarCrop > idxProfileEdit, '#avatar-crop-modal must follow #profile-edit-modal in DOM order');

  const cropZMatch = stylesCss.match(/#avatar-crop-modal\s*,\s*#avatar-zoom-modal\s*\{\s*z-index:\s*(\d+)/);
  assert.ok(cropZMatch && Number(cropZMatch[1]) > 99999 && Number(cropZMatch[1]) < 100025, '#avatar-crop-modal z-index must sit above .modal-backdrop (99999) and below .titlebar (100025)');

  const modalBlock = extractBlock(
    appJs,
    '  let modalOrderSeq = 0;',
    '  const defaultPresets = ['
  );

  const makeFakeModal = (id, baseZ = 99999) => {
    const classes = new Set(['modal-backdrop', 'hidden']);
    return {
      id,
      _baseZ: baseZ,
      _closeTimer: null,
      contains(node) { return node === this; },
      getAttribute(name) { return name === 'role' ? 'dialog' : null; },
      querySelector() { return null; },
      focus() { env.document.activeElement = this; },
      style: { zIndex: '' },
      dataset: {},
      classList: {
        add: (c) => classes.add(c),
        remove: (c) => classes.delete(c),
        contains: (c) => classes.has(c)
      }
    };
  };

  // Deliberately place child modal BEFORE parent modal in array to verify dynamic z-index + modalOrder stacking
  const cropModal = makeFakeModal('avatar-crop-modal', 99999);
  const editModal = makeFakeModal('profile-edit-modal', 99999);
  const allModals = [cropModal, editModal];

  const timers = [];
  const env = {
    Array,
    Number,
    String,
    Math,
    parseInt,
    el: {},
    syncState: { active: false },
    requestAnimationFrame: (fn) => fn(),
    setTimeout: (fn) => { timers.push(fn); return timers.length; },
    clearTimeout: () => {},
    getComputedStyle: (m) => ({ zIndex: String(m.style.zIndex || m._baseZ) }),
    document: {
      querySelectorAll: () => allModals.filter((m) => !m.classList.contains('hidden'))
    }
  };

  vm.runInNewContext(`${modalBlock}\nthis.api = { openModal, closeModal, getTopOpenModal };`, env);
  const { openModal, closeModal, getTopOpenModal } = env.api;

  openModal(editModal);
  assert.equal(getTopOpenModal().id, 'profile-edit-modal');

  openModal(cropModal);
  assert.equal(env.document.activeElement, cropModal);
  assert.equal(Number(cropModal.style.zIndex), 100000, 'Nested modal must automatically elevate z-index above open parent modal');
  assert.equal(getTopOpenModal().id, 'avatar-crop-modal', 'Top modal must be avatar-crop-modal while stacked over profile-edit-modal');

  closeModal(cropModal);
  assert.equal(env.document.activeElement, editModal);
  assert.equal(getTopOpenModal().id, 'profile-edit-modal', 'Closing avatar-crop-modal must immediately return top-modal priority to profile-edit-modal');
  while (timers.length) timers.shift()();
  assert.equal(cropModal.classList.contains('hidden'), true);
  assert.equal(cropModal.style.zIndex, '');
});

test('First-run tools setup retries transient startup failure, keeps manual Reinstall visible in Settings, and supports force reinstall', async () => {
  const tauriConf = JSON.parse(readRepoFile('src-tauri/tauri.conf.json'));
  assert.equal(tauriConf.bundle?.externalBin, undefined, 'tauri.conf.json must not bundle frozen externalBin sidecars that skip first-run tools download');
  assert.match(indexHtml, /id="btn-open-tools-folder"/, 'Settings tools row must expose Open folder button');
  assert.match(indexHtml, /id="btn-install-tools"/, 'Settings tools row must expose Download/Reinstall button');

  const toolsBlock = extractBlock(
    appJs,
    '  let toolsPollInterval = null;',
    '  const btnCopyDiagnostics ='
  );

  const makeEl = (id, initHidden = false) => {
    const classes = new Set(initHidden ? ['hidden'] : []);
    const listeners = {};
    return {
      id,
      textContent: '',
      innerHTML: '',
      className: initHidden ? 'hidden' : '',
      disabled: false,
      style: { display: '', setProperty() {} },
      classList: {
        add: (c) => classes.add(c),
        remove: (c) => classes.delete(c),
        contains: (c) => classes.has(c)
      },
      addEventListener: (ev, fn) => { listeners[ev] = fn; },
      click: () => listeners.click && listeners.click({ target: null })
    };
  };

  const dom = {
    'tools-install-modal': makeEl('tools-install-modal', true),
    'btn-install-tools': makeEl('btn-install-tools'),
    'btn-open-tools-folder': makeEl('btn-open-tools-folder'),
    'tools-status-text': makeEl('tools-status-text'),
    'tools-icon-ytdlp': makeEl('tools-icon-ytdlp'),
    'tools-icon-ffmpeg': makeEl('tools-icon-ffmpeg'),
    'tools-pct-ytdlp': makeEl('tools-pct-ytdlp'),
    'tools-pct-ffmpeg': makeEl('tools-pct-ffmpeg'),
    'tools-wavy-ytdlp': makeEl('tools-wavy-ytdlp'),
    'tools-wavy-ffmpeg': makeEl('tools-wavy-ffmpeg'),
    'tools-error-msg': makeEl('tools-error-msg'),
    'btn-confirm-install-tools': makeEl('btn-confirm-install-tools'),
    'btn-retry-tools': makeEl('btn-retry-tools'),
    'btn-dismiss-tools-modal': makeEl('btn-dismiss-tools-modal'),
    'btn-close-tools-modal': makeEl('btn-close-tools-modal')
  };

  const scheduledTimeouts = [];
  const fetchCalls = [];
  let statusCalls = 0;
  let currentServerStatus = {
    ytDlp: false,
    ytdlp: false,
    ffmpeg: false,
    ytDlpDisk: false,
    ffmpegDisk: false,
    percent: 0,
    step: '',
    error: '',
    progress: { status: '', tool: '', percent: 0, error: '' }
  };
  let openedToolsFolder = 0;
  const toasts = [];

  const env = {
    Boolean,
    String,
    Number,
    JSON,
    Error,
    location: { origin: 'http://127.0.0.1:38472' },
    state: { serverPort: 38472, toolsReady: false, toolsModalDismissed: false },
    t: (s) => s,
    showToast: (msg, kind) => toasts.push({ msg, kind }),
    openModal: (m) => m.classList.remove('hidden'),
    closeModal: (m) => m.classList.add('hidden'),
    setTimeout: (fn) => { scheduledTimeouts.push(fn); return scheduledTimeouts.length; },
    clearTimeout: () => {},
    setInterval: () => 101,
    clearInterval: () => {},
    window: {
      addEventListener() {},
      electronAPI: {
        openToolsFolder: () => { openedToolsFolder++; }
      }
    },
    document: {
      getElementById: (id) => dom[id] || null
    },
    fetch: async (url, init) => {
      fetchCalls.push({ url, method: (init && init.method) || 'GET', body: init && init.body });
      if (url.includes('/api/tools/status')) {
        statusCalls++;
        if (statusCalls === 1) throw new Error('cold boot ECONNREFUSED');
        return { ok: true, json: async () => currentServerStatus };
      }
      if (url.includes('/api/tools/install')) {
        const parsed = init && init.body ? JSON.parse(init.body) : {};
        currentServerStatus = {
          ytDlp: false,
          ytdlp: false,
          ffmpeg: false,
          ytDlpDisk: Boolean(parsed.force),
          ffmpegDisk: Boolean(parsed.force),
          force: Boolean(parsed.force),
          percent: 0,
          step: 'downloading yt-dlp',
          error: '',
          progress: { status: 'downloading', tool: 'yt-dlp', percent: 0, error: '', force: Boolean(parsed.force) }
        };
        return { ok: true, json: async () => ({ started: true, force: Boolean(parsed.force), status: currentServerStatus }) };
      }
      return { ok: true, json: async () => ({}) };
    }
  };

  vm.runInNewContext(`${toolsBlock}\nthis.api = { checkToolsStatus, updateToolsUI, startToolsInstall };`, env);

  // 1. Cold startup failure schedules automatic retry instead of silently dropping first-run setup
  await env.api.checkToolsStatus(true);
  assert.equal(scheduledTimeouts.length, 1, 'Transient startup failure must schedule a retry');
  await scheduledTimeouts.shift()();
  assert.equal(dom['tools-install-modal'].classList.contains('hidden'), false, 'Retry on missing tools must open #tools-install-modal');
  assert.ok(fetchCalls.some((c) => c.url === '/api/tools/install' && c.method === 'POST'), 'Missing tools on first run must POST /api/tools/install');

  // 2. Once installed, Settings button stays visible as "Reinstall" and triggers force reinstall (?force=1)
  env.api.updateToolsUI({
    ytDlp: true,
    ytdlp: true,
    ffmpeg: true,
    ytDlpDisk: true,
    ffmpegDisk: true,
    percent: 100,
    step: '',
    error: '',
    progress: { status: 'ready', tool: '', percent: 100, error: '' }
  });
  assert.equal(dom['tools-install-modal'].classList.contains('hidden'), true, 'Modal closes once tools are ready');
  assert.equal(dom['btn-install-tools'].classList.contains('hidden'), false, '#btn-install-tools must remain visible in Settings when installed');
  assert.equal(dom['btn-install-tools'].textContent, 'Reinstall');
  assert.equal(dom['tools-status-text'].textContent, 'yt-dlp: installed · ffmpeg: installed');

  dom['btn-open-tools-folder'].click();
  assert.equal(openedToolsFolder, 1, 'Open folder button must invoke electronAPI.openToolsFolder');

  await dom['btn-install-tools'].click();
  // Flush async startToolsInstall microtasks
  await new Promise((r) => setImmediate(r));
  assert.ok(fetchCalls.some((c) => c.url === '/api/tools/install?force=1' && c.method === 'POST'), 'Clicking Reinstall must POST /api/tools/install?force=1');
  assert.equal(dom['tools-install-modal'].classList.contains('hidden'), false, 'Modal must stay open during force reinstall even while old binaries exist on disk');

  // Completing manual force reinstall shows success toast
  env.api.updateToolsUI({
    ytDlp: true,
    ytdlp: true,
    ffmpeg: true,
    ytDlpDisk: true,
    ffmpegDisk: true,
    percent: 100,
    step: '',
    error: '',
    progress: { status: 'ready', tool: '', percent: 100, error: '' }
  });
  assert.ok(toasts.some((x) => x.msg === 'yt-dlp and ffmpeg are ready'), 'Manual reinstall completion should notify user');
});

test('Search playlists shelf uses Main Page scroll mechanics: no CSS smooth-scroll drag lag, accumulated wheel glide, and prev/next header arrows', () => {
  const searchRowCss = extractBlock(stylesCss, '.search-albums-row {', '.search-albums-row::-webkit-scrollbar');
  assert.doesNotMatch(searchRowCss, /scroll-behavior:\s*smooth/, '.search-albums-row must not set scroll-behavior: smooth (breaks 1:1 LMB drag & kills inertia)');
  assert.match(searchRowCss, /scroll-behavior:\s*auto/, '.search-albums-row must use scroll-behavior: auto');
  assert.match(searchRowCss, /scroll-snap-type:\s*x\s+proximity/, '.search-albums-row must match Main Page proximity snap');

  const spRowCss = extractBlock(stylesCss, '.sp-row {', '.sp-row::-webkit-scrollbar');
  assert.doesNotMatch(spRowCss, /scroll-behavior:\s*smooth/, '.sp-row must not set scroll-behavior: smooth');

  const rowBlock = extractBlock(
    appJs,
    '  function updateRowFade(row) {',
    '  async function fetchAlbumsForSearch('
  );

  const rafQueue = [];
  let nowTs = 100;
  const env = {
    window: { addEventListener() {} },
    document: {
      documentElement: { classList: { contains: () => false } },
      body: { classList: { contains: () => false } },
      createElement: (tag) => {
        const el = {
          tagName: tag.toUpperCase(),
          className: '',
          hidden: false,
          innerHTML: '',
          onclick: null,
          firstElementChild: { disabled: false, dataset: { dir: '-1' }, closest: function () { return this; } },
          lastElementChild: { disabled: false, dataset: { dir: '1' }, closest: function () { return this; } }
        };
        return el;
      }
    },
    localStorage: { getItem: () => null },
    performance: { now: () => nowTs },
    requestAnimationFrame: (fn) => {
      const id = rafQueue.length + 1;
      rafQueue.push({ id, fn });
      return id;
    },
    cancelAnimationFrame: (id) => {
      const idx = rafQueue.findIndex((x) => x.id === id);
      if (idx !== -1) rafQueue.splice(idx, 1);
    },
    Set,
    Math,
    Number
  };
  vm.runInNewContext(`${rowBlock}\nthis.api = { bindHorizontalWheel, attachSearchShelfArrows, updateRowFade };`, env);

  const classes = new Set();
  const listeners = new Map();
  let lastScrollBy = null;
  const row = {
    isConnected: true,
    scrollLeft: 0,
    clientWidth: 800,
    scrollWidth: 2256,
    classList: {
      add: (c) => classes.add(c),
      remove: (...cs) => cs.forEach((c) => classes.delete(c)),
      toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)),
      contains: (c) => classes.has(c)
    },
    addEventListener: (ev, fn) => listeners.set(ev, fn),
    scrollBy: (opts) => {
      lastScrollBy = opts;
      row.scrollLeft = Math.max(0, Math.min(row.scrollWidth - row.clientWidth, row.scrollLeft + opts.left));
    }
  };

  let appendedNav = null;
  const header = {
    querySelector: () => appendedNav,
    appendChild: (n) => { appendedNav = n; }
  };
  const section = {
    querySelector: (sel) => (sel === '.section-sub-header' ? header : null)
  };

  env.api.attachSearchShelfArrows(section, row);
  env.api.bindHorizontalWheel(row);

  assert.equal(listeners.has('mousedown'), false, 'bindHorizontalWheel must not attach duplicate mousedown drag listener');
  assert.equal(listeners.has('mousemove'), false, 'bindHorizontalWheel must not attach duplicate mousemove drag listener');
  assert.ok(appendedNav, 'Search shelf header must receive prev/next arrow buttons like Main Page');

  const flushRaf = (dt = 16) => {
    nowTs += dt;
    const batch = rafQueue.splice(0, rafQueue.length);
    batch.forEach((item) => item.fn(nowTs));
  };
  flushRaf(16);
  assert.equal(appendedNav.hidden, false);
  assert.equal(appendedNav.firstElementChild.disabled, true, 'Prev arrow disabled at start');
  assert.equal(appendedNav.lastElementChild.disabled, false, 'Next arrow enabled when overflowing');

  // Rapid 4-notch wheel spin accumulates full distance (4 * 100 * 2.2 = 880px) without dropping intermediate notches
  const onWheel = listeners.get('wheel');
  for (let i = 0; i < 4; i++) {
    let prevented = false;
    onWheel({
      deltaMode: 0,
      deltaX: 0,
      deltaY: 100,
      ctrlKey: false,
      shiftKey: false,
      preventDefault: () => { prevented = true; }
    });
    assert.equal(prevented, true);
    flushRaf(20);
  }
  for (let f = 0; f < 25 && rafQueue.length > 0; f++) flushRaf(16);

  assert.equal(Math.round(row.scrollLeft), 880, 'Rapid wheel ticks must accumulate full 880px scroll target without smooth-scroll cancellation');
  assert.equal(classes.has('hw-gliding'), false, 'hw-gliding class is cleared once wheel glide settles');
  assert.equal(appendedNav.firstElementChild.disabled, false, 'Prev arrow enabled after scrolling right');

  // Clicking Next arrow scrolls by 84% of viewport width smoothly, matching Main Page .hw-arrows
  appendedNav.onclick({ target: appendedNav.lastElementChild });
  assert.equal(lastScrollBy.left, 800 * 0.84);
  assert.equal(lastScrollBy.behavior, 'smooth');
});

test('Top-right close button closes app by default for new/existing users, delegates early in jeem-shim, and avoids non-English i18n recursion', () => {
  const shellRs = readRepoFile('src-tauri/src/shell.rs');
  const serverRs = readRepoFile('src-tauri/src/server.rs');
  const welcomeHtml = readRepoFile('web/src/renderer/welcome.html');
  const settingsUiJs = readRepoFile('web/src/renderer/settings-ui.js');

  // 1. Rust tray_on_close must default to false and never hide before first-run-done
  const trayFn = extractBlock(shellRs, 'pub fn tray_on_close(ctx: &Ctx) -> bool {', '\n#[derive');
  assert.match(trayFn, /first-run-done/, 'tray_on_close must not intercept close on welcome screen before first-run-done');
  assert.match(trayFn, /unwrap_or\(false\)/, 'tray_on_close must default to false when trayOnClose is unset');
  assert.match(serverRs, /"setTrayOnClose"\s*=>\s*\{\s*let saved = shell::set\(ctx,\s*"trayOnClose",\s*json!\(arg\(0\)\.as_bool\(\)\.unwrap_or\(false\)\)\);\s*json!\(\{ "ok": saved, "saved": saved \}\)/);

  // 2. Renderer tray-on-close default and Welcome screen non-blocking fonts + Skip persistence
  assert.doesNotMatch(
    appJs,
    /const savedTrayOnClose\s*=[\s\S]{0,140}navigator\.userAgent/,
    'app.js must not force trayOnClose=true on Windows when jeem_tray_on_close is missing'
  );
  assert.doesNotMatch(
    indexHtml,
    /class="effect-switch-btn active"[^>]*id="btn-tray-on-close"/,
    '#btn-tray-on-close must not start with hardcoded active class in HTML'
  );
  assert.match(
    welcomeHtml,
    /fonts\.googleapis\.com[^>]*media="print"[^>]*onload="this\.media='all'"/,
    'welcome.html Google Fonts stylesheet must load non-blockingly so window controls are never stalled'
  );
  const skipBlock = extractBlock(welcomeHtml, "document.getElementById('skipBtn').addEventListener('click'", '// ---- Window Controls ----');
  assert.match(skipBlock, /setTrayOnClose/, 'Skipping welcome screen must still sync trayOnClose preference');

  // 3. Titlebar z-index must stay above #boot-skeleton (999999) so close button works during boot/stalls
  const titlebarZ = stylesCss.match(/\.titlebar\s*\{[\s\S]*?z-index:\s*(\d+)/);
  assert.ok(titlebarZ && Number(titlebarZ[1]) > 999999, '.titlebar z-index must sit above #boot-skeleton (999999)');

  // 4. jeem-shim early capture click delegation flushes storage and avoids duplicate downstream calls
  const docListeners = [];
  const ipcCalls = [];
  let flushed = 0;
  const ctx = {
    URL,
    Headers,
    encodeURIComponent,
    XMLHttpRequest: function () {},
    location: {
      href: 'http://127.0.0.1:38472/src/renderer/index.html',
      origin: 'http://127.0.0.1:38472',
      protocol: 'http:',
      port: '38472',
      pathname: '/src/renderer/index.html',
      search: '',
      hash: ''
    },
    history: { state: null, replaceState() {} },
    document: {
      hidden: false,
      documentElement: { style: {} },
      addEventListener(type, fn, capture) {
        docListeners.push({ type, fn, capture: Boolean(capture) });
      }
    },
    getComputedStyle: () => ({ getPropertyValue: () => '' })
  };
  ctx.window = ctx;
  ctx.window.__JEEM__ = { token: 'tok123' };
  ctx.window.__jeemFlushStorageSync = () => { flushed++; };
  ctx.window.fetch = async (input) => {
    ipcCalls.push(String(input));
    return { json: async () => ({ result: null }) };
  };
  ctx.window.addEventListener = () => {};

  vm.runInNewContext(shimJs, ctx);

  const clickCap = docListeners.find((l) => l.type === 'click' && l.capture);
  assert.ok(clickCap, 'jeem-shim must attach a capture-phase click handler for window controls');

  const closeBtn = { id: 'btn-close' };
  const svgLineTarget = {
    nodeType: 1,
    closest: (sel) => (sel.includes('#btn-close') ? closeBtn : null)
  };
  const clickEvt = { target: svgLineTarget };
  clickCap.fn(clickEvt);

  assert.equal(flushed, 1, 'Clicking #btn-close must flush pending storage synchronously before closing');
  assert.equal(clickEvt.__jeemWinCtrlHandled, true, 'Event must be marked handled to prevent duplicate close/maximize IPC');
  assert.ok(ipcCalls.some((u) => u.endsWith('/__ipc/closeWindow')), 'jeem-shim must send closeWindow IPC');

  // 5. settings-ui.js refreshSettingsI18n must not infinitely recurse with applyI18n on non-English locales
  const refreshBlock = extractBlock(settingsUiJs, '  let refreshingSettingsI18n = false;', '  function initSettingsUI()');
  let applyCalls = 0;
  let langListener = null;
  const i18nEnv = {
    localStorage: { getItem: (k) => (k === 'jeem_ui_lang' ? 'ru' : null) },
    registerSettingsTranslations() {},
    window: {
      __jeemI18n: { walk() {}, sync() {} },
      addEventListener: (_ev, fn) => { langListener = fn; },
      applyI18n: () => {
        applyCalls++;
        if (applyCalls > 5) throw new RangeError('Infinite applyI18n recursion');
        if (langListener) langListener();
      }
    }
  };
  vm.runInNewContext(`${refreshBlock}\nwindow.addEventListener('jeem:langchange', () => refreshSettingsI18n({}, true));\nthis.refresh = refreshSettingsI18n;`, i18nEnv);
  i18nEnv.refresh({}, false);
  assert.equal(applyCalls, 1, 'Initial refreshSettingsI18n must invoke applyI18n at most once without recursion');
  i18nEnv.window.applyI18n();
  assert.equal(applyCalls, 2, 'Subsequent applyI18n -> jeem:langchange must not re-invoke applyI18n');
});

test('OTA update release notes and release.ps1 localize update descriptions to the user UI language', () => {
  const releasePs1 = readRepoFile('scripts/release.ps1');
  const docsHtml = readRepoFile('docs/index.html');
  assert.match(releasePs1, /NotesRu/, 'release.ps1 must support -NotesRu');
  assert.match(releasePs1, /NotesEn/, 'release.ps1 must support -NotesEn');
  assert.match(releasePs1, /lang:ru/, 'release.ps1 must enforce <!-- lang:ru --> block');
  assert.match(releasePs1, /lang:en/, 'release.ps1 must enforce <!-- lang:en --> block');
  assert.match(docsHtml, /function\s+pickSiteReleaseNotes\(/, 'docs/index.html must localize release notes by site language');

  const otaBlock = extractBlock(
    appJs,
    '    function getUiLangShort() {',
    '    function populateOtaUpdateSheet('
  );
  let curLang = 'ru';
  const env = {
    String,
    Number,
    Date,
    Math,
    Map,
    localStorage: { getItem: (k) => (k === 'jeem_ui_lang' ? curLang : null) },
    t: (s) => s,
    jeemFallbackSafeImageUrl: (u) => u
  };
  vm.runInNewContext(`${otaBlock}\nthis.api = { parseGithubReleaseBodyAndBanner, formatRelativeReleaseTime };`, env);

  const bilingualBody = [
    '<!-- lang:ru -->',
    '## Баннеры профилей в Сообществе',
    '- Добавлены персональные баннеры профилей.',
    '<!-- /lang:ru -->',
    '',
    '---',
    '',
    '<!-- lang:en -->',
    '## Community profile banners',
    '- Added custom profile banners.',
    '<!-- /lang:en -->'
  ].join('\n');

  const ruParsed = env.api.parseGithubReleaseBodyAndBanner(bilingualBody, 'ru');
  assert.equal(ruParsed.matchedLang, true);
  assert.match(ruParsed.cleanText, /Баннеры профилей в Сообществе/);
  assert.doesNotMatch(ruParsed.cleanText, /Community profile banners/);

  const enParsed = env.api.parseGithubReleaseBodyAndBanner(bilingualBody, 'en');
  assert.equal(enParsed.matchedLang, true);
  assert.match(enParsed.cleanText, /Community profile banners/);
  assert.doesNotMatch(enParsed.cleanText, /Баннеры профилей в Сообществе/);

  const deParsed = env.api.parseGithubReleaseBodyAndBanner(bilingualBody, 'de');
  assert.equal(deParsed.matchedLang, false, 'Non-RU/EN UI language should fall back to /api/i18n-batch translation');

  const twoMinAgo = new Date(Date.now() - 125_000).toISOString();
  curLang = 'ru';
  assert.equal(env.api.formatRelativeReleaseTime(twoMinAgo), '2 мин назад');
  curLang = 'en';
  assert.equal(env.api.formatRelativeReleaseTime(twoMinAgo), '2m ago');
});

test('Catalog and DRM URLs (Deezer, Spotify, Apple, Yandex) never leak to yt-dlp and legacy saved tracks self-heal', () => {
  const importRs = readRepoFile('src-tauri/src/import.rs');
  const ytmRs = readRepoFile('src-tauri/src/ytm.rs');
  const downloadRs = readRepoFile('src-tauri/src/download.rs');
  const i18nRu2 = readRepoFile('web/src/renderer/i18n-ru-2.js');

  const dzBlock = extractBlock(importRs, 'async fn deezer_import(', '/* ---------- Spotify:');
  assert.doesNotMatch(dzBlock, /"url":\s*s\(t\.get\("link"\)\)/, 'deezer_import must not attach DRM deezer.com/track links as track.url');
  assert.doesNotMatch(dzBlock, /"platform":\s*"deezer"/, 'deezer_import tracks must resolve via ytmusic, not raw deezer platform');
  assert.match(dzBlock, /format!\("dz-\{raw_id\}"\)/, 'deezer_import must prefix Deezer track IDs with dz-');
  assert.match(ytmRs, /pub fn is_direct_stream_url\(/, 'ytm.rs must validate direct streamable URLs before calling yt-dlp');
  assert.match(downloadRs, /!ytm::is_direct_stream_url\(&url\)\s*\|\|\s*ytm::is_catalog_id\(&id\)/, 'download.rs must resolve non-streamable catalog URLs via search');

  const helperBlock = extractBlock(
    appJs,
    '  const CATALOG_ID_PREFIX_RE =',
    '  function closeSbInlinePresets()'
  );
  const env = {
    URL,
    String,
    Boolean,
    window: {},
    isStaticTikTokTrack: (t) => Boolean(t && t.platform === 'tiktok')
  };
  vm.runInNewContext(helperBlock, env);

  const { isRealYoutubeVideoId, isDirectStreamTrackUrl, repairCatalogTrack, humanizeStreamError } = env.window;
  assert.equal(isRealYoutubeVideoId('dQw4w9WgXcQ'), true);
  assert.equal(env.recordingUrl({ platform:'ytmusic', id:'dz-31355560' }), '');
  assert.equal(env.recordingUrl({ platform:'ytmusic', id:'dz-31355560', resolvedYtId:'dQw4w9WgXcQ' }), 'https://www.youtube.com/watch?v=dQw4w9WgXcQ');
  assert.equal(env.recordingUrl({ platform:'soundcloud', id:'12345678901' }), '');
  const song = { id: 'dz-31355560', platform: 'ytmusic', artist: 'Artist', title: 'Song' };
  const saved = { ...song, _preloadedStreamUrl: 'temporary' };
  const explicit = { ...song, url: 'https://www.youtube.com/watch?v=aaaaaaaaaaa' };
  const other = { ...song, title: 'Song (Slowed)' };
  const writes = new Map();
  env.state = { playlists: [{ tracks: [saved, explicit, other] }], favorites: [{ ...song }], history: [] };
  env.localStorage = { setItem: (key, value) => writes.set(key, value) };
  env.safeJson = () => [];
  vm.runInNewContext(extractBlock(appJs, '  function rememberRecording(', '  async function playTrack('), env);
  env.rememberRecording(song, 'dz-31355560');
  assert.equal(writes.size, 0);
  env.rememberRecording(song, 'bbbbbbbbbbb');
  assert.equal(saved.id, 'dz-31355560');
  assert.equal(saved.url, 'https://www.youtube.com/watch?v=bbbbbbbbbbb');
  assert.doesNotMatch(writes.get('devsize_playlists'), /temporary/);
  env.rememberRecording(song, 'ccccccccccc');
  assert.equal(JSON.parse(writes.get('devsize_favorites'))[0].resolvedYtId, 'ccccccccccc');
  assert.equal(saved.url, 'https://www.youtube.com/watch?v=ccccccccccc');
  assert.equal(explicit.url, 'https://www.youtube.com/watch?v=aaaaaaaaaaa');
  assert.equal(other.url, undefined);
  assert.equal(isRealYoutubeVideoId('dz-31355560'), false, '11-char dz-XXXXXXXX ID must not be treated as YouTube ID');
  assert.equal(isRealYoutubeVideoId('ym-12345678'), false, '11-char ym-XXXXXXXX ID must not be treated as YouTube ID');

  assert.equal(isDirectStreamTrackUrl('https://www.youtube.com/watch?v=dQw4w9WgXcQ'), true);
  assert.equal(isDirectStreamTrackUrl('https://soundcloud.com/artist/track'), true);
  assert.equal(isDirectStreamTrackUrl('https://www.deezer.com/track/3135556'), false);
  assert.equal(isDirectStreamTrackUrl('https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC'), false);
  assert.equal(isDirectStreamTrackUrl('https://music.apple.com/us/album/x/1?i=2'), false);
  assert.equal(isDirectStreamTrackUrl('https://music.yandex.ru/album/1/track/2'), false);

  const legacySavedDeezer = {
    id: '3135556',
    title: 'Harder, Better, Faster, Stronger',
    artist: 'Daft Punk',
    url: 'https://www.deezer.com/track/3135556',
    platform: 'deezer'
  };
  assert.equal(repairCatalogTrack(legacySavedDeezer), true);
  assert.equal(legacySavedDeezer.id, 'dz-3135556');
  assert.equal(legacySavedDeezer.url, '');
  assert.equal(legacySavedDeezer.platform, 'ytmusic');
  assert.equal(repairCatalogTrack(legacySavedDeezer), false, 'Second pass on repaired track should be a no-op');

  const cleanMsg = humanizeStreamError('ERROR: [DRM] The requested site is known to use DRM protection. It will NOT be supported.');
  assert.equal(cleanMsg, 'This source uses DRM protection and cannot be streamed directly');
  assert.ok(i18nRu2.includes(`"${cleanMsg}":`), 'i18n-ru-2.js must contain Russian translation for humanized DRM error');

  const catalogRs = readRepoFile('src-tauri/src/catalog.rs');
  assert.match(catalogRs, /ytm_playlist_search\(ctx,\s*q,\s*12\)/, 'catalog::playlist_search must fall back to YouTube Music playlists when Deezer returns empty');
  const preloadBlock = extractBlock(appJs, '  async function preloadNextTrackStream(', '  function prefetchUpcomingQueueStreams()');
  assert.doesNotMatch(preloadBlock, /\/api\/search\?q=/, 'preloadNextTrackStream must not overwrite queued playlist tracks with unverified /api/search?limit=1 hits');
});

test('Entering mini-player or overlay from fullscreen lyrics closes #tv-karaoke cleanly and blocks reopening while mini', async () => {
  const makeClassList = (initial = []) => {
    const set = new Set(initial);
    return {
      add: (...c) => c.forEach((x) => set.add(x)),
      remove: (...c) => c.forEach((x) => set.delete(x)),
      contains: (c) => set.has(c),
      toggle: (c, force) => {
        const next = force === undefined ? !set.has(c) : Boolean(force);
        if (next) set.add(c);
        else set.delete(c);
        return next;
      }
    };
  };
  const makeEl = (id, classes = []) => {
    const node = {
      id,
      classList: makeClassList(classes),
      style: { setProperty() {} },
      dataset: {},
      children: [],
      parentElement: null,
      parentNode: null,
      nextSibling: null,
      isConnected: true,
      scrollTop: 0,
      textContent: '',
      value: '0',
      setAttribute() {},
      getAttribute() { return ''; },
      removeAttribute() {},
      addEventListener() {},
      querySelector() { return null; },
      appendChild(child) {
        if (child.parentNode && child.parentNode.children) {
          child.parentNode.children = child.parentNode.children.filter((x) => x !== child);
        }
        child.parentElement = node;
        child.parentNode = node;
        node.children.push(child);
        return child;
      },
      insertBefore(child) { return node.appendChild(child); }
    };
    return node;
  };

  const lyricsSection = makeEl('lyrics-section');
  const lyricsContainer = makeEl('lyrics-container');
  lyricsSection.appendChild(lyricsContainer);
  const tvKaraoke = makeEl('tv-karaoke', ['hidden']);
  const tvKaraokeContent = makeEl('tv-karaoke-content');
  const btnPlaybarKaraoke = makeEl('btn-playbar-karaoke');
  const btnMiniPlayer = makeEl('btn-mini-player');
  const btnMiniOverlay = makeEl('btn-mini-overlay');
  const btnMiniPin = makeEl('btn-mini-pin');
  const btnMiniLyrics = makeEl('btn-mini-lyrics');
  const body = makeEl('body');
  const docEl = makeEl('html');
  const byId = {
    'tv-karaoke': tvKaraoke,
    'tv-karaoke-content': tvKaraokeContent,
    'btn-playbar-karaoke': btnPlaybarKaraoke,
    'btn-mini-player': btnMiniPlayer,
    'btn-mini-overlay': btnMiniOverlay,
    'btn-mini-pin': btnMiniPin,
    'btn-mini-lyrics': btnMiniLyrics
  };

  let backendMini = false;
  let onMiniCb = null;
  let closeTvkOptionsCalls = 0;
  let ambientSyncCalls = 0;
  let timerSeq = 0;
  const timers = new Map();

  const ctx = {
    state: { isTvKaraokeOpen: false, isPlaying: false, isBuffering: false, currentTrack: null, forceSnapLyrics: false, forceLyricsScroll: false, lastActiveLyricIdx: -1 },
    el: {
      tvKaraoke,
      tvKaraokeContent,
      lyricsContainer,
      btnPlaybarKaraoke,
      nativeAudio: { paused: true, ended: false, currentTime: 0, duration: 0, addEventListener() {} },
      viewSettings: makeEl('view-settings')
    },
    lyricsContainerParent: null,
    lyricsContainerSibling: null,
    lyricsRevealFrame: 0,
    lyricsScrollRaf: 0,
    tvIdleTimer: null,
    tvkOutputInterval: null,
    audioEngine: null,
    document: {
      body,
      documentElement: docEl,
      getElementById: (id) => byId[id] || null,
      querySelector: (sel) => (sel === '.lyrics-section' ? lyricsSection : null)
    },
    localStorage: { getItem: () => null, setItem() {} },
    innerWidth: 1280,
    addEventListener() {},
    setTimeout(fn) { const id = ++timerSeq; timers.set(id, fn); return id; },
    clearTimeout(id) { timers.delete(id); },
    setInterval() { return 1; },
    clearInterval() {},
    requestAnimationFrame() { return 1; },
    cancelAnimationFrame() {},
    updateTvKaraokeMeta() {},
    syncTvBanner() {},
    syncTvLayout() {},
    syncTvkAmbientBg() {},
    syncTvkAmbientPlayback() { ambientSyncCalls++; },
    applyTvk() {},
    syncTvkUI() {},
    resetTvIdleTimer() {},
    resizeCanvases() {},
    renderLyricsView() {},
    renderMiniLyrics() {},
    updateMiniLyricsHighlight() {},
    updateLyricsPadding() {},
    updateSyncedLyricsHighlight() {},
    revealTvLyrics() {},
    updatePlayPauseButton() {},
    setPlayPauseState() {},
    updateTvkOutput() {},
    closeTvkOptions() { closeTvkOptionsCalls++; },
    closeSettingsModal() {},
    formatDuration: () => '0:00'
  };
  ctx.window = ctx;
  ctx.window.electronAPI = {
    toggleMiniWindow: async () => {
      assert.equal(ctx.state.isTvKaraokeOpen, false, 'Lyrics page must already be closed before window shrinks into mini-player');
      assert.equal(tvKaraoke.classList.contains('hidden'), true, '#tv-karaoke must be hidden immediately without .closing flash');
      backendMini = !backendMini;
      if (onMiniCb) onMiniCb(backendMini);
      return backendMini;
    },
    onMiniModeChanged: (cb) => { onMiniCb = cb; },
    onMiniOverlayChanged: () => {},
    getMiniState: async () => ({ mini: backendMini, pinned: false, overlay: false }),
    setMiniOverlay: async (on) => Boolean(on)
  };

  const tvkBlock = extractBlock(appJs, '  let tvKaraokeCloseTimer = null;', '  window.openTvKaraoke = openTvKaraoke;');
  const miniBlock = extractBlock(appJs, '  let miniModeState = null;', '  window.toggleMiniOverlay = toggleMiniOverlay;');
  vm.runInNewContext(`${tvkBlock}\n${miniBlock}`, ctx);

  // 1. Open fullscreen lyrics page
  ctx.openTvKaraoke();
  assert.equal(ctx.state.isTvKaraokeOpen, true);
  assert.equal(tvKaraoke.classList.contains('hidden'), false);
  assert.equal(lyricsContainer.parentElement, tvKaraokeContent);
  assert.equal(btnPlaybarKaraoke.classList.contains('active'), true);

  // 2. Click mini-player from lyrics page
  await ctx.toggleMiniWindow();
  assert.equal(body.classList.contains('mini'), true);
  assert.equal(ctx.state.isTvKaraokeOpen, false);
  assert.equal(tvKaraoke.classList.contains('hidden'), true);
  assert.equal(tvKaraoke.classList.contains('closing'), false);
  assert.equal(btnPlaybarKaraoke.classList.contains('active'), false);
  assert.equal(lyricsContainer.parentElement, lyricsSection, 'Lyrics container must be restored to .lyrics-section');
  assert.ok(closeTvkOptionsCalls >= 1);
  assert.ok(ambientSyncCalls >= 1);

  // 3. Attempting to open fullscreen lyrics while in mini mode is blocked
  ctx.openTvKaraoke();
  assert.equal(ctx.state.isTvKaraokeOpen, false);
  assert.equal(tvKaraoke.classList.contains('hidden'), true);

  // 4. Exit mini-player, reopen lyrics page, then enter mini via backend event (e.g. tray / overlay shortcut)
  await ctx.toggleMiniWindow();
  assert.equal(body.classList.contains('mini'), false);
  ctx.openTvKaraoke();
  assert.equal(ctx.state.isTvKaraokeOpen, true);
  onMiniCb(true);
  assert.equal(body.classList.contains('mini'), true);
  assert.equal(ctx.state.isTvKaraokeOpen, false);
  assert.equal(tvKaraoke.classList.contains('hidden'), true);
  assert.equal(lyricsContainer.parentElement, lyricsSection);

  // 5. Reopening within 320ms of animated close cancels pending hide timeout
  onMiniCb(false);
  ctx.openTvKaraoke();
  ctx.closeTvKaraoke();
  assert.equal(tvKaraoke.classList.contains('closing'), true);
  ctx.openTvKaraoke();
  for (const fn of [...timers.values()]) fn();
  assert.equal(ctx.state.isTvKaraokeOpen, true);
  assert.equal(tvKaraoke.classList.contains('hidden'), false);

  // 6. CSS safeguards in styles.css
  assert.match(stylesCss, /body\.mini\s+\.tv-karaoke,\s*\r?\nbody\.mini\s+\.tv-karaoke\.closing\s*\{\s*\r?\n\s*display:\s*none\s*!important;/, 'body.mini must hide .tv-karaoke and .tv-karaoke.closing');
  assert.match(stylesCss, /body:not\(\.mini\):has\(#tv-karaoke:not\(\.hidden\)\)\s+\.titlebar/, 'TV karaoke titlebar color override must not apply in body.mini');
});

test('Playlist import tab in #create-playlist-modal includes an always-visible Cancel button that closes the modal', () => {
  const importPane = extractBlock(indexHtml, '<div id="cpm-pane-import" class="hidden">', '<input type="file" id="json-playlist-file-input"');
  assert.match(importPane, /<div class="cpm-import-list">[\s\S]*id="btn-cpm-json"[\s\S]*<\/div>\s*<div class="dialog-actions">[\s\S]*id="btn-cancel-import-playlist"[\s\S]*<span data-i18n>Cancel<\/span>/, 'Import pane must wrap services in .cpm-import-list with a Cancel button in .dialog-actions below it');
  assert.match(stylesCss, /\.cpm-import-list\s*\{[^}]*max-height:\s*320px;[^}]*overflow-y:\s*auto;/, 'Service list must scroll independently so the Cancel button stays visible');

  let clickHandler = null;
  let closedModal = null;
  const modalNode = { id: 'create-playlist-modal' };
  const cancelBtn = { addEventListener: (ev, fn) => { if (ev === 'click') clickHandler = fn; } };
  const env = {
    pendingNewPlaylistTracks: [{ id: 't1' }],
    el: { createPlaylistModal: modalNode, btnCancelNewPlaylist: null },
    document: { getElementById: (id) => (id === 'btn-cancel-import-playlist' ? cancelBtn : null) },
    closeModal: (m) => { closedModal = m; }
  };
  const cancelBlock = extractBlock(appJs, '  const btnCancelImportPlaylist = document.getElementById(\'btn-cancel-import-playlist\');', '  if (el.btnConfirmNewPlaylist)');
  vm.runInNewContext(cancelBlock, env);
  assert.equal(typeof clickHandler, 'function', 'Cancel button click handler must be registered');
  clickHandler();
  assert.equal(closedModal, modalNode, 'Clicking Cancel in import tab must close #create-playlist-modal');
  assert.equal(env.pendingNewPlaylistTracks, null, 'Clicking Cancel must clear pendingNewPlaylistTracks');
});
