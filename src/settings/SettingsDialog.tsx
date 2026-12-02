import { createContext, useContext, useEffect, useId, useLayoutEffect, useRef, type KeyboardEventHandler, type ReactNode } from 'react';
import { ActivityBeam, type ActivityTracker } from '../shared/ActivityBeam';

export const SettingsModalBeamContext = createContext<ActivityTracker | undefined>(undefined);

export function SettingsDialog({
  title,
  description,
  onClose,
  onKeyDown,
  children,
  className,
  role = 'alertdialog',
  loading = false,
  loadingLabel = 'Working',
}: {
  className?: string;
  role?: 'dialog' | 'alertdialog';
  title: string;
  description?: string;
  onClose: () => void;
  onKeyDown?: KeyboardEventHandler<HTMLDialogElement>;
  children: ReactNode;
  loading?: boolean;
  loadingLabel?: string;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const suppressBeam = useContext(SettingsModalBeamContext);
  useEffect(() => {
    if (!loading || !suppressBeam) return;
    suppressBeam(1);
    return () => suppressBeam(-1);
  }, [loading, suppressBeam]);
  useLayoutEffect(() => {
    const element = dialog.current!;
    const trigger = document.activeElement;
    element.showModal();
    element.querySelector<HTMLElement>('[data-initial-focus]')?.focus({ preventScroll: true });
    return () => {
      element.close();
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus({ preventScroll: true });
    };
  }, []);
  return <dialog ref={dialog} className={className ? `settings-dialog ${className}` : 'settings-dialog'} role={role}
    aria-labelledby={`${id}-title`} aria-describedby={description ? `${id}-description` : undefined} aria-busy={loading || undefined}
    onKeyDown={onKeyDown} onCancel={(event) => { event.preventDefault(); onClose(); }}>
    <ActivityBeam label={loadingLabel} active={loading} />
    <h3 id={`${id}-title`}>{title}</h3>
    {description && <p id={`${id}-description`}>{description}</p>}
    {children}
  </dialog>;
}
