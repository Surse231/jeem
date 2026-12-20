import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = file => readFileSync(new URL('../web/src/renderer/' + file, import.meta.url), 'utf8');
const source = read('app.js');
const start = source.indexOf('  var gsyncState =');
const end = source.indexOf('  async function gsyncInit(', start);
assert.ok(start > 0 && end > start);

function fixture() {
  const previous = JSON.stringify({ hash: 'before', cloudModified: 'old' });
  const values = new Map(Object.entries({
    jeem_gsync_last: previous, devsize_playlists: '[]', devsize_history: '[]',
    devsize_favorites: '[{"title":"North"}]', jeem_ui_lang: 'ru'
  }));
  const calls = [], toasts = [];
  const api = {
    gsyncStatus: async () => ({ configured: true, loggedIn: true }),
    gsyncInfo: async () => ({ success: true, exists: true, modifiedTime: 'new' }),
    gsyncPush: async (body, expected) => {
      calls.push({ expected, body });
      return { success: true, modifiedTime: 'uploaded' };
    },
    gsyncPull: async () => ({
      success: true, exists: true, modifiedTime: 'later',
      data: JSON.stringify({ localStorage: { devsize_favorites: '[]' } })
    }),
    gsyncLogout: async () => null,
  };
  const ctx = {
    window: { electronAPI: api },
    localStorage: {
      get length() { return values.size; },
      key: index => [...values.keys()][index],
      getItem: key => values.get(key) ?? null,
      setItem: (key, value) => values.set(key, value),
      removeItem: key => values.delete(key),
      clear: () => values.clear()
    },
    safeJson: key => JSON.parse(values.get(key) ?? 'null'),
    t: value => value,
    showToast: (msg, level) => toasts.push({ msg, level }),
    setTimeout: () => {},
    answer: null,
  };
  vm.runInNewContext(read('profile-store.js'), ctx);
  vm.runInNewContext(source.slice(start,end), ctx);
  ctx.gsyncRenderUI = () => {};
  ctx.gsyncAsk = async () => ctx.answer;
  ctx.gsyncState.loggedIn = true;
  ctx.gsyncReconciledOnce = true;
  return { api, ctx, previous, calls, values, toasts };
}

test('canceling a sync conflict holds both versions and suspends automatic pushes', async () => {
  const { ctx, previous, calls, values } = fixture();
  await ctx.gsyncReconcile(true);
  assert.equal(calls.length, 0);
  assert.equal(ctx.gsyncReconciledOnce, false);
  assert.equal(ctx.gsyncBusy, false);
  assert.equal(values.get('jeem_gsync_last'), previous);
});

test('a sync push references exactly the version selected in the dialog', async () => {
  const { ctx, calls, values } = fixture();
  ctx.answer = false;
  await ctx.gsyncReconcile(true);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].expected, 'new');
  assert.equal(JSON.parse(values.get('jeem_gsync_last')).cloudModified, 'uploaded');
  assert.equal(ctx.gsyncReconciledOnce, true);
});

test('a newer cloud payload appearing after confirmation never silently replaces the library', async () => {
  const { ctx, previous, values, toasts } = fixture();
  ctx.answer = true;
  await ctx.gsyncReconcile(true);
  assert.equal(values.get('devsize_favorites'), '[{"title":"North"}]');
  assert.equal(values.get('jeem_gsync_last'), previous);
  assert.equal(toasts.at(-1).level, 'error');
});

test('a stale background write pauses sync and keeps its last successful marker', async () => {
  const { ctx, api, previous, values, toasts } = fixture();
  api.gsyncPush = async (_data, version) => {
    assert.equal(version, 'old');
    return { success: false, conflict: true, error: 'Conflict' };
  };
  assert.equal(await ctx.gsyncPush(false), false);
  assert.equal(ctx.gsyncReconciledOnce, false);
  assert.equal(values.get('jeem_gsync_last'), previous);
  assert.equal(toasts.at(-1).level, 'error');
});

test('failed logout keeps sync metadata and the current account', async () => {
  const { ctx, previous, values, toasts } = fixture();
  await ctx.gsyncSignOut();
  assert.equal(values.get('jeem_gsync_last'), previous);
  assert.equal(ctx.gsyncState.loggedIn, true);
  assert.equal(ctx.gsyncBusy, false);
  assert.equal(toasts.at(-1).level, 'error');
});
