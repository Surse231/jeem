import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/social.js', import.meta.url), 'utf8');

async function fixture(ranked, lang = 'ru', meCode = 0) {
  const calls = [];
  const listeners = {};
  let copiedText = '';
  const notice = { textContent: '', dataset: {} };
  const nav = { innerHTML: '' };
  const content = { innerHTML: '', textContent: '' };
  const headerCode = { innerHTML: '' };
  const root = {
    querySelector(sel) {
      if (sel === 'nav') return nav;
      if (sel === '.social-content') return content;
      if (sel === '.social-notice') return notice;
      if (sel === '.sc-header-code') return headerCode;
      return {};
    },
    addEventListener(type, fn) {
      listeners[type] = fn;
    }
  };
  const localStorage = {
    getItem(k) {
      if (k === 'jeem_ui_lang') return lang;
      return null;
    }
  };
  const window = {
    electronAPI: {
      socialIdentity: async () => 'a'.repeat(64),
      saveSocialIdentity: async () => true
    }
  };
  const navigator = {
    clipboard: {
      async writeText(text) { copiedText = text; }
    }
  };
  const env = {
    window,
    navigator,
    localStorage,
    AbortSignal,
    setTimeout,
    clearTimeout,
    FormData: class {
      constructor(form) { this._map = form._data || new Map(); }
      get(k) { return this._map.get(k) ?? ''; }
      has(k) { return this._map.has(k); }
    },
    setInterval() {},
    document: { getElementById: id => (id === 'view-social' ? root : null) },
    fetch: async (url, options) => {
      const { action, args } = JSON.parse(options.body);
      calls.push({ action, args });
      if (action === 'find' || action === 'friends' || action === 'top') {
        return { ok: true, json: async () => ([{ id: 'b28a6050-0000-0000-0000-000000000000', code: 1, nick: 'Friend', relation: 'other', place: 1, seconds: 120, plays: 3 }]) };
      }
      return { ok: true, json: async () => ({ id: 'a28a6050-0000-0000-0000-000000000000', code: meCode, nick: args.nick || 'Test', ranked }) };
    }
  };
  vm.runInNewContext(source, env);
  await new Promise(resolve => setImmediate(resolve));
  return { calls, social: window.JeemSocial, listeners, notice, content, headerCode, getCopied: () => copiedText };
}

test('The cloud receives no listening data before opt-in', async () => {
  const { calls, social } = await fixture(false);
  for (let i = 0; i < 100; i++) social.listen(1, i === 29);
  assert.deepEqual(calls, [{ action: 'me', args: {} }]);
});

test('Only durations and play counts leave the player after opt-in', async () => {
  const { calls, social } = await fixture(true);
  for (let i = 0; i < 30; i++) social.listen(1, i === 29);
  assert.deepEqual(calls[1], { action: 'listen', args: { seconds: 30, plays: 1 } });
  assert.equal(calls.length, 2);
});

