import { Fragment, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from 'react';
import { Check, Mail, Pencil, Pipette, Plus, Type, X } from 'lucide-react';
import type { ViewProps } from '../App';
import { translationShortcutEnabled } from './contracts';
import { WebUrlIcon } from '../clipboard/TextKindIcons';
import type { ClipboardKind } from '../clipboard/useClipboard';
import { HistoryIcon } from '../translation/HistoryIcon';
import { bookmarkColorVar, MAX_BOOKMARK_GROUPS, type BookmarkGroup } from './bookmarks';
import { FloatingPanel, restorePanelFocus } from './FloatingPanel';
import { HistoryWordmark } from './HistoryWordmark';
import type { MessageKey } from './i18n';
import { ariaKeyShortcuts } from './shortcuts';
import { suppressHover } from './windowMoveGuard';

export type HistoryFilterId = 'all' | ClipboardKind | `bookmark:${string}`;
type FilterOptionId = HistoryFilterId | 'add-bookmark';

interface HistoryFilterOption {
  id: 'all' | ClipboardKind;
  kind: ClipboardKind | null;
  label: MessageKey;
  dividerBefore?: boolean;
}

export const HISTORY_FILTER_OPTIONS: readonly HistoryFilterOption[] = [
  { id: 'all', kind: null, label: 'clipboardFilterAll' },
  { id: 'text', kind: 'text', label: 'text', dividerBefore: true },
  { id: 'image', kind: 'image', label: 'clipboardImages' },
  { id: 'files', kind: 'files', label: 'clipboardFiles' },
  { id: 'link', kind: 'link', label: 'clipboardLinks' },
  { id: 'email', kind: 'email', label: 'clipboardEmails' },
  { id: 'color', kind: 'color', label: 'clipboardColors' },
];

export function FilterCategoryIcon({ id }: { id: 'all' | ClipboardKind }) {
  if (id === 'all') return <HistoryIcon name="list.bullet" />;
  if (id === 'text') return <Type className="history-filter-svg" aria-hidden="true" />;
  if (id === 'image' || id === 'files') return <HistoryIcon name={id} />;
  if (id === 'link') return <WebUrlIcon className="history-filter-svg" />;
  if (id === 'email') return <Mail className="history-filter-svg" aria-hidden="true" />;
  return <Pipette className="history-filter-svg" aria-hidden="true" />;
}

export function RecordToolbar({
  t,
  snapshot,
  command,
  query,
  onQuery,
  search,
  onDetailsToggle,
  onClearHistory,
  clearHistoryDisabled = false,
  active = true,
  bookmarkId = null,
  kind = null,
  bookmarkGroups = snapshot.bookmarkGroups,
  onFilterChange,
  onCreateBookmark,
  onEditBookmark,
  onDeleteBookmark,
  dismissSignal = 0,
  filterToggleSignal = 0,
  filterSuspended = false,
  filterFocusTarget = null,
}: Pick<ViewProps, 't' | 'snapshot' | 'command'> & {
  query: string; onQuery: (value: string) => void;
  search: RefObject<HTMLInputElement | null>; onDetailsToggle?: () => void;
  onClearHistory?: () => void; clearHistoryDisabled?: boolean;
  active?: boolean; bookmarkId?: string | null; kind?: ClipboardKind | null;
  bookmarkGroups?: readonly BookmarkGroup[];
  onFilterChange?: (bookmarkId: string | null, kind: ClipboardKind | null) => void;
  onCreateBookmark?: () => void;
  onEditBookmark?: (group: BookmarkGroup) => void;
  onDeleteBookmark?: (group: BookmarkGroup) => void;
  dismissSignal?: number;
  filterToggleSignal?: number;
  filterSuspended?: boolean;
  filterFocusTarget?: { id: HistoryFilterId; seq: number } | null;
}) {
  const state = snapshot.window;
  const detailSide = state.clipboardDetailSide ?? 'right';
  const detailsChevron = state.clipboardDetailVisible !== (detailSide === 'left') ? 'chevron.left' : 'chevron.right';
  const clearShortcutAria = snapshot.capabilities.primaryModifier === 'control' ? 'Control+Alt+Backspace' : 'Alt+Meta+Backspace';
  const focusSearchAria = translationShortcutEnabled(snapshot.translationPreferences, 'focusSearch')
    ? ariaKeyShortcuts(snapshot.translationPreferences.shortcuts.focusSearch, snapshot.capabilities.primaryModifier)
    : undefined;
  const pinWindowAria = translationShortcutEnabled(snapshot.translationPreferences, 'pin')
    ? ariaKeyShortcuts(snapshot.translationPreferences.shortcuts.pin, snapshot.capabilities.primaryModifier)
    : undefined;
  const searchLabel = t('searchClipboard');
  const [filterOpen, setFilterOpen] = useState(false);
  const [filterActiveId, setFilterActiveId] = useState<FilterOptionId>('all');
  const filterTrigger = useRef<HTMLButtonElement>(null);
  const filterList = useRef<HTMLDivElement>(null);
  const filterPointer = useRef<{ x: number; y: number } | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const openedFromTriggerKeyboardRef = useRef(false);
  const pointerTriggerPressRef = useRef(false);
  const lastToggleSignalRef = useRef(filterToggleSignal);
  const lastFocusTargetSeqRef = useRef(filterFocusTarget?.seq ?? 0);
  const pendingFocusOptionRef = useRef<FilterOptionId | null>(null);
  const prevBookmarkIdsRef = useRef<readonly string[] | null>(null);
  const wasSuspendedRef = useRef(filterSuspended);
  const filterListboxId = useId();

  const activeBookmark = bookmarkId ? bookmarkGroups.find((group) => group.id === bookmarkId) ?? null : null;
  const activeFilterId: HistoryFilterId = activeBookmark ? `bookmark:${activeBookmark.id}` : kind ?? 'all';
  const activeFilterLabel = activeBookmark
    ? activeBookmark.name
    : t((HISTORY_FILTER_OPTIONS.find((option) => option.id === activeFilterId) ?? HISTORY_FILTER_OPTIONS[0]).label);
  const canAddBookmark = Boolean(onCreateBookmark) && bookmarkGroups.length < MAX_BOOKMARK_GROUPS;

  const orderedOptionIds = useMemo<readonly FilterOptionId[]>(() => {
    if (!filterOpen) return [];
    return [
      ...HISTORY_FILTER_OPTIONS.map((option) => option.id),
      ...bookmarkGroups.map((group) => `bookmark:${group.id}` as const),
      ...(canAddBookmark ? (['add-bookmark'] as const) : []),
    ];
  }, [filterOpen, bookmarkGroups, canAddBookmark]);

  function clearFilterOrigin() {
    previousFocusRef.current = null;
    openedFromTriggerKeyboardRef.current = false;
  }

  function captureFilterOrigin(fromPointerClick: boolean) {
    const activeEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const isTriggerFocused = activeEl === filterTrigger.current;
    openedFromTriggerKeyboardRef.current = !fromPointerClick && isTriggerFocused;
    previousFocusRef.current = activeEl && activeEl !== document.body && !isTriggerFocused
      ? activeEl
      : null;
  }

  useEffect(() => {
    if (!active) {
      clearFilterOrigin();
      setFilterOpen(false);
    }
  }, [active]);

  useEffect(() => {
    if (dismissSignal > 0) {
      clearFilterOrigin();
      setFilterOpen(false);
    }
  }, [dismissSignal]);

  useEffect(() => {
    if (filterToggleSignal === lastToggleSignalRef.current) return;
    lastToggleSignalRef.current = filterToggleSignal;
    if (!onFilterChange || !active || filterSuspended) return;
    setFilterOpen((current) => {
      const next = !current;
      if (next) {
        captureFilterOrigin(false);
        setFilterActiveId(activeFilterId);
      }
      return next;
    });
  }, [filterToggleSignal, onFilterChange, active, filterSuspended, activeFilterId]);

  useEffect(() => {
    if (!filterOpen) {
      filterPointer.current = null;
      pendingFocusOptionRef.current = null;
      setFilterActiveId(activeFilterId);
    }
  }, [filterOpen, activeFilterId]);

  if (filterFocusTarget && filterFocusTarget.seq !== lastFocusTargetSeqRef.current) {
    lastFocusTargetSeqRef.current = filterFocusTarget.seq;
    if (filterOpen) pendingFocusOptionRef.current = filterFocusTarget.id;
  }

  useLayoutEffect(() => {
    const wasSuspended = wasSuspendedRef.current;
    wasSuspendedRef.current = filterSuspended;

    if (!filterOpen || filterSuspended) {
      if (!filterOpen) prevBookmarkIdsRef.current = null;
      return;
    }

    const currentBookmarkIds = bookmarkGroups.map((group) => group.id);
    const prevBookmarkIds = prevBookmarkIdsRef.current ?? currentBookmarkIds;
    prevBookmarkIdsRef.current = currentBookmarkIds;

    const focusOption = (id: FilterOptionId) => {
      setFilterActiveId(id);
      filterList.current?.querySelector<HTMLButtonElement>(`button[data-filter-option="${CSS.escape(id)}"]`)?.focus({ preventScroll: true });
    };

    const pendingTarget = pendingFocusOptionRef.current;
    if (pendingTarget && orderedOptionIds.includes(pendingTarget)) {
      pendingFocusOptionRef.current = null;
      focusOption(pendingTarget);
      return;
    }

    if (!orderedOptionIds.includes(filterActiveId)) {
      let nextId: FilterOptionId = orderedOptionIds[orderedOptionIds.length - 1] ?? 'all';
      if (filterActiveId.startsWith('bookmark:')) {
        const removedId = filterActiveId.slice('bookmark:'.length);
        const removedIndex = prevBookmarkIds.indexOf(removedId);
        const neighborId = removedIndex >= 0
          ? (currentBookmarkIds[removedIndex] ?? currentBookmarkIds[removedIndex - 1])
          : currentBookmarkIds[currentBookmarkIds.length - 1];
        if (neighborId) nextId = `bookmark:${neighborId}`;
        else if (canAddBookmark) nextId = 'add-bookmark';
      } else if (filterActiveId === 'add-bookmark' && currentBookmarkIds.length > 0) {
        nextId = `bookmark:${currentBookmarkIds[currentBookmarkIds.length - 1]}`;
      }
      focusOption(nextId);
      return;
    }

    if (wasSuspended) {
      suppressHover();
      focusOption(filterActiveId);
    }
  }, [filterOpen, filterSuspended, filterActiveId, bookmarkGroups, canAddBookmark, filterFocusTarget]);

  function restoreFilterFocus() {
    const prev = previousFocusRef.current;
    const returnToTrigger = openedFromTriggerKeyboardRef.current;
    clearFilterOrigin();
    if (prev && prev.isConnected && !prev.closest('[inert], [hidden]')) {
      prev.focus({ preventScroll: true });
      return;
    }
    if (returnToTrigger) {
      restorePanelFocus(filterTrigger.current);
    }
  }

  function activateOption(id: FilterOptionId) {
    if (id === 'add-bookmark') {
      setFilterActiveId('add-bookmark');
      onCreateBookmark?.();
      return;
    }
    const nextBookmarkId = id.startsWith('bookmark:') ? id.slice('bookmark:'.length) : null;
    const nextKind: ClipboardKind | null = nextBookmarkId || id === 'all' ? null : (id as ClipboardKind);
    const unchanged = nextBookmarkId === bookmarkId && nextKind === kind;
    setFilterOpen(false);
    if (unchanged) {
      restoreFilterFocus();
      return;
    }
    clearFilterOrigin();
    onFilterChange?.(nextBookmarkId, nextKind);
  }

  function highlightOption(id: FilterOptionId, focusDom = false) {
    setFilterActiveId(id);
    if (focusDom) {
      filterList.current?.querySelector<HTMLButtonElement>(`button[data-filter-option="${CSS.escape(id)}"]`)?.focus({ preventScroll: true });
    }
  }

  return <header className="history-toolbar" onMouseDown={(event) => {
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }}>
    <HistoryWordmark />
    <label className="history-search"><HistoryIcon name="magnifyingglass" /><input ref={search} type="search" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false} aria-label={searchLabel} placeholder={searchLabel} aria-keyshortcuts={focusSearchAria} value={query} onFocus={() => { clearFilterOrigin(); setFilterOpen(false); }} onChange={(event) => onQuery(event.target.value)} />
      <button type="button" hidden={!query} aria-label={t('clearSearch')} onClick={() => { onQuery(''); search.current?.focus(); }}><X aria-hidden="true" /></button>
    </label>
    {onFilterChange && <button
      ref={filterTrigger}
      type="button"
      className={`icon-button history-filter-trigger${activeBookmark ? ' record-favorite' : ''}`}
      data-filter={activeFilterId}
      data-filtered={activeFilterId !== 'all' || undefined}
      style={activeBookmark ? ({ '--action-bookmark-color': bookmarkColorVar(activeBookmark.color) } as CSSProperties) : undefined}
      aria-label={`${t('filterRecordsAria')}: ${activeFilterLabel}`}
      aria-haspopup="dialog"
      aria-expanded={filterOpen}
      aria-controls={filterOpen ? filterListboxId : undefined}
      aria-keyshortcuts="Shift+Tab"
      onPointerDown={(event) => {
        filterPointer.current = { x: event.clientX, y: event.clientY };
        pointerTriggerPressRef.current = true;
      }}
      onKeyDown={() => { pointerTriggerPressRef.current = false; }}
      onClick={(event) => {
        const fromPointer = pointerTriggerPressRef.current || event.detail > 0;
        pointerTriggerPressRef.current = false;
        setFilterOpen((current) => {
          const next = !current;
          if (next) {
            captureFilterOrigin(fromPointer);
            setFilterActiveId(activeFilterId);
          }
          return next;
        });
      }}
    >
      {activeBookmark ? <HistoryIcon name="bookmark.fill" /> : <FilterCategoryIcon id={activeBookmark ? 'all' : (kind ?? 'all')} />}
    </button>}
    {onFilterChange && filterOpen && <FloatingPanel
      anchor={filterTrigger}
      onClose={() => setFilterOpen(false)}
      onRestoreFocus={restoreFilterFocus}
      label={t('filterRecordsAria')}
      role="dialog"
      width={184}
      side="bottom"
      align="end"
      swallowOutside
      suspended={filterSuspended}
      className="language-popover history-filter-popover"
    >
      <div
        ref={filterList}
        id={filterListboxId}
        role="listbox"
        aria-label={t('filterRecordsAria')}
        className="language-options history-filter-options"
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229) return;
          const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
          const focusedOptionId = (event.target instanceof Element
            ? event.target.closest<HTMLElement>('[data-filter-option]')?.dataset.filterOption
            : undefined) as FilterOptionId | undefined;
          const effectiveActiveId = focusedOptionId && orderedOptionIds.includes(focusedOptionId) ? focusedOptionId : filterActiveId;
          const currentIndex = orderedOptionIds.indexOf(effectiveActiveId);
          const currentId = orderedOptionIds[currentIndex >= 0 ? currentIndex : 0];
          const currentBookmark = currentId?.startsWith('bookmark:')
            ? bookmarkGroups.find((group) => group.id === currentId.slice('bookmark:'.length)) ?? null
            : null;
          if (!modified && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
            event.preventDefault();
            event.stopPropagation();
            const nextIndex = ((currentIndex >= 0 ? currentIndex : 0) + (event.key === 'ArrowDown' ? 1 : orderedOptionIds.length - 1)) % orderedOptionIds.length;
            const nextId = orderedOptionIds[nextIndex];
            if (nextId) highlightOption(nextId, true);
            return;
          }
          if (!modified && (event.key === 'Backspace' || event.key === 'Delete')) {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat && currentBookmark && onDeleteBookmark) {
              setFilterActiveId(`bookmark:${currentBookmark.id}`);
              onDeleteBookmark(currentBookmark);
            }
            return;
          }
          if (!modified && event.key === 'ArrowRight') {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat && currentBookmark && onEditBookmark) {
              setFilterActiveId(`bookmark:${currentBookmark.id}`);
              onEditBookmark(currentBookmark);
            }
            return;
          }
          if (!modified && (event.key === 'Enter' || event.key === ' ')) {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat && currentId) activateOption(currentId);
          }
        }}
      >
        {HISTORY_FILTER_OPTIONS.map((option) => {
          const isSelected = option.id === activeFilterId;
          const isActive = option.id === filterActiveId;
          return <Fragment key={option.id}>
            {option.dividerBefore && <span className="record-menu-divider" role="separator" />}
            <button
              type="button"
              role="option"
              data-filter-option={option.id}
              aria-selected={isSelected}
              data-active={isActive}
              tabIndex={-1}
              onPointerMove={(event) => {
                if (document.documentElement.dataset.windowMoving === 'true') return;
                if (filterPointer.current && filterPointer.current.x === event.clientX && filterPointer.current.y === event.clientY) return;
                filterPointer.current = { x: event.clientX, y: event.clientY };
                if (filterActiveId !== option.id) highlightOption(option.id);
                if (filterList.current?.contains(document.activeElement) && document.activeElement !== event.currentTarget) {
                  event.currentTarget.focus({ preventScroll: true });
                }
              }}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => activateOption(option.id)}
            >
              <span className="language-option-label">
                <span className="history-filter-option-icon"><FilterCategoryIcon id={option.id} /></span>
                <span>{t(option.label)}</span>
              </span>
              {isSelected && <Check className="history-filter-check" aria-hidden="true" />}
            </button>
          </Fragment>;
        })}
        {(bookmarkGroups.length > 0 || canAddBookmark) && <span className="record-menu-divider" role="separator" />}
        {bookmarkGroups.map((group) => {
          const optionId = `bookmark:${group.id}` as const;
          const isSelected = optionId === activeFilterId;
          const isActive = optionId === filterActiveId;
          return <div
            key={group.id}
            className="history-filter-bookmark-row"
            data-row-active={isActive || undefined}
            data-bookmark-row={group.id}
            onPointerMove={(event) => {
              if (document.documentElement.dataset.windowMoving === 'true') return;
              if (filterPointer.current && filterPointer.current.x === event.clientX && filterPointer.current.y === event.clientY) return;
              filterPointer.current = { x: event.clientX, y: event.clientY };
              if (filterActiveId !== optionId) highlightOption(optionId);
              const activeEl = document.activeElement;
              if (activeEl && filterList.current?.contains(activeEl) && !event.currentTarget.contains(activeEl)) {
                event.currentTarget.querySelector<HTMLButtonElement>('button[role=option]')?.focus({ preventScroll: true });
              }
            }}
          >
            <button
              type="button"
              role="option"
              data-filter-option={optionId}
              data-bookmark-group-id={group.id}
              aria-selected={isSelected}
              data-active={isActive}
              tabIndex={-1}
              onFocus={() => {
                if (filterActiveId !== optionId) setFilterActiveId(optionId);
              }}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => activateOption(optionId)}
            >
              <span className="language-option-label">
                <span className="history-filter-option-icon history-filter-bookmark-icon" style={{ color: bookmarkColorVar(group.color) } as CSSProperties}>
                  <HistoryIcon name="bookmark.fill" />
                </span>
                <span className="history-filter-bookmark-name">{group.name}</span>
              </span>
              {isSelected && <Check className="history-filter-check" aria-hidden="true" />}
            </button>
            {(onEditBookmark || onDeleteBookmark) && <span className="history-filter-row-actions">
              {onEditBookmark && <button
                type="button"
                tabIndex={-1}
                className="history-filter-row-action"
                data-bookmark-inline-action="edit"
                aria-label={`${t('editBookmark')}: ${group.name}`}
                onMouseDown={(event) => event.preventDefault()}
                onClick={(event) => {
                  event.stopPropagation();
                  setFilterActiveId(optionId);
                  onEditBookmark(group);
                }}
              >
                <Pencil aria-hidden="true" />
              </button>}
              {onDeleteBookmark && <button
                type="button"
                tabIndex={-1}
                className="history-filter-row-action history-filter-row-action-delete"
                data-bookmark-inline-action="delete"
                aria-label={`${t('deleteBookmark')}: ${group.name}`}
                onMouseDown={(event) => event.preventDefault()}
                onClick={(event) => {
                  event.stopPropagation();
                  setFilterActiveId(optionId);
                  onDeleteBookmark(group);
                }}
              >
                <HistoryIcon name="trash" />
              </button>}
            </span>}
          </div>;
        })}
        {canAddBookmark && <button
          type="button"
          role="option"
          data-filter-option="add-bookmark"
          aria-selected={false}
          data-active={filterActiveId === 'add-bookmark'}
          className="history-filter-add-bookmark"
          tabIndex={-1}
          onPointerMove={(event) => {
            if (document.documentElement.dataset.windowMoving === 'true') return;
            if (filterPointer.current && filterPointer.current.x === event.clientX && filterPointer.current.y === event.clientY) return;
            filterPointer.current = { x: event.clientX, y: event.clientY };
            if (filterActiveId !== 'add-bookmark') highlightOption('add-bookmark');
            if (filterList.current?.contains(document.activeElement) && document.activeElement !== event.currentTarget) {
              event.currentTarget.focus({ preventScroll: true });
            }
          }}
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => activateOption('add-bookmark')}
        >
          <span className="language-option-label">
            <span className="history-filter-option-icon"><Plus className="history-filter-svg" aria-hidden="true" /></span>
            <span>{t('addBookmark')}</span>
          </span>
        </button>}
      </div>
    </FloatingPanel>}
    {onClearHistory && <button
      type="button"
      className="icon-button history-clear"
      aria-label={t('clipboardClearHistory')}
      aria-keyshortcuts={clearShortcutAria}
      disabled={clearHistoryDisabled}
      onClick={onClearHistory}
    ><HistoryIcon name="trash" /></button>}
    <button type="button" className="icon-button history-pin" aria-label={t(state.clipboardPinned ? 'unpin' : 'pin')} aria-pressed={state.clipboardPinned} aria-keyshortcuts={pinWindowAria} onClick={() => void command('window_pin', { region: 'clipboard', pinned: !state.clipboardPinned })}><HistoryIcon name={state.clipboardPinned ? 'pin.fill' : 'pin'} /></button>
    <button type="button" className="icon-button records-details" aria-label={t(state.clipboardDetailVisible ? 'collapseDetails' : 'expandDetails')} aria-expanded={state.clipboardDetailVisible} data-detail-side={detailSide} onClick={onDetailsToggle ?? (() => { void command('records_details_toggle'); })}><HistoryIcon name={detailsChevron} /></button>
  </header>;
}
