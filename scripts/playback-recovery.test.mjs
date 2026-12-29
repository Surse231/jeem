import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const app = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
function block(start, end) {
  const from = app.indexOf(start);
  const to = app.indexOf(end, from + start.length);
  assert.ok(from >= 0 && to > from, start);
  return app.slice(from, to);
}

const songs = () => ['First', 'Second', 'Third'].map((title, index) =>
  ({ id: 'ym-' + index, title, artist: 'Test', platform: 'ytmusic' }));

test('Pausing a lookup without an audio URL cancels it and resuming ignores an old seek target', async () => {
  const calls = [], requests = [];
  const state = { currentTrack: songs()[0], isLoadingTrack: true, loadToken: 1, _pendingResumeTime: 34 };
  const audio = { getAttribute: () => null, readyState: 1, currentTime: 0 };
  const ctx = { state, el: { nativeAudio: audio },
    pauseSmooth() { calls.push('pause'); state.isLoadingTrack = false; },
    playTrack() { calls.push('resolve'); state.loadToken++; return new Promise(done => requests.push(done)); },
    updatePlayPauseButton() {}
  };
  vm.runInNewContext(block('  function togglePlayPause()', "  window.addEventListener('keydown'"), ctx);
  ctx.togglePlayPause();
  assert.deepEqual(calls, ['pause']);
  ctx.togglePlayPause();
  assert.deepEqual(calls, ['pause', 'resolve']);
  state.loadToken++;
  audio.getAttribute = () => 'another song';
  requests.shift()();
  await Promise.resolve();
  assert.equal(audio.currentTime, 0);
});

test('Old sources are detached, including active HLS, before a different stream is resolved', () => {
  const calls = [];
  const audio = {
    src: 'previous',
    getAttribute() { return this.src; },
    removeAttribute() { this.src = ''; },
    pause() { calls.push('pause'); },
    load() { calls.push('reset'); }
  };
  const ctx = { el: { nativeAudio: audio }, hlsInstance: { destroy: () => calls.push('hls') } };
  vm.runInNewContext(block('  function detachPlaybackSource()', '  function pauseSmooth()'), ctx);
  ctx.detachPlaybackSource();
  ctx.detachPlaybackSource();
  assert.deepEqual(calls, ['hls', 'pause', 'reset']);
  assert.equal(audio.src, '');
  assert.equal(ctx.hlsInstance, null);
});

test('A failed track stays in its queue and can only advance the current request within bounds', () => {
  const jobs = [], moves = [];
  const queue = songs();
  const state = { queue, queueIndex: 1, currentTrack: queue[1], loadToken: 1 };
  const ctx = {
    state, getActiveHomeMix: () => null, isSameTrack: (a, b) => a === b,
    setTimeout: job => jobs.push(job), playNext: opts => moves.push(opts.naturalEnding)
  };
  vm.runInNewContext(block('    function skipFailedQueueTrack(', '    function stopFailedStream('), ctx);
  const attempt = (index, mutate = () => {}) => {
    state.queueIndex = index;
    state.currentTrack = queue[index];
    state.consecutivePlayFailures = 0;
    ctx.skipFailedQueueTrack(state.loadToken);
    mutate();
    jobs.splice(0).forEach(fn => fn());
  };
  attempt(1);
  assert.deepEqual(moves, [true]);
  attempt(2);
  attempt(1, () => { state.loadToken++; });
  attempt(1, () => { state.currentTrack = queue[0]; });
  state.consecutivePlayFailures = 2;
  ctx.skipFailedQueueTrack(state.loadToken);
  assert.equal(jobs.length, 0);
  assert.deepEqual(moves, [true]);
  assert.deepEqual(queue, songs());
});

