import {
  memo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from 'react';
import { isWindowHoverSuppressed, subscribeWindowMove } from '../shared/windowMoveGuard';

export const SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS = 1000;
const MIN_THUMB_PX = 28;
const TRACK_VERTICAL_INSET_PX = 12;
const OVERFLOW_TOLERANCE_PX = 1;
const KEY_ARROW_STEP_PX = 40;
const KEY_PAGE_RATIO = 0.85;
const MODIFIER_KEYS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'CapsLock']);

interface ScrollMetrics {
  top: number;
  height: number;
  content: number;
  track: number;
}

export interface SettingsOverlayScrollbarProps {
  scrollContainerRef: RefObject<HTMLElement | null>;
  scrollContentRef: RefObject<HTMLElement | null>;
  controlsId: string;
  resetKey: string;
  scrollLabel: string;
}

function isEventInsideOpenDialog(target: EventTarget | null): boolean {
  const element = target instanceof Element
    ? target
    : target instanceof Node
      ? target.parentElement
      : null;
  return Boolean(element?.closest('dialog[open]'));
}

function isEventInsideNestedOverlayScroll(target: EventTarget | null, container: HTMLElement): boolean {
  const element = target instanceof Element
    ? target
    : target instanceof Node
      ? target.parentElement
      : null;
  const closest = element?.closest('[data-overlay-scroll-container="true"]');
  return Boolean(closest && closest !== container && container.contains(closest));
}

function computeThumbGeometry(metrics: ScrollMetrics) {
  const max = Math.max(0, metrics.content - metrics.height);
  const track = metrics.track > 0 ? metrics.track : Math.max(0, metrics.height - TRACK_VERTICAL_INSET_PX);
  const thumbSize = Math.min(
    track,
    Math.max(MIN_THUMB_PX, (track * metrics.height) / Math.max(1, metrics.content)),
  );
  const travel = Math.max(0, track - thumbSize);
  const translateY = max > 0 ? (metrics.top / max) * travel : 0;
  return { max, track, thumbSize, travel, translateY };
}

/**
 * macOS-style zero-layout-shift overlay scrollbar for Windows Settings.
 *
 * Cross-platform: Windows WebView2 uses classic layout-taking scrollbars that shrink
 * `.settings-page` width on overflow. Native scrollbars are hidden on Windows via CSS
 * and replaced with this imperative GPU-composited overlay scrollbar:
 * - Hidden on open, tab switch, and content resize (never flashes on mount).
 * - Fades in only when the user scrolls an overflowing page; fades out after 1000ms idle.
 * - Coalesces layout reads & thumb DOM writes into a single rAF (zero React re-renders on scroll).
 */
