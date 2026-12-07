import { useState, type ReactNode } from 'react';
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

/** Smoothly collapsible inline child row anchored beneath an in-card parent toggle. */
export function SettingsSubrowCollapse({
  open,
  ready = true,
  settingKey,
  children,
}: {
  open: boolean;
  ready?: boolean;
  settingKey?: string;
  children: ReactNode;
}) {
  const [prevReady, setPrevReady] = useState(ready);
  const [prevOpen, setPrevOpen] = useState(open);
  const [animated, setAnimated] = useState(false);

  if (ready !== prevReady) {
    setPrevReady(ready);
    setPrevOpen(open);
  } else if (ready && open !== prevOpen) {
    setPrevOpen(open);
    if (!animated) setAnimated(true);
  }

  return <div
    className="settings-subrow-collapse"
    data-open={open ? 'true' : 'false'}
    data-animated={animated ? 'true' : undefined}
    data-setting-key={open ? settingKey : undefined}
    aria-hidden={!open || undefined}
    inert={!open}
  >
    <div className="settings-subrow-collapse-inner">
      <div className="settings-search-row settings-subrow">
        {children}
      </div>
    </div>
  </div>;
}
