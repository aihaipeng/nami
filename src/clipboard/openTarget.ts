import { invoke } from '@tauri-apps/api/core';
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

export function mayHaveTextOpenTarget(summary: string): boolean {
  const summaryLen = [...summary].length;
  const { leading, trimmed } = trimClassifyNoiseBounds(summary);
  if (!trimmed) return summaryLen >= TEXT_SUMMARY_MAX_CHARS;
  if (OPEN_TARGET_CONTROL_RE.test(trimmed)) return false;
  if ((!trimmed.startsWith('//') && trimmed.startsWith('/')) || /^[A-Za-z]:[\\/]/.test(trimmed) || trimmed.startsWith('\\\\')) {
    return true;
  }
  if (/[\s\\]/.test(trimmed)) return false;
  if (summaryLen >= TEXT_SUMMARY_MAX_CHARS) {
    if (leading.length > 0) return true;
    const lower = trimmed.toLowerCase();
    return TRUNCATED_TARGET_PREFIXES.some((prefix) => lower.startsWith(prefix))
      || trimmed.includes('@')
      || (!trimmed.startsWith('.') && trimmed.includes('.'));
  }
  return parseClipboardLinkTrimmed(trimmed) !== null || parseClipboardEmailTrimmed(trimmed) !== null;
}

export function clipboardOpenTarget(recordId: string, execute: boolean, fileIndex?: number) {
  return invoke<'link' | 'email' | 'file' | 'files' | null>('clipboard_open_target', { recordId, execute, fileIndex });
}
