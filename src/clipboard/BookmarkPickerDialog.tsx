import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, Plus } from 'lucide-react';
import { bookmarkColorVar, MAX_BOOKMARK_GROUPS, type BookmarkGroup } from '../shared/bookmarks';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { handleDialogActionArrows, handleDialogEscape, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import type { Translate } from '../shared/i18n';
import { suppressHover } from '../shared/windowMoveGuard';
import { HistoryIcon } from '../translation/HistoryIcon';

const pickerOutsideSwallower = createOutsideInteractionSwallower();

export function BookmarkPickerDialog({
  groups,
  currentBookmarkId,
  native = false,
  portalTarget,
  t,
  onCancel,
  onSelect,
  onCreateGroup,
}: {
  groups: readonly BookmarkGroup[];
  currentBookmarkId: string | null;
  native?: boolean;
  portalTarget?: Element | null;
  t: Translate;
  onCancel: () => void;
  onSelect: (bookmarkId: string | null) => void;
  onCreateGroup?: () => void;
}) {
  const hasRemoveOption = currentBookmarkId !== null;
  const hasCreateOption = Boolean(onCreateGroup && groups.length < MAX_BOOKMARK_GROUPS);
  const optionCount = groups.length + (hasCreateOption ? 1 : 0) + (hasRemoveOption ? 1 : 0);
  const createOptionIndex = groups.length;
  const removeOptionIndex = groups.length + (hasCreateOption ? 1 : 0);
  const [activeIndex, setActiveIndex] = useState(() => {
    if (groups.length === 0) return -1;
    if (currentBookmarkId) {
      const idx = groups.findIndex((group) => group.id === currentBookmarkId);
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
  const activeIndexRef = useRef(activeIndex);
  activeIndexRef.current = activeIndex;
  const optionCountRef = useRef(optionCount);
  optionCountRef.current = optionCount;
  const confirmIndex = (index: number) => {
    if (hasCreateOption && index === createOptionIndex) {
      onCreateGroup?.();
      return;
    }
    if (hasRemoveOption && index === removeOptionIndex) {
      onSelect(null);
      return;
    }
    const chosen = index >= 0 && index < groups.length ? groups[index] : undefined;
    if (!chosen) return;
    if (chosen.id === currentBookmarkId) onCancel();
    else onSelect(chosen.id);
  };
  const confirmRef = useRef(confirmIndex);
  confirmRef.current = confirmIndex;
  const scoped = Boolean(portalTarget);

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

    const confirmActive = () => confirmRef.current(activeIndexRef.current);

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
      if (event.key === 'Enter' || event.key === ' ') {
        if (modified) return;
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement && activeEl.dataset.pickerAction) {
          if (event.key === 'Enter') {
            event.preventDefault();
            event.stopPropagation();
            if (event.repeat) return;
            if (activeEl.dataset.pickerAction === 'cancel') cancelRef.current();
            else confirmActive();
          }
          return;
        }
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) confirmActive();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      suppressHover();
      window.removeEventListener('keydown', onKey, true);
      if (!scoped && element instanceof HTMLDialogElement) element.close();
      restoreDialogFocus(trigger);
    };
  }, [scoped]);

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    pickerOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
    cancelRef.current();
  }

  function handleConfirm() {
    confirmIndex(activeIndex);
  }

  const hasActiveOption = activeIndex >= 0 && activeIndex < optionCount;
  const isRemoveActive = hasRemoveOption && activeIndex === removeOptionIndex;

  const body = <>
    <div className="bookmark-picker-header">
      <strong id={titleId} className="bookmark-dialog-title">
        <span className="bookmark-dialog-title-icon" data-symbol="bookmark" aria-hidden="true">
          <HistoryIcon name="bookmark" />
        </span>
        <span>{t('bookmarkPickerTitle')}</span>
      </strong>
    </div>
    <div ref={listRef} className="bookmark-picker-list" role="listbox" aria-labelledby={titleId} data-scrollable={scrollable || undefined}>
      {groups.map((group, index) => {
        const assigned = group.id === currentBookmarkId;
        const active = index === activeIndex;
        return <button
          key={group.id}
          type="button"
          role="option"
          aria-selected={assigned}
          data-active={active || undefined}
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
            if (assigned) onCancel();
            else onSelect(group.id);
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
        onClick={() => onCreateGroup?.()}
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
        onClick={() => onSelect(null)}
      >
        <span className="bookmark-picker-option-label">
          <span className="bookmark-picker-option-icon bookmark-picker-remove-icon">
            <HistoryIcon name="bookmark.slash" />
          </span>
          <span className="bookmark-picker-option-name">{t('bookmarkPickerRemoveOption')}</span>
        </span>
      </button>}
    </div>
    <div className="clipboard-delete-confirm-actions bookmark-picker-actions">
      <button type="button" data-picker-action="cancel" aria-keyshortcuts="Escape" onClick={onCancel}>
        {t('clipboardCancel')}
        <span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
      </button>
      <button
        type="button"
        data-picker-action="confirm"
        className={isRemoveActive ? 'clipboard-delete-confirm-action' : undefined}
        disabled={!hasActiveOption}
        aria-keyshortcuts="Enter"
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
