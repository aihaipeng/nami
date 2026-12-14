import { memo, useEffect, useMemo, useState, type ReactNode } from 'react';
import type { Translate } from '../shared/i18n';
import { ClipboardMedia, FilesPreviewContent, FilesPreviewIconSlot, isAllMissingFiles, useFilesPreview } from './ClipboardMedia';
import {
  ClipboardRowTypeIcon,
  renderMiddleTruncatedTitle,
  resolveListTextDisplay,
} from './ClipboardTextPreview';
import { formatListTitle, hasAtLeastUnicodeScalars } from './previewText';
import { TEXT_SUMMARY_MAX_CHARS } from './openTarget';
import type { ClipboardRecord } from './useClipboard';

export const NOTE_REVEAL_DELAY_MS = 80;
export const NOTE_COLLAPSE_MS = 160;
const NOTE_EXPAND_MS = 190;

function prefersReducedMotion(): boolean {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function formatNoteTextPreview(text: string): string {
  let count = 0;
  let i = 0;
  while (i < text.length && count < TEXT_SUMMARY_MAX_CHARS) {
    const code = text.charCodeAt(i);
    const step = code >= 0xd800 && code <= 0xdbff
      && i + 1 < text.length
      && text.charCodeAt(i + 1) >= 0xdc00
      && text.charCodeAt(i + 1) <= 0xdfff
      ? 2
      : 1;
    i += step;
    count += 1;
  }
  if (count < TEXT_SUMMARY_MAX_CHARS) return text;
  const slice = i < text.length ? text.slice(0, i) : text;
  return slice.endsWith('…') ? slice : `${slice}…`;
}

export const ClipboardNotePreview = memo(function ClipboardNotePreview({
  record,
  revealed,
  native,
  active = true,
  mediaActive = active,
  linkPreviewEnabled = true,
  imageFilePreviewEnabled = true,
  imageHeight,
  media,
  t,
}: {
  record: ClipboardRecord;
  revealed: boolean;
  native: boolean;
  active?: boolean;
  mediaActive?: boolean;
  linkPreviewEnabled?: boolean;
  imageFilePreviewEnabled?: boolean;
  imageHeight?: number;
  media?: ReactNode;
  t?: Translate;
}) {
  const summaryDisplay = useMemo(
    () => (record.kind === 'text'
      ? resolveListTextDisplay(record.text, record.textSubtype, hasAtLeastUnicodeScalars(record.text, TEXT_SUMMARY_MAX_CHARS))
      : null),
    [record.kind, record.text, record.textSubtype],
  );
  const effectiveKind = record.kind === 'text'
    ? (record.textSubtype ?? (summaryDisplay?.match.kind !== 'plain' ? summaryDisplay?.match.kind : undefined))
    : undefined;
  const useSharedFiles = record.kind === 'files' && !media;
  const filesPreview = useFilesPreview(record, native, mediaActive, useSharedFiles, imageFilePreviewEnabled);
  const [prevRevealed, setPrevRevealed] = useState(revealed);
  const [closing, setClosing] = useState(false);
  const [trayOpen, setTrayOpen] = useState(revealed);
  const [animating, setAnimating] = useState(false);

  if (revealed !== prevRevealed) {
    setPrevRevealed(revealed);
    const reduced = prefersReducedMotion();
    if (revealed) {
      setClosing(false);
      if (reduced) {
        setTrayOpen(true);
        setAnimating(false);
      } else {
        setTrayOpen(false);
        setAnimating(true);
      }
    } else if (reduced || !trayOpen) {
      setClosing(false);
      setTrayOpen(false);
      setAnimating(false);
    } else {
      setClosing(true);
      setTrayOpen(false);
      setAnimating(true);
    }
  }

  useEffect(() => {
    if (!revealed || trayOpen) return;
    if (typeof requestAnimationFrame === 'function') {
      const frame = requestAnimationFrame(() => setTrayOpen(true));
      return () => cancelAnimationFrame(frame);
    }
    setTrayOpen(true);
  }, [revealed, trayOpen]);

  useEffect(() => {
    if (!revealed || !animating) return;
    const timer = window.setTimeout(() => setAnimating(false), NOTE_EXPAND_MS);
    return () => window.clearTimeout(timer);
  }, [revealed, animating]);

  useEffect(() => {
    if (revealed || !closing) return;
    const timer = window.setTimeout(() => {
      setClosing(false);
      setAnimating(false);
    }, NOTE_COLLAPSE_MS);
    return () => window.clearTimeout(timer);
  }, [revealed, closing]);

  const showTray = revealed || closing;
  const allFilesMissing = useSharedFiles
    && filesPreview.preview !== null
    && filesPreview.preview.entries.length > 0
    && isAllMissingFiles(filesPreview.preview.entries, filesPreview.preview.totalCount);
  const resolvedMedia = showTray && record.kind !== 'text'
    ? (media ?? (useSharedFiles
      ? <span className="clipboard-media">
        <FilesPreviewContent
          recordId={record.id}
          preview={filesPreview.preview}
          failed={filesPreview.failed}
          native={native}
          active={mediaActive}
          visible={filesPreview.visible}
          thumbFailed={filesPreview.thumbFailed}
          onThumbError={filesPreview.markThumbFailed}
          hideIcon
          imageFilePreviewEnabled={imageFilePreviewEnabled}
          t={t}
        />
      </span>
      : <ClipboardMedia record={record} native={native} active={mediaActive} maxDisplayHeight={imageHeight} imageFilePreviewEnabled={imageFilePreviewEnabled} t={t} />))
    : null;

  return <span
    ref={useSharedFiles ? filesPreview.element : undefined}
    className="clipboard-record-body"
    data-expanded={revealed}
    data-note-animating={animating ? 'true' : undefined}
  >
    <span className="clipboard-record-title">
      <span className="clipboard-row-entry clipboard-note-header" data-missing={allFilesMissing || undefined}>
        {useSharedFiles
          ? <FilesPreviewIconSlot
            recordId={record.id}
            preview={filesPreview.preview}
            native={native}
            active={mediaActive}
            visible={filesPreview.visible}
            thumbFailed={filesPreview.thumbFailed}
            onThumbError={filesPreview.markThumbFailed}
            imageFilePreviewEnabled={imageFilePreviewEnabled}
            fallback={<ClipboardRowTypeIcon kind="files" />}
          />
          : <ClipboardRowTypeIcon
            kind={record.kind}
            match={summaryDisplay?.match}
            textSubtype={record.textSubtype}
            linkHost={summaryDisplay?.linkParts?.canonicalHost}
            linkHttpPreviewable={summaryDisplay?.linkParts?.httpPreviewable}
            native={native}
            active={active}
            linkPreviewEnabled={linkPreviewEnabled}
          />}
        <span className="clipboard-row-entry-text clipboard-note-title-text">{renderMiddleTruncatedTitle(formatListTitle(record.title ?? ''))}</span>
      </span>
    </span>
    {showTray && <span
      className="clipboard-record-tray"
      data-open={trayOpen}
      onTransitionEnd={(event) => {
        if (event.target !== event.currentTarget || event.propertyName !== 'grid-template-rows') return;
        if (revealed) {
          setAnimating(false);
        } else {
          setClosing(false);
          setAnimating(false);
        }
      }}
    >
      <span className="clipboard-record-content">
        <span className="clipboard-record-content-inner">
          {record.kind !== 'text'
            ? resolvedMedia
            : <span className="history-preview history-text-preview clipboard-note-text" data-content-kind={effectiveKind}>
              {formatNoteTextPreview(record.text)}
            </span>}
        </span>
      </span>
    </span>}
  </span>;
});
