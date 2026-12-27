import type { MessageKey, Translate } from '../shared/i18n';
import type { FileEntry } from './ClipboardMedia';
import { normalizeLinkPreviewData, type LinkPreviewData } from './linkPreview';
import type { TextOpenTargetKind } from './openTarget';
import { formatLocalTimestamp } from './smartDetail';
import type { ClipboardRecord, ClipboardTextSubtype } from './useClipboard';

export { normalizeLinkPreviewData };

export interface DetailLinkPreviewPayload extends LinkPreviewData {
  needsRefresh?: boolean;
}

export interface ClipboardDetailData extends ClipboardRecord {
  width: number | null;
  height: number | null;
  size: number | null;
  imagePalette?: string[] | null;
  characterCount: number | null;
  files: FileEntry[];
  filesTotalCount?: number;
  hasExistingFile?: boolean;
  isImageFile?: boolean;
  imageIndexStatus?: 'unindexed' | 'pending' | 'failed' | 'empty' | 'indexed';
  ocrText?: string;
  openTargetKind?: TextOpenTargetKind | null;
  linkPreview?: DetailLinkPreviewPayload | null;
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

export const FILE_TEXT_PREVIEW_ERROR_KEYS: Record<'empty' | 'missing' | 'denied' | 'unavailable', MessageKey> = {
  empty: 'clipboardFileContentEmpty',
  missing: 'clipboardFeedbackCopyFileMissing',
  denied: 'clipboardFileContentDenied',
  unavailable: 'clipboardFileContentUnavailable',
};

export const IMAGE_VIEW_TABS = ['image', 'text'] as const;
export const IMAGE_DATA_VIEW_TABS = ['raw', 'preview'] as const;
export const FILE_VIEW_TABS = ['file', 'content'] as const;
export const JSON_VIEW_TABS = ['raw', 'pretty', 'minified'] as const;
export const MARKDOWN_VIEW_TABS = ['raw', 'preview'] as const;
export const TABLE_VIEW_TABS = ['raw', 'table'] as const;
export const CURL_VIEW_TABS = ['raw', 'request'] as const;
export const URL_VIEW_TABS = ['raw', 'params'] as const;

export function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes.toLocaleString('en')} B`;
  return bytes < 1024 * 1024
    ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB`
    : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

const TEXT_SUBTYPE_LABEL_KEYS: Record<ClipboardTextSubtype, MessageKey> = {
  link: 'clipboardFormatLink',
  email: 'clipboardFormatEmail',
  color: 'clipboardFormatColor',
};

export function resolveDetailTypeLabel(
  record: ClipboardDetailData | null,
  subtype: ClipboardTextSubtype | null,
  t: Translate,
): string | null {
  if (!record) return null;
  if (record.kind === 'image') return t('clipboardImage');
  if (record.kind === 'files') {
    const totalCount = record.filesTotalCount ?? record.files.length;
    if (totalCount > 1) return t('clipboardFiles');
    const isSingleImageFile = record.files.length === 1
      ? record.files[0].isImage && !record.files[0].isDir
      : Boolean(record.isImageFile);
    return isSingleImageFile ? `${t('clipboardFile')} · ${t('clipboardImage')}` : t('clipboardFile');
  }
  const base = t('text');
  const subtypeKey = subtype ? TEXT_SUBTYPE_LABEL_KEYS[subtype] : undefined;
  return subtypeKey ? `${base} · ${t(subtypeKey)}` : base;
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

function sameLinkPreview(a?: DetailLinkPreviewPayload | null, b?: DetailLinkPreviewPayload | null) {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return a.title === b.title
    && a.imageUrl === b.imageUrl
    && a.finalUrl === b.finalUrl
    && Boolean(a.imagePending) === Boolean(b.imagePending)
    && a.cacheTtlSecs === b.cacheTtlSecs
    && Boolean(a.needsRefresh) === Boolean(b.needsRefresh);
}

function sameStringList(a?: readonly string[] | null, b?: readonly string[] | null) {
  if (!a && !b) return true;
  if (!a || !b) return false;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function sameDetail(a: ClipboardDetailData, b: ClipboardDetailData) {
  return a.id === b.id
    && a.kind === b.kind
    && a.title === b.title
    && a.text === b.text
    && a.date === b.date
    && a.isFavorite === b.isFavorite
    && a.bookmarkId === b.bookmarkId
    && sameStringList(a.bookmarkIds, b.bookmarkIds)
    && a.isPinned === b.isPinned
    && a.ocrText === b.ocrText
    && a.imageIndexStatus === b.imageIndexStatus
    && a.openTargetKind === b.openTargetKind
    && a.characterCount === b.characterCount
    && a.size === b.size
    && a.width === b.width
    && a.height === b.height
    && sameStringList(a.imagePalette, b.imagePalette)
    && a.sourceApp?.name === b.sourceApp?.name
    && a.sourceApp?.iconDataUrl === b.sourceApp?.iconDataUrl
    && a.filesTotalCount === b.filesTotalCount
    && a.hasExistingFile === b.hasExistingFile
    && sameLinkPreview(a.linkPreview, b.linkPreview)
    && sameFileEntries(a.files, b.files);
}
