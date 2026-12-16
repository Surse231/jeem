// Modular UI Enhancements (Improvements #2, #3, #5 + Accessibility & Focus Trap):
// - Smart empty-state quick-play action in the Player Bar ("Play My Vibe" / "Resume last")
// - Modal focus trap + Escape dismissal so Tab/Enter never leak to background UI
// - Accessible keyboard support for #nav-discover and Autoplay switch labeling
// - Russian localization polish for default "User" account label
(() => {
  'use strict';

  function getFocusable(container) {
    return Array.from(
      container.querySelectorAll(
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
      )
    ).filter((el) => el.offsetParent !== null && getComputedStyle(el).visibility !== 'hidden');
  }

  function activeModal() {
    const modals = Array.from(document.querySelectorAll('.modal-backdrop.visible:not(.hidden)'));
    return modals.length ? modals[modals.length - 1] : null;
  }

  // 1. Focus trap + Escape key for all visible modals (fixes background focus leakage & soft-lock).
  function initModalAccessibility() {
    document.addEventListener('keydown', (e) => {
      if (window.__jeemRecordingShortcut) return;
      const modal = activeModal();
      if (!modal) return;

      if (e.key === 'Escape') {
        if (typeof modal._onCancel === 'function') {
          e.preventDefault();
          e.stopPropagation();
          e.stopImmediatePropagation();
          modal._onCancel();
          return;
        }
        const closeBtn = modal.querySelector(
          '#btn-close-tools-modal, #btn-dismiss-tools-modal, .modal-close-btn, [id*="close"], [id*="cancel"]'
        );
        if (closeBtn && closeBtn.offsetParent !== null) {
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
        const waveBtn = document.getElementById('btn-play-my-wave') || document.getElementById('nav-wave');
        if (waveBtn) waveBtn.click();
      }
    });

    playbarMeta.insertAdjacentElement('afterend', btn);

    const syncVisibility = () => {
      const title = (playbarTitle.textContent || '').trim().toLowerCase();
      const isEmpty = !title || title === 'no track playing' || title === 'ничего не играет' || title === 'трек не выбран';
      btn.classList.toggle('hidden', !isEmpty);
      if (isEmpty) {
        const label = btn.querySelector('span');
        if (label) {
          const hasHist = typeof window.__jeemHasHistory === 'function' && window.__jeemHasHistory();
          const en = hasHist ? 'Resume last' : 'Play My Vibe';
          const ru = hasHist ? 'Продолжить трек' : 'Включить Мою волну';
          label.textContent = (localStorage.getItem('jeem_ui_lang') === 'ru') ? ru : en;
        }
      }
    };

    const mo = new MutationObserver(syncVisibility);
    mo.observe(playbarTitle, { childList: true, characterData: true, subtree: true });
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
          ctrl.setAttribute('aria-label', localStorage.getItem('jeem_ui_lang') === 'ru' ? 'Переключить автовоспроизведение' : 'Toggle autoplay');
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
