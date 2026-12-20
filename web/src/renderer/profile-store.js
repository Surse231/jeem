// File backups and cloud sync share one profile format. Service credentials stay on this device.
(() => {
  'use strict';
  const privateKeys = new Set([
    'jeem_lastfm_sk', 'jeem_lastfm_user', 'jeem_lastfm_apikey', 'jeem_lastfm_apisecret',
    'jeem_lastfm_enabled', 'jeem_deepl_api_key', 'jeem_proxy_list', 'jeem_proxy_active_id',
    'jeem_proxy_enabled', 'jeem_owner_profile_backup', 'jeem_gsync_last', 'jeem_spotify_client_id'
  ]);
  const deviceKeys = new Set([
    'jeem_local_tracks', 'jeem_local_files', 'devsize_local_tracks', 'devsize_local_files',
    'jeem_removed_local_paths', 'jeem_local_rescan_done', 'jeem_audio_output_device',
    'jeem_download_dir', 'jeem_data_dir', 'jeem_appearance_undo'
  ]);
  const mediaKeys = new Set(['jeem_bg_url', 'jeem_banner_media', 'jeem_user_avatar', 'jeem_user_banner']);
  const portable = (key, cloud) => !privateKeys.has(key) && !(cloud && deviceKeys.has(key));

  const libraries = new Set(['devsize_playlists', 'devsize_favorites', 'devsize_history', 'jeem_local_tracks']);
  const isRecord = value => value && typeof value === 'object' && !Array.isArray(value);
  const validTrack = item => isRecord(item) && typeof item.title === 'string' &&
    (item.artist == null || typeof item.artist === 'string');
  function validLibrary(key, items) {
    if (!libraries.has(key)) return true;
    if (!Array.isArray(items)) return false;
    if (key === 'devsize_playlists') {
      return items.every(list => isRecord(list) && typeof list.name === 'string' &&
        Array.isArray(list.tracks) && list.tracks.every(validTrack));
    }
    if (key === 'jeem_local_tracks') {
      return items.every(t => isRecord(t) && (t.id || t.path || t.filePath || t.url));
    }
    return items.every(validTrack);
  }

  const localAddress = /^(?:[a-z]:[\\/]|\\\\|file:|blob:|\/__file\/|https?:\/\/(?:127\.0\.0\.1|localhost)(?:[:/]|$))/i;
  function portableValue(value, cloud) {
    if (typeof value !== 'string') value = JSON.stringify(value);
    if (!/^\s*[\[{]/.test(value)) return value;
    if (!value.includes('"_preloaded') && !(cloud && /"(?:path|filePath|localPath|url|thumbnail|cover|isCached|streamUrl|file|image|artworkUrl|audioUrl|src|banner)"\s*:/i.test(value))) return value;
    try {
      return JSON.stringify(JSON.parse(value), (key, field) => {
        if (key.startsWith('_preloaded')) return undefined;
        if (cloud) {
          if (/^(?:path|filePath|localPath|streamUrl|isCached)$/i.test(key)) return undefined;
          if (typeof field === 'string' && localAddress.test(field) &&
              /^(?:url|file|thumbnail|cover|image|artworkUrl|audioUrl|src|banner)$/i.test(key)) return undefined;
        }
        return field;
      });
    } catch (_) {
      return null;
    }
  }

  function snapshot(cloud = false, source = null) {
    const values = Object.create(null);
    const keys = source ? Object.keys(source) : Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i));
    for (const key of keys) {
      if (!key || !portable(key, cloud)) continue;
      const value = portableValue(source ? source[key] : localStorage.getItem(key), cloud);
      if (cloud && mediaKeys.has(key) && localAddress.test(value)) continue;
      if (value != null) values[key] = value;
    }
    return values;
  }

  function restore(payload, cloud = false, current = null) {
    if (!payload || typeof payload !== 'object' || Array.isArray(payload)) return null;
    const source = Object.hasOwn(payload, 'localStorage') ? payload.localStorage : payload;
    if (!source || typeof source !== 'object' || Array.isArray(source)) return null;
    const next = Object.create(null);
    for (const [key, value] of Object.entries(source)) {
      if (!key || key.length > 200 || value == null || !portable(key, cloud)) continue;
      if (['__proto__', 'constructor', 'prototype', '__jeem_storage_error'].includes(key)) continue;
      try {
        if (libraries.has(key) && !validLibrary(key, typeof value === 'string' ? JSON.parse(value) : value)) return null;
        const clean = portableValue(value, cloud);
        if (clean == null) return null;
        if (cloud && mediaKeys.has(key) && localAddress.test(clean)) continue;
        next[key] = clean;
      } catch (_) { return null; }
    }
    if (!Object.keys(next).some(key => /^(jeem_|devsize_)/.test(key))) return null;
    if (cloud) {
      for (const key of mediaKeys) {
        const value = current ? current[key] : localStorage.getItem(key);
        if (value && localAddress.test(value)) next[key] = value;
      }
    }
    for (const key of [...privateKeys, ...deviceKeys]) {
      if (key === 'jeem_gsync_last' || portable(key, cloud)) continue;
      const value = current ? current[key] : localStorage.getItem(key);
      if (value != null) next[key] = value;
    }
    return next;
  }

  function commit(next) {
    if (!next || window.__jeemStorageReadOnly) return false;
    if (window.__jeemCommitStorage) return window.__jeemCommitStorage(next);
    const prev = Object.create(null);
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      prev[key] = localStorage.getItem(key);
    }
    const replace = values => {
      localStorage.clear();
      for (const [key, value] of Object.entries(values)) localStorage.setItem(key, value);
    };
    try {
      replace(next);
      return true;
    } catch (_) {
      replace(prev);
      return false;
    }
  }

  window.JeemProfileStore = Object.freeze({ snapshot, restore, commit, portable, validLibrary });
})();
