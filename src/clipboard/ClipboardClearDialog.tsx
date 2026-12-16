import { useEffect, useId, useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ActivityBeam } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { focusDialogInitial, handleDialogEscape, isPlainDialogKey, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import type { Translate } from '../shared/i18n';
import { HistoryIcon } from '../translation/HistoryIcon';

const clearDialogOutsideSwallower = createOutsideInteractionSwallower();

export type ClipboardClearScope = 'ordinary' | 'all';

export interface ClipboardClearPreview {
  total: number;
  ordinary: number;
  protectedCount: number;
  token: string;
}

export function clearHistoryDescription(t: Translate, preview: ClipboardClearPreview) {
  if (preview.total <= 0) return t('clipboardClearEmpty');
  const totalText = preview.total.toLocaleString('en');
  if (preview.protectedCount <= 0) {
    return (preview.total === 1
      ? t('clipboardClearDescriptionOrdinaryOnlyOne')
      : t('clipboardClearDescriptionOrdinaryOnly')).replace('{total}', totalText);
  }
  if (preview.ordinary <= 0) {
    return (preview.total === 1
      ? t('clipboardClearDescriptionProtectedOnlyOne')
      : t('clipboardClearDescriptionProtectedOnly')).replace('{total}', totalText);
  }
  return t('clipboardClearDescriptionMixed')
    .replace('{total}', totalText)
    .replace('{protected}', preview.protectedCount.toLocaleString('en'));
}

export function ClipboardClearDialog({
  preview,
  busy = false,
  native = false,
  primaryModifier = 'meta',
  t,
  onCancel,
  onConfirm,
}: {
  preview: ClipboardClearPreview;
  busy?: boolean;
  native?: boolean;
  primaryModifier?: 'meta' | 'control';
  t: Translate;
  onCancel: () => void;
  onConfirm: (scope: ClipboardClearScope) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  const busyRef = useRef(busy);
  busyRef.current = busy;
  const previewRef = useRef(preview);
  previewRef.current = preview;
  const primaryModifierRef = useRef(primaryModifier);
  primaryModifierRef.current = primaryModifier;
  const cancelRef = useRef(onCancel);
  const confirmRef = useRef(onConfirm);
  cancelRef.current = onCancel;
  confirmRef.current = onConfirm;

  const canClearOrdinary = !busy && preview.ordinary > 0;
  const canClearAll = !busy && preview.total > 0;
  const primaryModSymbol = primaryModifier === 'control' ? 'Ctrl' : '⌘';
  const primaryAriaModifier = primaryModifier === 'control' ? 'Control' : 'Meta';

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
    clearDialogOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (element instanceof HTMLDialogElement) element.showModal();
    focusDialogInitial(element);

    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (trapDialogTab(event, element)) return;
      if (handleDialogEscape(event, () => { if (!busyRef.current) cancelRef.current(); })) return;

      const primary = primaryModifierRef.current === 'control'
        ? event.ctrlKey && !event.metaKey
        : event.metaKey && !event.ctrlKey;
      if (primary && !event.altKey && !event.shiftKey && event.key === 'Enter') {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat && !busyRef.current && previewRef.current.total > 0) {
          confirmRef.current('all');
        }
        return;
      }

      if (!event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey
        && (event.key === 'ArrowLeft' || event.key === 'ArrowRight' || event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
        const buttons = [...element.querySelectorAll<HTMLButtonElement>('.clipboard-delete-confirm-actions button:not(:disabled)')];
        if (buttons.length > 0) {
          event.preventDefault();
          event.stopPropagation();
          const activeEl = document.activeElement;
          const currentIndex = activeEl instanceof HTMLButtonElement ? buttons.indexOf(activeEl) : -1;
          const step = event.key === 'ArrowRight' || event.key === 'ArrowDown' ? 1 : -1;
          const nextIndex = currentIndex < 0
            ? (step > 0 ? 0 : buttons.length - 1)
            : (currentIndex + step + buttons.length) % buttons.length;
          buttons[nextIndex]?.focus({ preventScroll: true });
        }
        return;
      }

      if (isPlainDialogKey(event, 'Enter')) {
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat || busyRef.current) return;
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement && element.contains(activeEl) && !activeEl.disabled) {
          const action = activeEl.dataset.clearAction;
          if (action === 'ordinary') confirmRef.current('ordinary');
          else if (action === 'all') confirmRef.current('all');
          else cancelRef.current();
          return;
        }
        if (previewRef.current.ordinary > 0) {
          confirmRef.current('ordinary');
        } else {
          cancelRef.current();
        }
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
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
      <div className="clipboard-delete-confirm-actions clipboard-clear-actions">
        <button
          type="button"
          data-initial-focus={!canClearOrdinary ? '' : undefined}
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
          data-clear-action="all"
          disabled={!canClearAll}
          className="clipboard-delete-confirm-action"
          aria-keyshortcuts={canClearAll ? `${primaryAriaModifier}+Enter` : undefined}
          onClick={() => onConfirm('all')}
        >
          {t('clipboardClearAll')}
          {canClearAll && <span className="keycaps" aria-hidden="true">
            <kbd data-single={primaryModSymbol.length === 1 ? 'true' : undefined}>{primaryModSymbol}</kbd>
            <kbd data-single="true">↵</kbd>
          </span>}
        </button>
        <button
          type="button"
          data-initial-focus={canClearOrdinary ? '' : undefined}
          data-clear-action="ordinary"
          disabled={!canClearOrdinary}
          aria-keyshortcuts={canClearOrdinary ? 'Enter' : undefined}
          onClick={() => onConfirm('ordinary')}
        >
          {t('clipboardClearKeepProtected')}
          {canClearOrdinary && <span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>}
        </button>
      </div>
    </dialog>,
    document.body,
  );
}
