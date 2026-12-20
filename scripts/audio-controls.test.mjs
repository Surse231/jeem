import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = file => readFileSync(new URL('../web/src/renderer/' + file, import.meta.url), 'utf8');
const app = source('app.js');
function section(start, end) {
  const i = app.indexOf(start);
  const j = app.indexOf(end, i + start.length);
  assert.ok(i >= 0 && j > i, start);
  return app.slice(i, j);
}

function makeEngine() {
  const window = { addEventListener() {} };
  vm.runInNewContext(source('audio.js'), { window, console, clearTimeout, setTimeout });
  return new window.JeemAudioEngine();
}

test('the selected sink follows the active audio graph and a failed change retains the last device', async () => {
  const engine = makeEngine();
  const sinks = [];
  const media = { setSinkId(id) { sinks.push('element:' + id); } };
  assert.equal(await engine.setOutputDevice('headphones', media), true);
  engine.graphInitialized = true;
  engine.ctx = { async setSinkId(id) {
    if (id === 'gone') throw Error('Device disconnected');
    sinks.push('context:' + id);
  } };
  assert.equal(await engine.setOutputDevice('speakers', media), true);
  assert.equal(await engine.setOutputDevice('gone', media), false);
  assert.equal(engine._outputDeviceId, 'speakers');
  assert.equal(await engine.setOutputDevice('default', media), true);
  assert.deepEqual(sinks, ['element:headphones', 'context:speakers', 'context:']);
  engine.ctx = {};
  assert.equal(await engine.setOutputDevice('unavailable', media), false);
  assert.equal(engine._outputDeviceId, '');
});

test('changing the sink during player initialization also routes the newly attached audio graph', async () => {
  const engine = makeEngine();
  let actual;
  const media = { async setSinkId() {
    engine.graphInitialized = true;
    engine.ctx = { setSinkId(id) { actual = id; } };
  } };
  assert.equal(await engine.setOutputDevice('speakers', media), true);
  assert.equal(actual, 'speakers');
});

test('one equalizer adjustment performs a single routing and preamp update', () => {
  const engine = makeEngine();
  engine.graphInitialized = true;
  let routes = 0, gains = 0;
  engine._updateRouting = () => routes++;
  engine._applyEqPreamp = () => gains++;
  const audio = {};
  engine.setAudioSettings({ speed: 1.35, eq: { low: 4 }, eqBands: [3,2,1,0,0,0,0,0,0,0] }, audio);
  assert.deepEqual([routes, gains, audio.playbackRate, audio.preservesPitch], [1,1,1.35,true]);
});

test('normalization reads a volume-compensated level once, at both low and high volume', () => {
  for (const volume of [0.09, 0.81]) {
    let gain, tick;
    vm.runInNewContext(section('  let levelAvgDb =', '  syncSettingsSlidersToState();'), {
      localStorage: { getItem: () => '1' },
      audioEngine: { getLevelDb: () => -20, setNormalizeGainDb: v => { gain = v; } },
      el: { nativeAudio: { volume } }, state: { isPlaying: true },
      setInterval(fn) { tick = fn; },
    });
    tick();
    assert.equal(gain, 3);
  }
});

test('preset input is bounded and an incompatible speed does not override pitch', () => {
  const normalize = vm.runInNewContext(section('  function normalizePreset(', '  function safeJson(') + 'normalizePreset');
  assert.equal(normalize({}), null);
  const p = normalize({ id: 'custom_1', settings: {
    speed: 1.5, pitchSemitones: 3, gain: 250, reverb: '40', eq: { low: -88 }, eqBands: [9],
  } });
  assert.deepEqual([p.settings.speed, p.settings.pitch, p.settings.volume, p.settings.reverb, p.settings.eq.low], [1,3,2,0,-12]);
  assert.equal(p.settings.eqBands.length, 10);
});

test('a long queue saves the current track, nearby items and a valid index across repeated opens', () => {
  const queue = Array.from({ length: 905 }, (_, id) => ({ id, title: 'Item ' + id, _preloadedStreamUrl: 'temporary' }));
  for (const at of [0, 40, 88, 850, 904]) {
    let result;
    const state = { currentTrack: queue[at], queue, queueIndex: at, _pendingResumeTime: 37.5 };
    vm.runInNewContext(section('  function playbackQueue(', '  async function playTrack(') + 'saveLastPlaybackState()', {
      state, el: { nativeAudio: { currentTime: 0, getAttribute: () => null } },
      isSameTrack: (a,b) => a?.id === b?.id,
      localStorage: { setItem(k, v) { result = JSON.parse(v); } },
    });
    assert.equal(result.currentTime, 37.5);
    assert.equal(result.queue.length, 40);
    assert.equal(result.queue[result.queueIndex].id, at);
    assert.equal(JSON.stringify(result).includes('temporary'), false);
    if (at < queue.length - 1) assert.equal(result.queue[result.queueIndex + 1].id, at + 1);
  }
});

test('diagnostic copies exclude search terms and report clipboard failure', async () => {
  const notices = [];
  const ctx = {
    state: { platform: 'ytmusic', searchQuery: 'private' },
    window: { electronAPI: { getDiagnostics: async () => 'Jeem' } },
    navigator: { clipboard: { writeText: async text => { ctx.output = text; } } },
    JeemUI: { tr: (ru,en) => en }, showToast: (message, type) => notices.push(type),
  };
  const copy = vm.runInNewContext(section('  async function copyDiagnostics(', '  function stopM3SearchLoaderWithError(') + 'copyDiagnostics', ctx);
  await copy('HTTP 502 on https://example.com/private');
  assert.match(ctx.output, /HTTP 502/);
  assert.doesNotMatch(ctx.output, /private|example/);
  ctx.navigator.clipboard.writeText = async () => { throw Error('Unavailable'); };
  await copy();
  assert.deepEqual(notices, ['success','error']);
});
