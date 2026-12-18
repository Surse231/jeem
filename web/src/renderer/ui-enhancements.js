// Modular UI Enhancements (Improvements #2, #3, #5 + Accessibility, Focus Trap & Orphaned Overlay Cleanup):
// - Smart empty-state quick-play action in the Player Bar ("Play My Vibe" / "Resume last")
// - Modal focus trap + Escape dismissal so Tab/Enter never leak to background UI
// - Accessible keyboard support for #nav-discover and Autoplay switch labeling
// - Russian localization polish for default "User" account label
// - Automatic cleanup of orphaned tooltips and ripples when target disconnects or on scroll/view switch
(() => {
  'use strict';

  function isElementVisible(el) {
    if (!el || !el.isConnected) return false;
    if (el.offsetParent === null && el.getClientRects().length === 0) return false;
    const cs = getComputedStyle(el);
    return cs.visibility !== 'hidden' && cs.display !== 'none';
  }

  function getFocusable(container) {
    return Array.from(
      container.querySelectorAll(
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
      )
    ).filter(isElementVisible);
  }

  function activeModal() {
    const modals = Array.from(document.querySelectorAll('.modal-backdrop.visible:not(.hidden), .modal-backdrop:not(.hidden)'))
      .filter((m) => !m._closeTimer && isElementVisible(m));
    if (!modals.length) return null;
    modals.sort((a, b) => {
      const za = parseInt(getComputedStyle(a).zIndex, 10) || 0;
      const zb = parseInt(getComputedStyle(b).zIndex, 10) || 0;
      if (za !== zb) return za - zb;
      const oa = Number(a.dataset && a.dataset.modalOrder) || 0;
      const ob = Number(b.dataset && b.dataset.modalOrder) || 0;
      return oa - ob;
    });
    return modals[modals.length - 1];
  }

  const CLOSE_BTN_SELECTORS = [
    '#btn-close-tools-modal, #btn-dismiss-tools-modal, button.modal-close-btn, [data-modal-close]',
    'button[id^="btn-close-"], button[id$="-close"]',
    'button[id^="btn-cancel-"], button[id$="-cancel"]',
  ];

  function findModalCloseButton(modal) {
    for (const sel of CLOSE_BTN_SELECTORS) {
      const candidates = modal.querySelectorAll(sel);
      for (const btn of candidates) {
        if (!btn.disabled && isElementVisible(btn)) return btn;
      }
    }
    return null;
  }

  // 0. Clear orphaned tooltips & ripples when target disconnects or on scroll/view switch (UI-24).
  function clearOrphanedOverlays(clearAllRipples = false) {
    const tooltips = document.querySelectorAll('.jeem-tooltip, .custom-tooltip, .m3-tooltip, [role="tooltip"][data-dynamic]');
    tooltips.forEach((tip) => {
      const target = tip._target || tip._anchor || (tip.dataset.forId ? document.getElementById(tip.dataset.forId) : null);
      if (clearAllRipples || !target || !target.isConnected || !isElementVisible(target)) {
        tip.classList.remove('visible', 'open', 'active');
        tip.classList.add('hidden');
        if (tip.dataset.dynamic === '1' || tip.classList.contains('jeem-tooltip')) {
          tip.remove();
        }
      }
    });

    const now = Date.now();
    document.querySelectorAll('.ripple').forEach((rip) => {
      const host = rip.parentElement;
      const owner = host && host.parentElement;
      const age = now - (Number(rip.dataset.bornAt) || 0);
      if (clearAllRipples || !owner || !owner.isConnected || age > 900) {
        rip.remove();
      }
    });
  }
  window.__jeemClearOrphanedOverlays = () => clearOrphanedOverlays(true);

  function initOrphanedUiCleanup() {
    document.addEventListener('pointerdown', () => {
      requestAnimationFrame(() => {
        const now = Date.now();
        document.querySelectorAll('.ripple').forEach((rip) => {
          if (!rip.dataset.bornAt) {
            rip.dataset.bornAt = String(now);
            setTimeout(() => {
              if (rip.isConnected) rip.remove();
            }, 850);
          }
        });
      });
    }, true);

    let scrollTick = false;
    document.addEventListener('scroll', () => {
      if (scrollTick) return;
      scrollTick = true;
      requestAnimationFrame(() => {
        scrollTick = false;
        clearOrphanedOverlays(false);
      });
    }, { capture: true, passive: true });

    window.addEventListener('blur', () => clearOrphanedOverlays(true));
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) clearOrphanedOverlays(true);
    });

    const mainViews = document.getElementById('main-content') || document.body;
    if (mainViews) {
      const viewMo = new MutationObserver((records) => {
        for (const r of records) {
          if (r.type === 'attributes' && r.target.classList && r.target.classList.contains('content-view')) {
            clearOrphanedOverlays(true);
            break;
          }
          if (r.type === 'childList' && r.removedNodes && r.removedNodes.length > 0) {
            clearOrphanedOverlays(false);
            break;
          }
        }
      });
      viewMo.observe(mainViews, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ['class']
      });
    }
  }

  // 1. Focus trap + Escape key for all visible modals (fixes background focus leakage & soft-lock).
  function initModalAccessibility() {
    document.addEventListener('keydown', (e) => {
      if (window.__jeemRecordingShortcut) return;
      const modal = activeModal();
      if (!modal) return;

      if (e.key === 'Escape') {
        const openDrop = modal.querySelector('.m3-dropdown.open');
        if (openDrop) {
          e.preventDefault();
          e.stopPropagation();
          e.stopImmediatePropagation();
          openDrop.classList.remove('open');
          return;
        }
        if (typeof modal._onCancel === 'function') {
          e.preventDefault();
          e.stopPropagation();
          e.stopImmediatePropagation();
          modal._onCancel();
          return;
        }
        const closeBtn = findModalCloseButton(modal);
        if (closeBtn) {
          e.preventDefault();
          e.stopPropagation();
          e.stopImmediatePropagation();
          closeBtn.click();
        }
        return;
      }

      if (e.key === 'Tab') {
        const focusables = getFocusable(modal);
        if (!focusables.length) {
          e.preventDefault();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (!modal.contains(document.activeElement)) {
          e.preventDefault();
          first.focus();
          return;
        }
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    }, true);
  }

  // 2. Smart empty-state quick-play pill in the Player Bar (Improvement #2).
  function initPlayerQuickStart() {
    const playbarTitle = document.getElementById('playbar-title');
    const playbarMeta = playbarTitle && playbarTitle.closest('.track-meta');
    if (!playbarTitle || !playbarMeta || document.getElementById('btn-playbar-quickstart')) return;

    const btn = document.createElement('button');
    btn.type = 'button';
    btn.id = 'btn-playbar-quickstart';
    btn.className = 'playbar-quickstart-btn';
    btn.innerHTML = '<svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><polygon points="6 4 20 12 6 20 6 4"/></svg><span data-i18n>Play My Vibe</span>';
    btn.addEventListener('click', () => {
      if (typeof window.__jeemQuickStart === 'function') {
        window.__jeemQuickStart();
      } else {
        const waveBtn = document.getElementById('nav-wave') || document.getElementById('hw-start');
        if (waveBtn) waveBtn.click();
      }
    });

    playbarMeta.insertAdjacentElement('afterend', btn);

    const EMPTY_TITLES = new Set([
      '',
      'no track playing',
      'ничего не играет',
      'трек не выбран',
      'нічого не грає',
    ]);

    const syncVisibility = () => {
      const title = (playbarTitle.textContent || '').trim().toLowerCase();
      const isEmpty = (window.state && 'currentTrack' in window.state)
        ? !window.state.currentTrack
        : EMPTY_TITLES.has(title);
      btn.classList.toggle('hidden', !isEmpty);
      if (isEmpty) {
        const label = btn.querySelector('span');
        if (label) {
          const hasHist = typeof window.__jeemHasHistory === 'function' && window.__jeemHasHistory();
          const en = hasHist ? 'Resume last' : 'Play My Vibe';
          const ru = hasHist ? 'Продолжить трек' : 'Включить Мою волну';
          const lang = localStorage.getItem('jeem_ui_lang') || 'en';
          if (lang === 'ru') {
            label.textContent = ru;
          } else if (typeof window.t === 'function') {
            label.textContent = window.t(en);
          } else {
            label.textContent = en;
          }
        }
      }
    };

    const mo = new MutationObserver(syncVisibility);
    mo.observe(playbarTitle, { childList: true, characterData: true, subtree: true });
    window.addEventListener('jeem:trackchange', syncVisibility);
    window.addEventListener('jeem:langchange', syncVisibility);
    syncVisibility();
  }

  // 3. Accessibility fixes: #nav-discover keyboard support, Autoplay toggle aria-label, Russian default User label.
  function initAccessibilityPolish() {
    const navDiscover = document.getElementById('nav-discover');
    if (navDiscover && navDiscover.tagName !== 'BUTTON') {
      navDiscover.addEventListener('keydown', (e) => {
        if (e.target === navDiscover && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault();
          navDiscover.click();
        }
      });
    }

    const syncDynamicLabels = () => {
      // Ensure Autoplay switches in Queue / Right panel have accessible labels.
      document.querySelectorAll('input[type="checkbox"], button[role="switch"]').forEach((ctrl) => {
        if (ctrl.getAttribute('aria-label') || ctrl.getAttribute('aria-labelledby')) return;
        const parentText = (ctrl.parentElement && ctrl.parentElement.textContent || '').trim();
        if (/autoplay|автовоспроизведение/i.test(parentText)) {
          const fallback = localStorage.getItem('jeem_ui_lang') === 'ru' ? 'Переключить автовоспроизведение' : 'Toggle autoplay';
          ctrl.setAttribute('aria-label', typeof window.t === 'function' ? window.t('Toggle autoplay') : fallback);
        }
      });

      // Localize default "User" label in Russian when no custom nickname is set.
      const isRu = localStorage.getItem('jeem_ui_lang') === 'ru';
      const customNick = (localStorage.getItem('jeem_user_nickname') || '').trim();
      if (!customNick || customNick === 'User' || customNick === 'Пользователь') {
        ['settings-nav-account-name', 'nav-profile-label', 'profile-nick'].forEach((id) => {
          const el = document.getElementById(id);
          if (!el) return;
          const cur = (el.textContent || '').trim();
          if (isRu && cur === 'User') el.textContent = 'Пользователь';
          else if (!isRu && cur === 'Пользователь') el.textContent = 'User';
        });
      }
    };

    const bodyMo = new MutationObserver(() => syncDynamicLabels());
    bodyMo.observe(document.body, { childList: true, subtree: false });
    ['settings-nav-account-name', 'nav-profile-label', 'profile-nick'].forEach((id) => {
      const el = document.getElementById(id);
      if (el) {
        const mo = new MutationObserver(() => syncDynamicLabels());
        mo.observe(el, { childList: true, characterData: true, subtree: true });
      }
    });
    const langTrigger = document.getElementById('ui-lang-trigger');
    if (langTrigger) {
      const lmo = new MutationObserver(() => syncDynamicLabels());
      lmo.observe(langTrigger, { childList: true, characterData: true, subtree: true });
    }
    syncDynamicLabels();
    window.addEventListener('storage', syncDynamicLabels);
    window.addEventListener('jeem:langchange', syncDynamicLabels);
    document.addEventListener('click', (e) => {
      if (e.target && e.target.closest && e.target.closest('#ui-lang-dropdown, #setting-ui-lang-row')) {
        setTimeout(syncDynamicLabels, 120);
      }
    });
  }

  function boot() {
    initOrphanedUiCleanup();
    initModalAccessibility();
    initPlayerQuickStart();
    initAccessibilityPolish();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot);
  } else {
    boot();
  }
})();
