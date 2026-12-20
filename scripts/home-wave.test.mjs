import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/home-wave.js', import.meta.url), 'utf8');
const track = (id, artist = 'Artist') => ({id, title:id, artist});
const settle = () => new Promise(resolve => setImmediate(resolve));

function fixture({pool = [], personal = [], fetchTracks = () => []} = {}) {
  const clicks = new Map(), events = new Map(), documentEvents = new Map(), timers = new Map();
  const plays = [], requests = [], toasts = [];
  const state = {favorites:[], history:[], currentTrack:null, vibeTracks:personal, playbackToken:0};
  let active, timestamp = new Date(2026,11,13,4,59,59,900).getTime();
  const root = {querySelector: () => null, addEventListener: (event, fn) => clicks.set(event,fn)};
  const document = {
    getElementById: () => root,
    documentElement: {classList: {contains: () => false}},
    body: {classList: {contains: () => false}},
    addEventListener: (event, fn) => { if (event !== 'pointerdown') documentEvents.set(event,fn); },
  };
  const window = {
    addEventListener: (event, fn) => events.set(event,fn),
    __jeemHomeBridge: {
      getState: () => state, getActiveMix: () => active, getMixPool: () => pool,
      getTrendingCached: () => [], getKnownTrackKeys: () => [], getKnownArtists: () => [],
      artistKey: artist => artist?.toLowerCase(), trackKey: song => song.artist + '::' + song.title,
      allowed: () => true, mixQueueChanged() {}, showToast: message => toasts.push(message),
      fetchWaveTracks: (limit, options) => {
        requests.push(options);
        return fetchTracks(options);
      },
      playHomeMix(session, cursor) {
        active = session;
        session.cursor = cursor;
        session.waiting = false;
        state.currentTrack = session.tracks[cursor];
        state.history.unshift(state.currentTrack);
        state.playbackToken++;
        plays.push(state.currentTrack.id);
        window.JeemHomeWave.onMixPlayback(session);
      },
    },
  };
  const context = {
    window, document, AbortSignal, matchMedia: () => ({matches:false}), localStorage: {getItem: () => 'ru'},
    Date: class extends Date { constructor(value = timestamp) { super(value); } },
    setTimeout(fn, delay) { timers.set(fn,delay); return fn; },
    clearTimeout(fn) { timers.delete(fn); },
  };
  vm.runInNewContext(source,context);
  return {
    plays, requests, toasts, timers, state, active: () => active,
    clearActive() { active = null; },
    click(index) {
      const button = {dataset:{act:'mix', i:String(index)}, closest() { return this; }};
      clicks.get('click')({target:button});
    },
    next: () => window.JeemHomeWave.advanceMix(active,true),
    online: () => events.get('online')(),
    setTime(hour, minute = 0) { timestamp = new Date(2026,11,13,hour,minute).getTime(); },
    focus: () => events.get('focus')(),
    show() { document.hidden = false; documentEvents.get('visibilitychange')(); },
    canCrossfade: () => window.JeemHomeWave.hasMixNext(active),
  };
}

test('Returning to any of the 3 mixes keeps its queue and advances to the next track', async () => {
  const personal = Array.from({length:10}, (_,i) => track('personal-' + i, 'Known'));
  const discoveries = Array.from({length:10}, (_,i) => track('discovery-' + i, 'New'));
  const app = fixture({personal, pool:discoveries});
  // Card 0 ("Для тебя"): 0 -> 1
  app.click(0);
  const firstMix = app.active(), firstQueue = firstMix.tracks;
  assert.equal(firstMix.cursor,0);
  app.click(0);
  assert.equal(firstMix.cursor,1);
  // Switch to Card 1 ("Открытия"): 0
  app.click(1);
  const discovery = app.active();
  assert.equal(discovery.cursor,0);
  // Return to Card 0: same queue, NEXT track (cursor 2)
  app.click(0);
  assert.equal(app.active().tracks,firstQueue);
  assert.equal(app.active().cursor,2);
  // Return to Card 1: same queue, NEXT track (cursor 1)
  app.click(1);
  assert.equal(app.active(),discovery);
  assert.equal(discovery.cursor,1);
  // Card 2 (time-of-day mix): 0 -> switch to external track -> return -> cursor 1
  app.click(2);
  const todMix = app.active();
  assert.equal(todMix.cursor,0);
  app.clearActive();
  app.click(2);
  assert.equal(app.active(),todMix);
  assert.equal(todMix.cursor,1);
  // External track -> return to Card 0 -> cursor 3
  app.clearActive();
  app.click(0);
  assert.equal(app.active(),firstMix);
  assert.equal(firstMix.cursor,3);
  await settle();
});

