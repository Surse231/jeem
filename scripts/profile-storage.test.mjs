import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = file => readFileSync(new URL('../web/src/renderer/' + file, import.meta.url), 'utf8');
const app = source('app.js').replaceAll('\r\n', '\n');
const daemon = app.slice(app.indexOf('(function initJeemDiskStorageDaemon()'), app.indexOf('// Register trailing beforeunload')) + '})();';

function profile(initial, api = {}, legacy = {}) {
  class Storage {
    constructor(values = {}) { this.data = new Map(Object.entries(values)); }
    getItem(k) { return this.data.get(k) ?? null; }
    setItem(k, v) { this.data.set(k, String(v)); }
    removeItem(k) { this.data.delete(k); }
    get length() { return this.data.size; }
    clear() { this.data.clear(); }
    key(i) { return Array.from(this.data.keys())[i] ?? null; }
  }
  const timers = new Map();
  let id = 0;
  const writes = [];
  const save = state => { writes.push({ ...state }); return { ok: true }; };
  const ctx = {
    Storage, localStorage: new Storage(legacy), sessionStorage: new Storage(),
    document: { addEventListener() {} }, addEventListener() {},
    setTimeout(fn, ms) { timers.set(++id, { fn, ms }); return id; },
    clearTimeout(key) { timers.delete(key); },
    electronAPI: { storageInitSync: () => initial, storageSaveSync: save, storageSaveBatch: async data => save(data), ...api }
  };
  ctx.window = ctx;
  vm.runInNewContext(daemon, ctx);
  vm.runInNewContext(source('profile-store.js'), ctx);
  const run = ms => {
    const entry = [...timers].find(([, v]) => v.ms === ms);
    assert.ok(entry, 'Expected a timer for ' + ms + ' ms');
    timers.delete(entry[0]);
    return entry[1].fn();
  };
  return { ctx, run, writes, timers, store: ctx.localStorage, backups: ctx.JeemProfileStore };
}

test('Missing or corrupt disk state cannot be overwritten by defaults or cloud restore', () => {
  for (const invalid of [null, { __jeem_storage_error: true }, []]) {
    const { ctx, writes, store, backups } = profile(invalid, {}, { devsize_playlists: '[1]' });
    store.setItem('jeem_ui_lang', 'en');
    assert.equal(ctx.__jeemFlushStorageSync(), false);
    assert.equal(backups.commit({}), false);
    assert.equal(writes.length, 0);
    assert.equal(store.data.get('devsize_playlists'), '[1]');
  }
});

test('A failed save is retried and synchronous close flushes in-flight changes', async () => {
  let finish;
  const { store, run, ctx, writes } = profile({}, { storageSaveBatch: () => new Promise(resolve => { finish = resolve; }) });
  store.setItem('devsize_favorites', '[1]');
  const first = run(300);
  store.setItem('devsize_favorites', '[1,2]');
  assert.equal(ctx.__jeemFlushStorageSync(), true);
  finish({ ok: false });
  await first;
  assert.deepEqual(writes, [{ devsize_favorites: '[1,2]' }]);
  ctx.electronAPI.storageSaveBatch = async () => null;
  store.setItem('devsize_favorites', '[3]');
  await run(300);
  ctx.electronAPI.storageSaveBatch = ctx.electronAPI.storageSaveSync;
  await run(2000);
  assert.equal(writes.at(-1).devsize_favorites, '[3]');
});

test('Failed migration keeps the browser copy until a successful retry', async () => {
  const { store, run, writes } = profile({}, { storageSaveSync: () => ({ok:false}) }, { devsize_history: '[2]' });
  assert.equal(store.data.get('devsize_history'), '[2]');
  await run(2000);
  assert.equal(writes[0].devsize_history, '[2]');
  assert.equal(store.data.has('devsize_history'), false);
});

