import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = name => readFileSync(new URL('../web/src/renderer/' + name, import.meta.url), 'utf8');
const app = source('app.js');
const html = source('index.html');
const i18nRu4 = source('i18n-ru-4.js');

const start = app.indexOf('  const OFFLINE_SAVE_KEY');
const end = app.indexOf('  function toggleFavoriteTrack');
assert.ok(start > 0 && end > start, 'Could not locate offlineSaveTrack block in app.js');
const snippet = app.slice(start, end);

function fixture(initial = {}) {
  const storage = new Map(Object.entries(initial));
  const fetches = [];
  const ipcCalls = [];
  const errors = [];
  const classes = new Set(['active']);
  const attrs = new Map([['aria-checked', 'true']]);
  const btn = {
    classList: {
      toggle(cls, force) {
        if (force === undefined) {
          if (classes.has(cls)) classes.delete(cls);
          else classes.add(cls);
        } else if (force) {
          classes.add(cls);
        } else {
          classes.delete(cls);
        }
      },
      contains: cls => classes.has(cls),
    },
    setAttribute: (k, v) => attrs.set(k, String(v)),
    getAttribute: k => attrs.get(k) ?? null,
  };
  let pendingResolve = null;
  const ctx = {
    localStorage: {
      getItem: k => (storage.has(k) ? storage.get(k) : null),
      setItem: (k, v) => storage.set(k, String(v)),
      removeItem: k => storage.delete(k),
    },
    showToast: (text, level) => errors.push({ text, level }),
    document: {
      getElementById: id => (id === 'btn-offline-save-toggle' ? btn : null),
    },
    window: {
      electronAPI: {
        setOfflineSave: v => { ipcCalls.push(v); return { saved: true }; },
      },
    },
    state: { serverPort: 38472 },
    isStaticTikTokTrack: () => false,
    recordingUrl: track => track.url || '',
    fetch: url => {
      fetches.push(url);
      if (pendingResolve) {
        return new Promise(res => {
          pendingResolve.push(res);
        });
      }
      return Promise.resolve({ ok: true, json: async () => ({success:true,downloaded:true}) });
    },
    setTimeout: fn => { fn(); return 0; },
    Promise,
    encodeURIComponent,
  };
  const api = vm.runInNewContext(
    snippet + '\n({ isOfflineSaveEnabled, syncOfflineSaveUI, setOfflineSaveEnabled, offlineSaveTrack, waitForOfflineFile, getChain: () => offlineSaveChain })',
    ctx
  );
  return {
    api,
    storage,
    fetches,
    ipcCalls,
    btn,
    errors,
    desktop: ctx.window.electronAPI,
    ctx,
    pauseFetches() { pendingResolve = []; },
    flushFetches() {
      const list = pendingResolve || [];
      pendingResolve = null;
      list.forEach(r => r({ ok: true, json:async()=>({success:true,downloaded:true}) }));
    },
  };
}

const sampleTrack = { id: 'abc12345678', title: 'Test Song', artist: 'Test Artist', duration: 180, platform: 'youtube' };

test('Offline save waits for the real file and refreshes exactly once after completion', async () => {
  const { api, ctx, errors } = fixture();
  const calls = [];
  const responses = [{success:true,downloading:true,cleanId:'real-key'}, {downloading:true}, {cached:true}];
  let refreshed = 0;
  ctx.fetch = async url => {
    calls.push(url);
    return {ok:true,json:async()=>responses.shift()};
  };
  ctx.refreshOfflineStorage = () => { refreshed++; };
  api.offlineSaveTrack(sampleTrack);
  await api.getChain();
  assert.deepEqual(calls.slice(1), ['/api/check-cache?id=real-key','/api/check-cache?id=real-key']);
  assert.equal(refreshed,1);
  assert.equal(errors.length,0);
});

