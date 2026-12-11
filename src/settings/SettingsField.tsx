import type { ReactNode } from 'react';
import { AlertTriangle } from 'lucide-react';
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

/** Shared row layout enforcing uniform alignment, subtitles, and dimmed states across settings pages. */
export function SettingsField({
  icon,
  label,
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

  const mainNode = <div className="settings-field-main">
    {status
      ? <div className="settings-field-label-row">
          {labelNode}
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
