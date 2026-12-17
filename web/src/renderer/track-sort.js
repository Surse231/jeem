const TRACK_SORT_MODES = ['manual', 'manual-reverse', 'added-desc', 'added-asc'];

function trackDurationSec(t) {
  if (!t || typeof t !== 'object') return 0;
  const sec = Number(t.duration);
  if (Number.isFinite(sec) && sec > 0) return sec;
  const ms = Number(t.durationMs);
  if (Number.isFinite(ms) && ms > 0) return ms / 1000;
  return 0;
}

function sortTracks(tracks, mode) {
  const list = Array.isArray(tracks) ? tracks.slice() : [];
  if (mode === 'manual-reverse') return list.reverse();
  if (mode === 'duration-desc' || mode === 'duration-asc') {
    const dir = mode === 'duration-desc' ? -1 : 1;
    return list.sort((a, b) => {
      const ad = trackDurationSec(a);
      const bd = trackDurationSec(b);
      if (ad === bd) return 0;
      return ad < bd ? -dir : dir;
    });
  }
  if (mode === 'title-asc' || mode === 'title-desc') {
    const dir = mode === 'title-desc' ? -1 : 1;
    return list.sort((a, b) => {
      const at = String((a && a.title) || '');
      const bt = String((b && b.title) || '');
      return at.localeCompare(bt) * dir;
    });
  }
  if (mode !== 'added-desc' && mode !== 'added-asc') return list;
  const dir = mode === 'added-desc' ? -1 : 1;
  return list.sort((a, b) => {
    const at = a && typeof a.addedAt === 'number' && Number.isFinite(a.addedAt) ? a.addedAt : 0;
    const bt = b && typeof b.addedAt === 'number' && Number.isFinite(b.addedAt) ? b.addedAt : 0;
    if (at === bt) return 0;
    return at < bt ? -dir : dir;
  });
}

function backfillAddedAt(tracks, newestFirst) {
  if (!Array.isArray(tracks)) return tracks;
  const now = Date.now();
  let changed = false;
  const list = tracks.map((t, i) => {
    if (!t || (typeof t.addedAt === 'number' && Number.isFinite(t.addedAt))) return t;
    changed = true;
    return { ...t, addedAt: now - (newestFirst ? i : tracks.length - i) * 1000 };
  });
  return changed ? list : tracks;
}

function findMatchingTrackIndex(queue, refTrack) {
  if (!Array.isArray(queue) || !refTrack) return -1;
  const exact = queue.indexOf(refTrack);
  if (exact >= 0) return exact;
  const refId = refTrack.resolvedYtId || refTrack.id || '';
  if (refId) {
    const byId = queue.findIndex(t => t && ((t.resolvedYtId && t.resolvedYtId === refId) || (t.id && t.id === refId)));
    if (byId >= 0) return byId;
  }
  if (refTrack.title) {
    const rt = String(refTrack.title).toLowerCase();
    const ra = String(refTrack.artist || '').toLowerCase();
    return queue.findIndex(t => t && String(t.title || '').toLowerCase() === rt && String(t.artist || '').toLowerCase() === ra);
  }
  return -1;
}

function syncPlaybackQueueIndex(stateObj, prevPlayingTrack) {
  const st = stateObj || (typeof window !== 'undefined' ? window.state : null);
  if (!st || !Array.isArray(st.queue) || !st.queue.length) return;
  const target = prevPlayingTrack || st.currentTrack;
  if (!target) return;
  if (st.queueIndex >= 0 && st.queueIndex < st.queue.length && st.queue[st.queueIndex] === target) {
    return;
  }
  const idx = findMatchingTrackIndex(st.queue, target);
  if (idx >= 0) {
    st.queueIndex = idx;
  }
}

let globalClickGuardInstalled = false;
let suppressClickUntil = 0;
let suppressClickScope = null;

function ensureGlobalClickGuard() {
  if (globalClickGuardInstalled || typeof window === 'undefined' || typeof window.addEventListener !== 'function') return;
  globalClickGuardInstalled = true;
  window.addEventListener('click', (e) => {
    if (suppressClickUntil > Date.now()) {
      const inScope = !suppressClickScope || !suppressClickScope.contains || suppressClickScope.contains(e.target);
      suppressClickUntil = 0;
      suppressClickScope = null;
      if (inScope) {
        e.stopImmediatePropagation();
        e.preventDefault();
      }
    }
  }, true);
}