test('Switching from Mix 0 to Mix 1 does not play Mix 0 next track and avoids overlap across mixes', async () => {
  const personal = Array.from({length:6}, (_,i) => track('personal-' + i, 'Personal'));
  const discoveries = Array.from({length:6}, (_,i) => track('discovery-' + i, 'Discovery'));
  const app = fixture({personal, pool:discoveries});
  app.click(0);
  const mix0Track0 = app.state.currentTrack;
  const mix0Next = app.active().tracks[1];
  assert.equal(mix0Track0.id, 'personal-0');
  // Switch to Mix 1: must NOT play mix0Next (personal-1), must pick a distinct discovery track
  app.click(1);
  const mix1Track0 = app.state.currentTrack;
  assert.notEqual(mix1Track0.id, mix0Next.id);
  assert.equal(mix1Track0.id, 'discovery-0');
  // Return to Mix 0: plays Mix 0's next track (personal-1), distinct from mix1Track0
  app.click(0);
  assert.equal(app.state.currentTrack.id, mix0Next.id);
  await settle();
});

test('Returning to a mix at its last track triggers refill and plays the newly appended track', async () => {
  let refillCount = 0;
  const app = fixture({
    pool:[track('N1')],
    fetchTracks: () => (++refillCount === 1 ? [] : [track('N2')]),
  });
  app.click(2);
  await settle();
  const night = app.active();
  assert.deepEqual(app.plays,['N1']);
  app.clearActive();
  app.click(2);
  await settle();
  assert.equal(app.active(),night);
  assert.deepEqual(app.plays,['N1','N2']);
  assert.equal(night.cursor,1);
});

test('Night refills at the tail with unseen tracks and waits on one in-flight request', async () => {
  let resolve;
  const app = fixture({pool:[track('A'),track('B')], fetchTracks: () => new Promise(done => { resolve = done; })});
  app.click(2);
  await settle();
  assert.equal(app.requests.length,1);
  app.click(2);
  const pending = app.next();
  app.click(2);
  assert.deepEqual(app.plays,['A','B']);
  const alternate = {...track('A'),id:'A-reupload'};
  resolve([track('A'),track('B'),alternate,track('C'),track('D')]);
  await pending;
  assert.deepEqual(app.plays,['A','B','C']);
  assert.ok(app.requests[0].extraAvoid.ids.includes('A'));
  assert.ok(app.requests[0].extraAvoid.keys.includes('Artist::B'));
});

test('A refill that completes after switching appends without taking over playback', async () => {
  let resolveNight;
  const personal = Array.from({length:10}, (_,i) => track('personal-' + i));
  const app = fixture({personal:[personal[0]], pool:[track('A')], fetchTracks: opts => opts.settings.activity
    ? new Promise(done => { resolveNight = done; }) : personal.slice(1)});
  app.click(2);
  const night = app.active();
  app.click(2);
  app.click(2);
  app.click(0);
  await settle();
  const active = app.active();
  resolveNight([track('B')]);
  await settle();
  assert.equal(app.active(),active);
  assert.equal(active.index,0);
  assert.ok(night.tracks.some(song => song.id === 'B'));
});

test('An exhausted queue stays put and retries when the network returns', async () => {
  let online = false;
  const app = fixture({pool:[track('A')], fetchTracks: () => online ? [track('A'),track('B')] : []});
  app.click(2);
  await app.next();
  assert.deepEqual(app.plays,['A']);
  assert.equal(app.toasts.length,1);
  online = true;
  app.online();
  await settle();
  assert.deepEqual(app.plays,['A','B']);
});

test('The 05:00 boundary prepares Morning and leaves Night playing until the end', async () => {
  const app = fixture({pool:[track('Night')], fetchTracks: opts => opts.settings.activity === 'morning' ? [track('Morning')] : []});
  assert.ok(Array.from(app.timers.values()).includes(100));
  app.click(2);
  await settle();
  app.setTime(5);
  app.show();
  await settle();
  assert.deepEqual(app.plays,['Night']);
  assert.equal(app.canCrossfade(),false);
  assert.equal(app.requests.at(-1).settings.activity,'morning');
  await app.next();
  assert.deepEqual(app.plays,['Night','Morning']);
  assert.equal(app.active().period,'morning');
  app.focus();
});

