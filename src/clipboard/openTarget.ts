import { invoke } from '@tauri-apps/api/core';

export type TextOpenTargetKind = 'link' | 'email' | 'file';

const TEXT_SUMMARY_MAX_CHARS = 256;
const OPEN_TARGET_CONTROL_RE = /[\x00-\x1f\x7f\u2028\u2029]/;

export function normalizeTextOpenTargetKind(kind: unknown): TextOpenTargetKind | null {
  return kind === 'file' || kind === 'link' || kind === 'email' ? kind : null;
}

export function mayHaveTextOpenTarget(summary: string): boolean {
  const trimmed = summary.trim();
  if (!trimmed) return [...summary].length >= TEXT_SUMMARY_MAX_CHARS;
  if (OPEN_TARGET_CONTROL_RE.test(trimmed)) return false;
  if (trimmed.startsWith('/') || /^[A-Za-z]:[\\/]/.test(trimmed) || trimmed.startsWith('\\\\')) return true;
  if (/[\s\\]/.test(trimmed)) return false;
  if ([...summary].length >= TEXT_SUMMARY_MAX_CHARS && summary.length !== summary.trimStart().length) return true;
  const lower = trimmed.toLowerCase();
  return lower.startsWith('http://') || lower.startsWith('https://') || lower.startsWith('www.') || trimmed.includes('@');
}

export function clipboardOpenTarget(recordId: string, execute: boolean, fileIndex?: number) {
  return invoke<'link' | 'email' | 'file' | 'files' | null>('clipboard_open_target', { recordId, execute, fileIndex });
}
