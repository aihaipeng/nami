import { memo } from 'react';
import type { Translate } from '../shared/i18n';
import { useActionDone } from '../shared/useActionDone';
import { SmartCopyButton } from './ClipboardSmartDetail';
import { formatUrlQueryParamsJson, type ParsedUrlQueryParams } from './smartUrlQuery';

export const ClipboardUrlParamsPreview = memo(function ClipboardUrlParamsPreview({
  parsed,
  cleanUrl = null,
  recordKey,
  canCopy,
  onCopy,
  t,
}: {
  parsed: ParsedUrlQueryParams;
  cleanUrl?: string | null;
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

  const header = <div className="clipboard-smart-header">
    <span className="clipboard-url-params-heading">
      <span className="clipboard-smart-heading">{heading}</span>
      <span className="clipboard-url-params-count">{countLabel}</span>
    </span>
    <SmartCopyButton
      active={doneKey === 'json'}
      disabled={!canCopy}
      label={t('clipboardUrlCopyParamsJson')}
      onClick={() => { void copyValue('json', () => formatUrlQueryParamsJson(parsed.params)); }}
    />
  </div>;

  const rows = <div className={`clipboard-smart-rows clipboard-url-params-rows${cleanUrl ? '' : ' clipboard-smart-divider'}`}>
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
              label={`${t('copy')} ${copyTargetLabel}`}
              onClick={() => { void copyValue(key, () => param.value); }}
            />
          </>
          : <span className="clipboard-smart-value clipboard-smart-value-missing" aria-hidden="true">—</span>}
      </div>;
    })}
  </div>;

  return <div
    className="clipboard-smart-card clipboard-url-params-preview"
    data-query-source={parsed.source}
    data-tauri-drag-region="false"
  >
    {cleanUrl && <div className="clipboard-smart-rows clipboard-url-params-rows">
      <div className="clipboard-smart-row" data-meta="clean-url">
        <span className="clipboard-smart-key">{t('clipboardUrlClean')}</span>
        <code className="clipboard-smart-value">{cleanUrl}</code>
        <SmartCopyButton
          active={doneKey === 'clean'}
          disabled={!canCopy}
          label={`${t('copy')} ${t('clipboardUrlClean')}`}
          onClick={() => { void copyValue('clean', () => cleanUrl); }}
        />
      </div>
    </div>}

    {cleanUrl
      ? <div className="clipboard-smart-divider clipboard-url-params-section">
        {header}
        {rows}
      </div>
      : <>
        {header}
        {rows}
      </>}

    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});
