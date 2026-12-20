import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../web/src/renderer/social.js', import.meta.url), 'utf8');

async function fixture(ranked, lang = 'ru', meCode = 0, extra = {}) {
  const calls = [];
  const listeners = {};
  const winListeners = {};
  const storage = new Map([['jeem_ui_lang', lang], ...(extra.storage || [])]);
  let copiedText = '';
  let currentMeAvatar = extra.meAvatar ?? '';
  let currentMeBanner = extra.meBanner ?? '';
  let peerBannerMap = new Map(Object.entries(extra.peerBanners || {}));
  const notice = { textContent: '', dataset: {} };
  const nav = { innerHTML: '' };
  const content = { innerHTML: '', textContent: '' };
  const headerCode = { innerHTML: '' };
  const root = {
    classList: { contains: c => c === 'active' },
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
      return storage.has(k) ? storage.get(k) : null;
    },
    setItem(k, v) {
      storage.set(k, String(v));
    },
    removeItem(k) {
      storage.delete(k);
    }
  };
  const window = {
    addEventListener(type, fn) {
      winListeners[type] = fn;
    },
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
    Image: class {
      constructor() {
        this.width = 1600;
        this.height = 600;
      }
      async decode() {}
    },
    document: {
      hidden: false,
      getElementById: id => (id === 'view-social' ? root : null),
      createElement: tag => {
        if (tag === 'canvas') {
          return {
            width: 0,
            height: 0,
            getContext: () => ({ drawImage() {} }),
            toDataURL: (mime) => mime === 'image/webp'
              ? 'data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA='
              : 'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/'
          };
        }
        return {};
      }
    },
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
      if (action === 'peer') {
        const pBanner = peerBannerMap.has(args.peer) ? peerBannerMap.get(args.peer) : '';
        return {
          ok: true,
          json: async () => ({
            id: args.peer,
            code: 2,
            nick: 'R0sen',
            avatar: '',
            banner: pBanner,
            relation: 'friend',
            ranked: true,
            share_profile: false,
            friends_count: 1
          })
        };
      }
      if (action === 'find' || action === 'friends' || action === 'top') {
        return { ok: true, json: async () => ([{ id: 'b28a6050-0000-0000-0000-000000000000', code: 1, nick: 'Friend', relation: 'other', place: 1, seconds: 120, plays: 3 }]) };
      }
      if (action === 'profile') {
        if (typeof args.avatar === 'string') currentMeAvatar = args.avatar;
        if (typeof args.banner === 'string') currentMeBanner = args.banner;
      }
      const meResp = {
        id: 'c1345250-0000-0000-0000-000000000000',
        code: meCode,
        nick: args.nick || 'Test',
        avatar: currentMeAvatar,
        ranked
      };
      if (!extra.omitBannerField) meResp.banner = currentMeBanner;
      return { ok: true, json: async () => meResp };
    }
  };
  vm.runInNewContext(source, env);
  await new Promise(resolve => setImmediate(resolve));
  return { calls, social: window.JeemSocial, listeners, winListeners, storage, peerBannerMap, notice, nav, content, headerCode, getCopied: () => copiedText };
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

test('Avatars and banners sync automatically without checkboxes, render in peer profiles, and block unsafe URLs', async () => {
  const validWebp = 'data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=';
  const validJpeg = 'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/';
  const samplePng = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';

  const fx = await fixture(true, 'ru', 0, {
    storage: [
      ['jeem_user_avatar', samplePng],
      ['jeem_user_banner', samplePng]
    ],
    peerBanners: {
      'af54248e-0000-0000-0000-000000000000': validWebp,
      'evil-svg-0000-0000-0000-000000000000': 'data:image/svg+xml;base64,PHN2Zz48c2NyaXB0PmFsZXJ0KDEpPC9zY3JpcHQ+PC9zdmc+',
      'evil-http-000-0000-0000-000000000000': 'http://127.0.0.1:38472/api/clear-offline-library'
    }
  });
  await new Promise(resolve => setImmediate(resolve));

  // 1. Existing local avatar and banner sync automatically on startup without any user clicks
  const autoSyncCall = fx.calls.find(c => c.action === 'profile');
  assert.ok(autoSyncCall, 'Local avatar and banner should auto-sync on boot');
  assert.equal(autoSyncCall.args.avatar, validJpeg);
  assert.equal(autoSyncCall.args.banner, validWebp);

  await fx.social.open();

  // 2. My Profile displays the synced avatar & banner and has NO avatar/banner checkboxes
  await fx.listeners.click({
    target: { closest: () => ({ dataset: { action: 'tab', id: 'profile' }, disabled: false }) }
  });
  assert.match(fx.content.innerHTML, /class="sc-peer-banner has-img"/);
  assert.doesNotMatch(fx.content.innerHTML, /name="avatar"|name="clear"|name="banner"|name="clear_banner"|data-action="sync-banner"/);

  // 3. Viewing R0sen's profile renders his custom cloud banner image instead of default wave SVG
  await fx.listeners.click({
    target: { closest: () => ({ dataset: { action: 'peer', id: 'af54248e-0000-0000-0000-000000000000' }, disabled: false }) }
  });
  assert.match(fx.content.innerHTML, /class="sc-peer-banner has-img"/);
  assert.match(fx.content.innerHTML, /class="sc-peer-banner-img"[^>]*src="data:image\/webp;base64,/);

  // 4. Unsafe SVG or loopback/external HTTP banner strings are rejected and fall back to wave SVG
  for (const badId of ['evil-svg-0000-0000-0000-000000000000', 'evil-http-000-0000-0000-000000000000']) {
    await fx.listeners.click({
      target: { closest: () => ({ dataset: { action: 'peer', id: badId }, disabled: false }) }
    });
    assert.doesNotMatch(fx.content.innerHTML, /sc-peer-banner-img/);
    assert.doesNotMatch(fx.content.innerHTML, /127\.0\.0\.1|image\/svg\+xml/);
    assert.match(fx.content.innerHTML, /<svg viewBox="0 0 1100 180"/);
  }

  // 5. Resetting banner or avatar in Jeem's main profile automatically clears it in the cloud too
  fx.storage.delete('jeem_user_banner');
  await fx.winListeners['jeem:profilemediachange']({ detail: { key: 'jeem_user_banner', reset: true } });
  assert.equal(fx.calls.at(-1).action, 'profile');
  assert.equal(fx.calls.at(-1).args.banner, '');

  fx.storage.delete('jeem_user_avatar');
  await fx.winListeners['jeem:profilemediachange']({ detail: { key: 'jeem_user_avatar', reset: true } });
  assert.equal(fx.calls.at(-1).action, 'profile');
  assert.equal(fx.calls.at(-1).args.avatar, '');

  fx.storage.set('jeem_user_avatar', samplePng);
  fx.storage.set('jeem_user_banner', samplePng);
  const media = fx.winListeners['jeem:profilemediachange'];
  await media({ detail: { key: 'jeem_user_avatar', changes: { jeem_user_avatar:false, jeem_user_banner:false } } });
  assert.equal(fx.calls.at(-1).args.avatar, validJpeg);
  assert.equal(fx.calls.at(-1).args.banner, validWebp);
  const saving = media({ detail: { key: 'jeem_user_avatar', reset: false } });
  fx.storage.delete('jeem_user_avatar');
  fx.storage.delete('jeem_user_banner');
  await media({ detail: { key: 'jeem_user_avatar', changes: { jeem_user_avatar:true, jeem_user_banner:true } } });
  await saving;
  assert.equal(fx.calls.at(-1).args.avatar, '');
  assert.equal(fx.calls.at(-1).args.banner, '');
});
