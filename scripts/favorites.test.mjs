import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = name => readFileSync(new URL('../web/src/renderer/' + name, import.meta.url), 'utf8');
const app = source('app.js');
const sort = source('track-sort.js');
const helpers = app.slice(app.indexOf('  const TRACK_SORT_KEYS'), app.indexOf('  function stampAddedAt'));
const library = [{id:'a',addedAt:10}, {id:'b',addedAt:30}, {id:'c',addedAt:10}, {id:'d',addedAt:20}];

function fixture(pins = []) {
  const storage = new Map();
  const api = vm.runInNewContext(sort + '\n' + helpers + '\n({ sortTracksFor, setTrackSortMode, getTrackSortMode })', {
    localStorage: { getItem:key => storage.get(key), setItem:(key,v) => storage.set(key,v) },
    getTrackCanonicalId:track => track.id,
    safeJson:() => ({ favorites:pins })
  });
  return mode => {
    api.setTrackSortMode('favorites',mode);
    assert.equal(api.getTrackSortMode('favorites'),mode);
    assert.equal(api.getTrackSortMode('playlist'),'manual');
    return api.sortTracksFor('favorites',library).map(t => t.id).join('');
  };
}

test('Changing order preserves the library and is stable for equal dates', () => {
  const ids = fixture();
  assert.equal(ids('added-desc'),'bdac');
  assert.equal(ids('added-asc'),'acdb');
  assert.equal(ids('manual-reverse'),'dcba');
  assert.equal(ids('manual'),'abcd');
  assert.equal(library.map(t => t.id).join(''),'abcd');
});

test('Pinned favorites stay first in all four sort modes', () => {
  const ids = fixture(['a','c']);
  assert.equal(ids('added-desc'),'cabd');
  assert.equal(ids('added-asc'),'cadb');
  assert.equal(ids('manual-reverse'),'cadb');
  assert.equal(ids('manual'),'cabd');
});
