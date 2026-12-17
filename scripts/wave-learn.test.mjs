import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const app = readFileSync(new URL('../web/src/renderer/app.js', import.meta.url), 'utf8');
const slice = app.slice(
  app.indexOf('  const WAVE_MODEL_KEY'),
  app.indexOf('  let _waveSkipsRaw')
);

function createModelEnv() {
  const storage = new Map();
  const getTrackNormalizedKey = (artist, title) => {
    const a = String(artist || '').toLowerCase().replace(/ё/g, 'е').split(/[,;&]/)[0].trim();
    const t = String(title || '').toLowerCase().replace(/ё/g, 'е').trim();
    return `${a}::${t}`;
  };
  const api = vm.runInNewContext(
    slice + '\n({ waveModelLoad, waveModelSave, waveLearnEvent, waveLearnPayload, waveDayPart, WAVE_MODEL_KEY })',
    {
      Date,
      Math,
      Number,
      String,
      Array,
      Object,
      Set,
      Uint8Array,
      JSON,
      safeJson: (key, fallback) => {
        const raw = storage.get(key);
        if (!raw) return fallback;
        try { return JSON.parse(raw); } catch (_) { return fallback; }
      },
      localStorage: {
        getItem: k => storage.get(k) ?? null,
        setItem: (k, v) => storage.set(k, String(v))
      },
      state: { currentTrack: null, favorites: [], queue: [] },
      el: { nativeAudio: null },
      audioEngine: null,
      document: { hidden: false },
      setInterval: () => 0,
      setTimeout: fn => fn(),
      getTrackNormalizedKey,
      isSameTrack: (a, b) => Boolean(a && b && ((a.id && a.id === b.id) || (a.artist === b.artist && a.title === b.title))),
      getWaveSkips: () => [],
      WAVE_SKIPS_KEY: 'x'
    }
  );
  return { api, storage, getTrackNormalizedKey };
}

test('waveLearnEvent stores track metadata and waveLearnPayload populates session, trackNeg, and recency-weighted affinity', () => {
  const { api, getTrackNormalizedKey } = createModelEnv();
  const now = Date.now();
  const part = api.waveDayPart(new Date(now));

  // Record a fresh positive event via waveLearnEvent (uses resolvedYtId when available)
  api.waveLearnEvent(
    { id: 'dz-123', resolvedYtId: 'abcDEF12345', artist: 'FreshArtist', title: 'Fresh Song' },
    1
  );

  // Record a skip via waveLearnEvent
  api.waveLearnEvent(
    { id: 'skipID12345', artist: 'SkippedArtist', title: 'Nope Song' },
    -1.5
  );

  // Inject an event from 1 hour ago (positive) and an older event from 10 days ago (same score=1, same day part)
  const model = api.waveModelLoad();
  model.events.push(
    {
      a: 'RecentSessionArtist',
      k: getTrackNormalizedKey('RecentSessionArtist', 'Hour Ago Track'),
      s: 1,
      t: now - 3600000,
      p: part,
      n: 0,
      id: 'sessID12345',
      ti: 'Hour Ago Track',
      fa: 'RecentSessionArtist'
    },
    {
      a: 'OldArtist',
      k: getTrackNormalizedKey('OldArtist', 'Ten Days Ago'),
      s: 1,
      t: now - 10 * 86400000,
      p: part,
      n: 0
    },
    // Legacy event without id/ti/fa should not break payload
    {
      a: 'LegacyArtist',
      k: 'legacyartist::legacy song',
      s: 1,
      t: now - 1800000,
      p: part,
      n: 0
    }
  );
  api.waveModelSave(model);

  const payload = JSON.parse(JSON.stringify(api.waveLearnPayload()));

  // 1) Positive recent events (with fa/ti) appear in session, newest first
  assert.equal(Array.isArray(payload.session), true);
  assert.equal(payload.session.length, 2);
  assert.deepEqual(payload.session[0], {
    id: 'abcDEF12345',
    artist: 'FreshArtist',
    title: 'Fresh Song'
  });
  assert.deepEqual(payload.session[1], {
    id: 'sessID12345',
    artist: 'RecentSessionArtist',
    title: 'Hour Ago Track'
  });

  // 2) Skipped track (-1.5) appears in trackNeg with a negative score
  const skipKey = getTrackNormalizedKey('SkippedArtist', 'Nope Song');
  assert.ok(skipKey in payload.trackNeg, 'skipped track key should be in trackNeg');
  assert.ok(payload.trackNeg[skipKey] < -1.0, 'trackNeg value should be negative');

  // 3) Fresh artist affinity (within 3h, 2x session boost) is strictly greater than 10-day-old artist with same score
  assert.ok(
    payload.artist.FreshArtist > payload.artist.OldArtist,
    `expected FreshArtist (${payload.artist.FreshArtist}) > OldArtist (${payload.artist.OldArtist})`
  );
  assert.ok(
    payload.artist.RecentSessionArtist > payload.artist.OldArtist,
    `expected RecentSessionArtist (${payload.artist.RecentSessionArtist}) > OldArtist (${payload.artist.OldArtist})`
  );
});