test('Visualizer reacts across the intro with line attraction, no cursor glow, smooth decay, and respects Jeem motion settings', () => {
  const introListeners = new Map();
  let rafQueue = [];
  let intersectionCb, resizeCb;
  const htmlClasses = new Set();
  const bodyClasses = new Set(['home-wave']);
  const storage = new Map([['jeem_ui_lang', 'ru'], ['jeem_adv_reduce_motion', 'false']]);

  let framePoints = [];
  let auraFills = 0;
  const ctx = {
    clearRect() { framePoints = []; auraFills = 0; },
    createLinearGradient: () => ({ addColorStop() {} }),
    createRadialGradient: () => ({ addColorStop() {} }),
    beginPath() {},
    moveTo(x, y) { framePoints.push([x, y]); },
    lineTo(x, y) { framePoints.push([x, y]); },
    stroke() {},
    fillRect() { auraFills++; },
    save() {},
    restore() {},
  };
  const intro = {
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 1000, height: 240, right: 1000, bottom: 240 }),
    addEventListener: (name, fn) => introListeners.set(name, fn),
    removeEventListener: (name) => introListeners.delete(name),
  };
  const canvas = {
    parentElement: intro,
    clientWidth: 640,
    clientHeight: 240,
    width: 0,
    height: 0,
    getContext: () => ctx,
    getBoundingClientRect: () => ({ left: 360, top: 0, width: 640, height: 240, right: 1000, bottom: 240 }),
  };
  const sectionStub = () => ({
    hidden: false,
    style: {},
    innerHTML: '',
    childElementCount: 0,
    contains: () => false,
    replaceChildren() { this.innerHTML = ''; },
    querySelector: () => null,
    querySelectorAll: () => [],
  });
  const nodes = {
    canvas,
    '#hw-greeting': { textContent: '' },
    '#hw-start': { textContent: '', innerHTML: '', disabled: false },
    '#hw-summary': { textContent: '', title: '' },
    '#hw-onboard': sectionStub(),
    '#hw-mixes': sectionStub(),
    '#hw-recent': sectionStub(),
    '#hw-releases': sectionStub(),
    '#hw-similar': sectionStub(),
    '#hw-artists': sectionStub(),
    '#hw-playlists': sectionStub(),
    '#hw-trending': sectionStub(),
  };
  const root = {
    childElementCount: 0,
    setAttribute() {},
    set innerHTML(_) { this.childElementCount = 1; },
    querySelector: s => nodes[s] || null,
    querySelectorAll: () => [],
    addEventListener() {},
  };
  const document = {
    hidden: false,
    getElementById: id => id === 'native-audio' || id === 'view-settings' ? null : root,
    documentElement: { classList: { contains: c => htmlClasses.has(c) } },
    body: { classList: { contains: c => bodyClasses.has(c) }, getAttribute: () => 'dark' },
    addEventListener() {},
    removeEventListener() {},
  };
  const window = {
    addEventListener() {},
    HomeCache: { get: () => null, set() {} },
    __jeemHomeBridge: {
      getState: () => ({ favorites: [], history: [], vibeTracks: [], currentTrack: null, region: 'RU', waveActive: false, isPlaying: false }),
      getActiveMix: () => null,
      getWaveSettings: () => ({}),
      getPulse: () => 0,
      getJumpBack: () => [],
      getListenedArtists: () => [],
      getPlaylists: () => [],
      getTrendingCached: () => [],
      getMixPool: () => [],
      getKnownTrackKeys: () => [],
      getKnownArtists: () => [],
      getCachedNewReleases: () => [],
      allowed: () => true,
      artistBlocked: () => false,
      artistKey: a => a?.toLowerCase(),
      trackKey: t => `${t.artist}::${t.title}`,
      enabled: () => false,
      isFavorite: () => false,
    },
  };
  let clock = 0, timerId = 0;
  const timers = new Map();
  const context = {
    window, document, AbortSignal,
    performance: { now: () => clock },
    devicePixelRatio: 1,
    getComputedStyle: () => ({ color: '#b49cff', outlineColor: '#61e3ee' }),
    matchMedia: () => ({ matches: true, addEventListener() {}, removeEventListener() {} }),
    localStorage: { getItem: k => (storage.has(k) ? storage.get(k) : null) },
    IntersectionObserver: class { constructor(cb) { intersectionCb = cb; } observe() {} disconnect() {} },
    ResizeObserver: class { constructor(cb) { resizeCb = cb; } observe() {} disconnect() {} },
    MutationObserver: class { observe() {} disconnect() {} },
    requestAnimationFrame: fn => { rafQueue.push(fn); return rafQueue.length; },
    cancelAnimationFrame() {},
    setTimeout(fn, ms) {
      if (fn.name === 'queueFrame') timers.set(++timerId, [clock + ms, fn]);
      return timerId;
    },
    clearTimeout(id) { timers.delete(id); },
  };
  vm.runInNewContext(source, context);
  window.JeemHomeWave.refresh();
  intersectionCb([{ isIntersecting: true }]);
  resizeCb();
  const step = ms => {
    clock = ms;
    for (const [id, [at, fn]] of timers) {
      if (at > clock) continue;
      timers.delete(id);
      fn();
    }
    const q = rafQueue; rafQueue = []; q.forEach(fn => fn(ms));
  };

  // Baseline frame (even with OS prefers-reduced-motion=true, Jeem setting is false -> animates)
  step(100);
  const avgYAt = targetX => {
    const near = framePoints.filter(([x]) => Math.abs(x - targetX) < 12).map(([, y]) => y);
    return near.reduce((a, b) => a + b, 0) / near.length;
  };
  const restAvgY = avgYAt(320);
  assert.equal(auraFills, 0);

  // Hover near top of canvas -> lines attract upward toward cursor with no glow fill
  introListeners.get('pointermove')({ pointerType: 'mouse', clientX: 680, clientY: 36 });
  for (let t = 140; t <= 420; t += 20) step(t);
  const hoverAvgY = avgYAt(320);
  assert.ok(hoverAvgY < restAvgY - 10, `Expected lines to bend toward top cursor (${hoverAvgY} vs ${restAvgY})`);
  assert.equal(auraFills, 0);

  // Hover near bottom on the left side of .hw-intro (outside canvas) -> bends downward
  const leftRestY = avgYAt(160);
  introListeners.get('pointermove')({ pointerType: 'mouse', clientX: 120, clientY: 220 });
  for (let t = 440; t <= 720; t += 20) step(t);
  const leftHoverY = avgYAt(160);
  assert.ok(leftHoverY > leftRestY + 4, `Expected left wave to bend toward bottom-left cursor (${leftHoverY} vs ${leftRestY})`);
  assert.equal(auraFills, 0);

  // Pointer leave -> decays cleanly back to unperturbed wave geometry (strength === 0)
  introListeners.get('pointerleave')();
  for (let t = 760; t <= 2200; t += 40) step(t);
  const settledY = avgYAt(320);

  // Force reduced motion inside Jeem disables reaction and keeps exact unperturbed wave at same phase
  htmlClasses.add('force-reduced-motion');
  introListeners.get('pointermove')({ pointerType: 'mouse', clientX: 680, clientY: 20 });
  step(2300);
  const unperturbedY = avgYAt(320);
  assert.equal(rafQueue.length + timers.size, 0);
  htmlClasses.clear();
  introListeners.get('pointermove')({ pointerType: 'mouse', clientX: 680, clientY: 40 });
  step(2400);
  assert.equal(timers.size, 1);
  step(4700);
  assert.equal(rafQueue.length + timers.size, 0, 'A paused wave stops scheduling frames when idle');
  bodyClasses.add('mini');
  introListeners.get('pointermove')({ pointerType: 'mouse', clientX: 640, clientY: 35 });
  assert.equal(rafQueue.length + timers.size, 0, 'Mini mode never wakes a hidden wave');
  assert.ok(Math.abs(settledY - unperturbedY) < 0.5, `Expected settled wave (${settledY}) to match unperturbed (${unperturbedY})`);
});

