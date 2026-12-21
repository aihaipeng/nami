import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, Minus, Plus } from 'lucide-react';
import {
  bookmarkColorVar,
  MAX_BOOKMARK_GROUPS,
  MAX_RECORD_BOOKMARKS,
  resolveRecordBookmarkIds,
  type BookmarkGroup,
} from '../shared/bookmarks';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { handleDialogActionArrows, handleDialogEscape, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import type { Translate } from '../shared/i18n';
import { suppressHover } from '../shared/windowMoveGuard';
import { HistoryIcon } from '../translation/HistoryIcon';

const pickerOutsideSwallower = createOutsideInteractionSwallower();

function sameIdList(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((id, idx) => id === right[idx]);
}

export function BookmarkPickerDialog({
  groups,
  currentBookmarkIds,
  native = false,
  portalTarget,
  t,
  onCancel,
  onConfirm,
  onCreateGroup,
}: {
  groups: readonly BookmarkGroup[];
  currentBookmarkIds: readonly string[];
  native?: boolean;
  portalTarget?: Element | null;
  t: Translate;
  onCancel: () => void;
  onConfirm: (bookmarkIds: string[]) => void;
  onCreateGroup?: (draftBookmarkIds: string[]) => void;
}) {
  const initialIds = useMemo(
    () => resolveRecordBookmarkIds({ bookmarkIds: currentBookmarkIds }, groups),
    [currentBookmarkIds, groups],
  );
  const [selectedIds, setSelectedIds] = useState<string[]>(initialIds);
  const selectedIdsRef = useRef(selectedIds);
  selectedIdsRef.current = selectedIds;

  const hasRemoveOption = selectedIds.length > 0 || initialIds.length > 0;
  const hasCreateOption = Boolean(onCreateGroup && groups.length < MAX_BOOKMARK_GROUPS);
  const optionCount = groups.length + (hasCreateOption ? 1 : 0) + (hasRemoveOption ? 1 : 0);
  const createOptionIndex = groups.length;
  const removeOptionIndex = groups.length + (hasCreateOption ? 1 : 0);
  const [activeIndex, setActiveIndex] = useState(() => {
    if (groups.length === 0) return -1;
    if (initialIds.length > 0) {
      const idx = groups.findIndex((group) => group.id === initialIds[initialIds.length - 1]);
      if (idx >= 0) return idx;
    }
    return 0;
  });
  const [scrollable, setScrollable] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const scopedBox = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const pointer = useRef<{ x: number; y: number } | null>(null);
  const cancelRef = useRef(onCancel);
  cancelRef.current = onCancel;
  const confirmCallbackRef = useRef(onConfirm);
  confirmCallbackRef.current = onConfirm;
  const activeIndexRef = useRef(activeIndex);
  activeIndexRef.current = activeIndex;
  const optionCountRef = useRef(optionCount);
  optionCountRef.current = optionCount;

  const toggleGroup = (groupId: string) => {
    setSelectedIds((prev) => {
      if (prev.includes(groupId)) return prev.filter((id) => id !== groupId);
      if (prev.length >= MAX_RECORD_BOOKMARKS) return prev;
      return [...prev, groupId];
    });
  };
  const toggleGroupRef = useRef(toggleGroup);
  toggleGroupRef.current = toggleGroup;

  const commitSelection = (ids: readonly string[]) => {
    if (sameIdList(ids, initialIds)) cancelRef.current();
    else confirmCallbackRef.current([...ids]);
  };
  const commitSelectionRef = useRef(commitSelection);
  commitSelectionRef.current = commitSelection;

  const confirmIndex = (index: number) => {
    if (hasCreateOption && index === createOptionIndex) {
      onCreateGroup?.(selectedIdsRef.current);
      return;
    }
    if (hasRemoveOption && index === removeOptionIndex) {
      confirmCallbackRef.current([]);
      return;
    }
    commitSelectionRef.current(selectedIdsRef.current);
  };
  const confirmRef = useRef(confirmIndex);
  confirmRef.current = confirmIndex;
  const scoped = Boolean(portalTarget);

  const clearActiveOption = (blurListFocus = false) => {
    if (activeIndexRef.current !== -1) {
      activeIndexRef.current = -1;
      setActiveIndex(-1);
    }
    if (blurListFocus && listRef.current?.contains(document.activeElement)) {
      (scoped ? scopedBox.current : dialog.current)?.focus({ preventScroll: true });
    }
  };

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    void invoke('records_editor_set', { dirty: false, open: true }).catch(() => {});
    const escapeSubscription = listen('records_escape_requested', () => {
      if (!disposed) cancelRef.current();
    });
    return () => {
      disposed = true;
      void escapeSubscription.then((remove) => remove()).catch(() => {});
      void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
    };
  }, [native]);

  useLayoutEffect(() => {
    const element = listRef.current;
    if (!element) return;
    const update = () => {
      const next = element.scrollHeight > element.clientHeight + 1;
      setScrollable((prev) => (prev === next ? prev : next));
    };
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, [optionCount]);

  useLayoutEffect(() => {
    const element = scoped ? scopedBox.current : dialog.current;
    if (!element) return;
    suppressHover();
    pickerOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (!scoped && element instanceof HTMLDialogElement) element.showModal();
    const initialIndex = activeIndexRef.current;
    const initialOption = initialIndex >= 0
      ? listRef.current?.querySelectorAll<HTMLButtonElement>('button[role=option]')[initialIndex]
      : undefined;
    if (initialOption) initialOption.focus({ preventScroll: true });
    else element.focus({ preventScroll: true });

    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      const total = optionCountRef.current;
      const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
      if (handleDialogEscape(event, () => cancelRef.current())) return;
      if (handleDialogActionArrows(event, element, '.bookmark-picker-actions button:not(:disabled)')) return;
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        if (modified || total === 0) return;
        event.preventDefault();
        event.stopPropagation();
        const cur = activeIndexRef.current;
        const nextIndex = cur < 0
          ? (event.key === 'ArrowDown' ? 0 : total - 1)
          : (cur + (event.key === 'ArrowDown' ? 1 : total - 1)) % total;
        activeIndexRef.current = nextIndex;
        setActiveIndex(nextIndex);
        listRef.current?.querySelectorAll<HTMLButtonElement>('button[role=option]')[nextIndex]?.focus({ preventScroll: true });
        return;
      }
      if (trapDialogTab(event, element)) return;
      if (event.key === ' ') {
        if (modified) return;
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement && activeEl.dataset.pickerAction) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat) return;
        const cur = activeIndexRef.current;
        if (cur >= 0 && cur < groups.length) {
          toggleGroupRef.current(groups[cur].id);
        } else {
          confirmRef.current(cur);
        }
        return;
      }
      if (event.key === 'Enter') {
        if (modified) return;
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement && activeEl.dataset.pickerAction) {
          event.preventDefault();
          event.stopPropagation();
          if (event.repeat) return;
          if (activeEl.dataset.pickerAction === 'cancel') cancelRef.current();
          else commitSelectionRef.current(selectedIdsRef.current);
          return;
        }
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) confirmRef.current(activeIndexRef.current);
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      suppressHover();
      window.removeEventListener('keydown', onKey, true);
      if (!scoped && element instanceof HTMLDialogElement) element.close();
      restoreDialogFocus(trigger);
    };
  }, [scoped, groups]);

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    pickerOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
    cancelRef.current();
  }

  function handleConfirm() {
    commitSelection(selectedIds);
  }

  const limitReached = selectedIds.length >= MAX_RECORD_BOOKMARKS;
  const removeLabel = selectedIds.length > 1 || initialIds.length > 1
    ? t('bookmarkPickerRemoveAllOption')
    : t('bookmarkPickerRemoveOption');

  const body = <>
    <div className="bookmark-picker-header">
      <strong id={titleId} className="bookmark-dialog-title">
        <span className="bookmark-dialog-title-icon" data-symbol="bookmark" aria-hidden="true">
          <HistoryIcon name="bookmark" />
        </span>
        <span>{t('bookmarkPickerTitle')}</span>
      </strong>
      <span className="bookmark-picker-count" aria-live="polite">
        {selectedIds.length}/{MAX_RECORD_BOOKMARKS}
      </span>
    </div>
    <div
      ref={listRef}
      className="bookmark-picker-list"
      role="listbox"
      aria-multiselectable="true"
      aria-labelledby={titleId}
      data-scrollable={scrollable || undefined}
      onPointerLeave={() => {
        pointer.current = null;
        clearActiveOption(true);
      }}
    >
      {groups.map((group, index) => {
        const assigned = selectedIds.includes(group.id);
        const limitDisabled = !assigned && limitReached;
        const active = index === activeIndex;
        return <button
          key={group.id}
          type="button"
          role="option"
          aria-selected={assigned}
          aria-disabled={limitDisabled || undefined}
          data-active={active || undefined}
          data-limit-disabled={limitDisabled || undefined}
          data-bookmark-id={group.id}
          className="bookmark-picker-option"
          onPointerMove={(event) => {
            if (document.documentElement.dataset.windowMoving === 'true') return;
            if (pointer.current && pointer.current.x === event.clientX && pointer.current.y === event.clientY) return;
            pointer.current = { x: event.clientX, y: event.clientY };
            activeIndexRef.current = index;
            if (activeIndex !== index) setActiveIndex(index);
            if (document.activeElement !== event.currentTarget) event.currentTarget.focus({ preventScroll: true });
          }}
          onFocus={() => {
            activeIndexRef.current = index;
            if (activeIndex !== index) setActiveIndex(index);
          }}
          onClick={() => {
            if (!limitDisabled) toggleGroup(group.id);
          }}
        >
          <span className="bookmark-picker-option-label">
            <span className="bookmark-picker-option-icon" style={{ color: bookmarkColorVar(group.color) } as CSSProperties}>
              <HistoryIcon name="bookmark.fill" />
            </span>
            <span className="bookmark-picker-option-name">{group.name}</span>
          </span>
          {assigned && <Check className="bookmark-picker-check" aria-hidden="true" />}
        </button>;
      })}
      {(hasCreateOption || hasRemoveOption) && <span className="record-menu-divider bookmark-picker-divider" role="separator" />}
      {hasCreateOption && <button
        type="button"
        role="option"
        aria-selected={false}
        data-active={activeIndex === createOptionIndex || undefined}
        data-bookmark-action="create"
        className="bookmark-picker-option"
        onPointerMove={(event) => {
          if (document.documentElement.dataset.windowMoving === 'true') return;
          if (pointer.current && pointer.current.x === event.clientX && pointer.current.y === event.clientY) return;
          pointer.current = { x: event.clientX, y: event.clientY };
          activeIndexRef.current = createOptionIndex;
          if (activeIndex !== createOptionIndex) setActiveIndex(createOptionIndex);
          if (document.activeElement !== event.currentTarget) event.currentTarget.focus({ preventScroll: true });
        }}
        onFocus={() => {
          activeIndexRef.current = createOptionIndex;
          if (activeIndex !== createOptionIndex) setActiveIndex(createOptionIndex);
        }}
        onClick={() => onCreateGroup?.(selectedIds)}
      >
        <span className="bookmark-picker-option-label">
          <span className="bookmark-picker-option-icon bookmark-picker-remove-icon">
            <Plus aria-hidden="true" />
          </span>
          <span className="bookmark-picker-option-name">{t('addBookmark')}</span>
        </span>
      </button>}
      {hasRemoveOption && <button
        type="button"
        role="option"
        aria-selected={false}
        data-active={activeIndex === removeOptionIndex || undefined}
        data-bookmark-action="remove"
        className="bookmark-picker-option bookmark-picker-remove-option"
        onPointerMove={(event) => {
          if (document.documentElement.dataset.windowMoving === 'true') return;
          if (pointer.current && pointer.current.x === event.clientX && pointer.current.y === event.clientY) return;
          pointer.current = { x: event.clientX, y: event.clientY };
          activeIndexRef.current = removeOptionIndex;
          if (activeIndex !== removeOptionIndex) setActiveIndex(removeOptionIndex);
          if (document.activeElement !== event.currentTarget) event.currentTarget.focus({ preventScroll: true });
        }}
        onFocus={() => {
          activeIndexRef.current = removeOptionIndex;
          if (activeIndex !== removeOptionIndex) setActiveIndex(removeOptionIndex);
        }}
        onClick={() => confirmCallbackRef.current([])}
      >
        <span className="bookmark-picker-option-label">
          <span className="bookmark-picker-option-icon bookmark-picker-remove-icon">
            <Minus aria-hidden="true" />
          </span>
          <span className="bookmark-picker-option-name">{removeLabel}</span>
        </span>
      </button>}
    </div>
    <div className="clipboard-delete-confirm-actions bookmark-picker-actions">
      <button type="button" data-picker-action="cancel" aria-keyshortcuts="Escape" onFocus={() => clearActiveOption(false)} onClick={onCancel}>
        {t('clipboardCancel')}
        <span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
      </button>
      <button
        type="button"
        data-picker-action="confirm"
        aria-keyshortcuts="Enter"
        onFocus={() => clearActiveOption(false)}
        onClick={handleConfirm}
      >
        {t('bookmarkPickerConfirm')}
        <span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
      </button>
    </div>
  </>;

  if (scoped && portalTarget) {
    return createPortal(
      <div
        className="clipboard-delete-confirm-layer"
        onPointerDown={(event) => {
          if (event.button !== 0 || event.target !== event.currentTarget) return;
          dismissFromBackdrop(event);
        }}
      >
        <div ref={scopedBox} tabIndex={-1} className="clipboard-delete-confirm bookmark-dialog bookmark-picker-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
          {body}
        </div>
      </div>,
      portalTarget,
    );
  }

  return createPortal(
    <dialog
      ref={dialog}
      tabIndex={-1}
      className="clipboard-delete-confirm bookmark-dialog bookmark-picker-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      onPointerDown={(event) => {
        if (event.button !== 0 || event.target !== event.currentTarget) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (rect.width > 0 && (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom)) {
          dismissFromBackdrop(event);
        }
      }}
      onCancel={(event) => { event.preventDefault(); cancelRef.current(); }}
    >
      {body}
    </dialog>,
    document.body,
  );
}
