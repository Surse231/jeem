// Move the original controls so their listeners survive regrouping and language changes.
(() => {
  'use strict';

  const SETTINGS_RU_ENTRIES = {
    'General': 'Основные',
    'Appearance': 'Оформление',
    'Playback & Lyrics': 'Звук и тексты',
    'Storage & Data': 'Файлы и кеш',
    'Language & Scale': 'Язык и масштаб',
    'Window & System': 'Окно и система',
    'Search & Home': 'Поиск и главная',
    'Background & Banners': 'Фон и баннеры',
    'Theme': 'Тема',
    'Banners': 'Баннеры',
    'Background': 'Фон',
    'Mesh & Glow': 'Градиент и свечение',
    'Visualizer': 'Визуализатор',
    'Style & CSS': 'Стиль и CSS',
    'Audio & Player': 'Звук и плеер',
    'Track Lists': 'Списки треков',
    'Lyrics & Karaoke': 'Тексты и караоке',
    'Player bar visualizer': 'Визуализатор в плеере',
    'Karaoke visualizer': 'Визуализатор в караоке',
    'Advanced visual tweaks': 'Для продвинутых',
    'Karaoke animation & timing': 'Анимация и синхронизация караоке',
    'More settings': 'Дополнительно',
    'Reset section': 'Сбросить раздел',
    'Reset this section?': 'Сбросить этот раздел?',
    'This will restore the default settings for this section and reload Jeem.': 'Настройки раздела вернутся к исходным значениям. Jeem перезагрузится.',
    'Could not reset settings. Your previous settings were kept.': 'Не удалось сбросить раздел. Прежние настройки сохранены.',
    'Settings reset, but some global shortcuts could not be reset.': 'Настройки сброшены, но часть глобальных сочетаний клавиш сбросить не удалось.',
    'No settings found. Try a different search.': 'Ничего не найдено. Попробуйте другой запрос.',
    'Section settings reset to defaults. Reloading...': 'Настройки раздела сброшены. Перезагрузка...',
    'Continue in background': 'Продолжить в фоне',
    'Downloading components in the background...': 'Компоненты скачиваются в фоне...',
    'Podcasts require yt-dlp (installing in background)': 'Для подкастов нужен yt-dlp (устанавливается в фоне)',
    'Could not load podcasts': 'Не удалось загрузить подкасты',
    'Play My Vibe': 'Включить Мою волну',
    'Resume last': 'Продолжить трек',
    'Toggle autoplay': 'Переключить автовоспроизведение',
  };

  function registerSettingsTranslations() {
    window.JEEM_RU_DICT = Object.assign(window.JEEM_RU_DICT || {}, SETTINGS_RU_ENTRIES);
    if (window.BUILTIN_UI_DICT && window.BUILTIN_UI_DICT.ru) {
      Object.assign(window.BUILTIN_UI_DICT.ru, SETTINGS_RU_ENTRIES);
    }
    if (typeof window.__jeemExtendRuDict === 'function') {
      try { window.__jeemExtendRuDict(SETTINGS_RU_ENTRIES); } catch (_) {}
    }
    if (typeof window.__jeemBumpRuDict === 'function') {
      try { window.__jeemBumpRuDict(); } catch (_) {}
    }
  }
  registerSettingsTranslations();

  const CAT_ALIASES = {
    interface: 'general',
    advanced: 'general',
    overview: 'general',
    home: 'general',
    theme: 'appearance',
    banners: 'appearance',
    tracks: 'playback',
  };

  const HIDDEN_BY_DEFAULT_CATS = new Set(['custom-themes', 'plugins']);

  const SECTION_RESET_KEYS = {
    general: [
      'jeem_ui_lang', 'devsize_ui_scale', 'jeem_font_scale', 'jeem_tray_on_close',
      'jeem_overlay_mode', 'jeem_overlay_scale',
      'jeem_keyboard_shortcuts', 'jeem_app_shortcuts', 'jeem_global_shortcuts', 'jeem_global_shortcuts_enabled',
      'jeem_win_global_media_keys', 'jeem_legacy_media_keys', 'jeem_multi_instance',
      'jeem_perf_mode', 'jeem_adv_reduce_motion', 'jeem_search_pos', 'jeem_platform',
      'jeem_compact_engine_btns', 'jeem_hide_engine_btns', 'jeem_search_artists',
      'jeem_adv_classic_sidebar', 'jeem_sidebar_order', 'jeem_home_order',
      'jeem_wave_order', 'jeem_wave_hidden', 'jeem_wave_ai', 'jeem_music_region',
      'jeem_adv_my_wave', 'jeem_adv_jump_back', 'jeem_adv_fav_artists', 'jeem_adv_albums', 'jeem_show_albums',
    ],
    appearance: [
      'jeem_ui_style', 'jeem_pause_custom', 'jeem_right_panel_width',
      'jeem_theme_mode', 'jeem_palette_style', 'jeem_theme_accent', 'jeem_theme_intensity',
      'jeem_theme_brightness', 'jeem_adv_intensity_bg', 'jeem_highlight_buttons',
      'jeem_adv_banners', 'jeem_adv_track_banners', 'jeem_banner_fit', 'jeem_banner_blur',
      'jeem_banner_opacity', 'jeem_banner_fade', 'jeem_banner_media', 'jeem_banner_media_type',
      'jeem_BannerFx', 'jeem_acc_banner_fx',
      'jeem_custom_bg_enabled', 'jeem_custom_bg', 'jeem_custom_bg_type', 'jeem_bg_url', 'jeem_bg_opacity', 'jeem_bg_blur',
      'jeem_adv_cover_bg', 'jeem_cover_bg_brightness', 'jeem_adv_mesh_gradient',
      'jeem_mesh_brightness', 'jeem_mesh_cfg', 'jeem_adv_mesh_follow_intensity', 'jeem_adv_mesh_cover_color',
      'jeem_adv_ui_alpha_auto', 'jeem_ui_alpha', 'jeem_ui_alpha_auto', 'jeem_ui_alpha_prev', 'jeem_panel_blur', 'jeem_corner_radius',
      'jeem_adv_my_wave_ambient', 'jeem_adv_page_glow_gradients',
      'jeem_bar_wave', 'jeem_bar_viz_pos', 'jeem_bar_viz_opacity', 'jeem_bar_viz_sens', 'jeem_bar_viz_smooth',
      'jeem_viz_sens', 'jeem_viz_smooth', 'jeem_viz_style', 'jeem_viz_connected',
      'jeem_tvk_visualizer', 'jeem_tvk_visualizer_lyrics', 'jeem_tvk_visualizer_opacity', 'jeem_tvk_bg_blur', 'jeem_tvk',
      'jeem_font', 'jeem_art_font', 'jeem_home_icon',
      'jeem_icon_pack', 'jeem_icon_wght', 'jeem_icon_fill', 'jeem_icon_roundness', 'jeem_np_align',
      'jeem_track_row_style', 'jeem_play_btn_bg', 'jeem_m3_cover', 'jeem_m3_hero_covers',
      'jeem_adv_hide_titlebar', 'jeem_no_hand_cursor', 'jeem_adv_clip_fx', 'jeem_custom_css',
    ],
    playback: [
      'jeem_audio_quality', 'jeem_audio_normalize', 'jeem_audio_output_device', 'jeem_stream_timeout', 'jeem_autoplay', 'jeem_adv_autoplay',
      'jeem_audio_settings', 'jeem_hq_enabled', 'jeem_hq_settings', 'jeem_active_preset',
      'jeem_crossfade_enabled', 'jeem_crossfade', 'jeem_persist_sound_settings', 'jeem_smooth_presets',
      'jeem_wavy_progress', 'jeem_progress_knob', 'jeem_progress_bg', 'jeem_adv_autohide_timestamps',
      'jeem_adv_top_moment', 'jeem_adv_connected_audio', 'jeem_adv_track_credits', 'jeem_adv_credits_fallback',
      'jeem_sp_table_cols', 'jeem_classic_track_rows', 'jeem_adv_classic_track_rows',
      'jeem_show_track_numbers', 'jeem_hide_track_numbers', 'jeem_adv_show_track_numbers',
      'jeem_show_explicit', 'jeem_show_source_logo', 'jeem_fav_header', 'jeem_show_fav_recs', 'jeem_show_playlist_recs',
      'jeem_adv_online_lyrics', 'jeem_lyrics_source',
      'jeem_adv_lyrics_autoscroll', 'jeem_adv_karaoke_words', 'jeem_lyrics_fullscreen_only',
      'jeem_lyrics_warnings', 'jeem_show_lyrics_warnings', 'jeem_adv_lyrics_warnings',
      'jeem_tr_enabled', 'jeem_tr_lang', 'jeem_tr_auto', 'jeem_lyrics_ease',
      'jeem_lyrics_speed', 'jeem_word_source', 'jeem_lyrics_word_style', 'jeem_lyrics_gradient_tightness', 'jeem_gradient_tight',
    ],
  };

  function isToggleOn(toggleEl) {
    if (!toggleEl) return true;
    if (toggleEl.tagName === 'INPUT') return Boolean(toggleEl.checked);
    if (toggleEl.getAttribute('aria-checked') === 'true') return true;
    if (toggleEl.getAttribute('aria-checked') === 'false') return false;
    return toggleEl.classList.contains('active') || toggleEl.classList.contains('on') || toggleEl.classList.contains('checked');
  }

  function findToggleInside(item) {
    if (!item) return null;
    return item.querySelector('input[type="checkbox"], button.effect-switch-btn, button.toggle-switch, .toggle-switch, button[role="switch"], .m3-switch, .adv-toggle, .switch-btn, button[id^="btn-"], button[id^="toggle-"]');
  }

  let refreshingSettingsI18n = false;
  function refreshSettingsI18n(scope, fromLangEvent) {
    if (refreshingSettingsI18n) return;
    refreshingSettingsI18n = true;
    try {
      registerSettingsTranslations();
      const curLang = localStorage.getItem('jeem_ui_lang') || 'en';
      if (curLang === 'en') return;
      if (!fromLangEvent && typeof window.applyI18n === 'function') {
        try { window.applyI18n(curLang); } catch (_) {}
      }
      if (window.__jeemI18n) {
        try {
          if (scope && typeof window.__jeemI18n.walk === 'function' && curLang === 'ru') {
            window.__jeemI18n.walk(scope);
          } else if (typeof window.__jeemI18n.sync === 'function') {
            window.__jeemI18n.sync();
          }
        } catch (_) {}
      }
    } finally {
      refreshingSettingsI18n = false;
    }
  }

  function initSettingsUI() {
    const view = document.getElementById('view-settings');
    const pane = view && view.querySelector('.settings-pane');
    if (!view || !pane || pane.dataset.reorganized === '1') return;
    pane.dataset.reorganized = '1';

    const oldSections = {};
    pane.querySelectorAll(':scope > .settings-section').forEach((s) => {
      if (s.dataset.cat) oldSections[s.dataset.cat] = s;
    });

    // Collect all live setting-item elements from the sections we are consolidating.
    const pool = [];
    ['interface', 'theme', 'banners', 'tracks', 'advanced'].forEach((cat) => {
      const sec = oldSections[cat];
      if (!sec) return;
      sec.querySelectorAll('.setting-item').forEach((item) => {
        pool.push({
          el: item,
          id: item.id || '',
          claimed: false,
        });
      });
    });

    const claim = (predicate) => {
      const hit = pool.find((p) => !p.claimed && predicate(p));
      if (hit) {
        hit.claimed = true;
        return hit.el;
      }
      return null;
    };

    const byId = (id) => claim((p) => p.id === id);
    const byCtrl = (ctrlId) => claim((p) => Boolean(p.el && p.el.querySelector('#' + CSS.escape(ctrlId))));
    const byAdv = (key) => claim((p) => p.el.querySelector('[data-adv="' + key + '"]'));

    const makeGroup = (label, items) => {
      const valid = items.filter(Boolean);
      if (!valid.length) return null;
      const frag = document.createDocumentFragment();
      if (label) {
        const h = document.createElement('div');
        h.className = 'settings-group-label';
        h.setAttribute('data-i18n', '');
        h.textContent = label;
        frag.appendChild(h);
      }
      const grp = document.createElement('div');
      grp.className = 'm3-group';
      valid.forEach((it) => grp.appendChild(it));
      frag.appendChild(grp);
      return frag;
    };

    const makeSectionHeader = (title, resetCat) => {
      const wrap = document.createElement('div');
      wrap.className = 'settings-sec-header';
      const h = document.createElement('h3');
      h.className = 'settings-sec-heading';
      h.setAttribute('data-i18n', '');
      h.textContent = title;
      wrap.appendChild(h);
      if (resetCat && SECTION_RESET_KEYS[resetCat]) {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'settings-reset-sec-btn';
        btn.dataset.resetCat = resetCat;
        btn.innerHTML = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/></svg><span data-i18n>Reset section</span>';
        btn.addEventListener('click', () => resetSectionToDefaults(resetCat, btn));
        wrap.appendChild(btn);
      }
      return wrap;
    };

    const makeSubtabs = (secEl, tabs) => {
      const bar = document.createElement('div');
      bar.className = 'settings-subtabs';
      bar.setAttribute('role', 'tablist');
      const panes = {};
      tabs.forEach((t, idx) => {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'settings-subtab-btn' + (idx === 0 ? ' active' : '');
        btn.setAttribute('role', 'tab');
        btn.id = 'settings-tab-' + t.id;
        btn.tabIndex = idx === 0 ? 0 : -1;
        btn.setAttribute('aria-controls', 'settings-panel-' + t.id);
        btn.setAttribute('aria-selected', idx === 0 ? 'true' : 'false');
        btn.dataset.subtab = t.id;
        btn.setAttribute('data-i18n', '');
        btn.textContent = t.label;
        bar.appendChild(btn);

        const subpane = document.createElement('div');
        subpane.className = 'settings-subpane' + (idx === 0 ? '' : ' subpane-hidden');
        subpane.dataset.subpane = t.id;
        subpane.id = 'settings-panel-' + t.id;
        subpane.setAttribute('role', 'tabpanel');
        subpane.setAttribute('aria-labelledby', btn.id);
        panes[t.id] = subpane;
      });

      const selectSub = (id) => {
        bar.querySelectorAll('.settings-subtab-btn').forEach((b) => {
          const on = b.dataset.subtab === id;
          b.classList.toggle('active', on);
          b.tabIndex = on ? 0 : -1;
          b.setAttribute('aria-selected', on ? 'true' : 'false');
        });
        Object.entries(panes).forEach(([pid, pel]) => {
          pel.classList.toggle('subpane-hidden', pid !== id);
        });
        try { localStorage.setItem('jeem_settings_sub_' + secEl.dataset.cat, id); } catch (_) {}
      };

      bar.addEventListener('click', (e) => {
        const btn = e.target.closest('.settings-subtab-btn');
        if (btn && btn.dataset.subtab) selectSub(btn.dataset.subtab);
      });

      bar.addEventListener('keydown', (e) => {
        const buttons = [...bar.querySelectorAll('[role="tab"]')];
        const index = buttons.indexOf(e.target);
        if (index < 0) return;
        let next;
        if (e.key === 'Home') next = 0;
        else if (e.key === 'End') next = buttons.length - 1;
        else if (e.key === 'ArrowRight') next = (index + 1) % buttons.length;
        else if (e.key === 'ArrowLeft') next = (index - 1 + buttons.length) % buttons.length;
        else return;
        e.preventDefault();
        e.stopPropagation();
        selectSub(buttons[next].dataset.subtab);
        buttons[next].focus();
      });
      secEl.appendChild(bar);
      Object.values(panes).forEach((pel) => secEl.appendChild(pel));
      secEl._selectSubtab = selectSub;
      secEl._subpanes = panes;
      return panes;
    };

    // --- 1. GENERAL ---
    const secGeneral = document.createElement('div');
    secGeneral.className = 'settings-section cat-hidden';
    secGeneral.dataset.cat = 'general';
    secGeneral.appendChild(makeSectionHeader('General', 'general'));

    const genLang = makeGroup('Language & Scale', [
      byId('setting-ui-lang-row'),
      byCtrl('settings-slider-scale'),
      byCtrl('slider-font-scale'),
    ]);
    if (genLang) secGeneral.appendChild(genLang);

    const genSys = makeGroup('Window & System', [
      byCtrl('btn-tray-on-close'),
      byId('setting-mini-overlay'),
      byId('setting-keyboard-shortcuts'),
      byCtrl('btn-global-shortcuts'),
      byId('setting-win-media-keys'),
      byCtrl('btn-perf-mode'),
      byAdv('reduce_motion'),
    ]);
    if (genSys) secGeneral.appendChild(genSys);

    const genSearchHome = makeGroup('Search & Home', [
      byId('setting-engine-api-row'),
      byId('setting-search-pos-row'),
      byCtrl('btn-compact-engine-btns'),
      byCtrl('btn-hide-engine-btns'),
      byCtrl('btn-search-artists'),
      byCtrl('btn-classic-sidebar'),
      byId('setting-sidebar-home-customizer'),
      byAdv('my_wave'),
      byId('setting-reset-recommendations'),
      byAdv('jump_back'),
      byAdv('fav_artists'),
      byAdv('albums'),
    ]);
    if (genSearchHome) secGeneral.appendChild(genSearchHome);

    // --- 2. APPEARANCE (4 pill sub-tabs) ---
    const secAppearance = document.createElement('div');
    secAppearance.className = 'settings-section cat-hidden';
    secAppearance.dataset.cat = 'appearance';
    secAppearance.appendChild(makeSectionHeader('Appearance', 'appearance'));

    const appPanes = makeSubtabs(secAppearance, [
      { id: 'theme', label: 'Theme' },
      { id: 'bg', label: 'Background & Banners' },
      { id: 'visualizer', label: 'Visualizer' },
      { id: 'details', label: 'Style & CSS' },
    ]);
    window.JeemUI?.appearance?.(secAppearance, SECTION_RESET_KEYS.appearance, appPanes.theme);

    const themeItems = [
      byId('ui-theme-mode'),
      byId('setting-palette-style'),
      byCtrl('settings-custom-color-input'),
      byCtrl('slider-theme-hue'),
      byCtrl('slider-theme-intensity'),
      byCtrl('btn-intensity-bg'),
      byCtrl('slider-theme-brightness'),
      byCtrl('btn-highlight-buttons'),
    ];
    const themeGrp = makeGroup(null, themeItems);
    if (themeGrp) appPanes.theme.appendChild(themeGrp);

    const bannerMaster = byAdv('banners');
    const bannerDeps = [
      byCtrl('btn-toggle-track-banners'),
      byCtrl('btn-choose-banner-media'),
      byId('setting-banner-fit-row'),
      byCtrl('slider-banner-blur'),
      byCtrl('slider-banner-opacity'),
      byCtrl('slider-banner-fade'),
    ].filter(Boolean);

    const bgMediaItems = [
      byCtrl('btn-choose-custom-bg'),
      byCtrl('slider-bg-opacity'),
      byCtrl('slider-bg-blur'),
    ];
    const coverBgMaster = byAdv('cover_bg');
    const coverBgDeps = [byCtrl('slider-cover-bg-brightness')].filter(Boolean);

    const meshMaster = byAdv('mesh_gradient');
    const meshDeps = [
      byCtrl('slider-mesh-brightness'),
      byAdv('mesh_follow_intensity'),
      byAdv('mesh_cover_color'),
    ].filter(Boolean);

    const glowItems = [
      byAdv('ui_alpha_auto'),
      byAdv('my_wave_ambient'),
      byAdv('page_glow_gradients'),
    ];

    const bgGrp1 = makeGroup('Banners', [bannerMaster, ...bannerDeps]);
    if (bgGrp1) appPanes.bg.appendChild(bgGrp1);
    const bgGrp2 = makeGroup('Background', [...bgMediaItems, coverBgMaster, ...coverBgDeps]);
    if (bgGrp2) appPanes.bg.appendChild(bgGrp2);
    const bgGrp3 = makeGroup('Mesh & Glow', [meshMaster, ...meshDeps, ...glowItems]);
    if (bgGrp3) appPanes.bg.appendChild(bgGrp3);

    const barVizMaster = byCtrl('btn-bar-wave');
    const barVizDeps = [
      byCtrl('bar-viz-pos-group'),
      byId('setting-bar-viz-opacity'),
      byId('setting-bar-viz-sens'),
      byId('setting-bar-viz-smooth'),
      byId('setting-viz-style-row'),
    ].filter(Boolean);

    const tvkVizMaster = byCtrl('btn-tvk-visualizer-setting');
    const tvkVizDeps = [
      byCtrl('btn-tvk-visualizer-lyrics-setting'),
      byCtrl('slider-tvk-vis-opacity-setting'),
      byCtrl('slider-tvk-bg-blur-setting'),
      byCtrl('slider-viz-smooth'),
      byCtrl('slider-viz-sens'),
    ].filter(Boolean);

    const vizGrp1 = makeGroup('Player bar visualizer', [barVizMaster, ...barVizDeps]);
    if (vizGrp1) appPanes.visualizer.appendChild(vizGrp1);
    const vizGrp2 = makeGroup('Karaoke visualizer', [tvkVizMaster, ...tvkVizDeps]);
    if (vizGrp2) appPanes.visualizer.appendChild(vizGrp2);

    const styleGrp = makeGroup(null, [
      byId('setting-interface-font'),
      byId('setting-art-font-row'),
      byCtrl('icon-pack-trigger'),
      byId('setting-icon-figma-controls'),
      byId('setting-np-align-row'),
      byId('setting-track-style-row'),
      byCtrl('btn-play-btn-bg'),
      byCtrl('toggle-m3-cover'),
      byCtrl('toggle-m3-hero-covers'),
      byCtrl('btn-hide-titlebar'),
      byCtrl('btn-no-hand-cursor'),
    ]);
    if (styleGrp) appPanes.details.appendChild(styleGrp);

    const advVisualItems = [
      byAdv('clip_fx'),
      byCtrl('btn-open-css-editor'),
    ].filter(Boolean);
    if (advVisualItems.length) {
      const det = document.createElement('details');
      det.className = 'settings-advanced-disclosure';
      const sum = document.createElement('summary');
      sum.setAttribute('data-i18n', '');
      sum.textContent = 'Advanced visual tweaks';
      det.appendChild(sum);
      const inner = document.createElement('div');
      inner.className = 'm3-group';
      advVisualItems.forEach((it) => inner.appendChild(it));
      det.appendChild(inner);
      appPanes.details.appendChild(det);
    }

    // --- 3. PLAYBACK & LYRICS (3 pill sub-tabs) ---
    const secPlayback = document.createElement('div');
    secPlayback.className = 'settings-section cat-hidden';
    secPlayback.dataset.cat = 'playback';
    secPlayback.appendChild(makeSectionHeader('Playback & Lyrics', 'playback'));

    const playPanes = makeSubtabs(secPlayback, [
      { id: 'audio', label: 'Audio & Player' },
      { id: 'lists', label: 'Track Lists' },
      { id: 'lyrics', label: 'Lyrics & Karaoke' },
    ]);

    const crossfadeMaster = byCtrl('btn-crossfade-enabled');
    const crossfadeDeps = [byCtrl('slider-crossfade')].filter(Boolean);

    const audioGrp = makeGroup(null, [
      byId('setting-song-quality'),
      crossfadeMaster,
      ...crossfadeDeps,
      byCtrl('btn-persist-sound-settings'),
      byCtrl('btn-smooth-presets'),
      byCtrl('btn-wavy-progress'),
      byCtrl('btn-progress-knob'),
      byCtrl('btn-progress-bg'),
      byCtrl('btn-autohide-timestamps'),
      byAdv('top_moment'),
      byAdv('connected_audio'),
      byAdv('track_credits'),
      byAdv('credits_fallback'),
    ]);
    if (audioGrp) playPanes.audio.appendChild(audioGrp);

    const listsGrp = makeGroup(null, [
      byCtrl('btn-sp-table-cols'),
      byCtrl('btn-classic-track-rows'),
      byCtrl('btn-show-track-numbers'),
      byCtrl('toggle-explicit-tag'),
      byCtrl('btn-show-source-logo'),
      byCtrl('btn-fav-header-setting'),
      byCtrl('btn-show-fav-recs'),
      byCtrl('btn-show-playlist-recs'),
      byId('setting-blocked-manager'),
    ]);
    if (listsGrp) playPanes.lists.appendChild(listsGrp);

    const trMaster = byCtrl('btn-tr-enabled');
    const trDeps = [
      byId('setting-tr-lang-row'),
      byId('setting-tr-auto-row'),
    ].filter(Boolean);

    const lyricsMainGrp = makeGroup(null, [
      byAdv('online_lyrics'),
      byAdv('lyrics_autoscroll'),
      byAdv('karaoke_words'),
      byCtrl('btn-lyrics-fullscreen-only'),
      byCtrl('btn-lyrics-warnings'),
      trMaster,
      ...trDeps,
    ]);
    if (lyricsMainGrp) playPanes.lyrics.appendChild(lyricsMainGrp);

    const lyricsAnimItems = [
      byId('setting-lyrics-ease-row'),
      byId('setting-lyrics-speed-row'),
      byId('setting-word-source-row'),
      byId('setting-lyrics-wordstyle-row'),
      byId('setting-lyrics-tightness-row'),
    ].filter(Boolean);
    if (lyricsAnimItems.length) {
      const det = document.createElement('details');
      det.className = 'settings-advanced-disclosure';
      const sum = document.createElement('summary');
      sum.setAttribute('data-i18n', '');
      sum.textContent = 'Karaoke animation & timing';
      det.appendChild(sum);
      const inner = document.createElement('div');
      inner.className = 'm3-group';
      lyricsAnimItems.forEach((it) => inner.appendChild(it));
      det.appendChild(inner);
      playPanes.lyrics.appendChild(det);
    }

    // Sweep any unclaimed items into General -> More settings so nothing is ever lost.
    const leftovers = pool.filter((p) => !p.claimed).map((p) => p.el);
    if (leftovers.length) {
      const moreGrp = makeGroup('More settings', leftovers);
      if (moreGrp) secGeneral.appendChild(moreGrp);
    }

    // Remove now-empty legacy sections from DOM so search & stack layout stay clean.
    ['interface', 'theme', 'banners', 'tracks', 'advanced'].forEach((cat) => {
      const old = oldSections[cat];
      if (old && old.parentNode) old.parentNode.removeChild(old);
    });

    // Insert the 3 consolidated sections at the top of .settings-pane.
    const firstExisting = pane.firstChild;
    pane.insertBefore(secGeneral, firstExisting);
    pane.insertBefore(secAppearance, firstExisting);
    pane.insertBefore(secPlayback, firstExisting);

    // Keep the accessible state in sync for mouse, keyboard and programmatic changes.
    const syncSwitch = (btn) => btn.setAttribute('aria-checked', String(btn.classList.contains('active')));
    const switchObserver = new MutationObserver((records) => {
      for (const record of records) syncSwitch(record.target);
    });
    let labelIndex = 0;
    pane.querySelectorAll('.setting-item').forEach((row) => {
      const label = row.querySelector('.setting-name, .setting-label, .setting-title');
      if (!label) return;
      if (!label.id) label.id = 'settings-label-' + (++labelIndex);
      row.querySelectorAll('button.effect-switch-btn, input[type="range"], input[type="color"]').forEach((control) => {
        if (!control.hasAttribute('aria-label') && !control.hasAttribute('aria-labelledby')) {
          control.setAttribute('aria-labelledby', label.id);
        }
        if (control.matches('button.effect-switch-btn')) {
          control.setAttribute('role', 'switch');
          syncSwitch(control);
          switchObserver.observe(control, { attributes: true, attributeFilter: ['class'] });
        }
      });
    });

    document.getElementById('btn-open-clear-cache')?.addEventListener('keydown', e => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      e.stopPropagation();
      e.currentTarget.click();
    });

    // Progressive Disclosure bindings.
    const disclosureBindings = [];
    const bindDisclosure = (masterItem, depItems) => {
      if (!masterItem || !depItems || !depItems.length) return;
      const toggle = findToggleInside(masterItem);
      if (!toggle) return;
      const sync = () => {
        const searching = Boolean((document.getElementById('settings-search-input')?.value || '').trim());
        const on = searching || isToggleOn(toggle);
        depItems.forEach((d) => d.classList.toggle('pd-collapsed', !on));
      };
      disclosureBindings.push(sync);
      toggle.addEventListener('change', sync);
      const mo = new MutationObserver(sync);
      mo.observe(toggle, { attributes: true, attributeFilter: ['class', 'aria-checked'] });
      sync();
    };

    bindDisclosure(bannerMaster, bannerDeps);
    bindDisclosure(coverBgMaster, coverBgDeps);
    bindDisclosure(meshMaster, meshDeps);
    bindDisclosure(barVizMaster, barVizDeps);
    bindDisclosure(tvkVizMaster, tvkVizDeps);
    bindDisclosure(crossfadeMaster, crossfadeDeps);
    bindDisclosure(trMaster, trDeps);

    // Unified showCategory handler (with legacy alias resolution and custom-themes/plugins support).
    const showCategory = (rawCat) => {
      let cat = CAT_ALIASES[rawCat] || rawCat || 'general';
      if (!pane.querySelector(`:scope > .settings-section[data-cat="${CSS.escape(cat)}"]`)) {
        cat = 'general';
      }
      pane.querySelectorAll(':scope > .settings-section').forEach((s) => {
        const isTarget = s.dataset.cat === cat;
        if (HIDDEN_BY_DEFAULT_CATS.has(s.dataset.cat)) {
          s.hidden = !isTarget;
          s.style.display = isTarget ? '' : 'none';
        } else {
          s.style.display = '';
        }
        s.classList.toggle('cat-hidden', !isTarget);
      });
      document.querySelectorAll('#settings-nav .settings-nav-btn').forEach((b) => {
        b.classList.toggle('active', b.dataset.cat === cat);
        if (b.dataset.cat === cat) b.setAttribute('aria-current', 'page');
        else b.removeAttribute('aria-current');
      });
      pane.scrollTop = 0;
      if (!HIDDEN_BY_DEFAULT_CATS.has(cat)) {
        try { localStorage.setItem('jeem_settings_cat', cat); } catch (_) {}
      }

      const activeSec = pane.querySelector(`:scope > .settings-section[data-cat="${CSS.escape(cat)}"]`);
      if (activeSec && typeof activeSec._selectSubtab === 'function') {
        const savedSub = localStorage.getItem('jeem_settings_sub_' + cat);
        const subpanes = activeSec._subpanes;
        activeSec._selectSubtab(Object.hasOwn(subpanes, savedSub) ? savedSub : Object.keys(subpanes)[0]);
      }
      if (cat === 'custom-themes') {
        if (typeof window.renderThemeCards === 'function') window.renderThemeCards();
      } else {
        const ctl = document.getElementById('custom-themes-list');
        if (ctl && ctl.innerHTML) ctl.innerHTML = '';
      }
      if (cat === 'plugins') {
        if (typeof window.reloadPluginsList === 'function') {
          window.reloadPluginsList();
        } else {
          document.getElementById('btn-plugins-reload')?.click();
        }
      }
      if (cat === 'account' && typeof window.syncLocalAccountUI === 'function') {
        window.syncLocalAccountUI();
      }
      disclosureBindings.forEach((fn) => fn());
    };

    window.__jeemSettingsUI = {
      showCategory,
      syncDisclosures: () => disclosureBindings.forEach((fn) => fn()),
    };

    const searchInput = document.getElementById('settings-search-input');
    if (searchInput) {
      const clearBtn = document.getElementById('settings-search-clear');
      const empty = document.createElement('p');
      empty.className = 'settings-empty';
      empty.setAttribute('role', 'status');
      empty.hidden = true;
      pane.prepend(empty);
      const sections = [...pane.querySelectorAll(':scope > .settings-section')];
      const details = [...pane.querySelectorAll('details.settings-advanced-disclosure')];
      const normalize = (str) => str.toLowerCase().replace(/ё/g, 'е').replace(/\s+/g, ' ').trim();
      const filter = () => {
        const query = normalize(searchInput.value);
        clearBtn?.classList.toggle('hidden', !query);
        pane.classList.toggle('searching-settings', !!query);
        pane.scrollTop = 0;
        empty.hidden = true;
        if (!query) {
          pane.querySelectorAll('.settings-no-match').forEach(el => el.classList.remove('settings-no-match'));
          details.forEach(det => {
            if ('wasOpen' in det.dataset) {
              det.open = det.dataset.wasOpen === '1';
              delete det.dataset.wasOpen;
            }
          });
          const active = view.querySelector('.settings-nav-btn.active');
          showCategory(active?.dataset.cat || 'general');
          return;
        }
        details.forEach(det => {
          if (!('wasOpen' in det.dataset)) det.dataset.wasOpen = det.open ? '1' : '0';
          det.open = true;
        });
        const words = query.split(' ');
        let found = false;
        for (const section of sections) {
          if (HIDDEN_BY_DEFAULT_CATS.has(section.dataset.cat)) {
            section.classList.add('cat-hidden');
            continue;
          }
          let matched = false;
          for (const item of section.querySelectorAll('.setting-item, .ui-appearance')) {
            // Ignore hidden dropdown options (e.g. the full list of languages).
            const labels = item.querySelectorAll('.setting-name, .setting-hint, .setting-desc, .setting-label, .setting-title, button:not(.m3-dropdown-option)');
            const text = normalize(labels.length ? [...labels].map(el => el.textContent).join(' ') : item.textContent);
            const match = words.every(word => text.includes(word));
            item.classList.toggle('settings-no-match', !match);
            if (match) matched = true;
          }
          section.classList.toggle('cat-hidden', !matched);
          if (matched) found = true;
        }
        empty.hidden = found;
        if (!found) empty.textContent = window.t('No settings found. Try a different search.');
        disclosureBindings.forEach(fn => fn());
      };
      searchInput.addEventListener('input', filter);
      searchInput.addEventListener('keydown', e => {
        if (e.key !== 'Escape' || !searchInput.value) return;
        e.preventDefault();
        e.stopPropagation();
        searchInput.value = '';
        filter();
      });
      window.addEventListener('jeem:langchange', () => {
        if (searchInput.value) filter();
      });
    }

    // Activate initial category (default to General instead of Advanced).
    const initialCat = localStorage.getItem('jeem_settings_cat') || 'general';
    showCategory(initialCat);

    // Apply Russian/localized translations to all newly built headers, sub-tabs, and disclosures.
    refreshSettingsI18n(view, false);
    window.addEventListener('jeem:langchange', () => refreshSettingsI18n(view, true));
  }

  let resetInProgress = false;
  async function resetSectionToDefaults(cat, btnEl) {
    if (resetInProgress) return;
    const keys = SECTION_RESET_KEYS[cat];
    if (!keys || !keys.length) return;
    resetInProgress = true;
    if (btnEl) btnEl.disabled = true;
    let committed = false;
    let partial = false;
    try {
      const confirmed = await window.confirmChain({
        title: window.t('Reset this section?'),
        message: window.t('This will restore the default settings for this section and reload Jeem.'),
        confirmLabel: window.t('Reset section'),
        seconds: 1,
      });
      if (!confirmed) return;
      const res = await fetch('defaults.json');
      if (!res.ok) throw Error('Missing defaults');
      const defaults = await res.json();
      if (!defaults || Array.isArray(defaults) || !keys.some(k => Object.hasOwn(defaults, k))) {
        throw Error('Invalid defaults');
      }
      const next = Object.create(null);
      for (let i = 0; i < localStorage.length; i++) {
        const key = localStorage.key(i);
        next[key] = localStorage.getItem(key);
      }
      if (cat === 'appearance') window.JeemUI?.beforeReset?.(next);
      for (const key of keys) {
        if (Object.hasOwn(defaults, key)) next[key] = String(defaults[key]);
        else delete next[key];
      }
      committed = window.JeemProfileStore.commit(next);
      if (!committed) throw Error('Could not save settings');
      if (cat === 'general' && window.electronAPI) {
        const disabled = await window.electronAPI.setGlobalShortcuts(false);
        if (!disabled?.saved) throw Error('Could not disable shortcuts');
        const bindings = await window.electronAPI.resetGlobalShortcutBindings();
        if (!bindings?.ok || !disabled.ok) throw Error('Could not reset shortcuts');
      }
      window.showToast('Section settings reset to defaults. Reloading...', 'success');
    } catch (_) {
      partial = committed;
      window.showToast(partial ? 'Settings reset, but some global shortcuts could not be reset.'
        : 'Could not reset settings. Your previous settings were kept.', 'error');
    } finally {
      if (committed) setTimeout(() => location.reload(), partial ? 3500 : 450);
      else {
        resetInProgress = false;
        if (btnEl) btnEl.disabled = false;
      }
    }
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', initSettingsUI);
  } else {
    initSettingsUI();
  }
})();
