import type { ReactNode } from 'react';
import type { Translate } from '../shared/i18n';
import { SettingHintTip } from './SettingHintTip';

/** Shared row layout enforcing uniform alignment, subtitles, hints, and dimmed states across settings pages. */
export function SettingsField({
  label,
  subtitle,
  hint,
  hintConflict,
  hintWidth,
  htmlFor,
  labelId,
  dimmed,
  readonly,
  className,
  t,
  children,
}: {
  label: string;
  subtitle?: string;
  hint?: string;
  hintConflict?: boolean;
  hintWidth?: number;
  htmlFor?: string;
  labelId?: string;
  dimmed?: boolean;
  readonly?: boolean;
  className?: string;
  t?: Translate;
  children?: ReactNode;
}) {
  const hintLabel = hint && t ? t('shortcutHintLabel').replace('{title}', label) : `${label} info`;
  const classes = [
    'settings-field',
    readonly ? 'settings-field-readonly' : '',
    className ?? '',
  ].filter(Boolean).join(' ');

  return <div className={classes} data-dimmed={dimmed || undefined}>
    <div className="settings-field-main">
      <div className="settings-field-label-row settings-shortcut-name">
        {htmlFor
          ? <label className="settings-field-content" htmlFor={htmlFor} id={labelId}>{label}</label>
          : <span className="settings-field-content" id={labelId}>{label}</span>}
        {hint && <SettingHintTip label={hintLabel} text={hint} conflict={hintConflict} width={hintWidth} />}
      </div>
      {subtitle && <p className="settings-field-subtitle">{subtitle}</p>}
    </div>
    {children}
  </div>;
}
