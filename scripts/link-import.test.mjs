import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
function snippet(start, end) {
  const a = source.indexOf(start);
  const b = source.indexOf(end, a + start.length);
  assert.ok(a > 0 && b > a);
  return source.slice(a, b);
}

const song = (n, title = 'Song ' + n) => ({ id: 'ym-' + n, artist: 'Artist', title, duration: 100, platform: 'ytmusic' });
const link = 'https://music.yandex.ru/playlists/lk.01234567-89ab-cdef-0123-456789abcdef?utm_source=test';

function setup() {
  const state = { playlists: [{ id: 'one', tracks: [] }], favorites: [] };
  const target = { value: 'one' };
  const alerts = [], errors = [], requests = [], writes = [];
  const env = {
    state, document: { getElementById: id => id === 'link-import-target' ? target : null },
    window: { dispatchEvent() {} }, Event, AbortController, navigator: { onLine: true },
    linkImportModal: { classList: { contains: () => true } }, btnConfirmLinkImport: { dataset: {} },
    currentLinkImportMode: 'link', currentLinkImportPlatform: 'yandex', activeLinkImport: null,
    linkImportUrl: { value: link }, linkImportError: {}, clearImportError() {}, closeModal() {},
    t: v => v, dismissImportSpinnerToast() {}, showImportSpinnerToast() {},
    showImportError: (_, err) => errors.push(err.code), showToast: message => alerts.push(message),
    fetch: (url, init) => new Promise(resolve => requests.push({ url, init, resolve })),
    matchSpotifyTracks: async tracks => tracks, stampAddedAt: t => ({...t, addedAt:123}),
    updateFavoritesBadge() {}, updateFavoriteIcon() {}, hydrateMissingPlaylistCovers() {}, renderPlaylistsList() {},
    localStorage: { setItem: (key, value) => writes.push([key, JSON.parse(value)]) },
  };
  const api = vm.runInNewContext([
    snippet('  function getTitleOnlyKey(', '  function getCoreTitleRoot('),
    snippet('  function buildImportDedupSet(', '  function batchInsertPlaylists('),
    snippet('  function classifyImportError(', '  function showImportError('),
    snippet('  function cancelPendingLinkImport(', '  async function handleGoogleLoginImport('),
    '({start:handleLinkImportAction, cancel:closeLinkImportModal})',
  ].join('\n'), env);
  const respond = (tracks, opts = {}, status = 200, idx = requests.length - 1) => {
    requests[idx].resolve({ ok:status === 200, status, json:async()=>({ success: status === 200, tracks, ...opts }) });
  };
  return { ...api, respond, env, requests, target, alerts, errors, writes, state };
}

test('A copied liked-playlist link imports once on Enter and merges only new Yandex ids', async () => {
  const h = setup();
  h.env.linkImportUrl.value = 'Мне нравится [' + link + '](' + link + ')';
  const first = h.start();
  await h.start();
  assert.equal(h.requests.length, 1);
  assert.equal(new URL(h.requests[0].url, 'http://localhost').searchParams.get('url'), link);
  h.respond([song(1), song(2), song(3, 'Song 2')]);
  await first;
  assert.equal(h.alerts.at(-1), 'Imported 3 tracks');
  const repeat = h.start();
  h.respond([song(1), song(2), song(3, 'Song 2')]);
  await repeat;
  assert.equal(h.alerts.at(-1), 'All tracks are already here');
  assert.equal(h.writes.length, 1);
  const refresh = h.start();
  h.respond([song(4), song(1, 'Changed title'), song(2)]);
  await refresh;
  assert.equal(h.alerts.at(-1), 'Imported 1 track');
  assert.deepEqual(Array.from(h.state.playlists[0].tracks, t => t.id), ['ym-1','ym-2','ym-3','ym-4']);
});

test('Legacy imports remain deduplicated and the selected destination survives a slow response', async () => {
  const h = setup();
  h.state.favorites.push({...song(7),id:'sp_12345678'});
  h.target.value = '__favorites__';
  const run = h.start();
  h.target.value = 'one';
  h.respond([song(7),song(8)], {total:3,skipped:1});
  await run;
  assert.equal(h.state.favorites.length, 2);
  assert.equal(h.state.playlists[0].tracks.length, 0);
  assert.deepEqual(h.alerts, ['Imported 1 track','Received 2 of 3 tracks']);
});

test('Cancel prevents a delayed response from writing into a later import or hiding its error', async () => {
  const h = setup();
  const stale = h.start();
  h.cancel();
  assert.equal(h.requests[0].init.signal.aborted, true);
  const fresh = h.start();
  h.respond([song(1)],{},200,0);
  await stale;
  assert.equal(h.env.btnConfirmLinkImport.disabled,true);
  h.respond([], {code:'empty_playlist'},422);
  await fresh;
  assert.deepEqual(h.errors,['empty_playlist']);
  assert.equal(h.writes.length,0);
  assert.equal(h.state.playlists[0].tracks.length,0);
  assert.equal(h.env.btnConfirmLinkImport.disabled,false);
});

test('Storage failure leaves the current playlist untouched', async () => {
  const h = setup();
  h.env.localStorage.setItem = () => { throw Error('Disk full'); };
  const run = h.start();
  h.respond([song(6)]);
  await run;
  assert.equal(h.state.playlists[0].tracks.length,0);
  assert.equal(h.errors.length,1);
  assert.equal(h.alerts.length,0);
});
