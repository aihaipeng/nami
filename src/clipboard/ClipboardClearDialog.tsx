import { useEffect, useId, useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ActivityBeam } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { focusDialogInitial, handleDialogActionArrows, handleDialogEscape, isPlainDialogKey, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import type { Translate } from '../shared/i18n';
import { suppressHover } from '../shared/windowMoveGuard';
import { HistoryIcon } from '../translation/HistoryIcon';

const clearDialogOutsideSwallower = createOutsideInteractionSwallower();

export interface ClipboardClearPreview {
  total: number;
  ordinary: number;
  protectedCount: number;
  token: string;
}

export function clearHistoryDescription(t: Translate, preview: ClipboardClearPreview) {
  if (preview.ordinary <= 0) return t('clipboardClearEmpty');
  return t('clipboardClearDescription');
}

export function ClipboardClearDialog({
  preview,
  busy = false,
  native = false,
  t,
  onCancel,
  onConfirm,
}: {
  preview: ClipboardClearPreview;
  busy?: boolean;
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
  const previewRef = useRef(preview);
  previewRef.current = preview;
  const cancelRef = useRef(onCancel);
  const confirmRef = useRef(onConfirm);
  cancelRef.current = onCancel;
  confirmRef.current = onConfirm;

  const canClear = !busy && preview.ordinary > 0;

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
    clearDialogOutsideSwallower.clear();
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
        if (activeEl instanceof HTMLButtonElement && element.contains(activeEl) && !activeEl.disabled && activeEl.dataset.clearAction === 'cancel') {
          cancelRef.current();
          return;
        }
        if (previewRef.current.ordinary > 0) {
          confirmRef.current();
        } else {
          cancelRef.current();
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
    clearDialogOutsideSwallower.swallow(undefined, document.querySelector('.app-surface'));
    if (!busyRef.current) cancelRef.current();
  }

  return createPortal(
    <dialog
      ref={dialog}
      tabIndex={-1}
      className="clipboard-delete-confirm clipboard-clear-dialog"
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
        <span>{t('clipboardClearHistoryTitle')}</span>
      </strong>
      <p id={descriptionId}>{clearHistoryDescription(t, preview)}</p>
      <div className="clipboard-delete-confirm-actions">
        <button
          type="button"
          data-initial-focus={!canClear ? '' : undefined}
          data-clear-action="cancel"
          disabled={busy}
          aria-keyshortcuts="Escape"
          onClick={onCancel}
        >
          {t('clipboardCancel')}
          <span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
        </button>
        <button
          type="button"
          data-initial-focus={canClear ? '' : undefined}
          data-clear-action="confirm"
          disabled={!canClear}
          className="clipboard-delete-confirm-action"
          aria-keyshortcuts={canClear ? 'Enter' : undefined}
          onClick={onConfirm}
        >
          {t('clipboardClearConfirm')}
          {canClear && <span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>}
        </button>
      </div>
    </dialog>,
    document.body,
  );
}
