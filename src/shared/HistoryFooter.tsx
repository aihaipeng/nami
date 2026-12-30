import { Fragment, memo, useEffect, useEffectEvent, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from 'react';
import { Settings } from 'lucide-react';
import type { ViewProps } from '../App';
import { bookmarkColorVar, type BookmarkGroup } from './bookmarks';
import { clipboardClearHistoryBinding, clipboardPanelShortcuts, clipboardShortcutAvailable, clipboardShortcutLabels, isClipboardCopyBindingTaken, sharedRecordActions, type ClipboardRecordAction } from './clipboardShortcuts';
import { hasGlobalShortcuts, translationShortcutEnabled } from './contracts';
import { ariaKeyShortcuts, editsText, globalTranslationActions, keycapLabels, matchesBinding, recordWindowActions, sameBinding, shortcutTitles, type ShortcutAction } from './shortcuts';
import type { ClipboardKind } from '../clipboard/useClipboard';
import { HistoryIcon } from '../translation/HistoryIcon';
import { FilterCategoryIcon } from './RecordToolbar';
import type { MessageKey } from './i18n';
import { ActionTooltipHost } from './ActionTooltip';
import { createOutsideInteractionSwallower, isEditableOutsideTarget } from './FloatingPanel';
import { suppressHover } from './windowMoveGuard';

export { createOutsideInteractionSwallower };

const SHORTCUTS_CLOSE_MS = 120;
const RECORD_SHORTCUT_ORDER: readonly ClipboardRecordAction[] = ['pastePlain', 'translate', 'openTarget', 'pin', 'favorite', 'note', 'delete'];
const KIND_FILTER_LABELS: Record<ClipboardKind, MessageKey> = {
  text: 'text',
  image: 'clipboardImages',
  files: 'clipboardFiles',
  link: 'clipboardLinks',
  email: 'clipboardEmails',
  color: 'clipboardColors',
};

function orderIndex<T>(order: readonly T[], item: T) {
  const index = order.indexOf(item);
  return index === -1 ? order.length : index;
}

export interface ShortcutEntry {
  key: string;
  label: string;
  chords: readonly (readonly string[])[];
}

export interface ShortcutGroup {
  id: string;
  title: string;
  items: readonly ShortcutEntry[];
}

function ShortcutKeycaps({ chords, primaryModifier = 'meta' }: { chords: readonly (readonly string[])[]; primaryModifier?: 'meta' | 'control' }) {
  return <span className="history-shortcut-keys">
    {chords.map((keys, groupIndex) => <Fragment key={`${groupIndex}-${keys.join('+')}`}>
      {groupIndex > 0 && <span className="history-shortcut-sep" aria-hidden="true"> / </span>}
      {keys.map((key, keyIndex) => {
        const displayKey = primaryModifier === 'control' && key === '⌘' ? 'Ctrl' : key;
        return <Fragment key={`${keyIndex}-${key}`}>
          {keyIndex > 0 && ' '}
          <kbd className="history-shortcut-keycap" data-single={[...displayKey].length === 1 ? 'true' : undefined}>{displayKey}</kbd>
        </Fragment>;
      })}
    </Fragment>)}
  </span>;
}

function prefersReducedMotion() {
  return typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

export function ShortcutsPopover({ id, panelRef, label, scrollLabel, headerKeys, closing, groups, primaryModifier = 'meta' }: {
  id?: string; panelRef: RefObject<HTMLDivElement | null>; label: string; scrollLabel: string; headerKeys?: readonly string[] | null; closing: boolean; groups: readonly ShortcutGroup[]; primaryModifier?: 'meta' | 'control';
}) {
  const scrollId = useId();
  const scrollRef = useRef<HTMLElement>(null);
  const trackRef = useRef<HTMLSpanElement>(null);
  const thumbRef = useRef<HTMLSpanElement>(null);
  const [scrollbarVisible, setScrollbarVisible] = useState(false);
  const [hasScrollbar, setHasScrollbar] = useState(false);
  const hasScrollbarRef = useRef(false);
  const metricsRef = useRef({ top: 0, height: 0, content: 0, track: 0 });
  const scrollRafRef = useRef<number | null>(null);
  const lastScrollbarDomRef = useRef({ max: -1, now: -1, thumbSize: -1, translateY: -1 });
  const idle = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const dragging = useRef(false);
  const focused = useRef(false);
  const hovered = useRef(false);
  const revealedOnOpen = useRef(false);
  const dragCleanup = useRef<(() => void) | undefined>(undefined);

  function showScrollbar() {
    window.clearTimeout(idle.current);
    setScrollbarVisible(true);
    idle.current = window.setTimeout(() => {
      if (!dragging.current && !focused.current && !hovered.current) setScrollbarVisible(false);
    }, 1000);
  }

  function syncScrollbarDom(metrics: { top: number; height: number; content: number; track: number }) {
    const max = Math.max(0, metrics.content - metrics.height);
    const thumbSize = Math.min(metrics.track, Math.max(24, metrics.track * metrics.height / Math.max(1, metrics.content)));
    const travelRange = Math.max(0, metrics.track - thumbSize);
    const roundedMax = Math.round(max);
    const roundedNow = Math.round(metrics.top);
    const translateY = max ? metrics.top / max * travelRange : 0;
    const prev = lastScrollbarDomRef.current;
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
        thumbRef.current.style.transform = `translateY(${translateY}px)`;
        prev.translateY = translateY;
      }
    }
  }

  function readMetrics() {
    const element = scrollRef.current;
    if (!element) return null;
    const height = element.clientHeight;
    const content = element.scrollHeight;
    const maximum = Math.max(0, content - height);
    const track = trackRef.current?.clientHeight || Math.max(0, height - 16);
    const next = { top: Math.max(0, Math.min(maximum, element.scrollTop)), height, content, track };
    metricsRef.current = next;
    return { next, maximum };
  }

  function measure(immediate = true) {
    const result = readMetrics();
    if (!result) return;
    const { next, maximum } = result;
    const nextHasScrollbar = maximum > 0;
    if (nextHasScrollbar !== hasScrollbarRef.current) {
      hasScrollbarRef.current = nextHasScrollbar;
      setHasScrollbar(nextHasScrollbar);
    }
    if (nextHasScrollbar && !revealedOnOpen.current) {
      revealedOnOpen.current = true;
      showScrollbar();
    }
    if (immediate) {
      if (scrollRafRef.current !== null) {
        cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
      syncScrollbarDom(next);
      return;
    }
    if (scrollRafRef.current === null) {
      scrollRafRef.current = requestAnimationFrame(() => {
        scrollRafRef.current = null;
        syncScrollbarDom(metricsRef.current);
      });
    }
  }
  const measureRef = useRef(measure);
  measureRef.current = measure;

  useEffect(() => () => {
    window.clearTimeout(idle.current);
    if (scrollRafRef.current !== null) {
      cancelAnimationFrame(scrollRafRef.current);
      scrollRafRef.current = null;
    }
    dragCleanup.current?.();
  }, []);
  useLayoutEffect(() => { measureRef.current(true); }, [groups]);
  useLayoutEffect(() => {
    if (!hasScrollbar) {
      lastScrollbarDomRef.current = { max: -1, now: -1, thumbSize: -1, translateY: -1 };
      return;
    }
    lastScrollbarDomRef.current = { max: -1, now: -1, thumbSize: -1, translateY: -1 };
    const result = readMetrics();
    if (result) syncScrollbarDom(result.next);
  }, [hasScrollbar]);
  useLayoutEffect(() => {
    const observer = new ResizeObserver(() => measureRef.current(true));
    if (scrollRef.current) observer.observe(scrollRef.current);
    if (trackRef.current) observer.observe(trackRef.current);
    return () => observer.disconnect();
  }, [hasScrollbar]);

  const metrics = metricsRef.current;
  const maximum = Math.max(0, metrics.content - metrics.height);
  const thumb = Math.min(metrics.track, Math.max(24, metrics.track * metrics.height / Math.max(1, metrics.content)));
  const travel = Math.max(0, metrics.track - thumb);
  function move(top: number) {
    const live = metricsRef.current;
    const liveMax = Math.max(0, live.content - live.height);
    const clamped = Math.max(0, Math.min(liveMax, top));
    scrollRef.current?.scrollTo({ top: clamped });
    measure(true);
  }

  function handleScrollKeyDown(event: React.KeyboardEvent<HTMLElement>) {
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return;
    const live = readMetrics()?.next ?? metricsRef.current;
    const liveMax = Math.max(0, live.content - live.height);
    if (liveMax <= 0) return;
    const delta = event.key === 'ArrowDown' ? 40 : event.key === 'ArrowUp' ? -40 : event.key === 'PageDown' ? live.height : event.key === 'PageUp' ? -live.height : 0;
    if (delta) {
      showScrollbar();
      event.preventDefault();
      event.stopPropagation();
      move(live.top + delta);
    }
  }

  return <div
    id={id}
    ref={panelRef}
    className="history-shortcuts-panel floating-panel"
    role={closing ? undefined : 'dialog'}
    aria-label={closing ? undefined : label}
    aria-hidden={closing || undefined}
    inert={closing || undefined}
    tabIndex={closing ? undefined : -1}
    data-closing={closing ? 'true' : undefined}
    onKeyDown={closing ? undefined : handleScrollKeyDown}
  >
    <header className="history-shortcuts-header">
      <strong className="bookmark-dialog-title">
        <span className="bookmark-dialog-title-icon" data-symbol="keyboard" aria-hidden="true">
          <HistoryIcon name="keyboard" />
        </span>
        <span>{label}</span>
      </strong>
      {headerKeys && headerKeys.length > 0 && <ShortcutKeycaps chords={[headerKeys]} primaryModifier={primaryModifier} />}
    </header>
    <section className="history-shortcuts-body">
      <section
        ref={scrollRef}
        id={scrollId}
        className="history-shortcuts-scroll"
        data-scrollable={hasScrollbar}
        onScroll={() => { measure(false); showScrollbar(); }}
        onWheel={showScrollbar}
        onTouchMove={showScrollbar}
      >
        {groups.map((group) => <section key={group.id} className="history-shortcuts-group" aria-label={group.title}>
          {group.items.map((item) => <div key={item.key} className="history-shortcuts-row">
            <span className="history-shortcut-label">{item.label}</span>
            <ShortcutKeycaps chords={item.chords} primaryModifier={primaryModifier} />
          </div>)}
        </section>)}
      </section>
      {hasScrollbar && <span
        ref={trackRef}
        className={`history-scrollbar${scrollbarVisible ? ' visible' : ''}`}
        role="scrollbar"
        aria-label={scrollLabel}
        aria-controls={scrollId}
        aria-orientation="vertical"
        aria-valuemin={0}
        aria-valuemax={Math.round(maximum)}
        aria-valuenow={Math.round(metrics.top)}
        tabIndex={0}
        onPointerEnter={() => { hovered.current = true; showScrollbar(); }}
        onPointerMove={showScrollbar}
        onPointerLeave={() => { hovered.current = false; showScrollbar(); }}
        onFocus={() => { focused.current = true; showScrollbar(); }}
        onBlur={() => { focused.current = false; showScrollbar(); }}
        onKeyDown={handleScrollKeyDown}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          event.preventDefault();
          dragging.current = true; showScrollbar();
          const live = metricsRef.current;
          const liveMax = Math.max(0, live.content - live.height);
          const liveThumb = Math.min(live.track, Math.max(24, live.track * live.height / Math.max(1, live.content)));
          const liveTravel = Math.max(0, live.track - liveThumb);
          const track = event.currentTarget;
          track.setPointerCapture(event.pointerId);
          const startY = event.clientY;
          const onThumb = (event.target as HTMLElement).classList.contains('history-scrollbar-thumb');
          const startTop = onThumb ? live.top : Math.max(0, Math.min(liveMax, (event.clientY - track.getBoundingClientRect().top - liveThumb / 2) / Math.max(1, liveTravel) * liveMax));
          move(startTop);
          const drag = (next: PointerEvent) => { if (next.pointerId === event.pointerId) { showScrollbar(); move(startTop + (next.clientY - startY) / Math.max(1, liveTravel) * liveMax); } };
          const cleanup = () => { track.removeEventListener('pointermove', drag); track.removeEventListener('lostpointercapture', end); dragCleanup.current = undefined; };
          const end = () => { dragging.current = false; showScrollbar(); cleanup(); };
          track.addEventListener('pointermove', drag);
          track.addEventListener('lostpointercapture', end);
          dragCleanup.current = cleanup;
        }}
      >
        <span ref={thumbRef} className="history-scrollbar-thumb" style={{ height: thumb, transform: `translateY(${maximum ? metrics.top / maximum * travel : 0}px)` }} />
      </span>}
    </section>
  </div>;
}

