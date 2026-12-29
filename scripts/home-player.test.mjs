import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const read = name => readFileSync(new URL('../web/src/renderer/' + name, import.meta.url), 'utf8');
const source = read('app.js');

test('A second queued song has a reusable stream and refreshes before expiry', async () => {
  let now = 100000;
  let requests = 0;
  const jobs = [];
  const env = {
    window:{}, URL,
    Date:{now:()=>now}, state:{serverPort:1234}, localStorage:{getItem:()=> 'medium'},
    isStaticTikTokTrack:()=>false, getTrackCanonicalId:t=>t.id,
    streamPrefetchQueue:jobs, prefetchedTrackKeys:new Set(), pumpStreamPrefetch:()=>{},
    fetch:async () => {
      requests++;
      return {json:async()=>({success:true, streamUrl:'http://localhost/audio'})};
    }
  };
  vm.runInNewContext(
    source.slice(source.indexOf('  const CATALOG_ID_PREFIX_RE ='), source.indexOf('  function repairCatalogTrack(')) +
    source.slice(source.indexOf('  const STREAM_FRESH_MS'), source.indexOf('  let preloadAudioEl')) +
    source.slice(source.indexOf('  function enqueueStreamPrefetch'), source.indexOf('  /* Asks the backend')), env);
  const song = {id:'test', platform:'ytmusic'};
  env.enqueueStreamPrefetch(song);
  env.enqueueStreamPrefetch(song);
  assert.equal(jobs.length, 1);
  await jobs.shift().run();
  assert.equal(env.streamIsFresh(song, 'medium'), true);
  assert.equal(song._preloadedStreamUrl, 'http://localhost/audio');
  assert.doesNotMatch(JSON.stringify(song), /localhost|_preloaded/);
  assert.equal({ ...song }._preloadedStreamUrl, undefined);
  assert.equal(env.streamIsFresh(song, 'high'), false);
  now += 20000;
  assert.equal(env.streamIsFresh(song, 'medium', 32000), false);
  env.enqueueStreamPrefetch(song);
  assert.equal(jobs.length, 0);
  now += 25000;
  env.enqueueStreamPrefetch(song);
  await jobs.shift().run();
  assert.equal(requests, 2);
  assert.equal(song._preloadedAt, now);
});

test('Audio has a dedicated player button and editors stay out of playback menus', () => {
  const html = read('index.html');
  assert.equal(html.match(/id="btn-open-settings"/g)?.length, 1);
  assert.doesNotMatch(html, /id="btn-(?:edit-current-track|right-panel-art|tvk-edit-lyrics|tvk-sync-lyrics)"/);
  const more = source.slice(source.indexOf('  more.onclick ='), source.indexOf('  function goHome()'));
  assert.match(more, /btn-playbar-share/);
  assert.doesNotMatch(more, /btn-open-settings|btn-edit-current-track/);
  assert.doesNotMatch(source, /openTrackArtModal|openRenameTrackModal|btn-row-art/);
});

test('Only the Wave home mounts, including when a legacy preference exists', () => {
  const html = read('index.html');
  assert.equal(html.match(/id="home-wave-hub"/g)?.length, 1);
  assert.doesNotMatch(html, /id="(?:sp-home|home-hero|setting-home-layout|home-layout-[^"]+)"/);
  for (const file of ['app.js', 'defaults.json', 'settings-ui.js']) {
    assert.doesNotMatch(read(file), /jeem_home_layout/);
  }
});

const dislike = source.slice(source.indexOf('  function waveDislikeCurrent()'), source.indexOf('  function waveLikeCurrent()'));

function feedbackFixture(myWaveActive = false) {
  const track = Object.freeze({id:'a',artist:'One'});
  const state = {currentTrack:track, favorites:[track], myWaveActive, queue:[track,{id:'b',artist:'Two'}], queueIndex:0};
  const actions = [];
  const env = {
    state, waveTrackId:t=>t.id, t:key=>key, showToast:()=>{}, waveScenarios:new Map(),
    recordWaveSkip:(t,n)=>actions.push(['skip',t.id,n]),
    waveLearnEvent:(t,n)=>actions.push(['learn',t.id,n]),
    playNext:()=>actions.push(['next']), waveDislikeAvoid:()=>[],
    rebuildWaveQueue:()=>actions.push(['rebuild'])
  };
  const run = vm.runInNewContext(dislike + '\nwaveDislikeCurrent',env);
  return {run,state,actions};
}

test('Dislike outside radio learns once, skips once and keeps favorites and the queue intact', () => {
  const {run,state,actions} = feedbackFixture();
  const queue = state.queue;
  run();
  assert.deepEqual(actions,[['skip','a',2],['learn','a',-4],['next']]);
  assert.equal(state.favorites[0],state.currentTrack);
  assert.equal(state.queue,queue);
});

test('Radio dislike still rebuilds recommendations', () => {
  const {run,actions} = feedbackFixture(true);
  run();
  assert.deepEqual(actions.map(a=>a[0]),['skip','learn','next','rebuild']);
});

test('Feedback without a song has no effect', () => {
  const {run,state,actions} = feedbackFixture();
  state.currentTrack = null;
  run();
  assert.deepEqual(actions,[]);
});
