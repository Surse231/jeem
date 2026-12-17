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
