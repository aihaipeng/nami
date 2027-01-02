import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { AlertTriangle, ArrowUpRight, HelpCircle } from 'lucide-react';
import type { WindowPositionMode } from '../shared/contracts';
import type { Translate } from '../shared/i18n';

export function windowPositionItems(t: Translate): readonly { code: WindowPositionMode; name: string }[] {
  return [
    { code: 'lastPosition', name: t('windowPositionLast') },
    { code: 'center', name: t('windowPositionCenter') },
    { code: 'mouse', name: t('windowPositionMouse') },
    { code: 'cursor', name: t('windowPositionCursor') },
  ];
}

/** Compact '?' icon trigger that renders a viewport-clamped tooltip via Portal. */
export function SettingsHelpTip({ text }: { text: string }) {
  const triggerRef = useRef<HTMLButtonElement>(null);
  const tooltipRef = useRef<HTMLDivElement>(null);
  const tooltipId = useId();
  const [open, setOpen] = useState(false);
  const [coords, setCoords] = useState<{ top: number; left: number; ready: boolean }>({
    top: 0,
    left: 0,
    ready: false,
  });

  useLayoutEffect(() => {
    if (!open || !triggerRef.current || !tooltipRef.current) return;
    const rect = triggerRef.current.getBoundingClientRect();
    const tipRect = tooltipRef.current.getBoundingClientRect();
    const margin = 8;
    const viewport = triggerRef.current.closest<HTMLElement>('.settings-content-viewport');
    const titlebar = document.querySelector<HTMLElement>('.settings-titlebar');
    const topBound = Math.max(
      viewport ? viewport.getBoundingClientRect().top : 0,
      titlebar ? titlebar.getBoundingClientRect().bottom : 0,
    );
    const topSafe = topBound + margin;
    let top = rect.top - tipRect.height - 6;
    if (top < topSafe) {
      top = rect.bottom + 6;
    }
    const maxTop = Math.max(topSafe, window.innerHeight - tipRect.height - margin);
    top = Math.max(topSafe, Math.min(maxTop, top));
    let left = rect.left + rect.width / 2 - tipRect.width / 2;
    left = Math.max(margin, Math.min(window.innerWidth - tipRect.width - margin, left));
    setCoords({ top: Math.round(top), left: Math.round(left), ready: true });
  }, [open, text]);

  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener('scroll', close, true);
    window.addEventListener('resize', close);
    document.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('scroll', close, true);
      window.removeEventListener('resize', close);
      document.removeEventListener('keydown', onKeyDown);
    };
  }, [open]);

  const show = () => {
    setCoords({ top: 0, left: 0, ready: false });
    setOpen(true);
  };

  const hide = () => {
    setOpen(false);
  };

  return <>
    <button
      ref={triggerRef}
      type="button"
      className="settings-help-trigger"
      aria-label={open ? undefined : text}
      aria-describedby={open ? tooltipId : undefined}
      onMouseEnter={show}
      onMouseLeave={hide}
      onFocus={show}
      onBlur={hide}
    >
      <HelpCircle aria-hidden="true" />
    </button>
    {open && typeof document !== 'undefined' && createPortal(
      <div
        ref={tooltipRef}
        id={tooltipId}
        role="tooltip"
        className="settings-help-tooltip"
        data-visible={coords.ready ? 'true' : 'false'}
        style={{ top: `${coords.top}px`, left: `${coords.left}px` }}
      >
        {text}
      </div>,
      document.body,
    )}
  </>;
}

/** Divider-free inline permission hint row placed directly beneath a setting row inside its .settings-search-row. */
export function SettingsPermissionHint({
  message,
  actionLabel,
  disabled,
  onAuthorize,
  settingKey,
}: {
  message: string;
  actionLabel: string;
  disabled?: boolean;
  onAuthorize: () => void;
  settingKey?: string;
}) {
  const messageId = useId();
  return <div className="settings-perm-hint" data-setting-key={settingKey}>
    <span className="settings-perm-hint-lead">
      <AlertTriangle className="settings-perm-hint-icon" aria-hidden="true" />
      <span id={messageId} className="settings-perm-hint-text">{message}</span>
    </span>
    <button
      type="button"
      className="settings-perm-pill settings-perm-action"
      data-state="action"
      aria-describedby={messageId}
      disabled={disabled}
      onClick={onAuthorize}
    >
      <ArrowUpRight aria-hidden="true" />
      <span>{actionLabel}</span>
    </button>
  </div>;
}

/** Shared row layout enforcing uniform alignment, optional '?' help tips, and dimmed states across settings pages. */
export function SettingsField({
  icon,
  label,
  help,
  status,
  subtitle,
  subtitleId,
  htmlFor,
  labelId,
  dimmed,
  className,
  children,
}: {
  icon?: ReactNode;
  label: string;
  help?: string;
  status?: ReactNode;
  subtitle?: string;
  subtitleId?: string;
  htmlFor?: string;
  labelId?: string;
  dimmed?: boolean;
  className?: string;
  children?: ReactNode;
}) {
  const classes = [
    'settings-field',
    className ?? '',
  ].filter(Boolean).join(' ');

  const labelNode = htmlFor
    ? <label className="settings-field-content" htmlFor={htmlFor} id={labelId}>{label}</label>
    : <span className="settings-field-content" id={labelId}>{label}</span>;

  const hasLabelExtras = Boolean(help || status);
  const mainNode = <div className="settings-field-main">
    {hasLabelExtras
      ? <div className="settings-field-label-row">
          {labelNode}
          {help && <SettingsHelpTip text={help} />}
          {status}
        </div>
      : labelNode}
    {subtitle && <p id={subtitleId} className="settings-field-subtitle">{subtitle}</p>}
  </div>;

  return <div className={classes} data-dimmed={dimmed || undefined}>
    {icon
      ? <div className="settings-field-lead">
          <span className="settings-field-icon" aria-hidden="true">{icon}</span>
          {mainNode}
        </div>
      : mainNode}
    {children}
  </div>;
}

/** Spec-compliant amber warning banner for inline permission prompts, conflicts, and unavailability notes. */
export function SettingsWarningBanner({
  title,
  message,
  action,
  role,
  settingKey,
  standalone = false,
}: {
  title?: string;
  message: string;
  action?: ReactNode;
  role?: 'status' | 'alert';
  settingKey?: string;
  standalone?: boolean;
}) {
  const banner = <div className={standalone ? 'settings-warning-banner settings-warning-standalone' : 'settings-warning-banner'} role={role}>
    <AlertTriangle className="settings-warning-icon" aria-hidden="true" />
    <div className="settings-warning-body">
      {title && <span className="settings-warning-title">{title}</span>}
      <p className="settings-warning-message">{message}</p>
    </div>
    {action && <div className="settings-warning-action">{action}</div>}
  </div>;

  if (standalone) return banner;
  return <div className={settingKey ? 'settings-search-row settings-warning-wrap' : 'settings-warning-wrap'} data-setting-key={settingKey}>
    {banner}
  </div>;
}
