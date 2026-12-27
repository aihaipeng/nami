import type { CatalogLanguage, TranslationEngine } from './languages';
import { defaultClipboardShortcuts, type ClipboardControls, type ClipboardLeftClickAction, type ClipboardMiddleClickAction, type DeleteConfirmPolicy } from './clipboardShortcuts';
import type { BookmarkGroup } from './bookmarks';
import { DEFAULT_SMART_VIEWS, type SmartViewsOptions, type SmartViewsPatch } from './smartViews';
import { defaultClipboardBinding, defaultTranslationShortcuts, type KeyBinding, type ShortcutAction, type TranslationShortcuts } from './shortcuts';
import { DEFAULT_THEME_ID } from 'virtual:nami-themes';
import type { ThemeId } from '../themes/schema';

export type { ThemeId, DeleteConfirmPolicy, SmartViewsOptions, SmartViewsPatch };
export type Locale = 'zh-CN' | 'en';
export type AppearanceMode = 'system' | 'light' | 'dark';
export type MenuBarIcon = 'hidden' | 'default';
export const DEFAULT_WINDOW_OPACITY = 72;
export const DEFAULT_WALLPAPER_OPACITY = 45;
export const MAX_WALLPAPERS = 12;
export const WALLPAPER_CANVAS_WIDTH = 1120;
export const WALLPAPER_CANVAS_HEIGHT = 760;
export const MIN_WINDOW_OPACITY = 0;
export const MAX_WINDOW_OPACITY = 100;

export interface WallpaperCropRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface WallpaperItem {
  id: string;
  name: string;
  width: number;
  height: number;
  opacity: number;
  createdAt: number;
  thumbUrl: string;
  imageUrl: string;
}

export interface WallpaperStatePayload {
  wallpapers: WallpaperItem[];
  activeWallpaperId: string | null;
}

export interface StagedWallpaperPreview {
  token: string;
  name: string;
  width: number;
  height: number;
  previewDataUrl: string;
}

export function normalizeWindowOpacity(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DEFAULT_WINDOW_OPACITY;
  }
  return Math.min(MAX_WINDOW_OPACITY, Math.max(MIN_WINDOW_OPACITY, Math.round(value)));
}

export function resolveWindowTintAlpha(
  opacity: number,
  hasWallpaper = false,
  hasNativeBackdrop = false,
): number {
  const normalized = normalizeWindowOpacity(opacity) / 100;
  return hasWallpaper || hasNativeBackdrop ? normalized : Math.max(0.3, normalized);
}
export type WindowPositionMode = 'lastPosition' | 'center' | 'mouse' | 'cursor';
export type ClipboardDetailSide = 'right' | 'left';
export type Region = 'translation' | 'clipboard' | 'settings';
export type WindowTarget = Region;
export type TranslationScope = 'standalone' | 'clipboard';
export type TranslationLane = 'all' | 'primary' | 'secondary';
export type TableTranslationFormat = 'csv' | 'tsv';
export interface TableTranslationInput {
  format: TableTranslationFormat;
  rows: string[][];
}
export type SettingsSectionId =
  | 'clipboardPasteActions'
  | 'clipboardDisplayPreview'
  | 'clipboardWindowSearch'
  | 'storageRetention';

export interface SettingsSectionResetParams {
  section: SettingsSectionId;
  cleanupToken?: string;
}

export interface LanguageDetection {
  rawLanguage: string;
  language: string;
  score: number | null;
}

export interface TranslationMetadata {
  requestedSource: string;
  engine: TranslationEngine;
  targetEngines?: TranslationEngine[];
  strategyVersion: number;
  detections: LanguageDetection[];
}

export interface TranslationOutput {
  id: string;
  text: string;
  sourceLanguage: string;
  translation: TranslationMetadata;
  targetLanguages: string[];
  translations: string[];
}

