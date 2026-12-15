import { ChevronDown, ChevronRight } from 'lucide-react';
import { memo, useEffect, useMemo, useState } from 'react';
import type { Translate } from '../shared/i18n';
import { useActionDone } from '../shared/useActionDone';
import { formatCopyLabel, SmartCopyButton } from './SmartCardPrimitives';
import { truncatePreviewByParagraphBytes } from './previewText';
import type { ParsedCurlRequest } from './smartCurl';

export const CURL_HEADERS_COLLAPSE_THRESHOLD = 5;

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
  onCopy,
  t,
}: {
  request: ParsedCurlRequest;
  recordKey: string;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { doneKey, announcement, run } = useActionDone(recordKey);
  const collapsibleHeaders = request.headers.length > CURL_HEADERS_COLLAPSE_THRESHOLD;
  const [headersExpanded, setHeadersExpanded] = useState(false);

  useEffect(() => {
    setHeadersExpanded(false);
  }, [recordKey, collapsibleHeaders]);

  const showHeaders = !collapsibleHeaders || headersExpanded;

  const copyValue = (key: string, value: string) =>
    run(key, () => onCopy(value), { lockWhileDone: true, announcement: t('copiedToClipboard') });

  const tone = methodTone(request.method);
  const previewBody = useMemo(
    () => (request.body !== null ? truncatePreviewByParagraphBytes(request.body).text : null),
    [request.body],
  );

  return <div className="clipboard-smart-card clipboard-curl-preview" data-method={tone} data-tauri-drag-region="false">
    <div className="clipboard-curl-endpoint">
      <span className={`clipboard-smart-badge clipboard-curl-method clipboard-curl-method-${tone}`}>{request.method}</span>
      <code className="clipboard-smart-value clipboard-smart-value-wrap clipboard-curl-url">{request.url}</code>
      <SmartCopyButton
        active={doneKey === 'url'}
        disabled={!canCopy}
        label={formatCopyLabel(t, 'URL')}
        onClick={() => { void copyValue('url', request.url); }}
      />
    </div>

    {request.headers.length > 0 && <div className="clipboard-smart-divider clipboard-curl-headers">
      {collapsibleHeaders
        ? <button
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
        : <div className="clipboard-curl-headers-heading">
          <span className="clipboard-smart-jwt-section-label">{t('clipboardCurlHeaders')}</span>
          <span className="clipboard-curl-count">{request.headers.length}</span>
        </div>}
      {showHeaders && <div className="clipboard-smart-rows clipboard-curl-header-rows">
        {request.headers.map((header, index) => {
          const key = `header:${index}`;
          return <div className="clipboard-smart-row" key={`${index}:${header.name}`}>
            <span className="clipboard-smart-key">{header.name}</span>
            <code className="clipboard-smart-value">{header.value}</code>
            <SmartCopyButton
              active={doneKey === key}
              disabled={!canCopy}
              label={formatCopyLabel(t, header.name)}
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
          label={formatCopyLabel(t, t('clipboardCurlBody'))}
          onClick={() => { void copyValue('body', request.body!); }}
        />
      </div>
      <pre className="clipboard-smart-code">{previewBody}</pre>
    </div>}

    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});
