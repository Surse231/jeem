(() => {
  'use strict';
  const TUNE_SCHEMA = [
    { key: 'activity', titleKey: 'grp_activity', opts: ['wake', 'commute', 'work', 'workout', 'sleep'] },
    { key: 'mood', titleKey: 'grp_mood', opts: ['energetic', 'happy', 'calm', 'sad'] },
    { key: 'familiarity', titleKey: 'grp_familiarity', opts: ['favorite', 'unknown', 'popular'] },
    { key: 'language', titleKey: 'grp_language', opts: ['russian', 'foreign', 'instrumental'] },
  ];
  function isRu() {
    const saved = (localStorage.getItem('jeem_ui_lang') || '').toLowerCase();
    if (saved === 'en') return false;
    if (saved === 'ru') return true;
    return /^ru\b/i.test(navigator.language || '');
  }

  function bridge() {
    return window.__jeemHomeBridge || null;
  }

  function esc(str) {
    return String(str == null ? '' : str)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function primaryArtist(raw) {
    return String(raw || '')
      .replace(/\s*-\s*Topic$/i, '')
      .split(/[,;&]|\s+(?:feat\.?|ft\.?|x)\s+/i)[0]
      .trim();
  }

  function formatReleaseDate(rel) {
    if (!rel) return '';
    const ts = Date.parse(rel.releaseDate || '');
    if (!ts || Number.isNaN(ts)) return rel.year || '';
    const d = new Date(ts);
    const sameYear = d.getFullYear() === new Date().getFullYear();
    return d.toLocaleDateString(isRu() ? 'ru-RU' : 'en-US', sameYear
      ? { day: 'numeric', month: 'short' }
      : { day: 'numeric', month: 'short', year: 'numeric' });
  }

  function isFreshRelease(rel) {
    const ts = Date.parse((rel && rel.releaseDate) || '');
    if (!ts || Number.isNaN(ts)) return false;
    const age = Date.now() - ts;
    return age >= -14 * 86400000 && age <= 30 * 86400000;
  }

  function getTod() {
    const h = new Date().getHours();
    if (h >= 5 && h < 12) return 'morning';
    if (h >= 12 && h < 17) return 'day';
    if (h >= 17 && h < 23) return 'evening';
    return 'night';
  }

  function safeCoverUrl(raw) {
    if (typeof raw !== 'string') return '';
    const trimmed = raw.trim();
    if (!trimmed) return '';
    if (typeof window.jeemSafeImageUrl === 'function') {
      return window.jeemSafeImageUrl(trimmed);
    }
    if (/[\u0000-\u001f\u007f]/.test(trimmed)) return '';
    if (/^(?:file|javascript|vbscript):/i.test(trimmed)) return '';
    if (trimmed.startsWith('\\\\') || trimmed.startsWith('//\\')) return '';
    if (trimmed.startsWith('data:')) {
      return /^data:image\/(png|jpe?g|webp|gif|avif|bmp);base64,[a-z0-9+/=\s]+$/i.test(trimmed) ? trimmed : '';
    }
    if (/^\/(?:__ipc\/|api\/(?!image-proxy(?:\?|$)))/i.test(trimmed)) return '';
    return trimmed;
  }

  function thumbUrlOf(track) {
    if (!track) return '';
    const b = bridge();
    if (b && typeof b.getTrackThumb === 'function') {
      const u = safeCoverUrl(b.getTrackThumb(track));
      if (u) return u;
    }
    return safeCoverUrl(track.thumbnail || track.cover || track.image || track.localThumbnail || '');
  }

  function coverListOf(track) {
    const b = bridge();
    if (b && typeof b.getCoverCandidates === 'function') {
      const arr = b.getCoverCandidates(track);
      if (Array.isArray(arr) && arr.length) return arr.map(safeCoverUrl).filter(Boolean);
    }
    const single = thumbUrlOf(track);
    return single ? [single] : [];
  }

  function attachCover(img, track) {
    const list = coverListOf(track);
    if (!list.length) {
      img.style.display = 'none';
      return;
    }
    let idx = 0;
    img.style.display = 'block';
    img.onerror = () => {
      idx++;
      if (idx < list.length) {
        img.style.display = 'block';
        img.classList.remove('img-broken');
        img.src = list[idx];
      } else {
        img.style.display = 'none';
      }
    };
    img.src = list[0];
  }

  function getSavedWaveSettings() {
    return bridge().getWaveSettings();
  }

  const root = document.getElementById('home-wave-hub');
  const $ = selector => root.querySelector(selector);
  const tr = (ru, en) => isRu() ? ru : en;
  const sections = {
    mixes: ['Персональные подборки', 'Personal mixes'],
    recent: ['Недавно слушали', 'Recently played'],
    releases: ['Новинки твоих артистов', 'New from your artists'],
    similar: ['Слушают вместе с', 'Listened to alongside'],
    artists: ['Твои исполнители', 'Your artists'],
    playlists: ['Твои плейлисты', 'Your playlists'],
    trending: ['Сейчас в тренде', 'Trending now'],
  };
  const labels = {
    grp_activity: ['Занятие', 'Activity'], grp_mood: ['Настроение', 'Mood'],
    grp_language: ['Язык', 'Language'], grp_familiarity: ['Характер музыки', 'Familiarity'],
    wake: ['Просыпаюсь', 'Waking up'], commute: ['В дороге', 'On the road'],
    work: ['Работаю', 'Working'], workout: ['Тренировка', 'Workout'], sleep: ['Засыпаю', 'Falling asleep'],
    favorite: ['Любимое', 'Favorites'], unknown: ['Незнакомое', 'Unfamiliar'], popular: ['Популярное', 'Popular'],
    energetic: ['Энергичное', 'Energetic'], happy: ['Весёлое', 'Cheerful'], calm: ['Спокойное', 'Calm'], sad: ['Грустное', 'Sad'],
    russian: ['Русский', 'Russian'], foreign: ['Иностранный', 'Foreign'], instrumental: ['Без слов', 'Instrumental'], '': ['Любой', 'Any'],
    morning: ['Твоё утро', 'Your morning'], day: ['Твой день', 'Your day'], evening: ['Твой вечер', 'Your evening'], night: ['Твоя ночь', 'Your night'],
  };
  const label = key => tr(...(sections[key] || labels[key] || [key, key]));
  const icons = {
    play: 'M6 4v16l13-8Z', pause: 'M6 4h4v16H6zM14 4h4v16h-4z',
    tune: 'M3 7h4m4 0h10M3 17h10m4 0h4M7 5h4v4H7zM13 15h4v4h-4z',
    refresh: 'M20 11a8 8 0 1 0-2 6M20 4v7h-7',
    heart: 'M12 21 3.7 12.5C-2 6.4 6 0 12 6.5 18 0 26 6.4 20.3 12.5Z',
    more: 'M5 12h.2M12 12h.2M19 12h.2', next: 'M9 6l6 6-6 6', prev: 'M15 6l-6 6 6 6',
    note: 'M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0M20 16a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  };
  function icon(name) {
    const solid = ['play','pause'].includes(name);
    return `<svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="${solid?'currentColor':'none'}" stroke="currentColor" stroke-width="${name==='more'?3:1.8}" stroke-linecap="round" stroke-linejoin="round"><path d="${icons[name]}"/></svg>`;
  }
  function button(action, text, symbol, extra = '') {
    return `<button type="button" data-act="${action}" title="${esc(text)}" aria-label="${esc(text)}" ${extra}>${icon(symbol)}</button>`;
  }

  const orderKey = 'jeem_wave_order';
  const hiddenKey = 'jeem_wave_hidden';
  function readArray(key) {
    try {
      const value = JSON.parse(localStorage.getItem(key));
      return Array.isArray(value) ? value : [];
    } catch { return []; }
  }
  function order() {
    const legacy = { 'sp-made-sec':'mixes', 'sp-quick-sec':'recent', 'sp-releases-sec':'releases', 'sp-artists-sec':'artists', 'sp-trend-sec':'trending' };
    const saved = readArray(orderKey);
    const ids = saved.length ? saved : ['mixes', ...readArray('jeem_home_order').map(k => legacy[k])];
    return [...new Set([...ids, ...Object.keys(sections)])].filter(id => Object.hasOwn(sections,id));
  }
  function visible(id) {
    const key = {mixes:'my_wave', recent:'jump_back', artists:'fav_artists', similar:'my_wave', trending:'my_wave'}[id];
    return !readArray(hiddenKey).includes(id) && (!key || bridge().enabled(key));
  }
  function arrange() {
    order().forEach((id,i) => {
      const node = $('#hw-' + id);
      if (node) {
        node.style.order = i;
        node.hidden = !visible(id) || !node.childElementCount;
      }
    });
  }
  function customize(container) {
    const defs = {};
    for (const id of order()) {
      defs[id] = {
        name: label(id), icon: icon('note'),
        visibility: () => !readArray(hiddenKey).includes(id),
        setVisible(on) {
          const hidden = new Set(readArray(hiddenKey));
          if (on) hidden.delete(id); else hidden.add(id);
          localStorage.setItem(hiddenKey, JSON.stringify([...hidden]));
          refresh();
        },
      };
    }
    bridge().makeOrderList(container, order, orderKey, defs, arrange);
  }
  function resetOrder() {
    localStorage.removeItem(orderKey);
    localStorage.removeItem(hiddenKey);
    refresh();
  }

  let period, lang, busy = false, retune = false;
  let waveStartGen = 0, waveStartAbort = null;
  let trending = [];
  let mixes = [[],[],[]], recent = [], related = [], releases = [], playlists = [];
  const mixSessions = [null,null,null];
  let mixSelection = null;
  function mount() {
    root.setAttribute('data-i18n-fixed','');
    root.innerHTML = `<div class="hw-intro">
      <canvas aria-hidden="true"></canvas>
      <div class="hw-copy">
        <p id="hw-greeting"></p><h1>${tr('Моя волна','My Wave')}</h1>
        <div class="hw-controls">
          <button type="button" id="hw-start" data-act="start"></button>
          <button type="button" id="hw-tune" data-act="tune" aria-expanded="false" aria-controls="hw-options">${icon('tune')}${tr('Настроить','Tune')}</button>
        </div>
        <p id="hw-summary"></p>
        <div id="hw-options" hidden>
          ${TUNE_SCHEMA.map(g => `<fieldset><legend>${label(g.titleKey)}</legend>${(g.key==='language'?['',...g.opts]:g.opts).map(v =>
            `<button type="button" data-act="option" data-group="${g.key}" data-value="${v}">${label(v)}</button>`).join('')}</fieldset>`).join('')}
          <div class="hw-actions"><button data-act="reset">${tr('Сбросить','Reset')}</button><button data-act="done">${tr('Готово','Done')}</button></div>
        </div>
      </div>
    </div><div id="hw-onboard" hidden></div>
    ${Object.keys(sections).map(id => `<section id="hw-${id}" hidden></section>`).join('')}`;
    watchCanvas($('canvas'));
  }
  function syncPlayState() {
    if (!$('#hw-start')) return;
    const state = bridge().getState();
    const playing = state.waveActive && !retune && state.isPlaying;
    const btn = $('#hw-start');
    const text = busy ? tr('Загрузка…','Loading…') : playing ? tr('Пауза','Pause') : tr('Слушать','Listen');
    if (btn.textContent !== text) btn.innerHTML = icon(playing?'pause':'play') + text;
    btn.disabled = busy;
  }
  function syncSettings() {
    const settings = getSavedWaveSettings();
    const names = TUNE_SCHEMA.map(g => settings[g.key]).filter(Boolean).map(label);
    if (settings.similarArtist) names.push(settings.similarArtist);
    $('#hw-summary').textContent = names.join(' · ');
    $('#hw-summary').title = names.join(' · ');
    root.querySelectorAll('[data-group]').forEach(btn => {
      btn.setAttribute('aria-pressed', String(settings[btn.dataset.group] === btn.dataset.value));
    });
    syncPlayState();
  }
  function drawer(open, anchor) {
    const box = $('#hw-options');
    box.hidden = !open;
    $('#hw-tune').setAttribute('aria-expanded', String(open));
    if (open) {
      const vpH = typeof innerHeight === 'number' ? innerHeight : (window.innerHeight || 800);
      const introRect = anchor ? $('.hw-intro')?.getBoundingClientRect() : null;
      if (anchor && introRect && introRect.width > 0) {
        box.style.left = '0px';
        box.style.top = '0px';
        box.style.maxHeight = '';
        const boxW = box.offsetWidth || Math.min(456, introRect.width);
        const boxH = box.scrollHeight || box.offsetHeight || 288;
        const maxLeft = Math.max(0, introRect.width - boxW);
        const left = Math.round(Math.max(0, Math.min(maxLeft, anchor.clientX - introRect.left - boxW / 2)));
        const availBottom = vpH - 100;
        let top = Math.round(Math.max(8, Math.min(introRect.height - 16, anchor.clientY - introRect.top + 14)));
        if (introRect.top + top + boxH > availBottom) {
          top = Math.max(8, Math.min(top, Math.round(availBottom - introRect.top - boxH)));
        }
        box.style.left = `clamp(0px, ${left}px, calc(100% - ${boxW}px))`;
        box.style.top = top + 'px';
      } else {
        box.style.left = '';
        box.style.top = '';
      }
      box.style.maxHeight = Math.max(145, vpH - box.getBoundingClientRect().top - 100) + 'px';
      const moodGroup = box.querySelector?.('[data-group="mood"]')?.closest?.('fieldset');
      if (moodGroup && box.clientHeight > 0 && moodGroup.offsetTop + moodGroup.offsetHeight > box.clientHeight) {
        box.scrollTop = Math.max(0, moodGroup.offsetTop - 12);
      } else {
        box.scrollTop = 0;
      }
    }
  }
  function setFilters(btn) {
    const next = getSavedWaveSettings();
    if (btn) {
      const {group,value} = btn.dataset;
      next[group] = next[group] === value ? '' : value;
    } else Object.keys(next).forEach(key => next[key] = '');
    bridge().saveWaveSettings(next);
    waveStartGen++;
    if (waveStartAbort) {
      try { waveStartAbort.abort(); } catch {}
      waveStartAbort = null;
    }
    if (busy) busy = false;
    retune = true;
    syncSettings();
  }
  function usable(track) {
    return track && track.title && !track.isPodcast && bridge().allowed(track);
  }
  function unique(tracks, limit, seen = new Set()) {
    const out = [];
    for (const t of tracks) {
      if (!usable(t)) continue;
      const key = bridge().trackKey(t);
      if (seen.has(key) || (t.id && seen.has('id:' + t.id))) continue;
      seen.add(key);
      if (t.id) seen.add('id:' + t.id);
      out.push(t);
      if (out.length >= limit) break;
    }
    return out;
  }
  function covers(container, tracks) {
    container.querySelectorAll('img[data-cover]').forEach(img => {
      const t = tracks[Number(img.dataset.cover)];
      if (t) attachCover(img,t);
    });
  }
  function shelf(id, html, title = label(id), actions = '') {
    const node = $('#hw-' + id);
    if (!node) return;
    if (!html) { node.replaceChildren(); node.hidden = true; return; }
    const prevScroller = node.querySelector?.('.hw-scroll');
    const prevLeft = prevScroller ? prevScroller.scrollLeft : 0;
    const arrows = button('prev',tr('Назад','Previous'),'prev') + button('next',tr('Далее','Next'),'next');
    node.innerHTML = `<header><h2>${esc(title)}</h2>${actions}<span class="hw-arrows">${arrows}</span></header><div class="hw-scroll">${html}</div>`;
    node.hidden = !visible(id);
    const row = node.lastElementChild;
    if (row && prevLeft > 0) row.scrollLeft = prevLeft;
    const nav = node.querySelector('.hw-arrows');
    const sync = () => {
      nav.hidden = row.scrollWidth <= row.clientWidth + 1;
      nav.firstElementChild.disabled = row.scrollLeft <= 1;
      nav.lastElementChild.disabled = row.scrollLeft + row.clientWidth >= row.scrollWidth - 1;
    };
    row.onscroll = sync;
    row.onwheel = e => {
      if (e.deltaX || !e.shiftKey || nav.hidden) return;
      e.preventDefault();
      row.scrollLeft += e.deltaY;
    };
    row._sync = sync;
    requestAnimationFrame(sync);
  }

  function renderRecent() {
    recent = unique(bridge().getJumpBack(), 6);
    const node = $('#hw-recent');
    node.hidden = !recent.length || !visible('recent');
    if (!recent.length) { node.replaceChildren(); return; }
    node.innerHTML = `<header><h2>${label('recent')}</h2><button data-act="history">${tr('Все','All')}${icon('next')}</button></header>
      <div class="hw-list" style="--hw-rows:${Math.min(3, recent.length)}">${recent.map((t,i) => `<div class="hw-line" data-i="${i}">
        <button class="hw-track" data-act="recent"><span class="hw-art">${icon('note')}<img alt="" data-cover="${i}"><span>${icon('play')}</span></span>
        <span class="hw-text"><strong>${esc(t.title)}</strong><small>${esc(t.artist)}</small></span></button>
        ${button('like',tr('Любимые','Favorite'),'heart',`aria-pressed="${bridge().isFavorite(t)}"`)}
        ${button('more',tr('Ещё','More'),'more')}
      </div>`).join('')}</div>`;
    covers(node,recent);
  }

  function rememberTracks(seen, tracks) {
    const b = bridge();
    for (const t of tracks) {
      if (!t) continue;
      seen.add(b.trackKey(t));
      if (t.id) seen.add('id:' + t.id);
    }
    return seen;
  }

  function knownMixTracks(state) {
    return rememberTracks(new Set(bridge().getKnownTrackKeys()),[...state.favorites, ...state.history, state.currentTrack]);
  }

  function mixPools(state, index, incoming = []) {
    const b = bridge();
    const base = [...state.vibeTracks, ...b.getMixPool(), ...b.getTrendingCached()];
    const familiar = [...state.favorites.slice(0,120), ...state.history.slice(0,120)];
    const heard = [...state.favorites, ...state.history, state.currentTrack];
    const known = knownMixTracks(state);
    const isKnown = t => known.has(b.trackKey(t)) || (t.id && known.has('id:' + t.id));
    const artists = new Set([...b.getKnownArtists(), ...heard.map(t => t?.artist)].map(b.artistKey).filter(Boolean));
    const personal = [...(index === 0 ? incoming : []), ...sources.personal, ...state.vibeTracks].filter(Boolean);
    const discovery = [...(index === 1 ? incoming : []), ...sources.discovery, ...sources.personal, ...base].filter(t => t && !isKnown(t));
    const knownArtist = t => artists.has(b.artistKey(t.artist));
    return [
      [personal.filter(t => !isKnown(t)), [...personal.filter(isKnown), ...state.favorites.slice(0,120)]],
      [discovery.filter(knownArtist), discovery.filter(t => !knownArtist(t))],
      [[...(index === 2 ? incoming : []), ...sources.time, ...base, ...familiar]],
    ];
  }

  function* mixTracks(index, pools, seen, offset = 0) {
    function* available(pool) {
      for (const t of pool) {
        if (unique([t],1,seen).length) yield t;
      }
    }
    const [primary,secondary] = pools.map(available);
    const interval = index === 0 ? 7 : 2;
    for (let n=offset+1; n<=offset+20; n++) {
      const fromSecondary = secondary && n % interval === 0;
      let track = (fromSecondary ? secondary : primary).next().value;
      if (!track && fromSecondary) track = primary.next().value;
      if (!track && !fromSecondary && index === 1) track = secondary.next().value;
      if (!track) return;
      yield track;
    }
  }

  function renderMixes() {
    const b = bridge(), state = b.getState();
    const previewSeen = new Set();
    for (const s of mixSessions) {
      if (s?.tracks.length) rememberTracks(previewSeen, s.tracks.slice(Math.max(0, s.cursor), Math.max(0, s.cursor) + 3));
    }
    mixes = mixPools(state).map((pool,i) => {
      const session = mixSessions[i];
      if (session?.tracks.length) return session.tracks.slice(Math.max(0,session.cursor)).filter(usable).slice(0,20);
      if (session?.transition) return unique(sources.time,20);
      const distinct = [...mixTracks(i,pool,new Set(previewSeen))];
      const chosen = distinct.length ? distinct : [...mixTracks(i,pool,new Set())];
      rememberTracks(previewSeen, chosen.slice(0,3));
      return chosen;
    });
    renderMixCards();
    const empty = $('#hw-onboard');
    empty.hidden = Boolean(state.favorites.length || state.history.length || b.getListenedArtists().length);
    if (!empty.hidden) empty.innerHTML = `<button data-act="search">${tr('Найди любимых исполнителей','Find your favorite artists')}${icon('next')}</button>`;
  }

  function renderMixCards() {
    const node = $('#hw-mixes');
    const names = [tr('Для тебя','For you'), tr('Открытия','Discover'), label(period)];
    const hints = [tr('По твоему вкусу','Made for you'),tr('Новые треки','New to you'),tr('По времени суток','For this time of day')];
    const previews = mixes.map(list => ({
      artists: [...new Set(list.map(t => primaryArtist(t.artist)).filter(Boolean))].slice(0,3),
      art: [...new Set(list.map(thumbUrlOf).filter(Boolean))].slice(0,3),
    }));
    const signature = JSON.stringify([names,previews]);
    if (node._sig !== signature) {
      const focused = node.contains(document.activeElement) ? document.activeElement.dataset.i : null;
      node._sig = signature;
      node.innerHTML = previews.map(({artists,art},i) => {
        return `<button class="hw-mix hw-m${i}" data-act="mix" data-i="${i}">
          <span class="hw-stack">${art.length ? art.map(url => `<img alt="" src="${esc(url)}">`).join('') : icon('note')}</span>
          <span class="hw-badge">${icon('play')}</span>
          <strong>${names[i]}</strong><small>${esc(artists.join(', ') || hints[i])}</small></button>`;
      }).join('');
      if (focused != null) node.querySelector(`[data-i="${focused}"]`)?.focus({preventScroll:true});
    }
    node.hidden = !node.childElementCount || !visible('mixes');
  }

  function renderReleases(list) {
    releases = (Array.isArray(list) ? list : []).filter(r => r && !bridge().artistBlocked(r.artist));
    shelf('releases', releases.map((r,i) => {
      const cover = safeCoverUrl(r.cover);
      return `<button class="hw-tile" data-act="release" data-i="${i}">
      <span class="hw-art">${icon('note')}${cover?`<img loading="lazy" alt="" src="${esc(cover)}">`:''}
      ${isFreshRelease(r)?`<b>${tr('Новое','New')}</b>`:''}</span>
      <strong>${esc(r.title)}</strong><small>${esc(r.artist)}</small><small>${esc(formatReleaseDate(r))}</small></button>`;
    }).join(''));
  }

  let seed = '', seedId = '', pending = false, trendingBusy = false;
  function renderSimilar() {
    const actions = `<button data-act="radio">${icon('play')}${tr('Радио','Radio')}</button>` +
      button('refresh',tr('Обновить','Refresh'),'refresh',pending?'disabled':'');
    shelf('similar',related.map((t,i) => `<button class="hw-tile" data-act="related" data-i="${i}">
      <span class="hw-art">${icon('note')}<img loading="lazy" alt="" data-cover="${i}"><span>${icon('play')}</span></span>
      <strong>${esc(t.title)}</strong><small>${esc(t.artist)}</small></button>`).join(''),label('similar')+' '+seed,actions);
    covers($('#hw-similar'),related);
  }
  function renderTrending() {
    const rawTrending = bridge()?.getTrendingCached?.();
    trending = unique(Array.isArray(rawTrending) ? rawTrending : [], 20);
    const node = $('#hw-trending');
    if (!node) return;
    if (!trending.length) {
      node.replaceChildren();
      node.hidden = true;
      return;
    }
    const prevScroller = node.querySelector?.('.hw-scroll');
    const prevLeft = prevScroller ? prevScroller.scrollLeft : 0;
    const b = bridge();
    const lead = trending[0];
    const rest = trending.slice(1);
    const cols = [];
    for (let i = 0; i < rest.length; i += 4) cols.push(rest.slice(i, i + 4));
    const arrows = rest.length
      ? `<span class="hw-arrows">${button('prev',tr('Назад','Previous'),'prev')}${button('next',tr('Далее','Next'),'next')}</span>`
      : '';
    const actions = `<button type="button" data-act="trend-all">${icon('play')}${tr('Слушать чарт','Play chart')}</button>` +
      button('trend-refresh',tr('Обновить чарт','Refresh chart'),'refresh',trendingBusy?'disabled':'');
    node.innerHTML = `<header><h2>${esc(label('trending'))}</h2>${actions}${arrows}</header>
      <div class="hw-trend-layout${rest.length ? '' : ' hw-trend-solo'}">
        <div class="hw-trend-lead" data-i="0">
          <img class="hw-trend-bg" alt="" aria-hidden="true" data-cover="0">
          <div class="hw-trend-lead-top">
            <span class="hw-trend-pill">#1 · ${tr('Лидер чарта','Chart #1')}</span>
            <span class="hw-trend-lead-acts">
              ${button('trend-like',tr('Любимые','Favorite'),'heart',`aria-pressed="${b.isFavorite(lead)}"`)}
              ${button('trend-more',tr('Ещё','More'),'more')}
            </span>
          </div>
          <button type="button" class="hw-trend-lead-play" data-act="trend">
            <span class="hw-art">${icon('note')}<img loading="lazy" alt="" data-cover="0"><span>${icon('play')}</span></span>
            <span class="hw-text"><strong>${esc(lead.title)}</strong><small>${esc(lead.artist)}</small></span>
          </button>
        </div>
        ${rest.length ? `<div class="hw-scroll hw-trend-scroll">${cols.map((group, c) =>
          `<div class="hw-trend-col">${group.map((t, r) => {
            const idx = 1 + c * 4 + r;
            return `<div class="hw-trend-row" data-i="${idx}">
              <button type="button" class="hw-trend-track" data-act="trend">
                <span class="hw-trend-rank">${idx + 1}</span>
                <span class="hw-art">${icon('note')}<img loading="lazy" alt="" data-cover="${idx}"><span>${icon('play')}</span></span>
                <span class="hw-text"><strong>${esc(t.title)}</strong><small>${esc(t.artist)}</small></span>
              </button>
              ${button('trend-like',tr('Любимые','Favorite'),'heart',`aria-pressed="${b.isFavorite(t)}"`)}
              ${button('trend-more',tr('Ещё','More'),'more')}
            </div>`;
          }).join('')}</div>`).join('')}</div>` : ''}
      </div>`;
    node.hidden = !visible('trending');
    covers(node, trending);
    const row = node.querySelector('.hw-scroll');
    const nav = node.querySelector('.hw-arrows');
    if (row && nav) {
      if (prevLeft > 0) row.scrollLeft = prevLeft;
      const sync = () => {
        nav.hidden = row.scrollWidth <= row.clientWidth + 1;
        nav.firstElementChild.disabled = row.scrollLeft <= 1;
        nav.lastElementChild.disabled = row.scrollLeft + row.clientWidth >= row.scrollWidth - 1;
      };
      row.onscroll = sync;
      row.onwheel = e => {
        if (e.deltaX || !e.shiftKey || nav.hidden) return;
        e.preventDefault();
        row.scrollLeft += e.deltaY;
      };
      row._sync = sync;
      requestAnimationFrame(sync);
    }
  }

  function renderLibrary() {
    const b = bridge();
    const artists = b.getListenedArtists().slice(0,10);
    const node = $('#hw-artists');
    const sig = JSON.stringify([lang,artists]);
    if (visible('artists') && node._sig !== sig) {
      node._sig = sig;
      shelf('artists',artists.length ? '<span></span>' : '');
      if (artists.length) {
        const row = node.lastElementChild;
        row.replaceChildren(...artists.map(b.artistCard));
        row._sync();
      }
    }
    playlists = b.getPlaylists();
    shelf('playlists',playlists.map((pl,i) => `<button class="hw-tile" data-act="playlist" data-i="${i}">
      <span class="hw-art"></span><strong>${esc(pl.name)}</strong></button>`).join(''));
    root.querySelectorAll('#hw-playlists .hw-art').forEach((art,i) => b.playlistCover(art,playlists[i]));
  }

  const sources = { personal:[], discovery:[], time:[] };
  const jobs = new Map();
  const releaseOpts = { maxAgeDays: 0, limit: 16, onePerArtistOnly: true };
  function request(key, signature, producer, done, force = false) {
    const prev = jobs.get(key);
    if (prev?.signature === signature && (prev.busy || (!force && Date.now() < prev.until))) return;
    const job = { signature, busy:true };
    jobs.set(key,job);
    Promise.resolve().then(producer).catch(() => []).then(data => {
      if (jobs.get(key) !== job) return;
      job.until = Date.now() + (data?.length ? 30 * 60000 : 60000);
      done(data || []);
    }).finally(() => { job.busy = false; });
  }
  function loadSimilar(force = false) {
    if (!seed || !visible('similar')) return;
    const artist = seed, id = seedId;
    request('similar', artist, () => bridge().fetchWaveTracks(16,{
      settings:{similarArtist:artist,similarTrackId:id}, unmixed:true,
      extraAvoid:{ids:force?related.map(t => t.id):[]}, signal:AbortSignal.timeout(18000),
    }), tracks => {
      if (seed !== artist) return;
      pending = false;
      const items = unique(tracks.filter(t => !id || t.id !== id),12);
      if (items.length) {
        related = items;
        window.HomeCache.set('wave_similar',{artist,items});
      } else if (force) bridge().showToast(tr('Нет новых рекомендаций','No new recommendations'));
      renderSimilar();
    },force);
    pending = Boolean(jobs.get('similar')?.busy);
    renderSimilar();
  }
  function refresh(force = false) {
    const b = bridge();
    if (!b || !document.body.classList.contains('home-wave')) return;
    if (!root.childElementCount || lang !== isRu()) {
      lang = isRu();
      mount();
    }
    checkMixPeriod();
    const state = b.getState();
    $('#hw-greeting').textContent = tr(...{
      morning:['Доброе утро','Good morning'], day:['Добрый день','Good afternoon'],
      evening:['Добрый вечер','Good evening'], night:['Доброй ночи','Good night'],
    }[period]);
    syncSettings();
    renderRecent();
    renderLibrary();
    const day = new Date(new Date().getTime() - 5 * 3600000).toDateString();
    const epoch = b.tasteEpoch?.() || '';
    const profiles = {personal:{},discovery:{familiarity:'unknown'},time:{activity:period}};
    for (const [key,settings] of Object.entries(profiles)) {
      if (!visible('mixes')) break;
      const signature = key === 'time'
        ? ['r2', day, state.region, period].join('|')
        : ['r2', day, state.region, '', epoch].join('|');
      const cached = window.HomeCache.get('wave_'+key, 48*3600000);
      const stale = Boolean(cached && cached.signature !== signature);
      if (cached?.signature === signature) sources[key] = cached.items;
      else if (key !== 'time' && Array.isArray(cached?.items) && cached.items.length) sources[key] = cached.items;
      else if (key !== 'time' || !mixSessions[2]?.transition) sources[key] = [];
      if (key === 'time' && mixSessions[2]?.transition) continue;
      if (sources[key].length && !stale && !force) continue;
      request(key,signature,() => b.fetchWaveTracks(24,{settings,unmixed:true,signal:AbortSignal.timeout(20000)}),tracks => {
        if (!tracks.length || (key === 'time' && settings.activity !== period)) return;
        sources[key] = tracks;
        window.HomeCache.set('wave_'+key,{signature,items:tracks});
        renderMixes();
      },force);
    }
    renderMixes();
    if (visible('trending')) {
      renderTrending();
      request('trending',state.region,async () => {
        trendingBusy = true;
        renderTrending();
        try {
          if (typeof b.loadTrending === 'function') await b.loadTrending(force);
          const next = b.getTrendingCached?.();
          return Array.isArray(next) ? next : [];
        } catch {
          return Array.isArray(b.getTrendingCached?.()) ? b.getTrendingCached() : [];
        } finally {
          trendingBusy = false;
        }
      },items => {
        renderTrending();
        if (force && (!Array.isArray(items) || !items.length)) {
          b.showToast?.(tr('Не удалось загрузить чарт','Could not load chart'));
        }
      },force);
    }
    const artists = b.getListenedArtists();
    const cached = b.getCachedNewReleases(releaseOpts);
    renderReleases(cached || []);
    if (!artists.length) jobs.delete('releases');
    if (artists.length && visible('releases')) {
      request('releases',artists.join('|'),async () => (await b.fetchNewReleases(force,releaseOpts)).releases,
        list => { if (list.length) renderReleases(list); },force);
    }
    const track = [state.currentTrack, ...recent].find(t => usable(t) && t.artist);
    const artist = primaryArtist(track?.artist || artists[0]);
    if (force || seed !== artist) {
      jobs.delete('similar');
      seed = artist;
      seedId = track?.id || '';
      const saved = window.HomeCache.get('wave_similar');
      related = saved?.artist === seed ? saved.items : [];
    }
    related = unique(related,12);
    if (seed && visible('similar')) loadSimilar(force); else renderSimilar();
    arrange();
  }


  function play(list, index = 0, wave = false) {
    const track = list[index];
    const queue = list.filter(usable);
    if (!queue.includes(track)) { refresh(); return; }
    bridge().playTrack(track,queue,queue.indexOf(track),wave?'wave':list===recent?'history':'mix');
  }
  function getMixSession(index) {
    return mixSessions[index] ??= {index, period, cursor:-1, tracks:[], seen:new Set()};
  }

  function isTimeMixExpired(session) {
    return session?.index === 2 && session.period !== getTod();
  }

  function checkMixPeriod() {
    const next = getTod();
    if (period === next) return false;
    period = next;
    sources.time = [];
    mixSessions[2] = null;
    if (isTimeMixExpired(bridge()?.getActiveMix())) {
      const session = getMixSession(2);
      session.transition = true;
      refillMix(session);
    }
    return true;
  }

  function otherMixTracks(excludeIndex) {
    const out = [];
    for (let i = 0; i < mixSessions.length; i++) {
      if (i === excludeIndex || !mixSessions[i]?.tracks?.length) continue;
      out.push(...mixSessions[i].tracks);
    }
    return out;
  }

  function isSameTrack(a, b) {
    if (!a || !b) return false;
    if (a.id && b.id && a.id === b.id) return true;
    return bridge().trackKey(a) === bridge().trackKey(b);
  }

  function appendMix(session, incoming = []) {
    const b = bridge(), state = b.getState();
    const {index,tracks} = session;
    rememberTracks(session.seen,tracks);
    const baseSeen = rememberTracks(new Set(session.seen),[state.currentTrack]);
    if (index === 1) knownMixTracks(state).forEach(key => baseSeen.add(key));
    const pools = session.transition && session.cursor < 0
      ? [[...incoming, ...sources.time]]
      : mixPools(state,index,incoming)[index];
    const distinctSeen = rememberTracks(new Set(baseSeen), otherMixTracks(index));
    let added = [...mixTracks(index,pools,distinctSeen,tracks.length)];
    if (!added.length) added = [...mixTracks(index,pools,baseSeen,tracks.length)];
    if (!added.length) return;
    tracks.push(...added);
    rememberTracks(session.seen,added);
    b.mixQueueChanged(session);
    if ($('#hw-mixes')) renderMixes();
  }

  function refillMix(session) {
    if (session.loading) return session.loading;
    const b = bridge();
    rememberTracks(session.seen,session.tracks);
    const seen = new Set(session.seen);
    if (session.index === 1) knownMixTracks(b.getState()).forEach(key => seen.add(key));
    const ids = [], keys = [];
    for (const key of seen) {
      if (key.startsWith('id:')) ids.push(key.slice(3));
      else keys.push(key);
    }
    const profiles = session.index === 0 ? [{}]
      : session.index === 1 ? [{}, {familiarity:'unknown'}]
      : [{activity:session.period}];
    session.loading = Promise.all(profiles.map(settings => Promise.resolve().then(() => b.fetchWaveTracks(24,{
      settings, unmixed:true, extraAvoid:{ids,keys}, signal:AbortSignal.timeout(18000),
    })).catch(() => []))).then(results => {
      if (!isTimeMixExpired(session)) appendMix(session,results.flat());
    }).finally(() => { session.loading = null; });
    return session.loading;
  }

  function nextMixIndex(session, start, avoidTrack = null) {
    for (let i=Math.max(0,start); i<session.tracks.length; i++) {
      if (usable(session.tracks[i]) && (!avoidTrack || !isSameTrack(session.tracks[i], avoidTrack))) return i;
    }
    return -1;
  }

  function hasMixNext(session) {
    return !isTimeMixExpired(session) && nextMixIndex(session,session.cursor+1) >= 0;
  }

  function onMixPlayback(session) {
    if ($('#hw-mixes')) renderMixes();
    const remaining = session.tracks.slice(session.cursor+1).filter(usable).length;
    if (remaining <= 3 && !isTimeMixExpired(session)) refillMix(session);
  }

  function noMixTracks() {
    bridge().showToast(tr('Нет новых треков для подборки','No new tracks for this mix'));
  }

  async function playMix(index) {
    if (checkMixPeriod()) refresh();
    const b = bridge(), session = getMixSession(index);
    if (b.getActiveMix() === session) {
      mixSelection = null;
      return advanceMix(session);
    }
    if (mixSelection?.session === session) return;
    const choice = {session}, token = b.getState().playbackToken;
    mixSelection = choice;
    try {
      if (!session.tracks.length) appendMix(session);
      const avoid = b.getState().currentTrack;
      const start = session.cursor + 1;
      let next = nextMixIndex(session,start,avoid);
      if (next < 0) {
        await refillMix(session);
        if (mixSelection !== choice || b.getState().playbackToken !== token || isTimeMixExpired(session)) return;
        next = nextMixIndex(session,start,avoid);
      }
      if (next < 0) noMixTracks();
      else b.playHomeMix(session,next);
    } finally {
      if (mixSelection === choice) {
        mixSelection = null;
        const active = b.getActiveMix();
        if (active?.waiting) advanceMix(active,true);
      }
    }
  }

  async function advanceMix(session, natural = false) {
    const b = bridge();
    if (b.getActiveMix() !== session) return;
    if (mixSelection || session.advancing) {
      session.waiting ||= natural;
      return;
    }
    if (checkMixPeriod()) refresh();
    const token = b.getState().playbackToken;
    session.advancing = true;
    try {
      while (b.getActiveMix() === session && !mixSelection && b.getState().playbackToken === token) {
        const target = isTimeMixExpired(session) ? getMixSession(2) : session;
        const start = target === session ? session.cursor+1 : 0;
        if (target !== session && !target.tracks.length) appendMix(target);
        let next = nextMixIndex(target,start);
        if (next >= 0) return b.playHomeMix(target,next);
        session.waiting ||= natural;
        await refillMix(target);
        if (b.getActiveMix() !== session || mixSelection || b.getState().playbackToken !== token) return;
        if (isTimeMixExpired(target)) {
          if (checkMixPeriod()) refresh();
          continue;
        }
        next = nextMixIndex(target,start);
        if (next >= 0) return b.playHomeMix(target,next);
        noMixTracks();
        return;
      }
    } finally {
      session.advancing = false;
    }
  }
  async function start() {
    const b = bridge();
    if (!b) return;
    if (!retune && !busy && b.getState().waveActive) return b.togglePlayPause();
    if (busy && !retune) return;
    const gen = ++waveStartGen;
    if (waveStartAbort) {
      try { waveStartAbort.abort(); } catch {}
    }
    const ac = typeof AbortController === 'function' ? new AbortController() : null;
    waveStartAbort = ac;
    busy = true;
    syncPlayState();
    try {
      const active = Object.values(getSavedWaveSettings()).some(Boolean);
      const queue = unique([...sources.personal, ...b.getState().vibeTracks, ...mixes[0]],20);
      if (!active && queue.length) {
        if (gen !== waveStartGen) return;
        play(queue,0,true);
      } else {
        const started = await b.startWave(ac ? { signal: ac.signal, generation: gen } : undefined);
        if (gen !== waveStartGen || !started) return;
      }
      retune = false;
    } finally {
      if (gen === waveStartGen) {
        busy = false;
        waveStartAbort = null;
        syncPlayState();
      }
    }
  }
  root.addEventListener('click',e => {
    const btn = e.target.closest('button[data-act]');
    if (!btn) return;
    const i = Number(btn.closest('[data-i]')?.dataset.i);
    const b = bridge();
    switch (btn.dataset.act) {
      case 'start': start(); break;
      case 'tune': drawer($('#hw-options').hidden); break;
      case 'done': drawer(false); $('#hw-tune').focus(); break;
      case 'option': setFilters(btn); break;
      case 'reset': setFilters(); break;
      case 'search': b.searchArtists(); break;
      case 'mix': playMix(i); break;
      case 'recent': play(recent,i); break;
      case 'history': b.openHistory(); break;
      case 'like': b.toggleFavorite(recent[i]); break;
      case 'more': b.contextMenu(e,recent[i]); break;
      case 'release': b.openAlbum(releases[i]); break;
      case 'related': play(related,i); break;
      case 'trend': play(trending,i); break;
      case 'trend-all': play(trending,0); break;
      case 'trend-refresh':
        if (!trendingBusy) {
          trendingBusy = true;
          renderTrending();
          request('trending', b.getState().region, async () => {
            try {
              if (typeof b.loadTrending === 'function') await b.loadTrending(true);
              const next = b.getTrendingCached?.();
              return Array.isArray(next) ? next : [];
            } catch {
              return Array.isArray(b.getTrendingCached?.()) ? b.getTrendingCached() : [];
            } finally {
              trendingBusy = false;
            }
          }, items => {
            renderTrending();
            if (!Array.isArray(items) || !items.length) {
              b.showToast?.(tr('Не удалось загрузить чарт','Could not load chart'));
            }
          }, true);
        }
        break;
      case 'trend-like': b.toggleFavorite(trending[i]); break;
      case 'trend-more': b.contextMenu(e,trending[i]); break;
      case 'refresh': loadSimilar(true); break;
      case 'radio':
        b.openWavePage({similarArtist:seed,similarTrackId:seedId,preloadedTracks:related,autoStart:true});
        break;
      case 'playlist': b.openPlaylist(playlists[i].id); break;
      case 'prev': case 'next': {
        const row = btn.closest('section').querySelector('.hw-scroll');
        if (row) row.scrollBy({left:(btn.dataset.act==='next'?1:-1)*row.clientWidth*.84,behavior:reduced()?'instant':'smooth'});
        break;
      }
    }
  });
  root.addEventListener('contextmenu',e => {
    const item = e.target.closest('.hw-line,[data-act="related"],.hw-trend-lead,.hw-trend-row');
    if (!item) return;
    e.preventDefault();
    const list = item.dataset.act === 'related' ? related
      : (item.classList.contains('hw-trend-lead') || item.classList.contains('hw-trend-row')) ? trending
      : recent;
    const track = list[Number(item.dataset.i)];
    if (track) bridge().contextMenu(e, track);
  });
  let dragRaf = 0, dragGlideEl = null;
  function stopDragInertia() {
    if (dragRaf) {
      cancelAnimationFrame(dragRaf);
      dragRaf = 0;
    }
    if (dragGlideEl) {
      dragGlideEl.classList?.remove('hw-gliding');
      dragGlideEl = null;
    }
  }
  root.addEventListener('wheel', stopDragInertia, { passive: true });
  root.addEventListener('dragstart', e => {
    if (e.target.closest?.('.hw-scroll, #hw-mixes')) e.preventDefault();
  });
  root.addEventListener('pointerdown', e => {
    if (e.button !== 0 || e.pointerType === 'touch') return;
    const scroller = e.target.closest?.('.hw-scroll, #hw-mixes');
    if (!scroller || scroller.scrollWidth <= scroller.clientWidth + 1) return;
    stopDragInertia();
    const startX = e.clientX, startScroll = scroller.scrollLeft;
    let dragged = false, lastX = startX, lastTime = Date.now(), velocity = 0;
    const onMove = ev => {
      const dx = ev.clientX - startX;
      if (!dragged) {
        if (Math.abs(dx) <= 5) return;
        dragged = true;
        scroller.classList?.add('hw-dragging');
      }
      ev.preventDefault?.();
      const now = Date.now();
      const dt = Math.max(1, now - lastTime);
      const step = lastX - ev.clientX;
      velocity = velocity * .6 + (step / dt) * 16 * .4;
      lastX = ev.clientX;
      lastTime = now;
      scroller.scrollLeft = startScroll - dx;
      scroller._sync?.();
    };
    const onUp = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
      scroller.classList?.remove('hw-dragging');
      if (!dragged) return;
      const swallow = clickEvent => {
        clickEvent.preventDefault?.();
        clickEvent.stopPropagation?.();
      };
      root.addEventListener('click', swallow, true);
      setTimeout(() => root.removeEventListener?.('click', swallow, true), 0);
      if (Date.now() - lastTime > 80) velocity = 0;
      if (!reduced() && Math.abs(velocity) > 1.2 && typeof requestAnimationFrame === 'function') {
        dragGlideEl = scroller;
        scroller.classList?.add('hw-gliding');
        const glide = () => {
          if (scroller.isConnected === false) { stopDragInertia(); return; }
          velocity *= .92;
          if (Math.abs(velocity) < .5) { stopDragInertia(); return; }
          const prev = scroller.scrollLeft;
          scroller.scrollLeft += velocity;
          scroller._sync?.();
          if (scroller.scrollLeft === prev) { stopDragInertia(); return; }
          dragRaf = requestAnimationFrame(glide);
        };
        dragRaf = requestAnimationFrame(glide);
      }
    };
    window.addEventListener('pointermove', onMove, { passive: false });
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
  });
  document.addEventListener('pointerdown',e => {
    if ($('#hw-options') && !$('#hw-options').hidden && !e.target.closest('#hw-options,#hw-tune')) drawer(false);
  });
  document.addEventListener('keydown',e => {
    if (e.key==='Escape' && $('#hw-options') && !$('#hw-options').hidden) {
      drawer(false);
      $('#hw-tune').focus();
      e.stopPropagation();
    }
  },true);

  const motion = matchMedia('(prefers-reduced-motion: reduce)');
  const reduced = () => {
    if (document.documentElement?.classList?.contains('force-reduced-motion')) return true;
    if (document.body?.classList?.contains('perf')) return true;
    const saved = typeof localStorage !== 'undefined' ? localStorage.getItem('jeem_adv_reduce_motion') : null;
    return saved === null ? Boolean(motion?.matches) : saved === 'true';
  };
  let stopCanvas;
  function watchCanvas(canvas) {
    stopCanvas?.();
    const ctx = canvas.getContext('2d');
    const intro = canvas.parentElement;
    let active = false, frame, last = 0, phase = 0, pulse = 0, gradient, palette;
    const audio = document.getElementById?.('native-audio');
    const settings = document.getElementById?.('view-settings');
    let delay = 0, idleAt = 0, wasAnimating = false;
    let pointer = null, pointerX = .5, pointerY = .5, strength = 0, targetStrength = 0;
    const HOLD_MS = 320;
    let holdTimer = 0, holdId = null, holdTriggered = false, holding = false, holdBoost = 0;
    let holdStartX = 0, holdStartY = 0, holdLastX = 0, holdLastY = 0;
    const blockSelect = e => e.preventDefault?.();
    const swallowHoldEvent = ev => {
      ev.preventDefault?.();
      ev.stopPropagation?.();
    };
    function clearHoldListeners() {
      window.removeEventListener?.('pointermove', onHoldMove);
      window.removeEventListener?.('pointerup', onHoldEnd);
      window.removeEventListener?.('pointercancel', onHoldEnd);
      window.removeEventListener?.('blur', cancelHold);
      document.removeEventListener?.('selectstart', blockSelect);
    }
    function cancelHold() {
      if (holdTimer) { clearTimeout(holdTimer); holdTimer = 0; }
      holdId = null;
      holdTriggered = false;
      holding = false;
      intro.classList?.remove('hw-holding');
      root.removeEventListener?.('contextmenu', swallowHoldEvent, true);
      clearHoldListeners();
    }
    function onHoldMove(ev) {
      if (holdId !== null && ev.pointerId != null && ev.pointerId !== holdId) return;
      if (!holdTriggered && Math.hypot(ev.clientX - holdStartX, ev.clientY - holdStartY) > 12) {
        cancelHold();
        return;
      }
      holdLastX = ev.clientX;
      holdLastY = ev.clientY;
    }
    function onHoldEnd(ev) {
      if (ev && holdId !== null && ev.pointerId != null && ev.pointerId !== holdId) return;
      const triggered = holdTriggered;
      if (holdTimer) { clearTimeout(holdTimer); holdTimer = 0; }
      holdId = null;
      holdTriggered = false;
      holding = false;
      intro.classList?.remove('hw-holding');
      clearHoldListeners();
      if (!triggered) {
        root.removeEventListener?.('contextmenu', swallowHoldEvent, true);
        return;
      }
      root.addEventListener?.('click', swallowHoldEvent, true);
      setTimeout(() => {
        root.removeEventListener?.('click', swallowHoldEvent, true);
        root.removeEventListener?.('contextmenu', swallowHoldEvent, true);
      }, 0);
    }
    function onHoldStart(event) {
      if (event.button !== 0) return;
      const box = $('#hw-options');
      if (box && !box.hidden) return;
      if (event.target?.closest?.('button, #hw-options, h1, #hw-greeting, #hw-summary')) return;
      const rect = canvas.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      const rawX = (event.clientX - rect.left) / rect.width;
      const rawY = (event.clientY - rect.top) / rect.height;
      if (rawX < .05 || rawX > 1 || rawY < 0 || rawY > 1) return;
      cancelHold();
      holdId = event.pointerId ?? 0;
      holdStartX = holdLastX = event.clientX;
      holdStartY = holdLastY = event.clientY;
      holding = true;
      intro.classList?.add('hw-holding');
      movePointer(event);
      document.addEventListener?.('selectstart', blockSelect);
      window.addEventListener?.('pointermove', onHoldMove);
      window.addEventListener?.('pointerup', onHoldEnd);
      window.addEventListener?.('pointercancel', onHoldEnd);
      window.addEventListener?.('blur', cancelHold);
      holdTimer = setTimeout(() => {
        holdTimer = 0;
        holdTriggered = true;
        holding = false;
        intro.classList?.remove('hw-holding');
        root.addEventListener?.('contextmenu', swallowHoldEvent, true);
        drawer(true, { clientX: holdLastX, clientY: holdLastY });
      }, HOLD_MS);
    }
    function movePointer(event) {
      if (event.pointerType === 'touch' || reduced()) return;
      const introRect = intro.getBoundingClientRect();
      const rect = canvas.getBoundingClientRect();
      if (!introRect.width || !introRect.height || !rect.width || !rect.height) return;
      const inIntro = event.clientX >= introRect.left && event.clientX <= introRect.right
        && event.clientY >= introRect.top && event.clientY <= introRect.bottom;
      if (!inIntro) {
        pointer = null;
        targetStrength = 0;
        return;
      }
      const rawX = (event.clientX - rect.left) / rect.width;
      const rawY = Math.max(0, Math.min(1, (event.clientY - rect.top) / rect.height));
      const x = rawX >= .22 ? Math.min(1.02, rawX) : .22 + (rawX - .22) * .22;
      const leftFrac = Math.max(.01, (rect.left - introRect.left) / introRect.width);
      const introX = (event.clientX - introRect.left) / introRect.width;
      const zone = rawX >= 0
        ? Math.min(1, (1.12 - rawX) * 3.5)
        : .48 + Math.min(1, Math.max(0, introX / leftFrac)) * .52;
      const edgeY = Math.min(1, Math.min(rawY, 1 - rawY) * 5 + .4);
      pointer = {x,y:rawY};
      targetStrength = Math.max(0, Math.min(1, zone * edgeY));
      wake();
    }
    function clearPointer() {
      pointer = null;
      targetStrength = 0;
      if (strength > .001 && canAnimate()) wake();
    }
    const LINES = 28;
    const STEPS = 72;
    const uArr = new Float32Array(STEPS + 1);
    const envArr = new Float32Array(STEPS + 1);
    const u83Arr = new Float32Array(STEPS + 1);
    const u13Arr = new Float32Array(STEPS + 1);
    const u5Arr = new Float32Array(STEPS + 1);
    const pxArr = new Float32Array(STEPS + 1);
    for (let j = 0; j <= STEPS; j++) {
      const u = j / STEPS;
      uArr[j] = u;
      envArr[j] = Math.sin(Math.PI * u);
      u83Arr[j] = u * 8.3;
      u13Arr[j] = u * 13;
      u5Arr[j] = u * 5;
    }
    function canAnimate() {
      if (!active || reduced()) return false;
      if (document.hidden || window.__jeemWindowVisible === false) return false;
      const cl = document.body.classList;
      if (settings?.classList?.contains('active') || cl.contains('mini') || cl.contains('hidden-window') || cl.contains('perf') || cl.contains('unfocused') || cl.contains('tv-karaoke-open') || cl.contains('tvk-open')) return false;
      return true;
    }
    function resize() {
      const ratio = Math.min(devicePixelRatio || 1, 1.25);
      const style = getComputedStyle(canvas);
      const width = Math.round(canvas.clientWidth * ratio);
      const height = Math.round(canvas.clientHeight * ratio);
      const key = [width,height,style.color,style.outlineColor,reduced()].join('|');
      if (key === palette) {
        if (canAnimate() !== wasAnimating) run();
        return;
      }
      palette = key;
      canvas.width = width;
      canvas.height = height;
      for (let j = 0; j <= STEPS; j++) pxArr[j] = uArr[j] * width;
      gradient = ctx.createLinearGradient(0,0,canvas.width,canvas.height);
      gradient.addColorStop(0,style.color || '#b49cff');
      gradient.addColorStop(.46,style.outlineColor || '#61e3ee');
      gradient.addColorStop(1,style.color || '#b49cff');
      root.querySelectorAll('.hw-scroll').forEach(row => row._sync?.());
      run();
    }
    function queueFrame() {
      delay = 0;
      frame = requestAnimationFrame(draw);
    }
    function wake() {
      idleAt = performance.now() + 2200;
      if (!frame && gradient && canAnimate()) {
        clearTimeout(delay);
        queueFrame();
      }
    }
    function draw(ms) {
      frame = 0;
      if (!active) return;
      const w = canvas.width, h = canvas.height;
      const animate = canAnimate();
      const isPlaying = audio ? !audio.paused : !!bridge()?.getState?.().isPlaying;
      const interacting = holding || holdBoost > .01 || (pointer ? ms < idleAt - 1750 : strength > .01);
      if (animate && (isPlaying || interacting || ms < idleAt)) {
        const minStep = interacting ? 16 : (isPlaying ? 42 : 66);
        delay = setTimeout(queueFrame, minStep - 5);
      }
      const elapsed = last ? Math.min(80, ms - last) : 16;
      if (animate) phase += elapsed*.00077;
      last = ms;
      pulse = animate ? pulse + (bridge().getPulse()-pulse)*.2 : 0;
      if (animate) {
        const posEase = 1 - Math.exp(-elapsed / 65);
        const strEase = 1 - Math.exp(-elapsed / (pointer ? 85 : 150));
        if (pointer) {
          pointerX += (pointer.x - pointerX) * (strength < .01 ? 1 : posEase);
          pointerY += (pointer.y - pointerY) * (strength < .01 ? 1 : posEase);
        }
        strength += (targetStrength - strength) * strEase;
        if (!pointer && strength < .001) strength = 0;
        holdBoost += ((holding ? 1 : 0) - holdBoost) * (1 - Math.exp(-elapsed / (holding ? 95 : 140)));
        if (!holding && holdBoost < .001) holdBoost = 0;
      } else {
        clearPointer();
        strength = 0;
        holdBoost = 0;
      }
      ctx.clearRect(0,0,w,h);
      ctx.strokeStyle = gradient;
      ctx.lineWidth = Math.max(1,h/260);
      const aspect = h > 0 ? w / h : 2;
      const interactive = strength >= .003;
      const pullScale = .46 + .24 * holdBoost;
      const invTwoSigmaSq = 1 / (2 * .38 * .38);
      const amp = .2 + .08 * pulse;
      const phase68 = phase * .68;
      for (let i=0;i<LINES;i++) {
        const v=i/(LINES - 1);
        const c = Math.cos(v*6.28+phase*.65);
        const c2 = c * c;
        ctx.globalAlpha=Math.min(1, .24+.65*c2*c2 + .12*holdBoost);
        const v38 = v * 3.8;
        const v17 = v * 1.7;
        const vShift = .18 * (v - .5);
        ctx.beginPath();
        for (let j=0;j<=STEPS;j++) {
          const envelope = envArr[j];
          const twist = Math.sin(phase + u5Arr[j]) * .75;
          let y = .51 + envelope * (amp * Math.sin(u83Arr[j] + phase + v38 + twist)
            + .105 * Math.cos(u13Arr[j] - phase68 + v17) + vShift);
          if (interactive) {
            const dx = (uArr[j] - pointerX) * aspect;
            const dy = y - pointerY;
            const influence = Math.exp(-(dx * dx + dy * dy) * invTwoSigmaSq);
            const pull = strength * influence * pullScale * (.25 + .75 * envelope);
            y += (pointerY - y) * pull;
          }
          const px = pxArr[j], py = y * h;
          if (j === 0) ctx.moveTo(px,py);
          else ctx.lineTo(px,py);
        }
        ctx.stroke();
      }
    }
    function run() {
      clearTimeout(delay);
      cancelAnimationFrame(frame);
      delay = frame = 0;
      wasAnimating = canAnimate();
      if (active && gradient && canvas.width > 0 && canvas.height > 0) {
        last = 0;
        if (wasAnimating) {
          wake();
        } else if (!document.hidden && window.__jeemWindowVisible !== false && !document.body.classList.contains('hidden-window')) {
          draw(performance.now());
        }
      }
    }
    const observer=new IntersectionObserver(([entry])=>{active=entry.isIntersecting;run();});
    observer.observe(canvas);
    const size=new ResizeObserver(resize);
    size.observe(canvas);
    const theme=new MutationObserver(resize);
    for (const node of [document.body,document.documentElement]) theme.observe(node,{attributes:true,attributeFilter:['class','style','data-ui-style','data-theme']});
    if (settings) theme.observe(settings,{attributes:true,attributeFilter:['class']});
    audio?.addEventListener?.('play',wake);
    audio?.addEventListener?.('pause',wake);
    const unsubVis = window.electronAPI?.onWindowVisibility?.(run);
    document.addEventListener('visibilitychange',run);
    window.addEventListener('focus',run);
    window.addEventListener('blur',run);
    motion.addEventListener('change',run);
    intro.addEventListener('pointerdown',onHoldStart);
    intro.addEventListener('pointermove',movePointer);
    intro.addEventListener('pointerleave',clearPointer);
    intro.addEventListener('pointercancel',clearPointer);
    stopCanvas=()=>{
      cancelHold();
      clearTimeout(delay);
      cancelAnimationFrame(frame);
      observer.disconnect(); size.disconnect(); theme.disconnect();
      if (typeof unsubVis === 'function') unsubVis();
      document.removeEventListener('visibilitychange',run);
      window.removeEventListener('focus',run);
      window.removeEventListener('blur',run);
      motion.removeEventListener('change',run);
      audio?.removeEventListener?.('play',wake);
      audio?.removeEventListener?.('pause',wake);
      intro.removeEventListener('pointerdown',onHoldStart);
      intro.removeEventListener('pointermove',movePointer);
      intro.removeEventListener('pointerleave',clearPointer);
      intro.removeEventListener('pointercancel',clearPointer);
    };
  }

  let timer;
  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(() => refresh(),120);
  }
  window.addEventListener('online', () => {
    jobs.clear();
    schedule();
    const active = bridge()?.getActiveMix();
    if (active?.waiting) advanceMix(active,true);
    else if (active) onMixPlayback(active);
  });
  for (const name of ['jeem:trackchange','jeem:historychange','jeem:blockschange','jeem:langchange']) window.addEventListener(name,schedule);
  window.addEventListener('jeem:homeupdated',() => { if ($('#hw-mixes')) renderMixes(); });
  window.addEventListener('jeem:favoriteschange',() => {
    if ($('#hw-mixes')) renderMixes();
    root.querySelectorAll('[data-act="like"]').forEach((btn,i) => btn.setAttribute('aria-pressed',String(bridge().isFavorite(recent[i]))));
    root.querySelectorAll('[data-act="trend-like"]').forEach(btn => {
      const idx = Number(btn.closest('[data-i]')?.dataset.i);
      if (trending[idx]) btn.setAttribute('aria-pressed',String(bridge().isFavorite(trending[idx])));
    });
  });
  for (const name of ['play','pause','ended']) document.addEventListener(name,syncPlayState,true);
  let periodTimer;
  function checkTime() {
    clearTimeout(periodTimer);
    if (bridge() && checkMixPeriod()) refresh();
    if (document.hidden === true) return;
    const now = new Date();
    const boundary = new Date(now);
    boundary.setHours([5,12,17,23,29].find(hour => hour > now.getHours()),0,0,0);
    periodTimer = setTimeout(checkTime,Math.min(60000,boundary-now));
  }
  window.addEventListener('focus',checkTime);
  document.addEventListener('visibilitychange',() => { if (!document.hidden) checkTime(); });
  checkTime();
  window.JeemHomeWave = {refresh,customize,resetOrder,syncPlayState,advanceMix,onMixPlayback,hasMixNext,isTimeMixExpired};
})();
