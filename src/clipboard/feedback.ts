import type { ClipboardResult } from '../shared/contracts';
import type { MessageKey } from '../shared/i18n';

export function clipboardUseFeedback(result: ClipboardResult): MessageKey | null {
  if (result.copyStatus === 'superseded') return 'clipboardChanged';
  if (result.status === 'dispatched') return null;
  if (result.code === 'clipboard_file_missing') return 'clipboardFileUnavailable';
  if (result.code === 'clipboard_image_missing') return 'clipboardImageUnavailable';
  return result.copyStatus === 'current' ? null : 'pasteFailed';
}

export function clipboardUseError(error: unknown): MessageKey {
  const code = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
  return code === 'clipboard_file_missing' ? 'clipboardFileUnavailable' : code === 'clipboard_image_missing' ? 'clipboardImageUnavailable' : 'nativeError';
}

export function clipboardImageEnlargeError(error: unknown): MessageKey {
  const code = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
  if (code === 'clipboard_file_missing') return 'clipboardFileUnavailable';
  if (code === 'clipboard_image_missing') return 'clipboardImageUnavailable';
  if (code === 'clipboard_image_limit' || code === 'clipboard_capture_limit') return 'clipboardImageTooLarge';
  if (code === 'not_found') return 'clipboardDetailUnavailable';
  return 'clipboardImageActionFailed';
}

export function clipboardProcessError(error: unknown, action: 'ocr' | 'translate') {
  if ((error instanceof Error ? error.message : error) === 'ocr_no_text') return null;
  return action === 'ocr' ? 'Unable to extract text. Try again.' : 'Unable to open this text for translation. Try again.';
}