export interface WindowState {
  recordsBrowsing?: boolean;
  recordsEditorOpen?: boolean;
  clipboardDetailId?: string | null;
  clipboardDetailTranslate?: boolean;
  clipboardDetailDerived?: boolean;
  detailRevealRevision?: number;
  recordsSession?: number;
  recordsFocus?: number;
  standaloneFocus?: number;
  standaloneTranslationVisible: boolean;
  clipboardVisible: boolean;
  clipboardDetailVisible: boolean;
  clipboardDetailSide?: ClipboardDetailSide;
  translationPinned: boolean;
  clipboardPinned: boolean;
  clipboardWidth: number;
  clipboardDetailWidth: number;
  translationWidth: number;
  translationListWidth?: number;
  translationDetailWidth?: number;
  translationResizePane?: 'list' | 'detail';
  clipboardExtent: number;
  rightExtent: number;
}

export interface PlatformCapabilities {
  platform: 'macos' | 'windows' | 'linux' | 'other';
  nativeHistory: boolean;
  nativeChrome: boolean;
  nativeMaterial: boolean;
  enlargedPreview?: boolean;
  globalShortcuts?: boolean;
  selection: boolean;
  imageOcr: boolean;
  screenshotTranslation: boolean;
  appleTranslation: boolean;
  clipboardWrite: boolean;
  autoPaste: boolean;
  clipboardOpenTarget: boolean;
  clipboardDrag: boolean;
  launchAtLogin: boolean;
  menuBarToggle: boolean;
  menuBarRecentCopy?: boolean;
  ignoredPasteboardTypes?: boolean;
  excludedAppCandidates?: boolean;
  accessibilityPermission: boolean;
  screenRecordingPermission: boolean;
  fullDiskAccessPermission: boolean;
  autoUpdater?: boolean;
  primaryModifier: 'meta' | 'control';
}

export interface AppUpdateCheckResult {
  status: 'upToDate' | 'available';
  currentVersion: string;
  latestVersion: string;
  releaseNotes?: string | null;
  releaseUrl: string;
  canInstall: boolean;
}

export interface ExcludedAppCandidate {
  bundleId: string;
  name: string;
  iconDataUrl?: string;
}

export function hasGlobalShortcuts(capabilities: PlatformCapabilities): boolean {
  return capabilities.globalShortcuts ?? capabilities.selection;
}

export function hasEnlargedPreview(capabilities: PlatformCapabilities): boolean {
  return capabilities.enlargedPreview ?? capabilities.nativeChrome;
}

export function hasIgnoredPasteboardTypes(capabilities: PlatformCapabilities): boolean {
  // Cross-platform: macOS exposes pasteboard type exclusions (e.g. Universal Clipboard);
  // Windows relies on built-in OS privacy flags and hides the Pasteboard Types tab.
  return capabilities.ignoredPasteboardTypes ?? capabilities.platform === 'macos';
}

export function hasExcludedAppCandidates(capabilities: PlatformCapabilities): boolean {
  // Cross-platform: Windows exposes a searchable AppsFolder + running-app picker modal
  // with Browse fallback, while macOS opens NSOpenPanel(/Applications) directly.
  return capabilities.excludedAppCandidates ?? false;
}

export const DEFAULT_TRANSLATION_RESULT_ORDER = ['primary', 'secondary', 'source', 'image'] as const;
export type TranslationResultItem = typeof DEFAULT_TRANSLATION_RESULT_ORDER[number];

export function normalizeTranslationResultOrder(order?: readonly string[] | null): TranslationResultItem[] {
  const valid = new Set<TranslationResultItem>(DEFAULT_TRANSLATION_RESULT_ORDER);
  const seen = new Set<TranslationResultItem>();
  const normalized: TranslationResultItem[] = [];
  if (Array.isArray(order)) {
    for (const item of order) {
      if (valid.has(item as TranslationResultItem) && !seen.has(item as TranslationResultItem)) {
        seen.add(item as TranslationResultItem);
        normalized.push(item as TranslationResultItem);
      }
    }
  }
  for (const fallback of DEFAULT_TRANSLATION_RESULT_ORDER) {
    if (!seen.has(fallback)) normalized.push(fallback);
  }
  return normalized;
}

