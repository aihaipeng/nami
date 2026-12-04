import { Fragment, useEffect, useId, useRef, useState, type RefObject } from 'react';
import { Check, Link, Mail, Pipette, Type, X } from 'lucide-react';
import type { ViewProps } from '../App';
import type { ClipboardKind } from '../clipboard/useClipboard';
import { HistoryIcon } from '../translation/HistoryIcon';
import { FloatingPanel, restorePanelFocus } from './FloatingPanel';
import { HistoryWordmark } from './HistoryWordmark';
import type { MessageKey } from './i18n';

export type HistoryFilterId = 'all' | 'favorites' | ClipboardKind;

interface HistoryFilterOption {
  id: HistoryFilterId;
  favoritesOnly: boolean;
  kind: ClipboardKind | null;
  label: MessageKey;
  dividerBefore?: boolean;
}

export const HISTORY_FILTER_OPTIONS: readonly HistoryFilterOption[] = [
  { id: 'all', favoritesOnly: false, kind: null, label: 'clipboardFilterAll' },
  { id: 'favorites', favoritesOnly: true, kind: null, label: 'clipboardCleanupFavorites' },
  { id: 'text', favoritesOnly: false, kind: 'text', label: 'text', dividerBefore: true },
  { id: 'image', favoritesOnly: false, kind: 'image', label: 'clipboardImages' },
  { id: 'files', favoritesOnly: false, kind: 'files', label: 'clipboardFiles' },
  { id: 'link', favoritesOnly: false, kind: 'link', label: 'clipboardLinks' },
  { id: 'email', favoritesOnly: false, kind: 'email', label: 'clipboardEmails' },
  { id: 'color', favoritesOnly: false, kind: 'color', label: 'clipboardColors' },
];

function FilterCategoryIcon({ id }: { id: HistoryFilterId }) {
  if (id === 'all') return <HistoryIcon name="list.bullet" />;
  if (id === 'favorites') return <HistoryIcon name="bookmark" />;
  if (id === 'text') return <Type className="history-filter-svg" aria-hidden="true" />;
  if (id === 'image' || id === 'files') return <HistoryIcon name={id} />;
  if (id === 'link') return <Link className="history-filter-svg" aria-hidden="true" />;
  if (id === 'email') return <Mail className="history-filter-svg" aria-hidden="true" />;
  return <Pipette className="history-filter-svg" aria-hidden="true" />;
}

function CommandHint({ letter }: { letter: string }) {
  return <span className="history-command-hint" aria-hidden="true">{letter}</span>;
}