test('Key enumeration invalidates on structural changes and does not break sessionStorage', () => {
  const { store, ctx } = profile({ x: 'one' });
  ctx.sessionStorage.setItem('temp', 1);
  assert.equal(ctx.sessionStorage.length, 1);
  assert.equal(store.length, 1);
  store.setItem('a', 2);
  store.setItem('b', 3);
  assert.equal(store.key(2), 'b');
  store.removeItem('a');
  assert.equal(store.key(1), 'b');
  store.clear();
  assert.equal(store.length, 0);
  assert.equal(store.key(0), null);
});

test('Oversized profiles retain user data and only evict regenerable caches', () => {
  const source = { jeem_large_custom_playlist: 'M'.repeat(25*1024*1024), jeem_my_wave_cache: '[1]', jeem_local_tracks: '[]', devsize_local_files: '[2]' };
  const { store } = profile(source);
  assert.equal(store.getItem('jeem_large_custom_playlist').length, 25*1024*1024);
  assert.equal(store.getItem('devsize_local_files'), '[2]');
  assert.equal(store.getItem('jeem_my_wave_cache'), null);
});

test('Profile backups exclude service secrets, cloud snapshots exclude device paths, restores keep local credentials', () => {
  const { backups } = profile({
    devsize_playlists: '[]', jeem_proxy_list: 'private', jeem_lastfm_apisecret: 'private',
    jeem_lastfm_sk: 'private', jeem_deepl_api_key: 'private', jeem_owner_profile_backup: 'private',
    jeem_local_tracks: 'local-path'
  });
  assert.equal(JSON.stringify(backups.snapshot()).includes('private'), false);
  assert.deepEqual({ ...backups.snapshot(true) }, { devsize_playlists: '[]' });
  const next = backups.restore({ localStorage: { devsize_favorites: [{title:'North'}], jeem_proxy_list: 'foreign', jeem_local_tracks: 'remote' } }, true);
  assert.equal(next.jeem_proxy_list, 'private');
  assert.equal(next.jeem_local_tracks, 'local-path');
  assert.equal(next.devsize_favorites, '[{"title":"North"}]');
  for (const invalid of [{}, [], { random: 5 }, {localStorage: null}, { devsize_favorites: 'broken' }, {devsize_history: '{}'}]) {
    assert.equal(backups.restore(invalid), null);
  }
});

test('cloud sync keeps track order and names without transferring file paths or temporary playback details', () => {
  const tracks = [
    { title: 'Local', id: 'local_123', platform: 'local', path: 'C:\\Music\\Track.flac',
      thumbnail: 'file:///C:/Music/art.jpg', url: 'http://127.0.0.1:12345/__file/123', isCached: true },
    { title: 'Remote', id: 'yt_abc', url: 'https://example.com/track', _preloadedStreamUrl: 'temporary', _preloadedAt: 123 },
  ];
  const { backups } = profile({
    devsize_playlists: JSON.stringify([{ name: 'List', tracks }]),
    devsize_favorites: JSON.stringify(tracks), devsize_history: JSON.stringify(tracks),
    jeem_last_playback_state: JSON.stringify({ track: tracks[0], queue: tracks }),
    jeem_download_dir: 'C:\\Music', jeem_spotify_client_id: 'private',
  });
  const cloud = backups.snapshot(true);
  assert.doesNotMatch(JSON.stringify(cloud), /Music|127\.0\.0\.1|_preloaded|temporary|private|isCached/);
  assert.deepEqual(JSON.parse(cloud.devsize_playlists)[0].tracks, [
    { title: 'Local', id: 'local_123', platform: 'local' },
    { title: 'Remote', id: 'yt_abc', url: 'https://example.com/track' },
  ]);
  const file = backups.snapshot();
  assert.doesNotMatch(JSON.stringify(file), /_preloaded|temporary|private/);
  assert.equal(JSON.parse(file.devsize_history)[0].path, tracks[0].path);
  const restored = backups.restore(file, true);
  assert.equal(restored.jeem_download_dir, 'C:\\Music');
  assert.deepEqual({ ...backups.snapshot(true, restored) }, { ...cloud });
});

