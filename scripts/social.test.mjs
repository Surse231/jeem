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
      if (String(url).includes('api.github.com/repos/Surse231/jeem/releases')) {
        calls.push({ action: 'github_releases', args: {} });
        return {
          ok: true,
          json: async () => ([
            {
              tag_name: 'v0.6.9',
              draft: false,
              published_at: '2026-12-17T22:40:10Z',
              assets: [
                { name: 'Jeem_0.6.9_x64-setup.exe', download_count: 14 },
                { name: 'latest.json', download_count: 35 }
              ]
            },
            {
              tag_name: 'v0.6.8',
              draft: false,
              published_at: '2026-12-16T21:27:29Z',
              assets: [
                { name: 'Jeem_0.6.8_x64-setup.exe', download_count: 28 },
                { name: 'latest.json', download_count: 50 }
              ]
            },
            {
              tag_name: 'v0.7.0-draft',
              draft: true,
              published_at: '2026-12-18T00:00:00Z',
              assets: [
                { name: 'Jeem_0.7.0_x64-setup.exe', download_count: 99 }
              ]
            }
          ])
        };
      }
      const { action, args } = JSON.parse(options.body);
      calls.push({ action, args });
      if (action === 'admin') {
        return {
          ok: true,
          json: async () => ({
            summary: { total: 3, ranked: 1, unranked: 2, shared: 1, active_7d: 3, total_seconds: 3660, total_plays: 42 },
            users: [
              { id: 'c1345250-0000-0000-0000-000000000000', code: 0, nick: 'Surse', ranked: true, share_profile: true, seconds: 3660, plays: 42, friends_count: 2, relation: 'self', checkpoint: '2026-12-18T10:00:00Z' },
              { id: 'a28a6050-0000-0000-0000-000000000000', code: 1, nick: 'л', ranked: false, share_profile: false, seconds: 0, plays: 0, friends_count: 1, relation: 'friend', checkpoint: '2026-12-17T18:00:00Z' },
              { id: 'af54248e-0000-0000-0000-000000000000', code: 2, nick: 'R0sen', ranked: false, share_profile: false, seconds: 0, plays: 0, friends_count: 1, relation: 'friend', checkpoint: '2026-12-16T12:00:00Z' }
            ]
          })
        };
      }
      if (action === 'find' || action === 'friends' || action === 'top') {
        return { ok: true, json: async () => ([{ id: 'b28a6050-0000-0000-0000-000000000000', code: 1, nick: 'Friend', relation: 'other', place: 1, seconds: 120, plays: 3 }]) };
      }
      return { ok: true, json: async () => ({ id: 'c1345250-0000-0000-0000-000000000000', code: meCode, nick: args.nick || 'Test', ranked }) };
    }
  };
  vm.runInNewContext(source, env);
  await new Promise(resolve => setImmediate(resolve));
  return { calls, social: window.JeemSocial, listeners, notice, nav, content, headerCode, getCopied: () => copiedText };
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
  assert.doesNotMatch(content.innerHTML, /\(#0,\s*#1/);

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

test('Owner overview (#0) displays installer downloads and all accounts including unranked, while staying hidden from non-owners', async () => {
  // 1. Regular user (#1) never sees the admin tab and cannot open it
  const regular = await fixture(false, 'ru', 1);
  await regular.social.open();
  assert.doesNotMatch(regular.nav.innerHTML, /data-id="admin"/);
  await regular.listeners.click({
    target: { closest: () => ({ dataset: { action: 'tab', id: 'admin' }, disabled: false }) }
  });
  assert.equal(regular.calls.some(c => c.action === 'admin' || c.action === 'github_releases'), false);

  // 2. Owner (#0) sees the "Обзор Jeem" tab, installer downloads (14 + 28 = 42, ignoring drafts & latest.json), and unranked accounts
  const owner = await fixture(true, 'ru', 0);
  await owner.social.open();
  assert.match(owner.nav.innerHTML, /data-id="admin"/);

  await owner.listeners.click({
    target: { closest: () => ({ dataset: { action: 'tab', id: 'admin' }, disabled: false }) }
  });
  assert.equal(owner.calls.some(c => c.action === 'admin'), true);
  assert.equal(owner.calls.some(c => c.action === 'github_releases'), true);
  assert.match(owner.content.innerHTML, /<strong>42<\/strong>/, 'Should sum 14 + 28 installer downloads');
  assert.match(owner.content.innerHTML, /v0\.6\.9: 14 скач\./);
  assert.match(owner.content.innerHTML, /<strong>л<\/strong>/);
  assert.match(owner.content.innerHTML, /<strong>R0sen<\/strong>/);
  assert.match(owner.content.innerHTML, /Вне рейтинга/);

  // Filter strictly to unranked accounts
  await owner.listeners.click({
    target: { closest: () => ({ dataset: { action: 'admin-filter', id: 'unranked' }, disabled: false }) }
  });
  assert.doesNotMatch(owner.content.innerHTML, /<strong>Surse<\/strong>/);
  assert.match(owner.content.innerHTML, /<strong>л<\/strong>/);
  assert.match(owner.content.innerHTML, /<strong>R0sen<\/strong>/);

  // Expand per-version GitHub download breakdown
  await owner.listeners.click({
    target: { closest: () => ({ dataset: { action: 'admin-releases', id: '' }, disabled: false }) }
  });
  assert.match(owner.content.innerHTML, /<strong>v0\.6\.8<\/strong>/);
  assert.match(owner.content.innerHTML, /28 скач\./);
});