test('A recovered recording is eligible again without clearing unrelated failures', () => {
  const track = { ...songs()[1], _gaveUp: true, _unavailNotice: true };
  let saved = JSON.stringify({ ids: [track.id, 'other'], keys: ['test::second', 'test::other'] });
  const ctx = {
    localStorage: { getItem: () => saved, setItem: (_, v) => { saved = v; } },
    isStaticTikTokTrack: () => false, getTrackNormalizedKey: () => 'test::second',
  };
  vm.runInNewContext(block('  const FAILED_TRACKS_KEY = ', '  function recordFailedTrack('), ctx);
  assert.equal(ctx.isTrackFailedOrUnavailable(track), true);
  ctx.clearPlaybackFailure(track);
  assert.equal(ctx.isTrackFailedOrUnavailable(track), false);
  assert.deepEqual(JSON.parse(saved), { ids: ['other'], keys: ['test::other'] });
});

function autoplayTest() {
  const waiting = [], played = [];
  const queue = songs();
  const state = { queue, currentTrack: queue[2], queueIndex: 2, loadToken: 10 };
  const ctx = {
    state, syncState: {}, window: {}, AbortSignal, setTimeout() {},
    autoplayEnabled: () => true, prepareAutoplay: () => state._autoplayPromise = new Promise(done => waiting.push(done)),
    getActiveHomeMix: () => null, getTrackCanonicalId: track => track.id, isTrackBlocked: () => false,
    isArtistBlocked: () => false, recordPlayedIndex() {}, prefetchUpcomingQueueStreams() {},
    playTrack: track => played.push(track), showToast() {}, updateQueueBadge() {},
    fetch: () => new Promise(done => waiting.push(data => done({ json: async () => data }))),
  };
  vm.runInNewContext(block('  async function ensureAutoplayBuffer()', '  function prepareAutoplay()') +
    block('  async function startAutoplay()', '  function playPrev()'), ctx);
  const replace = () => {
    state.queue = songs().slice(0, 2);
    state.queueIndex = 0;
    state.currentTrack = state.queue[0];
    state.loadToken++;
  };
  return {state, ctx, waiting, played, replace};
}

test('Delayed autoplay and shuffle do not hijack a new selection', async () => {
  for (const shuffle of [false, true]) {
    const { state, ctx, waiting, played, replace } = autoplayTest();
    state.isShuffle = shuffle;
    if (shuffle) ctx.shuffleProvider = { fn: () => new Promise(done => waiting.push(done)) };
    const next = ctx.playNext();
    replace();
    waiting.shift()(shuffle ? state.queue[1] : [{ title: 'Late', id: 'late' }]);
    await next;
    assert.deepEqual(played, []);
    assert.deepEqual(state.queue, songs().slice(0, 2));
    assert.equal(state.queueIndex, 0);
  }
});

test('Autoplay buffer belongs to the queue that requested it', async () => {
  const { state, ctx, waiting, replace } = autoplayTest();
  const old = ctx.ensureAutoplayBuffer();
  replace();
  const fresh = ctx.ensureAutoplayBuffer();
  assert.equal(waiting.length, 2);
  const result = id => ({ success: true, tracks: [{ title: id, id, artist: 'Group' }] });
  waiting.shift()(result('stale'));
  await old;
  assert.equal(state.queue.length, 2);
  assert.equal(state._autoplayBuffering, state.queue);
  waiting.shift()(result('fresh'));
  await fresh;
  assert.equal(state.queue.at(-1).id, 'fresh');
  assert.equal(state._autoplayBuffering, null);
});

test('A paused or superseded request cannot start a recommendation', async () => {
  for (const cancel of [null, {}]) {
    const { ctx, state, played, waiting } = autoplayTest();
    const next = ctx.playNext();
    assert.equal(waiting.length, 1);
    state.nextRequest = cancel;
    waiting.shift()([{ id: 'late', title: 'Late' }]);
    await next;
    assert.deepEqual(played, []);
    assert.deepEqual(state.queue, songs());
  }
});

