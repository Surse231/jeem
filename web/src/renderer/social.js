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
  const httpUrlPattern = /^https?:\/\//i;
  const PEER_CACHE_MS = 60_000;
  const SHOWCASE_INTERVAL_MS = 5 * 60_000;

  let key = '', me, tab = 'friends', period = 'month', generation = 0;
  let viewingPeer = null, peerReturnTab = 'friends', peerData = null;
  let seconds = 0, plays = 0, sendingStats = false, lastSync = 0;
  let lastShowcaseSync = 0, lastShowcaseSig = '', syncingShowcase = false;
  const peerCache = new Map();

  const esc = value => String(value ?? '').replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
  const safeImg = url => (typeof url === 'string' && httpUrlPattern.test(url)) ? esc(url) : '';
  const getLS = k => (typeof localStorage !== 'undefined' ? localStorage.getItem(k) : null);
  const isRu = () => getLS('jeem_ui_lang') === 'ru';
  const tr = (ru, en) => (isRu() ? ru : en);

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
    sparkles: '<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>'
  };

  const button = (action, label, id='', cls='') => `<button type="button" data-action="${action}" data-id="${esc(id)}" class="${cls}">${esc(label)}</button>`;
  const avatar = (p, cls='') => `<span class="sc-avatar ${cls}">${avatarPattern.test(p.avatar || '') ? `<img alt="" src="${p.avatar}">` : esc((Array.from(p.nick || '?')[0] || '?').toUpperCase())}</span>`;
  const publicCode = (compact=false) => `<button type="button" class="sc-code ${compact?'sc-code-compact':''}" data-action="copy-code" title="${tr('Скопировать код для друзей', 'Copy friend code')}">
    <span class="sc-code-label">${compact ? '' : tr('Мой код · ', 'My code · ')}<b>#${esc(me.id.slice(0,8))}</b></span>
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
      ${opts.showCode && p.id===me?.id ? publicCode() : `<small class="sc-tag">#${esc(p.id.slice(0,8))}</small>`}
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

  const errorText = e => ({
    unknown_key: tr('Ключ не найден. Проверьте его и попробуйте ещё раз.', 'Key not found. Check it and try again.'),
    not_found: tr('Пользователь не найден.', 'User not found.'),
    slow_down: tr('Подождите пару секунд и повторите.', 'Please wait a couple of seconds and try again.'),
    storage: tr('Не удалось сохранить вход на устройстве.', 'Could not save sign-in on this device.'),
    invalid: tr('Проверьте данные профиля.', 'Check your profile details.'),
    key: tr('Введите личный ключ из 64 символов.', 'Enter your 64-character personal key.')
  })[e.message] || tr('Не удалось связаться с Jeem. Проверьте соединение и попробуйте ещё раз.', 'Could not reach Jeem. Check your connection and try again.');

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
    if (!/^data:image\/(png|jpeg|webp|gif);base64,/i.test(src)) return '';
    const img = new Image();
    img.src = src;
    await img.decode();
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 80;
    const size = Math.min(img.width,img.height);
    canvas.getContext('2d').drawImage(img,(img.width-size)/2,(img.height-size)/2,size,size,0,0,80,80);
    return canvas.toDataURL('image/jpeg',.72);
  }

  async function syncShowcase(force=false) {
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
    const nick = me?.nick || (getLS('jeem_user_nickname') || '').slice(0,32);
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
            <input name="nick" maxlength="32" value="${esc(nick)}" required pattern=".*\\S.*" placeholder="${tr('Придумайте ник', 'Choose a nickname')}">
          </label>
          <label class="sc-toggle">
            <input type="checkbox" name="avatar">
            <span class="sc-toggle-copy">
              <strong>${tr('Взять фото из локального профиля', 'Use local profile photo')}</strong>
              <small>${tr('Если у вас выбран аватар в Jeem, он загрузится в облачный профиль.', 'If you picked an avatar in Jeem, it will be uploaded to your cloud profile.')}</small>
            </span>
          </label>
          <p class="sc-hint">${tr('Ник и выбранное фото будут видны другим пользователям Jeem. Рейтинг и музыкальная витрина изначально выключены. Вход сохранится на этом компьютере.', 'Your nickname and chosen photo will be visible to other Jeem users. Leaderboard and music showcase start turned off. Your sign-in stays saved on this computer.')}</p>
          <button type="submit" class="sc-primary sc-btn-wide">${tr('Создать облачный профиль', 'Create cloud profile')}</button>
        </form>
        <div class="sc-divider"><span>${tr('или', 'or')}</span></div>
        ${restoreForm()}
      </div>`;
    }

    return `<div class="sc-panel sc-profile-panel">
      <div class="sc-profile-hero">
        ${avatar(me, 'sc-avatar-lg')}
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

      <form data-form="profile" class="sc-form">
        <label class="sc-field">
          <span>${tr('Ник в сообществе', 'Community nickname')}</span>
          <input name="nick" maxlength="32" value="${esc(nick)}" required pattern=".*\\S.*" placeholder="${tr('Придумайте ник', 'Choose a nickname')}">
        </label>
        <div class="sc-toggle-group">
          <label class="sc-toggle">
            <input type="checkbox" name="avatar">
            <span class="sc-toggle-copy">
              <strong>${tr('Взять фото из локального профиля', 'Use local profile photo')}</strong>
              <small>${tr('Обновит облачный аватар из настроек профиля Jeem.', 'Updates your cloud avatar from Jeem profile settings.')}</small>
            </span>
          </label>
          ${me?.avatar ? `<label class="sc-toggle">
            <input type="checkbox" name="clear">
            <span class="sc-toggle-copy">
              <strong>${tr('Убрать фото из облака', 'Remove cloud photo')}</strong>
              <small>${tr('Вернёт стандартный аватар с первой буквой ника.', 'Restores the default initial avatar.')}</small>
            </span>
          </label>` : ''}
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
    const hasShowcase = !!(sc && (sc.totalSec > 0 || sc.topTracks?.length || sc.topArtists?.length || sc.recent?.length || sc.favorite));
    const totalSec = sc?.totalSec || p.seconds || 0;
    const totalPlays = sc?.plays || p.plays || 0;
    const np = sc?.nowPlaying;
    const isNowPlaying = !!(np && np.title && (!np.at || Date.now() - np.at < 10 * 60_000));

    const relationPill = p.relation === 'self' ? `<span class="sc-status-pill is-ranked">${tr('Ваш профиль', 'Your profile')}</span>`
      : p.relation === 'friend' ? `<span class="sc-status-pill is-ranked">${tr('В друзьях', 'Friend')}</span>`
      : p.relation === 'incoming' ? `<span class="sc-status-pill">${tr('Хочет дружить', 'Friend request')}</span>`
      : p.relation === 'sent' ? `<span class="sc-status-pill">${tr('Заявка отправлена', 'Request sent')}</span>`
      : '';

    const metrics = [];
    if (totalSec > 0) {
      const sub = p.month_seconds > 0 ? (isRu() ? `за месяц: ${fmtTime(p.month_seconds)}` : `this month: ${fmtTime(p.month_seconds)}`) : '';
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Время прослушивания', 'Listening time')}</span><strong>${esc(fmtTime(totalSec))}</strong>${sub ? `<small>${esc(sub)}</small>` : ''}</div>`);
    }
    if (totalPlays > 0) {
      const sub = p.month_plays > 0 ? (isRu() ? `за месяц: ${p.month_plays}` : `this month: ${p.month_plays}`) : '';
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Прослушиваний', 'Plays')}</span><strong>${totalPlays}</strong>${sub ? `<small>${esc(sub)}</small>` : ''}</div>`);
    }
    if (sc?.artistsCount > 0) {
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Артистов', 'Artists')}</span><strong>${sc.artistsCount}</strong>${sc.playlistsCount > 0 ? `<small>${isRu() ? `плейлистов: ${sc.playlistsCount}` : `playlists: ${sc.playlistsCount}`}</small>` : ''}</div>`);
    } else if (typeof p.friends_count === 'number') {
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Друзей', 'Friends')}</span><strong>${p.friends_count}</strong></div>`);
    }
    if (p.place_month || p.place_all) {
      const mainPlace = p.place_month ? `#${p.place_month}` : `#${p.place_all}`;
      const subPlace = p.place_month && p.place_all ? (isRu() ? `за всё время: #${p.place_all}` : `all time: #${p.place_all}`) : (p.place_month ? tr('в этом месяце', 'this month') : tr('за всё время', 'all time'));
      metrics.push(`<div class="sc-metric"><span class="sc-metric-label">${tr('Место в топе', 'Leaderboard rank')}</span><strong>${mainPlace}</strong><small>${esc(subPlace)}</small></div>`);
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
    const maxArtistSec = topArtists[0]?.sec || 1;
    const artistsHtml = topArtists.length ? `<section class="sc-peer-card">
      <div class="sc-peer-card-head"><h3>${tr('Топ артистов', 'Top artists')}</h3><span class="sc-count">${topArtists.length}</span></div>
      <div class="sc-peer-items">${topArtists.map((a, i) => {
        const av = safeImg(a.avatar);
        const pct = Math.max(6, Math.round((a.sec / maxArtistSec) * 100));
        return `<button type="button" class="sc-artist-row" data-action="open-peer-artist" data-id="${esc(a.name)}">
          <span class="sc-track-rank">${i + 1}</span>
          <span class="sc-artist-avatar">${av ? `<img alt="" loading="lazy" src="${av}">` : esc((Array.from(a.name || '?')[0] || '?').toUpperCase())}</span>
          <span class="sc-artist-meta">
            <strong>${esc(a.name)}</strong>
            <span class="sc-artist-bar"><i style="width:${pct}%"></i></span>
          </span>
          <span class="sc-track-detail">${esc(fmtTime(a.sec))}</span>
        </button>`;
      }).join('')}</div>
    </section>` : '';

    const topTracks = Array.isArray(sc?.topTracks) ? sc.topTracks : [];
    const tracksHtml = topTracks.length ? `<section class="sc-peer-card">
      <div class="sc-peer-card-head"><h3>${tr('Топ треков', 'Top tracks')}</h3><span class="sc-count">${topTracks.length}</span></div>
      <div class="sc-peer-items">${topTracks.map((trItem, i) => renderTrackItem(trItem, 'topTracks', i, trItem.plays ? `${trItem.plays}×` : fmtTime(trItem.sec), i + 1)).join('')}</div>
    </section>` : '';

    const recent = Array.isArray(sc?.recent) ? sc.recent : [];
    const recentHtml = recent.length ? `<section class="sc-peer-card sc-peer-card-wide">
      <div class="sc-peer-card-head"><h3>${tr('Недавние прослушивания', 'Recently played')}</h3><span class="sc-count">${recent.length}</span></div>
      <div class="sc-peer-items sc-peer-recent-grid">${recent.map((trItem, i) => renderTrackItem(trItem, 'recent', i)).join('')}</div>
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
        <div class="sc-peer-banner" aria-hidden="true">
          <svg viewBox="0 0 1100 180" preserveAspectRatio="none">
            <path id="sc-wave-c" d="M-10 108 C180 40 300 220 512 99 S782 5 910 86 S1100 86 1120 27"/>
            <use href="#sc-wave-c" y="10"/><use href="#sc-wave-c" y="20"/><use href="#sc-wave-c" y="30"/>
          </svg>
        </div>
        <div class="sc-peer-head">
          ${avatar(p, 'sc-avatar-xl')}
          <div class="sc-peer-identity">
            <div class="sc-peer-name-row">
              <h2>${esc(p.nick)}</h2>
              ${relationPill}
              ${sc?.streak >= 2 ? `<span class="sc-status-pill sc-streak-pill">🔥 ${isRu() ? `${sc.streak} дн.` : `${sc.streak}d`}</span>` : ''}
            </div>
            <div class="sc-peer-subline">
              <span class="sc-tag">#${esc(p.id.slice(0,8))}</span>
              ${typeof p.friends_count === 'number' ? `<span>·</span><span>${isRu() ? `Друзей: ${p.friends_count}` : `Friends: ${p.friends_count}`}</span>` : ''}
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

  async function screen(next=tab, query='') {
    viewingPeer = null;
    peerData = null;
    tab = next === 'chat' ? 'friends' : next;
    const stamp = ++generation;
    status('');
    syncHeaderAndNav();
    if (!me || tab==='profile') { content.innerHTML=profileForm(); return; }
    syncShowcase(false);
    content.innerHTML=loadingView();
    try {
      if (tab==='top') {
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
            const rankCls = p.place <= 3 ? `sc-rank-${p.place}` : '';
            const playsLabel = isRu() ? `${p.plays} просл.` : `${p.plays} ${p.plays === 1 ? 'play' : 'plays'}`;
            return `<div class="sc-row sc-leader-row ${p.id===me.id?'sc-self':''}">
              <span class="sc-rank ${rankCls}">${p.place}</span>
              ${name(p, { selfBadge: true, clickable: true })}
              <div class="sc-stats">
                <strong>${esc(fmtTime(p.seconds))}</strong>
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
            <input name="query" value="${esc(query)}" placeholder="${tr('Найти друзей по нику или коду #…', 'Find friends by nickname or #code…')}" aria-label="${tr('Поиск друзей', 'Find friends')}" minlength="2" maxlength="36" required>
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
  const ready = window.electronAPI.socialIdentity().then(saved=>{
    identityLocked = saved === false;
    if(keyPattern.test(saved)) key=saved;
  });
  async function open() {
    await ready;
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
      try { me=await rpc('me'); }
      catch(e) {
        if (headerCode) headerCode.innerHTML = '';
        nav.innerHTML='';
        content.innerHTML=`<div class="sc-panel sc-error-panel">
          ${empty(tr('Профиль недоступен. Нажмите кнопку обновления вверху для повторной загрузки.', 'Profile unavailable. Click the refresh button above to try again.'))}
          <div class="sc-error-actions">${button('logout', tr('Выйти', 'Sign out'), '', 'sc-danger-ghost')}</div>
        </div>`;
        status(errorText(e),'error'); return;
      }
    }
    if (viewingPeer) return openPeer(viewingPeer, true);
    return screen();
  }

  root.addEventListener('click',async event=>{
    const btn=event.target.closest('[data-action]');
    if(!btn || btn.disabled) return;
    const {action,id}=btn.dataset;
    if (action === 'play-peer-track') {
      const sc = peerData?.showcase;
      if (!sc || !window.JeemSocialHost?.playTrack) return;
      const listKey = btn.dataset.list;
      const idx = Number(btn.dataset.index) || 0;
      if (listKey === 'favorite' && sc.favorite) window.JeemSocialHost.playTrack(sc.favorite);
      else if (listKey === 'nowPlaying' && sc.nowPlaying) window.JeemSocialHost.playTrack(sc.nowPlaying);
      else if (Array.isArray(sc[listKey]) && sc[listKey][idx]) window.JeemSocialHost.playTrack(sc[listKey][idx], sc[listKey], idx);
      return;
    }
    if (action === 'open-peer-artist') {
      if (id && window.JeemSocialHost?.openArtist) window.JeemSocialHost.openArtist(id);
      return;
    }
    btn.disabled=true;
    try {
      if(action==='refresh') {
        peerCache.clear();
        if(key) me=await rpc('me');
        if (me?.share_profile) await syncShowcase(true);
        await open();
      }
      else if(action==='peer') { await openPeer(id); }
      else if(action==='peer-back') { await screen(peerReturnTab || 'friends'); }
      else if(action==='tab' || action==='back') { await screen(id||tab); }
      else if(action==='period') { period=id; await screen(); }
      else if(action==='copy-code') {
        const feedback=btn.querySelector('.sc-code-feedback');
        clearTimeout(btn.feedbackTimer);
        try {
          await navigator.clipboard.writeText(me.id.slice(0,8));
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
        btn.dataset.action=action==='logout'?'exit':'remove';
        btn.textContent=action==='logout'?tr('Ключ сохранён, выйти', 'Key saved, sign out'):tr('Подтвердить', 'Confirm');
        btn.classList.remove('sc-ghost','sc-danger-ghost');
        btn.classList.add('sc-danger');
        status(action==='logout'?tr('Без ключа вернуться в профиль не получится.', 'Without your key, you will not be able to sign back in.'):tr('Нажмите «Подтвердить», чтобы удалить пользователя из друзей.', 'Click "Confirm" to remove this user from friends.'),'warn');
      } else if(action==='exit') {
        if(!await window.electronAPI.saveSocialIdentity(null)) throw Error('storage');
        key=''; me=null; contacts=[]; viewingPeer=null; peerData=null; peerCache.clear(); seconds=plays=0;
        await screen('friends');
      } else if(['invite','accept','remove'].includes(action)) {
        await rpc(action,{peer:id});
        peerCache.delete(id);
        if (viewingPeer === id) await openPeer(id, true);
        else await screen('friends');
      }
    } catch(e) { status(errorText(e),'error'); }
    finally { btn.disabled=false; }
  });

  root.addEventListener('submit',async event=>{
    event.preventDefault();
    const form=event.target, btn=form.querySelector('button[type="submit"]') || form.querySelector('button');
    if(btn.disabled) return;
    const data=new FormData(form), kind=form.dataset.form;
    btn.disabled=true; status('');
    try {
      if(kind==='find') {
        await screen('friends',data.get('query').trim().replace(/^#/,''));
      } else {
        const args={};
        if(kind==='profile') {
          args.nick=data.get('nick').trim();
          if(!args.nick) throw Error('invalid');
          if(data.has('clear')) args.avatar='';
          else if(data.has('avatar')) {
            args.avatar=await localAvatar();
            if(!args.avatar) return status(tr('Сначала выберите фотографию в локальном профиле Jeem.', 'Choose a photo in your local Jeem profile first.'),'warn');
          }
        }
        if(!me) {
          const creating=kind==='profile';
          const token=creating ? Array.from(crypto.getRandomValues(new Uint8Array(32)),b=>b.toString(16).padStart(2,'0')).join('') : data.get('key').trim().toLowerCase();
          const profile=await rpc(creating?'create':'me',args,token);
          if(!await window.electronAPI.saveSocialIdentity(token)) throw Error('storage');
          identityLocked=false;
          key=token; me=profile;
          await screen(creating?'profile':'friends');
          if(creating) status(tr('Профиль создан. Скопируйте и сохраните личный ключ ниже.', 'Profile created. Copy and save your personal key below.'),'success');
        } else {
          args.ranked=data.has('ranked');
          args.share_profile=data.has('share_profile');
          me=await rpc('profile',args);
          if(!me.ranked) seconds=plays=0;
          if(me.share_profile) await syncShowcase(true);
          else { lastShowcaseSig=''; peerCache.delete(me.id); }
          await screen();
          status(tr('Изменения сохранены', 'Changes saved'),'success');
        }
      }
    } catch(e) { status(errorText(e),'error'); }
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
    seconds=Math.min(seconds+delta,120);
    if(played) plays=Math.min(4,plays+1);
    if(seconds>=30) flush();
  }
  window.JeemSocial={open,listen};
  window.addEventListener?.('jeem:langchange', () => {
    status('');
    syncHeaderAndNav();
    if (root.classList?.contains('active')) open();
  });
  document.getElementById('native-audio')?.addEventListener('pause',flush);
  ready.then(async()=>{
    if(!key) return;
    const owner=key;
    try {
      const saved=await rpc('me');
      if(key===owner && !me) {
        me=saved;
        if (me.share_profile) syncShowcase(false);
      }
    } catch { /* The community screen can retry after reconnecting. */ }
  });
})();
