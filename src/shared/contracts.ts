import type { CatalogLanguage, TranslationEngine } from './languages';
import { defaultClipboardShortcuts, type ClipboardControls } from './clipboardShortcuts';
import { defaultClipboardBinding, defaultTranslationShortcuts, type KeyBinding, type ShortcutAction, type TranslationShortcuts } from './shortcuts';

export type Locale = 'system' | 'zh-CN' | 'en';
export type AppearanceMode = 'system' | 'light' | 'dark';
export type WindowPositionMode = 'lastPosition' | 'center' | 'mouse' | 'cursor';
export type Region = 'translation' | 'clipboard' | 'settings';
export type WindowTarget = Region;
export type TranslationScope = 'standalone' | 'clipboard';
export const SPEECH_RATES = ['0.75', '0.9', '1.0', '1.15', '1.3', '1.5'] as const;
export type SpeechRate = (typeof SPEECH_RATES)[number];
export const MAX_SPEECH_UTF16_LEN = 100_000;
export type SpeechTab = 'source' | 'primary' | 'secondary' | 'detail';

export interface SpeechState {
  speaking: boolean;
  scope: TranslationScope | null;
  recordId: string | null;
  tab: SpeechTab | null;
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
  recordsSession?: number;
  recordsFocus?: number;
  standaloneFocus?: number;
  standaloneTranslationVisible: boolean;
  clipboardVisible: boolean;
  clipboardDetailVisible: boolean;
  translationPinned: boolean;
  clipboardPinned: boolean;
  clipboardWidth: number;
  clipboardDetailWidth: number;
  translationWidth: number;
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
  appleTranslation: boolean;
  speech: boolean;
  clipboardWrite: boolean;
  autoPaste: boolean;
  clipboardOpenTarget: boolean;
  clipboardDrag: boolean;
  localBackup: boolean;
  storageLocations: boolean;
  launchAtLogin: boolean;
  accessibilityPermission: boolean;
  primaryModifier: 'meta' | 'control';
}

export interface TranslationPreferences {
  engine: TranslationEngine;
  sourceLanguage: string;
  primaryLanguage: string;
  secondaryLanguage: string;
  proxyUrl: string;
  proxyEnabled: boolean;
  selectionEnabled: boolean;
  speechRate: SpeechRate;
  disabledShortcuts: ShortcutAction[];
  shortcuts: TranslationShortcuts;
}

export function translationShortcutEnabled(preferences: TranslationPreferences, action: ShortcutAction) {
  return action === 'selection' ? preferences.selectionEnabled : !preferences.disabledShortcuts.includes(action);
}

export interface AppSnapshot {
  capabilities: PlatformCapabilities;
  locale: Locale;
  appearance: AppearanceMode;
  windowPositionMode: WindowPositionMode;
  launchAtLogin: boolean;
  translationEngine: TranslationEngine;
  translationPreferences: TranslationPreferences;
  appleLanguages?: CatalogLanguage[];
  storageError: string | null;
  clipboardCaptureEnabled: boolean;
  clipboardRecordingTypes: { text: boolean; image: boolean; files: boolean };
  clipboardBinding: KeyBinding | null;
  clipboardShortcutEnabled: boolean;
  clipboardControls: ClipboardControls;
  initialSettingsPage?: string;
  accessibility: boolean;
  shortcutErrors: string[];
  window: WindowState;
}

export interface ClipboardResult {
  status: 'dispatched' | 'failed';
  copyStatus: 'not_written' | 'current' | 'superseded';
  code: string | null;
}

export const initialSnapshot: AppSnapshot = {
  capabilities: { platform: 'other', nativeHistory: false, nativeChrome: false, nativeMaterial: false, selection: false, imageOcr: false, appleTranslation: false, speech: false, clipboardWrite: false, autoPaste: false, clipboardOpenTarget: false, clipboardDrag: false, localBackup: false, storageLocations: false, launchAtLogin: false, accessibilityPermission: false, primaryModifier: 'control' },
  locale: 'en',
  appearance: 'system',
  windowPositionMode: 'lastPosition',
  launchAtLogin: false,
  translationEngine: 'edge',
  translationPreferences: {
    engine: 'edge',
    sourceLanguage: 'auto',
    primaryLanguage: 'en',
    secondaryLanguage: 'zh-CN',
    proxyUrl: '',
    proxyEnabled: false,
    selectionEnabled: true,
    speechRate: '1.0',
    disabledShortcuts: [],
    shortcuts: defaultTranslationShortcuts('control'),
  },
  storageError: null,
  clipboardCaptureEnabled: false,
  clipboardRecordingTypes: { text: true, image: true, files: true },
  clipboardBinding: defaultClipboardBinding,
  clipboardShortcutEnabled: true,
  clipboardControls: { recordsOpenFocus: 'list', previewLines: { clipboard: 3 }, imageHeight: 64, hoverPreviewEnabled: false, hoverPreviewDelayMs: 1000, linkPreviewEnabled: true, faviconProvider: 'direct', shortcuts: defaultClipboardShortcuts('control') },
  accessibility: false,
  shortcutErrors: [],
  window: {
    recordsBrowsing: true,
    clipboardDetailId: null,
    clipboardDetailTranslate: false,
    recordsSession: 0,
    recordsFocus: 0,
    standaloneTranslationVisible: true,
    clipboardVisible: false,
    clipboardDetailVisible: false,
    translationPinned: false,
    clipboardPinned: false,
    clipboardWidth: 360,
    clipboardDetailWidth: 480,
    translationWidth: 760,
    clipboardExtent: 0,
    rightExtent: 760,
  },
};
