import { visibleTranslationResultOrder, type TranslationResultItem } from '../shared/contracts';
import type { ShortcutGroup } from '../shared/HistoryFooter';
import type { MessageKey, Translate } from '../shared/i18n';

export const EMPTY_PICKER_ITEMS: readonly { code: string; name: string; hint?: string; searchText?: string }[] = Object.freeze([]);
export const EMPTY_SHORTCUT_GROUPS: readonly ShortcutGroup[] = Object.freeze([]);

export type Popup = 'detailLanguage' | 'engine';
export type TextResultItem = 'primary' | 'secondary' | 'source';
export type ResultItem = TranslationResultItem;
export type ScreenshotOcrStatus = 'pending' | 'ready' | 'empty' | 'failed';

export type ScreenshotSession = {
  id: string;
  width: number;
  height: number;
  sizeBytes?: number;
  capturedAtMs: number;
  ocrStatus: ScreenshotOcrStatus;
  ocrError?: string | null;
};

export type SelectionTakeContext = {
  text: string;
  error: string | null;
  presentationId?: number;
  screenshot?: {
    id: string;
    width: number;
    height: number;
    sizeBytes?: number;
    capturedAtMs?: number;
    ocrStatus: ScreenshotOcrStatus;
    ocrError?: string | null;
  } | null;
};

export type ScreenshotOcrReadyPayload = {
  id: string;
  status: 'ready' | 'empty' | 'failed';
  text?: string | null;
  error?: string | null;
};

export function firstVisibleResultItem(order: readonly ResultItem[], isScreenshotMode: boolean): ResultItem {
  return visibleTranslationResultOrder(order, isScreenshotMode)[0];
}

export function selectionErrorMessage(error: string | null | undefined, t: Translate): string | null {
  if (!error) return null;
  if (error === 'permission_required') return t('selectionPermissionRequired');
  if (error === 'screen_recording_permission_required') return t('screenshotPermissionRequired');
  if (error === 'selection_copy_no_change') return t('selectionCopyDisabled');
  return t('selectionUnavailable');
}

export const CONTEXT_MENU_LABEL_KEYS: Record<TextResultItem, { paste: MessageKey; copy: MessageKey; switchLanguage: MessageKey }> = {
  primary: {
    paste: 'translationMenuPastePrimary',
    copy: 'translationMenuCopyPrimary',
    switchLanguage: 'translationMenuSwitchPrimaryLanguage',
  },
  secondary: {
    paste: 'translationMenuPasteSecondary',
    copy: 'translationMenuCopySecondary',
    switchLanguage: 'translationMenuSwitchSecondaryLanguage',
  },
  source: {
    paste: 'translationMenuPasteSource',
    copy: 'translationMenuCopySource',
    switchLanguage: 'translationMenuSwitchSourceLanguage',
  },
};

export const ROW_DBLCLICK_SUPPRESS_MS = 600;
export const SHORTCUTS_CLOSE_MS = 120;
export const SOURCE_DRAG_MOVE_THRESHOLD = 3;
export const SOURCE_DRAG_MEASURE_MAX_CHARS = 4_000;
export const AUTO_TRANSLATE_DELAY_MS = 450;

let sourceMeasure: CanvasRenderingContext2D | null | undefined;

export function sourcePrefixWidth(font: string, prefix: string) {
  if (sourceMeasure === undefined) {
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    sourceMeasure = canvas.getContext('2d');
  }
  if (!sourceMeasure) return prefix.length;
  sourceMeasure.font = font;
  return sourceMeasure.measureText(prefix).width;
}

const PREVIEW_SINGLE_LINE_MAX_CHARS = 256;

export function previewSingleLine(text: string): string {
  const sample = text.length > PREVIEW_SINGLE_LINE_MAX_CHARS
    ? text.slice(0, PREVIEW_SINGLE_LINE_MAX_CHARS)
    : text;
  return sample.replace(/[\r\n\t]+/g, ' ').replace(/\s{2,}/g, ' ').trim();
}

export function resolveTargetRowPreview(
  showOcrEmpty: boolean,
  errored: boolean,
  pending: boolean,
  visible: boolean,
  text: string,
  failedLabel: string,
  loadingLabel: string,
): string {
  if (showOcrEmpty) return '—';
  if (errored) return failedLabel;
  if (pending) return loadingLabel;
  return visible ? previewSingleLine(text) : '';
}

export function formatScreenshotTime(epochMs: number): string {
  const date = new Date(epochMs);
  if (Number.isNaN(date.getTime())) return '';
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatScreenshotSize(bytes?: number): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return '';
  if (bytes < 1024) return `${Math.round(bytes).toLocaleString('en')} B`;
  return bytes < 1024 * 1024
    ? `${(bytes / 1024).toLocaleString('en', { maximumFractionDigits: 1 })} KB`
    : `${(bytes / (1024 * 1024)).toLocaleString('en', { maximumFractionDigits: 1 })} MB`;
}

export function formatScreenshotMeta(shot: ScreenshotSession): string {
  const parts: string[] = [];
  if (shot.width > 0 && shot.height > 0) parts.push(`${shot.width}×${shot.height}`);
  const size = formatScreenshotSize(shot.sizeBytes);
  if (size) parts.push(size);
  return parts.join(' · ');
}

export function screenshotMediaUrl(id: string): string {
  const base = typeof window !== 'undefined'
    && window.location.protocol === 'http:'
    && window.location.hostname.endsWith('.localhost')
    ? 'http://nami-media.localhost'
    : 'nami-media://localhost';
  return `${base}/translation-screenshot/${encodeURIComponent(id)}`;
}