test('A failed or timed out offline job cannot report a completed download', async () => {
  const { api, ctx, errors } = fixture();
  await assert.rejects(api.waitForOfflineFile('item',0), /longer than expected/);
  ctx.fetch = async () => ({ok:true,json:async()=>({cached:false,downloading:false})});
  await assert.rejects(api.waitForOfflineFile('item'), /Download failed/);
  ctx.fetch = async () => ({ok:true,json:async()=>({success:false})});
  api.offlineSaveTrack(sampleTrack);
  api.offlineSaveTrack(sampleTrack);
  await api.getChain();
  assert.equal(errors.length,1);
  assert.equal(errors[0].level,'warning');
});
test('Offline saving returns to the previous setting if the desktop write fails', async () => {
  for (const fail of [() => ({ saved: false }), () => null, () => Promise.reject(Error('offline'))]) {
    const { api, storage, btn, desktop, errors } = fixture();
    desktop.setOfflineSave = fail;
    await api.setOfflineSaveEnabled(false);
    assert.equal(api.isOfflineSaveEnabled(), true);
    assert.equal(storage.has('jeem_offline_save'), false);
    assert.equal(btn.disabled, false);
    assert.equal(btn.getAttribute('aria-checked'), 'true');
    assert.equal(errors.length, 1);
    assert.equal(errors[0].level, 'error');
  }
});

test('Offline saving is enabled by default and calls /api/offline-save', async () => {
  const { api, fetches } = fixture();
  assert.equal(api.isOfflineSaveEnabled(), true);
  api.offlineSaveTrack(sampleTrack);
  await api.getChain();
  assert.equal(fetches.length, 1);
  assert.match(fetches[0], /\/api\/offline-save\?id=abc12345678/);
});

test('Disabling toggle updates storage, button state, IPC, and blocks offline saves', async () => {
  const { api, storage, fetches, ipcCalls, btn } = fixture();
  api.setOfflineSaveEnabled(false);
  assert.equal(api.isOfflineSaveEnabled(), false);
  assert.equal(storage.get('jeem_offline_save'), '0');
  assert.equal(btn.classList.contains('active'), false);
  assert.equal(btn.getAttribute('aria-checked'), 'false');
  assert.deepEqual(ipcCalls, [false]);

  api.offlineSaveTrack(sampleTrack);
  await api.getChain();
  assert.equal(fetches.length, 0);

  api.setOfflineSaveEnabled(true);
  assert.equal(api.isOfflineSaveEnabled(), true);
  assert.equal(storage.get('jeem_offline_save'), '1');
  assert.equal(btn.classList.contains('active'), true);
  assert.equal(btn.getAttribute('aria-checked'), 'true');
  assert.deepEqual(ipcCalls, [false, true]);

  api.offlineSaveTrack(sampleTrack);
  await api.getChain();
  assert.equal(fetches.length, 1);
});

test('Disabling toggle mid-queue skips remaining queued tracks', async () => {
  const { api, fetches, pauseFetches, flushFetches } = fixture();
  pauseFetches();
  api.offlineSaveTrack({ ...sampleTrack, id: 'track_1' });
  api.offlineSaveTrack({ ...sampleTrack, id: 'track_2' });
  await Promise.resolve();
  assert.equal(fetches.length, 1);
  api.setOfflineSaveEnabled(false);
  flushFetches();
  await api.getChain();
  assert.equal(fetches.length, 1);
});

test('Settings markup and Russian translations include the offline save toggle', () => {
  const itemStart = html.indexOf('id="offline-storage-item"');
  const itemEnd = html.indexOf('id="music-folder-item"');
  assert.ok(itemStart > 0 && itemEnd > itemStart);
  const block = html.slice(itemStart, itemEnd);
  assert.match(block, /id="btn-offline-save-toggle"/);
  assert.match(block, /role="switch"/);
  assert.match(block, /Save liked tracks for offline listening/);
  assert.match(i18nRu4, /"Save liked tracks for offline listening":/);
  assert.match(i18nRu4, /"Save liked tracks to offline library":/);
});
