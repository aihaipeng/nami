import { useEffect, useId, useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ActivityBeam } from '../shared/ActivityBeam';
import type { BookmarkGroup } from '../shared/bookmarks';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { focusDialogInitial, handleDialogActionArrows, handleDialogEscape, isPlainDialogKey, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import type { Translate } from '../shared/i18n';
import { suppressHover } from '../shared/windowMoveGuard';
import { HistoryIcon } from '../translation/HistoryIcon';

const deleteDialogOutsideSwallower = createOutsideInteractionSwallower();

export function BookmarkDeleteDialog({
  group,
  count,
  busy = false,
  error = null,
  native = false,
  t,
  onCancel,
  onConfirm,
}: {
  group: BookmarkGroup;
  count: number;
  busy?: boolean;
  error?: string | null;
  native?: boolean;
  t: Translate;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  const busyRef = useRef(busy);
  busyRef.current = busy;
  const cancelRef = useRef(onCancel);
  const confirmRef = useRef(onConfirm);
  cancelRef.current = onCancel;
  confirmRef.current = onConfirm;

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    void invoke('records_editor_set', { dirty: false, open: true }).catch(() => {});
    const escapeSubscription = listen('records_escape_requested', () => {
      if (!disposed && !busyRef.current) cancelRef.current();
    });
    return () => {
      disposed = true;
      void escapeSubscription.then((remove) => remove()).catch(() => {});
      void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
    };
  }, [native]);

  useLayoutEffect(() => {
    const element = dialog.current;
    if (!element) return;
    suppressHover();
    deleteDialogOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (element instanceof HTMLDialogElement) element.showModal();
    focusDialogInitial(element);

    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (trapDialogTab(event, element)) return;
      if (handleDialogEscape(event, () => { if (!busyRef.current) cancelRef.current(); })) return;
      if (handleDialogActionArrows(event, element)) return;
      if (isPlainDialogKey(event, 'Enter')) {
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat || busyRef.current) return;
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement && activeEl.dataset.deleteAction === 'cancel') {
          cancelRef.current();
        } else {
          confirmRef.current();
        }
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      suppressHover();
      window.removeEventListener('keydown', onKey, true);
      if (element instanceof HTMLDialogElement) element.close();
      restoreDialogFocus(trigger);
    };
  }, []);

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    deleteDialogOutsideSwallower.swallow(undefined, document.querySelector('.app-surface'));
    if (!busyRef.current) cancelRef.current();
  }

  let descriptionKey: 'bookmarkDeleteMessageEmpty' | 'bookmarkDeleteMessageOne' | 'bookmarkDeleteMessage' = 'bookmarkDeleteMessage';
  if (count <= 0) descriptionKey = 'bookmarkDeleteMessageEmpty';
  else if (count === 1) descriptionKey = 'bookmarkDeleteMessageOne';
  const description = t(descriptionKey)
    .replace('{name}', group.name)
    .replace('{count}', count.toLocaleString('en'));

  return createPortal(
    <dialog
      ref={dialog}
      tabIndex={-1}
      className="clipboard-delete-confirm bookmark-dialog bookmark-delete-dialog"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      onPointerDown={(event) => {
        if (event.button !== 0 || event.target !== event.currentTarget) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (rect.width > 0 && (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom)) {
          dismissFromBackdrop(event);
        }
      }}
      onCancel={(event) => { event.preventDefault(); if (!busyRef.current) cancelRef.current(); }}
    >
      <ActivityBeam label={t('working')} active={busy} />
      <strong id={titleId} className="bookmark-dialog-title">
        <span className="bookmark-dialog-title-icon clipboard-dialog-title-danger" data-symbol="trash" aria-hidden="true">
          <HistoryIcon name="trash" />
        </span>
        <span>{t('bookmarkDeleteTitle')}</span>
      </strong>
      <p id={descriptionId}>{description}</p>
      {error && <p className="bookmark-dialog-error" role="alert">{error}</p>}
      <div className="clipboard-delete-confirm-actions bookmark-delete-actions">
        <button type="button" data-delete-action="cancel" disabled={busy} aria-keyshortcuts="Escape" onClick={onCancel}>
          {t('clipboardCancel')}
          <span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
        </button>
        <button
          type="button"
          data-initial-focus
          data-delete-action="confirm"
          disabled={busy}
          className="clipboard-delete-confirm-action"
          aria-keyshortcuts="Enter"
          onClick={onConfirm}
        >
          {t('clipboardDeleteConfirm')}
          <span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
        </button>
      </div>
    </dialog>,
    document.body,
  );
}
