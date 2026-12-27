import type { ClipboardResult } from '../shared/contracts';
import type { MessageKey } from '../shared/i18n';

export const CLIPBOARD_FEEDBACK_EVENT = 'nami:clipboard-feedback';
export const CLIPBOARD_FILE_STATUS_EVENT = 'nami:clipboard-file-status';

export interface ClipboardFileStatusDetail {
  recordId: string;
  source: 'list' | 'detail';
}

export type ClipboardFeedbackTone = 'success' | 'error';

export type ClipboardFeedbackKind =
  | 'copied'
  | 'pasted'
  | 'copiedOcr'
  | 'pastedOcr'
  | 'copiedFileContent'
  | 'pastedFileContent'
  | 'copiedPreviewImage'
  | 'pastedPreviewImage'
  | 'copiedTranslation'
  | 'pastedTranslation'
  | 'copiedSource'
  | 'pastedSource'
  | 'copiedJsonPretty'
  | 'pastedJsonPretty'
  | 'copiedJsonMinified'
  | 'pastedJsonMinified'
  | 'copiedXmlPretty'
  | 'pastedXmlPretty'
  | 'copiedXmlMinified'
  | 'pastedXmlMinified'
  | 'copiedPlainText'
  | 'pastedPlainText'
  | 'opened'
  | 'pinned'
  | 'unpinned'
  | 'bookmarked'
  | 'unbookmarked'
  | 'saved'
  | 'deleted'
  | 'clearedOrdinary'
  | 'clearEmpty'
  | 'clearChanged'
  | 'clearFailed'
  | 'copyFileMissing'
  | 'copyFileDenied'
  | 'copyFileTooLarge'
  | 'copyImageMissing'
  | 'copyNoText'
  | 'previewUnavailable'
  | 'copyFailed'
  | 'pasteNoText'
  | 'pastePermissionRequired'
  | 'pasteFailed'
  | 'actionFailed';

export const CLIPBOARD_FEEDBACK_META: Record<
  ClipboardFeedbackKind,
  { tone: ClipboardFeedbackTone; label: MessageKey }
> = {
  copied: { tone: 'success', label: 'clipboardFeedbackCopied' },
  pasted: { tone: 'success', label: 'clipboardFeedbackPasted' },
  copiedOcr: { tone: 'success', label: 'clipboardFeedbackCopiedOcr' },
  pastedOcr: { tone: 'success', label: 'clipboardFeedbackPastedOcr' },
  copiedFileContent: { tone: 'success', label: 'clipboardFeedbackCopiedFileContent' },
  pastedFileContent: { tone: 'success', label: 'clipboardFeedbackPastedFileContent' },
  copiedPreviewImage: { tone: 'success', label: 'clipboardFeedbackCopiedPreviewImage' },
  pastedPreviewImage: { tone: 'success', label: 'clipboardFeedbackPastedPreviewImage' },
  copiedTranslation: { tone: 'success', label: 'clipboardFeedbackCopiedTranslation' },
  pastedTranslation: { tone: 'success', label: 'clipboardFeedbackPastedTranslation' },
  copiedSource: { tone: 'success', label: 'clipboardFeedbackCopiedSource' },
  pastedSource: { tone: 'success', label: 'clipboardFeedbackPastedSource' },
  copiedJsonPretty: { tone: 'success', label: 'clipboardFeedbackCopiedJsonPretty' },
  pastedJsonPretty: { tone: 'success', label: 'clipboardFeedbackPastedJsonPretty' },
  copiedJsonMinified: { tone: 'success', label: 'clipboardFeedbackCopiedJsonMinified' },
  pastedJsonMinified: { tone: 'success', label: 'clipboardFeedbackPastedJsonMinified' },
  copiedXmlPretty: { tone: 'success', label: 'clipboardFeedbackCopiedXmlPretty' },
  pastedXmlPretty: { tone: 'success', label: 'clipboardFeedbackPastedXmlPretty' },
  copiedXmlMinified: { tone: 'success', label: 'clipboardFeedbackCopiedXmlMinified' },
  pastedXmlMinified: { tone: 'success', label: 'clipboardFeedbackPastedXmlMinified' },
  copiedPlainText: { tone: 'success', label: 'clipboardFeedbackCopiedPlainText' },
  pastedPlainText: { tone: 'success', label: 'clipboardFeedbackPastedPlainText' },
  opened: { tone: 'success', label: 'clipboardFeedbackOpened' },
  pinned: { tone: 'success', label: 'clipboardFeedbackPinned' },
  unpinned: { tone: 'success', label: 'clipboardFeedbackUnpinned' },
  bookmarked: { tone: 'success', label: 'clipboardFeedbackBookmarked' },
  unbookmarked: { tone: 'success', label: 'clipboardFeedbackUnbookmarked' },
  saved: { tone: 'success', label: 'clipboardFeedbackSaved' },
  deleted: { tone: 'success', label: 'clipboardFeedbackDeleted' },
  clearedOrdinary: { tone: 'success', label: 'clipboardFeedbackClearedOrdinary' },
  clearEmpty: { tone: 'error', label: 'clipboardFeedbackClearEmpty' },
  clearChanged: { tone: 'error', label: 'clipboardFeedbackClearChanged' },
  clearFailed: { tone: 'error', label: 'clipboardFeedbackClearFailed' },
  copyFileMissing: { tone: 'error', label: 'clipboardFeedbackCopyFileMissing' },
  copyFileDenied: { tone: 'error', label: 'clipboardFeedbackCopyFileDenied' },
  copyFileTooLarge: { tone: 'error', label: 'clipboardFeedbackCopyFileTooLarge' },
  copyImageMissing: { tone: 'error', label: 'clipboardFeedbackCopyImageMissing' },
  copyNoText: { tone: 'error', label: 'clipboardFeedbackCopyNoText' },
  previewUnavailable: { tone: 'error', label: 'clipboardFeedbackPreviewUnavailable' },
  copyFailed: { tone: 'error', label: 'clipboardFeedbackCopyFailed' },
  pasteNoText: { tone: 'error', label: 'clipboardFeedbackPasteNoText' },
  pastePermissionRequired: { tone: 'error', label: 'clipboardFeedbackPastePermissionRequired' },
  pasteFailed: { tone: 'error', label: 'clipboardFeedbackPasteFailed' },
  actionFailed: { tone: 'error', label: 'clipboardFeedbackActionFailed' },
};

