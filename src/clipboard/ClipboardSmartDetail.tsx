import { memo, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { Check, CircleCheck, ScanQrCode } from 'lucide-react';
import { swatchCheckColor, swatchTone } from './colorSwatch';
import type { MessageKey, Translate } from '../shared/i18n';
import { OpenExternalIcon } from '../shared/OpenExternalIcon';
import { FileIcon, type FileEntry } from './ClipboardMedia';
import { truncatePreviewByParagraphBytes } from './previewText';
import {
  formatCopyLabel,
  SmartCopyButton,
  SmartCopyRows,
  useCopiedKey,
  type CopyableRow,
} from './SmartCardPrimitives';
import { FilePathTextIcon } from './TextKindIcons';
import {
  computeNextCronRuns,
  describeCron,
  formatCronRunTime,
  formatCronRunTimeWithSeconds,
  formatLocalTimestamp,
  formatRelativeTime,
  isOpenableQrLink,
  type SmartColor,
  type SmartCron,
  type SmartDateTime,
  type SmartId,
  type SmartImageData,
  type SmartIp,
  type SmartIpScope,
  type SmartJwt,
  type SmartMath,
  type SmartNumber,
  type SmartTimestamp,
  type SmartUnit,
} from './smartDetail';

export {
  formatCopyLabel,
  SmartCopyButton,
  SmartCopyRows,
  useCopiedKey,
  type CopyableRow,
};

export const ClipboardColorCard = memo(function ClipboardColorCard({ color, canCopy, onCopy, t }: {
  color: SmartColor;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, `${color.hex}\0${color.rgb}\0${color.hsl}`);
  const rows: CopyableRow[] = [
    { key: 'hex', label: 'HEX', value: color.hex },
    { key: 'rgb', label: 'RGB', value: color.rgb },
    { key: 'hsl', label: 'HSL', value: color.hsl },
  ];
  return <div className="clipboard-smart-card clipboard-smart-color" data-tauri-drag-region="false">
    <div className="clipboard-smart-color-preview" data-alpha={color.hasAlpha || undefined} style={{ '--swatch-color': color.cssColor } as CSSProperties} aria-hidden="true" />
    <div className="clipboard-smart-rows">
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardTimestampCard = memo(function ClipboardTimestampCard({ timestamp, locale, canCopy, onCopy, t }: {
  timestamp: SmartTimestamp;
  locale: 'zh-CN' | 'en';
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, `${timestamp.epochMs}\0${timestamp.unit}`);
  const rows: CopyableRow[] = [
    { key: 'local', label: t('clipboardTimestampLocal'), value: timestamp.local },
    { key: 'iso', label: t('clipboardTimestampIso'), value: timestamp.iso },
  ];
  const relative = formatRelativeTime(timestamp.epochMs, locale);
  return <div className="clipboard-smart-card" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
      <div className="clipboard-smart-row">
        <span className="clipboard-smart-key">{t('clipboardTimestampRelative')}</span>
        <span className="clipboard-smart-value clipboard-smart-value-plain">{relative}</span>
      </div>
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardDateTimeCard = memo(function ClipboardDateTimeCard({ dateTime, locale, canCopy, onCopy, t }: {
  dateTime: SmartDateTime;
  locale: 'zh-CN' | 'en';
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, `${dateTime.epochMs}\0${dateTime.local}\0${dateTime.iso}`);
  const rows: CopyableRow[] = [];
  if (dateTime.showLocal) rows.push({ key: 'local', label: t('clipboardTimestampLocal'), value: dateTime.local });
  if (dateTime.showIso) rows.push({ key: 'iso', label: t('clipboardTimestampIso'), value: dateTime.iso });
  rows.push({ key: 'unix-s', label: t('clipboardUnixSeconds'), value: dateTime.unixSeconds });
  rows.push({ key: 'unix-ms', label: t('clipboardUnixMilliseconds'), value: dateTime.unixMilliseconds });
  const relative = formatRelativeTime(dateTime.epochMs, locale);
  return <div className="clipboard-smart-card" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
      <div className="clipboard-smart-row">
        <span className="clipboard-smart-key">{t('clipboardTimestampRelative')}</span>
        <span className="clipboard-smart-value clipboard-smart-value-plain">{relative}</span>
      </div>
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

const FILE_LIST_CHUNK_THRESHOLD = 80;
const FILE_LIST_CHUNK_SIZE = 40;

export const ClipboardFilesCard = memo(function ClipboardFilesCard({ entries, totalCount, loadingMore = false, loadMoreError = false, onLoadMore, canCopy, onCopy, onOpenFile, openLabel, resetKey, t }: {
  entries: ReadonlyArray<FileEntry>;
  totalCount?: number;
  loadingMore?: boolean;
  loadMoreError?: boolean;
  onLoadMore?: () => void;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  onOpenFile?: (index: number) => boolean | void | Promise<boolean | void>;
  openLabel?: string;
  resetKey?: string;
  t: Translate;
}) {
  const { copied, announcement, copyValue, runAction } = useCopiedKey(t, resetKey);
  if (entries.length === 0) return null;
  const resolvedTotal = Math.max(entries.length, totalCount ?? entries.length);
  const hasMore = entries.length < resolvedTotal;

  const renderItem = (entry: FileEntry, index: number) => {
    const key = `file-${index}`;
    const openKey = `open-${index}`;
    const openDone = copied === openKey;
    return <div className="clipboard-smart-card clipboard-smart-files clipboard-smart-file-item" key={`${index}:${entry.path}`}>
      <div className="clipboard-smart-row clipboard-smart-row-wrap clipboard-smart-file-head">
        <span className="clipboard-file" data-missing={!entry.exists}>
          <FileIcon entry={entry} />
          <span className="clipboard-file-name">{entry.name}</span>
        </span>
        {onOpenFile && <button
          type="button"
          className={`icon-button clipboard-smart-icon-button${openDone ? ' record-copied' : ''}`}
          data-action="open-file"
          aria-label={`${openLabel}: ${entry.name}`}
          disabled={!entry.exists}
          onClick={() => { void runAction(openKey, () => onOpenFile(index)); }}
        >
          {openDone ? <CircleCheck className="copy-success" aria-hidden="true" /> : <OpenExternalIcon />}
        </button>}
      </div>
      <div className="clipboard-smart-row clipboard-smart-row-wrap clipboard-smart-divider clipboard-smart-file-path" data-missing={!entry.exists || undefined}>
        <FilePathTextIcon className="clipboard-smart-file-path-icon" data-icon="file-path" />
        <code className={`clipboard-smart-value clipboard-smart-value-wrap${entry.exists ? '' : ' clipboard-smart-value-missing'}`}>{entry.path}</code>
        <SmartCopyButton
          active={copied === key}
          disabled={!canCopy}
          label={t('copyFilePathAria').replace('{name}', entry.name)}
          onClick={() => { void copyValue(key, entry.path, onCopy); }}
        />
      </div>
    </div>;
  };

  let body: ReactNode;
  if (entries.length <= FILE_LIST_CHUNK_THRESHOLD) {
    body = entries.map(renderItem);
  } else {
    const chunks: ReactNode[] = [];
    for (let start = 0; start < entries.length; start += FILE_LIST_CHUNK_SIZE) {
      const end = Math.min(entries.length, start + FILE_LIST_CHUNK_SIZE);
      const slice = entries.slice(start, end);
      const items = slice.map((entry, offset) => renderItem(entry, start + offset));
      if (start === 0) {
        chunks.push(<div className="clipboard-smart-files-group" key={`chunk-${start}`}>{items}</div>);
      } else {
        chunks.push(
          <div
            className="clipboard-smart-files-group clipboard-smart-files-chunk"
            key={`chunk-${start}`}
            style={{ '--chunk-items': slice.length } as CSSProperties}
          >
            {items}
          </div>,
        );
      }
    }
    body = chunks;
  }

  return <div className="clipboard-smart-files-list" data-tauri-drag-region="false">
    {body}
    {hasMore && onLoadMore && <div className="clipboard-smart-files-more">
      <button
        type="button"
        className="clipboard-smart-files-more-button"
        data-action="load-more-files"
        disabled={loadingMore}
        aria-busy={loadingMore || undefined}
        onClick={onLoadMore}
      >
        {loadMoreError
          ? t('retry')
          : `${t('loadMore')} (${entries.length.toLocaleString('en')} / ${resolvedTotal.toLocaleString('en')})`}
      </button>
    </div>}
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardUrlCard = memo(function ClipboardUrlCard({ source = null, sourceText = null, title = null, finalUrl = null, recordKey, canCopy, onCopy, t }: {
  source?: ReactNode;
  sourceText?: string | null;
  title?: string | null;
  finalUrl?: string | null;
  recordKey?: string;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const cleanTitle = title?.trim() || null;
  const cleanFinalUrl = finalUrl?.trim() || null;
  const copyableSource = sourceText || null;
  const { copied, announcement, copyValue } = useCopiedKey(
    t,
    recordKey ?? `${copyableSource ?? ''}\0${cleanFinalUrl ?? ''}\0${cleanTitle ?? ''}`,
  );
  const displayFinalUrl = cleanFinalUrl && cleanFinalUrl !== copyableSource?.trim() ? cleanFinalUrl : null;
  const hasSource = source !== null && source !== undefined && source !== false;
  const hasUrlRows = hasSource || displayFinalUrl !== null;
  const hasTitleRow = cleanTitle !== null;
  if (!hasUrlRows && !hasTitleRow) return null;
  return <div className="clipboard-smart-card clipboard-smart-url" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      {hasSource && <div className="clipboard-smart-row" data-meta="source">
        <span className="clipboard-smart-key">{t('clipboardUrlLink')}</span>
        <div className="clipboard-smart-value clipboard-smart-url-source">{source}</div>
        {copyableSource !== null && <SmartCopyButton
          active={copied === 'source'}
          disabled={!canCopy}
          label={formatCopyLabel(t, t('clipboardUrlLink'))}
          onClick={() => { void copyValue('source', copyableSource, onCopy); }}
        />}
      </div>}
      {displayFinalUrl !== null && <div className="clipboard-smart-row" data-meta="final-url">
        <span className="clipboard-smart-key">{t('clipboardUrlTarget')}</span>
        <code className="clipboard-smart-value">{displayFinalUrl}</code>
        <SmartCopyButton active={copied === 'final-url'} disabled={!canCopy} label={formatCopyLabel(t, t('clipboardUrlTarget'))}
          onClick={() => { void copyValue('final-url', displayFinalUrl, onCopy); }} />
      </div>}
      {hasTitleRow && <div className={`clipboard-smart-section${hasUrlRows ? ' clipboard-smart-divider' : ''}`}>
        <div className="clipboard-smart-row" data-meta="title">
          <span className="clipboard-smart-key">{t('clipboardDetailTitle')}</span>
          <span className="clipboard-smart-value clipboard-smart-value-plain">{cleanTitle}</span>
          <SmartCopyButton active={copied === 'title'} disabled={!canCopy} label={formatCopyLabel(t, t('clipboardDetailTitle'))}
            onClick={() => { void copyValue('title', cleanTitle, onCopy); }} />
        </div>
      </div>}
    </div>
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardJwtCard = memo(function ClipboardJwtCard({ jwt, canCopy, onCopy, t }: {
  jwt: SmartJwt;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, `${jwt.headerPretty}\0${jwt.payloadPretty}`);
  const now = Date.now();
  let status: 'expired' | 'pending' | 'valid' | null = null;
  if (jwt.expiresAtMs !== null && jwt.expiresAtMs <= now) {
    status = 'expired';
  } else if (jwt.notBeforeMs !== null && jwt.notBeforeMs > now) {
    status = 'pending';
  } else if (jwt.expiresAtMs !== null) {
    status = 'valid';
  }
  const statusRowKey = status === 'pending' ? 'nbf' : status ? 'exp' : null;
  const statusLabel = status === 'expired'
    ? t('clipboardJwtExpired')
    : status === 'pending'
      ? t('clipboardJwtNotActive')
      : t('clipboardJwtValid');
  const metaRows: Array<{ key: string; label: string; value: string }> = [];
  if (jwt.algorithm) metaRows.push({ key: 'alg', label: 'ALG', value: jwt.algorithm });
  if (jwt.expiresAtMs !== null) {
    metaRows.push({
      key: 'exp',
      label: 'EXP',
      value: formatLocalTimestamp(new Date(jwt.expiresAtMs)),
    });
  }
  if (jwt.issuedAtMs !== null) metaRows.push({ key: 'iat', label: 'IAT', value: formatLocalTimestamp(new Date(jwt.issuedAtMs)) });
  if (jwt.notBeforeMs !== null) metaRows.push({ key: 'nbf', label: 'NBF', value: formatLocalTimestamp(new Date(jwt.notBeforeMs)) });
  const sections = useMemo(() => [
    { key: 'header', label: t('clipboardJwtHeader'), code: jwt.headerPretty, preview: truncatePreviewByParagraphBytes(jwt.headerPretty).text },
    { key: 'payload', label: t('clipboardJwtPayload'), code: jwt.payloadPretty, preview: truncatePreviewByParagraphBytes(jwt.payloadPretty).text },
  ] as const, [jwt.headerPretty, jwt.payloadPretty, t]);

  return <div className="clipboard-smart-card clipboard-smart-jwt" data-tauri-drag-region="false">
    {metaRows.length > 0 && <div className="clipboard-smart-rows">
      {metaRows.map((row) => <div className="clipboard-smart-row" key={row.key} data-jwt-meta={row.key}>
        <span className="clipboard-smart-key">{row.label}</span>
        <div className="clipboard-smart-jwt-value">
          <code className="clipboard-smart-value">{row.value}</code>
          {status && row.key === statusRowKey && <span className={`clipboard-smart-badge clipboard-smart-badge-${status}`}>
            {statusLabel}
          </span>}
        </div>
        <SmartCopyButton
          active={copied === row.key}
          disabled={!canCopy}
          label={formatCopyLabel(t, row.label)}
          onClick={() => { void copyValue(row.key, row.value, onCopy); }}
        />
      </div>)}
    </div>}
    {sections.map((section) => (
      <div className="clipboard-smart-jwt-section" key={section.key} data-jwt-section={section.key}>
        <div className="clipboard-smart-jwt-section-head">
          <span className="clipboard-smart-jwt-section-label">{section.label}</span>
          <SmartCopyButton
            active={copied === section.key}
            disabled={!canCopy}
            label={formatCopyLabel(t, section.label)}
            onClick={() => { void copyValue(section.key, section.code, onCopy); }}
          />
        </div>
        <pre className="clipboard-smart-code">{section.preview}</pre>
      </div>
    ))}
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

const MAX_SMART_IMAGE_PIXELS = 64_000_000;

export const ClipboardImageDataPreview = memo(function ClipboardImageDataPreview({
  imageData,
  src,
  canEnlarge = false,
  onEnlarge,
  onImageReady,
  onLoadStateChange,
  t,
}: {
  imageData: SmartImageData;
  src: string;
  canEnlarge?: boolean;
  onEnlarge?: (img: HTMLImageElement | null) => Promise<boolean>;
  onImageReady?: (img: HTMLImageElement | null) => void;
  onLoadStateChange?: (state: 'loading' | 'ready' | 'error') => void;
  t: Translate;
}) {
  const [failed, setFailed] = useState(false);
  const imgRef = useRef<HTMLImageElement>(null);
  useEffect(() => {
    setFailed(false);
    const img = imgRef.current;
    if (img && img.complete && img.naturalWidth > 0) {
      if (img.naturalWidth * img.naturalHeight > MAX_SMART_IMAGE_PIXELS) {
        img.removeAttribute('src');
        setFailed(true);
        onImageReady?.(null);
        onLoadStateChange?.('error');
      } else {
        onImageReady?.(img);
        onLoadStateChange?.('ready');
      }
    } else {
      onImageReady?.(null);
      onLoadStateChange?.('loading');
    }
    return () => {
      img?.removeAttribute('src');
      onImageReady?.(null);
    };
  }, [src]);
  const enlargeable = !failed && canEnlarge && Boolean(onEnlarge);
  const imgEl = <img
    ref={imgRef}
    className="clipboard-smart-image-img"
    src={src}
    alt={`${imageData.format} ${t('clipboardImagePreview')}`}
    onLoad={() => {
      const img = imgRef.current;
      if (img && img.naturalWidth * img.naturalHeight > MAX_SMART_IMAGE_PIXELS) {
        img.removeAttribute('src');
        setFailed(true);
        onImageReady?.(null);
        onLoadStateChange?.('error');
        return;
      }
      onImageReady?.(img);
      onLoadStateChange?.('ready');
    }}
    onError={() => {
      imgRef.current?.removeAttribute('src');
      setFailed(true);
      onImageReady?.(null);
      onLoadStateChange?.('error');
    }}
  />;
  return <div className="clipboard-smart-card clipboard-smart-image-card" data-tauri-drag-region="false">
    {failed
      ? <div className="clipboard-smart-image-error">{t('clipboardImagePreviewError')}</div>
      : enlargeable
        ? <button
          type="button"
          className="clipboard-smart-image-stage clipboard-smart-image-trigger"
          aria-label={t('clipboardImageEnlarge')}
          onClick={() => { void onEnlarge!(imgRef.current); }}>
          {imgEl}
        </button>
        : <div className="clipboard-smart-image-stage">{imgEl}</div>}
  </div>;
});

export const ClipboardCronCard = memo(function ClipboardCronCard({ cron, locale, canCopy, onCopy, t }: {
  cron: SmartCron;
  locale: 'zh-CN' | 'en';
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const summary = useMemo(() => describeCron(cron, locale), [cron, locale]);
  const runs = useMemo(() => computeNextCronRuns(cron, Date.now(), 3), [cron]);
  const { copied, announcement, copyValue } = useCopiedKey(t, `${cron.expression}\0${summary}\0${runs[0]?.getTime() ?? ''}`);
  const includeSeconds = cron.second !== null;
  const scheduleLabel = t('clipboardCronSchedule');
  return <div className="clipboard-smart-card clipboard-smart-cron" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <div className="clipboard-smart-row">
        <span className="clipboard-smart-key">{scheduleLabel}</span>
        <span className="clipboard-smart-value clipboard-smart-value-plain">{summary}</span>
        <SmartCopyButton
          active={copied === 'schedule'}
          disabled={!canCopy}
          label={formatCopyLabel(t, scheduleLabel)}
          onClick={() => { void copyValue('schedule', summary, onCopy); }}
        />
      </div>
      {runs.length > 0 && <div className="clipboard-smart-section clipboard-smart-divider">
        {runs.map((run, index) => {
          const key = `run-${index}`;
          const label = t('clipboardCronNextRun').replace('{index}', String(index + 1));
          const formatted = includeSeconds ? formatCronRunTimeWithSeconds(run) : formatCronRunTime(run);
          return <div className="clipboard-smart-row" key={key}>
            <span className="clipboard-smart-key">{label}</span>
            <code className="clipboard-smart-value">{formatted}</code>
            <SmartCopyButton
              active={copied === key}
              disabled={!canCopy}
              label={formatCopyLabel(t, label)}
              onClick={() => { void copyValue(key, formatted, onCopy); }}
            />
          </div>;
        })}
      </div>}
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardMathCard = memo(function ClipboardMathCard({ math, canCopy, onCopy, t }: {
  math: SmartMath;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, `${math.result}\0${math.formatted ?? ''}`);
  const rows: CopyableRow[] = [
    { key: 'result', label: t('clipboardMathResult'), value: math.result },
  ];
  if (math.formatted !== null) {
    rows.push({ key: 'formatted', label: t('clipboardMathFormatted'), value: math.formatted });
  }
  return <div className="clipboard-smart-card clipboard-smart-math" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardUnitCard = memo(function ClipboardUnitCard({ unit, canCopy, onCopy, t }: {
  unit: SmartUnit;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const resetKey = unit.rows.map((row) => `${row.key}:${row.value}`).join('\0');
  const { copied, announcement, copyValue } = useCopiedKey(t, resetKey);
  const rows: CopyableRow[] = unit.rows.map((row) => ({
    key: row.key,
    label: t(row.labelKey),
    value: row.value,
  }));
  return <div className="clipboard-smart-card clipboard-smart-unit" data-unit-category={unit.category} data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardNumberCard = memo(function ClipboardNumberCard({ number, canCopy, onCopy, t }: {
  number: SmartNumber;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, `${number.dec}\0${number.permissions ?? ''}`);
  const baseRows: CopyableRow[] = [
    { key: 'dec', label: 'DEC', value: number.dec },
    { key: 'hex', label: 'HEX', value: number.hex },
    { key: 'bin', label: 'BIN', value: number.bin },
    { key: 'oct', label: 'OCT', value: number.oct },
  ];
  const permRow = number.permissions !== null
    ? { key: 'perm', label: t('clipboardNumberPermissions'), value: number.permissions }
    : null;
  const rows = permRow
    ? (number.preferPermissionsFirst ? [permRow, ...baseRows] : [...baseRows, permRow])
    : baseRows;
  return <div className="clipboard-smart-card clipboard-smart-number" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardIdCard = memo(function ClipboardIdCard({ idInfo, locale, canCopy, onCopy, t }: {
  idInfo: SmartId;
  locale: 'zh-CN' | 'en';
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(
    t,
    `${idInfo.format}\0${idInfo.typeLabel}\0${idInfo.epochMs ?? ''}\0${idInfo.compact ?? ''}\0${idInfo.uuidEquivalent ?? ''}\0${idInfo.hex ?? ''}`,
  );
  const copyRows: CopyableRow[] = [];
  if (idInfo.epochMs !== null && idInfo.iso !== null) {
    copyRows.push({
      key: 'local',
      label: t('clipboardTimestampLocal'),
      value: formatLocalTimestamp(new Date(idInfo.epochMs)),
    });
    copyRows.push({
      key: 'iso',
      label: t('clipboardTimestampIso'),
      value: idInfo.iso,
    });
    if (idInfo.timestampUnit === 'seconds') {
      copyRows.push({
        key: 'unix-s',
        label: t('clipboardUnixSeconds'),
        value: String(Math.floor(idInfo.epochMs / 1000)),
      });
    } else {
      copyRows.push({
        key: 'unix-ms',
        label: t('clipboardUnixMilliseconds'),
        value: String(idInfo.epochMs),
      });
    }
  }
  const relative = idInfo.epochMs !== null ? formatRelativeTime(idInfo.epochMs, locale) : null;
  const extraRows: CopyableRow[] = [];
  if (idInfo.compact !== null) {
    extraRows.push({ key: 'compact', label: t('clipboardIdCompact'), value: idInfo.compact });
  }
  if (idInfo.uuidEquivalent !== null) {
    extraRows.push({ key: 'uuid', label: t('clipboardIdUuid'), value: idInfo.uuidEquivalent });
  }
  if (idInfo.hex !== null) {
    extraRows.push({ key: 'hex', label: t('clipboardIdHex'), value: idInfo.hex });
  }

  return <div className="clipboard-smart-card clipboard-smart-id" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <div className="clipboard-smart-row">
        <span className="clipboard-smart-key">{t('clipboardIdType')}</span>
        <span className="clipboard-smart-value clipboard-smart-value-plain">{idInfo.typeLabel}</span>
      </div>
      <SmartCopyRows rows={copyRows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
      {relative !== null && <div className="clipboard-smart-row">
        <span className="clipboard-smart-key">{t('clipboardTimestampRelative')}</span>
        <span className="clipboard-smart-value clipboard-smart-value-plain">{relative}</span>
      </div>}
      {extraRows.length > 0 && <div className={copyRows.length > 0 ? 'clipboard-smart-section clipboard-smart-divider' : 'clipboard-smart-section'}>
        <SmartCopyRows rows={extraRows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
      </div>}
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

const IP_SCOPE_LABELS: Record<SmartIpScope, MessageKey> = {
  private: 'clipboardIpScopePrivate',
  public: 'clipboardIpScopePublic',
  loopback: 'clipboardIpScopeLoopback',
  linkLocal: 'clipboardIpScopeLinkLocal',
  uniqueLocal: 'clipboardIpScopeUniqueLocal',
  cgnat: 'clipboardIpScopeCgnat',
  multicast: 'clipboardIpScopeMulticast',
  broadcast: 'clipboardIpScopeBroadcast',
  unspecified: 'clipboardIpScopeUnspecified',
  documentation: 'clipboardIpScopeDocumentation',
  reserved: 'clipboardIpScopeReserved',
};

export const ClipboardIpCard = memo(function ClipboardIpCard({ ipInfo, canCopy, onCopy, t }: {
  ipInfo: SmartIp;
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(
    t,
    `${ipInfo.version}\0${ipInfo.ip}\0${ipInfo.prefix ?? ''}\0${ipInfo.scope}`,
  );
  const rows: CopyableRow[] = [];
  if (ipInfo.prefix !== null) {
    if (ipInfo.network !== null) rows.push({ key: 'network', label: t('clipboardIpNetwork'), value: ipInfo.network });
    if (ipInfo.netmask !== null) rows.push({ key: 'netmask', label: t('clipboardIpNetmask'), value: ipInfo.netmask });
    if (ipInfo.broadcast !== null) rows.push({ key: 'broadcast', label: t('clipboardIpBroadcast'), value: ipInfo.broadcast });
    if (ipInfo.hostRange !== null) rows.push({ key: 'range', label: t('clipboardIpHostRange'), value: ipInfo.hostRange });
    if (ipInfo.usableHosts !== null) rows.push({ key: 'hosts', label: t('clipboardIpUsableHosts'), value: ipInfo.usableHosts });
  } else if (ipInfo.version === 4) {
    if (ipInfo.integer !== null) rows.push({ key: 'integer', label: t('clipboardIpInteger'), value: ipInfo.integer });
    if (ipInfo.mappedIpv6 !== null) rows.push({ key: 'mapped-v6', label: t('clipboardIpMappedIpv6'), value: ipInfo.mappedIpv6 });
  } else {
    rows.push({ key: 'compressed', label: t('clipboardIpCompressed'), value: ipInfo.ip });
    if (ipInfo.expanded !== null) rows.push({ key: 'expanded', label: t('clipboardIpExpanded'), value: ipInfo.expanded });
    if (ipInfo.mappedIpv4 !== null) rows.push({ key: 'mapped-v4', label: t('clipboardIpMappedIpv4'), value: ipInfo.mappedIpv4 });
  }

  return <div className="clipboard-smart-card clipboard-smart-ip" data-tauri-drag-region="false">
    <div className="clipboard-smart-rows">
      <div className="clipboard-smart-row">
        <span className="clipboard-smart-key">{t('clipboardIpScope')}</span>
        <span className="clipboard-smart-value clipboard-smart-value-plain">{t(IP_SCOPE_LABELS[ipInfo.scope])}</span>
      </div>
      <SmartCopyRows rows={rows} copied={copied} canCopy={canCopy} onCopy={onCopy} copyValue={copyValue} t={t} />
    </div>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

const PALETTE_PLACEHOLDER_SLOTS = [0, 1, 2, 3, 4] as const;

export const ClipboardImagePalette = memo(function ClipboardImagePalette({ colors, canCopy, onCopy, reserveSlot = false, resetKey, t }: {
  colors: string[];
  canCopy: boolean;
  onCopy: (text: string) => Promise<boolean>;
  reserveSlot?: boolean;
  resetKey?: string;
  t: Translate;
}) {
  const { copied, announcement, copyValue } = useCopiedKey(t, resetKey);
  if (!colors.length) {
    if (!reserveSlot) return null;
    return <div className="clipboard-smart-card clipboard-smart-palette" data-placeholder="true" aria-hidden="true" data-tauri-drag-region="false">
      <div className="clipboard-palette-grid">
        {PALETTE_PLACEHOLDER_SLOTS.map((slot) => <div key={slot} className="clipboard-palette-swatch clipboard-palette-swatch-placeholder">
          <span className="clipboard-palette-chip" />
          <span className="clipboard-palette-hex" />
        </div>)}
      </div>
    </div>;
  }
  return <div className="clipboard-smart-card clipboard-smart-palette" role="group" aria-label={t('clipboardImagePalette')} data-tauri-drag-region="false">
    <div className="clipboard-palette-grid">
      {colors.map((hex) => {
        const active = copied === hex;
        return <button
          key={hex}
          type="button"
          className={`clipboard-palette-swatch${active ? ' record-copied' : ''}`}
          disabled={!canCopy}
          aria-label={formatCopyLabel(t, hex)}
          onClick={() => { void copyValue(hex, hex, onCopy); }}
        >
          <span
            className="clipboard-palette-chip"
            data-swatch-tone={swatchTone(hex)}
            style={{ '--swatch-color': hex, '--swatch-check': swatchCheckColor(hex) } as CSSProperties}
            aria-hidden="true"
          >
            {active && <Check className="clipboard-palette-check copy-success" aria-hidden="true" />}
          </span>
          <code className="clipboard-palette-hex">{hex}</code>
        </button>;
      })}
    </div>
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});

export const ClipboardImageQrBar = memo(function ClipboardImageQrBar({ codes, canCopy, canOpen, onCopy, onOpenUrl, resetKey, t }: {
  codes: string[];
  canCopy: boolean;
  canOpen: boolean;
  onCopy: (text: string) => Promise<boolean>;
  onOpenUrl: (url: string) => Promise<boolean | void>;
  resetKey?: string;
  t: Translate;
}) {
  const { copied, announcement, copyValue, runAction } = useCopiedKey(t, resetKey);
  if (!codes.length) return null;
  return <div className="clipboard-smart-card clipboard-smart-qr-list" data-tauri-drag-region="false">
    {codes.map((code, index) => {
      const isLink = isOpenableQrLink(code);
      const canOpenLink = canOpen && isLink;
      const key = `qr-${index}`;
      const openKey = `qr-open-${index}`;
      const openDone = copied === openKey;
      return <div className="clipboard-smart-row clipboard-smart-row-wrap" key={`${index}:${code}`}>
        <ScanQrCode className="clipboard-smart-icon" aria-hidden="true" />
        <code className="clipboard-smart-value clipboard-smart-value-wrap">{code}</code>
        <span className="clipboard-smart-actions">
          <SmartCopyButton active={copied === key} disabled={!canCopy} label={formatCopyLabel(t, t('clipboardQrDetected'))}
            onClick={() => { void copyValue(key, code.trim(), onCopy); }} />
          {canOpenLink && <button type="button" className={`icon-button clipboard-smart-icon-button${openDone ? ' record-copied' : ''}`}
            aria-label={t('clipboardQrOpenLink')}
            onClick={() => { void runAction(openKey, () => onOpenUrl(code.trim())); }}>
            {openDone ? <CircleCheck className="copy-success" aria-hidden="true" /> : <OpenExternalIcon />}
          </button>}
        </span>
      </div>;
    })}
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
  </div>;
});
