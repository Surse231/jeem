(() => {
  'use strict';
  const root = document.getElementById('view-social');
  const nav = root.querySelector('nav'), content = root.querySelector('.social-content');
  const notice = root.querySelector('.social-notice');
  const headerCode = root.querySelector('.sc-header-code');
  const api = 'https://lwaandxqmdjjxzmaeamn.supabase.co/rest/v1/rpc/jeem_social';
  const apikey = 'sb_publishable_wErODNtnD3lLpYpe2z-v_g_1pn-39hs';
  const keyPattern = /^[a-f0-9]{64}$/;
  const avatarPattern = /^data:image\/jpeg;base64,[a-zA-Z0-9+/=]+$/;
  const bannerPattern = /^data:image\/(jpeg|webp);base64,[a-zA-Z0-9+/=]+$/;
  const localDataImgPattern = /^data:image\/(png|jpe?g|webp|gif);base64,[a-zA-Z0-9+/=]+$/i;
  const MAX_BANNER_LEN = 65536;
  const TARGET_BANNER_LEN = 60000;
  const PEER_CACHE_MS = 60_000;
  const SHOWCASE_INTERVAL_MS = 5 * 60_000;
  const POLL_INTERVAL_MS = 60_000;
  const GH_RELEASES_API = 'https://api.github.com/repos/Surse231/jeem/releases?per_page=100';
  const GH_CACHE_MS = 5 * 60_000;
  const ADMIN_PAGE_SIZE = 250;
  const ALLOWED_TRACK_PLATFORMS = new Set(['ytmusic', 'youtube', 'soundcloud']);
  const ALLOWED_TRACK_HOSTS = new Set([
    'youtube.com', 'www.youtube.com', 'm.youtube.com', 'music.youtube.com', 'youtu.be',
    'soundcloud.com', 'www.soundcloud.com', 'm.soundcloud.com', 'on.soundcloud.com'
  ]);

  let key = '', me, tab = 'friends', period = 'month', generation = 0;
  let viewingPeer = null, peerReturnTab = 'friends', peerData = null;
  let seconds = 0, plays = 0, sendingStats = false, lastSync = 0;
  let lastShowcaseSync = 0, lastShowcaseSig = '', syncingShowcase = false;
  let syncingMedia = false, lastSyncedMediaSig = '';
  let pendingMedia = null;
  let pollTimer = 0, pollInFlight = false, lastPollAt = 0;
  let ghCache = { at: 0, data: null };
  let adminState = { summary: null, users: [], gh: null, filter: 'all', search: '', releasesOpen: false };
  const peerCache = new Map();

  const esc = value => String(value ?? '').replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
  const safeInt = value => Math.max(0, Math.trunc(Number(value) || 0));

  function parseHttpsExternalUrl(raw) {
    if (typeof raw !== 'string') return null;
    const trimmed = raw.trim();
    if (!trimmed || trimmed.length > 2048 || /[\u0000-\u001f\u007f]/.test(trimmed)) return null;
    let protocol = '', hostname = '', username = '', password = '', href = '';
    if (typeof URL === 'function') {
      try {
        const u = new URL(trimmed);
        protocol = u.protocol;
        hostname = u.hostname;
        username = u.username;
        password = u.password;
        href = u.href;
      } catch {
        return null;
      }
    } else {
      const m = trimmed.match(/^(https:)\/\/([^/?#@]+)(?:[/?#].*)?$/i);
      if (!m) return null;
      protocol = m[1].toLowerCase();
      hostname = m[2].replace(/:\d+$/, '');
      href = trimmed;
    }
    if (protocol !== 'https:' || username || password) return null;
    const h = String(hostname || '').trim().toLowerCase().replace(/\.$/, '');
    if (!h) return null;
    if (h === 'localhost' || h.endsWith('.localhost') || h.endsWith('.local') || h.endsWith('.internal') || h.endsWith('.home.arpa')) {
      return null;
    }
    if (h.startsWith('[') || h.includes(':')) {
      const v6 = h.replace(/^\[|\]$/g, '');
      if (
        v6 === '::1' || v6 === '::' || /^(0+:){7}0*1$/.test(v6) || /^(0+:){7}0+$/.test(v6) ||
        v6.startsWith('::ffff:') || /^f[cd][0-9a-f]{2}:/.test(v6) || /^fe[89ab][0-9a-f]:/.test(v6) ||
        v6.startsWith('64:ff9b:') || v6.startsWith('2002:') || v6.startsWith('2001:db8:') ||
        v6.startsWith('2001:0:') || v6.startsWith('2001::')
      ) {
        return null;
      }
      return { hostname: h, href };
    }
    const ipv4 = h.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
    if (ipv4) {
      const a = Number(ipv4[1]), b = Number(ipv4[2]), c = Number(ipv4[3]), d = Number(ipv4[4]);
      if (a > 255 || b > 255 || c > 255 || d > 255) return null;
      if (a === 127 || a === 10 || a === 0 || a >= 224) return null;
      if (a === 169 && b === 254) return null;
      if (a === 192 && b === 168) return null;
      if (a === 172 && b >= 16 && b <= 31) return null;
      if (a === 100 && b >= 64 && b <= 127) return null;
      return { hostname: h, href };
    }
    if (!h.includes('.') || /^\d+$/.test(h) || /^0x[0-9a-f]+$/i.test(h)) return null;
    return { hostname: h, href };
  }

  function cleanExternalImgUrl(raw) {
    if (typeof raw !== 'string') return '';
    const trimmed = raw.trim();
    if (!trimmed) return '';
    if (trimmed.length <= 65536 && localDataImgPattern.test(trimmed)) return trimmed;
    if (typeof window?.jeemSafeImageUrl === 'function') {
      return window.jeemSafeImageUrl(trimmed, { externalOnly: true });
    }
    const parsed = parseHttpsExternalUrl(trimmed);
    return parsed ? parsed.href : '';
  }

  const safeImg = url => {
    const clean = cleanExternalImgUrl(url);
    return clean ? esc(clean) : '';
  };

  function sanitizePeerTrack(raw) {
    if (!raw || typeof raw !== 'object') return null;
    const title = String(raw.title || '').trim().slice(0, 200);
    if (!title) return null;
    const artist = String(raw.artist || '').trim().slice(0, 200);
    const rawPlat = String(raw.platform || '').trim().toLowerCase();
    const platform = ALLOWED_TRACK_PLATFORMS.has(rawPlat) ? rawPlat : 'ytmusic';
    const rawId = String(raw.id || '').trim();
    const id = (rawId.length <= 80 && !/^[\\/]|^[a-zA-Z]:|^file:|^local_|[\u0000-\u001f\u007f]/i.test(rawId)) ? rawId : '';
    let url = '';
    if (typeof raw.url === 'string' && raw.url.length <= 320) {
      const parsed = parseHttpsExternalUrl(raw.url);
      if (parsed && ALLOWED_TRACK_HOSTS.has(parsed.hostname)) {
        url = parsed.href;
      }
    }
    const thumb = cleanExternalImgUrl(raw.thumb || raw.thumbnail || '');
    return { id, title, artist, platform, url, thumb, thumbnail: thumb };
  }

  const getLS = k => (typeof localStorage !== 'undefined' && typeof localStorage.getItem === 'function' ? localStorage.getItem(k) : null);
  const isRu = () => getLS('jeem_ui_lang') === 'ru';
  const tr = (ru, en) => (isRu() ? ru : en);

  const makeTranslator = (from, to) => {
    const map = new Map();
    const f = Array.from(from), t = Array.from(to);
    for (let i = 0; i < f.length; i++) map.set(f[i], t[i]);
    return str => {
      let out = '';
      for (const ch of str) out += map.get(ch) ?? ch;
      return out;
    };
  };

  const SPACE_RUN_RE = /[ \t\u00a0\u2000-\u200a\u202f\u205f\u3000]+/g;
  const BAD_CHAR_RE = /[\u0000-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\u2800\u3164\ufeff\uffa0\ufff0-\uffff\u{e0000}-\u{e01ef}]/u;
  const ZALGO_BLOCK_RE = /[\u0483-\u0489\u20d0-\u20ff]/u;
  const COMBINING_STACK_RE = /[\u0300-\u036f\u1ab0-\u1aff\u1dc0-\u1dff\ufe20-\ufe2f]{2,}/u;
  const COMBINING_GLOBAL_RE = /[\u0300-\u036f\u1ab0-\u1aff\u1dc0-\u1dff\ufe20-\ufe2f]/gu;
  const HAS_ALNUM_RE = /[\p{L}\p{N}]/u;
  const SYMBOL_SPAM_RE = /[^\p{L}\p{N}]{6,}/u;
  const PURE_DIGITS_RE = /^[0-9]+$/;
  const SPOOF_USER_CODE_RE = /^user\s*#\s*[0-9]+$/;

  const LINK_PROTO_RE = /(https?:\/\/|ftp:\/\/|tg:\/\/|www\.)/;
  const LINK_EMAIL_RE = /[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}/;
  const LINK_INVITE_RE = /(^|[^a-zа-я0-9])(t\s*\.\s*me|telegram\s*\.\s*(me|org)|discord\s*\.\s*(gg|com)|discordapp\s*\.\s*com|vk\s*\.\s*(com|ru|cc|me)|tiktok\s*\.\s*com|youtu\s*\.\s*be|youtube\s*\.\s*com|twitch\s*\.\s*tv|instagram\s*\.\s*com|onlyfans\s*\.\s*com|pornhub\s*\.\s*com|xvideos\s*\.\s*com|bit\s*\.\s*ly|cutt\s*\.\s*ly|tinyurl\s*\.\s*com)($|[^a-zа-я0-9])/;
  const LINK_HANDLE_RE = /(^|[^a-zа-я0-9])(tg|тг|телеграм|telegram|discord|дискорд)\s*[:=-]?\s*@[a-z0-9_]{3,}/;
  const LINK_DOMAIN_RE = /[a-z0-9-]{2,}\.(com|ru|net|org|io|gg|xyz|online|site|store|shop|club|info|biz|su|ua|kz|by|app|dev|link|click|top|bet|casino|porn|xxx)($|[^a-zа-я0-9])/;
  const LINK_IDN_RE = /[a-zа-я0-9-]{2,}\.(рф|ру|ком|нет|орг)($|[^a-zа-я0-9])/;

  const RES_TAG_RE = /[\[(<]\s*(mod|мод|staff|dev)\s*[\])>]/;
  const RES_EN_WHOLE_RE = /^(jeem|support|tech ?support|system|root|console|automod|moderator|moder|admin|administrator|sysadmin|devsize)[0-9]*$/;
  const RES_EN_TOK_RE = /(^| )(admin|administrator|sysadmin|moder|moderator|modteam|techsupport|devsize)[0-9]*($| )/;
  const RES_EN_JEEM_A_RE = /(^| )jeem (official|admin|mod|moderator|support|team|staff|bot|dev|owner|system|verified|music|player|app|community)($| )/;
  const RES_EN_JEEM_B_RE = /(^| )(official|admin|mod|moderator|support|team|staff|verified) jeem($| )/;
  const RES_EN_LEET_END_RE = /(^| )(admin|administrator|sysadmin|moder|moderator|modteam|techsupport|devsize)$/;
  const RES_EN_COMPACT_RE = /^(jeem|admin|administrator|moderator|devsize|techsupport|support|moder|system|root|staff)(official|team|bot|staff|support)?[0-9]*$/;

  const RES_RU_WHOLE_RE = /^(джим|поддержка|тех ?поддержка|саппорт|система|админ|администратор|модер|модератор|разработчик)[0-9]*$/;
  const RES_RU_TOK_RE = /(^| )(админ|администратор|модер|модератор|техподдержка|саппорт)[0-9]*($| )/;
  const RES_RU_JEEM_RE = /(^| )джим (официальный|админ|модератор|поддержка|команда|бот)($| )/;
  const RES_RU_LEET_END_RE = /(^| )(админ|администратор|модер|модератор|техподдержка|саппорт)$/;
  const RES_RU_COMPACT_RE = /^(админ|администратор|модератор|техподдержка|джим)[0-9]*$/;

  const CODE_1488_RE = /(^|[^0-9])1488($|[^0-9])/;
  const MASKED_RU_RE = /(^|[^а-я])(х\*+[йяеи][а-я]*|п\*+зд[а-я]*|пи\*+д[а-я]*|бл\*+([дт][а-я]*)?|еб\*+[лтн][а-я]*|с\*+к[аиу])($|[^а-я])/;
  const MASKED_EN_RE = /(^|[^a-z])(f\*+ck[a-z]*|sh\*+t(s|ty|head)?|b\*+tch(es)?|c\*+nts?|n\*+gg(er|a)s?|p\*+zd[a-z]*)($|[^a-z])/;

  const RU_SUB_RE = /(пизд|хуесос|хуйл|долбоеб|уеб(ок|ан|ищ)|еблан|ебанат|ебану|гандон|гондон|залуп|шлюх|муд(ак|ач|ил)|шалав|проститут|мандовош|спизд|распизд)/;
  const RU_PID_RE = /пид(ор|ар)/;
  const RU_SKIPIDAR_RE = /скипидар/;
  const RU_WORD_RE = /^((на|по|о|а|об|от|за|до|ни|не)?ху(й|я|е|и|л[ие])|бля([дт]|дина|дство|ди|ть)?|(о|вы|про)?бля[дт].*|еб(а[лтнршк]|ну|лан|ло|льник|лы|уч|ущ|ут|ись|ите|ем|ешь|ет|ля|ня|ок|ки|ищ).*|еб(у|и|ал|ать|пт|т)|([вб]ы|до|за|на|объ?|отъ?|пере|подъ?|про|разъ?|съ|у)еб(а|ну|ок|ки|лан|ло|ищ|уч|ут|ет|ешь|ись|ыва|л|$).*|себа(ть|л).*|пздц|сук(а|и|ой|у)|суч(ка|ки|ар|еныш).*|пид(ор|ар|р).*|пед(ик|рил).*|манд(а|у|ой|е)|дроч(ер|ун|ить|ил).*|сперм.*|минет|елда|анал|гитлер|свастик.*|нигер(ы|ов)?)$/;
  const RU_JOIN_START_RE = /^(пизд|хуесос|хуйл|долбоеб|уеб(ок|ан|ищ)|еблан|ебанат|ебану|пид(ор|ар|р)|гандон|гондон|залуп|шлюх|муд(ак|ач|ил)|шалав|проститут|мандовош|спизд|распизд)/;
  const RU_JOIN_WORD_RE = /^((на|по|о|а|об|от|за|до|ни|не)?ху(й|я|е|и|л[ие])|бля([дт]|дина|дство|ди|ть)?|(о|вы|про)?бля[дт].*|еб(а[лтнршк]|ну|лан|ло|льник|лы|уч|ущ|ут|ись|ите|ем|ешь|ет|ля|ня|ок|ки|ищ).*|еб(у|и|ал|ать|пт|т)|([вб]ы|до|за|на|объ?|отъ?|пере|подъ?|про|разъ?|съ|у)еб(а|ну|ок|ки|лан|ло|ищ|уч|ут|ет|ешь|ись|ыва|л|$).*|себа(ть|л).*|пздц|сук(а|и|ой|у)|суч(ка|ки|ар|еныш).*|пед(ик|рил).*|манд(а|у|ой|е)|дроч(ер|ун|ить|ил).*|сперм.*|минет|елда|анал|гитлер|свастик.*|нигер(ы|ов)?)$/;
  const RU_NIG_RE = /^ниг+ер(ы|ов)?$/;

  const EN_SUB2_RE = /(ni{1,2}gg+(er|a)|fagg+ot|asshole|arsehole|jackass|dumbass|bullshit|dipshit|shithead|pussy)/;
  const EN_WORD2_RE = /^(ass|asses|fags?|pussies|tits|titties|coon|coons)$/;
  const EN_SUB1_RE = /(fuck|fvck|phuck|bitch|biatch|whore|dickhead|cocksuck|blowjob|handjob|cumshot|pornhub|xvideos|pizd|huesos|khuesos|huilo|dolboeb|uebok|ueban|eblan|ebanat|ebanut|pidor|pidaras|gandon|gondon|zalup|mudak|mudil|shluh|shlyuh|shalav)/;
  const EN_WORD1_RE = /^(fuk(er|in|ing)?|fck(er|ing)?|btch|cunts?|shits?|shit(y|er|ing)|dicks?|cocks?|sluts?|tit|cum|cuming|penis|vagina|rapist|rape|kikes?|chinks?|retards?|hitler|nazi|swastika|(na|po|o|a)?(huy|hui|xuy|xui|khuy|khui)(nya|lo)?|blya([dt]|dina|dstvo)?|(vy|do|za|na|ot|pro|raz|s|u)?eb(al|at|alo|lo|lya)|suk(a|oy)|cyk[ai]|suchk[ai]|pedik)$/;
  const EN_JOIN2_RE = /^(ni{1,2}gg+(er|a)|fagg+ot|asshole|arsehole|jackass|dumbass|bullshit|dipshit|shithead|pussy)/;
  const EN_JOIN1_RE = /^(fuck|fvck|phuck|bitch|biatch|whore|dickhead|cocksuck|blowjob|handjob|cumshot|pornhub|xvideos|pizd|huesos|khuesos|huilo|dolboeb|uebok|ueban|eblan|ebanat|ebanut|pidor|pidaras|gandon|gondon|zalup|mudak|mudil|shluh|shlyuh|shalav)/;

  const foldDom = makeTranslator('авекмнорстухјѕӏԁԛԝαβδεικμνορστυχ', 'abekmhopctyxjsldqwabdeikmnopctyx');
  const foldRuAlpha = makeTranslator('abcehikmoptxyz@!αβδεικμνορτυχ', 'абсеникмортхузаиавдеикмнортух');
  const foldEnAlpha = makeTranslator('абвеікмнорстухјѕӏԁԛԝαβδεικμνορστυχ@$!', 'abbeikmhopctyxjsldqwabdeikmnopctyxasi');
  const foldRuDigits = makeTranslator('01346', 'оизчб');
  const foldEnDigits = makeTranslator('01345678', 'oieasbtb');

  const dedup2 = s => s.replace(/(.)\1{2,}/g, '$1$1');
  const dedup1 = s => s.replace(/(.)\1+/g, '$1');

  const cleanNick = raw => String(raw ?? '').normalize('NFC').replace(SPACE_RUN_RE, ' ').replace(/^ +| +$/g, '');

  function checkNick(raw) {
    const s = cleanNick(raw);
    const len = Array.from(s).length;
    if (len < 2 || len > 32) return 'nick_length';

    if (BAD_CHAR_RE.test(s) || ZALGO_BLOCK_RE.test(s) || COMBINING_STACK_RE.test(s)) return 'nick_chars';
    const comb = s.match(COMBINING_GLOBAL_RE);
    if (comb && comb.length > 2) return 'nick_chars';
    if (!HAS_ALNUM_RE.test(s) || SYMBOL_SPAM_RE.test(s)) return 'nick_chars';

    const low = s.replace(/[\ufe00-\ufe0f]/g, '').toLowerCase().replaceAll('ё', 'е');
    const domLow = foldDom(low);

    if (LINK_PROTO_RE.test(low) || LINK_EMAIL_RE.test(domLow) || LINK_INVITE_RE.test(domLow)
      || LINK_HANDLE_RE.test(low) || LINK_DOMAIN_RE.test(domLow) || LINK_IDN_RE.test(low)) {
      return 'nick_link';
    }

    const ruAlpha = foldRuAlpha(low), enAlpha = foldEnAlpha(low);
    const ruStr = foldRuDigits(ruAlpha), enStr = foldEnDigits(enAlpha);
    const ruWords = ruAlpha.replace(/[^а-я0-9]+/g, ' ').trim();
    const enWords = enAlpha.replace(/[^a-z0-9]+/g, ' ').trim();
    const ruCompact = ruStr.replace(/[^а-я0-9]+/g, '');
    const enCompact = enStr.replace(/[^a-z0-9]+/g, '');

    if (SPOOF_USER_CODE_RE.test(low) || RES_TAG_RE.test(low)
      || RES_EN_WHOLE_RE.test(enWords) || RES_EN_TOK_RE.test(enWords)
      || RES_EN_JEEM_A_RE.test(enWords) || RES_EN_JEEM_B_RE.test(enWords)
      || RES_EN_LEET_END_RE.test(enStr.replace(/[^a-z0-9]+/g, ' ').trim())
      || RES_EN_COMPACT_RE.test(enCompact)
      || RES_RU_WHOLE_RE.test(ruWords) || RES_RU_TOK_RE.test(ruWords)
      || RES_RU_JEEM_RE.test(ruWords)
      || RES_RU_LEET_END_RE.test(ruStr.replace(/[^а-я0-9]+/g, ' ').trim())
      || RES_RU_COMPACT_RE.test(ruCompact)) {
      return 'nick_reserved';
    }

    if (CODE_1488_RE.test(low) || MASKED_RU_RE.test(ruStr) || MASKED_EN_RE.test(enStr)) {
      return 'nick_profane';
    }

    const ruToks = ruAlpha.split(/[^а-я0-9]+/).filter(Boolean);
    for (let i = 0; i < ruToks.length; i++) {
      const rawTok = ruToks[i];
      if (!PURE_DIGITS_RE.test(rawTok)) {
        const tok = foldRuDigits(rawTok), t2 = dedup2(tok), t1 = dedup1(tok);
        if (RU_SUB_RE.test(t1) || (RU_PID_RE.test(t1) && !RU_SKIPIDAR_RE.test(t1)) || RU_WORD_RE.test(t1) || RU_NIG_RE.test(t2)) {
          return 'nick_profane';
        }
      }
      let rawJoined = rawTok;
      for (let k = i + 1; k < ruToks.length; k++) {
        rawJoined += ruToks[k];
        if (!PURE_DIGITS_RE.test(rawJoined)) {
          const joined = foldRuDigits(rawJoined), j1 = dedup1(joined), j2 = dedup2(joined);
          if (RU_JOIN_START_RE.test(j1) || RU_JOIN_WORD_RE.test(j1) || RU_NIG_RE.test(j2)) {
            return 'nick_profane';
          }
        }
      }
    }

    const enToks = enAlpha.split(/[^a-z0-9]+/).filter(Boolean);
    for (let i = 0; i < enToks.length; i++) {
      const rawTok = enToks[i];
      if (!PURE_DIGITS_RE.test(rawTok)) {
        const tok = foldEnDigits(rawTok), t2 = dedup2(tok), t1 = dedup1(tok);
        if (EN_SUB2_RE.test(t2) || EN_WORD2_RE.test(t2) || EN_SUB1_RE.test(t1) || EN_WORD1_RE.test(t1)) {
          return 'nick_profane';
        }
      }
      let rawJoined = rawTok;
      for (let k = i + 1; k < enToks.length; k++) {
        rawJoined += enToks[k];
        if (!PURE_DIGITS_RE.test(rawJoined)) {
          const joined = foldEnDigits(rawJoined), j2 = dedup2(joined), j1 = dedup1(joined);
          if (EN_JOIN2_RE.test(j2) || EN_WORD2_RE.test(j2) || EN_JOIN1_RE.test(j1) || EN_WORD1_RE.test(j1)) {
            return 'nick_profane';
          }
        }
      }
    }

    return null;
  }

  const NICK_ERROR_CODES = new Set(['nick_length', 'nick_chars', 'nick_link', 'nick_reserved', 'nick_profane']);
  const nickErrorText = code => ({
    nick_length: tr('Ник должен содержать от 2 до 32 символов.', 'Nickname must be 2 to 32 characters long.'),
    nick_chars: tr('Ник содержит недопустимые или невидимые символы.', 'Nickname contains invalid or invisible characters.'),
    nick_link: tr('Ссылки, домены и контакты в нике запрещены.', 'Links, domains, and contact handles are not allowed in nicknames.'),
    nick_reserved: tr('Этот ник зарезервирован системой.', 'This nickname is reserved.'),
    nick_profane: tr('Этот ник недопустим в сообществе Jeem. Выберите другой.', 'This nickname is not allowed in Jeem Community. Choose another one.')
  })[code] || '';

  const icons = {
    friends: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>',
    top: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9H4.5a2.5 2.5 0 0 1 0-5H6"/><path d="M18 9h1.5a2.5 2.5 0 0 0 0-5H18"/><path d="M4 22h16"/><path d="M10 14.66V17c0 .55-.47.98-.97 1.21C7.85 18.75 7 20.24 7 22"/><path d="M14 14.66V17c0 .55-.47.98.97 1.21C16.15 18.75 17 20.24 17 22"/><path d="M18 2H6v7a6 6 0 0 0 12 0V2Z"/></svg>',
    profile: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="8" r="4"/><path d="M20 21a8 8 0 0 0-16 0"/></svg>',
    search: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="11" cy="11" r="7"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>',
    copy: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>',
    back: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="15 18 9 12 15 6"/></svg>',
    play: '<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M7 5.25C7 4.22 8.13 3.59 9.01 4.14L18.8 10.89C19.6 11.39 19.6 12.61 18.8 13.11L9.01 19.86C8.13 20.41 7 19.78 7 18.75V5.25Z"/></svg>',
    key: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="7.5" cy="15.5" r="5.5"/><path d="m21 2-9.6 9.6"/><path d="m15.5 7.5 3 3L22 7l-3-3"/></svg>',
    eye: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>',
    lock: '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>',
    chart: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 3v18h18"/><path d="M18 17V9"/><path d="M13 17V5"/><path d="M8 17v-3"/></svg>',
    download: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>',
    sparkles: '<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>'
  };

  const hasCode = p => typeof p?.code === 'number' || (typeof p?.code === 'string' && /^[0-9]+$/.test(p.code));
  const userCode = p => hasCode(p) ? String(p.code) : String(p?.id || '').slice(0, 8);
  const isOwner = () => (hasCode(me) && Number(me.code) === 0) || (!hasCode(me) && String(me?.id || '').toLowerCase().startsWith('c1345250'));
  const button = (action, label, id='', cls='') => `<button type="button" data-action="${action}" data-id="${esc(id)}" class="${cls}">${esc(label)}</button>`;
  const avatar = (p, cls='') => `<span class="sc-avatar ${cls}">${(typeof p.avatar === 'string' && p.avatar.length <= 65536 && avatarPattern.test(p.avatar)) ? `<img alt="" src="${p.avatar}">` : esc((Array.from(p.nick || '?')[0] || '?').toUpperCase())}</span>`;
  const hasBanner = p => typeof p?.banner === 'string' && p.banner.length > 0 && p.banner.length <= MAX_BANNER_LEN && bannerPattern.test(p.banner);
  const waveBannerSvg = `<svg viewBox="0 0 1100 180" preserveAspectRatio="none" aria-hidden="true">
    <path d="M-10 108 C180 40 300 220 512 99 S782 5 910 86 S1100 86 1120 27"/>
    <path d="M-10 118 C180 50 300 230 512 109 S782 15 910 96 S1100 96 1120 37"/>
    <path d="M-10 128 C180 60 300 240 512 119 S782 25 910 106 S1100 106 1120 47"/>
    <path d="M-10 138 C180 70 300 250 512 129 S782 35 910 116 S1100 116 1120 57"/>
  </svg>`;
  const renderBanner = p => {
    const valid = hasBanner(p);
    return `<div class="sc-peer-banner ${valid ? 'has-img' : ''}" aria-hidden="true">
      ${valid ? `<img class="sc-peer-banner-img" alt="" src="${p.banner}">` : waveBannerSvg}
    </div>`;
  };
  const publicCode = (compact=false) => `<button type="button" class="sc-code ${compact?'sc-code-compact':''}" data-action="copy-code" title="${tr('Скопировать код для друзей', 'Copy friend code')}">
    <span class="sc-code-label">${compact ? '' : tr('Мой код · ', 'My code · ')}<b>#${esc(userCode(me))}</b></span>
    ${icons.copy}
    <span class="sc-code-feedback" aria-live="polite"></span></button>`;

  const fmtTime = sec => {
    const s = Math.max(0, Math.round(sec || 0));
    const totalMin = Math.floor(s / 60);
    const h = Math.floor(totalMin / 60);
    const m = totalMin % 60;
    if (h > 0) return isRu() ? `${h} ч ${m} мин` : `${h} hr ${m} min`;
    const mins = Math.max(s > 0 ? 1 : 0, m);
    return isRu() ? `${mins} мин` : `${mins} min`;
  };

  const name = (p, opts={}) => {
    const inner = `${avatar(p, opts.avatarCls || '')}<div class="sc-name">
      <div class="sc-name-line"><strong>${esc(p.nick)}</strong>${opts.selfBadge && p.id===me?.id ? `<span class="sc-badge-self">${tr('Вы', 'You')}</span>` : ''}</div>
      ${opts.showCode && p.id===me?.id ? publicCode() : `<small class="sc-tag">#${esc(userCode(p))}</small>`}
    </div>`;
    if (opts.clickable) {
      return `<button type="button" class="sc-user-trigger" data-action="peer" data-id="${esc(p.id)}" title="${tr('Открыть профиль', 'Open profile')}">${inner}</button>`;
    }
    return inner;
  };

  const empty = (text, icon='') => `<div class="sc-empty">${icon ? `<div class="sc-empty-icon">${icon}</div>` : ''}<p>${esc(text)}</p></div>`;
  const loadingView = () => `<div class="sc-loading" role="status" aria-label="${tr('Загрузка', 'Loading')}"><span class="sc-spinner" aria-hidden="true"></span><span>${tr('Загрузка…', 'Loading…')}</span></div>`;

  const status = (text, tone='') => {
    notice.textContent = text;
    if (text && tone) notice.dataset.tone = tone;
    else delete notice.dataset.tone;
  };

  const errorText = e => nickErrorText(e.message) || ({
    unknown_key: tr('Ключ не найден. Проверьте его и попробуйте ещё раз.', 'Key not found. Check it and try again.'),
    not_found: tr('Пользователь не найден.', 'User not found.'),
    forbidden: tr('Доступно только владельцу Jeem (#0).', 'Available only to the Jeem owner (#0).'),
    slow_down: tr('Подождите пару секунд и повторите.', 'Please wait a couple of seconds and try again.'),
    storage: tr('Не удалось сохранить вход на устройстве.', 'Could not save sign-in on this device.'),
    avatar_invalid: tr('Не удалось обработать изображение аватара. Выберите другой файл.', 'Could not process avatar image. Choose another file.'),
    banner_invalid: tr('Не удалось обработать изображение баннера. Выберите другой файл.', 'Could not process banner image. Choose another file.'),
    invalid: tr('Проверьте данные профиля.', 'Check your profile details.'),
    key: tr('Введите личный ключ из 64 символов.', 'Enter your 64-character personal key.')
  })[e?.message] || tr('Не удалось связаться с Jeem. Проверьте соединение и попробуйте ещё раз.', 'Could not reach Jeem. Check your connection and try again.');

  function setNickFieldError(form, code) {
    const input = form?.querySelector?.('input[name="nick"]');
    const box = form?.querySelector?.('[data-nick-error]');
    const msg = code ? nickErrorText(code) : '';
    if (input) {
      if (msg) input.setAttribute('aria-invalid', 'true');
      else input.removeAttribute('aria-invalid');
    }
    if (box) box.textContent = msg;
  }

  async function rpc(action, args={}, token=key) {
    if (!keyPattern.test(token)) throw Error('key');
    const response = await fetch(api,{method:'POST',credentials:'omit',referrerPolicy:'no-referrer',
      headers:{apikey,'Content-Type':'application/json'},body:JSON.stringify({token,action,args}),
      signal:AbortSignal.timeout(12000)});
    const data = await response.json();
    if (!response.ok) throw Error(data.message);
    return data;
  }

  async function localAvatar() {
    const src = getLS('jeem_user_avatar') || '';
    if (!/^data:image\/(png|jpe?g|webp|gif);base64,/i.test(src)) return '';
    try {
      const img = new Image();
      img.src = src;
      await img.decode();
      const canvas = document.createElement('canvas');
      canvas.width = canvas.height = 80;
      const size = Math.min(img.width, img.height);
      if (!(size > 0)) return '';
      canvas.getContext('2d').drawImage(img, (img.width - size) / 2, (img.height - size) / 2, size, size, 0, 0, 80, 80);
      return canvas.toDataURL('image/jpeg', .72);
    } catch {
      throw Error('avatar_invalid');
    }
  }

  const resolveLocalBannerSrc = () => {
    const raw = (getLS('jeem_user_banner') || '').trim();
    if (!raw) return '';
    if (/^data:image\/(png|jpe?g|webp|gif|avif|bmp);base64,/i.test(raw)) return raw;
    if (typeof window?.jeemSafeImageUrl === 'function' && (/^https?:\/\/127\.0\.0\.1:\d+\/__file/i.test(raw) || raw.startsWith('/__file'))) {
      return window.jeemSafeImageUrl(raw) || '';
    }
    return '';
  };

  async function localBanner() {
    const src = resolveLocalBannerSrc();
    if (!src) return '';
    try {
      const img = new Image();
      img.src = src;
      await img.decode();
      const iw = Number(img.width) || 0;
      const ih = Number(img.height) || 0;
      if (!(iw > 0 && ih > 0)) return '';
      const targetRatio = 4;
      const srcRatio = iw / ih;
      let sx = 0, sy = 0, sw = iw, sh = ih;
      if (srcRatio > targetRatio) {
        sw = ih * targetRatio;
        sx = (iw - sw) / 2;
      } else {
        sh = iw / targetRatio;
        sy = (ih - sh) / 2;
      }
      const tiers = [
        [960, 0.80],
        [960, 0.68],
        [800, 0.66],
        [680, 0.58],
        [560, 0.50]
      ];
      const canvas = document.createElement('canvas');
      for (const [maxW, q] of tiers) {
        const outW = Math.min(maxW, Math.max(320, Math.round(sw)));
        const outH = Math.max(80, Math.round(outW / targetRatio));
        canvas.width = outW;
        canvas.height = outH;
        canvas.getContext('2d').drawImage(img, sx, sy, sw, sh, 0, 0, outW, outH);
        let encoded = canvas.toDataURL('image/webp', q);
        if (!bannerPattern.test(encoded)) {
          encoded = canvas.toDataURL('image/jpeg', q);
        }
        if (bannerPattern.test(encoded) && encoded.length <= TARGET_BANNER_LEN) {
          return encoded;
        }
      }
    } catch {
      throw Error('banner_invalid');
    }
    throw Error('banner_invalid');
  }

  const bannerMigrationWarn = () => status(
    tr(
      'Чтобы сохранять и показывать баннеры профилей, выполните SQL-миграцию в Supabase (scripts/jeem-social-migration-banners.sql).',
      'Run the Supabase SQL migration (scripts/jeem-social-migration-banners.sql) to save and display profile banners.'
    ),
    'warn'
  );

  const localMediaSig = () => {
    const av = (getLS('jeem_user_avatar') || '').trim();
    const bn = (getLS('jeem_user_banner') || '').trim();
    return `${av.length}:${av.slice(-32)}|${bn.length}:${bn.slice(-32)}`;
  };

  async function syncProfileMedia(opts = {}) {
    const { force = false, resetAvatar = false, resetBanner = false, notifyMigration = false } = opts;
    if (!key || !me) return false;
    if (syncingMedia) {
      if (force) {
        const prev = pendingMedia?.owner === key ? pendingMedia : {};
        pendingMedia = {
          owner:key, force:true,
          resetAvatar: !getLS('jeem_user_avatar') && (prev.resetAvatar || resetAvatar),
          resetBanner: !getLS('jeem_user_banner') && (prev.resetBanner || resetBanner),
          notifyMigration: prev.notifyMigration || notifyMigration,
        };
      }
      return false;
    }
    const rawAv = (getLS('jeem_user_avatar') || '').trim();
    const rawBn = resolveLocalBannerSrc();
    const sig = localMediaSig();
    if (!force && !resetAvatar && !resetBanner) {
      if (!rawAv && !rawBn) return false;
      if (sig === lastSyncedMediaSig) return false;
    }
    syncingMedia = true;
    const owner = key;
    try {
      const patch = {};
      if (resetAvatar) {
        if (me.avatar) patch.avatar = '';
      } else if (rawAv) {
        const encAv = await localAvatar().catch(() => '');
        if (encAv && encAv !== (me.avatar || '')) patch.avatar = encAv;
      }
      if (resetBanner) {
        if (hasBanner(me)) patch.banner = '';
      } else if (rawBn) {
        const encBn = await localBanner().catch(() => '');
        if (encBn && encBn !== (me.banner || '')) patch.banner = encBn;
      }
      if (!('avatar' in patch) && !('banner' in patch)) {
        lastSyncedMediaSig = sig;
        return false;
      }
      if (key !== owner || !me) return false;
      const reqArgs = {
        nick: me.nick,
        ...patch,
        ranked: Boolean(me.ranked),
        share_profile: Boolean(me.share_profile)
      };
      let updated;
      let migrationMissing = false;
      try {
        updated = await rpc('profile', reqArgs);
      } catch (err) {
        if ('banner' in patch && err?.message === 'invalid') {
          migrationMissing = true;
          if ('avatar' in patch) {
            const avatarOnly = { ...reqArgs };
            delete avatarOnly.banner;
            updated = await rpc('profile', avatarOnly);
          }
        } else {
          throw err;
        }
      }
      if (key !== owner || !me) return false;
      lastSyncedMediaSig = sig;
      if (updated) {
        me = updated;
        peerCache.delete(me.id);
        if ('banner' in patch && typeof me?.banner === 'undefined') migrationMissing = true;
        if (!viewingPeer && tab === 'profile' && isSocialViewVisible()) {
          content.innerHTML = profileForm();
        } else if (viewingPeer === me.id && isSocialViewVisible()) {
          openPeer(me.id, true);
        }
      }
      if (migrationMissing && notifyMigration) bannerMigrationWarn();
      return Boolean(updated);
    } catch {
      return false;
    } finally {
      syncingMedia = false;
      const pending = pendingMedia;
      pendingMedia = null;
      if (pending && key === pending.owner) await syncProfileMedia(pending);
    }
  }

  async function syncShowcase(force=false) {
    if (!force && document?.hidden) return;
    if (!me?.share_profile || syncingShowcase || !window.JeemSocialHost?.getShowcase) return;
    if (!force && Date.now() - lastShowcaseSync < SHOWCASE_INTERVAL_MS) return;
    const data = window.JeemSocialHost.getShowcase();
    if (!data || typeof data !== 'object') return;
    const sigObj = { ...data, nowPlaying: data.nowPlaying ? { id: data.nowPlaying.id, title: data.nowPlaying.title } : null };
    const sig = JSON.stringify(sigObj);
    if (!force && sig === lastShowcaseSig) {
      lastShowcaseSync = Date.now();
      return;
    }
    syncingShowcase = true;
    const owner = key;
    try {
      await rpc('showcase', { data });
      if (key === owner) {
        lastShowcaseSync = Date.now();
        lastShowcaseSig = sig;
        peerCache.delete(me.id);
      }
    } catch { /* Non-fatal: server might not have the migration yet or offline. */ }
    finally { syncingShowcase = false; }
  }

  const restoreForm = () => `<form class="sc-restore-form" data-form="restore">
    <div class="sc-field">
      <label for="sc-restore-key">${tr('Уже есть профиль?', 'Already have a profile?')}</label>
      <div class="sc-inline-field">
        <input id="sc-restore-key" type="password" name="key" placeholder="${tr('Вставьте личный ключ (64 символа)', 'Paste personal key (64 characters)')}" autocomplete="off" required>
        <button type="submit" class="sc-secondary">${tr('Войти', 'Sign in')}</button>
      </div>
    </div>
  </form>`;

  function profileForm() {
    const rawLocal = cleanNick((getLS('jeem_user_nickname') || '').slice(0, 32));
    const nick = me?.nick || (checkNick(rawLocal) ? '' : rawLocal);
    if (!me) {
      return `<div class="sc-panel sc-onboarding">
        <div class="sc-onboard-hero">
          <div class="sc-hero-emblem">${icons.sparkles}</div>
          <h2>${tr('Слушайте вместе', 'Listen together')}</h2>
          <p>${tr('Находите друзей по нику или коду, делитесь любимой музыкой и участвуйте в общем рейтинге слушателей Jeem.', 'Find friends by nickname or code, share your favorite music, and join the Jeem listener leaderboard.')}</p>
        </div>
        <form data-form="profile" class="sc-form">
          <label class="sc-field">
            <span>${tr('Ник в сообществе', 'Community nickname')}</span>
            <input name="nick" minlength="2" maxlength="32" value="${esc(nick)}" required autocomplete="off" placeholder="${tr('Придумайте ник (2–32 символа)', 'Choose a nickname (2–32 characters)')}">
            <small class="sc-field-error" data-nick-error aria-live="polite"></small>
          </label>
          <p class="sc-hint">${tr('Ник, аватар и баннер из вашего профиля Jeem автоматически отобразятся в облачном профиле. Рейтинг и музыкальная витрина изначально выключены. Вход сохранится на этом компьютере.', 'Your nickname, avatar, and banner from your Jeem profile will appear in your cloud profile automatically. Leaderboard and music showcase start turned off. Your sign-in stays saved on this computer.')}</p>
          <button type="submit" class="sc-primary sc-btn-wide">${tr('Создать облачный профиль', 'Create cloud profile')}</button>
        </form>
        <div class="sc-divider"><span>${tr('или', 'or')}</span></div>
        ${restoreForm()}
      </div>`;
    }

    return `<div class="sc-panel sc-profile-panel">
      <div class="sc-profile-hero-card">
        ${renderBanner(me)}
        <div class="sc-profile-hero">
          ${avatar(me, 'sc-avatar-xl')}
          <div class="sc-profile-meta">
            <div class="sc-profile-name-row">
              <h2>${esc(me.nick)}</h2>
              <span class="sc-status-pill ${me.ranked ? 'is-ranked' : ''}">${me.ranked ? tr('В рейтинге', 'Ranked') : tr('Вне рейтинга', 'Unranked')}</span>
              ${me.share_profile ? `<span class="sc-status-pill is-ranked">${tr('Витрина открыта', 'Showcase public')}</span>` : ''}
            </div>
            <div class="sc-profile-meta-actions">
              ${publicCode()}
              <button type="button" class="sc-ghost sc-preview-btn" data-action="peer" data-id="${esc(me.id)}">${icons.eye}<span>${tr('Как видят друзья', 'View as friends')}</span></button>
            </div>
          </div>
        </div>
      </div>

      <form data-form="profile" class="sc-form">
        <label class="sc-field">
          <span>${tr('Ник в сообществе', 'Community nickname')}</span>
          <input name="nick" minlength="2" maxlength="32" value="${esc(nick)}" required autocomplete="off" placeholder="${tr('Придумайте ник (2–32 символа)', 'Choose a nickname (2–32 characters)')}">
          <small class="sc-field-error" data-nick-error aria-live="polite"></small>
        </label>
        <div class="sc-toggle-group">
          <label class="sc-toggle">
            <input type="checkbox" name="ranked" ${me.ranked?'checked':''}>
            <span class="sc-toggle-copy">
              <strong>${tr('Участвовать в рейтинге слушателей', 'Join listener leaderboard')}</strong>
              <small>${tr('Другие увидят время и число прослушиваний с момента включения. При отключении результаты скроются.', 'Others will see your listening time and play count starting from opt-in. Turning it off hides your stats.')}</small>
            </span>
          </label>
          <label class="sc-toggle">
            <input type="checkbox" name="share_profile" ${me.share_profile?'checked':''}>
            <span class="sc-toggle-copy">
              <strong>${tr('Показывать музыкальную витрину друзьям', 'Share music showcase with friends')}</strong>
              <small>${tr('В вашем профиле будут видны топ-5 артистов, топ-5 треков, любимый трек и недавние прослушивания. При отключении витрина сразу очистится.', 'Your profile will display your top 5 artists, top 5 tracks, favorite track, and recent plays. Turning it off clears your showcase immediately.')}</small>
            </span>
          </label>
        </div>
        <div class="sc-form-actions">
          <button type="submit" class="sc-primary">${tr('Сохранить изменения', 'Save changes')}</button>
        </div>
      </form>

      <div class="sc-security-box">
        <div class="sc-security-head">
          <span class="sc-security-icon">${icons.key}</span>
          <div>
            <h3>${tr('Вход на другом устройстве', 'Sign in on another device')}</h3>
            <p>${tr('Сохраните личный ключ — он даёт полный доступ к вашему профилю. Никому его не отправляйте.', 'Save your personal key — it grants full access to your profile. Never share it with anyone.')}</p>
          </div>
        </div>
        <div class="sc-security-actions">
          ${button('copy', tr('Скопировать личный ключ', 'Copy personal key'), '', 'sc-secondary')}
          ${button('logout', tr('Выйти', 'Sign out'), '', 'sc-danger-ghost')}
        </div>
      </div>
    </div>`;
  }

  let contacts = [];
  function syncHeaderAndNav() {
    if (headerCode) {
      headerCode.innerHTML = me ? publicCode(true) : '';
    }
    if (!me) {
      nav.innerHTML = '';
      return;
    }
    const incomingCount = contacts.filter(p => p.relation === 'incoming').length;
    const tabs = [
      ['friends', tr('Друзья', 'Friends'), icons.friends, incomingCount],
      ['top', tr('Топ слушателей', 'Top listeners'), icons.top, 0],
      ['profile', tr('Мой профиль', 'My profile'), icons.profile, 0]
    ];
    if (isOwner()) {
      tabs.push(['admin', tr('Обзор Jeem', 'Jeem Overview'), icons.chart, 0]);
    }
    nav.innerHTML = tabs.map(([id, label, icon, badge]) =>
      `<button type="button" data-action="tab" data-id="${id}" class="sc-tab ${!viewingPeer && id===tab?'selected':''}">
        ${icon}<span>${esc(label)}</span>${badge > 0 ? `<em class="sc-tab-badge">${badge}</em>` : ''}
      </button>`
    ).join('');
  }

  function relationActions(p, inProfile=false) {
    if (p.relation === 'self') return '';
    if (p.relation === 'friend') {
      return (inProfile ? '' : button('peer', tr('Профиль', 'Profile'), p.id, 'sc-secondary'))
        + button('unfriend', inProfile ? tr('Убрать из друзей', 'Unfriend') : tr('Убрать', 'Remove'), p.id, inProfile ? 'sc-danger-ghost' : 'sc-ghost');
    }
    if (p.relation === 'incoming') {
      return button('accept', tr('Принять', 'Accept'), p.id, 'sc-primary') + button('remove', tr('Отклонить', 'Decline'), p.id, 'sc-ghost');
    }
    if (p.relation === 'sent') {
      return button('remove', tr('Отозвать заявку', 'Cancel request'), p.id, 'sc-ghost');
    }
    return button('invite', tr('Добавить в друзья', 'Add friend'), p.id, 'sc-primary');
  }

  function rows(list) {
    return `<div class="sc-list">${list.map(p => `<div class="sc-row">
      ${name(p, { clickable: true })}
      <div class="sc-actions">${relationActions(p)}</div>
    </div>`).join('')}</div>`;
  }

  function renderTrackItem(track, listName, index, detail='', rank=0) {
    const thumb = safeImg(track.thumb);
    return `<button type="button" class="sc-track-row" data-action="play-peer-track" data-list="${listName}" data-index="${index}">
      ${rank ? `<span class="sc-track-rank">${rank}</span>` : ''}
      <span class="sc-track-cover">
        ${thumb ? `<img alt="" loading="lazy" src="${thumb}">` : '<span class="sc-track-note">♪</span>'}
        <span class="sc-track-play">${icons.play}</span>
      </span>
      <span class="sc-track-info">
        <strong>${esc(track.title)}</strong>
        <small>${esc(track.artist || tr('Неизвестный артист', 'Unknown artist'))}</small>
      </span>
      ${detail ? `<span class="sc-track-detail">${esc(detail)}</span>` : ''}
    </button>`;
  }

  function renderPeerProfile(p) {
    peerData = p;
    const sc = p.showcase && typeof p.showcase === 'object' ? p.showcase : null;
    const totalSec = safeInt(sc?.totalSec || p.seconds);
    const totalPlays = safeInt(sc?.plays || p.plays);
    const monthSec = safeInt(p.month_seconds);
    const monthPlays = safeInt(p.month_plays);
    const artistsCount = safeInt(sc?.artistsCount);
    const playlistsCount = safeInt(sc?.playlistsCount);
    const friendsCount = typeof p.friends_count === 'number' ? safeInt(p.friends_count) : null;
    const placeMonth = safeInt(p.place_month);
    const placeAll = safeInt(p.place_all);
    const streakDays = safeInt(sc?.streak);
    const hasShowcase = !!(sc && (totalSec > 0 || sc.topTracks?.length || sc.topArtists?.length || sc.recent?.length || sc.favorite));
    const np = sc?.nowPlaying;
    const isNowPlaying = !!(np && np.title && (!np.at || Date.now() - Number(np.at) < 10 * 60_000));

    const relationPill = p.relation === 'self' ? `<span class="sc-status-pill is-ranked">${tr('Ваш профиль', 'Your profile')}</span>`
      : p.relation === 'friend' ? `<span class="sc-status-pill is-ranked">${tr('В друзьях', 'Friend')}</span>`
      : p.relation === 'incoming' ? `<span class="sc-status-pill">${tr('Хочет дружить', 'Friend request')}</span>`
      : p.relation === 'sent' ? `<span class="sc-status-pill">${tr('Заявка отправлена', 'Request sent')}</span>`
      : '';

    const metrics = [];
    if (totalSec > 0) {
      const sub = monthSec > 0 ? (isRu() ? `за месяц: ${fmtTime(monthSec)}` : `this month: ${fmtTime(monthSec)}`) : '';
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Время прослушивания', 'Listening time')}</span><strong>${esc(fmtTime(totalSec))}</strong>${sub ? `<small>${esc(sub)}</small>` : ''}</div>`);
    }
    if (totalPlays > 0) {
      const sub = monthPlays > 0 ? (isRu() ? `за месяц: ${monthPlays}` : `this month: ${monthPlays}`) : '';
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Прослушиваний', 'Plays')}</span><strong>${totalPlays}</strong>${sub ? `<small>${esc(sub)}</small>` : ''}</div>`);
    }
    if (artistsCount > 0) {
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Артистов', 'Artists')}</span><strong>${artistsCount}</strong>${playlistsCount > 0 ? `<small>${isRu() ? `плейлистов: ${playlistsCount}` : `playlists: ${playlistsCount}`}</small>` : ''}</div>`);
    } else if (friendsCount !== null) {
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Друзей', 'Friends')}</span><strong>${friendsCount}</strong></div>`);
    }
    if (placeMonth > 0 || placeAll > 0) {
      const mainPlace = placeMonth > 0 ? `#${placeMonth}` : `#${placeAll}`;
      const subPlace = placeMonth > 0 && placeAll > 0 ? (isRu() ? `за всё время: #${placeAll}` : `all time: #${placeAll}`) : (placeMonth > 0 ? tr('в этом месяце', 'this month') : tr('за всё время', 'all time'));
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Место в топе', 'Leaderboard rank')}</span><strong>${esc(mainPlace)}</strong><small>${esc(subPlace)}</small></div>`);
    }

    const favHtml = sc?.favorite ? `<button type="button" class="sc-peer-fav" data-action="play-peer-track" data-list="favorite" data-index="0">
      <span class="sc-track-cover sc-fav-cover">
        ${safeImg(sc.favorite.thumb) ? `<img alt="" loading="lazy" src="${safeImg(sc.favorite.thumb)}">` : '<span class="sc-track-note">♪</span>'}
        <span class="sc-track-play">${icons.play}</span>
      </span>
      <span class="sc-track-info">
        <span class="sc-fav-label">${tr('Любимый трек', 'Favorite track')}</span>
        <strong>${esc(sc.favorite.title)}</strong>
        <small>${esc(sc.favorite.artist || tr('Неизвестный артист', 'Unknown artist'))}</small>
      </span>
    </button>` : '';

    const topArtists = Array.isArray(sc?.topArtists) ? sc.topArtists : [];
    const maxArtistSec = Math.max(1, safeInt(topArtists[0]?.sec));
    const artistsHtml = topArtists.length ? `<section class="sc-peer-card">
      <div class="sc-peer-card-head"><h3>${tr('Топ артистов', 'Top artists')}</h3><span class="sc-count">${topArtists.length}</span></div>
      <div class="sc-peer-items">${topArtists.map((a, i) => {
        const av = safeImg(a?.avatar);
        const artistSec = safeInt(a?.sec);
        const pct = Math.min(100, Math.max(6, Math.round((artistSec / maxArtistSec) * 100)));
        return `<button type="button" class="sc-artist-row" data-action="open-peer-artist" data-id="${esc(a?.name)}">
          <span class="sc-track-rank">${i + 1}</span>
          <span class="sc-artist-avatar">${av ? `<img alt="" loading="lazy" src="${av}">` : esc((Array.from(a?.name || '?')[0] || '?').toUpperCase())}</span>
          <span class="sc-artist-meta">
            <strong>${esc(a?.name)}</strong>
            <span class="sc-artist-bar"><i style="width:${pct}%"></i></span>
          </span>
          <span class="sc-track-detail">${esc(fmtTime(artistSec))}</span>
        </button>`;
      }).join('')}</div>
    </section>` : '';

    const topTracks = Array.isArray(sc?.topTracks) ? sc.topTracks : [];
    const tracksHtml = topTracks.length ? `<section class="sc-peer-card">
      <div class="sc-peer-card-head"><h3>${tr('Топ треков', 'Top tracks')}</h3><span class="sc-count">${topTracks.length}</span></div>
      <div class="sc-peer-items">${topTracks.map((trItem, i) => {
        const trPlays = safeInt(trItem?.plays);
        const trSec = safeInt(trItem?.sec);
        return renderTrackItem(trItem || {}, 'topTracks', i, trPlays ? `${trPlays}×` : fmtTime(trSec), i + 1);
      }).join('')}</div>
    </section>` : '';

    const recent = Array.isArray(sc?.recent) ? sc.recent : [];
    const recentHtml = recent.length ? `<section class="sc-peer-card sc-peer-card-wide">
      <div class="sc-peer-card-head"><h3>${tr('Недавние прослушивания', 'Recently played')}</h3><span class="sc-count">${recent.length}</span></div>
      <div class="sc-peer-items sc-peer-recent-grid">${recent.map((trItem, i) => renderTrackItem(trItem || {}, 'recent', i)).join('')}</div>
    </section>` : '';

    const hiddenNotice = !hasShowcase ? `<div class="sc-peer-private">
      <div class="sc-empty-icon">${icons.lock}</div>
      <div>
        <strong>${p.share_profile === false ? tr('Музыкальная витрина скрыта', 'Music showcase is private') : tr('Витрина пока пуста', 'Showcase is empty')}</strong>
        <p>${p.relation === 'self'
          ? tr('Включите «Показывать музыкальную витрину друзьям» в разделе «Мой профиль», чтобы здесь появились ваши любимые треки и артисты.', 'Enable "Share music showcase with friends" in My profile so your favorite tracks and artists appear here.')
          : (p.share_profile === false
            ? tr('Этот пользователь не открыл доступ к своим любимым трекам и артистам.', 'This user has not shared access to their favorite tracks and artists.')
            : tr('Пользователь ещё не синхронизировал любимые треки и артистов.', 'This user has not synced their favorite tracks and artists yet.'))}</p>
      </div>
    </div>` : '';

    return `<div class="sc-peer-view">
      <div class="sc-peer-topbar">
        <button type="button" class="sc-ghost sc-back-btn" data-action="peer-back">${icons.back}<span>${tr('Назад', 'Back')}</span></button>
      </div>

      <div class="sc-peer-hero">
        ${renderBanner(p)}
        <div class="sc-peer-head">
          ${avatar(p, 'sc-avatar-xl')}
          <div class="sc-peer-identity">
            <div class="sc-peer-name-row">
              <h2>${esc(p.nick)}</h2>
              ${relationPill}
              ${streakDays >= 2 ? `<span class="sc-status-pill sc-streak-pill">🔥 ${isRu() ? `${streakDays} дн.` : `${streakDays}d`}</span>` : ''}
            </div>
            <div class="sc-peer-subline">
              <span class="sc-tag">#${esc(userCode(p))}</span>
              ${friendsCount !== null ? `<span>·</span><span>${isRu() ? `Друзей: ${friendsCount}` : `Friends: ${friendsCount}`}</span>` : ''}
              ${p.ranked ? `<span>·</span><span>${tr('В рейтинге', 'Ranked')}</span>` : ''}
            </div>
          </div>
          <div class="sc-peer-actions">${relationActions(p, true)}</div>
        </div>
      </div>

      ${isNowPlaying ? `<button type="button" class="sc-now-playing" data-action="play-peer-track" data-list="nowPlaying" data-index="0">
        <span class="sc-np-pulse" aria-hidden="true"><i></i><i></i><i></i></span>
        <span class="sc-track-cover sc-np-cover">
          ${safeImg(np.thumb) ? `<img alt="" src="${safeImg(np.thumb)}">` : '<span class="sc-track-note">♪</span>'}
          <span class="sc-track-play">${icons.play}</span>
        </span>
        <span class="sc-track-info">
          <span class="sc-np-label">${tr('Сейчас слушает', 'Listening now')}</span>
          <strong>${esc(np.title)}</strong>
          <small>${esc(np.artist || '')}</small>
        </span>
      </button>` : ''}

      ${(metrics.length || favHtml) ? `<div class="sc-peer-stats">${metrics.join('')}${favHtml}</div>` : ''}

      ${hasShowcase ? `<div class="sc-peer-grid">${artistsHtml}${tracksHtml}${recentHtml}</div>` : hiddenNotice}
    </div>`;
  }

  async function openPeer(id, bypassCache=false) {
    if (!id) return;
    if (!viewingPeer) peerReturnTab = tab;
    viewingPeer = id;
    const stamp = ++generation;
    status('');
    syncHeaderAndNav();
    const cached = !bypassCache && peerCache.get(id);
    if (cached && Date.now() - cached.at < PEER_CACHE_MS) {
      content.innerHTML = renderPeerProfile(cached.data);
      return;
    }
    content.innerHTML = loadingView();
    try {
      const data = await rpc('peer', { peer: id });
      if (stamp !== generation) return;
      peerCache.set(id, { data, at: Date.now() });
      content.innerHTML = renderPeerProfile(data);
    } catch (e) {
      if (stamp !== generation) return;
      const fallback = id === me?.id ? { ...me, relation: 'self' } : contacts.find(p => p.id === id);
      if (e.message === 'invalid' && fallback) {
        content.innerHTML = renderPeerProfile({ ...fallback, share_profile: false, showcase: null });
        status(tr('Для подробных профилей друзей выполните SQL-миграцию в Supabase (scripts/jeem-social-migration-profiles.sql).', 'Run the Supabase SQL migration (scripts/jeem-social-migration-profiles.sql) to enable detailed friend profiles.'), 'warn');
        return;
      }
      status(errorText(e), 'error');
      content.innerHTML = `<div class="sc-peer-topbar"><button type="button" class="sc-ghost sc-back-btn" data-action="peer-back">${icons.back}<span>${tr('Назад', 'Back')}</span></button></div>`;
    }
  }

  function fmtShortDate(raw) {
    if (!raw) return '';
    const ts = Date.parse(raw);
    if (!Number.isFinite(ts)) return '';
    const diffMs = Date.now() - ts;
    if (diffMs >= 0 && diffMs < 60_000) return tr('только что', 'just now');
    if (diffMs >= 0 && diffMs < 3600_000) {
      const mins = Math.max(1, Math.floor(diffMs / 60_000));
      return isRu() ? `${mins} мин назад` : `${mins}m ago`;
    }
    if (diffMs >= 0 && diffMs < 24 * 3600_000) {
      const hrs = Math.max(1, Math.floor(diffMs / 3600_000));
      return isRu() ? `${hrs} ч назад` : `${hrs}h ago`;
    }
    try {
      return new Date(ts).toLocaleDateString(isRu() ? 'ru-RU' : 'en-US', { day: 'numeric', month: 'short' });
    } catch {
      return String(raw).slice(0, 10);
    }
  }

  async function fetchReleaseStats(force = false) {
    if (!force && ghCache.data && Date.now() - ghCache.at < GH_CACHE_MS) {
      return ghCache.data;
    }
    try {
      const res = await fetch(GH_RELEASES_API, {
        method: 'GET',
        credentials: 'omit',
        referrerPolicy: 'no-referrer',
        headers: { Accept: 'application/vnd.github+json' },
        signal: AbortSignal.timeout(10000)
      });
      if (!res?.ok) return ghCache.data;
      const raw = await res.json();
      if (!Array.isArray(raw)) return ghCache.data;
      let totalDownloads = 0;
      let totalChecks = 0;
      const releases = [];
      for (const rel of raw) {
        if (!rel || rel.draft) continue;
        const tag = String(rel.tag_name || '').trim();
        const publishedAt = String(rel.published_at || '');
        const assets = Array.isArray(rel.assets) ? rel.assets : [];
        let downloads = 0;
        let checks = 0;
        for (const a of assets) {
          const assetName = String(a?.name || '').trim();
          const cnt = safeInt(a?.download_count);
          if (/^latest\.json$/i.test(assetName)) checks += cnt;
          else if (/\.(exe|msi|dmg|appimage|deb|rpm)$/i.test(assetName)) downloads += cnt;
        }
        totalDownloads += downloads;
        totalChecks += checks;
        releases.push({ tag, publishedAt, downloads, checks });
      }
      const latest = releases[0] || null;
      const data = {
        totalDownloads,
        totalChecks,
        releasesCount: releases.length,
        latestTag: latest?.tag || '',
        latestDownloads: latest ? latest.downloads : 0,
        latestChecks: latest ? latest.checks : 0,
        releases
      };
      ghCache = { at: Date.now(), data };
      return data;
    } catch {
      return ghCache.data;
    }
  }

  function filterAdminUsers() {
    const f = adminState.filter;
    const q = String(adminState.search || '').trim().toLowerCase();
    const qClean = q.replace(/^#\s*/, '');
    return adminState.users.filter(p => {
      if (f === 'ranked' && !p.ranked) return false;
      if (f === 'unranked' && p.ranked) return false;
      if (!q) return true;
      const c = userCode(p).toLowerCase();
      if (q.startsWith('#')) return c === qClean || c.startsWith(qClean);
      return c === qClean || String(p.nick || '').toLowerCase().includes(q);
    });
  }

  function renderAdminUsersListHtml() {
    const list = filterAdminUsers();
    if (!list.length) {
      return empty(
        adminState.search
          ? tr('Ни один аккаунт не совпал с фильтром.', 'No accounts matched this filter.')
          : tr('В этой категории пока нет аккаунтов.', 'No accounts in this category yet.'),
        icons.friends
      );
    }
    const summary = adminState.summary || {};
    const totalExpected = safeInt(summary.total);
    const showMore = !adminState.search && adminState.filter === 'all' && adminState.users.length < totalExpected;
    return `<div class="sc-list sc-admin-list">${list.map(p => {
      const secNum = safeInt(p.seconds);
      const playsNum = safeInt(p.plays);
      const friendsCnt = safeInt(p.friends_count);
      const seenLabel = fmtShortDate(p.checkpoint);
      const playsLabel = isRu() ? `${playsNum} просл.` : `${playsNum} ${playsNum === 1 ? 'play' : 'plays'}`;
      return `<div class="sc-row sc-admin-row ${p.id===me?.id?'sc-self':''}">
        <button type="button" class="sc-user-trigger" data-action="peer" data-id="${esc(p.id)}" title="${tr('Открыть профиль', 'Open profile')}">
          ${avatar(p)}
          <div class="sc-name">
            <div class="sc-name-line">
              <strong>${esc(p.nick)}</strong>
              ${p.id===me?.id ? `<span class="sc-badge-self">${tr('Вы', 'You')}</span>` : ''}
              <span class="sc-status-pill ${p.ranked ? 'is-ranked' : ''}">${p.ranked ? tr('В рейтинге', 'Ranked') : tr('Вне рейтинга', 'Unranked')}</span>
              ${p.share_profile ? `<span class="sc-status-pill is-ranked">${tr('Витрина', 'Showcase')}</span>` : ''}
            </div>
            <div class="sc-admin-subline">
              <small class="sc-tag">#${esc(userCode(p))}</small>
              ${friendsCnt > 0 ? `<span>·</span><small>${isRu() ? `друзей: ${friendsCnt}` : `friends: ${friendsCnt}`}</small>` : ''}
              ${seenLabel ? `<span>·</span><small>${isRu() ? `акт.: ${seenLabel}` : `seen: ${seenLabel}`}</small>` : ''}
            </div>
          </div>
        </button>
        ${(secNum > 0 || playsNum > 0) ? `<div class="sc-stats">
          <strong>${esc(fmtTime(secNum))}</strong>
          <small>${esc(playsLabel)}</small>
        </div>` : ''}
        <div class="sc-actions">${relationActions(p)}</div>
      </div>`;
    }).join('')}</div>${showMore ? `<div class="sc-admin-more">${button('admin-more', tr('Загрузить ещё', 'Load more'), '', 'sc-secondary')}</div>` : ''}`;
  }

  function renderAdminDashboard() {
    const s = adminState.summary || { total: 0, ranked: 0, unranked: 0, shared: 0, active_7d: 0, total_seconds: 0, total_plays: 0 };
    const gh = adminState.gh;
    const dlMain = gh ? String(safeInt(gh.totalDownloads)) : '—';
    const dlSub = gh
      ? (gh.latestTag
        ? (isRu() ? `${gh.latestTag}: ${safeInt(gh.latestDownloads)} скач. · релизов: ${safeInt(gh.releasesCount)}` : `${gh.latestTag}: ${safeInt(gh.latestDownloads)} dl · releases: ${safeInt(gh.releasesCount)}`)
        : (isRu() ? `релизов: ${safeInt(gh.releasesCount)}` : `releases: ${safeInt(gh.releasesCount)}`))
      : tr('GitHub недоступен', 'GitHub unavailable');

    const maxRelDl = gh?.releases?.length ? Math.max(1, ...gh.releases.map(r => safeInt(r.downloads))) : 1;
    const releasesHtml = gh?.releases?.length ? `<section class="sc-peer-card sc-admin-releases">
      <div class="sc-peer-card-head">
        <h3>${tr('Скачивания установщика по версиям (GitHub)', 'Installer downloads by version (GitHub)')}</h3>
        <button type="button" class="sc-ghost sc-release-toggle" data-action="admin-releases">${icons.download}<span>${adminState.releasesOpen ? tr('Скрыть версии', 'Hide versions') : tr(`Показать все (${gh.releases.length})`, `Show all (${gh.releases.length})`)}</span></button>
      </div>
      ${adminState.releasesOpen ? `<div class="sc-release-list">${gh.releases.map(r => {
        const dl = safeInt(r.downloads);
        const chk = safeInt(r.checks);
        const pct = Math.min(100, Math.max(dl > 0 ? 5 : 0, Math.round((dl / maxRelDl) * 100)));
        const dateStr = fmtShortDate(r.publishedAt);
        return `<div class="sc-release-row">
          <div class="sc-release-tag">
            <strong>${esc(r.tag || '—')}</strong>
            ${dateStr ? `<small>${esc(dateStr)}</small>` : ''}
          </div>
          <span class="sc-artist-bar sc-release-bar"><i style="width:${pct}%"></i></span>
          <div class="sc-release-nums">
            <strong>${isRu() ? `${dl} скач.` : `${dl} dl`}</strong>
            <small>${isRu() ? `обновл.: ${chk}` : `checks: ${chk}`}</small>
          </div>
        </div>`;
      }).join('')}</div>` : ''}
    </section>` : '';

    return `<div class="sc-admin-view">
      <div class="sc-peer-stats sc-admin-stats">
        <div class="sc-metric">
          <span class="sc-metric-label">${tr('Скачиваний Jeem (.exe)', 'Jeem downloads (.exe)')}</span>
          <strong>${esc(dlMain)}</strong>
          <small>${esc(dlSub)}</small>
        </div>
        <div class="sc-metric">
          <span class="sc-metric-label">${tr('Всего аккаунтов Jeem', 'Total Jeem accounts')}</span>
          <strong>${safeInt(s.total)}</strong>
          <small>${esc(isRu() ? `активны за 7 дн.: ${safeInt(s.active_7d)}` : `active 7d: ${safeInt(s.active_7d)}`)}</small>
        </div>
        <div class="sc-metric">
          <span class="sc-metric-label">${tr('Вне рейтинга', 'Hidden from leaderboard')}</span>
          <strong>${safeInt(s.unranked)}</strong>
          <small>${esc(isRu() ? `в рейтинге: ${safeInt(s.ranked)} · витрин: ${safeInt(s.shared)}` : `ranked: ${safeInt(s.ranked)} · showcases: ${safeInt(s.shared)}`)}</small>
        </div>
        <div class="sc-metric">
          <span class="sc-metric-label">${tr('Наслушано в рейтинге', 'Ranked listening time')}</span>
          <strong>${esc(fmtTime(safeInt(s.total_seconds)))}</strong>
          <small>${esc(isRu() ? `прослушиваний: ${safeInt(s.total_plays)}` : `plays: ${safeInt(s.total_plays)}`)}</small>
        </div>
      </div>

      ${releasesHtml}

      <section class="sc-section">
        <div class="sc-toolbar sc-admin-controls">
          <div class="sc-segmented" role="group" aria-label="${tr('Фильтр аккаунтов', 'Account filter')}">
            ${button('admin-filter', `${tr('Все', 'All')} (${safeInt(s.total)})`, 'all', adminState.filter==='all'?'selected':'')}
            ${button('admin-filter', `${tr('Вне рейтинга', 'Unranked')} (${safeInt(s.unranked)})`, 'unranked', adminState.filter==='unranked'?'selected':'')}
            ${button('admin-filter', `${tr('В рейтинге', 'Ranked')} (${safeInt(s.ranked)})`, 'ranked', adminState.filter==='ranked'?'selected':'')}
          </div>
          <div class="sc-search-bar sc-admin-search">
            <span class="sc-search-icon">${icons.search}</span>
            <input type="search" data-admin-search value="${esc(adminState.search)}" placeholder="${tr('Быстрый фильтр по нику или #коду…', 'Quick filter by nickname or #code…')}" aria-label="${tr('Фильтр аккаунтов', 'Filter accounts')}" autocomplete="off">
          </div>
        </div>
        <div data-admin-list>${renderAdminUsersListHtml()}</div>
      </section>
    </div>`;
  }

  async function screen(next=tab, query='') {
    viewingPeer = null;
    peerData = null;
    tab = next === 'chat' ? 'friends' : (next === 'admin' && !isOwner() ? 'friends' : next);
    const stamp = ++generation;
    status('');
    syncHeaderAndNav();
    if (!me || tab==='profile') { content.innerHTML=profileForm(); return; }
    syncShowcase(false);
    content.innerHTML=loadingView();
    try {
      if (tab === 'admin') {
        const [adminRes, gh] = await Promise.all([
          rpc('admin', { limit: ADMIN_PAGE_SIZE, offset: 0 }).catch(err => ({ __err: err })),
          fetchReleaseStats(false)
        ]);
        if (stamp !== generation) return;
        adminState.gh = gh;
        if (adminRes?.__err) {
          if (adminRes.__err.message === 'invalid') {
            adminState.summary = { total: 0, ranked: 0, unranked: 0, shared: 0, active_7d: 0, total_seconds: 0, total_plays: 0 };
            adminState.users = [];
            content.innerHTML = renderAdminDashboard();
            status(tr('Выполните обновлённую SQL-миграцию в Supabase (scripts/jeem-social-migration-nick-filter.sql), чтобы загрузить список всех аккаунтов.', 'Run the updated Supabase SQL migration (scripts/jeem-social-migration-nick-filter.sql) to load all accounts.'), 'warn');
            return;
          }
          throw adminRes.__err;
        }
        adminState.summary = adminRes?.summary || null;
        adminState.users = Array.isArray(adminRes?.users) ? adminRes.users : [];
        content.innerHTML = renderAdminDashboard();
      } else if (tab==='top') {
        const list = await rpc('top',{period});
        if (stamp!==generation) return;
        content.innerHTML=`<div class="sc-toolbar">
            <div class="sc-segmented" role="group" aria-label="${tr('Период рейтинга', 'Leaderboard period')}">
              ${button('period', tr('За месяц', 'This month'), 'month', period==='month'?'selected':'')}
              ${button('period', tr('За всё время', 'All time'), 'all', period==='all'?'selected':'')}
            </div>
          </div>
          ${me.ranked ? '' : `<div class="sc-callout">
            <p>${tr('Вы сейчас не участвуете в рейтинге слушателей. Включите участие, чтобы видеть свою позицию.', 'You are not participating in the listener leaderboard right now. Enable it to see your rank.')}</p>
            ${button('tab', tr('Включить в профиле', 'Enable in profile'), 'profile', 'sc-secondary')}
          </div>`}
          ${list.length ? `<div class="sc-list sc-leaderboard">${list.map(p => {
            const placeNum = safeInt(p.place);
            const playsNum = safeInt(p.plays);
            const secNum = safeInt(p.seconds);
            const rankCls = placeNum >= 1 && placeNum <= 3 ? `sc-rank-${placeNum}` : '';
            const playsLabel = isRu() ? `${playsNum} просл.` : `${playsNum} ${playsNum === 1 ? 'play' : 'plays'}`;
            return `<div class="sc-row sc-leader-row ${p.id===me.id?'sc-self':''}">
              <span class="sc-rank ${rankCls}">${placeNum}</span>
              ${name(p, { selfBadge: true, clickable: true })}
              <div class="sc-stats">
                <strong>${esc(fmtTime(secNum))}</strong>
                <small>${esc(playsLabel)}</small>
              </div>
            </div>`;
          }).join('')}</div>` : empty(tr('Здесь появятся первые слушатели.', 'The first listeners will appear here.'), icons.top)}`;
      } else {
        const list = await rpc(query?'find':'friends',{query});
        if (stamp!==generation) return;
        if (!query) {
          contacts = list;
          syncHeaderAndNav();
        }
        const group=(relation,title)=>{
          const filtered=list.filter(p=>p.relation===relation);
          return filtered.length ? `<section class="sc-section"><div class="sc-section-head"><h3>${title}</h3><span class="sc-count">${filtered.length}</span></div>${rows(filtered)}</section>` : '';
        };
        content.innerHTML=`<form class="sc-search-bar" data-form="find">
            <span class="sc-search-icon">${icons.search}</span>
            <input name="query" value="${esc(query)}" placeholder="${tr('Найти друзей по нику или коду', 'Find friends by nickname or code')}" aria-label="${tr('Поиск друзей', 'Find friends')}" minlength="1" maxlength="36" required>
            ${query ? button('back', tr('Сбросить', 'Reset'), '', 'sc-ghost') : ''}
            <button type="submit" class="sc-primary">${tr('Найти', 'Search')}</button>
          </form>` + (query
            ? (list.length ? `<section class="sc-section"><div class="sc-section-head"><h3>${tr('Результаты поиска', 'Search results')}</h3><span class="sc-count">${list.length}</span></div>${rows(list)}</section>` : empty(tr('Никого не нашли по этому запросу.', 'No users matched this search.'), icons.search))
            : group('incoming', tr('Входящие заявки', 'Friend requests')) + group('friend', tr('Мои друзья', 'My friends')) + group('sent', tr('Отправленные заявки', 'Sent requests')) || empty(tr('Здесь появятся ваши друзья. Найдите их по нику или поделитесь своим кодом.', 'Your friends will appear here. Search by nickname or share your friend code.'), icons.friends));
      }
    } catch(e) {
      if(stamp===generation) { status(errorText(e),'error'); content.textContent=''; }
    }
  }

  let identityLocked = false;
  const ready = Promise.resolve(window.electronAPI?.socialIdentity?.()).then(saved=>{
    identityLocked = saved === false;
    if(keyPattern.test(saved)) key=saved;
  }).catch(()=>{ identityLocked = true; });
  async function open() {
    const stamp = ++generation;
    await ready;
    if (stamp !== generation) return;
    if (!window.electronAPI?.saveSocialIdentity) {
      nav.innerHTML = '';
      content.innerHTML = empty(tr('Откройте приложение Jeem для доступа к профилю.', 'Open the Jeem app to access your profile.'));
      return;
    }
    if(identityLocked) {
      if (headerCode) headerCode.innerHTML = '';
      nav.innerHTML='';
      content.innerHTML=`<div class="sc-panel sc-error-panel">
        ${empty(tr('Windows не смогла открыть сохранённый ключ. Войдите в исходную учётную запись Windows или восстановите профиль по личному ключу.', 'Windows could not unlock your saved key. Sign in to the original Windows account or restore your profile with your personal key.'), icons.key)}
        ${restoreForm()}
      </div>`;
      return;
    }
    if(key && !me) {
      try {
        const fetched = await rpc('me');
        if (stamp !== generation) return;
        me = fetched;
      } catch(e) {
        if (stamp !== generation) return;
        if (headerCode) headerCode.innerHTML = '';
        nav.innerHTML='';
        content.innerHTML=`<div class="sc-panel sc-error-panel">
          ${empty(tr('Профиль недоступен. Нажмите кнопку обновления вверху для повторной загрузки.', 'Profile unavailable. Click the refresh button above to try again.'))}
          <div class="sc-error-actions">${button('logout', tr('Выйти', 'Sign out'), '', 'sc-danger-ghost')}</div>
        </div>`;
        status(errorText(e),'error'); return;
      }
    }
    if (stamp !== generation) return;
    if (me) syncProfileMedia();
    schedulePoll();
    if (viewingPeer) return openPeer(viewingPeer, true);
    return screen();
  }

  const isSocialViewVisible = () => !document?.hidden && window.__jeemWindowVisible !== false && Boolean(root?.classList?.contains?.('active'));

  async function runBackgroundPoll() {
    if (pollInFlight || !isSocialViewVisible() || !key || !me || viewingPeer) return;
    if (tab !== 'friends' && tab !== 'top') return;
    const activeSearch = root?.querySelector?.('form[data-form="find"] input[name="query"]')?.value?.trim();
    if (tab === 'friends' && activeSearch) return;
    pollInFlight = true;
    lastPollAt = Date.now();
    const owner = key;
    const expectedGen = generation;
    try {
      if (me.share_profile) syncShowcase(false);
      if (tab === 'friends') {
        const list = await rpc('friends', { query: '' });
        if (key === owner && expectedGen === generation && !viewingPeer && tab === 'friends') {
          contacts = list;
          syncHeaderAndNav();
        }
      }
    } catch { /* Silent background poll; next visible cycle will retry. */ }
    finally {
      pollInFlight = false;
      schedulePoll();
    }
  }

  function stopPoll() {
    if (pollTimer) {
      clearTimeout(pollTimer);
      pollTimer = 0;
    }
  }

  function schedulePoll() {
    stopPoll();
    if (!isSocialViewVisible() || !key || !me) return;
    pollTimer = setTimeout(() => {
      pollTimer = 0;
      runBackgroundPoll();
    }, POLL_INTERVAL_MS);
    pollTimer?.unref?.();
  }

  root.addEventListener('click',async event=>{
    const btn=event.target.closest('[data-action]');
    if(!btn || btn.disabled) return;
    const {action,id}=btn.dataset;
    if (action === 'play-peer-track') {
      const sc = peerData?.showcase;
      if (!sc || !window.JeemSocialHost?.playTrack) return;
      const listKey = btn.dataset.list;
      const idx = safeInt(btn.dataset.index);
      if (listKey === 'favorite' && sc.favorite) {
        const clean = sanitizePeerTrack(sc.favorite);
        if (clean) window.JeemSocialHost.playTrack(clean);
      } else if (listKey === 'nowPlaying' && sc.nowPlaying) {
        const clean = sanitizePeerTrack(sc.nowPlaying);
        if (clean) window.JeemSocialHost.playTrack(clean);
      } else if ((listKey === 'topTracks' || listKey === 'recent') && Array.isArray(sc[listKey]) && sc[listKey][idx]) {
        const targetClean = sanitizePeerTrack(sc[listKey][idx]);
        if (!targetClean) return;
        const cleanList = [];
        let cleanIdx = 0;
        sc[listKey].forEach((rawItem, rawI) => {
          const c = sanitizePeerTrack(rawItem);
          if (c) {
            if (rawI === idx) cleanIdx = cleanList.length;
            cleanList.push(c);
          }
        });
        window.JeemSocialHost.playTrack(targetClean, cleanList.length ? cleanList : [targetClean], cleanIdx);
      }
      return;
    }
    if (action === 'open-peer-artist') {
      if (id && window.JeemSocialHost?.openArtist) window.JeemSocialHost.openArtist(id);
      return;
    }
    btn.disabled=true;
    let keepDisabled=false;
    try {
      if(action==='refresh') {
        peerCache.clear();
        ghCache = { at: 0, data: null };
        lastSyncedMediaSig = '';
        if(key) me=await rpc('me');
        if (me) await syncProfileMedia({ force: true, notifyMigration: true });
        if (me?.share_profile) await syncShowcase(true);
        await open();
      }
      else if(action==='peer') { await openPeer(id); }
      else if(action==='peer-back') { await screen(peerReturnTab || 'friends'); }
      else if(action==='tab' || action==='back') { await screen(id||tab); }
      else if(action==='period') { period=id; await screen(); }
      else if(action==='admin-filter') {
        adminState.filter = id || 'all';
        if (tab === 'admin') content.innerHTML = renderAdminDashboard();
      }
      else if(action==='admin-releases') {
        adminState.releasesOpen = !adminState.releasesOpen;
        if (tab === 'admin') content.innerHTML = renderAdminDashboard();
      }
      else if(action==='admin-more') {
        const more = await rpc('admin', { limit: ADMIN_PAGE_SIZE, offset: adminState.users.length });
        if (more?.summary) adminState.summary = more.summary;
        if (Array.isArray(more?.users) && more.users.length) {
          const seen = new Set(adminState.users.map(u => u.id));
          for (const u of more.users) {
            if (!seen.has(u.id)) {
              seen.add(u.id);
              adminState.users.push(u);
            }
          }
        }
        if (tab === 'admin') content.innerHTML = renderAdminDashboard();
      }
      else if(action==='copy-code') {
        const feedback=btn.querySelector('.sc-code-feedback');
        clearTimeout(btn.feedbackTimer);
        try {
          await navigator.clipboard.writeText(`#${userCode(me)}`);
          feedback.textContent=tr('Скопировано', 'Copied');
        } catch {
          feedback.textContent=tr('Ошибка', 'Error');
        }
        btn.feedbackTimer=setTimeout(()=>{ feedback.textContent=''; },1800);
      } else if(action==='copy') {
        try {
          await navigator.clipboard.writeText(key);
          status(tr('Ключ скопирован. Сохраните его в менеджере паролей.', 'Key copied. Save it in a password manager.'),'success');
        } catch {
          status(tr('Не удалось скопировать ключ.', 'Could not copy key.'),'error');
        }
      } else if(action==='logout' || action==='unfriend') {
        const origAction = action;
        const origLabel = btn.textContent;
        const restoreGhostCls = origAction === 'logout' ? 'sc-danger-ghost' : (btn.classList?.contains?.('sc-danger-ghost') ? 'sc-danger-ghost' : 'sc-ghost');
        btn.dataset.action=action==='logout'?'exit':'remove';
        btn.dataset.armedAt=String(Date.now());
        btn.textContent=action==='logout'?tr('Ключ сохранён, выйти', 'Key saved, sign out'):tr('Подтвердить', 'Confirm');
        btn.classList?.remove?.('sc-ghost','sc-danger-ghost');
        btn.classList?.add?.('sc-danger');
        keepDisabled=true;
        clearTimeout(btn._armTimer);
        clearTimeout(btn._resetArmTimer);
        btn._armTimer=setTimeout(()=>{ btn.disabled=false; }, action==='logout' ? 1300 : 650);
        btn._resetArmTimer=setTimeout(()=>{
          if (btn.dataset.action === 'exit' || btn.dataset.action === 'remove') {
            btn.dataset.action = origAction;
            delete btn.dataset.armedAt;
            btn.textContent = origLabel;
            btn.classList?.remove?.('sc-danger');
            btn.classList?.add?.(restoreGhostCls);
            btn.disabled = false;
          }
        }, 8000);
        status(action==='logout'?tr('Без ключа вернуться в профиль не получится.', 'Without your key, you will not be able to sign back in.'):tr('Нажмите «Подтвердить», чтобы удалить пользователя из друзей.', 'Click "Confirm" to remove this user from friends.'),'warn');
      } else if(action==='exit') {
        const armedAt = Number(btn.dataset.armedAt || 0);
        if (!armedAt || Date.now() - armedAt < 1200) {
          keepDisabled = true;
          clearTimeout(btn._armTimer);
          btn._armTimer = setTimeout(() => { btn.disabled = false; }, Math.max(100, 1250 - (Date.now() - armedAt)));
          return;
        }
        clearTimeout(btn._armTimer);
        clearTimeout(btn._resetArmTimer);
        if(!await window.electronAPI.saveSocialIdentity(null)) throw Error('storage');
        stopPoll();
        key=''; me=null; contacts=[]; viewingPeer=null; peerData=null; peerCache.clear(); seconds=plays=0;
        lastSyncedMediaSig='';
        adminState = { summary: null, users: [], gh: null, filter: 'all', search: '', releasesOpen: false };
        await screen('friends');
      } else if(['invite','accept','remove'].includes(action)) {
        clearTimeout(btn._armTimer);
        clearTimeout(btn._resetArmTimer);
        await rpc(action,{peer:id});
        peerCache.delete(id);
        if (viewingPeer === id) await openPeer(id, true);
        else if (!viewingPeer && (tab === 'friends' || tab === 'admin')) await screen(tab);
      }
    } catch(e) { status(errorText(e),'error'); }
    finally { if (!keepDisabled) btn.disabled=false; }
  });

  root.addEventListener('input', event => {
    const input = event.target;
    if (input?.matches?.('[data-admin-search]')) {
      adminState.search = input.value;
      const listBox = root.querySelector?.('[data-admin-list]');
      if (listBox) listBox.innerHTML = renderAdminUsersListHtml();
      return;
    }
    if (!input?.matches?.('form[data-form="profile"] input[name="nick"]')) return;
    const form = input.closest('form');
    const val = input.value;
    const cleaned = cleanNick(val);
    if (!cleaned || (me && cleaned === me.nick)) { setNickFieldError(form, ''); return; }
    const issue = checkNick(val);
    setNickFieldError(form, issue === 'nick_length' && Array.from(cleaned).length < 2 ? '' : issue);
  });

  root.addEventListener('focusout', event => {
    const input = event.target;
    if (!input?.matches?.('form[data-form="profile"] input[name="nick"]')) return;
    const form = input.closest('form');
    const cleaned = cleanNick(input.value);
    if (!cleaned || (me && cleaned === me.nick)) { setNickFieldError(form, ''); return; }
    setNickFieldError(form, checkNick(input.value));
  });

  root.addEventListener('submit',async event=>{
    event.preventDefault();
    const form=event.target, btn=form.querySelector('button[type="submit"]') || form.querySelector('button');
    if(btn.disabled) return;
    const data=new FormData(form), kind=form.dataset.form;
    btn.disabled=true; status('');
    try {
      if(kind==='find') {
        const rawQ=data.get('query').trim().replace(/^#\s+/,'#');
        if(!/^#?[0-9]+$/.test(rawQ) && Array.from(rawQ.replace(/^#/,'')).length<2) {
          status(tr('Введите минимум 2 символа ника или код для добавления.', 'Enter at least 2 nickname characters or a friend code.'),'warn');
          return;
        }
        await screen('friends',rawQ);
      } else {
        const args={};
        if(kind==='profile') {
          const nickInput=form.querySelector('input[name="nick"]');
          args.nick=cleanNick(data.get('nick'));
          if(nickInput) nickInput.value=args.nick;
          const issue=(me && args.nick === me.nick) ? null : checkNick(args.nick);
          setNickFieldError(form,issue);
          if(issue) {
            nickInput?.focus?.();
            throw Error(issue);
          }
          const autoAvatar = await localAvatar().catch(() => '');
          const autoBanner = await localBanner().catch(() => '');
          if (autoAvatar && (!me || autoAvatar !== (me.avatar || ''))) args.avatar = autoAvatar;
          if (autoBanner && (!me || autoBanner !== (me.banner || ''))) args.banner = autoBanner;
        }
        const uploadingBanner = typeof args.banner === 'string' && args.banner.length > 0;
        if(!me) {
          const creating=kind==='profile';
          const token=creating ? Array.from(crypto.getRandomValues(new Uint8Array(32)),b=>b.toString(16).padStart(2,'0')).join('') : data.get('key').trim().toLowerCase();
          let profile;
          try {
            profile=await rpc(creating?'create':'me',args,token);
          } catch (err) {
            if (creating && uploadingBanner && err?.message === 'invalid') {
              const fallbackArgs = { ...args };
              delete fallbackArgs.banner;
              profile = await rpc('create', fallbackArgs, token);
            } else {
              throw err;
            }
          }
          if(!await window.electronAPI.saveSocialIdentity(token)) throw Error('storage');
          identityLocked=false;
          key=token; me=profile;
          if (creating) lastSyncedMediaSig = localMediaSig();
          else await syncProfileMedia();
          await screen(creating?'profile':'friends');
          if(creating) {
            if (uploadingBanner && typeof me?.banner === 'undefined') bannerMigrationWarn();
            else status(tr('Профиль создан. Скопируйте и сохраните личный ключ ниже.', 'Profile created. Copy and save your personal key below.'),'success');
          }
        } else {
          args.ranked=data.has('ranked');
          args.share_profile=data.has('share_profile');
          try {
            me=await rpc('profile',args);
          } catch (err) {
            if (uploadingBanner && err?.message === 'invalid') {
              const fallbackArgs = { ...args };
              delete fallbackArgs.banner;
              me = await rpc('profile', fallbackArgs);
              lastSyncedMediaSig = localMediaSig();
              if(!me.ranked) seconds=plays=0;
              peerCache.delete(me.id);
              await screen();
              bannerMigrationWarn();
              return;
            }
            throw err;
          }
          lastSyncedMediaSig = localMediaSig();
          if(!me.ranked) seconds=plays=0;
          peerCache.delete(me.id);
          if(me.share_profile) await syncShowcase(true);
          else { lastShowcaseSig=''; }
          await screen();
          if (uploadingBanner && typeof me?.banner === 'undefined') bannerMigrationWarn();
          else status(tr('Изменения сохранены', 'Changes saved'),'success');
        }
      }
    } catch(e) {
      if (kind === 'profile' && NICK_ERROR_CODES.has(e.message)) setNickFieldError(form, e.message);
      status(errorText(e),'error');
    }
    finally { btn.disabled=false; }
  });

  async function flush() {
    if(!me?.ranked || sendingStats || seconds<1 || Date.now()-lastSync<10000) return;
    const delta=Math.min(120,Math.floor(seconds)), count=Math.min(plays,4), owner=key;
    lastSync=Date.now(); sendingStats=true;
    try {
      const saved=await rpc('listen',{seconds:delta,plays:count});
      if(key!==owner || !me?.ranked) return;
      if(!saved.ranked) { me.ranked=false; seconds=plays=0; return; }
      seconds=Math.max(0,seconds-delta); plays=Math.max(0,plays-count);
    } catch { /* Retry the pending interval on the next playback tick. */ }
    finally { sendingStats=false; }
  }
  function listen(delta,played) {
    if(!me?.ranked) return;
    const d = Number(delta);
    if (Number.isFinite(d) && d > 0) seconds=Math.min(seconds+d,1800);
    if(played) plays=Math.min(60,plays+1);
    if(seconds>=30) flush();
  }
  window.JeemSocial={open,listen,cleanNick,checkNick,userCode};
  document.addEventListener?.('visibilitychange', () => {
    if (document.hidden) {
      stopPoll();
    } else if (isSocialViewVisible()) {
      if (Date.now() - lastPollAt >= POLL_INTERVAL_MS) runBackgroundPoll();
      else schedulePoll();
    }
  });
  window.addEventListener?.('jeem:langchange', () => {
    status('');
    syncHeaderAndNav();
    if (root.classList?.contains('active')) open();
  });
  window.addEventListener?.('jeem:profilemediachange', async ev => {
    const k = ev?.detail?.key;
    if ((k !== 'jeem_user_avatar' && k !== 'jeem_user_banner') || !key || !me) return;
    const changes = ev.detail.changes || { [k]: !!ev.detail.reset };
    lastSyncedMediaSig = '';
    await syncProfileMedia({
      force: true,
      resetAvatar: changes.jeem_user_avatar === true,
      resetBanner: changes.jeem_user_banner === true,
      notifyMigration: changes.jeem_user_banner === false
    });
  });
  document.getElementById('native-audio')?.addEventListener('pause',flush);
  ready.then(async()=>{
    if(!key) return;
    const owner=key;
    try {
      const saved=await rpc('me');
      if(key===owner && !me) {
        me=saved;
        syncProfileMedia();
        if (me.share_profile) syncShowcase(false);
      }
    } catch { /* The community screen can retry after reconnecting. */ }
  });
})();