test('Trending chart renders leader #1, 4-row columns, and wires chart play and favorite actions', () => {
  const clicks = new Map();
  const events = new Map();
  const plays = [];
  const favCalls = [];
  const trendTracks = Array.from({ length: 10 }, (_, i) => track(`T${i + 1}`, `Artist ${i + 1}`));
  const trendingNode = {
    hidden: false,
    style: {},
    innerHTML: '',
    childElementCount: 1,
    replaceChildren() { this.innerHTML = ''; },
    querySelector: () => null,
    querySelectorAll: () => [],
  };
  const recentNode = {
    hidden: false,
    style: {},
    innerHTML: '',
    childElementCount: 1,
    replaceChildren() { this.innerHTML = ''; },
    querySelector: () => null,
    querySelectorAll: () => [],
  };
  const stub = () => ({
    hidden: false,
    style: {},
    innerHTML: '',
    childElementCount: 0,
    contains: () => false,
    replaceChildren() { this.innerHTML = ''; },
    querySelector: () => null,
    querySelectorAll: () => [],
  });
  const map = {
    '#hw-trending': trendingNode,
    '#hw-recent': recentNode,
    '#hw-greeting': { textContent: '' },
    '#hw-start': { textContent: '', innerHTML: '', disabled: false },
    '#hw-summary': { textContent: '', title: '' },
    '#hw-onboard': stub(),
    '#hw-mixes': stub(),
    '#hw-releases': stub(),
    '#hw-similar': stub(),
    '#hw-artists': stub(),
    '#hw-playlists': stub(),
    canvas: {
      parentElement: { addEventListener() {}, removeEventListener() {}, getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 100, right: 100, bottom: 100 }) },
      clientWidth: 100, clientHeight: 100,
      getContext: () => ({ createLinearGradient: () => ({ addColorStop() {} }), clearRect() {}, beginPath() {}, moveTo() {}, lineTo() {}, stroke() {} }),
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 100, right: 100, bottom: 100 }),
    },
  };
  const root = {
    childElementCount: 0,
    setAttribute() {},
    set innerHTML(_) { this.childElementCount = 1; },
    querySelector: s => map[s] || null,
    querySelectorAll: () => [],
    addEventListener: (ev, fn) => clicks.set(ev, fn),
  };
  const document = {
    hidden: true,
    getElementById: () => root,
    documentElement: { classList: { contains: () => false } },
    body: { classList: { contains: c => c === 'home-wave' }, getAttribute: () => 'dark' },
    addEventListener() {},
    removeEventListener() {},
  };
  const window = {
    addEventListener: (ev, fn) => events.set(ev, fn),
    HomeCache: { get: () => null, set() {} },
    __jeemHomeBridge: {
      getState: () => ({ favorites: [], history: [], vibeTracks: [], currentTrack: null, region: 'RU', waveActive: false, isPlaying: false }),
      getActiveMix: () => null,
      getWaveSettings: () => ({}),
      getPulse: () => 0,
      getJumpBack: () => trendTracks.slice(0, 6),
      getListenedArtists: () => [],
      getPlaylists: () => [],
      getTrendingCached: () => trendTracks,
      loadTrending: () => Promise.resolve(),
      getMixPool: () => [],
      getKnownTrackKeys: () => [],
      getKnownArtists: () => [],
      getCachedNewReleases: () => [],
      allowed: () => true,
      artistBlocked: () => false,
      artistKey: a => a?.toLowerCase(),
      trackKey: t => `${t.artist}::${t.title}`,
      enabled: () => true,
      isFavorite: t => t?.id === 'T1',
      toggleFavorite: t => favCalls.push(t.id),
      playTrack: (t, q, idx) => plays.push([t.id, idx, q.length]),
    },
  };
  const context = {
    window, document, AbortSignal,
    devicePixelRatio: 1,
    getComputedStyle: () => ({ color: '#b49cff', outlineColor: '#61e3ee' }),
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    localStorage: { getItem: k => (k === 'jeem_ui_lang' ? 'ru' : null) },
    IntersectionObserver: class { observe() {} disconnect() {} },
    ResizeObserver: class { observe() {} disconnect() {} },
    MutationObserver: class { observe() {} disconnect() {} },
    requestAnimationFrame() { return 1; },
    cancelAnimationFrame() {},
    setTimeout() { return 1; },
    clearTimeout() {},
  };
  vm.runInNewContext(source, context);
  window.JeemHomeWave.refresh();

  // Recent list sets --hw-rows:3 for vertical 1-2-3 / 4-5-6 flow
  assert.match(recentNode.innerHTML, /class="hw-list" style="--hw-rows:3"/);

  // Trending renders leader #1 + 3 columns (2-5, 6-9, 10) + Play chart action
  assert.match(trendingNode.innerHTML, /data-act="trend-all"/);
  assert.match(trendingNode.innerHTML, /class="hw-trend-lead" data-i="0"/);
  assert.equal((trendingNode.innerHTML.match(/class="hw-trend-col"/g) || []).length, 3);
  assert.equal((trendingNode.innerHTML.match(/class="hw-trend-row"/g) || []).length, 9);

  // Clicking Play chart starts from index 0 with full trending queue
  clicks.get('click')({ target: { closest: sel => (sel === 'button[data-act]' ? { dataset: { act: 'trend-all' }, closest: () => null } : null) } });
  assert.deepEqual(plays, [['T1', 0, 10]]);

  // Clicking like on row #3 toggles favorite for T3
  const likeBtn = { dataset: { act: 'trend-like' }, closest: sel => (sel === '[data-i]' ? { dataset: { i: '2' } } : null) };
  clicks.get('click')({ target: { closest: sel => (sel === 'button[data-act]' ? likeBtn : null) } });
  assert.deepEqual(favCalls, ['T3']);
});

