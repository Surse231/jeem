import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = name => readFileSync(new URL('../web/src/renderer/' + name, import.meta.url), 'utf8');
const app = source('app.js');
const html = source('index.html');
const i18nRu4 = source('i18n-ru-4.js');
const settingsUi = source('settings-ui.js');
const uiEnhancements = source('ui-enhancements.js');

const start = app.indexOf("  const SHORTCUT_STORAGE_KEY = 'jeem_keyboard_shortcuts';");
const end = app.indexOf("  window.addEventListener('keyup',");
assert.ok(start > 0 && end > start, 'Could not locate shortcuts engine block in app.js');
const snippet = app.slice(start, end);

function fixture(initialStorage = {}) {
  const storage = new Map(Object.entries(initialStorage));
  const calls = [];
  const win = { __jeemRecordingShortcut: false };
  const ctx = {
    window: win,
    navigator: { platform: 'Win32', userAgent: 'Windows' },
    localStorage: {
      getItem: k => (storage.has(k) ? storage.get(k) : null),
      setItem: (k, v) => storage.set(k, String(v)),
      removeItem: k => storage.delete(k),
    },
    document: {
      querySelector: () => null,
      getElementById: id => (id === 'btn-toggle-queue-panel' ? { click: () => calls.push('queue') } : null),
    },
    isTextInput: target => Boolean(target && target.isInput),
    syncState: { active: false, lines: [], currentIndex: 0 },
    state: { currentTrack: { id: 't1' }, myWaveActive: false },
    el: {
      nativeAudio: { currentTime: 20, duration: 200 },
      btnVolumeMute: { click: () => calls.push('mute') },
      btnToggleLyricsPanel: { click: () => calls.push('lyrics') },
      searchInput: { focus: () => calls.push('search-focus'), select: () => calls.push('search-select') },
    },
    togglePlayPause: () => calls.push('playPause'),
    playNext: () => calls.push('next'),
    playPrev: () => calls.push('previous'),
    adjustVolume: d => calls.push(`vol:${d}`),
    toggleFavoriteTrack: () => calls.push('like'),
    waveDislikeCurrent: () => calls.push('dislike'),
    openTvKaraoke: () => calls.push('karaoke'),
    toggleMiniWindow: () => calls.push('miniPlayer'),
    toggleMiniOverlay: () => calls.push('playerOverlay'),
    handleSyncLineClick: () => calls.push('sync'),
  };
  win.toggleShuffle = () => calls.push('shuffle');
  win.toggleRepeat = () => calls.push('repeat');

  const api = vm.runInNewContext(
    snippet + '\n({ defaultShortcuts, defaultGlobalShortcuts, APP_SHORTCUT_ITEMS, GLOBAL_SHORTCUT_ITEMS, appShortcuts, loadAppShortcuts, saveAppShortcuts, bindingFromEvent, formatKeyCode, formatBindingParts, shortcutMatches, runKeyboardShortcut, bindingsEqual })',
    ctx
  );
  return { api, storage, calls, win, ctx };
}