export function visibleTranslationResultOrder(
  order: readonly TranslationResultItem[] | undefined,
  isScreenshotMode: boolean,
): TranslationResultItem[] {
  const normalized = normalizeTranslationResultOrder(order);
  return isScreenshotMode ? normalized : normalized.filter((item) => item !== 'image');
}

export function sameTranslationResultOrder(
  left: readonly TranslationResultItem[],
  right: readonly TranslationResultItem[],
): boolean {
  return left.length === right.length && left.every((item, index) => item === right[index]);
}

export interface TranslationPreferences {
  engine: TranslationEngine;
  autoFallback?: boolean;
  sourceLanguage: string;
  primaryLanguage: string;
  secondaryLanguage: string;
  quickTranslateEnabled: boolean;
  screenshotTranslateEnabled?: boolean;
  autofillSelectedText: boolean;
  windowPositionMode?: WindowPositionMode;
  resultOrder?: TranslationResultItem[];
  disabledShortcuts: ShortcutAction[];
  shortcuts: TranslationShortcuts;
}

export function translationShortcutEnabled(preferences: TranslationPreferences, action: ShortcutAction) {
  if (action === 'openTranslation') return preferences.quickTranslateEnabled;
  if (action === 'screenshotTranslation') {
    return preferences.screenshotTranslateEnabled ?? true;
  }
  return !preferences.disabledShortcuts.includes(action);
}

export interface AppSnapshot {
  capabilities: PlatformCapabilities;
  locale: Locale;
  appearance: AppearanceMode;
  theme: ThemeId;
  wallpapers: WallpaperItem[];
  activeWallpaperId: string | null;
  windowOpacity: number;
  windowPositionMode: WindowPositionMode;
  launchAtLogin: boolean;
  showInMenuBar: boolean;
  menuBarIcon: MenuBarIcon;
  showRecentCopyInMenuBar: boolean;
  onboardingCompleted?: boolean;
  translationEngine: TranslationEngine;
  translationPreferences: TranslationPreferences;
  appleLanguages?: CatalogLanguage[];
  storageError: string | null;
  clipboardCaptureEnabled: boolean;
  clipboardRecordingTypes: { text: boolean; image: boolean; files: boolean };
  clipboardBinding: KeyBinding | null;
  clipboardShortcutEnabled: boolean;
  clipboardControls: ClipboardControls;
  bookmarkGroups: BookmarkGroup[];
  initialSettingsPage?: string;
  accessibility: boolean;
  screenRecording: boolean;
  fullDiskAccess: boolean;
  shortcutErrors: string[];
  shortcutsDisabled: boolean;
  window: WindowState;
}

export type ClipboardBehaviorSetParams =
  | { pasteAsPlainText: boolean }
  | { hoverPreviewEnabled: boolean }
  | { hoverPreviewDelayMs: number }
  | { leftClickAction: ClipboardLeftClickAction }
  | { middleClickAction: ClipboardMiddleClickAction }
  | { deleteConfirmPolicy: DeleteConfirmPolicy }
  | { keepSearchOnHide: boolean }
  | { keepFilterOnHide: boolean }
  | { showInvisibleCharacters: boolean };

export interface ClipboardResult {
  status: 'dispatched' | 'failed';
  copyStatus: 'not_written' | 'current' | 'superseded';
  code: string | null;
}

export type ClipboardChangedPayload =
  | number
  | {
    revision?: number;
    immediate?: boolean;
    id?: string;
    recordId?: string;
    recordIds?: string[];
    deleted?: boolean;
  }
  | null
  | undefined;

export interface ClipboardDeleteBatchResult {
  deletedIds: string[];
}

