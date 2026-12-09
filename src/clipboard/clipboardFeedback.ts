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
  | 'opened'
  | 'pinned'
  | 'unpinned'
  | 'bookmarked'
  | 'unbookmarked'
  | 'saved'
  | 'deleted'
  | 'copyFileMissing'
  | 'copyImageMissing'
  | 'copyFailed'
  | 'pasteNoText'
  | 'pasteFailed'
  | 'actionFailed';

export const CLIPBOARD_FEEDBACK_META: Record<
  ClipboardFeedbackKind,
  { tone: ClipboardFeedbackTone; label: MessageKey }
> = {
  copied: { tone: 'success', label: 'clipboardFeedbackCopied' },
  pasted: { tone: 'success', label: 'clipboardFeedbackPasted' },
  opened: { tone: 'success', label: 'clipboardFeedbackOpened' },
  pinned: { tone: 'success', label: 'clipboardFeedbackPinned' },
  unpinned: { tone: 'success', label: 'clipboardFeedbackUnpinned' },
  bookmarked: { tone: 'success', label: 'clipboardFeedbackBookmarked' },
  unbookmarked: { tone: 'success', label: 'clipboardFeedbackUnbookmarked' },
  saved: { tone: 'success', label: 'clipboardFeedbackSaved' },
  deleted: { tone: 'success', label: 'clipboardFeedbackDeleted' },
  copyFileMissing: { tone: 'error', label: 'clipboardFeedbackCopyFileMissing' },
  copyImageMissing: { tone: 'error', label: 'clipboardFeedbackCopyImageMissing' },
  copyFailed: { tone: 'error', label: 'clipboardFeedbackCopyFailed' },
  pasteNoText: { tone: 'error', label: 'clipboardFeedbackPasteNoText' },
  pasteFailed: { tone: 'error', label: 'clipboardFeedbackPasteFailed' },
  actionFailed: { tone: 'error', label: 'clipboardFeedbackActionFailed' },
};

export function isClipboardFeedbackKind(value: unknown): value is ClipboardFeedbackKind {
  return typeof value === 'string' && Object.prototype.hasOwnProperty.call(CLIPBOARD_FEEDBACK_META, value);
}

export function resolveCopyFeedbackKind(result: ClipboardResult | null | undefined): ClipboardFeedbackKind | null {
  if (!result) return 'copyFailed';
  if (result.copyStatus === 'current') return 'copied';
  if (result.code === 'cancelled') return null;
  if (result.code === 'clipboard_file_missing') return 'copyFileMissing';
  if (result.code === 'clipboard_image_missing') return 'copyImageMissing';
  return 'copyFailed';
}

export function resolvePasteFeedbackKind(
  result: ClipboardResult | null | undefined,
  allowSuccess: boolean,
): ClipboardFeedbackKind | null {
  if (!result) return 'pasteFailed';
  if (result.status === 'dispatched') return allowSuccess ? 'pasted' : null;
  if (result.code === 'cancelled') return null;
  if (result.code === 'clipboard_file_missing') return 'copyFileMissing';
  if (result.code === 'clipboard_image_missing') return 'copyImageMissing';
  if (result.code === 'ocr_no_text') return 'pasteNoText';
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
