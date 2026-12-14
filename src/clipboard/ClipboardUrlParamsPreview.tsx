import { memo } from 'react';
import type { Translate } from '../shared/i18n';
import { useActionDone } from '../shared/useActionDone';
import { formatCopyLabel, SmartCopyButton } from './ClipboardSmartDetail';
import { formatUrlQueryParamsJson, type ParsedUrlQueryParams } from './smartUrlQuery';

export const ClipboardUrlParamsPreview = memo(function ClipboardUrlParamsPreview({
  parsed,
  recordKey,
  canCopy,
  onCopy,
  t,
}: {
  parsed: ParsedUrlQueryParams;
  recordKey: string;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { doneKey, announcement, run } = useActionDone(recordKey);

  const copyValue = (key: string, getValue: () => string) =>
    run(key, () => onCopy(getValue()), { lockWhileDone: true, announcement: t('copiedToClipboard') });

  const heading = parsed.source === 'hash' ? t('clipboardUrlHashParams') : t('clipboardUrlQueryParams');
  const countLabel = parsed.truncated ? `${parsed.params.length}+` : String(parsed.params.length);

  return <div
    className="clipboard-smart-card clipboard-url-params-preview"
    data-query-source={parsed.source}
    data-tauri-drag-region="false"
  >
    <div className="clipboard-smart-header">
      <span className="clipboard-url-params-heading">
        <span className="clipboard-smart-heading">{heading}</span>
        <span className="clipboard-url-params-count">{countLabel}</span>
      </span>
      <SmartCopyButton
        active={doneKey === 'json'}
        disabled={!canCopy}
        label={t('clipboardUrlCopyAllParams')}
        onClick={() => { void copyValue('json', () => formatUrlQueryParamsJson(parsed.params)); }}
      />
    </div>
    <div className="clipboard-smart-rows clipboard-url-params-rows clipboard-smart-divider">
      {parsed.params.map((param, index) => {
        const key = `param:${index}`;
        const hasValue = param.value.length > 0;
        const copyTargetLabel = param.key || t('clipboardUrlParamsTab');
        return <div className="clipboard-smart-row" key={`${index}:${param.key}`}>
          <span className={`clipboard-smart-key${param.key ? '' : ' clipboard-smart-value-missing'}`}>
            {param.key || '—'}
          </span>
          {hasValue
            ? <>
              <code className="clipboard-smart-value">{param.value}</code>
              <SmartCopyButton
                active={doneKey === key}
                disabled={!canCopy}
                label={formatCopyLabel(t, copyTargetLabel)}
                onClick={() => { void copyValue(key, () => param.value); }}
              />
            </>
            : <span className="clipboard-smart-value clipboard-smart-value-missing" aria-hidden="true">—</span>}
        </div>;
      })}
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});