test('Sequential userCode renders #0 without falsy fallback, copies #0, and searches 1-digit codes', async () => {
  const { calls, social, listeners, notice, content, headerCode, getCopied } = await fixture(false, 'ru', 0);

  assert.equal(social.userCode({ id: 'a28a6050-1111', code: 0 }), '0');
  assert.equal(social.userCode({ id: 'b28a6050-1111', code: 1 }), '1');
  assert.equal(social.userCode({ id: 'c28a6050-1111', code: 42 }), '42');
  assert.equal(social.userCode({ id: 'a28a6050-1111' }), 'a28a6050');

  await social.open();
  assert.match(headerCode.innerHTML, /#0<\/b>/);

  // Copy friend code button copies "#0"
  const feedback = { textContent: '' };
  const copyBtn = {
    dataset: { action: 'copy-code' },
    disabled: false,
    querySelector: () => feedback
  };
  await listeners.click({ target: { closest: () => copyBtn } });
  assert.equal(getCopied(), '#0');
  clearTimeout(copyBtn.feedbackTimer);

  // Single-digit search ("0" and "#0") reaches RPC, while 1-letter text ("a") is blocked locally
  const submitBtn = { disabled: false };
  const makeFindForm = q => ({
    dataset: { form: 'find' },
    _data: new Map([['query', q]]),
    querySelector: () => submitBtn
  });

  const before = calls.length;
  await listeners.submit({ preventDefault() {}, target: makeFindForm('a') });
  assert.equal(calls.length, before);
  assert.match(notice.textContent, /минимум 2 символа/i);

  await listeners.submit({ preventDefault() {}, target: makeFindForm('0') });
  assert.deepEqual(calls.at(-1), { action: 'find', args: { query: '0' } });
  assert.match(content.innerHTML, /#1<\/small>/);

  await listeners.submit({ preventDefault() {}, target: makeFindForm('#0') });
  assert.deepEqual(calls.at(-1), { action: 'find', args: { query: '#0' } });
});

test('cleanNick normalizes whitespace and Unicode NFC without stripping control chars', async () => {
  const { social } = await fixture(false);
  assert.equal(social.cleanNick('  DJ\u00A0\t  Max  '), 'DJ Max');
  assert.equal(social.cleanNick('e\u0301clair'), 'éclair');
});

test('checkNick rejects invalid lengths, invisible/bidi/Zalgo characters, and symbol-only spam', async () => {
  const { social } = await fixture(false);
  assert.equal(social.checkNick(''), 'nick_length');
  assert.equal(social.checkNick('A'), 'nick_length');
  assert.equal(social.checkNick('   x   '), 'nick_length');
  assert.equal(social.checkNick('a'.repeat(33)), 'nick_length');

  assert.equal(social.checkNick('Max\u200BWave'), 'nick_chars');
  assert.equal(social.checkNick('Max\u202EWave'), 'nick_chars');
  assert.equal(social.checkNick('Max\nWave'), 'nick_chars');
  assert.equal(social.checkNick('\uFEFFMax'), 'nick_chars');
  assert.equal(social.checkNick('Z\u0300\u0301\u0302algo'), 'nick_chars');
  assert.equal(social.checkNick('Тест\u0489'), 'nick_chars');
  assert.equal(social.checkNick('___'), 'nick_chars');
  assert.equal(social.checkNick('...---...'), 'nick_chars');
  assert.equal(social.checkNick('Max______Wave'), 'nick_chars');
});

test('checkNick blocks URLs, domains, invite links, and contact spam', async () => {
  const { social } = await fixture(false);
  const blockedLinks = [
    'https://evil.example',
    'www.spam.com',
    't.me/jeem_drops',
    't . me / promo',
    'discord.gg/abc123',
    'vk.cc/12345',
    'casino777.ru',
    'free-bets.cоm', // Cyrillic "о" homoglyph
    'казино.рф',
    'tg: @buy_beats',
    'тг @spam_bot',
    'promo@shop.net'
  ];
  for (const nick of blockedLinks) {
    assert.equal(social.checkNick(nick), 'nick_link', `Expected nick_link for "${nick}"`);
  }
});

test('checkNick blocks reserved & impersonation names including homoglyphs, spacing, and User #0 spoofing', async () => {
  const { social } = await fixture(false);
  const reserved = [
    'Admin',
    'Аdmin', // Cyrillic А
    '4dmin',
    'A.D.M.I.N',
    'Admin123',
    '[MOD] Alex',
    'Moderator',
    'Модератор',
    'Администратор',
    'Техподдержка',
    'Jeem',
    'Jееm', // Cyrillic е
    'J33m',
    'J E E M',
    'Jeem Official',
    'Official Jeem',
    'Jeem Support',
    'Jeem_Team',
    'Devsize',
    'Support',
    'System',
    'User #0',
    'User #12'
  ];
  for (const nick of reserved) {
    assert.equal(social.checkNick(nick), 'nick_reserved', `Expected nick_reserved for "${nick}"`);
  }
});

test('checkNick blocks Russian & English profanity, slurs, leetspeak, split tokens, and masked forms', async () => {
  const { social } = await fixture(false);
  const profane = [
    'хуй',
    'хyй', // Latin y
    'хууууй',
    'х у й',
    'DJ х.у.й Beats',
    'х*й',
    'п13д@',
    'п_и_з_д_а',
    'п*зда',
    'xXпиздаXx',
    'pizda',
    'блядь',
    'б л я',
    'бл*дь',
    'blyat',
    'еблан',
    'е6лан',
    'e6lan',
    'ЕБЛАH', // Latin H
    'DJ еб лан',
    'долбоеб',
    'уебок',
    'сука',
    'сyкa',
    'cyka',
    'пiд0p',
    'пидарас',
    'шлюха',
    'shluha',
    'гандон',
    'ГАHДОH',
    'мудак',
    'залупа',
    'fuck',
    'fuuuuck',
    'f u c k',
    'xX_f-u-c-k_Xx',
    'f*ck',
    'fvck',
    'b1tch',
    'b*tch',
    'sh*t',
    'bullshit',
    'asshole',
    'ass',
    'a55',
    'a 5 5',
    'cunt',
    'whore',
    'n1gg3r',
    'niiiigggger',
    'n i g g a',
    'f4gg0t',
    'Max 1488'
  ];
  for (const nick of profane) {
    assert.equal(social.checkNick(nick), 'nick_profane', `Expected nick_profane for "${nick}"`);
  }
});

test('checkNick allows legitimate names, Scunthorpe words, music terms, and numeric tags', async () => {
  const { social } = await fixture(false);
  const valid = [
    'Максим',
    'Глеб',
    'Глеб Ланской',
    'Глеб Ляхов',
    'Себастьян',
    'Корабля',
    'Сабля',
    'Барсук',
    'Мандарин',
    'Мандолина',
    'Команда',
    'Велосипед',
    'Энциклопедия',
    'Скипидар',
    'Шлюпка',
    'Парикмахер',
    'Хлеба и Зрелищ',
    'Неба Край',
    'Учеба',
    'Basshead',
    'Drum & Bass',
    'Classic',
    'Cassette',
    'Analog',
    'Nightwave',
    'Knight',
    'Enigma',
    'Titan',
    'Grape',
    'Raccoon',
    'Spicy',
    'Cool As Ice',
    'System Of A Down',
    'Modern Talking',
    'Badminton',
    'Suki Waterhouse',
    'Dr.Dre',
    'Last.fm',
    'DJ - Max 🎵',
    'User',
    'Max 455',
    'Agent 717',
    'Wave 2026'
  ];
  for (const nick of valid) {
    assert.equal(social.checkNick(nick), null, `Expected valid (null) for "${nick}", got "${social.checkNick(nick)}"`);
  }
});

test('Profile submit blocks prohibited nicknames on client without sending RPC', async () => {
  const { calls, listeners, notice } = await fixture(false, 'ru');
  const beforeCount = calls.length;
  const errBox = { textContent: '' };
  const nickInput = {
    value: '  Jееm Official  ',
    attrs: {},
    setAttribute(k, v) { this.attrs[k] = v; },
    removeAttribute(k) { delete this.attrs[k]; },
    focus() { this.focused = true; }
  };
  const submitBtn = { disabled: false };
  const form = {
    dataset: { form: 'profile' },
    _data: new Map([['nick', nickInput.value]]),
    querySelector(sel) {
      if (sel.includes('button')) return submitBtn;
      if (sel === 'input[name="nick"]') return nickInput;
      if (sel === '[data-nick-error]') return errBox;
      return null;
    }
  };
  await listeners.submit({ preventDefault() {}, target: form });
  assert.equal(calls.length, beforeCount);
  assert.equal(nickInput.value, 'Jееm Official');
  assert.equal(nickInput.attrs['aria-invalid'], 'true');
  assert.match(errBox.textContent, /зарезервирован/i);
  assert.match(notice.textContent, /зарезервирован/i);
  assert.equal(submitBtn.disabled, false);
});
