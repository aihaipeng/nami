import type { ReactNode } from 'react';
import type { Translate } from '../shared/i18n';

/** Shared row layout enforcing uniform alignment, subtitles, and dimmed states across settings pages. */
export function SettingsField({
  label,
  subtitle,
  subtitleConflict,
  htmlFor,
  labelId,
  dimmed,
  readonly,
  className,
  children,
}: {
  label: string;
  subtitle?: string;
  subtitleConflict?: boolean;
  htmlFor?: string;
  labelId?: string;
  dimmed?: boolean;
  readonly?: boolean;
  className?: string;
  t?: Translate;
  children?: ReactNode;
}) {
  const classes = [
    'settings-field',
    readonly ? 'settings-field-readonly' : '',
    className ?? '',
  ].filter(Boolean).join(' ');

  return <div className={classes} data-dimmed={dimmed || undefined}>
    <div className="settings-field-main">
      {htmlFor
        ? <label className="settings-field-content" htmlFor={htmlFor} id={labelId}>{label}</label>
        : <span className="settings-field-content" id={labelId}>{label}</span>}
      {subtitle && <p className="settings-field-subtitle" data-conflict={subtitleConflict || undefined}>{subtitle}</p>}
    </div>
    {children}
  </div>;
}
