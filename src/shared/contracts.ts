import type { CatalogLanguage, TranslationEngine } from './languages';
import { defaultClipboardShortcuts, type ClipboardControls, type ClipboardLeftClickAction, type ClipboardMiddleClickAction, type DeleteConfirmPolicy } from './clipboardShortcuts';
import type { BookmarkGroup } from './bookmarks';
import { defaultClipboardBinding, defaultTranslationShortcuts, type KeyBinding, type ShortcutAction, type TranslationShortcuts } from './shortcuts';
import { DEFAULT_THEME_ID } from 'virtual:nami-themes';
import type { ThemeId } from '../themes/schema';

export type { ThemeId, DeleteConfirmPolicy };
export type Locale = 'zh-CN' | 'en';
export type AppearanceMode = 'system' | 'light' | 'dark';
export type WindowPositionMode = 'lastPosition' | 'center' | 'mouse' | 'cursor';
export type ClipboardDetailSide = 'right' | 'left';
export type Region = 'translation' | 'clipboard' | 'settings';
export type WindowTarget = Region;
export type TranslationScope = 'standalone' | 'clipboard';
export type TranslationLane = 'all' | 'primary' | 'secondary';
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
  clipboardDetailPreview?: boolean;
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
  selection: boolean;
  imageOcr: boolean;
  screenshotTranslation: boolean;
  appleTranslation: boolean;
  clipboardWrite: boolean;
  autoPaste: boolean;
  clipboardOpenTarget: boolean;
  clipboardDrag: boolean;
  localBackup: boolean;
  storageLocations: boolean;
  launchAtLogin: boolean;
  menuBarToggle: boolean;
  accessibilityPermission: boolean;
  soundFeedback: boolean;
  primaryModifier: 'meta' | 'control';
}

export interface ProxyScopes {
  translation: boolean;
  linkPreview: boolean;
}

export const defaultProxyScopes: ProxyScopes = {
  translation: true,
  linkPreview: true,
};

export interface TranslationPreferences {
  engine: TranslationEngine;
  autoFallback?: boolean;
  sourceLanguage: string;
  primaryLanguage: string;
  secondaryLanguage: string;
  proxyUrl: string;
  proxyEnabled: boolean;
  proxyScopes?: ProxyScopes;
  quickTranslateEnabled: boolean;
  screenshotTranslateEnabled?: boolean;
  autofillSelectedText: boolean;
  windowPositionMode?: WindowPositionMode;
  disabledShortcuts: ShortcutAction[];
  shortcuts: TranslationShortcuts;
}

export function translationShortcutEnabled(preferences: TranslationPreferences, action: ShortcutAction) {
  if (action === 'openTranslation') return preferences.quickTranslateEnabled;
  if (action === 'screenshotTranslation') return preferences.screenshotTranslateEnabled ?? true;
  return !preferences.disabledShortcuts.includes(action);
}

export interface AppSnapshot {
  capabilities: PlatformCapabilities;
  locale: Locale;
  appearance: AppearanceMode;
  theme: ThemeId;
  windowPositionMode: WindowPositionMode;
  launchAtLogin: boolean;
  showInMenuBar: boolean;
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
  shortcutErrors: string[];
  window: WindowState;
}

export type ClipboardBehaviorSetParams =
  | { pasteAsPlainText: boolean }
  | { hoverPreviewEnabled: boolean }
  | { hoverPreviewDelayMs: number }
  | { leftClickAction: ClipboardLeftClickAction }
  | { middleClickAction: ClipboardMiddleClickAction }
  | { promoteOnPaste: boolean }
  | { deleteConfirmPolicy: DeleteConfirmPolicy }
  | { keepSearchOnHide: boolean }
  | { keepFilterOnHide: boolean }
  | { clearOnQuit: boolean }
  | { clearSystemClipboardOnHistoryClear: boolean }
  | { soundFeedbackEnabled: boolean }
  | { showInvisibleCharacters: boolean };

export interface ClipboardResult {
  status: 'dispatched' | 'failed';
  copyStatus: 'not_written' | 'current' | 'superseded';
  code: string | null;
}

export const initialSnapshot: AppSnapshot = {
  capabilities: { platform: 'other', nativeHistory: false, nativeChrome: false, nativeMaterial: false, selection: false, imageOcr: false, screenshotTranslation: false, appleTranslation: false, clipboardWrite: false, autoPaste: false, clipboardOpenTarget: false, clipboardDrag: false, localBackup: false, storageLocations: false, launchAtLogin: false, menuBarToggle: false, accessibilityPermission: false, soundFeedback: false, primaryModifier: 'control' },
  locale: 'en',
  appearance: 'system',
  theme: DEFAULT_THEME_ID,
  windowPositionMode: 'mouse',
  launchAtLogin: true,
  showInMenuBar: true,
  translationEngine: 'edge',
  translationPreferences: {
    engine: 'edge',
    autoFallback: true,
    sourceLanguage: 'auto',
    primaryLanguage: 'en',
    secondaryLanguage: 'zh-CN',
    proxyUrl: '',
    proxyEnabled: false,
    proxyScopes: { translation: true, linkPreview: true },
    quickTranslateEnabled: true,
    screenshotTranslateEnabled: true,
    autofillSelectedText: true,
    windowPositionMode: 'center',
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
    promoteOnPaste: true,
    deleteConfirmPolicy: 'marked',
    keepSearchOnHide: true,
    keepFilterOnHide: true,
    clearOnQuit: false,
    clearSystemClipboardOnHistoryClear: false,
    soundFeedbackEnabled: false,
    showInvisibleCharacters: false,
    shortcuts: defaultClipboardShortcuts('control'),
  },
  bookmarkGroups: [],
  accessibility: false,
  shortcutErrors: [],
  window: {
    recordsBrowsing: true,
    clipboardDetailId: null,
    clipboardDetailTranslate: false,
    clipboardDetailPreview: false,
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