function enableTrackSort(containerOrOpts, onReorderCb) {
  let container = null;
  let onReorder = null;
  let isFilterActive = null;

  if (containerOrOpts && containerOrOpts.nodeType) {
    container = containerOrOpts;
    onReorder = onReorderCb;
  } else if (containerOrOpts && containerOrOpts.container) {
    container = containerOrOpts.container;
    onReorder = onReorderCb || containerOrOpts.onReorder || containerOrOpts.setOrder;
    isFilterActive = containerOrOpts.isFilterActive;
  }
  if (!container) return;
  if (container._jeemTrackSortBound) {
    container._jeemTrackSortOnReorder = onReorder;
    container._jeemTrackSortFilter = isFilterActive;
    return;
  }
  container._jeemTrackSortBound = true;
  container._jeemTrackSortOnReorder = onReorder;
  container._jeemTrackSortFilter = isFilterActive;
  ensureGlobalClickGuard();

  let draggedItem = null;
  let startX = 0;
  let startY = 0;
  let lastClientY = 0;
  let startScrollTop = 0;
  let scrollEl = null;
  let activePointerId = null;
  let isDragging = false;
  let pressTimer = null;
  let rafId = null;
  let fromIdx = -1;
  let toIdx = -1;
  let savedBaseTrackIdx = 0;
  let draggedRealTrackIdx = -1;
  let itemMetrics = [];
  let items = [];
  let draggedHeight = 0;
  let draggedStartTop = 0;

  function parseRowTrackIdx(el, fallback) {
    const n = el && el.dataset ? parseInt(el.dataset.trackIndex, 10) : NaN;
    return Number.isFinite(n) && n >= 0 ? n : fallback;
  }

  function refreshMetricsIfNeeded() {
    const liveRows = Array.from(container.querySelectorAll('.track-row'));
    if (!liveRows.length) return;
    if (liveRows.length !== items.length || liveRows[0] !== items[0] || liveRows[liveRows.length - 1] !== items[items.length - 1]) {
      items = liveRows;
      savedBaseTrackIdx = parseRowTrackIdx(items[0], 0);
      fromIdx = items.indexOf(draggedItem);
      itemMetrics = items.map((el, i) => ({
        el,
        index: i,
        trackIndex: parseRowTrackIdx(el, savedBaseTrackIdx + i),
        top: el.offsetTop,
        height: el.offsetHeight
      }));
    }
  }

  function autoScrollLoop() {
    if (!isDragging || !scrollEl) return;
    if (typeof scrollEl.getBoundingClientRect === 'function') {
      const rect = scrollEl.getBoundingClientRect();
      const edge = 70;
      let speed = 0;
      if (lastClientY < rect.top + edge) {
        const factor = Math.max(0, Math.min(1, (rect.top + edge - lastClientY) / edge));
        speed = -Math.round(3 + factor * 15);
      } else if (lastClientY > rect.bottom - edge) {
        const factor = Math.max(0, Math.min(1, (lastClientY - (rect.bottom - edge)) / edge));
        speed = Math.round(3 + factor * 15);
      }
      if (speed !== 0) {
        scrollEl.scrollTop += speed;
        refreshMetricsIfNeeded();
        updatePosition();
      }
    }
    rafId = requestAnimationFrame(autoScrollLoop);
  }

  function updatePosition() {
    if (!draggedItem || !isDragging) return;
    const currentScroll = scrollEl ? scrollEl.scrollTop : 0;
    const dy = (lastClientY - startY) + (currentScroll - startScrollTop);
    draggedItem.style.setProperty('transform', `translate3d(0, ${dy}px, 0) scale(1.02)`, 'important');

    if (itemMetrics.length <= 1) return;

    const currentCenter = draggedStartTop + (draggedHeight / 2) + dy;
    let newTarget = 0;
    for (let i = 0; i < itemMetrics.length; i++) {
      const m = itemMetrics[i];
      const mid = m.top + (m.height / 2);
      if (currentCenter > mid) {
        newTarget = i;
      }
    }
    newTarget = Math.max(0, Math.min(newTarget, itemMetrics.length - 1));

    if (newTarget !== toIdx) {
      toIdx = newTarget;
      const shiftDistance = (itemMetrics.length > 1 && Math.abs(itemMetrics[1].top - itemMetrics[0].top) > 0)
        ? Math.abs(itemMetrics[1].top - itemMetrics[0].top)
        : draggedHeight;

      const isPerf = typeof document !== 'undefined' && document.body && document.body.classList.contains('perf');
      const effFrom = fromIdx >= 0 ? fromIdx : (draggedRealTrackIdx < savedBaseTrackIdx ? -1 : items.length);
      itemMetrics.forEach(metric => {
        if (metric.el === draggedItem) return;
        if (effFrom < toIdx) {
          if (metric.index > effFrom && metric.index <= toIdx) {
            metric.el.style.setProperty('transform', `translate3d(0, -${shiftDistance}px, 0)`, 'important');
            metric.el.style.transition = isPerf ? '' : 'transform 180ms cubic-bezier(0.2, 0, 0, 1)';
          } else {
            metric.el.style.removeProperty('transform');
            metric.el.style.transition = isPerf ? '' : 'transform 180ms cubic-bezier(0.2, 0, 0, 1)';
          }
        } else if (effFrom > toIdx) {
          if (metric.index >= toIdx && metric.index < effFrom) {
            metric.el.style.setProperty('transform', `translate3d(0, ${shiftDistance}px, 0)`, 'important');
            metric.el.style.transition = isPerf ? '' : 'transform 180ms cubic-bezier(0.2, 0, 0, 1)';
          } else {
            metric.el.style.removeProperty('transform');
            metric.el.style.transition = isPerf ? '' : 'transform 180ms cubic-bezier(0.2, 0, 0, 1)';
          }
        } else {
          metric.el.style.removeProperty('transform');
          metric.el.style.transition = isPerf ? '' : 'transform 180ms cubic-bezier(0.2, 0, 0, 1)';
        }
      });
    }
  }

  function onScroll() {
    if (!isDragging) return;
    refreshMetricsIfNeeded();
    updatePosition();
  }

  function startDrag() {
    if (!draggedItem || isDragging) return;
    isDragging = true;
    suppressClickScope = container;
    suppressClickUntil = Date.now() + 30000;

    scrollEl = container.closest('.content-view, .main-content, #main-content') || document.scrollingElement || document.documentElement;
    startScrollTop = scrollEl ? scrollEl.scrollTop : 0;

    container.dataset.isDraggingTrack = '1';
    container._isDraggingReorder = true;
    container.style.userSelect = 'none';
    draggedItem.classList.add('is-dragging');

    try {
      if (activePointerId !== null && draggedItem.setPointerCapture) {
        draggedItem.setPointerCapture(activePointerId);
      }
    } catch (_) {}

    items = Array.from(container.querySelectorAll('.track-row'));
    const baseTrackIdx = items.length > 0 ? parseRowTrackIdx(items[0], 0) : 0;
    savedBaseTrackIdx = baseTrackIdx;
    fromIdx = items.indexOf(draggedItem);
    draggedRealTrackIdx = parseRowTrackIdx(draggedItem, baseTrackIdx + Math.max(0, fromIdx));
    toIdx = fromIdx;
    draggedHeight = draggedItem.offsetHeight;
    draggedStartTop = draggedItem.offsetTop;

    itemMetrics = items.map((el, i) => ({
      el,
      index: i,
      trackIndex: parseRowTrackIdx(el, baseTrackIdx + i),
      top: el.offsetTop,
      height: el.offsetHeight
    }));

    if (scrollEl) {
      scrollEl.addEventListener('scroll', onScroll, { passive: true });
    }
    rafId = requestAnimationFrame(autoScrollLoop);
  }

  function onPointerDown(e) {
    if (e.button !== 0) return;
    const filterFn = container._jeemTrackSortFilter;
    if (filterFn && filterFn()) return;

    const item = e.target.closest('.track-row');
    if (!item || item.parentElement !== container) return;

    if (e.target.closest('button, input, select, textarea, a, .btn-icon-pill, .track-fav, .track-download-btn, .btn-rename-p, .btn-delete-p')) return;

    draggedItem = item;
    startX = e.clientX;
    startY = e.clientY;
    lastClientY = e.clientY;
    activePointerId = e.pointerId;
    isDragging = false;

    pressTimer = setTimeout(() => {
      startDrag();
    }, 250);

    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', onPointerUp);
    window.addEventListener('pointercancel', onPointerUp);
  }

  function onPointerMove(e) {
    if (!draggedItem) return;
    lastClientY = e.clientY;

    if (!isDragging) {
      const dist = Math.hypot(e.clientX - startX, e.clientY - startY);
      if (dist > 7) {
        clearTimeout(pressTimer);
        startDrag();
      } else {
        return;
      }
    }

    updatePosition();
  }

  function onPointerUp() {
    clearTimeout(pressTimer);
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    if (scrollEl) {
      scrollEl.removeEventListener('scroll', onScroll);
    }
    window.removeEventListener('pointermove', onPointerMove);
    window.removeEventListener('pointerup', onPointerUp);
    window.removeEventListener('pointercancel', onPointerUp);

    delete container.dataset.isDraggingTrack;

    const wasDragging = isDragging;
    isDragging = false;

    if (!draggedItem) {
      container._isDraggingReorder = false;
      suppressClickUntil = 0;
      suppressClickScope = null;
      return;
    }

    const item = draggedItem;
    const currentActiveId = activePointerId;
    draggedItem = null;
    activePointerId = null;

    try {
      if (currentActiveId !== null && item.hasPointerCapture && item.hasPointerCapture(currentActiveId)) {
        item.releasePointerCapture(currentActiveId);
      }
    } catch (_) {}

    if (wasDragging) {
      const snapFrom = fromIdx;
      const snapTo = toIdx;
      const snapBase = savedBaseTrackIdx;
      const snapItems = items.slice();
      const snapRealFrom = draggedRealTrackIdx;
      const snapRealTo = (snapTo >= 0 && snapTo < itemMetrics.length)
        ? itemMetrics[snapTo].trackIndex
        : (snapBase + snapTo);

      const isPerf = typeof document !== 'undefined' && document.body && document.body.classList.contains('perf');
      let targetSlotDy = 0;
      if (snapTo >= 0 && snapTo < itemMetrics.length && snapTo !== snapFrom) {
        targetSlotDy = itemMetrics[snapTo].top - draggedStartTop;
      }

      fromIdx = -1;
      toIdx = -1;
      draggedRealTrackIdx = -1;
      items = [];
      itemMetrics = [];

      if (!isPerf) {
        item.style.transition = 'transform 160ms cubic-bezier(0.2, 0, 0, 1)';
      }
      item.style.setProperty('transform', `translate3d(0, ${targetSlotDy}px, 0) scale(1)`, 'important');

      const delayMs = isPerf ? 0 : 160;
      suppressClickScope = container;
      suppressClickUntil = Date.now() + delayMs + 90;

      setTimeout(() => {
        item.classList.remove('is-dragging');
        item.style.removeProperty('transform');
        item.style.transition = '';
        item.style.willChange = '';

        snapItems.forEach(el => {
          el.style.removeProperty('transform');
          el.style.transition = '';
        });

        container.style.userSelect = '';
        container.classList.add('no-enter-anim');

        if (snapRealFrom >= 0 && snapRealTo >= 0 && snapRealFrom !== snapRealTo) {
          if (snapFrom !== -1 && snapTo !== -1 && item.parentElement === container) {
            const currentChildren = Array.from(container.querySelectorAll('.track-row'));
            const targetEl = currentChildren[snapTo];
            if (targetEl) {
              if (snapTo > snapFrom) container.insertBefore(item, targetEl.nextSibling);
              else container.insertBefore(item, targetEl);
            }
          }

          container.querySelectorAll('.track-row').forEach((r, i) => {
            r.dataset.trackIndex = String(snapBase + i);
            const num = r.querySelector('.track-num-text, .track-row-index');
            if (num) num.textContent = String(snapBase + i + 1);
          });

          const cb = container._jeemTrackSortOnReorder;
          if (typeof cb === 'function') {
            const st = typeof window !== 'undefined' ? window.state : null;
            const prevPlaying = st
              ? (st.currentTrack || (Array.isArray(st.queue) && st.queueIndex >= 0 ? st.queue[st.queueIndex] : null))
              : null;
            cb(snapRealFrom, snapRealTo);
            syncPlaybackQueueIndex(st, prevPlaying);
          }

          if (Array.isArray(container._virtualTracks) && scrollEl && typeof scrollEl.dispatchEvent === 'function') {
            try { scrollEl.dispatchEvent(new Event('scroll')); } catch (_) {}
          }
        }

        container._isDraggingReorder = false;
      }, delayMs);
    } else {
      container._isDraggingReorder = false;
      suppressClickUntil = 0;
      suppressClickScope = null;
    }
  }

  container.addEventListener('pointerdown', onPointerDown);
}

const initTrackSort = enableTrackSort;

if (typeof window !== 'undefined') {
  window.enableTrackSort = enableTrackSort;
  window.initTrackSort = initTrackSort;
  window.syncPlaybackQueueIndex = syncPlaybackQueueIndex;
}

if (typeof module !== 'undefined') {
  module.exports = { TRACK_SORT_MODES, sortTracks, backfillAddedAt, enableTrackSort, initTrackSort, syncPlaybackQueueIndex };
}
