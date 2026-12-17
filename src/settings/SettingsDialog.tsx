import { createContext, useContext, useEffect, useId, useLayoutEffect, useRef, type KeyboardEventHandler, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react';
import { ActivityBeam, type ActivityTracker } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { focusDialogInitial, handleDialogActionArrows, handleDialogEscape, isPlainDialogKey, restoreDialogFocus, trapDialogTab } from '../shared/dialogFocus';
import { suppressHover } from '../shared/windowMoveGuard';

const settingsDialogOutsideSwallower = createOutsideInteractionSwallower();

export const SettingsModalBeamContext = createContext<ActivityTracker | undefined>(undefined);

export function SettingsDialog({
  title,
  icon,
  description,
  onClose,
  onConfirm,
  onKeyDown,
  children,
  className,
  role = 'dialog',
  destructive = false,
  loading = false,
  loadingLabel = 'Working',
}: {
  className?: string;
  role?: 'dialog' | 'alertdialog';
  destructive?: boolean;
  title: string;
  icon?: ReactNode;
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
  const destructiveRef = useRef(destructive);
  closeRef.current = onClose;
  confirmRef.current = onConfirm;
  loadingRef.current = loading;
  destructiveRef.current = destructive;
  useEffect(() => {
    if (!loading || !suppressBeam) return;
    suppressBeam(1);
    return () => suppressBeam(-1);
  }, [loading, suppressBeam]);
  useLayoutEffect(() => {
    const element = dialog.current!;
    suppressHover();
    settingsDialogOutsideSwallower.clear();
    const trigger = document.activeElement;
    element.showModal();
    focusDialogInitial(element);
    const onWindowCapture = (event: KeyboardEvent) => {
      if (!element.open || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (trapDialogTab(event, element)) return;
      if (handleDialogEscape(event, () => { if (!loadingRef.current) closeRef.current(); })) return;
      if (handleDialogActionArrows(event, element, '.settings-dialog-actions button:not(:disabled):not([aria-disabled="true"])')) return;
    };
    const onWindowBubble = (event: KeyboardEvent) => {
      if (!element.open || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (!isPlainDialogKey(event, 'Enter')) return;
      const activeEl = document.activeElement;
      if (activeEl instanceof HTMLButtonElement) {
        if (activeEl.disabled || activeEl.getAttribute('aria-disabled') === 'true') {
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
        if (activeEl.type === 'submit' || activeEl.dataset.dialogAction === 'confirm') {
          if (confirmRef.current) {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat && !loadingRef.current) confirmRef.current();
          }
          return;
        }
      }
      if (destructiveRef.current) {
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      const submitButton = element.querySelector<HTMLButtonElement>('button[type="submit"]');
      if (submitButton && (submitButton.disabled || submitButton.getAttribute('aria-disabled') === 'true')) {
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      if (confirmRef.current) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat && !loadingRef.current) confirmRef.current();
      }
    };
    window.addEventListener('keydown', onWindowCapture, true);
    window.addEventListener('keydown', onWindowBubble, false);
    return () => {
      suppressHover();
      window.removeEventListener('keydown', onWindowCapture, true);
      window.removeEventListener('keydown', onWindowBubble, false);
      element.close();
      restoreDialogFocus(trigger);
    };
  }, []);

  function dismissFromBackdrop(event: ReactPointerEvent<HTMLDialogElement>) {
    event.preventDefault();
    event.stopPropagation();
    settingsDialogOutsideSwallower.swallow(undefined, document.querySelector('.settings-shell'));
    if (!loadingRef.current) closeRef.current();
  }

  return <dialog ref={dialog} tabIndex={-1} className={className ? `settings-dialog ${className}` : 'settings-dialog'} role={role}
    aria-labelledby={`${id}-title`} aria-describedby={description ? `${id}-description` : undefined} aria-busy={loading || undefined}
    onPointerDown={(event) => {
      if (event.button !== 0 || event.target !== event.currentTarget) return;
      const rect = event.currentTarget.getBoundingClientRect();
      if (rect.width > 0 && (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom)) {
        dismissFromBackdrop(event);
      }
    }}
    onKeyDown={onKeyDown} onCancel={(event) => { event.preventDefault(); if (!loadingRef.current) closeRef.current(); }}>
    <ActivityBeam label={loadingLabel} active={loading} />
    <h3 id={`${id}-title`} className="bookmark-dialog-title">
      {icon && <span className={`bookmark-dialog-title-icon${destructive ? ' clipboard-dialog-title-danger' : ''}`} aria-hidden="true">{icon}</span>}
      <span>{title}</span>
    </h3>
    {description && <p id={`${id}-description`}>{description}</p>}
    {children}
  </dialog>;
}
