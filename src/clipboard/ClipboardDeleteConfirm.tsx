import { useEffect, useId, useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import type { Translate } from '../shared/i18n';

// Module-scoped so the gesture swallower survives dialog unmount on scrim pointerdown.
const deleteConfirmOutsideSwallower = createOutsideInteractionSwallower();

export function markedDeleteDescription(t: Translate, record: { isFavorite: boolean; isPinned: boolean }) {
  if (record.isPinned && record.isFavorite) return t('clipboardDeletePinnedFavorite');
  if (record.isPinned) return t('clipboardDeletePinned');
  return t('clipboardDeleteFavorite');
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
    deleteConfirmOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (!scoped && element instanceof HTMLDialogElement) element.showModal();
    element.focus({ preventScroll: true });
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Tab') {
        const focusables = [...element.querySelectorAll<HTMLElement>('button:not(:disabled), [href], input:not(:disabled), [tabindex]:not([tabindex="-1"])')];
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
      if (event.key !== 'Escape' && event.key !== 'Enter') return;
      const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
      if (event.key === 'Enter' && !modified && !event.repeat && event.target instanceof HTMLButtonElement && element.contains(event.target)) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat || modified) return;
      if (event.key === 'Escape') cancelRef.current();
      else confirmRef.current();
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      if (!scoped && element instanceof HTMLDialogElement) element.close();
      if (trigger instanceof HTMLElement && trigger.isConnected && !trigger.closest('[inert]')) trigger.focus({ preventScroll: true });
    };
  }, [scoped]);

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    deleteConfirmOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
    cancelRef.current();
  }

  const body = <>
    <strong id={titleId}>{t('clipboardDeleteMarkedTitle')}</strong>
    <p id={descriptionId}>{description}</p>
    <div className="clipboard-delete-confirm-actions">
      <button type="button" aria-keyshortcuts="Escape" onClick={onCancel}>{t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span></button>
      <button type="button" className="clipboard-delete-confirm-action" aria-keyshortcuts="Enter" onClick={onConfirm}>{t('clipboardDeleteConfirm')}<span className="keycaps" aria-hidden="true"><kbd>↵</kbd></span></button>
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