test('Autoplay keeps radio and home mixes separate and tags suggestions only in the queue', async () => {
  const { ctx, state, waiting } = autoplayTest();
  state.isRadioQueue = true;
  await ctx.ensureAutoplayBuffer();
  state.isRadioQueue = false;
  ctx.getActiveHomeMix = () => ({ tracks: state.queue });
  await ctx.ensureAutoplayBuffer();
  assert.equal(waiting.length, 0);
  ctx.getActiveHomeMix = () => null;
  const item = { id: 'auto', title: 'Suggested', artist: 'Artist' };
  const next = ctx.startAutoplay();
  waiting.shift()([item]);
  assert.equal(await next, true);
  assert.equal(state.isRadioQueue, false);
  assert.equal(state.queue.at(-1)._isAutoplay, true);
  assert.equal(item._isAutoplay, undefined);
});

test('Switching autoplay off preserves manual songs and rejects an earlier response after re-enabling', async () => {
  const { ctx, state, waiting } = autoplayTest();
  let enabled = true;
  Object.assign(ctx, {
    setAdv(key, value) { enabled = value; },
    autoplayEnabled: () => enabled,
    removeQueueTracks(indices) { state.queue = state.queue.filter((_, i) => !indices.includes(i)); },
    renderSidebarLibraryFeed() {}
  });
  vm.runInNewContext(block('  function setQueueAutoplay(', '  function autoplayArtistList('), ctx);
  state.queue.push({ id: 'manual' }, { id: 'automatic', _isAutoplay: true });
  ctx.setQueueAutoplay(false);
  assert.equal(state.queue.at(-1).id, 'manual');
  ctx.setQueueAutoplay(true);
  const old = waiting.shift();
  ctx.setQueueAutoplay(false);
  ctx.setQueueAutoplay(true);
  old({ success: true, tracks: [{ id: 'late', title: 'Late' }] });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(state.queue.at(-1).id, 'manual');
  assert.equal(state._autoplayBuffering, state.queue);
  waiting.shift()({ success: true, tracks: [{ id: 'new', title: 'New' }] });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(state.queue.at(-1).id, 'new');
});

test('Previous follows the exact occurrence and skips removed entries without growing the queue', () => {
  const [a, b, c] = songs();
  const played = [];
  const state = {
    queue: [a, b, a, c], queueIndex: 3, queueHistory: [0, 1, 2, 3],
    playHistory: [a, b, a], currentTrack: c
  };
  const ctx = {
    state, syncState: {}, el: { nativeAudio: { currentTime: 0 } },
    getActiveHomeMix: () => null, getTrackCanonicalId: t => t.id,
    playTrack: t => played.push(t.id)
  };
  vm.runInNewContext(block('  function playPrev()', "    el.nativeAudio.addEventListener('volumechange'") + '}', ctx);
  ctx.playPrev();
  assert.equal(state.queueIndex, 2);
  state.queue.splice(1, 1);
  state.queueIndex = 1;
  state.queueHistory = [0, 1];
  ctx.playPrev();
  assert.equal(state.queueIndex, 0);
  assert.deepEqual(played, [a.id, a.id]);
  assert.equal(state.queue.length, 3);
});

test('Remembering a recording leaves alternate pins and explicitly selected videos intact', () => {
  const track = songs()[0];
  const pins = [
    { ...track }, { ...track, id: 'ym-99' }, { ...track, platform: 'local' },
    { ...track, url: 'https://www.youtube.com/watch?v=ccccccccccc' }
  ];
  const stored = new Map();
  const ctx = {
    state: { playlists: [], favorites: [], history: [] },
    safeJson: () => pins, CATALOG_ID_PREFIX_RE: /^ym-/, isStaticTikTokTrack: () => false,
    isRealYoutubeVideoId: () => true, isDirectStreamTrackUrl: url => !!url,
    localStorage: { setItem: (key, value) => stored.set(key, value) }
  };
  vm.runInNewContext(block('  function rememberRecording(', '  async function playTrack('), ctx);
  ctx.rememberRecording(track, 'aaaaaaaaaaa');
  const saved = JSON.parse(stored.get('jeem_sidebar_pinned_tracks'));
  assert.equal(saved[0].resolvedYtId, 'aaaaaaaaaaa');
  assert.equal(saved.slice(1).some(item => item.resolvedYtId), false);
  assert.equal(saved[3].url, 'https://www.youtube.com/watch?v=ccccccccccc');
});
