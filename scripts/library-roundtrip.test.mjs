import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
function block(start, end) {
  const from = source.indexOf(start);
  const to = source.indexOf(end, from + start.length);
  assert.ok(from >= 0 && to > from, start);
  return source.slice(from, to);
}

function library(items = {}) {
  const writes = [];
  const store = new Map(Object.entries(items).map(([k,v]) => [k, JSON.stringify(v)]));
  const state = { serverPort: 41234, playlists: [] };
  const ctx = {
    state, URL, window: {}, writes,
    localStorage: {
      getItem: k => store.get(k) ?? null,
      setItem: (k, v) => { writes.push(k); store.set(k,v); },
      removeItem: k => store.delete(k),
    },
    safeJson: (k, def) => store.has(k) ? JSON.parse(store.get(k)) : def,
    safeArray: k => Array.isArray(items[k]) ? items[k] : [],
    localLibraryTracks: () => state.localTracks,
    stampAddedAt: track => ({ ...track, addedAt: Date.now() }),
    renderPlaylistsList() {},
    openPlaylistDetail(id) { state.open = id; },
  };
  const api = vm.runInNewContext([
    block('function jeemFallbackSafeImageUrl(', 'function jeemFallbackSafeCssUrl('),
    block('  const legacyLocalKeys =', '  Object.assign(state, {'),
    block('  function playlistRecord(', '  var playlistRecsCache'),
    block('  function formatTrackForExport(', '  async function exportPlaylistsAsJson('),
    block('  function parseJsonPlaylists(', '  function triggerJsonPlaylistImport('),
    'state.localTracks = initialLocalTracks;',
    '({ localPlaybackSource, playlistRecord, appendPlaylists, parseJsonPlaylists, formatTrackForExport })',
  ].join('\n'), ctx);
  return { ...api, state, store, writes };
}

test('Library migration merges older lists once and respects removed paths and case', () => {
  const old = {id:'local_1234567890abcdef', path:'D:/Music/Foo.wav', title:'Foo'};
  const api = library({
    jeem_local_tracks: [], devsize_local_tracks: [old],
    jeem_local_files: [{id:'b', path:'d:\\music\\FOO.wav'}, {id:'c'}],
    devsize_local_files: [{id:'d', path:'D:/Other.wav'}], jeem_removed_local_paths: ['D:/Other.wav'],
  });
  assert.deepEqual(Array.from(api.state.localTracks, t => t.id), [old.id, 'c']);
  assert.deepEqual(api.writes, ['jeem_local_tracks']);
  assert.equal(api.store.has('devsize_local_files'), false);
  assert.equal(api.state.localTracks[0].title, 'Foo');
});

test('Playback selects a file grant, an imported copy, or an offline item consistently', () => {
  const {localPlaybackSource: src} = library();
  const id = 'local_1234567890abcdef';
  assert.equal(src({id, isCached:true}), '/__file/1234567890abcdef');
  assert.equal(src({id, url:'http://127.0.0.1:12123/__file/1234567890abcdef.wav?t=expired'}), '/__file/1234567890abcdef.wav');
  assert.equal(src({id:'local_1234567890ab', isCached:true}), 'http://127.0.0.1:41234/api/library-file?id=local_1234567890ab');
  assert.equal(src({id:'abc', isCached:true}), 'http://127.0.0.1:41234/api/local-track?id=abc');
});

test('Playlist round trip keeps metadata, order and local IDs without exporting machine paths', () => {
  const local = {id:'local_1234567890abcdef', platform:'local', path:'D:/Music/song.wav', title:'Song', url:'/__file/1234567890abcdef.wav?t=expired', addedAt:1234};
  const other = {id:'test_123', platform:'ytmusic', artist:'Band', title:'No URL', duration:123, addedAt:4567};
  const api = library({jeem_local_tracks:[local]});
  const raw = JSON.stringify({playlists:[{name:'Mix', description:'Live',tracks:[local,other].map(api.formatTrackForExport)}, {name:'Empty',tracks:[]}]});
  assert.doesNotMatch(raw, /Music\/song|__file|expired/);
  const parsed = api.parseJsonPlaylists(raw);
  api.appendPlaylists(parsed.map(p => api.playlistRecord(p.name, p.tracks, p.cover, p.description)));
  assert.deepEqual(api.writes, ['devsize_playlists']);
  const [mix, empty] = JSON.parse(api.store.get('devsize_playlists'));
  assert.equal(mix.description,'Live');
  assert.deepEqual(mix.tracks.map(t => t.id), [local.id, other.id]);
  assert.deepEqual(mix.tracks.map(t => t.addedAt), [1234,4567]);
  assert.equal(mix.tracks[0].path, local.path);
  assert.equal(api.state.open,empty.id);
  assert.equal(api.parseJsonPlaylists('invalid').length,0);
  assert.equal(api.parseJsonPlaylists('[null,{"title":"Title","durationMs":63000}]')[0].tracks[0].duration,63);
});

