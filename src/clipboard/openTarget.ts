import { invoke } from '@tauri-apps/api/core';
import { hasAtLeastUnicodeScalars } from './previewText';
import {
  parseClipboardEmailTrimmed,
  parseClipboardLinkTrimmed,
  trimClassifyNoiseBounds,
} from './textClassify';

export type TextOpenTargetKind = 'link' | 'email' | 'file';

export const TEXT_SUMMARY_MAX_CHARS = 256;
const OPEN_TARGET_CONTROL_RE = /[\x00-\x1f\x7f\u2028\u2029]/;
const TRUNCATED_TARGET_PREFIXES = ['http://', 'https://', 'ftp://', 'ftps://', 'mailto:', 'www.'] as const;

export function normalizeTextOpenTargetKind(kind: unknown): TextOpenTargetKind | null {
  return kind === 'file' || kind === 'link' || kind === 'email' ? kind : null;
}

export function isClipboardFileMissingError(error: unknown): boolean {
  return error === 'clipboard_file_missing'
    || (error instanceof Error && error.message === 'clipboard_file_missing');
}

function stripMatchingQuotes(value: string): string {
  if (value.length >= 2) {
    const first = value[0];
    const last = value[value.length - 1];
    if ((first === '"' && last === '"') || (first === '\'' && last === '\'')) {
      const inner = value.slice(1, -1);
      if (!inner.includes(first)) return inner.trim();
    }
  }
  return value;
}

export function mayHaveTextOpenTarget(summary: string): boolean {
  const truncated = hasAtLeastUnicodeScalars(summary, TEXT_SUMMARY_MAX_CHARS);
  const { leading, trimmed } = trimClassifyNoiseBounds(summary);
  if (!trimmed) return truncated;
  if (OPEN_TARGET_CONTROL_RE.test(trimmed)) return false;
  const unquoted = stripMatchingQuotes(trimmed);
  if (
    (!unquoted.startsWith('//') && unquoted.startsWith('/'))
    || unquoted.startsWith('~/')
    || unquoted.startsWith('~\\')
    || /^[A-Za-z]:[\\/]/.test(unquoted)
    || /^\\\\\?\\[A-Za-z]:\\/.test(unquoted)
  ) {
    return true;
  }
  if (unquoted.startsWith('\\\\')) return false;
  if (/[\s\\]/.test(trimmed)) return false;
  if (truncated) {
    if (leading.length > 0) return true;
    const lower = trimmed.toLowerCase();
    return TRUNCATED_TARGET_PREFIXES.some((prefix) => lower.startsWith(prefix))
      || trimmed.includes('@')
      || (!trimmed.startsWith('.') && trimmed.includes('.'));
  }
  return parseClipboardLinkTrimmed(trimmed) !== null || parseClipboardEmailTrimmed(trimmed) !== null;
}

export function clipboardOpenTarget(recordId: string, execute: boolean, fileIndex?: number) {
  return invoke<TextOpenTargetKind | null>('clipboard_open_target', { recordId, execute, fileIndex });
}
