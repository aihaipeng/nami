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
  onKeyDown,
  children,
  className,
  role = 'dialog',
  destructive = false,
  loading = false,
  dismissDisabled = loading,
  loadingLabel = 'Working',
}: {
  className?: string;
  role?: 'dialog' | 'alertdialog';
  destructive?: boolean;
  title: string;
  icon?: ReactNode;
  description?: string;
  onClose: () => void;
  onKeyDown?: KeyboardEventHandler<HTMLDialogElement>;
  children: ReactNode;
  loading?: boolean;
  dismissDisabled?: boolean;
  loadingLabel?: string;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const suppressBeam = useContext(SettingsModalBeamContext);
  const closeRef = useRef(onClose);
  const dismissDisabledRef = useRef(dismissDisabled);
  const destructiveRef = useRef(destructive);
  closeRef.current = onClose;
  dismissDisabledRef.current = dismissDisabled;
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
      if (handleDialogEscape(event, () => { if (!dismissDisabledRef.current) closeRef.current(); })) return;
      if (handleDialogActionArrows(event, element, '.settings-dialog-actions button:not(:disabled):not([aria-disabled="true"])')) return;
      if (isPlainDialogKey(event, 'Enter')) {
        const activeEl = document.activeElement;
        if (activeEl instanceof HTMLInputElement && activeEl.form && element.contains(activeEl.form)) {
          return;
        }
        if (activeEl instanceof HTMLButtonElement && element.contains(activeEl) && !activeEl.disabled && activeEl.getAttribute('aria-disabled') !== 'true') {
          return;
        }
        if (destructiveRef.current || !(activeEl instanceof HTMLElement) || activeEl === element) {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
      }
    };
    window.addEventListener('keydown', onWindowCapture, true);
    return () => {
      suppressHover();
      window.removeEventListener('keydown', onWindowCapture, true);
      element.close();
      restoreDialogFocus(trigger);
    };
  }, []);

  function dismissFromBackdrop(event: ReactPointerEvent<HTMLDialogElement>) {
    event.preventDefault();
    event.stopPropagation();
    settingsDialogOutsideSwallower.swallow(undefined, document.querySelector('.settings-shell'));
    if (!dismissDisabledRef.current) closeRef.current();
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
    onKeyDown={onKeyDown} onCancel={(event) => { event.preventDefault(); if (!dismissDisabledRef.current) closeRef.current(); }}>
    <ActivityBeam label={loadingLabel} active={loading} />
    <h3 id={`${id}-title`} className="bookmark-dialog-title">
      {icon && <span className={`bookmark-dialog-title-icon${destructive ? ' clipboard-dialog-title-danger' : ''}`} aria-hidden="true">{icon}</span>}
      <span>{title}</span>
    </h3>
    {description && <p id={`${id}-description`}>{description}</p>}
    {children}
  </dialog>;
}
