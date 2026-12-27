import { memo, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AppWindow, Check, Minus, Plus, Search, X } from 'lucide-react';
import type { ViewProps } from '../App';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import {
  hasExcludedAppCandidates,
  hasIgnoredPasteboardTypes,
  type ExcludedAppCandidate,
} from '../shared/contracts';
import { useSegmentedGlide } from '../shared/useSegmentedGlide';
import { getLastPointerPosition, isDragRegionEvent, suppressHover } from '../shared/windowMoveGuard';
import {
  filterAndRankAppCandidates,
  indexAppCandidates,
  type IndexedAppCandidate,
} from './appFuzzySearch';
import {
  DEFAULT_IGNORED_PASTEBOARD_TYPES,
  type ExcludedApp,
  type OptionsState,
  useClipboardOptions,
} from './ClipboardOptions';
import { flushSettingsBeforeClose, registerSettingsFlush } from './autoSave';
import { SettingsDialog } from './SettingsDialog';
import { SettingsWarningBanner } from './SettingsField';
import { SettingsOverlayScrollbar } from './SettingsOverlayScrollbar';
import { useSettingsToast } from './SettingsToast';
import { errorCode } from './ShortcutCapture';

export type IgnoreSubTab = 'apps' | 'types' | 'regex';

function isRuleFormatError(err: unknown) {
  const code = errorCode(err);
  return code === 'clipboard_invalid_pasteboard_type'
    || code === 'clipboard_invalid_regex';
}

function ExcludedAppIcon({ url, size = 14 }: { url?: string; size?: number }) {
  const [failed, setFailed] = useState<string>();
  return url && url !== failed
    ? <img className="clipboard-excluded-icon" src={url} alt="" width={size} height={size} decoding="sync" onError={() => setFailed(url)} />
    : <AppWindow className="clipboard-excluded-icon clipboard-icon-fallback" aria-hidden="true" />;
}

