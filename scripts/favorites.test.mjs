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

test('Favorites recommendations send rich payload, retry after empty failures, and refresh cleanly', async () => {
  const recsSlice = app.slice(
    app.indexOf('  var favoritesRecsCached = null;'),
    app.indexOf('  const btnRefreshFavoritesRecs =')
  );

  function makeEl(tag = 'div') {
    const classes = new Set();
    const attrs = new Map();
    const listeners = new Map();
    return {
      tagName: tag.toUpperCase(),
      className: '',
      dataset: {},
      style: {},
      disabled: false,
      title: '',
      textContent: '',
      children: [],
      _innerHTML: '',
      get innerHTML() { return this._innerHTML; },
      set innerHTML(v) {
        this._innerHTML = v;
        this.children = v.includes('recs-skeleton-row') ? [{ className: 'recs-skeleton-row' }] : [];
      },
      classList: {
        add: (...c) => c.forEach(x => classes.add(x)),
        remove: (...c) => c.forEach(x => classes.delete(x)),
        toggle: (x, f) => { const on = f === undefined ? !classes.has(x) : !!f; on ? classes.add(x) : classes.delete(x); return on; },
        contains: x => classes.has(x),
      },
      setAttribute: (k, v) => attrs.set(k, String(v)),
      getAttribute: k => attrs.get(k) ?? null,
      addEventListener: (ev, fn) => listeners.set(ev, fn),
      trigger: (ev, e = { stopPropagation() {}, preventDefault() {} }) => listeners.get(ev)?.(e),
      append(...nodes) { nodes.forEach(n => this.appendChild(n)); },
      appendChild(node) { this.children.push(node); node.parentElement = this; return node; },
      remove() {
        if (this.parentElement) {
          this.parentElement.children = this.parentElement.children.filter(c => c !== this);
        }
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const match = (n) => {
          if (sel === '.track-row') return (n.className || '').split(/\s+/).includes('track-row');
          if (sel === '.track-row-actions') return (n.className || '').split(/\s+/).includes('track-row-actions');
          if (sel === '.recs-empty-state') return (n.className || '').split(/\s+/).includes('recs-empty-state');
          if (sel === '.btn-add-rec-to-pl') return (n.className || '').includes('btn-add-rec-to-pl');
          return false;
        };
        const out = [];
        const walk = (arr) => {
          for (const c of arr || []) {
            if (match(c)) out.push(c);
            if (c.children) walk(c.children);
          }
        };
        walk(this.children);
        return out;
      }
    };
  }

  const sec = makeEl('div');
  sec.classList.add('hidden');
  const listEl = makeEl('div');
  const refreshBtn = makeEl('button');
  const storage = new Map();
  const calls = [];
  let nextResponse = () => ({ success: false, tracks: [] });

  const state = {
    currentView: 'favorites',
    currentTrack: null,
    history: [{ id: 'hist1111111', artist: 'ashleytears', title: 'ветер' }],
    favorites: [
      { id: 'J8NTg-hjBcw', artist: 'numberfriday', title: '@отметьменя', platform: 'ytmusic', duration: 132 },
      { id: 'dz-99', resolvedYtId: 'u07NnZ-49NQ', artist: 'ONDA ANDAR', title: 'tin woodman', platform: 'ytmusic', duration: 150 },
      { id: 'Z3goUQfQF9c', artist: 'слезы ханой', title: 'город шалаф', platform: 'ytmusic', duration: 145 },
      { id: 'blocked1', artist: 'BlockedGuy', title: 'Nope', platform: 'ytmusic', duration: 120 },
    ]
  };

  const ctx = vm.runInNewContext(
    recsSlice + '\n({ loadFavoritesRecommendations, pickCollectionRecSeeds, filterCollectionRecCandidates, getCached: () => favoritesRecsCached, setFilter: value => { favFilter = value; } })',
    {
      state,
      favFilter: 'all',
      console,
      localStorage: { getItem: k => storage.get(k) ?? null, setItem: (k, v) => storage.set(k, String(v)) },
      JeemUI: { tr: (ru) => ru },
      t: s => s === 'Add to Liked Songs' ? 'Добавить в любимые' : s,
      document: {
        createElement: tag => makeEl(tag),
        getElementById: id => ({
          'favorites-recs-section': sec,
          'favorites-recs-list': listEl,
          'btn-refresh-favorites-recs': refreshBtn,
        }[id] || null)
      },
      getTrackCanonicalId: tr => tr ? `${tr.platform || 'ytmusic'}:${tr.resolvedYtId || tr.id}` : '',
      getTrackNormalizedKey: (a, ti) => `${String(a || '').split(/[,;&]/)[0].trim().toLowerCase()}::${String(ti || '').trim().toLowerCase()}`,
      isSameTrack: (a, b) => a && b && ((a.id && a.id === b.id) || (a.artist === b.artist && a.title === b.title)),
      isArtistBlocked: name => String(name || '').toLowerCase().includes('blockedguy'),
      isTrackBlocked: tr => tr && tr.id === 'blk_track',
      getBlockedArtists: () => ['BlockedGuy'],
      getBlockedTracks: () => [{ id: 'blk_track', artist: 'Other', title: 'Bad' }],
      getWaveAvoid: () => ({ ids: ['skip1'], keys: ['skip::song'], artists: [] }),
      getWaveSkips: () => [],
      detectUserMusicRegion: () => 'RU',
      waveKnownArtists: () => ['numberfriday', 'ONDA ANDAR'],
      waveLearnPayload: () => ({ artist: { numberfriday: 3 }, nowPlaying: { id: 'unrelated11' } }),
      getWaveAi: () => null,
      highlightPlayingRow: () => {},
      observeTitlesUnder: () => {},
      refreshOverflowFades: () => {},
      toggleFavoriteTrack: (tr) => { state.favorites.unshift(tr); },
      createTrackRow: (track) => {
        const row = makeEl('div');
        row.className = 'track-row';
        row._trackData = track;
        const actions = makeEl('div');
        actions.className = 'track-row-actions';
        row.appendChild(actions);
        return row;
      },
      fetch: async (url, opts) => {
        const body = JSON.parse(opts.body);
        calls.push({ url, body });
        const payload = nextResponse(body);
        return { ok: true, status: 200, json: async () => payload };
      }
    }
  );

  for (const filter of ['local', 'downloaded']) {
    ctx.setFilter(filter);
    await ctx.loadFavoritesRecommendations();
    assert.equal(calls.length, 0);
    assert.equal(sec.classList.contains('hidden'), true);
  }
  ctx.setFilter('all');

  // 1) Initial failure does NOT cache [] permanently and keeps section + retry fallback visible
  await ctx.loadFavoritesRecommendations(false);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, '/api/vibe');
  assert.equal(calls[0].body.noChart, true);
  assert.equal(calls[0].body.learn.nowPlaying, null);
  assert.ok(calls[0].body.seeds.some(s => s.id === 'u07NnZ-49NQ'), 'resolvedYtId should be used for seed id');
  assert.ok(!calls[0].body.seeds.some(s => s.artist === 'BlockedGuy'), 'blocked artist excluded from seeds');
  assert.equal(ctx.getCached(), null, 'empty failure must not be cached');
  assert.equal(sec.classList.contains('hidden'), false, 'section stays visible with retry state');
  assert.equal(listEl.querySelectorAll('.recs-empty-state').length, 1);

  // 2) Subsequent non-forced call automatically retries and filters out already-liked & blocked tracks
  nextResponse = () => ({
    success: true,
    tracks: [
      { id: 'J8NTg-hjBcw', artist: 'numberfriday', title: '@отметьменя', platform: 'ytmusic' }, // already liked
      { id: 'blk_track', artist: 'Other', title: 'Bad', platform: 'ytmusic' }, // blocked track
      { id: 'rec_1111111', artist: 'dabbackwood', title: 'назад в кресты', platform: 'ytmusic' },
      { id: 'rec_2222222', artist: 'zetnica', title: 'мальчики не плачут', platform: 'ytmusic' },
    ]
  });
  await ctx.loadFavoritesRecommendations(false);
  assert.equal(calls.length, 2);
  assert.equal(listEl.querySelectorAll('.track-row').length, 2);
  assert.equal(ctx.getCached().length, 2);

  // 3) Clicking '+' adds track to favorites, removes row, and refreshing avoids the previous batch
  const firstAddBtn = listEl.querySelectorAll('.btn-add-rec-to-pl')[0];
  assert.equal(firstAddBtn.title, 'Добавить в любимые');
  firstAddBtn.trigger('click');
  assert.equal(state.favorites[0].id, 'rec_1111111');
  assert.equal(listEl.querySelectorAll('.track-row').length, 1);

  nextResponse = (body) => {
    assert.ok(body.avoid.ids.includes('rec_2222222'), 'forceRefresh avoids currently displayed batch');
    return {
      success: true,
      tracks: [{ id: 'rec_3333333', artist: 'animegirl88', title: 'мои руки когти', platform: 'ytmusic' }]
    };
  };
  await ctx.loadFavoritesRecommendations(true);
  assert.equal(listEl.querySelectorAll('.track-row').length, 1);
  assert.equal(ctx.getCached()[0].id, 'rec_3333333');

  let resolve;
  nextResponse = () => new Promise(done => { resolve = done; });
  const loading = ctx.loadFavoritesRecommendations(true);
  ctx.setFilter('local');
  await ctx.loadFavoritesRecommendations();
  resolve({ success: true, tracks: [{ id: 'rec_4444444', artist: 'Late', title: 'Response' }] });
  await loading;
  assert.equal(sec.classList.contains('hidden'), true);
  assert.equal(refreshBtn.disabled, false);
});