test('Wave Home artist cards omit Play/Profile buttons and open profile on avatar click while default cards keep them', () => {
  const appSource = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
  const start = appSource.indexOf('function buildFavArtistCircleCard(');
  const end = appSource.indexOf('function renderM3Loader(', start);
  assert.ok(start > 0 && end > start);
  const opened = [];
  const makeCardEl = () => {
    const listeners = new Map();
    const attrs = new Map();
    return {
      className: '',
      dataset: {},
      innerHTML: '',
      tabIndex: -1,
      setAttribute: (k, v) => attrs.set(k, v),
      getAttribute: k => attrs.get(k),
      querySelector: sel => (sel === '.fav-artist-hover' ? (null) : null),
      addEventListener: (ev, fn) => listeners.set(ev, fn),
      click: (target = { closest: () => null }) => listeners.get('click')?.({ target, stopPropagation() {} }),
      keydown: key => listeners.get('keydown')?.({ key, preventDefault() {} }),
    };
  };
  const ctx = {
    document: { createElement: () => makeCardEl() },
    safeJson: () => ({}),
    formatCount: n => String(n),
    escapeHtml: s => String(s ?? ''),
    fetchFavArtistMeta() {},
    openArtistProfile: name => { opened.push(name); return Promise.resolve(); },
  };
  vm.runInNewContext(appSource.slice(start, end) + '\nthis.build = buildFavArtistCircleCard;', ctx);

  const waveCard = ctx.build({ name: 'Daft Punk', avatar: 'x.jpg', plays: 5 }, false, 0, false, { showHoverActions: false });
  assert.doesNotMatch(waveCard.innerHTML, /fav-artist-hover|btn-play-fav|btn-view-fav/);
  assert.equal(waveCard.getAttribute('role'), 'button');
  assert.equal(waveCard.tabIndex, 0);
  waveCard.click();
  waveCard.keydown('Enter');
  assert.deepEqual(opened, ['Daft Punk', 'Daft Punk']);

  const classicCard = ctx.build({ name: 'Daft Punk', avatar: 'x.jpg', plays: 5 }, false, 0, false);
  assert.match(classicCard.innerHTML, /fav-artist-hover/);
  assert.match(classicCard.innerHTML, /btn-play-fav/);
  assert.match(classicCard.innerHTML, /btn-view-fav/);
});

