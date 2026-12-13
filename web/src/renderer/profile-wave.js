(() => {
  'use strict';

  const byPlays = ([, a], [, b]) => (b.plays || 0) - (a.plays || 0) || b.sec - a.sec;
  const get = id => document.getElementById(id);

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
    const tracks = Object.entries(ex?.tracks || {}).filter(([, r]) => r && (r.sec >= 30 || r.plays > 0)).sort(byPlays);
    const artistCount = Object.values(artists).filter(r => r && r.sec >= 30).length;
    const history = (api.history || []).filter(r => r && !r.isPodcast);
    const playlists = (api.playlists || []).filter(Boolean);
    const stats = get('profile-stats');
    stats.replaceChildren();
    get('profile-columns').translate = false;
    const avatar = get('profile-avatar');
    avatar.title = t(avatar.classList.contains('has-img') ? 'Click to enlarge' : 'Edit profile');
    avatar.setAttribute('aria-label', avatar.title);
    get('profile-nick').setAttribute('aria-label', t('Profile'));

    function heading(title, open, head = node('div', 'pw-heading')) {
      head.replaceChildren(node('h2', 'profile-section-title', title));
      if (open) {
        const all = button('pw-all', open, ru ? 'Все' : 'See all');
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
      const src = api.thumbnail(track);
      if (src) {
        const img = node('img', '');
        img.alt = '';
        img.loading = 'lazy';
        img.onerror = () => img.remove();
        img.src = src;
        art.append(img);
      }
      const info = node('span', 'pw-info');
      info.append(node('strong', '', track.title || t('Untitled')), node('span', '', track.artist || t('Unknown artist')));
      row.append(art, info);
      if (detail) row.append(node('span', 'top-artist-time', detail));
      return row;
    }

    if (ex?.totalSec >= 30 || tracks.length || artistCount) {
      metric(t('Time listened'), ex?.totalSec ? formatListenTime(ex.totalSec) : '—');
      metric(t('Tracks played'), ex?.plays || 0, tracks.length ? () => openProfileSubpage('tracks') : null);
      metric(t('Artists heard'), artistCount, artistCount ? () => openProfileSubpage('artists') : null);
      const favorite = tracks.reduce((best, item) => !best || item[1].sec > best[1].sec ? item : best, null);
      if (favorite) {
        const [id, rec] = favorite;
        const featured = song(rec.track || rec, () => api.playListenedTrack(id, rec));
        featured.classList.add('pw-featured');
        featured.querySelector('.pw-info').prepend(node('span', 'pw-label', t('Favorite track')));
        stats.append(featured);
      }
    }
    if (pod?.totalSec >= 30) {
      const podcasts = node('div', 'pw-podcasts');
      podcasts.append(node('span', '', t('Podcasts played') + ' · ' + pod.plays),
        node('span', '', t('Podcast time') + ' · ' + formatListenTime(pod.totalSec)));
      stats.append(podcasts);
    }

    heading(t('Top artists'), artistCount ? () => openProfileSubpage('artists') : null, get('pw-artist-heading'));
    const top = get('pw-tracks');
    const noRanking = !artistCount && !tracks.length;
    get('pw-artist-heading').parentElement.hidden = noRanking;
    top.hidden = noRanking;
    if (noRanking) {
      const start = node('div', 'pw-start');
      const message = node('div', 'pw-info');
      message.append(node('strong', '', t('Your soundtrack')), node('span', '', ru
        ? 'Слушай музыку, и здесь появятся твои любимые треки и артисты.'
        : 'Listen to music to discover your top tracks and artists here.'));
      start.append(message, button('pw-all', () => api.switchView('discover'), ru ? 'На главную' : 'Go to home'));
      stats.prepend(start);
    }
    top.replaceChildren(heading(ru ? 'Топ треков' : 'Top tracks', tracks.length ? () => openProfileSubpage('tracks') : null));
    for (const [index, [id, rec]] of tracks.slice(0, 5).entries()) {
      top.append(song(rec.track || rec, () => api.playListenedTrack(id, rec),
        rec.plays ? rec.plays + '×' : formatListenTime(rec.sec), index + 1));
    }
    if (!tracks.length) top.append(node('div', 'pw-empty', ru ? 'Здесь появятся треки, которые ты слушаешь чаще всего.' : 'Your most played tracks will appear here.'));

    const recent = get('pw-recent');
    recent.replaceChildren(heading(ru ? 'Недавние прослушивания' : 'Recently played', history.length ? () => api.switchView('history') : null));
    history.slice(0, 5).forEach((track, i) => recent.append(song(track, () => api.playRecent(history, i))));
    if (!history.length) recent.append(node('div', 'pw-empty', t('No history yet')));

    const library = get('pw-playlists');
    library.replaceChildren(heading(ru ? 'Мои плейлисты' : 'My playlists', () => api.switchView('playlists')));
    for (const pl of playlists.slice(0, 5)) {
      const row = button('pw-song', () => api.openPlaylistDetail(pl.id));
      const cover = node('span', 'ui-cover');
      api.renderPlaylistCover(cover, pl, 44);
      const info = node('span', 'pw-info');
      info.append(node('strong', '', pl.name || t('Untitled playlist')),
        node('span', '', (ru ? 'Треков' : 'Tracks') + ' · ' + (pl.tracks?.length || 0)));
      row.append(cover, info);
      library.append(row);
    }
    if (!playlists.length) library.append(node('div', 'pw-empty', t('No playlists yet')));
  }

  window.JeemProfile = { render, byPlays };
})();
