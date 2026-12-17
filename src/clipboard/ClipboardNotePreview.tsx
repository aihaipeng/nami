import { memo, useMemo } from 'react';
import type { Translate } from '../shared/i18n';
import { FilesPreviewContent, FilesPreviewIconSlot, isAllAccessDeniedFiles, isAllMissingFiles, useFilesPreview } from './ClipboardMedia';
import {
  ClipboardRowTypeIcon,
  renderListTextContent,
  renderMiddleTruncatedTitle,
  resolveListTextDisplay,
} from './ClipboardTextPreview';
import { formatListTitle, hasAtLeastUnicodeScalars } from './previewText';
import type { LocalPathPlatform } from './contentRecognition';
import { TEXT_SUMMARY_MAX_CHARS } from './openTarget';
import type { ClipboardRecord } from './useClipboard';

export const ClipboardNotePreview = memo(function ClipboardNotePreview({
  record,
  revealed,
  native,
  active = true,
  mediaActive = active,
  linkPreviewEnabled = true,
  imageFilePreviewEnabled = true,
  platform,
  t,
}: {
  record: ClipboardRecord;
  revealed: boolean;
  native: boolean;
  active?: boolean;
  mediaActive?: boolean;
  linkPreviewEnabled?: boolean;
  imageFilePreviewEnabled?: boolean;
  platform?: LocalPathPlatform;
  t?: Translate;
}) {
  const summaryDisplay = useMemo(
    () => (record.kind === 'text'
      ? resolveListTextDisplay(record.text, record.textSubtype, hasAtLeastUnicodeScalars(record.text, TEXT_SUMMARY_MAX_CHARS), platform)
      : null),
    [record.kind, record.text, record.textSubtype, platform],
  );
  const effectiveKind = record.kind === 'text'
    ? (record.textSubtype ?? (summaryDisplay?.match.kind !== 'plain' ? summaryDisplay?.match.kind : undefined))
    : undefined;
  const useSharedFiles = record.kind === 'files';
  const filesPreview = useFilesPreview(record, native, mediaActive, useSharedFiles, imageFilePreviewEnabled);
  const isRevealed = revealed && record.kind !== 'image';
  const allFilesMissing = useSharedFiles
    && filesPreview.preview !== null
    && filesPreview.preview.entries.length > 0
    && isAllMissingFiles(filesPreview.preview.entries, filesPreview.preview.totalCount);
  const allFilesAccessDenied = useSharedFiles
    && filesPreview.preview !== null
    && filesPreview.preview.entries.length > 0
    && isAllAccessDeniedFiles(filesPreview.preview.entries, filesPreview.preview.totalCount);

  let primaryContent;
  if (isRevealed && record.kind === 'text') {
    primaryContent = (
      <span className="history-preview history-text-preview clipboard-row-entry-text clipboard-note-text" data-content-kind={effectiveKind}>
        {summaryDisplay ? renderListTextContent(record.text, summaryDisplay) : formatListTitle(record.text)}
      </span>
    );
  } else if (isRevealed && useSharedFiles && filesPreview.preview) {
    primaryContent = (
      <span className="clipboard-row-entry-text clipboard-note-files">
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
    );
  } else if (isRevealed && useSharedFiles && record.text) {
    primaryContent = (
      <span className="clipboard-row-entry-text clipboard-file-name">
        {renderMiddleTruncatedTitle(formatListTitle(record.text))}
      </span>
    );
  } else {
    primaryContent = (
      <span className="clipboard-row-entry-text clipboard-note-title-text">
        {renderMiddleTruncatedTitle(formatListTitle(record.title ?? ''))}
      </span>
    );
  }

  return <span
    ref={useSharedFiles ? filesPreview.element : undefined}
    className="clipboard-record-body"
    data-revealed={isRevealed}
  >
    <span className="clipboard-record-title">
      <span className="clipboard-row-entry clipboard-note-header" data-missing={allFilesMissing || undefined} data-access-denied={allFilesAccessDenied || undefined}>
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
        {primaryContent}
      </span>
    </span>
  </span>;
});