test('Horizontal scrollable shelves support LMB drag-to-scroll and suppress accidental post-drag clicks', () => {
  const rootListeners = new Map();
  const rootCaptureClicks = new Set();
  const winListeners = new Map();
  const timers = [];
  const root = {
    querySelector: () => null,
    addEventListener(ev, fn, capture) {
      if (ev === 'click' && capture) rootCaptureClicks.add(fn);
      else rootListeners.set(ev, fn);
    },
    removeEventListener(ev, fn, capture) {
      if (ev === 'click' && capture) rootCaptureClicks.delete(fn);
    },
  };
  const window = {
    addEventListener(ev, fn) { winListeners.set(ev, fn); },
    removeEventListener(ev, fn) { if (winListeners.get(ev) === fn) winListeners.delete(ev); },
    __jeemHomeBridge: {
      getState: () => ({ favorites: [], history: [], currentTrack: null, vibeTracks: [], playbackToken: 0 }),
      getActiveMix: () => null,
    },
  };
  const document = {
    getElementById: () => root,
    documentElement: { classList: { contains: () => false } },
    body: { classList: { contains: () => false } },
    addEventListener() {},
  };
  const context = {
    window, document, AbortSignal,
    matchMedia: () => ({ matches: false }),
    localStorage: { getItem: () => 'ru' },
    setTimeout(fn) { timers.push(fn); return fn; },
    clearTimeout() {},
  };
  vm.runInNewContext(source, context);

  const classes = new Set();
  let syncCount = 0;
  const scroller = {
    scrollWidth: 1200,
    clientWidth: 400,
    scrollLeft: 100,
    classList: { add: c => classes.add(c), remove: c => classes.delete(c) },
    _sync() { syncCount++; },
  };
  const target = { closest: sel => (sel === '.hw-scroll, #hw-mixes' ? scroller : null) };

  // Native dragstart is prevented inside scrollable shelves
  let dragPrevented = false;
  rootListeners.get('dragstart')({ target, preventDefault() { dragPrevented = true; } });
  assert.equal(dragPrevented, true);

  // Small movement (<= 5px) does NOT enter dragging or swallow clicks
  rootListeners.get('pointerdown')({ button: 0, pointerType: 'mouse', clientX: 200, target });
  winListeners.get('pointermove')({ clientX: 197 });
  assert.equal(classes.has('hw-dragging'), false);
  assert.equal(scroller.scrollLeft, 100);
  winListeners.get('pointerup')();
  assert.equal(rootCaptureClicks.size, 0);

  // Real drag (> 5px) scrolls horizontally, toggles hw-dragging, and swallows the release click
  rootListeners.get('pointerdown')({ button: 0, pointerType: 'mouse', clientX: 300, target });
  winListeners.get('pointermove')({ clientX: 220, preventDefault() {} });
  assert.equal(classes.has('hw-dragging'), true);
  assert.equal(scroller.scrollLeft, 180);
  assert.ok(syncCount >= 1);
  winListeners.get('pointerup')();
  assert.equal(classes.has('hw-dragging'), false);
  assert.equal(rootCaptureClicks.size, 1);

  let clickStopped = false;
  for (const fn of rootCaptureClicks) fn({ preventDefault() {}, stopPropagation() { clickStopped = true; } });
  assert.equal(clickStopped, true);

  // Capture blocker clears on next tick so subsequent clicks work normally
  timers.forEach(fn => fn());
  assert.equal(rootCaptureClicks.size, 0);
});

