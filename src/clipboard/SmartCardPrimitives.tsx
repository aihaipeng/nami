import { CircleCheck } from 'lucide-react';
import type { Translate } from '../shared/i18n';
import { useActionDone } from '../shared/useActionDone';
import { HistoryIcon } from '../translation/HistoryIcon';

export interface CopyableRow {
  key: string;
  label: string;
  value: string;
}

export function useCopiedKey(t: Translate, resetKey?: string) {
  const { doneKey, announcement, run } = useActionDone(resetKey);
  return {
    copied: doneKey,
    announcement,
    copyValue: (key: string, value: string, onCopy: (text: string) => Promise<boolean>) =>
      run(key, () => onCopy(value), { lockWhileDone: true, announcement: t('copiedToClipboard') }),
    runAction: (key: string, action: () => boolean | void | Promise<boolean | void>) => run(key, action),
  };
}

export function formatCopyLabel(t: Translate, label: string) {
  const separator = t.locale === 'zh-CN' && /^[A-Za-z0-9#]/.test(label) ? ' ' : '';
  return t('copyNamedAria').replace('{label}', `${separator}${label}`);
}

export function SmartCopyButton({ active, disabled, label, onClick }: {
  active: boolean;
  disabled: boolean;
  label: string;
  onClick: () => void;
}) {
  return <button
    type="button"
    className={`icon-button clipboard-smart-icon-button${active ? ' record-copied' : ''}`}
    disabled={disabled}
    aria-label={label}
    onClick={onClick}
  >
    {active ? <CircleCheck className="copy-success" aria-hidden="true" /> : <HistoryIcon name="doc.on.doc" />}
  </button>;
}

export function SmartCopyRows({ rows, copied, canCopy, onCopy, copyValue, t }: {
  rows: CopyableRow[];
  copied: string | null;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  copyValue: (key: string, value: string, onCopy: (text: string) => Promise<boolean>) => void;
  t: Translate;
}) {
  return <>{rows.map((row) => <div className="clipboard-smart-row" key={row.key}>
    <span className="clipboard-smart-key">{row.label}</span>
    <code className="clipboard-smart-value">{row.value}</code>
    <SmartCopyButton
      active={copied === row.key}
      disabled={!canCopy}
      label={formatCopyLabel(t, row.label)}
      onClick={() => { copyValue(row.key, row.value, onCopy); }}
    />
  </div>)}</>;
}