export function extractChangedRecordIds(payload: ClipboardChangedPayload): string[] {
  if (typeof payload !== 'object' || payload === null) return [];
  if (Array.isArray(payload.recordIds)) {
    return payload.recordIds.filter((id): id is string => typeof id === 'string' && id.length > 0);
  }
  if (typeof payload.recordId === 'string' && payload.recordId.length > 0) {
    return [payload.recordId];
  }
  if (typeof payload.id === 'string' && payload.id.length > 0) {
    return [payload.id];
  }
  return [];
}

export const initialSnapshot: AppSnapshot = {
  capabilities: { platform: 'other', nativeHistory: false, nativeChrome: false, nativeMaterial: false, enlargedPreview: false, globalShortcuts: false, selection: false, imageOcr: false, screenshotTranslation: false, appleTranslation: false, clipboardWrite: false, autoPaste: false, clipboardOpenTarget: false, clipboardDrag: false, launchAtLogin: false, menuBarToggle: false, menuBarRecentCopy: false, ignoredPasteboardTypes: false, excludedAppCandidates: false, accessibilityPermission: false, screenRecordingPermission: false, fullDiskAccessPermission: false, primaryModifier: 'control' },
  locale: 'en',
  appearance: 'system',
  theme: DEFAULT_THEME_ID,
  wallpapers: [],
  activeWallpaperId: null,
  windowOpacity: DEFAULT_WINDOW_OPACITY,
  windowPositionMode: 'mouse',
  launchAtLogin: true,
  showInMenuBar: false,
  menuBarIcon: 'hidden',
  showRecentCopyInMenuBar: false,
  shortcutsDisabled: false,
  translationEngine: 'edge',
  translationPreferences: {
    engine: 'edge',
    autoFallback: true,
    sourceLanguage: 'auto',
    primaryLanguage: 'en',
    secondaryLanguage: 'zh-CN',
    quickTranslateEnabled: true,
    screenshotTranslateEnabled: true,
    autofillSelectedText: true,
    windowPositionMode: 'center',
    resultOrder: [...DEFAULT_TRANSLATION_RESULT_ORDER],
    disabledShortcuts: [],
    shortcuts: defaultTranslationShortcuts('control'),
  },
  storageError: null,
  clipboardCaptureEnabled: true,
  clipboardRecordingTypes: { text: true, image: true, files: true },
  clipboardBinding: defaultClipboardBinding,
  clipboardShortcutEnabled: true,
  clipboardControls: {
    recordsOpenFocus: 'search',
    previewLines: { clipboard: 3 },
    imageHeight: 50,
    leftClickAction: 'clickPaste',
    middleClickAction: 'none',
    hoverPreviewEnabled: true,
    hoverPreviewDelayMs: 1000,
    linkPreviewEnabled: true,
    smartViews: { ...DEFAULT_SMART_VIEWS },
    promoteOnPaste: true,
    deleteConfirmPolicy: 'marked',
    keepSearchOnHide: true,
    keepFilterOnHide: true,
    clearOnQuit: false,
    showInvisibleCharacters: false,
    shortcuts: defaultClipboardShortcuts('control'),
  },
  bookmarkGroups: [],
  accessibility: false,
  screenRecording: false,
  fullDiskAccess: false,
  shortcutErrors: [],
  window: {
    recordsBrowsing: true,
    clipboardDetailId: null,
    clipboardDetailTranslate: false,
    clipboardDetailDerived: false,
    recordsSession: 0,
    recordsFocus: 0,
    standaloneTranslationVisible: true,
    clipboardVisible: false,
    clipboardDetailVisible: false,
    clipboardDetailSide: 'right',
    translationPinned: false,
    clipboardPinned: false,
    clipboardWidth: 380,
    clipboardDetailWidth: 500,
    translationWidth: 820,
    translationListWidth: 300,
    translationDetailWidth: 520,
    translationResizePane: 'detail',
    clipboardExtent: 0,
    rightExtent: 820,
  },
};