test('Custom keybindings load from localStorage and override defaults', () => {
  const saved = {
    playPause: { code: 'F9', ctrl: false, shift: false, alt: false, meta: false },
    next: { code: 'NumpadAdd', ctrl: false, shift: false, alt: true, meta: false },
    mute: null,
  };
  const { api, calls } = fixture({ jeem_keyboard_shortcuts: JSON.stringify(saved) });

  // Old Space default should NOT trigger playPause anymore.
  assert.equal(api.runKeyboardShortcut({ code: 'Space', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), false);
  // New F9 binding triggers playPause.
  assert.equal(api.runKeyboardShortcut({ code: 'F9', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), true);
  // Alt+NumpadAdd triggers next.
  assert.equal(api.runKeyboardShortcut({ code: 'NumpadAdd', ctrlKey: false, shiftKey: false, altKey: true, metaKey: false }), true);
  // Unbound mute (null) does not trigger on KeyM.
  assert.equal(api.runKeyboardShortcut({ code: 'KeyM', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), false);
  // Unmodified default (KeyQ -> queue) still works.
  assert.equal(api.runKeyboardShortcut({ code: 'KeyQ', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), true);

  assert.deepEqual(calls, ['playPause', 'next', 'queue']);
});

test('Recording flag blocks shortcut execution and text input safety is preserved', () => {
  const saved = {
    playPause: { code: 'F8', ctrl: false, shift: false, alt: false, meta: false },
    mute: { code: 'KeyC', ctrl: true, shift: false, alt: false, meta: false },
    repeat: { code: 'Backquote', ctrl: false, shift: false, alt: false, meta: false },
  };
  const { api, calls, win } = fixture({ jeem_keyboard_shortcuts: JSON.stringify(saved) });

  // While recording, no shortcut runs.
  win.__jeemRecordingShortcut = true;
  assert.equal(api.runKeyboardShortcut({ code: 'F8', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), false);
  win.__jeemRecordingShortcut = false;

  // Inside text input: unmodified Backquote and Ctrl+C do not steal typing/copy, but F8 still works.
  const inputTarget = { isInput: true };
  assert.equal(api.runKeyboardShortcut({ code: 'Backquote', target: inputTarget, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), false);
  assert.equal(api.runKeyboardShortcut({ code: 'KeyC', target: inputTarget, ctrlKey: true, shiftKey: false, altKey: false, metaKey: false }), false);
  assert.equal(api.runKeyboardShortcut({ code: 'F8', target: inputTarget, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }), true);

  // Outside text input: Ctrl+C works if user bound it.
  assert.equal(api.runKeyboardShortcut({ code: 'KeyC', ctrlKey: true, shiftKey: false, altKey: false, metaKey: false }), true);
  assert.deepEqual(calls, ['playPause', 'mute']);
});

test('bindingFromEvent and formatBindingParts handle modifiers and arbitrary keys', () => {
  const { api } = fixture();

  // Lone modifier returns null.
  assert.equal(api.bindingFromEvent({ code: 'ControlLeft', ctrlKey: true, shiftKey: false, altKey: false, metaKey: false }), null);

  const b = api.bindingFromEvent({ code: 'Numpad7', ctrlKey: true, shiftKey: true, altKey: true, metaKey: false });
  assert.deepEqual({ ...b }, { code: 'Numpad7', ctrl: true, shift: true, alt: true, meta: false });
  assert.deepEqual([...api.formatBindingParts(b)], ['Ctrl', 'Alt', 'Shift', 'Num 7']);
  assert.equal(api.formatKeyCode('BracketLeft'), '[');
  assert.equal(api.formatKeyCode('PageDown'), 'PgDn');
  assert.equal(api.formatKeyCode('F12'), 'F12');
});

test('Player overlay shortcut is registered in both in-app and global bind editor lists', () => {
  const { api, calls } = fixture();

  // In-app bind editor item & default KeyO
  assert.ok(
    api.APP_SHORTCUT_ITEMS.some(i => i.id === 'playerOverlay' && i.label === 'Player overlay'),
    'APP_SHORTCUT_ITEMS must contain playerOverlay'
  );
  assert.deepEqual({ ...api.defaultShortcuts.playerOverlay }, {
    code: 'KeyO',
    ctrl: false,
    shift: false,
    alt: false,
    meta: false,
  });
  assert.equal(
    api.runKeyboardShortcut({ code: 'KeyO', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }),
    true
  );
  assert.deepEqual(calls, ['playerOverlay']);

  // Custom override & unbind for in-app playerOverlay
  const custom = fixture({
    jeem_keyboard_shortcuts: JSON.stringify({
      playerOverlay: { code: 'F10', ctrl: false, shift: true, alt: false, meta: false },
    }),
  });
  assert.equal(
    custom.api.runKeyboardShortcut({ code: 'KeyO', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }),
    false
  );
  assert.equal(
    custom.api.runKeyboardShortcut({ code: 'F10', ctrlKey: false, shiftKey: true, altKey: false, metaKey: false }),
    true
  );
  assert.deepEqual(custom.calls, ['playerOverlay']);

  // Global bind editor item & default Ctrl+Alt+J (alwaysActive)
  const globalOverlay = api.GLOBAL_SHORTCUT_ITEMS.find(i => i.id === 'overlay');
  assert.ok(globalOverlay, 'GLOBAL_SHORTCUT_ITEMS must contain overlay');
  assert.equal(globalOverlay.label, 'Player overlay');
  assert.equal(globalOverlay.alwaysActive, true);
  assert.deepEqual({ ...api.defaultGlobalShortcuts.overlay }, {
    code: 'KeyJ',
    ctrl: true,
    shift: false,
    alt: true,
    meta: false,
  });
});

test('Markup, settings wiring, modal guard, and RU i18n are present', () => {
  assert.match(html, /id="shortcuts-modal"/);
  assert.match(html, /id="shortcuts-tabs"/);
  assert.match(html, /id="shortcuts-list"/);
  assert.match(html, /id="btn-reset-shortcuts"/);
  assert.match(html, /id="setting-keyboard-shortcuts"/);
  assert.match(html, /id="btn-edit-global-shortcuts"/);
  assert.match(html, /id="btn-edit-overlay-shortcut"/);
  assert.match(html, /id="overlay-preview-kbd"/);
  assert.match(settingsUi, /byId\('setting-keyboard-shortcuts'\)/);
  assert.match(uiEnhancements, /__jeemRecordingShortcut/);
  assert.match(i18nRu4, /"Press any key\.\.\.":/);
  assert.match(i18nRu4, /"Global \(background\)":/);
  assert.match(i18nRu4, /"Player overlay":/);
});