function useIgnoreMultiSelect(presentKeys: readonly string[]) {
  const [selected, setSelected] = useState<Set<string>>(() => new Set());

  useEffect(() => {
    setSelected((prev) => {
      if (prev.size === 0) return prev;
      const present = new Set(presentKeys);
      let changed = false;
      const next = new Set<string>();
      for (const entry of prev) {
        if (present.has(entry)) next.add(entry);
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [presentKeys]);

  const clear = useCallback(() => {
    setSelected((prev) => (prev.size === 0 ? prev : new Set()));
  }, []);

  const toggle = useCallback((key: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }, []);

  const selectOnly = useCallback((key: string) => {
    setSelected(new Set([key]));
  }, []);

  const pruneRemoved = useCallback((removed: readonly string[]) => {
    if (removed.length === 0) return;
    const removedSet = new Set(removed);
    setSelected((prev) => {
      if (prev.size === 0) return prev;
      let changed = false;
      const next = new Set<string>();
      for (const entry of prev) {
        if (removedSet.has(entry)) changed = true;
        else next.add(entry);
      }
      return changed ? next : prev;
    });
  }, []);

  return { selected, clear, toggle, selectOnly, pruneRemoved };
}

function shouldRestoreFocusToAdd(
  targets: readonly string[],
  listEl: HTMLUListElement | null,
  attr: 'ruleValue' | 'appBundle',
  trigger?: HTMLButtonElement,
  extraFocusedEl?: HTMLElement | null,
): boolean {
  const active = document.activeElement;
  if (!active) return false;
  if (trigger && active === trigger) return true;
  if (extraFocusedEl && active === extraFocusedEl) return true;
  if (listEl && active instanceof HTMLButtonElement && listEl.contains(active)) {
    const key = active.dataset[attr];
    if (key && targets.includes(key)) return true;
  }
  return false;
}

function IgnoreListFrame({
  settingKey,
  headingId,
  heading,
  scrollId,
  scrollContainerRef,
  scrollContentRef,
  useOverlayScrollbar,
  scrollLabel,
  onBlankMouseDown,
  addButtonRef,
  addLabel,
  addExpanded,
  addDisabled,
  removeLabel,
  removeDisabled,
  actionsBusy,
  preventToolbarFocus,
  onAddClick,
  onRemoveClick,
  footerEnd,
  children,
}: {
  settingKey: string;
  headingId: string;
  heading: string;
  scrollId: string;
  scrollContainerRef: RefObject<HTMLDivElement | null>;
  scrollContentRef: RefObject<HTMLDivElement | null>;
  useOverlayScrollbar: boolean;
  scrollLabel: string;
  onBlankMouseDown: () => void;
  addButtonRef: RefObject<HTMLButtonElement | null>;
  addLabel: string;
  addExpanded?: boolean;
  addDisabled: boolean;
  removeLabel: string;
  removeDisabled: boolean;
  actionsBusy: boolean;
  preventToolbarFocus?: boolean;
  onAddClick: () => void;
  onRemoveClick: (trigger: HTMLButtonElement) => void;
  footerEnd?: ReactNode;
  children: ReactNode;
}) {
  return <div className="settings-ignore-panel settings-search-row" data-setting-key={settingKey}>
    <span id={headingId} className="sr-only">{heading}</span>

    <div className="settings-group settings-ignore-box">
      <div
        id={scrollId}
        ref={scrollContainerRef}
        className="settings-ignore-scroll"
        onMouseDown={(event) => {
          if (event.button !== 0) return;
          const target = event.target as HTMLElement | null;
          if (target?.closest('.settings-rule-row')) return;
          onBlankMouseDown();
        }}
      >
        <div ref={scrollContentRef} className="settings-ignore-scroll-content">
          {children}
        </div>
      </div>

      {useOverlayScrollbar && (
        <SettingsOverlayScrollbar
          scrollContainerRef={scrollContainerRef}
          scrollContentRef={scrollContentRef}
          controlsId={scrollId}
          resetKey={settingKey}
          scrollLabel={scrollLabel}
        />
      )}
    </div>

    <div className="settings-rule-footer">
      <div className="settings-toolbar-actions" role="group" aria-label={heading}>
        <button
          type="button"
          ref={addButtonRef}
          className="settings-toolbar-action-btn"
          aria-label={addLabel}
          aria-expanded={addExpanded}
          disabled={addDisabled}
          aria-disabled={actionsBusy || undefined}
          onMouseDown={preventToolbarFocus ? (event) => { event.preventDefault(); } : undefined}
          onClick={onAddClick}
        >
          <Plus size={13} strokeWidth={2} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="settings-toolbar-action-btn"
          aria-label={removeLabel}
          disabled={removeDisabled}
          aria-disabled={actionsBusy || undefined}
          onMouseDown={preventToolbarFocus ? (event) => { event.preventDefault(); } : undefined}
          onClick={(event) => onRemoveClick(event.currentTarget)}
        >
          <Minus size={13} strokeWidth={2} aria-hidden="true" />
        </button>
      </div>
      {footerEnd}
    </div>
  </div>;
}

function IgnoreRulePanel({
  settingKey,
  headingId,
  heading,
  emptyText,
  addLabel,
  removeLabel,
  resetLabel,
  resetDisabled,
  placeholder,
  items,
  editLabel,
  open,
  onOpenChange,
  draft,
  onDraftChange,
  invalid,
  onClearInvalid,
  ready,
  busy,
  useOverlayScrollbar,
  scrollLabel,
  onSubmit,
  onEdit,
  onRemove,
  onReset,
}: {
  settingKey: string;
  headingId: string;
  heading: string;
  emptyText: string;
  addLabel: string;
  removeLabel: string;
  resetLabel?: string;
  resetDisabled?: boolean;
  placeholder: string;
  items: string[];
  editLabel: (value: string) => string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  draft: string;
  onDraftChange: (value: string) => void;
  invalid: boolean;
  onClearInvalid: () => void;
  ready: boolean;
  busy: boolean;
  useOverlayScrollbar: boolean;
  scrollLabel: string;
  onSubmit: () => Promise<string | null>;
  onEdit: (oldValue: string, nextValue: string) => Promise<string | null>;
  onRemove: (values: string[]) => Promise<boolean>;
  onReset?: () => Promise<boolean>;
}) {
  const scrollId = useId();
  const addButton = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const editInputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const scrollContentRef = useRef<HTMLDivElement>(null);
  const restoreEditFocus = useRef<string | null>(null);
  const inFlightAdd = useRef<Promise<boolean> | null>(null);
  const inFlightEdit = useRef<Promise<boolean> | null>(null);
  const skipAddBlurRef = useRef(false);
  const skipEditBlurRef = useRef(false);
  const {
    selected,
    clear: clearSelection,
    toggle: toggleSelected,
    selectOnly,
    pruneRemoved,
  } = useIgnoreMultiSelect(items);
  const [editing, setEditing] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState('');

  function cancelEdit() {
    onClearInvalid();
    setEditing(null);
    setEditDraft('');
  }

  function focusRuleButton(targetValue: string | null) {
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>('.settings-rule-row-btn');
    const match = targetValue && buttons
      ? Array.from(buttons).find((btn) => btn.dataset.ruleValue === targetValue)
      : null;
    if (match && typeof match.scrollIntoView === 'function') {
      match.scrollIntoView({ block: 'nearest' });
    }
    (match ?? addButton.current)?.focus({ preventScroll: true });
  }

  useEffect(() => {
    if (open) {
      skipAddBlurRef.current = false;
      if (scrollContainerRef.current) {
        scrollContainerRef.current.scrollTop = 0;
      }
      inputRef.current?.focus({ preventScroll: true });
    } else if (editing !== null) {
      skipEditBlurRef.current = false;
      editInputRef.current?.focus({ preventScroll: true });
      editInputRef.current?.select();
    } else if (restoreEditFocus.current) {
      const targetValue = restoreEditFocus.current;
      restoreEditFocus.current = null;
      focusRuleButton(targetValue);
    }
  }, [open, editing]);

  useEffect(() => {
    if (editing !== null && !items.includes(editing)) {
      setEditing(null);
      setEditDraft('');
    }
  }, [items, editing]);

  useEffect(() => {
    if (!open && editing === null) return;
    const onMouseDownCapture = (event: MouseEvent) => {
      if (!isDragRegionEvent(event)) return;
      if (open && document.activeElement === inputRef.current) {
        inputRef.current?.blur();
      } else if (editing !== null && document.activeElement === editInputRef.current) {
        editInputRef.current?.blur();
      }
    };
    document.addEventListener('mousedown', onMouseDownCapture, true);
    return () => {
      document.removeEventListener('mousedown', onMouseDownCapture, true);
    };
  }, [open, editing]);

  async function saveAdd(mode: 'close' | 'keep-open' | 'enter'): Promise<boolean> {
    if (inFlightAdd.current) return inFlightAdd.current;
    if (!draft.trim()) {
      if (mode === 'keep-open') {
        inputRef.current?.focus({ preventScroll: true });
        return true;
      }
      onOpenChange(false);
      if (mode === 'enter') addButton.current?.focus({ preventScroll: true });
      return true;
    }
    let task!: Promise<boolean>;
    task = (async () => {
      const savedValue = await onSubmit();
      if (savedValue === null) return false;
      if (mode === 'keep-open') {
        inputRef.current?.focus({ preventScroll: true });
        return true;
      }
      if (mode === 'enter') {
        selectOnly(savedValue);
        restoreEditFocus.current = savedValue;
      }
      onOpenChange(false);
      return true;
    })();
    inFlightAdd.current = task;
    try {
      return await task;
    } finally {
      if (inFlightAdd.current === task) inFlightAdd.current = null;
    }
  }

  async function saveEdit(restoreFocus = true): Promise<boolean> {
    if (inFlightEdit.current) return inFlightEdit.current;
    const target = editing;
    if (target === null) return false;
    const shouldRestoreFocus = restoreFocus && document.activeElement === editInputRef.current;
    if (!editDraft.trim() || editDraft === target) {
      onClearInvalid();
      if (shouldRestoreFocus) restoreEditFocus.current = target;
      setEditing((current) => (current === target ? null : current));
      setEditDraft('');
      return true;
    }
    let task!: Promise<boolean>;
    task = (async () => {
      const savedValue = await onEdit(target, editDraft);
      if (savedValue !== null) {
        selectOnly(savedValue);
        if (shouldRestoreFocus) restoreEditFocus.current = savedValue;
        setEditing((current) => (current === target ? null : current));
        setEditDraft('');
        return true;
      }
      return false;
    })();
    inFlightEdit.current = task;
    try {
      return await task;
    } finally {
      if (inFlightEdit.current === task) inFlightEdit.current = null;
    }
  }

  const hasDirtyEdit = editing !== null && Boolean(editDraft.trim()) && editDraft !== editing;

  const editFlushRef = useRef<() => 'ok' | 'blocked' | Promise<'ok' | 'blocked'>>(() => 'ok');
  editFlushRef.current = () => {
    if (inFlightEdit.current) return inFlightEdit.current.then((ok) => (ok ? 'ok' : 'blocked'));
    if (inFlightAdd.current) return inFlightAdd.current.then((ok) => (ok ? 'ok' : 'blocked'));
    if (hasDirtyEdit) {
      return saveEdit(false).then((ok) => (ok ? 'ok' : 'blocked'));
    }
    if (open && draft.trim()) {
      return saveAdd('close').then((ok) => (ok ? 'ok' : 'blocked'));
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => editFlushRef.current()), []);

  function removeTargets(targets: string[], trigger?: HTMLButtonElement, cancelledInput?: HTMLElement | null) {
    if (targets.length === 0) return;
    const shouldRestoreFocus = shouldRestoreFocusToAdd(
      targets,
      listRef.current,
      'ruleValue',
      trigger,
      cancelledInput,
    );
    void onRemove(targets).then((removed) => {
      if (!removed) return;
      pruneRemoved(targets);
      if (shouldRestoreFocus) addButton.current?.focus({ preventScroll: true });
    });
  }

  function runAfterPendingInlineCommit(value: string, action: () => void) {
    if (busy) return;
    if (open) {
      if (draft.trim()) {
        void saveAdd('close').then((saved) => {
          if (!saved) return;
          action();
        });
        return;
      }
      skipAddBlurRef.current = true;
      onOpenChange(false);
    }
    if (editing !== null && editing !== value && editDraft.trim() && editDraft !== editing) {
      void saveEdit(false).then((saved) => {
        if (!saved) return;
        action();
      });
      return;
    }
    if (editing !== null && editing !== value) cancelEdit();
    action();
  }

  const resetButton = onReset ? (
    <button
      type="button"
      className="settings-action settings-rule-reset"
      disabled={!ready || resetDisabled}
      aria-disabled={busy || undefined}
      onMouseDown={(event) => { event.preventDefault(); }}
      onClick={() => {
        if (busy) return;
        const hadOpenComposer = open;
        if (hadOpenComposer) skipAddBlurRef.current = true;
        void onReset().then((ok) => {
          if (ok) {
            cancelEdit();
            clearSelection();
          }
        }).finally(() => {
          if (hadOpenComposer) skipAddBlurRef.current = false;
        });
      }}
    >
      {resetLabel}
    </button>
  ) : undefined;

  return <IgnoreListFrame
    settingKey={settingKey}
    headingId={headingId}
    heading={heading}
    scrollId={scrollId}
    scrollContainerRef={scrollContainerRef}
    scrollContentRef={scrollContentRef}
    useOverlayScrollbar={useOverlayScrollbar}
    scrollLabel={scrollLabel}
    onBlankMouseDown={() => {
      if (!open && editing === null) clearSelection();
    }}
    addButtonRef={addButton}
    addLabel={addLabel}
    addExpanded={open}
    addDisabled={!ready}
    removeLabel={removeLabel}
    removeDisabled={!ready || selected.size === 0}
    actionsBusy={busy}
    preventToolbarFocus
    onAddClick={() => {
      if (busy) return;
      if (open) {
        void saveAdd('keep-open');
        return;
      }
      if (hasDirtyEdit) {
        void saveEdit(false).then((saved) => {
          if (!saved) return;
          clearSelection();
          onOpenChange(true);
        });
        return;
      }
      cancelEdit();
      clearSelection();
      onOpenChange(true);
    }}
    onRemoveClick={(trigger) => {
      if (busy || selected.size === 0) return;
      const targets = items.filter((entry) => selected.has(entry));
      const cancelledInput = editing !== null ? editInputRef.current : (open ? inputRef.current : null);
      if (open) {
        skipAddBlurRef.current = true;
        onOpenChange(false);
      }
      if (editing !== null) {
        skipEditBlurRef.current = true;
        cancelEdit();
      } else {
        onClearInvalid();
      }
      removeTargets(targets, trigger, cancelledInput);
    }}
    footerEnd={resetButton}
  >
    {open && (
      <div className="settings-rule-row settings-rule-row-editing settings-rule-composer">
        <form
          className="settings-rule-inline-editor"
          onSubmit={(event) => {
            event.preventDefault();
            void saveAdd('enter');
          }}
        >
          <input
            ref={inputRef}
            type="text"
            className="settings-text-input settings-rule-input"
            value={draft}
            disabled={!ready}
            readOnly={busy}
            spellCheck={false}
            autoComplete="off"
            aria-label={heading}
            aria-invalid={invalid || undefined}
            placeholder={placeholder}
            onChange={(event) => onDraftChange(event.target.value)}
            onFocus={() => { skipAddBlurRef.current = false; }}
            onBlur={() => {
              if (skipAddBlurRef.current || busy || inFlightAdd.current) return;
              void saveAdd('close');
            }}
            onKeyDown={(event) => {
              if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                skipAddBlurRef.current = true;
                onOpenChange(false);
                addButton.current?.focus({ preventScroll: true });
              }
            }}
          />
        </form>
      </div>
    )}

    {items.length > 0 ? (
      <ul ref={listRef} className="settings-rule-list" role="list" aria-labelledby={headingId}>
        {items.map((value, index) => {
          const isSelected = selected.has(value);
          if (editing === value) {
            return <li className="settings-rule-row settings-rule-row-editing" key={value}>
              <form className="settings-rule-inline-editor" onSubmit={(event) => { event.preventDefault(); void saveEdit(true); }}>
                <input
                  ref={editInputRef}
                  type="text"
                  className="settings-text-input settings-rule-edit-input"
                  value={editDraft}
                  disabled={!ready}
                  readOnly={busy}
                  spellCheck={false}
                  autoComplete="off"
                  aria-label={editLabel(value)}
                  aria-invalid={invalid || undefined}
                  onChange={(event) => { setEditDraft(event.target.value); onClearInvalid(); }}
                  onFocus={() => { skipEditBlurRef.current = false; }}
                  onBlur={() => {
                    if (skipEditBlurRef.current || busy || inFlightEdit.current) return;
                    const trimmed = editDraft.trim();
                    if (!trimmed || editDraft === editing) {
                      cancelEdit();
                    } else {
                      void saveEdit(false);
                    }
                  }}
                  onKeyDown={(event) => {
                    if (event.key === 'Escape') {
                      event.preventDefault();
                      event.stopPropagation();
                      skipEditBlurRef.current = true;
                      restoreEditFocus.current = value;
                      cancelEdit();
                    }
                  }}
                />
              </form>
            </li>;
          }
          const startInlineEdit = () => {
            onClearInvalid();
            selectOnly(value);
            setEditing(value);
            setEditDraft(value);
          };
          return <li className="settings-rule-row" data-selected={isSelected ? 'true' : undefined} key={value}>
            <button
              type="button"
              data-rule-value={value}
              data-selected={isSelected ? 'true' : undefined}
              aria-pressed={isSelected}
              className="settings-rule-row-btn"
              disabled={!ready}
              aria-disabled={busy || undefined}
              onMouseDown={(event) => { if (editing !== null || open) event.preventDefault(); }}
              onClick={(event) => {
                if (event.detail >= 2) return;
                runAfterPendingInlineCommit(value, () => {
                  onClearInvalid();
                  toggleSelected(value);
                });
              }}
              onDoubleClick={() => {
                runAfterPendingInlineCommit(value, startInlineEdit);
              }}
              onKeyDown={(event) => {
                if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                  event.preventDefault();
                  const delta = event.key === 'ArrowDown' ? 1 : -1;
                  const nextIndex = Math.max(0, Math.min(items.length - 1, index + delta));
                  const nextValue = items[nextIndex];
                  selectOnly(nextValue);
                  focusRuleButton(nextValue);
                  return;
                }
                if (event.key === 'F2' && !busy) {
                  event.preventDefault();
                  runAfterPendingInlineCommit(value, startInlineEdit);
                  return;
                }
                if (event.key === 'Escape' && selected.size > 0) {
                  event.preventDefault();
                  event.stopPropagation();
                  clearSelection();
                  return;
                }
                if ((event.key === 'Backspace' || event.key === 'Delete') && selected.size > 0 && !busy) {
                  event.preventDefault();
                  const targets = items.filter((entry) => selected.has(entry));
                  const trigger = selected.has(value) ? event.currentTarget : undefined;
                  onClearInvalid();
                  removeTargets(targets, trigger);
                }
              }}
            >
              <code className="settings-rule-code">{value}</code>
            </button>
          </li>;
        })}
      </ul>
    ) : (
      !open && <div className="settings-rule-empty">{emptyText}</div>
    )}
  </IgnoreListFrame>;
}

const ICON_HYDRATE_BATCH_SIZE = 24;
const PICKER_ROW_HEIGHT_PX = 32;
const PICKER_ROW_GAP_PX = 1;
const PICKER_ROW_STRIDE_PX = PICKER_ROW_HEIGHT_PX + PICKER_ROW_GAP_PX;
const PICKER_OVERSCAN_ROWS = 5;
const PICKER_DEFAULT_VIEWPORT_PX = 284;
const PICKER_ACTIVITY_DELAY_MS = 250;

const ExcludedAppPickerRow = memo(function ExcludedAppPickerRow({
  entry,
  index,
  iconUrl,
  added,
  selected,
  active,
  submitting,
  addedLabel,
  onToggle,
}: {
  entry: IndexedAppCandidate<ExcludedAppCandidate>;
  index: number;
  iconUrl?: string;
  added: boolean;
  selected: boolean;
  active: boolean;
  submitting: boolean;
  addedLabel: string;
  onToggle: (candidate: ExcludedAppCandidate) => void;
}) {
  const { item, secondaryId } = entry;
  return <li
    className="ignore-app-picker-virtual-item"
    role="presentation"
    style={{ top: `${index * PICKER_ROW_STRIDE_PX}px` }}
  >
    <button
      type="button"
      role="option"
      tabIndex={-1}
      className="ignore-app-picker-row"
      data-app-bundle={item.bundleId}
      data-selected={selected ? 'true' : undefined}
      data-active={active ? 'true' : undefined}
      aria-selected={selected}
      disabled={added || submitting}
      onMouseDown={(event) => { event.preventDefault(); }}
      onClick={() => onToggle(item)}
    >
      <ExcludedAppIcon url={iconUrl} size={16} />
      <span className="ignore-app-picker-row-main">
        <span className="ignore-app-picker-name">{item.name}</span>
        <span className="ignore-app-picker-id">{secondaryId}</span>
      </span>
      {added ? (
        <span className="ignore-app-picker-badge">
          <Check size={11} strokeWidth={2.2} aria-hidden="true" />
          <span>{addedLabel}</span>
        </span>
      ) : selected ? (
        <span className="ignore-app-picker-check" aria-hidden="true">
          <Check size={13} strokeWidth={2.4} />
        </span>
      ) : null}
    </button>
  </li>;
});

function ExcludedAppPickerDialog({
  t,
  initialCandidates,
  excludedBundleIds,
  submitting,
  onConfirm,
  onBrowse,
  onClose,
}: {
  t: ViewProps['t'];
  initialCandidates: readonly ExcludedAppCandidate[];
  excludedBundleIds: ReadonlySet<string>;
  submitting: boolean;
  onConfirm: (candidates: readonly ExcludedAppCandidate[]) => Promise<void>;
  onBrowse: () => void;
  onClose: () => void;
}) {
  const indexedCandidates = useMemo(
    () => indexAppCandidates(initialCandidates),
    [initialCandidates],
  );
  const [hydratedIcons, setHydratedIcons] = useState<Record<string, string>>({});
  const [query, setQuery] = useState('');
  const [selectedBundleIds, setSelectedBundleIds] = useState<Set<string>>(() => new Set());
  const [activeBundleId, setActiveBundleId] = useState<string | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(PICKER_DEFAULT_VIEWPORT_PX);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const mountedRef = useRef(true);
  const requestedIconsRef = useRef<Set<string>>(new Set());
  const pointerPosRef = useRef<{ x: number; y: number } | null>(getLastPointerPosition());
  const excludedRef = useRef(excludedBundleIds);
  excludedRef.current = excludedBundleIds;
  const submittingRef = useRef(submitting);
  submittingRef.current = submitting;

  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);

  useLayoutEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const syncHeight = () => {
      const next = el.clientHeight > 0 ? el.clientHeight : PICKER_DEFAULT_VIEWPORT_PX;
      setViewportHeight((prev) => (prev === next ? prev : next));
    };
    syncHeight();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(syncHeight);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const normalizedQuery = query.trim().toLowerCase();
  const searching = normalizedQuery.length > 0;

  const filtered = useMemo(
    () => filterAndRankAppCandidates(indexedCandidates, query),
    [indexedCandidates, query],
  );

  useEffect(() => {
    if (listRef.current && listRef.current.scrollTop !== 0) {
      listRef.current.scrollTop = 0;
    }
    setScrollTop(0);
  }, [normalizedQuery]);

  const effectiveViewport = viewportHeight > 0 ? viewportHeight : PICKER_DEFAULT_VIEWPORT_PX;
  const visibleCount = Math.ceil(effectiveViewport / PICKER_ROW_STRIDE_PX);
  const rawStart = Math.floor(scrollTop / PICKER_ROW_STRIDE_PX);
  const startIndex = Math.max(0, rawStart - PICKER_OVERSCAN_ROWS);
  const endIndex = Math.min(filtered.length, rawStart + visibleCount + PICKER_OVERSCAN_ROWS);
  const totalHeight = filtered.length > 0
    ? filtered.length * PICKER_ROW_STRIDE_PX - PICKER_ROW_GAP_PX
    : 0;

  // Viewport-demand icon hydration: only request icons for rows entering the active slice.
  useEffect(() => {
    if (startIndex >= endIndex) return;
    const missing: string[] = [];
    for (let i = startIndex; i < endIndex && missing.length < ICON_HYDRATE_BATCH_SIZE; i += 1) {
      const candidate = filtered[i]?.item;
      if (!candidate || candidate.iconDataUrl) continue;
      if (Object.hasOwn(hydratedIcons, candidate.bundleId)) continue;
      if (requestedIconsRef.current.has(candidate.bundleId)) continue;
      requestedIconsRef.current.add(candidate.bundleId);
      missing.push(candidate.bundleId);
    }
    if (missing.length === 0) return;

    void invoke<Record<string, string>>('clipboard_excluded_app_icons', { bundleIds: missing })
      .then((icons) => {
        if (!mountedRef.current || !icons || Object.keys(icons).length === 0) return;
        setHydratedIcons((prev) => {
          let changed = false;
          const next = { ...prev };
          for (const [bundleId, dataUrl] of Object.entries(icons)) {
            if (typeof dataUrl === 'string' && dataUrl.length > 0 && next[bundleId] !== dataUrl) {
              next[bundleId] = dataUrl;
              changed = true;
            }
          }
          return changed ? next : prev;
        });
      })
      .catch(() => {
        // Best-effort icons; fallback glyph stays visible without blocking picker.
      });
  }, [filtered, startIndex, endIndex, hydratedIcons]);

  const selectableEntries = useMemo(
    () => filtered
      .map((entry, filteredIndex) => ({ entry, filteredIndex }))
      .filter(({ entry }) => !excludedBundleIds.has(entry.bundleIdLower)),
    [filtered, excludedBundleIds],
  );

  const selectedCandidates = useMemo(
    () => initialCandidates.filter((item) => {
      const key = item.bundleId.toLowerCase();
      return selectedBundleIds.has(key) && !excludedBundleIds.has(key);
    }),
    [initialCandidates, selectedBundleIds, excludedBundleIds],
  );

  useEffect(() => {
    if (activeBundleId !== null && !selectableEntries.some(({ entry }) => entry.item.bundleId === activeBundleId)) {
      setActiveBundleId(null);
    }
  }, [activeBundleId, selectableEntries]);

  const toggleCandidateSelection = useCallback((candidate: ExcludedAppCandidate) => {
    const key = candidate.bundleId.toLowerCase();
    if (submittingRef.current || excludedRef.current.has(key)) return;
    setSelectedBundleIds((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }, []);

  function scrollIndexIntoView(filteredIndex: number) {
    const container = listRef.current;
    if (!container) return;
    const itemTop = filteredIndex * PICKER_ROW_STRIDE_PX;
    const itemBottom = itemTop + PICKER_ROW_HEIGHT_PX;
    const viewHeight = container.clientHeight > 0 ? container.clientHeight : PICKER_DEFAULT_VIEWPORT_PX;
    if (itemTop < container.scrollTop) {
      container.scrollTop = itemTop;
      setScrollTop(itemTop);
    } else if (itemBottom > container.scrollTop + viewHeight) {
      const nextTop = Math.max(0, itemBottom - viewHeight);
      container.scrollTop = nextTop;
      setScrollTop(nextTop);
    }
  }

  function stepActive(delta: 1 | -1) {
    if (selectableEntries.length === 0) return;
    suppressHover();
    const currentIndex = activeBundleId === null
      ? -1
      : selectableEntries.findIndex(({ entry }) => entry.item.bundleId === activeBundleId);
    const nextIndex = currentIndex < 0
      ? (delta > 0 ? 0 : selectableEntries.length - 1)
      : (currentIndex + delta + selectableEntries.length) % selectableEntries.length;
    const next = selectableEntries[nextIndex];
    if (!next) return;
    setActiveBundleId(next.entry.item.bundleId);
    scrollIndexIntoView(next.filteredIndex);
  }

  function handleSearchKeyDown(event: React.KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      event.stopPropagation();
      stepActive(1);
      return;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      event.stopPropagation();
      stepActive(-1);
      return;
    }
    if (event.key === 'Enter' && !submitting) {
      if (activeBundleId !== null) {
        const target = selectableEntries.find(({ entry }) => entry.item.bundleId === activeBundleId);
        if (target) {
          event.preventDefault();
          event.stopPropagation();
          toggleCandidateSelection(target.entry.item);
        }
        return;
      }
      if (searching && selectableEntries.length > 0) {
        const first = selectableEntries[0].entry;
        event.preventDefault();
        event.stopPropagation();
        if (selectedBundleIds.has(first.bundleIdLower)) {
          if (selectedCandidates.length > 0) void onConfirm(selectedCandidates);
        } else {
          toggleCandidateSelection(first.item);
        }
        return;
      }
      if (selectedCandidates.length > 0) {
        event.preventDefault();
        event.stopPropagation();
        void onConfirm(selectedCandidates);
      }
    }
  }

  function handleDialogPointerMove(event: React.PointerEvent<HTMLDivElement>) {
    if (event.pointerType === 'touch') return;
    const prev = pointerPosRef.current;
    if (prev && prev.x === event.clientX && prev.y === event.clientY) return;
    pointerPosRef.current = { x: event.clientX, y: event.clientY };
    if (activeBundleId !== null) setActiveBundleId(null);
  }

  const addedLabel = t('ignoreAppPickerAdded');
  const visibleRows: ReactNode[] = [];
  for (let i = startIndex; i < endIndex; i += 1) {
    const entry = filtered[i];
    const added = excludedBundleIds.has(entry.bundleIdLower);
    const selected = !added && selectedBundleIds.has(entry.bundleIdLower);
    const active = !added && activeBundleId === entry.item.bundleId;
    const iconUrl = entry.item.iconDataUrl ?? hydratedIcons[entry.item.bundleId];
    visibleRows.push(
      <ExcludedAppPickerRow
        key={entry.item.bundleId}
        entry={entry}
        index={i}
        iconUrl={iconUrl}
        added={added}
        selected={selected}
        active={active}
        submitting={submitting}
        addedLabel={addedLabel}
        onToggle={toggleCandidateSelection}
      />,
    );
  }

  return <SettingsDialog
    className="ignore-app-picker-dialog"
    title={t('ignoreAppPickerTitle')}
    icon={<AppWindow size={15} strokeWidth={1.8} />}
    onClose={onClose}
    loading={submitting}
    dismissDisabled={submitting}
    loadingLabel={t('working')}
  >
    <div className="ignore-app-picker-surface" onPointerMove={handleDialogPointerMove}>
      <div className="ignore-app-picker-body">
        <div className="ignore-app-picker-search-wrap">
          <Search className="ignore-app-picker-search-icon" size={13} strokeWidth={2} aria-hidden="true" />
          <input
            ref={searchRef}
            type="text"
            data-initial-focus=""
            className="settings-text-input ignore-app-picker-search"
            value={query}
            spellCheck={false}
            autoComplete="off"
            aria-label={t('ignoreAppPickerSearchPlaceholder')}
            placeholder={t('ignoreAppPickerSearchPlaceholder')}
            onChange={(event) => setQuery(event.target.value)}
            onBlur={() => { if (activeBundleId !== null) setActiveBundleId(null); }}
            onKeyDown={handleSearchKeyDown}
          />
          {query.length > 0 && (
            <button
              type="button"
              className="ignore-app-picker-clear"
              aria-label={t('ignoreAppPickerClearSearch')}
              onMouseDown={(event) => { event.preventDefault(); }}
              onClick={() => {
                setQuery('');
                searchRef.current?.focus({ preventScroll: true });
              }}
            >
              <X size={10} strokeWidth={2.3} aria-hidden="true" />
            </button>
          )}
        </div>

        <div
          ref={listRef}
          className="ignore-app-picker-list"
          data-dialog-arrow-owner="true"
          onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
        >
          {filtered.length === 0 ? (
            <div className="ignore-app-picker-empty">
              {searching ? t('ignoreAppPickerNoMatches') : t('ignoreAppPickerEmpty')}
            </div>
          ) : (
            <ul
              className="ignore-app-picker-virtual-list"
              role="listbox"
              aria-multiselectable="true"
              aria-label={t('ignoreAppPickerTitle')}
              style={{ height: `${totalHeight}px` }}
            >
              {visibleRows}
            </ul>
          )}
        </div>
      </div>

      <div className="settings-dialog-actions">
        <button
          type="button"
          className="settings-action ignore-app-picker-browse"
          disabled={submitting}
          onClick={onBrowse}
        >
          <Plus size={13} strokeWidth={2} aria-hidden="true" />
          <span>{t('ignoreAppPickerBrowse')}</span>
        </button>
        <button
          type="button"
          className="settings-action"
          disabled={submitting}
          onClick={onClose}
        >
          {t('clipboardCancel')}
        </button>
        <button
          type="button"
          className="settings-action ignore-app-picker-confirm"
          disabled={selectedCandidates.length === 0 || submitting}
          onClick={() => {
            if (selectedCandidates.length === 0 || submitting) return;
            void onConfirm(selectedCandidates);
          }}
        >
          {t('bookmarkPickerConfirm')}
        </button>
      </div>
    </div>
  </SettingsDialog>;
}

function IgnoreAppsPanel({
  t,
  state,
  useCandidatesPicker,
  useOverlayScrollbar,
  activity,
}: {
  t: ViewProps['t'];
  state: OptionsState;
  useCandidatesPicker: boolean;
  useOverlayScrollbar: boolean;
  activity?: ActivityTracker;
}) {
  const toast = useSettingsToast();
  const scrollId = useId();
  const [busy, setBusy] = useState(false);
  const [loadingCandidates, setLoadingCandidates] = useState(false);
  const [pickerCandidates, setPickerCandidates] = useState<ExcludedAppCandidate[] | null>(null);
  const pending = useRef(false);
  const loadingCandidatesRef = useRef(false);
  const scanTokenRef = useRef(0);
  const mountedRef = useRef(true);
  const add = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const scrollContentRef = useRef<HTMLDivElement>(null);
  const apps = state.options?.excludedApps;
  const appBundleIds = useMemo(() => (apps ?? []).map((app) => app.bundleId), [apps]);
  const excludedBundleIds = useMemo(
    () => new Set(appBundleIds.map((id) => id.toLowerCase())),
    [appBundleIds],
  );
  const duplicateAppNames = useMemo(() => {
    const seen = new Set<string>();
    const dupes = new Set<string>();
    for (const app of apps ?? []) {
      if (seen.has(app.name)) dupes.add(app.name);
      else seen.add(app.name);
    }
    return dupes;
  }, [apps]);
  const {
    selected: selectedBundleIds,
    clear: clearSelectedApps,
    toggle: toggleSelectedApp,
    selectOnly: selectOnlyApp,
    pruneRemoved: pruneRemovedApps,
  } = useIgnoreMultiSelect(appBundleIds);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      scanTokenRef.current += 1;
    };
  }, []);

  function focusAppButton(bundleId: string) {
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>('.settings-rule-row-btn');
    const match = buttons
      ? Array.from(buttons).find((btn) => btn.dataset.appBundle === bundleId)
      : null;
    if (match && typeof match.scrollIntoView === 'function') {
      match.scrollIntoView({ block: 'nearest' });
    }
    match?.focus({ preventScroll: true });
  }

  async function runAppMutation(
    task: () => Promise<ExcludedApp[] | null>,
    onApplied?: (next: ExcludedApp[]) => void,
  ): Promise<boolean> {
    if (pending.current) return false;
    pending.current = true;
    setBusy(true);
    try {
      const next = await task();
      if (next) {
        onApplied?.(next);
        state.setOptions((previous) => previous && { ...previous, excludedApps: next });
      }
      return true;
    } catch (err) {
      if (errorCode(err) === 'clipboard_exclusions_full') toast.error(t('clipboardExclusionsFull'));
      else toast.error(t('clipboardManageAppsFailed'));
      return false;
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }

  async function openCandidatesPicker() {
    if (pending.current || loadingCandidatesRef.current) return;
    loadingCandidatesRef.current = true;
    setLoadingCandidates(true);
    const token = ++scanTokenRef.current;
    let endActivity: () => void = () => {};
    const activityTimer = window.setTimeout(() => {
      if (mountedRef.current && scanTokenRef.current === token) {
        endActivity = beginActivity(activity);
      }
    }, PICKER_ACTIVITY_DELAY_MS);
    try {
      const list = await invoke<ExcludedAppCandidate[]>('clipboard_excluded_app_candidates');
      if (!mountedRef.current || scanTokenRef.current !== token) return;
      setPickerCandidates(Array.isArray(list) ? list : []);
    } catch {
      if (!mountedRef.current || scanTokenRef.current !== token) return;
      toast.error(t('ignoreAppPickerLoadFailed'));
    } finally {
      window.clearTimeout(activityTimer);
      endActivity();
      if (mountedRef.current && scanTokenRef.current === token) {
        loadingCandidatesRef.current = false;
        setLoadingCandidates(false);
      }
    }
  }

  async function pickExcludedApp() {
    await runAppMutation(() => invoke<ExcludedApp[] | null>('clipboard_excluded_app_pick'));
  }

  async function removeExcludedApps(bundleIds: string[], trigger?: HTMLButtonElement) {
    if (bundleIds.length === 0) return;
    const shouldRestoreFocus = shouldRestoreFocusToAdd(
      bundleIds,
      listRef.current,
      'appBundle',
      trigger,
    );
    await runAppMutation(
      () => (bundleIds.length === 1
        ? invoke<ExcludedApp[]>('clipboard_excluded_app_remove', { bundleId: bundleIds[0] })
        : invoke<ExcludedApp[]>('clipboard_excluded_app_remove', { bundleIds })),
      () => {
        pruneRemovedApps(bundleIds);
        if (shouldRestoreFocus) add.current?.focus({ preventScroll: true });
      },
    );
  }

  async function addCandidates(selected: readonly ExcludedAppCandidate[]) {
    if (selected.length === 0) return;
    const ok = await runAppMutation(() => invoke<ExcludedApp[]>('clipboard_excluded_app_add', {
      apps: selected.map((candidate) => ({
        bundleId: candidate.bundleId,
        name: candidate.name,
      })),
    }));
    if (ok) setPickerCandidates(null);
  }

  const actionsBusy = busy || loadingCandidates;

  return <>
    <IgnoreListFrame
      settingKey="clipboard.excludedApps"
      headingId="clipboard-excluded-heading"
      heading={t('ignoreTabApps')}
      scrollId={scrollId}
      scrollContainerRef={scrollContainerRef}
      scrollContentRef={scrollContentRef}
      useOverlayScrollbar={useOverlayScrollbar}
      scrollLabel={t('scrollNamedAria').replace('{label}', t('ignoreTabApps'))}
      onBlankMouseDown={clearSelectedApps}
      addButtonRef={add}
      addLabel={t('clipboardAddApp')}
      addDisabled={!apps}
      removeLabel={t('clipboardRemoveSelectedApp')}
      removeDisabled={!apps || selectedBundleIds.size === 0}
      actionsBusy={actionsBusy}
      onAddClick={() => {
        if (pending.current || loadingCandidatesRef.current || busy) return;
        if (useCandidatesPicker) void openCandidatesPicker();
        else void pickExcludedApp();
      }}
      onRemoveClick={(trigger) => {
        if (!apps || selectedBundleIds.size === 0 || loadingCandidatesRef.current) return;
        const targets = apps
          .map((app) => app.bundleId)
          .filter((id) => selectedBundleIds.has(id));
        if (targets.length === 0) return;
        void removeExcludedApps(targets, trigger);
      }}
    >
      {apps && apps.length > 0 ? (
        <ul ref={listRef} className="settings-rule-list" role="list" aria-labelledby="clipboard-excluded-heading">
          {apps.map(({ bundleId, name, iconDataUrl }, index) => {
            const duplicate = duplicateAppNames.has(name);
            const isSelected = selectedBundleIds.has(bundleId);
            return <li className="settings-rule-row" data-selected={isSelected ? 'true' : undefined} key={bundleId}>
              <button
                type="button"
                className="settings-rule-row-btn"
                data-app-bundle={bundleId}
                data-selected={isSelected ? 'true' : undefined}
                aria-pressed={isSelected}
                aria-disabled={actionsBusy || undefined}
                onClick={() => {
                  if (actionsBusy) return;
                  toggleSelectedApp(bundleId);
                }}
                onKeyDown={(event) => {
                  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                    event.preventDefault();
                    const delta = event.key === 'ArrowDown' ? 1 : -1;
                    const nextIndex = Math.max(0, Math.min(apps.length - 1, index + delta));
                    const nextBundleId = apps[nextIndex].bundleId;
                    selectOnlyApp(nextBundleId);
                    focusAppButton(nextBundleId);
                    return;
                  }
                  if (event.key === 'Escape' && selectedBundleIds.size > 0) {
                    event.preventDefault();
                    event.stopPropagation();
                    clearSelectedApps();
                    return;
                  }
                  if ((event.key === 'Backspace' || event.key === 'Delete') && selectedBundleIds.size > 0 && !actionsBusy) {
                    event.preventDefault();
                    const targets = apps
                      .map((app) => app.bundleId)
                      .filter((id) => selectedBundleIds.has(id));
                    if (targets.length === 0) return;
                    const trigger = selectedBundleIds.has(bundleId) ? event.currentTarget : undefined;
                    void removeExcludedApps(targets, trigger);
                  }
                }}
              >
                <ExcludedAppIcon url={iconDataUrl} />
                <span className="settings-rule-app-name">{name}</span>
                {duplicate && <span className="settings-rule-app-bundle">{bundleId}</span>}
              </button>
            </li>;
          })}
        </ul>
      ) : (
        <div className="settings-rule-empty">{t('ignoreAppsEmpty')}</div>
      )}
    </IgnoreListFrame>

    {pickerCandidates !== null && (
      <ExcludedAppPickerDialog
        t={t}
        initialCandidates={pickerCandidates}
        excludedBundleIds={excludedBundleIds}
        submitting={busy}
        onConfirm={addCandidates}
        onBrowse={() => {
          if (pending.current) return;
          setPickerCandidates(null);
          void pickExcludedApp();
        }}
        onClose={() => { if (!pending.current) setPickerCandidates(null); }}
      />
    )}
  </>;
}

