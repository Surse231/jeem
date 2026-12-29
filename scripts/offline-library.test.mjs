import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const app = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');

function fixture() {
  const start = app.indexOf('  let favFilter = ');
  const end = app.indexOf('\n  refreshOfflineIds();', start);
  assert.ok(start > 0 && end > start);
  const pending = [];
  const env = {
    state: { serverPort: 1111, favorites: [] },
    cleanTrackId: id => String(id).replace(/[^a-zA-Z0-9_-]/g, '_'),
    isStaticTikTokTrack: () => false,
    fetch: () => new Promise(resolve => pending.push(resolve)),
  };
  const api = vm.runInNewContext(app.slice(start, end) + '\n({refreshOfflineIds, getOfflineCacheKey})', env);
  const respond = (tracks, index = 0, success = true) => pending.splice(index, 1)[0]({
    ok: success,
    json: async () => ({ success, tracks }),
  });
  return { ...api, respond };
}

const base = { artist: 'Anna', title: 'One', duration: 146, platform: 'ytmusic' };
const cached = { ...base, id: 'dz-314', cleanId: 'aaaaaaaaaaa' };

test('Offline aliases always select the actual file, including after catalog resolution', async () => {
  const { refreshOfflineIds, getOfflineCacheKey, respond } = fixture();
  const request = refreshOfflineIds();
  respond([cached]);
  await request;
  assert.equal(getOfflineCacheKey({ ...base, id: cached.id }), cached.cleanId);
  assert.equal(getOfflineCacheKey({ ...base, id: 'dz-222', resolvedYtId: cached.cleanId }), cached.cleanId);
  assert.equal(getOfflineCacheKey({ ...base, id: 'other' }), cached.cleanId);
  assert.equal(getOfflineCacheKey({ ...base, id: 'other', duration: 239 }), null);
  assert.equal(getOfflineCacheKey({ ...base, artist: 'Ann' }), null);
  assert.equal(getOfflineCacheKey({ ...base, isPodcast: true }), null);
  assert.equal(getOfflineCacheKey({ ...base, platform: 'local' }), null);
});

test('Offline matching never guesses among ambiguous recordings or unknown artists', async () => {
  const { refreshOfflineIds, getOfflineCacheKey, respond } = fixture();
  const request = refreshOfflineIds();
  respond([cached, { ...cached, id: 'second', cleanId: 'bbbbbbbbbbb' },
    { ...cached, artist: 'Unknown artist', cleanId: 'ccccccccccc', id: 'unknown' }]);
  await request;
  assert.equal(getOfflineCacheKey({ ...base, id: 'new' }), null);
  assert.equal(getOfflineCacheKey({ ...base, artist: 'Unknown artist' }), null);
  assert.equal(getOfflineCacheKey({ id: 'second' }), 'bbbbbbbbbbb');
});

test('Offline refresh ignores outdated responses and preserves the last successful snapshot on error', async () => {
  const { refreshOfflineIds, getOfflineCacheKey, respond } = fixture();
  const outdated = refreshOfflineIds();
  const current = refreshOfflineIds();
  respond([cached], 1);
  await current;
  respond([]);
  await outdated;
  assert.equal(getOfflineCacheKey({ id: cached.id }), cached.cleanId);
  const failure = refreshOfflineIds();
  respond([], 0, false);
  await failure;
  assert.equal(getOfflineCacheKey({ id: cached.id }), cached.cleanId);
  const cleared = refreshOfflineIds();
  respond([]);
  await cleared;
  assert.equal(getOfflineCacheKey({ ...cached, isCached: true }), null);
});
