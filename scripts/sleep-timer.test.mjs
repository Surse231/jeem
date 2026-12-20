import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
function section(start, end) {
  const from = source.indexOf(start);
  const to = source.indexOf(end, from + start.length);
  assert.ok(from >= 0 && to > from);
  return source.slice(from, to);
}

function player() {
  let now = 0;
  const calls = [];
  const audio = { currentTime: 8, paused: false, pause() { this.paused = true; } };
  const state = { volume: 0.3, isPlaying: true, loadToken: 1, currentTrack: {} };
  const gain = {
    value: 1,
    cancelScheduledValues() {},
    setValueAtTime(value) { this.value = value; },
    linearRampToValueAtTime(...args) { calls.push(['fade', ...args]); },
    setTargetAtTime(value) { this.value = value; },
  };
  let tick, finish;
  const api = vm.runInNewContext([
    section('  function handleTrackTrim()', '  function saveTrackTrim('),
    section('  var listenStats = null;', '  function dayKey('),
    section('  let sleepTimerInterval =', '  if (el.themeModeBtns)'),
    '({handleTrackTrim, stopForSleepTimer, setSleepTimer, cancelSleepFade})',
  ].join('\n'), {
    window: {}, state, el: { nativeAudio: audio },
    audioEngine: { fadeGain: { gain }, ctx: { currentTime: 2 } },
    isDraggingScrubber: false, getTrackTrim: () => ({ start: 1, end: 8 }),
    pauseSmooth() { calls.push('pause'); state.isPlaying = false; },
    async playNext(opts) { calls.push(opts.naturalEnding ? 'advance' : 'skip'); },
    Date: { now: () => now }, showToast() {},
    setInterval(cb) { tick = cb; return 1; }, clearInterval() { tick = null; },
    setTimeout(cb, ms) { finish = cb; calls.push(ms); return 2; }, clearTimeout() { finish = null; },
  });
  return { ...api, gain, calls, audio, state, expire() { now += 900000; tick(); return finish; } };
}

test('a sleep fade needs no animation frames and preserves the volume setting', () => {
  const p = player();
  p.setSleepTimer('15');
  const finish = p.expire();
  assert.deepEqual(p.calls, [['fade', 0, 6], 4000]);
  finish();
  assert.equal(p.audio.paused, true);
  assert.equal(p.state.volume, 0.3);
  assert.equal(p.state.sleepTimer, null);
});

test('turning off or replacing the timer cancels a pending pause', () => {
  for (const option of ['off', '30', 'end']) {
    const p = player();
    p.setSleepTimer('15');
    const finish = p.expire();
    p.gain.value = 0.35;
    p.setSleepTimer(option);
    finish();
    assert.equal(p.gain.value, 1);
    assert.equal(p.audio.paused, false);
    assert.equal(p.state.sleepTimer?.mode ?? 'off', option === '30' ? 'minutes' : option);
  }
});

test('sleep takes priority over repeat on a trimmed track and cancels a scheduled fade', () => {
  for (const option of ['end', '15']) {
    const p = player();
    p.state.isRepeat = true;
    p.setSleepTimer(option);
    const finish = option === '15' ? p.expire() : null;
    assert.equal(p.handleTrackTrim(), true);
    finish?.();
    assert.equal(p.handleTrackTrim(), false);
    assert.equal(p.calls.filter(x => x === 'pause').length, 1);
    assert.equal(p.audio.currentTime, 1);
  }
});

test('the trimmed track advances exactly once across frame and timeupdate callbacks', () => {
  const p = player();
  p.handleTrackTrim();
  p.handleTrackTrim();
  assert.deepEqual(p.calls, ['advance']);
  const loop = player();
  loop.state.isRepeat = true;
  loop.handleTrackTrim();
  assert.equal(loop.audio.currentTime, 1);
  assert.equal(loop.audio.paused, false);
  assert.deepEqual(loop.calls, []);
});

test('a muted player stops immediately when the countdown expires', () => {
  const p = player();
  p.state.isMuted = true;
  p.setSleepTimer('15');
  p.setSleepTimer('invalid');
  p.expire();
  assert.deepEqual(p.calls, ['pause']);
  assert.equal(p.state.isMuted, true);
});
