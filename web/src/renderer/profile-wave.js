(() => {
  'use strict';

  const byPlays = ([, a], [, b]) =>
    (Number(b?.plays) || 0) - (Number(a?.plays) || 0) ||
    (Number(b?.sec) || 0) - (Number(a?.sec) || 0);
  const get = id => document.getElementById(id);

  function safeThumb(raw) {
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

  function canRunProfileCanvas(canvas) {
    if (!canvas || document.hidden || window.__jeemWindowVisible === false) return false;
    if (!canvas.isConnected || !canvas.offsetParent) return false;
    if (canvas.width <= 0 || canvas.height <= 0 || canvas.clientWidth <= 0 || canvas.clientHeight <= 0) return false;
    if (document.body?.classList?.contains('perf') || document.body?.classList?.contains('hidden-window')) return false;
    return true;
  }

  function watchWaveCanvas(canvas, drawFrame) {
    if (!canvas || typeof drawFrame !== 'function') return () => {};
    let rafId = 0;
    let intersecting = true;

    const tick = (now) => {
      rafId = 0;
      if (!intersecting || !canRunProfileCanvas(canvas)) return;
      drawFrame(now, canvas);
      if (intersecting && canRunProfileCanvas(canvas)) {
        rafId = requestAnimationFrame(tick);
      }
    };

    const sync = () => {
      if (intersecting && canRunProfileCanvas(canvas)) {
        if (!rafId) rafId = requestAnimationFrame(tick);
      } else if (rafId) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
    };

    const io = typeof IntersectionObserver === 'function'
      ? new IntersectionObserver(([entry]) => {
          intersecting = Boolean(entry && entry.isIntersecting);
          sync();
        })
      : null;
    if (io) io.observe(canvas);

    const profileView = get('view-profile');
    const mo = (profileView && typeof MutationObserver === 'function')
      ? new MutationObserver(sync)
      : null;
    if (mo) mo.observe(profileView, { attributes: true, attributeFilter: ['class', 'style', 'hidden'] });

    document.addEventListener('visibilitychange', sync);
    const unsubVis = window.electronAPI?.onWindowVisibility?.(sync);
    sync();

    return () => {
      if (rafId) cancelAnimationFrame(rafId);
      rafId = 0;
      if (io) io.disconnect();
      if (mo) mo.disconnect();
      document.removeEventListener('visibilitychange', sync);
      if (typeof unsubVis === 'function') unsubVis();
    };
  }

  function node(tag, className, text) {
    const el = document.createElement(tag);
    el.className = className;
    if (text != null) el.textContent = text;
    return el;
  }

  function button(className, click, text) {
    const el = node('button', className, text);
    el.type = 'button';
    el.addEventListener('click', click);
    return el;
  }

  function render(api) {
    const { t, ru, ex, pod, artists, formatListenTime, openProfileSubpage } = api;
    const tr = (en, ruFallback) => {
      if (typeof t === 'function') {
        const out = t(en);
        if (out && out !== en) return out;
      }
      return ru ? ruFallback : en;
    };

    const stats = get('profile-stats');
    if (!stats) return;
    const cols = get('profile-columns');
    const top = get('pw-tracks');
    const recent = get('pw-recent');
    const library = get('pw-playlists');
    const artistHeading = get('pw-artist-heading');

    const tracks = Object.entries(ex?.tracks || {})
      .filter(([, r]) => r && ((Number(r.sec) || 0) >= 30 || (Number(r.plays) || 0) > 0))
      .sort(byPlays);
    const artistCount = Object.values(artists || {}).filter(r => r && (Number(r.sec) || 0) >= 30).length;
    const history = (api.history || []).filter(r => r && !r.isPodcast);
    const playlists = (api.playlists || []).filter(Boolean);

    stats.replaceChildren();
    if (cols) cols.translate = false;

    const avatar = get('profile-avatar');
    if (avatar) {
      avatar.title = t(avatar.classList.contains('has-img') ? 'Click to enlarge' : 'Edit profile');
      avatar.setAttribute('aria-label', avatar.title);
    }
    const nick = get('profile-nick');
    if (nick) {
      nick.setAttribute('aria-label', t('Profile'));
    }

    function heading(title, open, head = node('div', 'pw-heading')) {
      if (!head) return null;
      head.replaceChildren(node('h2', 'profile-section-title', title));
      if (open) {
        const all = button('pw-all', open, tr('See all', 'Все'));
        all.setAttribute('aria-label', all.textContent + ' · ' + title);
        all.textContent += '  ›';
        head.append(all);
      }
      return head;
    }

    function metric(label, value, open) {
      const cell = open ? button('pw-metric', open) : node('div', 'pw-metric');
      cell.append(node('span', 'pw-label', label), node('strong', '', value));
      stats.append(cell);
    }

    function song(track, play, detail, rank) {
      const row = button('pw-song', play);
      if (rank) row.append(node('span', 'top-artist-rank', rank));
      const art = node('span', 'pw-cover');
      const src = safeThumb(api.thumbnail ? api.thumbnail(track) : '');
      if (src) {
        const img = node('img', '');
        img.alt = '';
        img.loading = 'lazy';
        img.onerror = () => img.remove();
        img.src = src;
        art.append(img);
      }
      const info = node('span', 'pw-info');
      info.append(node('strong', '', track?.title || t('Untitled')), node('span', '', track?.artist || t('Unknown artist')));
      row.append(art, info);
      if (detail) row.append(node('span', 'top-artist-time', detail));
      return row;
    }

    if ((Number(ex?.totalSec) || 0) >= 30 || tracks.length || artistCount) {
      metric(t('Time listened'), ex?.totalSec ? formatListenTime(ex.totalSec) : '—');
      metric(t('Tracks played'), ex?.plays || 0, tracks.length ? () => openProfileSubpage('tracks') : null);
      metric(t('Artists heard'), artistCount, artistCount ? () => openProfileSubpage('artists') : null);
      const favorite = tracks.reduce((best, item) => !best || (Number(item[1]?.sec) || 0) > (Number(best[1]?.sec) || 0) ? item : best, null);
      if (favorite) {
        const [id, rec] = favorite;
        const featured = song(rec.track || rec, () => api.playListenedTrack(id, rec));
        featured.classList.add('pw-featured');
        featured.querySelector('.pw-info')?.prepend(node('span', 'pw-label', t('Favorite track')));
        stats.append(featured);
      }
    }
    if ((Number(pod?.totalSec) || 0) >= 30) {
      const podcasts = node('div', 'pw-podcasts');
      podcasts.append(node('span', '', t('Podcasts played') + ' · ' + (pod.plays || 0)),
        node('span', '', t('Podcast time') + ' · ' + formatListenTime(pod.totalSec)));
      stats.append(podcasts);
    }

    if (artistHeading) {
      heading(t('Top artists'), artistCount ? () => openProfileSubpage('artists') : null, artistHeading);
    }
    const noRanking = !artistCount && !tracks.length;
    if (artistHeading && artistHeading.parentElement) {
      artistHeading.parentElement.hidden = noRanking;
    }
    if (top) top.hidden = noRanking;

    if (noRanking) {
      const start = node('div', 'pw-start');
      const message = node('div', 'pw-info');
      message.append(node('strong', '', t('Your soundtrack')), node('span', '', tr(
        'Listen to music to discover your top tracks and artists here.',
        'Слушай музыку, и здесь появятся твои любимые треки и артисты.'
      )));
      start.append(message, button('pw-all', () => api.switchView('discover'), tr('Go to home', 'На главную')));
      stats.prepend(start);
    }

    if (top) {
      top.replaceChildren(heading(tr('Top tracks', 'Топ треков'), tracks.length ? () => openProfileSubpage('tracks') : null));
      for (const [index, [id, rec]] of tracks.slice(0, 5).entries()) {
        top.append(song(rec.track || rec, () => api.playListenedTrack(id, rec),
          rec.plays ? rec.plays + '×' : formatListenTime(Number(rec.sec) || 0), index + 1));
      }
      if (!tracks.length) {
        top.append(node('div', 'pw-empty', tr(
          'Your most played tracks will appear here.',
          'Здесь появятся треки, которые ты слушаешь чаще всего.'
        )));
      }
    }

    if (recent) {
      recent.replaceChildren(heading(tr('Recently played', 'Недавние прослушивания'), history.length ? () => api.switchView('history') : null));
      history.slice(0, 5).forEach((track, i) => recent.append(song(track, () => api.playRecent(history, i))));
      if (!history.length) recent.append(node('div', 'pw-empty', t('No history yet')));
    }

    if (library) {
      library.replaceChildren(heading(tr('My playlists', 'Мои плейлисты'), () => api.switchView('playlists')));
      for (const pl of playlists.slice(0, 5)) {
        const row = button('pw-song', () => api.openPlaylistDetail(pl.id));
        const cover = node('span', 'ui-cover');
        api.renderPlaylistCover(cover, pl, 44);
        const info = node('span', 'pw-info');
        info.append(node('strong', '', pl.name || t('Untitled playlist')),
          node('span', '', tr('Tracks', 'Треков') + ' · ' + (pl.tracks?.length || 0)));
        row.append(cover, info);
        library.append(row);
      }
      if (!playlists.length) library.append(node('div', 'pw-empty', t('No playlists yet')));
    }
  }

  window.JeemProfile = { render, byPlays, watchWaveCanvas, canRunProfileCanvas };
})();