export function isClipboardFeedbackKind(value: unknown): value is ClipboardFeedbackKind {
  return typeof value === 'string' && Object.prototype.hasOwnProperty.call(CLIPBOARD_FEEDBACK_META, value);
}

export function resolveCopyFeedbackKind(
  result: ClipboardResult | null | undefined,
  successKind: ClipboardFeedbackKind = 'copied',
): ClipboardFeedbackKind | null {
  if (!result) return 'copyFailed';
  if (result.copyStatus === 'current') return successKind;
  if (result.code === 'cancelled') return null;
  if (result.code === 'clipboard_file_missing') return 'copyFileMissing';
  if (result.code === 'clipboard_file_denied') return 'copyFileDenied';
  if (result.code === 'clipboard_file_too_large') return 'copyFileTooLarge';
  if (result.code === 'clipboard_image_missing') return 'copyImageMissing';
  return 'copyFailed';
}

export function resolvePasteFeedbackKind(
  result: ClipboardResult | null | undefined,
  allowSuccess: boolean,
  successKind: ClipboardFeedbackKind = 'pasted',
): ClipboardFeedbackKind | null {
  if (!result) return 'pasteFailed';
  if (result.status === 'dispatched') return allowSuccess ? successKind : null;
  if (result.code === 'cancelled') return null;
  if (result.code === 'clipboard_file_missing') return 'copyFileMissing';
  if (result.code === 'clipboard_file_denied') return 'copyFileDenied';
  if (result.code === 'clipboard_file_too_large') return 'copyFileTooLarge';
  if (result.code === 'clipboard_image_missing') return 'copyImageMissing';
  if (result.code === 'ocr_no_text') return 'pasteNoText';
  if (result.code === 'permission_required') return 'pastePermissionRequired';
  return 'pasteFailed';
}

export function resolveUpdatedPinState(result: unknown, fallback?: boolean): boolean | undefined {
  if (result && typeof result === 'object' && 'isPinned' in result && typeof result.isPinned === 'boolean') {
    return result.isPinned;
  }
  return fallback;
}

export function dispatchLocalClipboardFeedback(kind: ClipboardFeedbackKind) {
  window.dispatchEvent(new CustomEvent<ClipboardFeedbackKind>(CLIPBOARD_FEEDBACK_EVENT, { detail: kind }));
}

export function dispatchLocalClipboardFileStatus(recordId: string, source: 'list' | 'detail') {
  window.dispatchEvent(new CustomEvent<ClipboardFileStatusDetail>(CLIPBOARD_FILE_STATUS_EVENT, {
    detail: { recordId, source },
  }));
}
