import { ChevronDown, ChevronRight, CircleCheck } from 'lucide-react';
import { memo, useEffect, useState } from 'react';
import type { Translate } from '../shared/i18n';
import { OpenExternalIcon } from '../shared/OpenExternalIcon';
import { useActionDone } from '../shared/useActionDone';
import { SmartCopyButton } from './ClipboardSmartDetail';
import type { ParsedCurlRequest } from './smartCurl';

function methodTone(method: string): 'get' | 'post' | 'put' | 'delete' | 'other' {
  if (method === 'GET' || method === 'HEAD') return 'get';
  if (method === 'POST') return 'post';
  if (method === 'PUT' || method === 'PATCH') return 'put';
  if (method === 'DELETE') return 'delete';
  return 'other';
}

export const ClipboardCurlPreview = memo(function ClipboardCurlPreview({
  request,
  recordKey,
  canCopy,
  canOpen,
  onCopy,
  onOpenUrl,
  t,
}: {
  request: ParsedCurlRequest;
  recordKey: string;
  canCopy: boolean;
  canOpen: boolean;
  onCopy: (text: string) => Promise<boolean>;
  onOpenUrl?: (url: string) => Promise<boolean | void>;
  t: Translate;
}) {
  const { doneKey, announcement, run } = useActionDone(recordKey);
  const [headersExpanded, setHeadersExpanded] = useState(false);

  useEffect(() => {
    setHeadersExpanded(false);
  }, [recordKey]);

  const copyValue = (key: string, value: string) =>
    run(key, () => onCopy(value), { lockWhileDone: true, announcement: t('copiedToClipboard') });

  const tone = methodTone(request.method);
  const showOpenUrl = Boolean(request.method === 'GET' && canOpen && onOpenUrl);
  const openDone = doneKey === 'open-url';

  return <div className="clipboard-smart-card clipboard-curl-preview" data-method={tone} data-tauri-drag-region="false">
    <div className="clipboard-curl-endpoint">
      <span className={`clipboard-smart-badge clipboard-curl-method clipboard-curl-method-${tone}`}>{request.method}</span>
      <code className="clipboard-smart-value clipboard-smart-value-wrap clipboard-curl-url">{request.url}</code>
      <span className="clipboard-smart-actions">
        <SmartCopyButton
          active={doneKey === 'url'}
          disabled={!canCopy}
          label={`${t('copy')} URL`}
          onClick={() => { void copyValue('url', request.url); }}
        />
        {showOpenUrl && onOpenUrl && <button
          type="button"
          className={`icon-button clipboard-smart-icon-button${openDone ? ' record-copied' : ''}`}
          aria-label={t('clipboardQrOpenLink')}
          onClick={() => { void run('open-url', () => onOpenUrl(request.url)); }}
        >
          {openDone ? <CircleCheck className="copy-success" aria-hidden="true" /> : <OpenExternalIcon />}
        </button>}
      </span>
    </div>

    {request.headers.length > 0 && <div className="clipboard-smart-divider clipboard-curl-headers">
      <button
        type="button"
        className="clipboard-curl-headers-toggle"
        aria-expanded={headersExpanded}
        onClick={() => setHeadersExpanded((prev) => !prev)}
      >
        {headersExpanded
          ? <ChevronDown className="clipboard-curl-chevron" aria-hidden="true" />
          : <ChevronRight className="clipboard-curl-chevron" aria-hidden="true" />}
        <span>{t('clipboardCurlHeaders')}</span>
        <span className="clipboard-curl-count">{request.headers.length}</span>
      </button>
      {headersExpanded && <div className="clipboard-smart-rows clipboard-curl-header-rows">
        {request.headers.map((header, index) => {
          const key = `header:${index}`;
          return <div className="clipboard-smart-row" key={`${index}:${header.name}`}>
            <span className="clipboard-smart-key">{header.name}</span>
            <code className="clipboard-smart-value">{header.value}</code>
            <SmartCopyButton
              active={doneKey === key}
              disabled={!canCopy}
              label={`${t('copy')} ${header.name}`}
              onClick={() => { void copyValue(key, header.value); }}
            />
          </div>;
        })}
      </div>}
    </div>}

    {request.body !== null && <div className="clipboard-smart-divider clipboard-smart-jwt-section clipboard-curl-body">
      <div className="clipboard-smart-jwt-section-head">
        <span className="clipboard-smart-jwt-section-label">{t('clipboardCurlBody')}</span>
        <SmartCopyButton
          active={doneKey === 'body'}
          disabled={!canCopy}
          label={`${t('copy')} ${t('clipboardCurlBody')}`}
          onClick={() => { void copyValue('body', request.body!); }}
        />
      </div>
      <pre className="clipboard-smart-code">{request.body}</pre>
    </div>}

    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});