test('Bulk likes keep title endings, variants, distinct local files and input order', () => {
  const api = vm.runInNewContext([
    block('  function getTitleOnlyKey(', '  function getCoreTitleRoot('),
    block('  function getTrackCanonicalId(', '  function getTrackTrims('),
    block('  function missingTracks(', '  function getLocalTracksArray('),
    '({ missingTracks, isSameTrack, getTrackNormalizedKey })',
  ].join('\n'), { state: {}, isStaticTikTokTrack: () => false });
  const a = { id:'a', platform:'yt', artist:'Daft Punk', title:'Night Shift 1', duration:120 };
  const b = { ...a, id:'b', title:'Night Shift 2' };
  const c = { ...a, id:'c', title:'Night Shift 1 [Live]' };
  const d = { ...a, id:'d', title:'Night Shift 1 ft. Guest' };
  const e = { ...a, id:'e', title:'Night Shift 1 (feat. Guest)' };
  const f = { ...a, id:'f', title:'Night Shift 1 [Official Audio]' };
  const g = { ...a, id:'g', platform:'local' };
  assert.equal(api.getTrackNormalizedKey(a.artist, a.title), 'daft punk::night shift 1');
  assert.deepEqual(api.missingTracks([a], [b,c,d,e,f,g,{ ...g,id:'h' },b]).map(x=>x.id), ['b','c','g','h']);
  assert.equal(api.isSameTrack(a, { ...a, id:'j', duration:200 }), false);
});

test('Bulk removal identifies individual playlist entries and repeated queue positions', () => {
  const state = { currentView:'playlist-detail' };
  const api = vm.runInNewContext([
    block('  function getTrackSelectionKey(', '  function missingTracks('),
    '({ bulkTrackKey })',
  ].join('\n'), { state, window:{}, getTrackCanonicalId: t => t.platform + ':' + t.id });
  const song = { id:'a', platform:'yt' };
  const playlist = library().playlistRecord('Twins', [song, song]);
  const [first, second] = playlist.tracks;
  assert.notEqual(api.bulkTrackKey(first, 0), api.bulkTrackKey(second, 1));
  assert.equal(api.bulkTrackKey(second, 1), api.bulkTrackKey(second, 0));
  state.currentView = 'queue';
  assert.notEqual(api.bulkTrackKey(song, 0), api.bulkTrackKey(song, 1));
  state.currentView = 'local';
  assert.notEqual(api.bulkTrackKey(song, 0), api.bulkTrackKey({ ...song, platform:'other' }, 0));
});

test('Playlist identifiers are repaired once while preserving all playlists and the first pin target', () => {
  let data = [{id:7}, {id:'7'}, {id:''}, {}, {id:'ok'}].map(p => ({...p, name:'Name', tracks:[]}));
  let writes = 0, count = 0;
  const ctx = {
    window:{}, crypto:{ randomUUID:() => String(++count) },
    safeJson: () => structuredClone(data),
    localStorage: { getItem:()=>'saved', setItem(k,v) { writes++; data = JSON.parse(v); } },
  };
  const safeArray = vm.runInNewContext(block('  function safeArray(', '  const trackMapCache =') + '\nsafeArray', ctx);
  const lists = safeArray('devsize_playlists');
  assert.equal(lists.length, 5);
  assert.equal(lists[0].id, '7');
  assert.equal(lists[4].id, 'ok');
  assert.equal(new Set(lists.map(p=>p.id)).size, 5);
  assert.deepEqual(safeArray('devsize_playlists'), lists);
  assert.equal(writes, 1);
});
