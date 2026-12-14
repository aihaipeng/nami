import type { MessageKey, Translate } from '../shared/i18n';
import type { FileEntry } from './ClipboardMedia';
import { resolveEmailProviderLabel } from './emailIcons';
import { normalizeLinkPreviewData } from './linkPreview';
import type { TextOpenTargetKind } from './openTarget';
import { formatLocalTimestamp } from './smartDetail';
import type { ClipboardRecord, ClipboardTextSubtype } from './useClipboard';

export { normalizeLinkPreviewData };

export interface ClipboardDetailData extends ClipboardRecord {
  width: number | null;
  height: number | null;
  size: number | null;
  characterCount: number | null;
  files: FileEntry[];
  filesTotalCount?: number;
  hasExistingFile?: boolean;
  imageIndexStatus?: 'unindexed' | 'pending' | 'failed' | 'empty' | 'indexed';
  ocrText?: string;
  openTargetKind?: TextOpenTargetKind | null;
}

export interface FileEntriesPagePayload {
  entries: FileEntry[];
  totalCount: number;
  hasMore: boolean;
}

export interface FileTextPreviewPayload {
  text: string;
  isCode: boolean;
  truncated: boolean;
}

export const FILE_TEXT_PREVIEW_ERROR_KEYS: Record<'empty' | 'missing' | 'unavailable', MessageKey> = {
  empty: 'clipboardFileContentEmpty',
  missing: 'clipboardFeedbackCopyFileMissing',
  unavailable: 'clipboardFileContentUnavailable',
};

export const IMAGE_VIEW_TABS = ['image', 'text'] as const;
export const IMAGE_DATA_VIEW_TABS = ['raw', 'preview'] as const;
export const FILE_VIEW_TABS = ['file', 'content'] as const;
export const JSON_VIEW_TABS = ['raw', 'pretty', 'minified'] as const;
export const DECODED_VIEW_TABS = ['raw', 'decoded'] as const;
export const MARKDOWN_VIEW_TABS = ['raw', 'preview'] as const;
export const TABLE_VIEW_TABS = ['raw', 'table'] as const;
export const CURL_VIEW_TABS = ['raw', 'request'] as const;
export const URL_VIEW_TABS = ['raw', 'params'] as const;

export const DECODED_TAB_LABEL_KEYS = {
  base64: 'clipboardDecodedBase64',
  url: 'clipboardDecodedUrl',
  html: 'clipboardDecodedHtml',
  escape: 'clipboardDecodedEscape',
} as const;

export function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes.toLocaleString('en')} B`;
  return bytes < 1024 * 1024
    ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB`
    : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

export function resolveDetailTypeLabel(
  record: ClipboardDetailData | null,
  subtype: ClipboardTextSubtype | null,
  emailDomain: string | null,
  t: Translate,
): string | null {
  if (!record) return null;
  if (record.kind === 'image') return t('clipboardImage');
  if (record.kind === 'files') return t((record.filesTotalCount ?? record.files.length) > 1 ? 'clipboardFiles' : 'clipboardFile');
  if (subtype === 'link') return t('clipboardFormatLink');
  if (subtype === 'email') return resolveEmailProviderLabel(emailDomain, t.locale) ?? t('clipboardFormatEmail');
  if (subtype === 'color') return t('clipboardFormatColor');
  return t('text');
}

export function resolveDetailSizeLabel(
  record: ClipboardDetailData | null,
  hidden: boolean,
): string | null {
  if (hidden || !record || record.kind === 'text') return null;
  const dims = record.width != null && record.height != null
    ? `${record.width} × ${record.height}`
    : null;
  const bytes = record.size != null ? formatSize(record.size) : null;
  if (dims && bytes) return `${dims} · ${bytes}`;
  return dims ?? bytes;
}

export function formatCopiedTime(value: string): string | null {
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return null;
  return formatLocalTimestamp(parsed);
}

export function sameFileEntries(a: FileEntry[], b: FileEntry[]) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const x = a[i];
    const y = b[i];
    if (
      x.path !== y.path
      || x.name !== y.name
      || x.exists !== y.exists
      || x.isDir !== y.isDir
      || x.isImage !== y.isImage
      || x.previewable !== y.previewable
      || x.textPreviewable !== y.textPreviewable
      || x.accessDenied !== y.accessDenied
      || x.mtimeMs !== y.mtimeMs
      || x.iconDataUrl !== y.iconDataUrl
    ) return false;
  }
  return true;
}

export function resolveLocalImageVersion(record: ClipboardDetailData | null | undefined): string | null {
  if (record?.kind === 'files' && record.files.length === 1) {
    return `${record.files[0].path}:${record.files[0].mtimeMs ?? ''}:${record.files[0].previewable ?? ''}`;
  }
  return null;
}

export function resolvePaletteCacheKey(recordId: string, localImageVersion: string | null): string {
  return localImageVersion ? `${recordId}:${localImageVersion}` : recordId;
}

export function sameDetail(a: ClipboardDetailData, b: ClipboardDetailData) {
  return a.id === b.id
    && a.kind === b.kind
    && a.title === b.title
    && a.text === b.text
    && a.date === b.date
    && a.isFavorite === b.isFavorite
    && a.bookmarkId === b.bookmarkId
    && a.isPinned === b.isPinned
    && a.ocrText === b.ocrText
    && a.imageIndexStatus === b.imageIndexStatus
    && a.openTargetKind === b.openTargetKind
    && a.characterCount === b.characterCount
    && a.size === b.size
    && a.width === b.width
    && a.height === b.height
    && a.sourceApp?.name === b.sourceApp?.name
    && a.sourceApp?.iconDataUrl === b.sourceApp?.iconDataUrl
    && a.filesTotalCount === b.filesTotalCount
    && a.hasExistingFile === b.hasExistingFile
    && sameFileEntries(a.files, b.files);
}