export const SettingsOverlayScrollbar = memo(function SettingsOverlayScrollbar({
  scrollContainerRef,
  scrollContentRef,
  controlsId,
  resetKey,
  scrollLabel,
}: SettingsOverlayScrollbarProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLSpanElement>(null);
  const resizeObserverRef = useRef<ResizeObserver | null>(null);
  const [hasScrollbar, setHasScrollbar] = useState(false);
  const hasScrollbarRef = useRef(false);
  const visibleRef = useRef(false);
  const pendingShowRef = useRef(false);
  const draggingRef = useRef(false);
  const hoveredRef = useRef(false);
  const focusedRef = useRef(false);
  const idleTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const scrollRafRef = useRef<number | null>(null);
  const dragCleanupRef = useRef<(() => void) | undefined>(undefined);
  const metricsRef = useRef<ScrollMetrics>({ top: 0, height: 0, content: 0, track: 0 });
  const lastDomRef = useRef({ max: -1, now: -1, thumbSize: -1, translateY: -1 });

  function resetLastDom() {
    lastDomRef.current = { max: -1, now: -1, thumbSize: -1, translateY: -1 };
  }

  function clearIdleTimer() {
    if (idleTimerRef.current !== undefined) {
      window.clearTimeout(idleTimerRef.current);
      idleTimerRef.current = undefined;
    }
  }

  function cancelScrollRaf() {
    if (scrollRafRef.current !== null) {
      window.cancelAnimationFrame(scrollRafRef.current);
      scrollRafRef.current = null;
    }
  }

  function isHeldOpen() {
    return draggingRef.current || hoveredRef.current || focusedRef.current;
  }

  function applyVisible(next: boolean) {
    const track = trackRef.current;
    if (visibleRef.current === next && (!track || track.classList.contains('visible') === next)) {
      return;
    }
    visibleRef.current = next;
    if (!track) return;
    track.classList.toggle('visible', next);
    if (!next) {
      hoveredRef.current = false;
      track.removeAttribute('data-hovered');
      if (!draggingRef.current) {
        track.removeAttribute('data-dragging');
      }
    }
  }

  function scheduleHideIfIdle() {
    if (!visibleRef.current || isHeldOpen()) return;
    clearIdleTimer();
    idleTimerRef.current = window.setTimeout(() => {
      idleTimerRef.current = undefined;
      if (!isHeldOpen()) {
        applyVisible(false);
      }
    }, SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS);
  }

  function clearHoverAndScheduleHide() {
    if (!hoveredRef.current && !trackRef.current?.hasAttribute('data-hovered')) return;
    hoveredRef.current = false;
    trackRef.current?.removeAttribute('data-hovered');
    scheduleHideIfIdle();
  }

  function readMetrics(): { next: ScrollMetrics; max: number } | null {
    const container = scrollContainerRef.current;
    if (!container) return null;
    const height = container.clientHeight;
    const content = container.scrollHeight;
    const max = Math.max(0, content - height);
    const track = trackRef.current?.clientHeight || Math.max(0, height - TRACK_VERTICAL_INSET_PX);
    const top = Math.max(0, Math.min(max, container.scrollTop));
    const next: ScrollMetrics = { top, height, content, track };
    metricsRef.current = next;
    return { next, max };
  }

  function syncScrollbarDom(metrics: ScrollMetrics) {
    const { max, thumbSize, translateY } = computeThumbGeometry(metrics);
    const roundedMax = Math.round(max);
    const roundedNow = Math.round(metrics.top);
    const prev = lastDomRef.current;
    if (trackRef.current) {
      if (prev.max !== roundedMax) {
        trackRef.current.setAttribute('aria-valuemax', String(roundedMax));
        prev.max = roundedMax;
      }
      if (prev.now !== roundedNow) {
        trackRef.current.setAttribute('aria-valuenow', String(roundedNow));
        prev.now = roundedNow;
      }
    }
    if (thumbRef.current) {
      if (prev.thumbSize !== thumbSize) {
        thumbRef.current.style.height = `${thumbSize}px`;
        prev.thumbSize = thumbSize;
      }
      if (prev.translateY !== translateY) {
        thumbRef.current.style.transform = `translate3d(0, ${translateY}px, 0)`;
        prev.translateY = translateY;
      }
    }
  }

  function hideImmediately() {
    clearIdleTimer();
    cancelScrollRaf();
    pendingShowRef.current = false;
    draggingRef.current = false;
    hoveredRef.current = false;
    focusedRef.current = false;
    dragCleanupRef.current?.();
    applyVisible(false);
  }

  function measureNow() {
    cancelScrollRaf();
    const result = readMetrics();
    if (!result) return;
    const { next, max } = result;
    const nextHasScrollbar = max > OVERFLOW_TOLERANCE_PX;
    if (nextHasScrollbar !== hasScrollbarRef.current) {
      hasScrollbarRef.current = nextHasScrollbar;
      if (!nextHasScrollbar) {
        hideImmediately();
      }
      setHasScrollbar(nextHasScrollbar);
    }
    if (nextHasScrollbar) {
      syncScrollbarDom(next);
    }
  }

  function scheduleMeasure() {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = window.requestAnimationFrame(() => {
      scrollRafRef.current = null;
      const result = readMetrics();
      if (!result) return;
      const { next, max } = result;
      const nextHasScrollbar = max > OVERFLOW_TOLERANCE_PX;
      if (nextHasScrollbar !== hasScrollbarRef.current) {
        hasScrollbarRef.current = nextHasScrollbar;
        if (!nextHasScrollbar) {
          hideImmediately();
        }
        setHasScrollbar(nextHasScrollbar);
      }
      if (nextHasScrollbar) {
        syncScrollbarDom(next);
      }
    });
  }

  function scheduleThumbSync() {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = window.requestAnimationFrame(() => {
      scrollRafRef.current = null;
      syncScrollbarDom(metricsRef.current);
    });
  }

  function showScrollbar() {
    clearIdleTimer();
    const container = scrollContainerRef.current;
    if (!container || container.hasAttribute('data-resizing')) return;
    if (!hasScrollbarRef.current) {
      const result = readMetrics();
      if (!result || result.max <= OVERFLOW_TOLERANCE_PX) return;
      pendingShowRef.current = true;
      hasScrollbarRef.current = true;
      setHasScrollbar(true);
      return;
    }
    if (!trackRef.current) {
      pendingShowRef.current = true;
      return;
    }
    applyVisible(true);
    scheduleHideIfIdle();
  }

  function revealOnUserScroll(scheduleLayoutMeasure: boolean) {
    const container = scrollContainerRef.current;
    if (!container || container.hasAttribute('data-resizing')) return;
    if (!hasScrollbarRef.current) {
      if (container.scrollHeight - container.clientHeight <= OVERFLOW_TOLERANCE_PX) return;
      showScrollbar();
      return;
    }
    showScrollbar();
    if (scheduleLayoutMeasure) {
      scheduleMeasure();
    }
  }

  const actionsRef = useRef({
    measureNow,
    scheduleMeasure,
    showScrollbar,
    revealOnUserScroll,
    hideImmediately,
    clearHoverAndScheduleHide,
    readMetrics,
    syncScrollbarDom,
  });
  actionsRef.current = {
    measureNow,
    scheduleMeasure,
    showScrollbar,
    revealOnUserScroll,
    hideImmediately,
    clearHoverAndScheduleHide,
    readMetrics,
    syncScrollbarDom,
  };

  function applyScrollTop(top: number, live: ScrollMetrics, syncImmediate: boolean) {
    const container = scrollContainerRef.current;
    if (!container) return;
    const liveMax = Math.max(0, live.content - live.height);
    const clamped = Math.max(0, Math.min(liveMax, top));
    container.scrollTop = clamped;
    metricsRef.current = { ...live, top: clamped };
    if (syncImmediate) {
      cancelScrollRaf();
      syncScrollbarDom(metricsRef.current);
    } else {
      scheduleThumbSync();
    }
  }

  useEffect(() => () => {
    clearIdleTimer();
    cancelScrollRaf();
    dragCleanupRef.current?.();
  }, []);

  useLayoutEffect(() => {
    actionsRef.current.hideImmediately();
    resetLastDom();
    const container = scrollContainerRef.current;
    const content = scrollContentRef.current;
    if (!container) return;

    const prevOverlayAttr = container.getAttribute('data-overlay-scroll-container');
    container.setAttribute('data-overlay-scroll-container', 'true');

    actionsRef.current.measureNow();

    const onScroll = () => {
      if (container.hasAttribute('data-resizing')) {
        actionsRef.current.scheduleMeasure();
        return;
      }
      actionsRef.current.revealOnUserScroll(true);
    };

    const onWheel = (event: WheelEvent) => {
      if (container.hasAttribute('data-resizing')) return;
      if (event.ctrlKey || event.defaultPrevented) return;
      if (isEventInsideOpenDialog(event.target)) return;
      if (isEventInsideNestedOverlayScroll(event.target, container)) return;
      if (Math.abs(event.deltaY) < 0.5) return;
      actionsRef.current.revealOnUserScroll(false);
    };

    const onTouchMove = (event: TouchEvent) => {
      if (container.hasAttribute('data-resizing')) return;
      if (isEventInsideOpenDialog(event.target)) return;
      if (isEventInsideNestedOverlayScroll(event.target, container)) return;
      actionsRef.current.revealOnUserScroll(false);
    };

    const onHoverDismiss = () => {
      actionsRef.current.clearHoverAndScheduleHide();
    };

    const onVisibilityChange = () => {
      if (document.hidden) actionsRef.current.clearHoverAndScheduleHide();
    };

    const onKeyDownCapture = (event: KeyboardEvent) => {
      if (!MODIFIER_KEYS.has(event.key)) {
        actionsRef.current.clearHoverAndScheduleHide();
      }
    };

    const onPointerDownCapture = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && trackRef.current?.contains(target)) return;
      actionsRef.current.clearHoverAndScheduleHide();
    };

    const unsubscribeMove = subscribeWindowMove((moving) => {
      if (moving) actionsRef.current.clearHoverAndScheduleHide();
    });

    container.addEventListener('scroll', onScroll, { passive: true });
    container.addEventListener('wheel', onWheel, { passive: true });
    container.addEventListener('touchmove', onTouchMove, { passive: true });
    window.addEventListener('blur', onHoverDismiss);
    window.addEventListener('nami:hover-reset', onHoverDismiss);
    window.addEventListener('keydown', onKeyDownCapture, true);
    document.addEventListener('visibilitychange', onVisibilityChange);
    document.addEventListener('pointerdown', onPointerDownCapture, true);

    const observer = typeof ResizeObserver === 'function'
      ? new ResizeObserver(() => {
        actionsRef.current.measureNow();
      })
      : null;
    resizeObserverRef.current = observer;
    observer?.observe(container);
    if (content) observer?.observe(content);

    return () => {
      cancelScrollRaf();
      unsubscribeMove();
      if (prevOverlayAttr === null) {
        container.removeAttribute('data-overlay-scroll-container');
      } else {
        container.setAttribute('data-overlay-scroll-container', prevOverlayAttr);
      }
      container.removeEventListener('scroll', onScroll);
      container.removeEventListener('wheel', onWheel);
      container.removeEventListener('touchmove', onTouchMove);
      window.removeEventListener('blur', onHoverDismiss);
      window.removeEventListener('nami:hover-reset', onHoverDismiss);
      window.removeEventListener('keydown', onKeyDownCapture, true);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      document.removeEventListener('pointerdown', onPointerDownCapture, true);
      observer?.disconnect();
      if (resizeObserverRef.current === observer) {
        resizeObserverRef.current = null;
      }
    };
  }, [resetKey, scrollContainerRef, scrollContentRef]);

  useLayoutEffect(() => {
    resetLastDom();
    if (!hasScrollbar) return;
    const track = trackRef.current;
    const observer = resizeObserverRef.current;
    if (track && observer) {
      observer.observe(track);
    }
    const result = actionsRef.current.readMetrics();
    if (result) {
      actionsRef.current.syncScrollbarDom(result.next);
    }
    if (pendingShowRef.current) {
      pendingShowRef.current = false;
      actionsRef.current.showScrollbar();
    }
    return () => {
      if (track && observer) {
        observer.unobserve(track);
      }
    };
  }, [hasScrollbar]);

  function handlePointerHover(event: ReactPointerEvent<HTMLDivElement>) {
    if (!visibleRef.current || draggingRef.current) return;
    if (event.pointerType === 'touch' || event.buttons !== 0) return;
    if (isWindowHoverSuppressed(event.nativeEvent) || document.documentElement.dataset.hoverInactive === 'true') {
      return;
    }
    if (hoveredRef.current) return;
    hoveredRef.current = true;
    trackRef.current?.setAttribute('data-hovered', 'true');
    showScrollbar();
  }

  function handleKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) {
      return;
    }
    const live = readMetrics()?.next ?? metricsRef.current;
    const liveMax = Math.max(0, live.content - live.height);
    if (liveMax <= OVERFLOW_TOLERANCE_PX) return;
    let targetTop: number | null = null;
    if (event.key === 'ArrowDown') targetTop = live.top + KEY_ARROW_STEP_PX;
    else if (event.key === 'ArrowUp') targetTop = live.top - KEY_ARROW_STEP_PX;
    else if (event.key === 'PageDown') targetTop = live.top + Math.max(KEY_ARROW_STEP_PX, Math.round(live.height * KEY_PAGE_RATIO));
    else if (event.key === 'PageUp') targetTop = live.top - Math.max(KEY_ARROW_STEP_PX, Math.round(live.height * KEY_PAGE_RATIO));
    if (targetTop === null) return;
    event.preventDefault();
    event.stopPropagation();
    showScrollbar();
    applyScrollTop(targetTop, live, true);
  }

  function handlePointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0 || !visibleRef.current || draggingRef.current) return;
    event.preventDefault();
    const track = event.currentTarget;
    const trackRect = track.getBoundingClientRect();
    const live = readMetrics()?.next ?? metricsRef.current;
    const { max: liveMax, thumbSize: liveThumb, travel: liveTravel } = computeThumbGeometry(live);
    if (liveMax <= OVERFLOW_TOLERANCE_PX) return;

    dragCleanupRef.current?.();
    draggingRef.current = true;
    track.setAttribute('data-dragging', 'true');
    showScrollbar();
    try {
      track.setPointerCapture?.(event.pointerId);
    } catch {
      // Ignore synthetic events without an active pointer capture target.
    }

    const startY = event.clientY;
    const onThumb = event.target === thumbRef.current;
    const startTop = onThumb
      ? live.top
      : Math.max(
        0,
        Math.min(
          liveMax,
          ((event.clientY - trackRect.top - liveThumb / 2) / Math.max(1, liveTravel)) * liveMax,
        ),
      );
    if (!onThumb) {
      applyScrollTop(startTop, live, true);
    }

    let ended = false;
    const onMove = (next: PointerEvent) => {
      if (next.pointerId !== event.pointerId) return;
      const current = metricsRef.current;
      const { max: currentMax, travel: currentTravel } = computeThumbGeometry(current);
      applyScrollTop(
        startTop + ((next.clientY - startY) / Math.max(1, currentTravel)) * currentMax,
        current,
        false,
      );
    };
    const cleanup = () => {
      track.removeEventListener('pointermove', onMove);
      track.removeEventListener('pointerup', onEnd);
      track.removeEventListener('pointercancel', onEnd);
      track.removeEventListener('lostpointercapture', onEnd);
      try {
        if (track.hasPointerCapture?.(event.pointerId)) {
          track.releasePointerCapture?.(event.pointerId);
        }
      } catch {
        // Ignore if capture was already released.
      }
      if (dragCleanupRef.current === cleanup) {
        dragCleanupRef.current = undefined;
      }
    };
    const onEnd = (endEvent: Event) => {
      if (ended) return;
      const endPointerId = 'pointerId' in endEvent ? (endEvent as PointerEvent).pointerId : undefined;
      if (typeof endPointerId === 'number' && endPointerId !== event.pointerId) return;
      ended = true;
      let outsideTrack = false;
      const endClientX = 'clientX' in endEvent ? (endEvent as MouseEvent).clientX : undefined;
      const endClientY = 'clientY' in endEvent ? (endEvent as MouseEvent).clientY : undefined;
      if (typeof endClientX === 'number' && typeof endClientY === 'number') {
        const rect = track.getBoundingClientRect();
        outsideTrack = rect.width > 0
          && (
            endClientX < rect.left
            || endClientX > rect.right
            || endClientY < rect.top
            || endClientY > rect.bottom
          );
      }
      draggingRef.current = false;
      track.removeAttribute('data-dragging');
      if (outsideTrack) {
        hoveredRef.current = false;
        track.removeAttribute('data-hovered');
      }
      cleanup();
      scheduleHideIfIdle();
    };
    track.addEventListener('pointermove', onMove);
    track.addEventListener('pointerup', onEnd);
    track.addEventListener('pointercancel', onEnd);
    track.addEventListener('lostpointercapture', onEnd);
    dragCleanupRef.current = cleanup;
  }

  if (!hasScrollbar) return null;

  const { max, thumbSize, translateY } = computeThumbGeometry(metricsRef.current);

  return (
    <div
      ref={trackRef}
      className="settings-overlay-scrollbar"
      role="scrollbar"
      aria-label={scrollLabel}
      aria-controls={controlsId}
      aria-orientation="vertical"
      aria-valuemin={0}
      aria-valuemax={Math.round(max)}
      aria-valuenow={Math.round(metricsRef.current.top)}
      tabIndex={-1}
      onPointerEnter={handlePointerHover}
      onPointerMove={handlePointerHover}
      onPointerLeave={clearHoverAndScheduleHide}
      onFocus={() => {
        focusedRef.current = true;
        showScrollbar();
      }}
      onBlur={() => {
        focusedRef.current = false;
        scheduleHideIfIdle();
      }}
      onKeyDown={handleKeyDown}
      onPointerDown={handlePointerDown}
    >
      <span
        ref={thumbRef}
        className="settings-overlay-scrollbar-thumb"
        style={{ height: thumbSize, transform: `translate3d(0, ${translateY}px, 0)` }}
      />
    </div>
  );
});
