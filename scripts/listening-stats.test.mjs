import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
const stats = source.slice(source.indexOf('  var listenStats = null;'),source.indexOf('  function formatListenTime('));
const currentTrack = { id:'a', platform:'yt', title:'Song', artist:'Band', duration:135 };

function listener(initial = {}, history = []) {
  const store = new Map(Object.entries(initial).map(([k,v]) => [k,JSON.stringify(v)]));
  const audio = { currentTime:0 };
  const state = { currentTrack, history };
  const plays = [];
  const api = vm.runInNewContext(stats + '\n({loadListenStats, trackListening, resetListenPass, addListenTime, flushListenStats})', {
    state, window: { JeemSocial: { listen(sec,play) { if (play) plays.push(sec); } } },
    el:{ nativeAudio:audio }, trackPodcastListening() {},
    localStorage:{ getItem:k=>store.get(k) ?? null, setItem:(k,v)=>store.set(k,v) },
    safeJson:(k,fallback)=>store.has(k)?JSON.parse(store.get(k)):fallback,
    getTrackCanonicalId:t=>t.platform+':'+t.id,
    splitArtistTokens:s=>s?[{type:'artist',value:s}]:[],
  });
  return { ...api, audio, state, plays, read(name='jeem_listen_extra') {
    api.flushListenStats();
    return JSON.parse(store.get(name));
  }, tick(pos) { audio.currentTime=pos; api.trackListening(); } };
}

test('Saving playback keeps every track counter beyond the old 800-track boundary', () => {
  const tracks = Object.fromEntries(Array.from({length:1200},(_,i)=>['yt:'+i,{sec:i+1,plays:i%5,artist:'Group'}]));
  const a = listener({ jeem_listen_extra:{tracks,totalSec:40},jeem_artist_listen:{archived:{name:'Archived',sec:100}} });
  a.addListenTime(currentTrack, 1);
  const result = a.read();
  assert.equal(Object.keys(result.tracks).length,1201);
  assert.deepEqual(result.tracks['yt:0'],tracks['yt:0']);
  assert.deepEqual(result.tracks['yt:1199'],tracks['yt:1199']);
  assert.equal(a.read('jeem_artist_listen').archived.sec,100);
});

test('Pausing, seeking and repeat do not inflate seconds or suppress a second play', () => {
  const a = listener({},[currentTrack]);
  for (let i=0;i<=19;i++) a.tick(i);
  a.audio.paused=true;
  a.tick(19);
  a.audio.paused=false;
  a.tick(19);
  a.audio.seeking=true;
  a.tick(21);
  a.audio.seeking=false;
  for (let i=21;i<=32;i++) a.tick(i);
  assert.equal(a.read().plays,1);
  a.resetListenPass();
  for (let i=0;i<=35;i++) a.tick(i);
  const result = a.read();
  assert.equal(result.totalSec,65);
  assert.equal(result.tracks['yt:a'].plays,2);
  assert.equal(result.plays,2);
  assert.equal(a.plays.length,2);
});

test('Old partial statistics keep numeric counters and never count podcasts as music', () => {
  const a = listener({jeem_listen_extra:{totalSec:'17',plays:'2',tracks:{'yt:a':{artist:'Band',sec:'10'}},hours:['2']}},
    [{...currentTrack,id:'old'}]);
  a.addListenTime(currentTrack, 2);
  assert.equal(a.read().totalSec,19);
  assert.equal(a.read().tracks['yt:a'].sec,12);
  assert.equal(a.read().hours.length,24);
  assert.equal(a.read().hours.reduce((n,k)=>n+k,0),4);
  const b = listener({}, [{...currentTrack,isPodcast:true}, {...currentTrack,id:'empty',duration:0}]);
  b.loadListenStats();
  assert.equal(b.read().plays,0);
  assert.equal(b.read().totalSec,0);
});
