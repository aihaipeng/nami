import { useEffect, useId, useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { focusDialogInitial, handleDialogActionArrows, handleDialogEscape, isPlainDialogKey, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import type { Translate } from '../shared/i18n';
import { suppressHover } from '../shared/windowMoveGuard';
import { HistoryIcon } from '../translation/HistoryIcon';

// Module-scoped so the gesture swallower survives dialog unmount on scrim pointerdown.
const deleteConfirmOutsideSwallower = createOutsideInteractionSwallower();

export function markedDeleteDescription(t: Translate, record: { isFavorite: boolean; isPinned: boolean }) {
  if (record.isPinned && record.isFavorite) return t('clipboardDeletePinnedFavorite');
  if (record.isPinned) return t('clipboardDeletePinned');
  if (record.isFavorite) return t('clipboardDeleteFavorite');
  return t('clipboardDeleteUnmarked');
}

export function ClipboardDeleteConfirm({ t, description, onCancel, onConfirm, native = false, portalTarget }: {
  t: Translate;
  description: string;
  onCancel: () => void;
  onConfirm: () => void;
  native?: boolean;
  portalTarget?: Element | null;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const scopedBox = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  const cancelRef = useRef(onCancel);
  const confirmRef = useRef(onConfirm);
  cancelRef.current = onCancel;
  confirmRef.current = onConfirm;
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
    const element = scoped ? scopedBox.current : dialog.current;
    if (!element) return;
    suppressHover();
    deleteConfirmOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (!scoped && element instanceof HTMLDialogElement) element.showModal();
    focusDialogInitial(element);
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (trapDialogTab(event, element)) return;
      if (handleDialogEscape(event, () => cancelRef.current())) return;
      if (handleDialogActionArrows(event, element)) return;
      if (isPlainDialogKey(event, 'Enter')) {
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat) return;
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
      if (!scoped && element instanceof HTMLDialogElement) element.close();
      restoreDialogFocus(trigger);
    };
  }, [scoped]);

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    deleteConfirmOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
    cancelRef.current();
  }

  const body = <>
    <strong id={titleId} className="bookmark-dialog-title">
      <span className="bookmark-dialog-title-icon clipboard-dialog-title-danger" data-symbol="trash" aria-hidden="true">
        <HistoryIcon name="trash" />
      </span>
      <span>{t('clipboardDeleteMarkedTitle')}</span>
    </strong>
    <p id={descriptionId}>{description}</p>
    <div className="clipboard-delete-confirm-actions">
      <button type="button" data-delete-action="cancel" aria-keyshortcuts="Escape" onClick={onCancel}>{t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span></button>
      <button type="button" data-initial-focus data-delete-action="confirm" className="clipboard-delete-confirm-action" aria-keyshortcuts="Enter" onClick={onConfirm}>{t('clipboardDeleteConfirm')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span></button>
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
        <div ref={scopedBox} tabIndex={-1} className="clipboard-delete-confirm" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descriptionId}>
          {body}
        </div>
      </div>,
      portalTarget,
    );
  }

  return createPortal(
    <dialog ref={dialog} tabIndex={-1} className="clipboard-delete-confirm" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descriptionId}
      onPointerDown={(event) => {
        if (event.button !== 0 || event.target !== event.currentTarget) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (rect.width > 0 && (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom)) {
          dismissFromBackdrop(event);
        }
      }}
      onCancel={(event) => { event.preventDefault(); cancelRef.current(); }}>
      {body}
    </dialog>,
    document.body,
  );
}
