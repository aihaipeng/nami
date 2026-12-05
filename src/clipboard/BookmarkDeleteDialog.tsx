import { useEffect, useId, useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { BookmarkOff } from 'lucide-react';
import type { BookmarkGroup } from '../shared/bookmarks';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import type { Translate } from '../shared/i18n';

const deleteDialogOutsideSwallower = createOutsideInteractionSwallower();

export function BookmarkDeleteDialog({
  group,
  count,
  native = false,
  t,
  onCancel,
  onConfirm,
}: {
  group: BookmarkGroup;
  count: number;
  native?: boolean;
  t: Translate;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  const cancelRef = useRef(onCancel);
  const confirmRef = useRef(onConfirm);
  cancelRef.current = onCancel;
  confirmRef.current = onConfirm;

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
    const element = dialog.current;
    if (!element) return;
    deleteDialogOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (element instanceof HTMLDialogElement) element.showModal();
    (element.querySelector<HTMLElement>('[data-initial-focus]') ?? element).focus({ preventScroll: true });

    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Tab') {
        const focusables = [...element.querySelectorAll<HTMLElement>('button:not(:disabled)')];
        if (focusables.length > 0) {
          const first = focusables[0];
          const last = focusables[focusables.length - 1];
          const activeEl = document.activeElement;
          if (event.shiftKey) {
            if (activeEl === first || activeEl === element || !element.contains(activeEl)) {
              event.preventDefault();
              last.focus({ preventScroll: true });
            }
          } else if (activeEl === last || !element.contains(activeEl)) {
            event.preventDefault();
            first.focus({ preventScroll: true });
          }
        } else {
          event.preventDefault();
        }
        return;
      }
      if (event.key === 'Escape') {
        const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat && !modified) cancelRef.current();
        return;
      }
      if (event.key === 'Enter' && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement && activeEl.dataset.deleteAction === 'cancel') {
          return;
        }
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) confirmRef.current();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      if (element instanceof HTMLDialogElement) element.close();
      if (trigger instanceof HTMLElement && trigger.isConnected && !trigger.closest('[inert]')) trigger.focus({ preventScroll: true });
    };
  }, []);

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    deleteDialogOutsideSwallower.swallow(undefined, document.querySelector('.app-surface'));
    cancelRef.current();
  }

  const description = (count === 1 ? t('bookmarkDeleteMessageOne') : t('bookmarkDeleteMessage'))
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
      onCancel={(event) => { event.preventDefault(); cancelRef.current(); }}
    >
      <strong id={titleId} className="bookmark-dialog-title">
        <span className="bookmark-dialog-title-icon" data-symbol="bookmark.slash" aria-hidden="true">
          <BookmarkOff className="bookmark-dialog-title-svg" strokeWidth={2.1} aria-hidden="true" />
        </span>
        <span>{t('bookmarkDeleteTitle')}</span>
      </strong>
      <p id={descriptionId}>{description}</p>
      <div className="clipboard-delete-confirm-actions bookmark-delete-actions">
        <button type="button" data-initial-focus data-delete-action="cancel" aria-keyshortcuts="Escape" onClick={onCancel}>
          {t('clipboardCancel')}
          <span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
        </button>
        <button
          type="button"
          data-delete-action="confirm"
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
