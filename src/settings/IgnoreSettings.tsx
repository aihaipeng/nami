import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { AppWindow, Check, FolderOpen, Minus, Plus, Search, X } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  hasExcludedAppCandidates,
  hasIgnoredPasteboardTypes,
  type ExcludedAppCandidate,
} from '../shared/contracts';
import { useSegmentedGlide } from '../shared/useSegmentedGlide';
import { getLastPointerPosition, isDragRegionEvent, suppressHover } from '../shared/windowMoveGuard';
import {
  DEFAULT_IGNORED_PASTEBOARD_TYPES,
  type ExcludedApp,
  type OptionsState,
  useClipboardOptions,
} from './ClipboardOptions';
import { flushSettingsBeforeClose, registerSettingsFlush } from './autoSave';
import { SettingsDialog } from './SettingsDialog';
import { SettingsHelpTip, SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { errorCode } from './ShortcutCapture';

export type IgnoreSubTab = 'apps' | 'types' | 'regex';

function isRuleFormatError(err: unknown) {
  const code = errorCode(err);
  return code === 'clipboard_invalid_pasteboard_type'
    || code === 'clipboard_invalid_regex';
}

function ExcludedAppIcon({ url }: { url?: string }) {
  const [failed, setFailed] = useState<string>();
  return url && url !== failed
    ? <img className="clipboard-excluded-icon" src={url} alt="" onError={() => setFailed(url)} />
    : <AppWindow className="clipboard-excluded-icon clipboard-icon-fallback" aria-hidden="true" />;
}

function IgnoreRulePanel({
  settingKey,
  headingId,
  heading,
  helpTip,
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
  onSubmit,
  onEdit,
  onRemove,
  onReset,
}: {
  settingKey: string;
  headingId: string;
  heading: string;
  helpTip?: string;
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
  onSubmit: () => Promise<string | null>;
  onEdit: (oldValue: string, nextValue: string) => Promise<string | null>;
  onRemove: (value: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null) => Promise<boolean>;
  onReset?: () => Promise<void>;
}) {
  const addButton = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const editInputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const restoreEditFocus = useRef<string | null>(null);
  const inFlightAdd = useRef<Promise<boolean> | null>(null);
  const inFlightEdit = useRef<Promise<boolean> | null>(null);
  const skipAddBlurRef = useRef(false);
  const skipEditBlurRef = useRef(false);
  const [selected, setSelected] = useState<string | null>(null);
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
    (match ?? addButton.current)?.focus({ preventScroll: true });
  }

  useEffect(() => {
    if (open) {
      skipAddBlurRef.current = false;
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
    if (selected !== null && !items.includes(selected)) {
      setSelected(null);
    }
  }, [items, editing, selected]);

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
        setSelected(savedValue);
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
        setSelected(savedValue);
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

  return <div className="settings-group settings-ignore-card settings-search-row" data-setting-key={settingKey}>
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-field-main">
        <div className="settings-field-label-row">
          <span id={headingId} className="settings-field-content">{heading}</span>
          {helpTip && <SettingsHelpTip text={helpTip} />}
        </div>
      </div>
      <div className="settings-toolbar-actions" role="group" aria-label={heading}>
        <button
          type="button"
          ref={addButton}
          className="settings-toolbar-action-btn"
          aria-label={addLabel}
          aria-expanded={open}
          disabled={!ready}
          aria-disabled={busy || undefined}
          onMouseDown={(event) => { event.preventDefault(); }}
          onClick={() => {
            if (busy) return;
            if (open) {
              void saveAdd('keep-open');
              return;
            }
            if (hasDirtyEdit) {
              void saveEdit(false).then((saved) => {
                if (!saved) return;
                setSelected(null);
                onOpenChange(true);
              });
              return;
            }
            cancelEdit();
            setSelected(null);
            onOpenChange(true);
          }}
        >
          <Plus size={12} strokeWidth={2} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="settings-toolbar-action-btn"
          aria-label={removeLabel}
          disabled={!ready || !selected}
          aria-disabled={busy || undefined}
          onMouseDown={(event) => { event.preventDefault(); }}
          onClick={(event) => {
            if (busy || !selected) return;
            const target = selected;
            const trigger = event.currentTarget;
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
            void onRemove(target, trigger, addButton.current).then((removed) => {
              if (removed) setSelected((current) => (current === target ? null : current));
            });
          }}
        >
          <Minus size={12} strokeWidth={2} aria-hidden="true" />
        </button>
      </div>
    </div>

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
          const isSelected = selected === value;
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
          const handleRowClick = () => {
            onClearInvalid();
            if (selected === value) {
              setEditing(value);
              setEditDraft(value);
            } else {
              setSelected(value);
            }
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
              onClick={() => {
                if (busy) return;
                if (open) {
                  if (draft.trim()) {
                    void saveAdd('close').then((saved) => {
                      if (!saved) return;
                      handleRowClick();
                    });
                    return;
                  }
                  skipAddBlurRef.current = true;
                  onOpenChange(false);
                }
                if (editing !== null && editing !== value && editDraft.trim() && editDraft !== editing) {
                  void saveEdit(false).then((saved) => {
                    if (!saved) return;
                    handleRowClick();
                  });
                  return;
                }
                if (editing !== null && editing !== value) cancelEdit();
                handleRowClick();
              }}
              onKeyDown={(event) => {
                if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                  event.preventDefault();
                  const delta = event.key === 'ArrowDown' ? 1 : -1;
                  const nextIndex = Math.max(0, Math.min(items.length - 1, index + delta));
                  const nextValue = items[nextIndex];
                  setSelected(nextValue);
                  focusRuleButton(nextValue);
                  return;
                }
                if ((event.key === 'Backspace' || event.key === 'Delete') && selected === value && !busy) {
                  event.preventDefault();
                  const trigger = event.currentTarget;
                  onClearInvalid();
                  void onRemove(value, trigger, addButton.current).then((removed) => {
                    if (removed) setSelected((current) => (current === value ? null : current));
                  });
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

    {onReset && (
      <div className="settings-rule-footer">
        <button
          type="button"
          className="settings-action settings-rule-reset"
          disabled={!ready || resetDisabled}
          aria-disabled={busy || undefined}
          onMouseDown={(event) => { event.preventDefault(); }}
          onClick={() => {
            if (busy) return;
            if (open) skipAddBlurRef.current = true;
            cancelEdit();
            setSelected(null);
            void onReset();
          }}
        >
          {resetLabel}
        </button>
      </div>
    )}
  </div>;
}

const ICON_HYDRATE_BATCH_SIZE = 32;

function formatCandidateSecondaryId(bundleId: string): string {
  const bang = bundleId.indexOf('!');
  if (bang <= 0 || bang >= bundleId.length - 1 || bundleId.indexOf('!', bang + 1) !== -1) {
    return bundleId;
  }
  const family = bundleId.slice(0, bang);
  const underscore = family.lastIndexOf('_');
  if (underscore > 0 && /^[A-Za-z0-9]{13}$/.test(family.slice(underscore + 1))) {
    return family.slice(0, underscore);
  }
  return bundleId;
}

function ExcludedAppPickerDialog({
  t,
  excludedBundleIds,
  submitting,
  onSelect,
  onBrowse,
  onClose,
}: {
  t: ViewProps['t'];
  excludedBundleIds: ReadonlySet<string>;
  submitting: boolean;
  onSelect: (candidate: ExcludedAppCandidate) => Promise<void>;
  onBrowse: () => void;
  onClose: () => void;
}) {
  const [candidates, setCandidates] = useState<ExcludedAppCandidate[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState(false);
  const [reloadCount, setReloadCount] = useState(0);
  const [query, setQuery] = useState('');
  const [activeBundleId, setActiveBundleId] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const pointerPosRef = useRef<{ x: number; y: number } | null>(getLastPointerPosition());

  useEffect(() => {
    let active = true;
    setLoading(true);
    setLoadError(false);
    void invoke<ExcludedAppCandidate[]>('clipboard_excluded_app_candidates')
      .then((list) => {
        if (!active) return;
        const normalized = Array.isArray(list) ? list : [];
        setCandidates(normalized);
        setLoading(false);

        const missingIds = normalized
          .filter((item) => !item.iconDataUrl)
          .map((item) => item.bundleId);
        if (missingIds.length === 0) return;

        void (async () => {
          for (let offset = 0; offset < missingIds.length; offset += ICON_HYDRATE_BATCH_SIZE) {
            if (!active) return;
            const batch = missingIds.slice(offset, offset + ICON_HYDRATE_BATCH_SIZE);
            try {
              const icons = await invoke<Record<string, string>>('clipboard_excluded_app_icons', {
                bundleIds: batch,
              });
              if (!active || !icons || Object.keys(icons).length === 0) continue;
              setCandidates((prev) => prev.map((item) => {
                if (item.iconDataUrl) return item;
                const hydrated = Object.hasOwn(icons, item.bundleId) && typeof icons[item.bundleId] === 'string'
                  ? icons[item.bundleId]
                  : undefined;
                return hydrated ? { ...item, iconDataUrl: hydrated } : item;
              }));
            } catch {
              // Best-effort progressive icons; fallback glyph stays visible without blocking picker.
            }
          }
        })();
      }, () => {
        if (!active) return;
        setLoadError(true);
        setLoading(false);
      });
    return () => { active = false; };
  }, [reloadCount]);

  const normalizedQuery = query.trim().toLowerCase();
  const filtered = useMemo(() => {
    if (!normalizedQuery) return candidates;
    return candidates.filter((item) => (
      item.name.toLowerCase().includes(normalizedQuery)
      || item.bundleId.toLowerCase().includes(normalizedQuery)
    ));
  }, [candidates, normalizedQuery]);

  const runningItems = useMemo(() => filtered.filter((item) => item.running), [filtered]);
  const installedItems = useMemo(() => filtered.filter((item) => !item.running), [filtered]);

  const selectableItems = useMemo(
    () => [...runningItems, ...installedItems].filter(
      (item) => !excludedBundleIds.has(item.bundleId.toLowerCase()),
    ),
    [runningItems, installedItems, excludedBundleIds],
  );

  useEffect(() => {
    if (activeBundleId !== null && !selectableItems.some((item) => item.bundleId === activeBundleId)) {
      setActiveBundleId(null);
    }
  }, [activeBundleId, selectableItems]);

  function scrollCandidateIntoView(bundleId: string) {
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>('.ignore-app-picker-row');
    const match = buttons
      ? Array.from(buttons).find((btn) => btn.dataset.appBundle === bundleId)
      : null;
    match?.scrollIntoView({ block: 'nearest' });
  }

  function stepActive(delta: 1 | -1) {
    if (selectableItems.length === 0) return;
    suppressHover();
    const currentIndex = activeBundleId === null
      ? -1
      : selectableItems.findIndex((item) => item.bundleId === activeBundleId);
    const nextIndex = currentIndex < 0
      ? (delta > 0 ? 0 : selectableItems.length - 1)
      : (currentIndex + delta + selectableItems.length) % selectableItems.length;
    const next = selectableItems[nextIndex];
    if (!next) return;
    setActiveBundleId(next.bundleId);
    scrollCandidateIntoView(next.bundleId);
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
      const target = activeBundleId !== null
        ? selectableItems.find((item) => item.bundleId === activeBundleId)
        : (normalizedQuery.length > 0 ? selectableItems[0] : undefined);
      if (target) {
        event.preventDefault();
        event.stopPropagation();
        void onSelect(target);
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

  function renderGroup(label: string, items: readonly ExcludedAppCandidate[]) {
    if (items.length === 0) return null;
    return <div className="ignore-app-picker-group">
      <div className="ignore-app-picker-group-label">{label}</div>
      <ul className="ignore-app-picker-group-list" role="list">
        {items.map((candidate) => {
          const added = excludedBundleIds.has(candidate.bundleId.toLowerCase());
          const active = !added && activeBundleId === candidate.bundleId;
          return <li key={candidate.bundleId}>
            <button
              type="button"
              tabIndex={-1}
              className="ignore-app-picker-row"
              data-app-bundle={candidate.bundleId}
              data-active={active ? 'true' : undefined}
              disabled={added || submitting}
              onMouseDown={(event) => { event.preventDefault(); }}
              onClick={() => {
                if (added || submitting) return;
                void onSelect(candidate);
              }}
            >
              <ExcludedAppIcon url={candidate.iconDataUrl} />
              <span className="ignore-app-picker-row-main">
                <span className="ignore-app-picker-name">{candidate.name}</span>
                <span className="ignore-app-picker-id">{formatCandidateSecondaryId(candidate.bundleId)}</span>
              </span>
              {added && (
                <span className="ignore-app-picker-badge">
                  <Check size={11} strokeWidth={2.2} aria-hidden="true" />
                  <span>{t('ignoreAppPickerAdded')}</span>
                </span>
              )}
            </button>
          </li>;
        })}
      </ul>
    </div>;
  }

  return <SettingsDialog
    title={t('ignoreAppPickerTitle')}
    icon={<AppWindow size={15} strokeWidth={1.8} />}
    onClose={onClose}
    loading={loading || submitting}
    dismissDisabled={submitting}
    loadingLabel={submitting ? t('working') : t('ignoreAppPickerLoading')}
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

        <div ref={listRef} className="ignore-app-picker-list" data-dialog-arrow-owner="true">
          {loadError ? (
            <div className="ignore-app-picker-empty">
              <span>{t('ignoreAppPickerLoadFailed')}</span>
              <button
                type="button"
                className="settings-action"
                onClick={() => setReloadCount((count) => count + 1)}
              >
                {t('retry')}
              </button>
            </div>
          ) : !loading && filtered.length === 0 ? (
            <div className="ignore-app-picker-empty">
              {normalizedQuery.length > 0 ? t('ignoreAppPickerNoMatches') : t('ignoreAppPickerEmpty')}
            </div>
          ) : (
            <>
              {renderGroup(t('ignoreAppPickerRunning'), runningItems)}
              {renderGroup(t('ignoreAppPickerInstalled'), installedItems)}
            </>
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
          <FolderOpen size={13} strokeWidth={1.8} aria-hidden="true" />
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
      </div>
    </div>
  </SettingsDialog>;
}

function IgnoreAppsPanel({
  t,
  state,
  useCandidatesPicker,
}: {
  t: ViewProps['t'];
  state: OptionsState;
  useCandidatesPicker: boolean;
}) {
  const toast = useSettingsToast();
  const [busy, setBusy] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [selectedBundleId, setSelectedBundleId] = useState<string | null>(null);
  const pending = useRef(false);
  const add = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const apps = state.options?.excludedApps;
  const excludedBundleIds = useMemo(
    () => new Set((apps ?? []).map((app) => app.bundleId.toLowerCase())),
    [apps],
  );

  useEffect(() => {
    if (selectedBundleId !== null && (!apps || !apps.some((app) => app.bundleId === selectedBundleId))) {
      setSelectedBundleId(null);
    }
  }, [apps, selectedBundleId]);

  function focusAppButton(bundleId: string) {
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>('.settings-rule-row-btn');
    const match = buttons
      ? Array.from(buttons).find((btn) => btn.dataset.appBundle === bundleId)
      : null;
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

  async function changeApp(bundleId?: string, trigger?: HTMLButtonElement) {
    await runAppMutation(
      () => (bundleId
        ? invoke<ExcludedApp[]>('clipboard_excluded_app_remove', { bundleId })
        : invoke<ExcludedApp[] | null>('clipboard_excluded_app_pick')),
      () => {
        if (trigger && trigger === document.activeElement) add.current?.focus({ preventScroll: true });
        if (bundleId) {
          setSelectedBundleId((current) => (current === bundleId ? null : current));
        }
      },
    );
  }

  async function addCandidate(candidate: ExcludedAppCandidate) {
    const ok = await runAppMutation(() => invoke<ExcludedApp[]>('clipboard_excluded_app_add', {
      bundleId: candidate.bundleId,
      name: candidate.name,
    }));
    if (ok) setPickerOpen(false);
  }

  return <div className="settings-group settings-ignore-card settings-search-row" data-setting-key="clipboard.excludedApps">
    <div className="settings-field clipboard-ignore-row">
      <div className="settings-field-main">
        <span id="clipboard-excluded-heading" className="settings-field-content">{t('ignoreTabApps')}</span>
      </div>
      <div className="settings-toolbar-actions" role="group" aria-label={t('ignoreTabApps')}>
        <button
          type="button"
          ref={add}
          className="settings-toolbar-action-btn"
          disabled={!apps}
          aria-disabled={busy || undefined}
          aria-label={t('clipboardAddApp')}
          onClick={() => {
            if (pending.current || busy) return;
            if (useCandidatesPicker) setPickerOpen(true);
            else void changeApp();
          }}
        >
          <Plus size={12} strokeWidth={2} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="settings-toolbar-action-btn"
          disabled={!apps || !selectedBundleId}
          aria-disabled={busy || undefined}
          aria-label={t('clipboardRemoveSelectedApp')}
          onClick={(event) => {
            if (!selectedBundleId) return;
            void changeApp(selectedBundleId, event.currentTarget);
          }}
        >
          <Minus size={12} strokeWidth={2} aria-hidden="true" />
        </button>
      </div>
    </div>

    {apps && apps.length > 0 ? (
      <ul ref={listRef} className="settings-rule-list" role="list" aria-labelledby="clipboard-excluded-heading">
        {apps.map(({ bundleId, name, iconDataUrl }, index) => {
          const duplicate = apps.some((app) => app.bundleId !== bundleId && app.name === name);
          const isSelected = selectedBundleId === bundleId;
          return <li className="settings-rule-row" data-selected={isSelected ? 'true' : undefined} key={bundleId}>
            <button
              type="button"
              className="settings-rule-row-btn"
              data-app-bundle={bundleId}
              data-selected={isSelected ? 'true' : undefined}
              aria-pressed={isSelected}
              aria-disabled={busy || undefined}
              onClick={() => {
                if (busy) return;
                setSelectedBundleId(bundleId);
              }}
              onKeyDown={(event) => {
                if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                  event.preventDefault();
                  const delta = event.key === 'ArrowDown' ? 1 : -1;
                  const nextIndex = Math.max(0, Math.min(apps.length - 1, index + delta));
                  const nextBundleId = apps[nextIndex].bundleId;
                  setSelectedBundleId(nextBundleId);
                  focusAppButton(nextBundleId);
                  return;
                }
                if ((event.key === 'Backspace' || event.key === 'Delete') && selectedBundleId === bundleId && !busy) {
                  event.preventDefault();
                  void changeApp(bundleId, event.currentTarget);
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

    {pickerOpen && (
      <ExcludedAppPickerDialog
        t={t}
        excludedBundleIds={excludedBundleIds}
        submitting={busy}
        onSelect={addCandidate}
        onBrowse={() => {
          if (pending.current) return;
          setPickerOpen(false);
          void changeApp();
        }}
        onClose={() => { if (!pending.current) setPickerOpen(false); }}
      />
    )}
  </div>;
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

  async function removeType(pasteboardType: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null): Promise<boolean> {
    if (pending.current) return false;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_type_remove', { pasteboardType });
      if (trigger && trigger === document.activeElement) fallback?.focus({ preventScroll: true });
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      return true;
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
      return false;
    } finally { pending.current = false; setBusy(false); }
  }

  async function resetTypes() {
    if (pending.current || !state.options) return;
    pending.current = true;
    setBusy(true);
    setTypeInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_types_reset');
      state.setOptions((previous) => previous && { ...previous, ignoredPasteboardTypes: next });
      setTypeOpen(false);
      setTypeDraft('');
      toast.success(t('settingsResetDone'));
    } catch { toast.error(t('settingsResetFailed')); }
    finally { pending.current = false; setBusy(false); }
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

  async function removeRegex(pattern: string, trigger?: HTMLButtonElement, fallback?: HTMLButtonElement | null): Promise<boolean> {
    if (pending.current) return false;
    pending.current = true;
    setBusy(true);
    setRegexInvalid(false);
    try {
      const next = await invoke<string[]>('clipboard_ignored_regex_remove', { pattern });
      if (trigger && trigger === document.activeElement) fallback?.focus({ preventScroll: true });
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

  let body: ReactNode = null;
  if (!canCapture) {
    body = <p className="settings-callout">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</p>;
  } else if (effectiveSubTab === 'apps') {
    body = <IgnoreAppsPanel t={t} state={state} useCandidatesPicker={useCandidatesPicker} />;
  } else if (effectiveSubTab === 'types' && supportsIgnoredTypes) {
    body = <IgnoreRulePanel
      settingKey="clipboard.ignoredTypes"
      headingId="clipboard-ignored-types-heading"
      heading={t('ignoreTabTypes')}
      helpTip={t('clipboardIgnoredTypesNote')}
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
      onSubmit={submitType}
      onEdit={updateType}
      onRemove={removeType}
      onReset={resetTypes}
    />;
  } else {
    body = <IgnoreRulePanel
      settingKey="clipboard.ignoredRegex"
      headingId="clipboard-ignored-regex-heading"
      heading={t('ignoreTabRegex')}
      helpTip={t('clipboardIgnoredRegexNote')}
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
      onSubmit={submitRegex}
      onEdit={updateRegex}
      onRemove={removeRegex}
    />;
  }

  return <div className="settings-sections clipboard-settings">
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

      <div id={`ignore-panel-${effectiveSubTab}`} role="tabpanel" aria-labelledby={`ignore-tab-${effectiveSubTab}`}>
        {body}
      </div>
    </> : body}
  </div>;
}