export function RecordToolbar({ t, snapshot, command, query, onQuery, search, onDetailsToggle, searchHint, pinHint, active = true, favoritesOnly = false, kind = null, onFilterChange, dismissSignal = 0 }: Pick<ViewProps, 't' | 'snapshot' | 'command'> & {
  query: string; onQuery: (value: string) => void;
  search: RefObject<HTMLInputElement | null>; onDetailsToggle?: () => void; searchHint?: string; pinHint?: string;
  active?: boolean; favoritesOnly?: boolean; kind?: ClipboardKind | null;
  onFilterChange?: (favoritesOnly: boolean, kind: ClipboardKind | null) => void; dismissSignal?: number;
}) {
  const state = snapshot.window;
  const detailSide = state.clipboardDetailSide ?? 'right';
  const detailsChevron = state.clipboardDetailVisible !== (detailSide === 'left') ? 'chevron.left' : 'chevron.right';
  const keyShortcutModifier = snapshot.capabilities.primaryModifier === 'control' ? 'Control' : 'Meta';
  const searchLabel = t('searchClipboard');
  const [filterOpen, setFilterOpen] = useState(false);
  const [filterActiveId, setFilterActiveId] = useState<HistoryFilterId>('all');
  const filterTrigger = useRef<HTMLButtonElement>(null);
  const filterList = useRef<HTMLDivElement>(null);
  const filterPointer = useRef<{ x: number; y: number } | null>(null);
  const filterListboxId = useId();
  const activeFilterId: HistoryFilterId = favoritesOnly ? 'favorites' : kind ?? 'all';
  const activeFilterOption = HISTORY_FILTER_OPTIONS.find((option) => option.id === activeFilterId) ?? HISTORY_FILTER_OPTIONS[0];

  useEffect(() => {
    if (!active) setFilterOpen(false);
  }, [active]);

  useEffect(() => {
    if (dismissSignal > 0) setFilterOpen(false);
  }, [dismissSignal]);

  useEffect(() => {
    if (!filterOpen) {
      filterPointer.current = null;
      setFilterActiveId(activeFilterId);
    }
  }, [filterOpen, activeFilterId]);

  function chooseFilterOption(option: HistoryFilterOption) {
    const unchanged = option.favoritesOnly === favoritesOnly && option.kind === kind;
    setFilterOpen(false);
    if (unchanged) {
      restorePanelFocus(filterTrigger.current);
      return;
    }
    onFilterChange?.(option.favoritesOnly, option.kind);
  }

  return <header className="history-toolbar" onMouseDown={(event) => {
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }}>
    <HistoryWordmark />
    <label className="history-search">{searchHint ? <CommandHint letter={searchHint} /> : <HistoryIcon name="magnifyingglass" />}<input ref={search} type="search" aria-label={searchLabel} placeholder={searchLabel} aria-keyshortcuts={searchHint ? `${keyShortcutModifier}+${searchHint}` : undefined} value={query} onFocus={() => setFilterOpen(false)} onChange={(event) => onQuery(event.target.value)} />
      <button type="button" hidden={!query} aria-label={t('clearClipboardSearch')} onClick={() => { onQuery(''); search.current?.focus(); }}><X aria-hidden="true" /></button>
    </label>
    {onFilterChange && <button
      ref={filterTrigger}
      type="button"
      className={`icon-button history-filter-trigger${favoritesOnly ? ' record-favorite' : ''}`}
      data-filter={activeFilterId}
      data-filtered={activeFilterId !== 'all' || undefined}
      aria-label={`${t('filterRecordsAria')}: ${t(activeFilterOption.label)}`}
      aria-haspopup="dialog"
      aria-expanded={filterOpen}
      aria-controls={filterOpen ? filterListboxId : undefined}
      onPointerDown={(event) => { filterPointer.current = { x: event.clientX, y: event.clientY }; }}
      onClick={() => {
        setFilterOpen((current) => {
          const next = !current;
          if (next) setFilterActiveId(activeFilterId);
          return next;
        });
      }}
    >
      <FilterCategoryIcon id={activeFilterId} />
    </button>}
    {onFilterChange && filterOpen && <FloatingPanel
      anchor={filterTrigger}
      onClose={() => setFilterOpen(false)}
      label={t('filterRecordsAria')}
      role="dialog"
      width={136}
      side="bottom"
      align="end"
      swallowOutside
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
          const currentIndex = HISTORY_FILTER_OPTIONS.findIndex((option) => option.id === filterActiveId);
          if (event.key === 'ArrowDown' || event.key === 'ArrowUp' || event.key === 'Home' || event.key === 'End') {
            event.preventDefault();
            event.stopPropagation();
            const nextIndex = event.key === 'Home'
              ? 0
              : event.key === 'End'
                ? HISTORY_FILTER_OPTIONS.length - 1
                : (currentIndex + (event.key === 'ArrowDown' ? 1 : HISTORY_FILTER_OPTIONS.length - 1)) % HISTORY_FILTER_OPTIONS.length;
            const next = HISTORY_FILTER_OPTIONS[nextIndex];
            if (next) {
              setFilterActiveId(next.id);
              event.currentTarget.querySelectorAll<HTMLButtonElement>('button[role=option]')[nextIndex]?.focus({ preventScroll: true });
            }
          } else if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            event.stopPropagation();
            const selected = HISTORY_FILTER_OPTIONS[currentIndex >= 0 ? currentIndex : 0];
            if (selected) chooseFilterOption(selected);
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
              className={option.id === 'favorites' && isSelected ? 'record-favorite' : undefined}
              tabIndex={-1}
              onPointerMove={(event) => {
                if (document.documentElement.dataset.windowMoving === 'true') return;
                if (filterPointer.current && filterPointer.current.x === event.clientX && filterPointer.current.y === event.clientY) return;
                filterPointer.current = { x: event.clientX, y: event.clientY };
                if (filterActiveId !== option.id) setFilterActiveId(option.id);
                if (filterList.current?.contains(document.activeElement) && document.activeElement !== event.currentTarget) {
                  event.currentTarget.focus({ preventScroll: true });
                }
              }}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => chooseFilterOption(option)}
            >
              <span className="language-option-label">
                <span className="history-filter-option-icon"><FilterCategoryIcon id={option.id} /></span>
                <span>{t(option.label)}</span>
              </span>
              {isSelected && <Check aria-hidden="true" />}
            </button>
          </Fragment>;
        })}
      </div>
    </FloatingPanel>}
    <button type="button" className="icon-button history-pin" aria-label={t(state.clipboardPinned ? 'unpinRecordsAria' : 'pinRecordsAria')} aria-pressed={state.clipboardPinned} aria-keyshortcuts={pinHint ? `${keyShortcutModifier}+${pinHint}` : undefined} onClick={() => void command('window_pin', { region: 'clipboard', pinned: !state.clipboardPinned })}>{pinHint ? <CommandHint letter={pinHint} /> : <HistoryIcon name={state.clipboardPinned ? 'pin.fill' : 'pin'} />}</button>
    <button type="button" className="icon-button records-details" aria-label={t(state.clipboardDetailVisible ? 'collapseDetails' : 'expandDetails')} aria-expanded={state.clipboardDetailVisible} data-detail-side={detailSide} onClick={onDetailsToggle ?? (() => { void command('records_details_toggle'); })}><HistoryIcon name={detailsChevron} /></button>
  </header>;
}
