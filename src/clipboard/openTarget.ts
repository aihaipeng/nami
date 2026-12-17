import { invoke } from '@tauri-apps/api/core';
import { isLocalFilePathText, type LocalPathPlatform } from './localPath';
import { hasAtLeastUnicodeScalars } from './previewText';
import {
  parseClipboardEmailTrimmed,
  parseClipboardLinkTrimmed,
  trimClassifyNoiseBounds,
} from './textClassify';

export type TextOpenTargetKind = 'link' | 'email' | 'file';

export const TEXT_SUMMARY_MAX_CHARS = 256;
const OPEN_TARGET_CONTROL_RE = /[\x00-\x1f\x7f\u2028\u2029]/;
const TRUNCATED_TARGET_PREFIXES = ['http://', 'https://', 'mailto:', 'www.'] as const;

export function normalizeTextOpenTargetKind(kind: unknown): TextOpenTargetKind | null {
  return kind === 'file' || kind === 'link' || kind === 'email' ? kind : null;
}

export function isClipboardFileMissingError(error: unknown): boolean {
  return error === 'clipboard_file_missing'
    || (error instanceof Error && error.message === 'clipboard_file_missing');
}

export function isClipboardFileDeniedError(error: unknown): boolean {
  return error === 'clipboard_file_denied'
    || (error instanceof Error && error.message === 'clipboard_file_denied');
}

export function resolveClipboardFileErrorFeedback(error: unknown): 'copyFileMissing' | 'copyFileDenied' | null {
  if (isClipboardFileMissingError(error)) return 'copyFileMissing';
  if (isClipboardFileDeniedError(error)) return 'copyFileDenied';
  return null;
}

export function mayHaveTextOpenTarget(summary: string, platform?: LocalPathPlatform): boolean {
  const truncated = hasAtLeastUnicodeScalars(summary, TEXT_SUMMARY_MAX_CHARS);
  const { leading, trimmed } = trimClassifyNoiseBounds(summary);
  if (!trimmed) return truncated;
  if (OPEN_TARGET_CONTROL_RE.test(trimmed)) return false;
  if (isLocalFilePathText(trimmed, { allowTruncatedQuote: truncated, platform })) return true;
  if (/[\s\\]/.test(trimmed)) return false;
  if (truncated) {
    if (leading.length > 0) return true;
    const lower = trimmed.toLowerCase();
    return TRUNCATED_TARGET_PREFIXES.some((prefix) => lower.startsWith(prefix))
      || trimmed.includes('@');
  }
  return parseClipboardLinkTrimmed(trimmed) !== null || parseClipboardEmailTrimmed(trimmed) !== null;
}

export function clipboardOpenTarget(recordId: string, execute: boolean, fileIndex?: number) {
  return invoke<TextOpenTargetKind | null>('clipboard_open_target', { recordId, execute, fileIndex });
}