test('Holding on the My Wave visualizer opens wave mood/tuning menu near pointer and ignores short clicks or drags', () => {
  const rootListeners = new Map();
  const rootCaptures = new Map();
  const introListeners = new Map();
  const winListeners = new Map();
  const docListeners = new Map();
  let nextTimerId = 1;
  const timers = new Map();

  const introRect = { left: 80, top: 70, right: 1080, bottom: 310, width: 1000, height: 240 };
  const canvasRect = { left: 440, top: 70, right: 1080, bottom: 310, width: 640, height: 240 };
  const introClasses = new Set();
  const moodFieldset = { offsetTop: 78, offsetHeight: 68 };
  const moodBtn = { dataset: { group: 'mood', value: 'calm' }, setAttribute() {}, closest: sel => (sel === 'fieldset' ? moodFieldset : null) };
  const optionsBox = {
    hidden: true,
    offsetWidth: 456,
    offsetHeight: 280,
    scrollHeight: 280,
    clientHeight: 280,
    scrollTop: 0,
    style: { left: '', top: '', maxHeight: '' },
    getBoundingClientRect() {
      const topOffset = this.style.top ? parseFloat(this.style.top) : 203;
      return { left: introRect.left, top: introRect.top + topOffset, width: 456, height: 280 };
    },
    querySelector: sel => (sel === '[data-group="mood"]' ? moodBtn : null),
  };
  let tuneExpanded = 'false';
  const tuneBtn = {
    setAttribute(name, val) { if (name === 'aria-expanded') tuneExpanded = val; },
    focus() {},
  };
  const startBtn = { textContent: '', innerHTML: '', disabled: false };
  const greetingEl = { textContent: '' };
  const summaryEl = { textContent: '', title: '' };
  const mixNode = { childElementCount: 0, hidden: true, innerHTML: '', style: {}, contains: () => false };
  const emptyNode = { hidden: true, innerHTML: '', replaceChildren() {}, style: {}, querySelectorAll: () => [] };

  const intro = {
    classList: { add: c => introClasses.add(c), remove: c => introClasses.delete(c) },
    getBoundingClientRect: () => introRect,
    addEventListener(ev, fn) { introListeners.set(ev, fn); },
    removeEventListener(ev, fn) { if (introListeners.get(ev) === fn) introListeners.delete(ev); },
  };
  const canvas = {
    parentElement: intro,
    clientWidth: 640,
    clientHeight: 240,
    width: 640,
    height: 240,
    getBoundingClientRect: () => canvasRect,
    getContext: () => ({
      createLinearGradient: () => ({ addColorStop() {} }),
      clearRect() {},
      beginPath() {},
      moveTo() {},
      lineTo() {},
      stroke() {},
    }),
  };

  const elements = new Map([
    ['canvas', canvas],
    ['.hw-intro', intro],
    ['#hw-options', optionsBox],
    ['#hw-tune', tuneBtn],
    ['#hw-start', startBtn],
    ['#hw-greeting', greetingEl],
    ['#hw-summary', summaryEl],
    ['#hw-mixes', mixNode],
    ['#hw-onboard', emptyNode],
    ['#hw-recent', emptyNode],
    ['#hw-releases', emptyNode],
    ['#hw-similar', emptyNode],
    ['#hw-artists', emptyNode],
    ['#hw-playlists', emptyNode],
    ['#hw-trending', emptyNode],
  ]);

  let mountedHtml = '';
  const root = {
    childElementCount: 0,
    setAttribute() {},
    set innerHTML(val) { mountedHtml = val; this.childElementCount = 1; },
    get innerHTML() { return mountedHtml; },
    querySelector: sel => elements.get(sel) || emptyNode,
    querySelectorAll: sel => (sel === '[data-group]' ? [moodBtn] : []),
    addEventListener(ev, fn, capture) {
      if (capture) {
        if (!rootCaptures.has(ev)) rootCaptures.set(ev, new Set());
        rootCaptures.get(ev).add(fn);
      } else {
        rootListeners.set(ev, fn);
      }
    },
    removeEventListener(ev, fn, capture) {
      if (capture) rootCaptures.get(ev)?.delete(fn);
      else if (rootListeners.get(ev) === fn) rootListeners.delete(ev);
    },
  };

  const window = {
    innerHeight: 900,
    HomeCache: { get: () => null, set() {} },
    addEventListener(ev, fn) { winListeners.set(ev, fn); },
    removeEventListener(ev, fn) { if (winListeners.get(ev) === fn) winListeners.delete(ev); },
    __jeemHomeBridge: {
      getState: () => ({ favorites: [], history: [], currentTrack: null, vibeTracks: [], playbackToken: 0, region: 'RU' }),
      getActiveMix: () => null,
      getMixPool: () => [],
      getTrendingCached: () => [],
      getKnownTrackKeys: () => [],
      getKnownArtists: () => [],
      getListenedArtists: () => [],
      getPlaylists: () => [],
      getJumpBack: () => [],
      getCachedNewReleases: () => [],
      fetchNewReleases: async () => ({ releases: [] }),
      fetchWaveTracks: async () => [],
      loadTrending: async () => {},
      getWaveSettings: () => ({ activity: '', mood: 'calm', familiarity: '', language: '' }),
      saveWaveSettings() {},
      enabled: () => true,
      artistBlocked: () => false,
      allowed: () => true,
      artistKey: a => String(a || '').toLowerCase(),
      trackKey: t => `${t.artist}::${t.title}`,
      getPulse: () => 0,
    },
  };
  const document = {
    hidden: false,
    getElementById: () => root,
    documentElement: { classList: { contains: () => false } },
    body: { classList: { contains: cls => cls === 'home-wave' } },
    addEventListener(ev, fn) { docListeners.set(ev, fn); },
    removeEventListener(ev, fn) { if (docListeners.get(ev) === fn) docListeners.delete(ev); },
  };
  class StubObserver { observe() {} disconnect() {} }
  const context = {
    window,
    document,
    innerHeight: 900,
    devicePixelRatio: 1,
    AbortSignal,
    IntersectionObserver: StubObserver,
    ResizeObserver: StubObserver,
    MutationObserver: StubObserver,
    getComputedStyle: () => ({ color: '#b49cff', outlineColor: '#61e3ee' }),
    requestAnimationFrame: () => 1,
    cancelAnimationFrame() {},
    performance: { now: () => 16 },
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    localStorage: { getItem: key => (key === 'jeem_ui_lang' ? 'ru' : null) },
    setTimeout(fn, delay) {
      const id = nextTimerId++;
      timers.set(id, { fn, delay });
      return id;
    },
    clearTimeout(id) { timers.delete(id); },
  };

  vm.runInNewContext(source, context);
  window.JeemHomeWave.refresh();
  assert.ok(introListeners.has('pointerdown'), 'watchCanvas attaches pointerdown hold listener');

  const flushHoldTimers = () => {
    for (const [id, entry] of [...timers.entries()]) {
      if (entry.delay === 320) {
        timers.delete(id);
        entry.fn();
      }
    }
  };
  const flushZeroTimers = () => {
    for (const [id, entry] of [...timers.entries()]) {
      if (!entry.delay) {
        timers.delete(id);
        entry.fn();
      }
    }
  };

  const vizTarget = { closest: () => null };

  // 1. Short click (< 320ms) on visualizer does NOT open #hw-options
  introListeners.get('pointerdown')({ button: 0, pointerId: 1, pointerType: 'mouse', clientX: 820, clientY: 180, target: vizTarget });
  assert.equal(introClasses.has('hw-holding'), true);
  winListeners.get('pointerup')({ pointerId: 1 });
  flushHoldTimers();
  assert.equal(optionsBox.hidden, true);
  assert.equal(introClasses.has('hw-holding'), false);

  // 2. Dragging > 12px before 320ms cancels hold
  introListeners.get('pointerdown')({ button: 0, pointerId: 2, pointerType: 'mouse', clientX: 820, clientY: 180, target: vizTarget });
  winListeners.get('pointermove')({ pointerId: 2, clientX: 845, clientY: 180 });
  flushHoldTimers();
  assert.equal(optionsBox.hidden, true);

  // 3. Pressing on buttons/title or outside visualizer rect does NOT start hold
  const buttonTarget = { closest: sel => (sel.includes('button') ? tuneBtn : null) };
  introListeners.get('pointerdown')({ button: 0, pointerId: 3, pointerType: 'mouse', clientX: 820, clientY: 180, target: buttonTarget });
  flushHoldTimers();
  assert.equal(optionsBox.hidden, true);

  introListeners.get('pointerdown')({ button: 0, pointerId: 4, pointerType: 'mouse', clientX: 150, clientY: 180, target: vizTarget });
  flushHoldTimers();
  assert.equal(optionsBox.hidden, true);

  // 4. Holding >= 320ms on visualizer opens #hw-options anchored near hold point and swallows release click
  introListeners.get('pointerdown')({ button: 0, pointerId: 5, pointerType: 'mouse', clientX: 820, clientY: 180, target: vizTarget });
  flushHoldTimers();
  assert.equal(optionsBox.hidden, false);
  assert.equal(tuneExpanded, 'true');
  assert.match(optionsBox.style.left, /^clamp\(0px, \d+px, calc\(100% - 456px\)\)$/);
  assert.match(optionsBox.style.top, /^\d+px$/);
  assert.equal(rootCaptures.get('contextmenu')?.size, 1);

  winListeners.get('pointerup')({ pointerId: 5 });
  assert.equal(rootCaptures.get('click')?.size, 1);
  let releaseClickStopped = false;
  for (const fn of rootCaptures.get('click')) {
    fn({ preventDefault() {}, stopPropagation() { releaseClickStopped = true; } });
  }
  assert.equal(releaseClickStopped, true);
  flushZeroTimers();
  assert.equal(rootCaptures.get('click')?.size, 0);
  assert.equal(rootCaptures.get('contextmenu')?.size, 0);

  // 5. While #hw-options is already open, pressing outside on visualizer closes via document pointerdown and does not re-open
  introListeners.get('pointerdown')({ button: 0, pointerId: 6, pointerType: 'mouse', clientX: 820, clientY: 180, target: vizTarget });
  docListeners.get('pointerdown')({ target: vizTarget });
  assert.equal(optionsBox.hidden, true);
  flushHoldTimers();
  assert.equal(optionsBox.hidden, true);

  // 6. Opening via #hw-tune button resets inline left/top back to CSS default
  rootListeners.get('click')({ target: { dataset: { act: 'tune' }, closest(sel) { return sel === 'button[data-act]' ? this : null; } } });
  assert.equal(optionsBox.hidden, false);
  assert.equal(optionsBox.style.left, '');
  assert.equal(optionsBox.style.top, '');
});