export function IgnoreTabSettings({
  t,
  snapshot,
  native,
  activity,
  initialSubTab = 'apps',
}: Pick<ViewProps, 't' | 'snapshot' | 'native'> & Partial<Pick<ViewProps, 'activity'>> & {
  initialSubTab?: IgnoreSubTab;
}) {
  const toast = useSettingsToast();
  const supportsIgnoredTypes = hasIgnoredPasteboardTypes(snapshot.capabilities);
  const useCandidatesPicker = hasExcludedAppCandidates(snapshot.capabilities);
  const normalizedInitialSubTab: IgnoreSubTab = !supportsIgnoredTypes && initialSubTab === 'types'
    ? 'apps'
    : initialSubTab;
  const [subTab, setSubTab] = useState<IgnoreSubTab>(normalizedInitialSubTab);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const canManage = native && !snapshot.storageError;
  const canCapture = canManage && snapshot.capabilities.clipboardWrite;
  const storageUnavailable = Boolean(snapshot.storageError);
  const state = useClipboardOptions(canManage, activity);

  const effectiveSubTab: IgnoreSubTab = !supportsIgnoredTypes && subTab === 'types' ? 'apps' : subTab;
  const ignoredTypes = state.options?.ignoredPasteboardTypes ?? [];
  const ignoredRegexps = state.options?.ignoredRegexps ?? [];
  const defaultIgnoredTypes: readonly string[] = supportsIgnoredTypes ? DEFAULT_IGNORED_PASTEBOARD_TYPES : [];
  const isDefaultIgnoredTypes = ignoredTypes.length === defaultIgnoredTypes.length
    && defaultIgnoredTypes.every((item) => ignoredTypes.includes(item));

  const [typeOpen, setTypeOpen] = useState(false);
  const [typeDraft, setTypeDraft] = useState('');
  const [typeInvalid, setTypeInvalid] = useState(false);
  const [regexOpen, setRegexOpen] = useState(false);
  const [regexDraft, setRegexDraft] = useState('');
  const [regexInvalid, setRegexInvalid] = useState(false);

  useEffect(() => {
    setSubTab(normalizedInitialSubTab);
  }, [normalizedInitialSubTab]);

  function handleRuleError(
    err: unknown,
    setInvalid: (value: boolean) => void,
    invalidKey: 'clipboardInvalidPasteboardType' | 'clipboardInvalidRegex',
    candidateValue?: string,
  ) {
    if (errorCode(err) === 'clipboard_exclusions_full') toast.error(t('clipboardExclusionsFull'));
    else if (isRuleFormatError(err)) {
      setInvalid(true);
      if (invalidKey === 'clipboardInvalidRegex' && candidateValue && new TextEncoder().encode(candidateValue).length > 512) {
        toast.error(t('clipboardRegexTooLong'));
      } else {
        toast.error(t(invalidKey));
      }
    } else toast.error(t('clipboardSettingsSaveFailed'));
  }

  async function submitType(): Promise<string | null> {
    if (pending.current || !state.options) return null;
    const value = typeDraft.trim();
    if (!value) return null;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_add', { pasteboardType: value });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeDraft('');
      return value;
    } catch (err) {
      handleRuleError(err, setTypeInvalid, 'clipboardInvalidPasteboardType');
      return null;
    } finally { pending.current = false; setBusy(false); }
  }

  async function updateType(oldPasteboardType: string, nextValue: string): Promise<string | null> {
    if (pending.current || !state.options) return null;
    const value = nextValue.trim();
    if (!value) {
      setTypeInvalid(true);
      toast.error(t('clipboardInvalidPasteboardType'));
      return null;
    }
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_update', { oldPasteboardType, newPasteboardType: value });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      return value;
    } catch (err) {
      handleRuleError(err, setTypeInvalid, 'clipboardInvalidPasteboardType');
      return null;
    } finally { pending.current = false; setBusy(false); }
  }

  async function removeType(pasteboardTypes: string[]): Promise<boolean> {
    if (pending.current || pasteboardTypes.length === 0) return false;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const payload = pasteboardTypes.length === 1
        ? { pasteboardType: pasteboardTypes[0] }
        : { pasteboardTypes };
      const next = await invoke<string[]>('clipboard_ignored_type_remove', payload);
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      return true;
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function resetTypes(): Promise<boolean> {
    if (pending.current || !state.options) return false;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_types_reset');
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeOpen(false);
      setTypeDraft('');
      toast.success(t('settingsResetDone'));
      return true;
    } catch {
      toast.error(t('settingsResetFailed'));
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function submitRegex(): Promise<string | null> {
    if (pending.current || !state.options) return null;
    if (!regexDraft.trim()) return null;
    const value = regexDraft;
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_add', { pattern: value });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
      setRegexDraft('');
      return value;
    } catch (err) {
      handleRuleError(err, setRegexInvalid, 'clipboardInvalidRegex', value);
      return null;
    } finally { pending.current = false; setBusy(false); }
  }

  async function updateRegex(oldPattern: string, nextValue: string): Promise<string | null> {
    if (pending.current || !state.options) return null;
    if (!nextValue.trim()) {
      setRegexInvalid(true);
      toast.error(t('clipboardInvalidRegex'));
      return null;
    }
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_update', { oldPattern, newPattern: nextValue });
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
      return nextValue;
    } catch (err) {
      handleRuleError(err, setRegexInvalid, 'clipboardInvalidRegex', nextValue);
      return null;
    } finally { pending.current = false; setBusy(false); }
  }

  async function removeRegex(patterns: string[]): Promise<boolean> {
    if (pending.current || patterns.length === 0) return false;
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const payload = patterns.length === 1
        ? { pattern: patterns[0] }
        : { patterns };
      const next = await invoke<string[]>('clipboard_ignored_regex_remove', payload);
      state.setOptions((previous) => previous && { ...previous, ignoredRegexps: next });
      return true;
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  const segmentTabs: readonly { id: IgnoreSubTab; labelKey: 'ignoreTabApps' | 'ignoreTabTypes' | 'ignoreTabRegex' }[] = supportsIgnoredTypes
    ? [
      { id: 'apps', labelKey: 'ignoreTabApps' },
      { id: 'types', labelKey: 'ignoreTabTypes' },
      { id: 'regex', labelKey: 'ignoreTabRegex' },
    ]
    : [
      { id: 'apps', labelKey: 'ignoreTabApps' },
      { id: 'regex', labelKey: 'ignoreTabRegex' },
    ];
  const segmentRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const subTabIndex = Math.max(0, segmentTabs.findIndex((tab) => tab.id === effectiveSubTab));
  const subTabGlide = useSegmentedGlide(subTabIndex);
  const switchSubTab = (next: IgnoreSubTab, focusTab = false) => {
    if (next === effectiveSubTab) return;
    const result = flushSettingsBeforeClose('navigate');
    const commit = () => {
      setSubTab(next);
      if (focusTab) {
        const nextIndex = segmentTabs.findIndex((tab) => tab.id === next);
        segmentRefs.current[nextIndex]?.focus({ preventScroll: true });
      }
    };
    if (result === 'ok') { commit(); return; }
    if (result === 'blocked') return;
    void result.then((outcome) => { if (outcome === 'ok') commit(); });
  };

  // Cross-platform: Windows WebView2 uses classic layout-taking scrollbars; pair hidden
  // native scrollbars inside the fixed Ignore list box with a zero-shift overlay scrollbar.
  const useOverlayScrollbar = snapshot.capabilities.platform === 'windows';

  let body: ReactNode = null;
  if (!canCapture) {
    body = <p className="settings-callout">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</p>;
  } else if (effectiveSubTab === 'apps') {
    body = <IgnoreAppsPanel
      t={t}
      state={state}
      useCandidatesPicker={useCandidatesPicker}
      useOverlayScrollbar={useOverlayScrollbar}
      activity={activity}
    />;
  } else if (effectiveSubTab === 'types' && supportsIgnoredTypes) {
    body = <IgnoreRulePanel
      key="types"
      settingKey="clipboard.ignoredTypes"
      headingId="clipboard-ignored-types-heading"
      heading={t('ignoreTabTypes')}
      emptyText={t('ignoreTypesEmpty')}
      addLabel={t('clipboardAddType')}
      removeLabel={t('clipboardRemoveSelectedType')}
      resetLabel={t('clipboardResetTypes')}
      resetDisabled={isDefaultIgnoredTypes}
      placeholder={t('clipboardIgnoredTypesPlaceholder')}
      items={ignoredTypes}
      editLabel={(value) => t('clipboardEditType').replace('{type}', value)}
      open={typeOpen}
      onOpenChange={(next) => { setTypeOpen(next); if (!next) { setTypeDraft(''); setTypeInvalid(false); } }}
      draft={typeDraft}
      onDraftChange={(value) => { setTypeDraft(value); setTypeInvalid(false); }}
      invalid={typeInvalid}
      onClearInvalid={() => setTypeInvalid(false)}
      ready={Boolean(state.options)}
      busy={busy}
      useOverlayScrollbar={useOverlayScrollbar}
      scrollLabel={t('scrollNamedAria').replace('{label}', t('ignoreTabTypes'))}
      onSubmit={submitType}
      onEdit={updateType}
      onRemove={removeType}
      onReset={resetTypes}
    />;
  } else {
    body = <IgnoreRulePanel
      key="regex"
      settingKey="clipboard.ignoredRegex"
      headingId="clipboard-ignored-regex-heading"
      heading={t('ignoreTabRegex')}
      emptyText={t('ignoreRegexEmpty')}
      addLabel={t('clipboardAddRegex')}
      removeLabel={t('clipboardRemoveSelectedRegex')}
      placeholder={t('clipboardIgnoredRegexPlaceholder')}
      items={ignoredRegexps}
      editLabel={(value) => t('clipboardEditRegex').replace('{pattern}', value)}
      open={regexOpen}
      onOpenChange={(next) => { setRegexOpen(next); if (!next) { setRegexDraft(''); setRegexInvalid(false); } }}
      draft={regexDraft}
      onDraftChange={(value) => { setRegexDraft(value); setRegexInvalid(false); }}
      invalid={regexInvalid}
      onClearInvalid={() => setRegexInvalid(false)}
      ready={Boolean(state.options)}
      busy={busy}
      useOverlayScrollbar={useOverlayScrollbar}
      scrollLabel={t('scrollNamedAria').replace('{label}', t('ignoreTabRegex'))}
      onSubmit={submitRegex}
      onEdit={updateRegex}
      onRemove={removeRegex}
    />;
  }

  return <div className="settings-sections clipboard-settings settings-ignore-sections">
    {state.loadError && <SettingsWarningBanner
      role="alert"
      standalone
      message={t('clipboardSettingsLoadFailed')}
      action={<button type="button" className="settings-action" onClick={state.retry}>{t('retry')}</button>}
    />}

    {canCapture ? <>
      <div
        className="settings-segmented"
        data-sliding="true"
        role="tablist"
        aria-label={t('ignorePage')}
        style={{ '--seg-count': String(segmentTabs.length), '--seg-index': String(subTabIndex) } as CSSProperties}
      >
        <span className="settings-segmented-thumb" aria-hidden="true">
          <span
            key={subTabGlide}
            className={subTabGlide > 0 ? 'settings-segmented-thumb-body is-gliding' : 'settings-segmented-thumb-body'}
          />
        </span>
        {segmentTabs.map((tab, index) => (
          <button
            key={tab.id}
            id={`ignore-tab-${tab.id}`}
            ref={(node) => { segmentRefs.current[index] = node; }}
            type="button"
            role="tab"
            className="settings-segmented-btn"
            aria-selected={effectiveSubTab === tab.id}
            aria-controls={`ignore-panel-${tab.id}`}
            tabIndex={effectiveSubTab === tab.id ? 0 : -1}
            onClick={() => switchSubTab(tab.id)}
            onKeyDown={(event) => {
              if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return;
              event.preventDefault();
              const delta = event.key === 'ArrowRight' ? 1 : -1;
              const nextIndex = (index + delta + segmentTabs.length) % segmentTabs.length;
              switchSubTab(segmentTabs[nextIndex].id, true);
            }}
          >
            {t(tab.labelKey)}
          </button>
        ))}
      </div>

      <div
        id={`ignore-panel-${effectiveSubTab}`}
        className="settings-ignore-tabpanel"
        role="tabpanel"
        aria-labelledby={`ignore-tab-${effectiveSubTab}`}
      >
        {body}
      </div>
    </> : body}
  </div>;
}
