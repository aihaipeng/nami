import { createContext, useContext, useEffect, useId, useLayoutEffect, useRef, type KeyboardEventHandler, type ReactNode } from 'react';
import { ActivityBeam, type ActivityTracker } from '../shared/ActivityBeam';
import { focusDialogInitial, handleDialogEscape, isPlainDialogKey, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';

export const SettingsModalBeamContext = createContext<ActivityTracker | undefined>(undefined);

export function SettingsDialog({
  title,
  description,
  onClose,
  onConfirm,
  onKeyDown,
  children,
  className,
  role = 'dialog',
  loading = false,
  loadingLabel = 'Working',
}: {
  className?: string;
  role?: 'dialog' | 'alertdialog';
  title: string;
  description?: string;
  onClose: () => void;
  onConfirm?: () => void;
  onKeyDown?: KeyboardEventHandler<HTMLDialogElement>;
  children: ReactNode;
  loading?: boolean;
  loadingLabel?: string;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const suppressBeam = useContext(SettingsModalBeamContext);
  const closeRef = useRef(onClose);
  const confirmRef = useRef(onConfirm);
  const loadingRef = useRef(loading);
  closeRef.current = onClose;
  confirmRef.current = onConfirm;
  loadingRef.current = loading;
  useEffect(() => {
    if (!loading || !suppressBeam) return;
    suppressBeam(1);
    return () => suppressBeam(-1);
  }, [loading, suppressBeam]);
  useLayoutEffect(() => {
    const element = dialog.current!;
    const trigger = document.activeElement;
    element.showModal();
    focusDialogInitial(element);
    const onKey = (event: KeyboardEvent) => {
      if (!element.open || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (trapDialogTab(event, element)) return;
      if (handleDialogEscape(event, () => { if (!loadingRef.current) closeRef.current(); })) return;
      if (isPlainDialogKey(event, 'Enter')) {
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLButtonElement) {
          if (activeEl.disabled) {
            event.preventDefault();
            event.stopPropagation();
            return;
          }
          if (activeEl.dataset.dialogAction === 'cancel') {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat && !loadingRef.current) closeRef.current();
            return;
          }
          if (activeEl.dataset.dialogAction === 'custom') {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat && !loadingRef.current) activeEl.click();
            return;
          }
        }
        if (confirmRef.current) {
          event.preventDefault();
          event.stopPropagation();
          if (!event.repeat && !loadingRef.current) confirmRef.current();
        }
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      element.close();
      restoreDialogFocus(trigger);
    };
  }, []);
  return <dialog ref={dialog} tabIndex={-1} className={className ? `settings-dialog ${className}` : 'settings-dialog'} role={role}
    aria-labelledby={`${id}-title`} aria-describedby={description ? `${id}-description` : undefined} aria-busy={loading || undefined}
    onKeyDown={onKeyDown} onCancel={(event) => { event.preventDefault(); if (!loadingRef.current) closeRef.current(); }}>
    <ActivityBeam label={loadingLabel} active={loading} />
    <h3 id={`${id}-title`}>{title}</h3>
    {description && <p id={`${id}-description`}>{description}</p>}
    {children}
  </dialog>;
}