test('cloud restore keeps device artwork and local undo, while remote and embedded images remain portable', () => {
  const background = 'http://127.0.0.1:3344/__file/local-art';
  const banner = '/__file/banner';
  const undo = JSON.stringify({ jeem_bg_url: background });
  const { backups } = profile({
    jeem_bg_url: background, jeem_banner_media: banner, jeem_appearance_undo: undo,
    jeem_user_avatar: 'data:image/png;base64,AA', jeem_user_banner: 'https://example.org/header.png',
    jeem_art: JSON.stringify({ banner: 'C:\\private\\art.png', src: 'file:///C:/art.jpg', image: 'https://example.org/art' })
  });
  const cloud = backups.snapshot(true);
  assert.doesNotMatch(JSON.stringify(cloud), /__file|127\.0\.0\.1|private|file:|appearance_undo/);
  assert.equal(cloud.jeem_user_avatar, 'data:image/png;base64,AA');
  assert.equal(cloud.jeem_user_banner, 'https://example.org/header.png');
  assert.deepEqual(JSON.parse(cloud.jeem_art), { image: 'https://example.org/art' });
  const next = backups.restore({ ...cloud, jeem_banner_media: '/__file/other', jeem_bg_url: 'https://example.org/bg' }, true);
  assert.equal(next.jeem_bg_url, background);
  assert.equal(next.jeem_banner_media, banner);
  assert.equal(next.jeem_appearance_undo, undo);
  assert.equal(backups.snapshot().jeem_bg_url, background);
});

test('damaged tracks and playlists are refused before replacing the current profile', () => {
  const { backups, ctx, writes, store } = profile({ devsize_favorites: '[{"title":"North"}]' });
  for (const invalid of [
    { devsize_favorites: [null] }, { devsize_history: [4] }, { devsize_playlists: [{}] },
    { devsize_playlists: [{ name: 'List', tracks: [{ title: {} }] }] }, { jeem_local_tracks: [false] },
  ]) assert.equal(backups.restore(invalid), null);
  store.setItem('devsize_favorites','[null]');
  vm.runInNewContext(app.slice(app.indexOf('  function safeJson('), app.indexOf('  // Track maps can')), ctx);
  assert.equal(ctx.safeArray('devsize_favorites').length, 0);
  assert.equal(ctx.__jeemStorageReadOnly, true);
  assert.equal(ctx.__jeemFlushStorageSync(), false);
  assert.deepEqual(writes, []);
});

test('Replacing a profile requires a successful write and ignores stale unload saves', () => {
  const { backups, ctx, store, writes } = profile({ devsize_favorites: '[1]' });
  const save = ctx.electronAPI.storageSaveSync;
  ctx.electronAPI.storageSaveSync = () => null;
  const next = { devsize_favorites: '[2]' };
  assert.equal(backups.commit(next), false);
  assert.equal(store.getItem('devsize_favorites'), '[1]');
  ctx.electronAPI.storageSaveSync = save;
  assert.ok(backups.commit(next));
  store.setItem('jeem_old_state', 'stale');
  ctx.__jeemFlushStorageSync();
  assert.deepEqual(writes, [next]);
});

test('Standalone renderer image helpers do not recursively call themselves', () => {
  const ctx = { window: {}, URL };
  const block = app.slice(app.indexOf('function jeemFallbackSafeImageUrl'), app.indexOf('try {\n  const origImgSrc'));
  vm.runInNewContext(block, ctx);
  assert.equal(ctx.window.jeemSafeImageUrl('../../assets/jeem.svg'), '../../assets/jeem.svg');
  assert.equal(ctx.window.jeemSafeCssUrl('https://example.com/test(1).jpg'), 'https://example.com/test%281%29.jpg');
});