export const HistoryFooter = memo(function HistoryFooter({ t, snapshot, command, native, active, search, total, totalPending = false, clipboard = false, favoritesOnly = false, bookmarkGroup = null, onFavorites, kind = null, onShortcutsOpen, onShortcutsOpenChange, onClearHistory, clearHistoryDisabled = false, resetSignal, primaryModifier }: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & {
  active: boolean; search: RefObject<HTMLInputElement | null>; total: number; totalPending?: boolean; clipboard?: boolean; favoritesOnly?: boolean; bookmarkGroup?: BookmarkGroup | null; onFavorites?: () => void;
  kind?: ClipboardKind | null; onShortcutsOpen?: () => void; onShortcutsOpenChange?: (open: boolean) => void; onClearHistory?: () => void; clearHistoryDisabled?: boolean; resetSignal?: number; primaryModifier?: 'meta' | 'control';
}) {
  const [panelState, setPanelState] = useState<'closed' | 'open' | 'closing'>('closed');
  const panelStateRef = useRef(panelState);
  panelStateRef.current = panelState;
  const open = panelState === 'open';
  const closing = panelState === 'closing';
  const mounted = panelState !== 'closed';
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [announcement, setAnnouncement] = useState('');
  const footer = useRef<HTMLElement>(null);
  const popover = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const shortcutsDialogId = useId();
  const previousFocus = useRef<HTMLElement | null>(null);
  const previousFilter = useRef<{ favoritesOnly: boolean; bookmarkId: string | null; kind: ClipboardKind | null } | null>(null);
  const filterAnnounce = useRef(false);
  const outsideSwallower = useRef<ReturnType<typeof createOutsideInteractionSwallower> | null>(null);
  if (!outsideSwallower.current) outsideSwallower.current = createOutsideInteractionSwallower();
  const recordCountText = total === 1 ? t('recordCountOne') : t('recordCountMany').replace('{count}', total.toLocaleString('en'));
  function clearOutsideSwallow() {
    outsideSwallower.current?.clear();
  }
  function swallowOutsideInteraction(originTarget?: EventTarget | null) {
    outsideSwallower.current?.swallow(originTarget, footer.current?.closest('.app-surface') ?? footer.current);
  }
  function openPopover() {
    onShortcutsOpen?.();
    suppressHover();
    clearOutsideSwallow();
    window.clearTimeout(closeTimer.current);
    closeTimer.current = undefined;
    panelStateRef.current = 'open';
    setPanelState('open');
  }
  function closePopover(immediate = false) {
    const wasOpen = panelStateRef.current !== 'closed';
    window.clearTimeout(closeTimer.current);
    closeTimer.current = undefined;
    if (wasOpen) suppressHover();
    if (immediate || !wasOpen || prefersReducedMotion()) {
      panelStateRef.current = 'closed';
      setPanelState('closed');
      return;
    }
    panelStateRef.current = 'closing';
    setPanelState('closing');
    closeTimer.current = window.setTimeout(() => {
      closeTimer.current = undefined;
      panelStateRef.current = 'closed';
      setPanelState('closed');
    }, SHORTCUTS_CLOSE_MS);
  }
  useEffect(() => () => { window.clearTimeout(closeTimer.current); clearOutsideSwallow(); }, []);
  useEffect(() => {
    if (!active) {
      if (panelStateRef.current !== 'closed') {
        previousFocus.current = null;
        closePopover(true);
      }
    }
  }, [active]);
  useLayoutEffect(() => {
    if (open && !closing) {
      popover.current?.focus({ preventScroll: true });
    }
  }, [open, closing]);
  const onShortcutsOpenChangeRef = useRef(onShortcutsOpenChange);
  onShortcutsOpenChangeRef.current = onShortcutsOpenChange;
  useLayoutEffect(() => {
    onShortcutsOpenChangeRef.current?.(open);
  }, [open]);
  useEffect(() => () => {
    onShortcutsOpenChangeRef.current?.(false);
  }, []);
  function restorePreviousFocus() {
    const prev = previousFocus.current;
    previousFocus.current = null;
    if (prev && prev.isConnected && !prev.closest('[inert], [hidden]')) {
      prev.focus({ preventScroll: true });
    } else {
      button.current?.focus({ preventScroll: true });
    }
  }
  const lastResetSignal = useRef(resetSignal);
  useEffect(() => {
    if (lastResetSignal.current === resetSignal) return;
    lastResetSignal.current = resetSignal;
    clearOutsideSwallow();
    previousFocus.current = null;
    previousFilter.current = { favoritesOnly, bookmarkId: bookmarkGroup?.id ?? null, kind };
    filterAnnounce.current = false;
    setAnnouncement('');
    closePopover(true);
  }, [resetSignal]);
  useEffect(() => {
    const previous = previousFilter.current;
    const bookmarkId = bookmarkGroup?.id ?? null;
    previousFilter.current = { favoritesOnly, bookmarkId, kind };
    if (!active) { filterAnnounce.current = false; setAnnouncement(''); return; }
    if (previous && (previous.favoritesOnly !== favoritesOnly || previous.bookmarkId !== bookmarkId || previous.kind !== kind)) filterAnnounce.current = true;
    if (!filterAnnounce.current || totalPending) return;
    const filterLabel = bookmarkGroup
      ? bookmarkGroup.name
      : t(favoritesOnly
        ? 'clipboardCleanupFavorites'
        : (kind ? KIND_FILTER_LABELS[kind] : 'clipboardAllRecords'));
    setAnnouncement(`${filterLabel}, ${recordCountText}`);
  }, [active, favoritesOnly, bookmarkGroup, kind, recordCountText, totalPending, t]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (popover.current?.contains(target) || button.current?.contains(target))) return;
      if (event.button !== 2 && !isEditableOutsideTarget(event.target)) {
        event.preventDefault();
        event.stopPropagation();
        swallowOutsideInteraction(event.target);
      }
      previousFocus.current = null;
      closePopover();
    };
    const escape = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Tab') {
        event.preventDefault();
        event.stopPropagation();
        closePopover();
        if (previousFocus.current) restorePreviousFocus();
        else button.current?.focus({ preventScroll: true });
        return;
      }
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      closePopover();
      if (previousFocus.current) restorePreviousFocus();
      else if (event.target instanceof Node && footer.current?.contains(event.target)) button.current?.focus();
    };
    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('keydown', escape, true);
    return () => { document.removeEventListener('pointerdown', outside, true); window.removeEventListener('keydown', escape, true); };
  }, [open]);
  useEffect(() => {
    if (!mounted) return;
    const dismiss = () => { previousFocus.current = null; closePopover(true); };
    window.addEventListener('blur', dismiss);
    window.addEventListener('resize', dismiss);
    window.addEventListener('nami:window-moved', dismiss);
    return () => { window.removeEventListener('blur', dismiss); window.removeEventListener('resize', dismiss); window.removeEventListener('nami:window-moved', dismiss); };
  }, [mounted]);
  const { capabilities, translationPreferences: preferences, window: state } = snapshot;
  const { panelShortcuts, localShortcuts, shortcuts, contextualShortcuts } = useMemo(() => {
    const allPanelShortcuts = clipboardPanelShortcuts(snapshot);
    const local = allPanelShortcuts.filter(({ action, enabled, globalConflict, binding }) =>
      binding && enabled && !globalConflict
      && (clipboard || sharedRecordActions.some((shared) => shared === action)) && clipboardShortcutAvailable(snapshot, native, action));
    const windowShortcuts = recordWindowActions.flatMap((action) => {
      const binding = preferences.shortcuts[action];
      // Older clipboard bindings could overlap the translation window's pin shortcut.
      return binding && translationShortcutEnabled(preferences, action) && !local.some((item) => item.binding && sameBinding(item.binding, binding))
        ? [{ action, binding }] : [];
    });
    const canGlobalShortcuts = hasGlobalShortcuts(capabilities);
    const contextual = clipboard
      ? snapshot.clipboardShortcutEnabled && snapshot.clipboardBinding && canGlobalShortcuts && native && !snapshot.storageError
        ? [{ label: 'clipboardOpenHistory' as const, binding: snapshot.clipboardBinding }] : []
      : (canGlobalShortcuts ? globalTranslationActions : []).flatMap((action) => {
        if (action === 'screenshotTranslation' && !capabilities.screenshotTranslation) return [];
        const binding = preferences.shortcuts[action];
        return binding && translationShortcutEnabled(preferences, action)
          ? [{ label: shortcutTitles[action], binding }] : [];
      });
    return { panelShortcuts: allPanelShortcuts, localShortcuts: local, shortcuts: windowShortcuts, contextualShortcuts: contextual };
  }, [snapshot, native, clipboard, preferences, capabilities]);
  const keyLabels = (binding: Parameters<typeof keycapLabels>[0]) => keycapLabels(binding, capabilities.platform === 'macos', t);
  // Registered once per activation. Holding Command re-renders the panel during the same key dispatch, and a
  // listener removed mid-dispatch never runs for that key in WebKit.
  const keydown = useEffectEvent((event: KeyboardEvent) => {
    if (snapshot.shortcutsDisabled || event.defaultPrevented || event.isComposing || event.keyCode === 229 || event.key === 'Dead' || editsText(event)) return;
    const target = event.target;
    if (target instanceof HTMLElement && target !== document.body && !footer.current?.parentElement?.contains(target)) return;
    const shortcut = shortcuts.find(({ action, binding }) => action !== 'openSettings' && matchesBinding(binding, event));
    if (!shortcut) return;
    event.preventDefault();
    if (event.repeat) return;
    if (shortcut.action === 'pin') void command('window_pin', { region: 'clipboard', pinned: !state.clipboardPinned });
    else if (shortcut.action === 'focusSearch') {
      previousFocus.current = null;
      onShortcutsOpen?.();
      closePopover(true);
      search.current?.focus({ preventScroll: true });
      search.current?.select();
    }
    else {
      if (open) {
        closePopover();
        restorePreviousFocus();
      } else {
        const activeEl = document.activeElement instanceof HTMLElement && document.activeElement !== button.current ? document.activeElement : null;
        previousFocus.current = activeEl;
        openPopover();
      }
    }
  });
  useEffect(() => {
    if (!active) return;
    window.addEventListener('keydown', keydown, true);
    return () => window.removeEventListener('keydown', keydown, true);
  }, [active]);

  const resolvedPrimaryModifier = primaryModifier ?? capabilities.primaryModifier ?? 'meta';
  const primaryModSymbol = resolvedPrimaryModifier === 'meta' ? '⌘' : 'Ctrl';
  // Cross-platform: macOS displays ⌥ while Windows displays Alt for Option/Alt+Arrow detail paging.
  const altModSymbol = capabilities.platform === 'macos' ? '⌥' : 'Alt';
  const showShortcutsAria = !snapshot.shortcutsDisabled && translationShortcutEnabled(preferences, 'showShortcuts')
    ? ariaKeyShortcuts(preferences.shortcuts.showShortcuts, resolvedPrimaryModifier)
    : undefined;
  const clearShortcutAria = !snapshot.shortcutsDisabled
    ? (resolvedPrimaryModifier === 'control' ? 'Control+Alt+Backspace' : 'Alt+Meta+Backspace')
    : undefined;
  const openSettingsAria = !snapshot.shortcutsDisabled && translationShortcutEnabled(preferences, 'openSettings')
    ? ariaKeyShortcuts(preferences.shortcuts.openSettings, resolvedPrimaryModifier)
    : undefined;
  const popoverData = (() => {
    if (!mounted) return null;
    const windowEntry = (action: ShortcutAction): ShortcutEntry[] => {
      const entry = shortcuts.find((item) => item.action === action);
      const titleKey = clipboard && action === 'focusSearch' ? 'focusClipboardSearch' : shortcutTitles[action];
      return entry ? [{ key: action, label: t(titleKey), chords: [keyLabels(entry.binding)] }] : [];
    };
    const contextualEntries: ShortcutEntry[] = contextualShortcuts.map(({ label, binding }) => ({ key: label, label: t(label), chords: [keyLabels(binding)] }));
    const hideEntry: ShortcutEntry = { key: 'hide', label: t('hideWindow'), chords: [['Esc']] };
    const navigateEntry: ShortcutEntry = { key: 'navigate', label: t('switchItem'), chords: [['↑', '↓']] };
    const pasteEntry: ShortcutEntry[] = clipboard && native && !snapshot.storageError && capabilities.autoPaste
      ? [{ key: 'activate', label: t('clipboardMenuPaste'), chords: [keyLabels({ code: 'Enter', modifiers: [] })] }]
      : [];
    const copyEntry: ShortcutEntry[] = clipboard && native && !snapshot.storageError && capabilities.clipboardWrite && !isClipboardCopyBindingTaken(panelShortcuts, snapshot)
      ? [{ key: 'copy-selection', label: t('copy'), chords: [[primaryModSymbol, 'C']] }]
      : [];
    const windowGroupItems: ShortcutEntry[] = [
      ...contextualEntries,
      hideEntry,
      ...windowEntry('focusSearch'),
      navigateEntry,
      ...windowEntry('pin'),
      ...windowEntry('openSettings'),
    ];
    const showShortcutsEntry = shortcuts.find(({ action }) => action === 'showShortcuts');
    const headerKeys = showShortcutsEntry ? keyLabels(showShortcutsEntry.binding) : null;
    const groups = ([
      {
        id: 'clipboard',
        title: t(clipboard ? 'clipboard' : 'hotkeyGroupBrowse'),
        items: [
          ...pasteEntry,
          ...copyEntry,
          ...(!clipboard
            ? [{ key: 'activate', label: t('clipboardOpenSelection'), chords: [keyLabels({ code: 'Enter', modifiers: [] })] }]
            : []),
          ...(clipboard && native && !snapshot.storageError && capabilities.autoPaste
            ? [{ key: 'quick-paste', label: t('clipboardQuickPaste').replace('{count}', '9'), chords: [[primaryModSymbol, '1-9']] }] : []),
          ...localShortcuts
            .filter(({ action, binding }) => action === 'preview' && Boolean(binding))
            .map(({ action, binding }) => ({ key: action, label: t(clipboardShortcutLabels[action]), chords: [keyLabels(binding!)] })),
          ...(clipboard ? [
            { key: 'open-group-menu', label: t('openFilterMenu'), chords: [keyLabels({ code: 'Tab', modifiers: ['shift'] })] },
            { key: 'switch-detail-view', label: t('switchDetailView'), chords: [['Tab']] },
            { key: 'scroll-detail-page', label: t('scrollDetailPage'), chords: [[altModSymbol, '↑', '↓']] },
            { key: 'switch-category', label: t('switchCategory'), chords: [['←', '→']] },
          ] : []),
          ...localShortcuts
            .filter(({ action, binding }) => action !== 'preview' && Boolean(binding))
            .sort((a, b) => orderIndex(RECORD_SHORTCUT_ORDER, a.action) - orderIndex(RECORD_SHORTCUT_ORDER, b.action))
            .map(({ action, binding }) => ({ key: action, label: t(clipboardShortcutLabels[action]), chords: [keyLabels(binding!)] })),
          ...(clipboard && native && !snapshot.storageError
            ? [{ key: 'clear-history', label: t('clipboardClearHistory'), chords: [keyLabels(clipboardClearHistoryBinding(resolvedPrimaryModifier))] }]
            : []),
        ],
      },
      ...(clipboard && snapshot.bookmarkGroups.length > 0 ? [{
        id: 'bookmarks',
        title: t('hotkeyGroupBookmarks'),
        items: [
          { key: 'bookmark-menu-edit', label: t('hotkeyGroupEditBookmark'), chords: [['→']] },
          { key: 'bookmark-menu-delete', label: t('hotkeyGroupDeleteBookmark'), chords: [keyLabels({ code: 'Backspace', modifiers: [] })] },
        ],
      }] : []),
      {
        id: 'window',
        title: t('hotkeyGroupWindowGlobal'),
        items: windowGroupItems,
      },
    ] satisfies ShortcutGroup[]).filter((group) => group.items.length > 0);
    return { headerKeys, groups };
  })();

  return <footer ref={footer} className="history-footer" onMouseDown={(event) => {
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }} onKeyDown={(event) => {
    if (open && event.key === 'Escape' && !event.nativeEvent.isComposing) {
      event.preventDefault();
      event.stopPropagation();
      closePopover();
      if (previousFocus.current) restorePreviousFocus();
      else button.current?.focus();
    }
  }}>
    <span className="history-record-count">{totalPending ? '—' : recordCountText}</span>
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
    {clipboard && (bookmarkGroup || kind) && <span
      className="history-footer-bookmark"
      data-bookmark-id={bookmarkGroup?.id}
      data-filter-kind={bookmarkGroup ? undefined : kind ?? undefined}
    >
      <span
        className="history-footer-bookmark-icon"
        style={bookmarkGroup ? ({ color: bookmarkColorVar(bookmarkGroup.color) } as CSSProperties) : undefined}
      >
        {bookmarkGroup ? <HistoryIcon name="bookmark.fill" /> : <FilterCategoryIcon id={kind!} />}
      </span>
      <span className="history-footer-bookmark-name">
        {bookmarkGroup ? bookmarkGroup.name : t(KIND_FILTER_LABELS[kind!])}
      </span>
    </span>}
    {!clipboard && onFavorites && <div className="history-filters" role="group" aria-label={t('filterRecordsAria')}>
      <button type="button" className={`icon-button history-favorites${favoritesOnly ? ' record-favorite' : ''}`} aria-label={t('favoriteHistoryAria')} data-tooltip={t('clipboardCleanupFavorites')} aria-pressed={favoritesOnly} onClick={onFavorites}><HistoryIcon name={favoritesOnly ? 'bookmark.fill' : 'bookmark'} /></button>
    </div>}
    <div className="history-footer-actions">
      {clipboard && onClearHistory && <button
        type="button"
        className="icon-button history-clear"
        aria-label={t('clipboardClearHistory')}
        aria-keyshortcuts={clearShortcutAria}
        disabled={clearHistoryDisabled}
        onClick={() => {
          previousFocus.current = null;
          closePopover(true);
          onClearHistory();
        }}
      ><HistoryIcon name="trash" /></button>}
      <button ref={button} type="button" className="icon-button history-shortcuts" aria-label={t('hotKey')} data-tooltip={clipboard || open ? undefined : t('hotKey')} aria-haspopup="dialog" aria-expanded={open} aria-controls={open ? shortcutsDialogId : undefined} aria-keyshortcuts={showShortcutsAria} onClick={() => { previousFocus.current = null; if (open) closePopover(); else openPopover(); }}><HistoryIcon name="keyboard" /></button>
      {clipboard && <button
        type="button"
        className="icon-button history-settings"
        aria-label={t('openSettings')}
        aria-keyshortcuts={openSettingsAria}
        onClick={() => {
          previousFocus.current = null;
          onShortcutsOpen?.();
          closePopover(true);
          void command('window_show', { target: 'settings' });
        }}
      ><Settings aria-hidden="true" /></button>}
    </div>
    {!clipboard && <ActionTooltipHost />}
    {popoverData && <ShortcutsPopover
      id={shortcutsDialogId}
      panelRef={popover}
      label={t('hotKey')}
      scrollLabel={t('scrollNamedAria').replace('{label}', t('hotKey'))}
      primaryModifier={resolvedPrimaryModifier}
      headerKeys={popoverData.headerKeys}
      closing={closing}
      groups={popoverData.groups}
    />}
  </footer>;
});
