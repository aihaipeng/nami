import type { MessageKey, Translate } from '../shared/i18n';

export type SettingsPageId =
  | 'general'
  | 'clipboard'
  | 'translation'
  | 'shortcuts'
  | 'privacy'
  | 'network'
  | 'storage';

export interface SettingsSearchEntry {
  key: string;
  page: SettingsPageId;
  sectionTitleKey: MessageKey;
  titleKey: MessageKey;
  titleArgs?: Readonly<Record<string, string>>;
  subtitleKey?: MessageKey;
  extraKeys?: readonly MessageKey[];
  keywords?: readonly string[];
  parentKey?: string;
}

export interface SettingsSearchResult {
  key: string;
  page: SettingsPageId;
  title: string;
  subtitle?: string;
  sectionTitle: string;
  pageTitle: string;
  parentKey?: string;
}

export function settingsPageTitleKey(page: SettingsPageId): MessageKey {
  switch (page) {
    case 'translation':
      return 'translationPage';
    case 'shortcuts':
      return 'shortcutsPage';
    case 'network':
      return 'networkPage';
    case 'storage':
      return 'storagePage';
    default:
      return page;
  }
}

export const SETTINGS_SEARCH_ENTRIES: readonly SettingsSearchEntry[] = [
  // General
  {
    key: 'general.locale',
    page: 'general',
    sectionTitleKey: 'settingsAppHeading',
    titleKey: 'interfaceLanguage',
  },
  {
    key: 'general.launchAtLogin',
    page: 'general',
    sectionTitleKey: 'settingsAppHeading',
    titleKey: 'launchAtLogin',
  },
  {
    key: 'general.showInMenuBar',
    page: 'general',
    sectionTitleKey: 'settingsAppHeading',
    titleKey: 'showInMenuBar',
    keywords: ['menu bar', 'menubar', 'tray', 'status bar', 'icon', '菜单栏', '托盘', '状态栏', '图标'],
  },
  {
    key: 'general.theme',
    page: 'general',
    sectionTitleKey: 'appearance',
    titleKey: 'theme',
    extraKeys: ['themePalette', 'appearance', 'appearanceSystem', 'appearanceLight', 'appearanceDark'],
  },

  // Clipboard — Capture
  {
    key: 'clipboard.captureEnabled',
    page: 'clipboard',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardRecordingEnabled',
  },
  {
    key: 'clipboard.typeText',
    page: 'clipboard',
    sectionTitleKey: 'capture',
    titleKey: 'text',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.typeImage',
    page: 'clipboard',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardImages',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.typeFiles',
    page: 'clipboard',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardFiles',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.maxTextSize',
    page: 'clipboard',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardMaxTextSize',
    subtitleKey: 'clipboardMaxTextSizeHelp',
  },
  {
    key: 'clipboard.maxImageSize',
    page: 'clipboard',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardMaxImageSize',
    subtitleKey: 'clipboardMaxImageSizeHelp',
  },

  // Clipboard — Paste & Actions
  {
    key: 'clipboard.pasteFormat',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardPasteFormat',
    extraKeys: ['clipboardPasteOriginal', 'clipboardPastePlain'],
  },
  {
    key: 'clipboard.promoteOnPaste',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardPromoteOnPaste',
  },
  {
    key: 'clipboard.deleteConfirmPolicy',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardDeleteConfirmPolicy',
    extraKeys: ['clipboardDeleteConfirmMarked', 'clipboardDeleteConfirmAlways', 'clipboardDeleteConfirmNever'],
  },
  {
    key: 'clipboard.soundFeedback',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardSoundFeedback',
  },
  {
    key: 'clipboard.leftClickAction',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardLeftClickAction',
    extraKeys: [
      'clipboardLeftClickPaste',
      'clipboardLeftDoubleClickPaste',
      'clipboardLeftClickCopy',
      'clipboardLeftDoubleClickCopy',
    ],
  },
  {
    key: 'clipboard.middleClickAction',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardMiddleClickAction',
    extraKeys: ['clipboardMouseActionPaste', 'clipboardMouseActionCopy', 'clipboardMouseActionToggleDetail'],
  },

  // Clipboard — Display & Preview
  {
    key: 'clipboard.windowPosition',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'windowPosition',
    extraKeys: ['windowPositionLast', 'windowPositionCenter', 'windowPositionMouse', 'windowPositionCursor'],
  },
  {
    key: 'clipboard.imageHeight',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardImageHeight',
  },
  {
    key: 'clipboard.showInvisibleCharacters',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardShowInvisibleCharacters',
    subtitleKey: 'clipboardShowInvisibleCharactersSubtitle',
  },
  {
    key: 'clipboard.autoPreview',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardAutoPreview',
  },
  {
    key: 'clipboard.previewDelay',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardPreviewDelay',
    parentKey: 'clipboard.autoPreview',
  },
  {
    key: 'clipboard.linkPreviews',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardLinkPreviews',
    subtitleKey: 'clipboardLinkPreviewsSubtitle',
  },

  // Clipboard — Window & Search
  {
    key: 'clipboard.openFocus',
    page: 'clipboard',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'recordsOpenFocus',
    extraKeys: ['recordsFocusSearch', 'recordsFocusList'],
  },
  {
    key: 'clipboard.searchRule',
    page: 'clipboard',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'clipboardSearchRule',
    extraKeys: ['clipboardSearchExact', 'clipboardSearchFuzzy', 'clipboardSearchRegex', 'clipboardSearchMixed'],
  },
  {
    key: 'clipboard.keepSearchOnHide',
    page: 'clipboard',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'clipboardKeepSearchOnHide',
  },
  {
    key: 'clipboard.keepFilterOnHide',
    page: 'clipboard',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'clipboardKeepFilterOnHide',
  },

  // Translation
  {
    key: 'translation.engine',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'settingsService',
  },
  {
    key: 'translation.autoFallback',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'translationAutoFallback',
    keywords: ['fallback', 'retry', 'auto fallback', '回退', '自动回退', '重试', '切换引擎'],
  },
  {
    key: 'translation.sourceLanguage',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'settingsSource',
    extraKeys: ['autoDetect'],
  },
  {
    key: 'translation.primaryLanguage',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'settingsPrimary',
  },
  {
    key: 'translation.secondaryLanguage',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'settingsSecondary',
    extraKeys: ['noneOption'],
  },
  {
    key: 'translation.appleLanguages',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'appleTranslateLanguages',
    subtitleKey: 'appleTranslateLanguagesSubtitle',
    extraKeys: ['openTranslationLanguages'],
  },
  {
    key: 'translation.quickTranslateEnabled',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'quickTranslate',
    extraKeys: ['enableQuickTranslate'],
    keywords: ['quick translate', 'selection', '快速翻译', '选字翻译', '划词翻译'],
  },
  {
    key: 'translation.windowPosition',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'windowPosition',
    extraKeys: ['windowPositionLast', 'windowPositionCenter', 'windowPositionMouse', 'windowPositionCursor'],
  },
  {
    key: 'translation.autofillSelectedText',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'autofillSelectedText',
    keywords: ['autofill', 'selection', 'selected text', '自动填充', '所选文本', '划词', '选字'],
  },
  {
    key: 'translation.accessibility',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'accessibility',
    subtitleKey: 'quickTranslatePermissionNote',
    parentKey: 'translation.quickTranslateEnabled',
  },

  // Shortcuts
  {
    key: 'shortcuts.globalClipboard',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupGlobal',
    titleKey: 'clipboardOpenHistory',
  },
  {
    key: 'shortcuts.openTranslation',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupGlobal',
    titleKey: 'quickTranslate',
  },
  {
    key: 'shortcuts.screenshotTranslation',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupGlobal',
    titleKey: 'screenshotTranslate',
    keywords: ['screenshot', 'capture', 'ocr', 'image', '截图', '框选', '截图翻译', '识图'],
  },
  {
    key: 'shortcuts.closeWindow',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'hideWindow',
  },
  {
    key: 'shortcuts.focusSearch',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'focusSearch',
  },
  {
    key: 'shortcuts.switchItem',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'switchItem',
  },
  {
    key: 'shortcuts.pin',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'pinWindow',
  },
  {
    key: 'shortcuts.showShortcuts',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'showShortcuts',
  },
  {
    key: 'shortcuts.openSettings',
    page: 'shortcuts',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'openSettings',
  },
  {
    key: 'shortcuts.pastePlain',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPastePlain',
    keywords: ['plain text', 'file paths', 'ocr', '纯文本', '去格式', '文件路径', '识别文字'],
  },
  {
    key: 'shortcuts.translate',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'translation',
  },
  {
    key: 'shortcuts.pinRecord',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPin',
  },
  {
    key: 'shortcuts.favorite',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutFavorite',
  },
  {
    key: 'shortcuts.delete',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutDelete',
  },
  {
    key: 'shortcuts.clipboardPaste',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardMenuPaste',
    keywords: ['paste', 'enter', '粘贴', '粘贴选中项', '回车'],
  },
  {
    key: 'shortcuts.clipboardCopy',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'copy',
  },
  {
    key: 'shortcuts.quickPaste',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardQuickPaste',
    titleArgs: { count: '10' },
  },
  {
    key: 'shortcuts.preview',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPreview',
  },
  {
    key: 'shortcuts.openTarget',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutOpenTarget',
  },
  {
    key: 'shortcuts.note',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'toggleRecordNote',
  },
  {
    key: 'shortcuts.openFilterMenu',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'openFilterMenu',
  },
  {
    key: 'shortcuts.switchCategory',
    page: 'shortcuts',
    sectionTitleKey: 'clipboard',
    titleKey: 'switchCategory',
  },
  {
    key: 'shortcuts.quickTranslatePaste',
    page: 'shortcuts',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'clipboardMenuPaste',
    keywords: ['paste', 'enter', '粘贴', '粘贴译文', '回车'],
  },
  {
    key: 'shortcuts.quickTranslateCopy',
    page: 'shortcuts',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'copy',
  },
  {
    key: 'shortcuts.switchTranslationService',
    page: 'shortcuts',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'switchTranslationService',
    keywords: ['tab', 'service', 'engine', 'translation', '切换翻译服务', '翻译引擎', '翻译服务'],
  },
  {
    key: 'shortcuts.switchLanguage',
    page: 'shortcuts',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'switchLanguage',
    keywords: ['language', 'switch language', '切换语言', '语言', 'cmd+o', 'ctrl+o'],
  },

  // Privacy
  {
    key: 'privacy.accessibility',
    page: 'privacy',
    sectionTitleKey: 'systemPermission',
    titleKey: 'accessibility',
    subtitleKey: 'required',
  },
  {
    key: 'privacy.ignoreSecrets',
    page: 'privacy',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoreSecrets',
    subtitleKey: 'clipboardIgnoreSecretsNote',
  },
  {
    key: 'privacy.ignoreUniversal',
    page: 'privacy',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoreUniversal',
    subtitleKey: 'clipboardIgnoreUniversalNote',
  },
  {
    key: 'privacy.excludedApps',
    page: 'privacy',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardExcludedAppsHeading',
    subtitleKey: 'clipboardExcludedAppsDescription',
  },
  {
    key: 'privacy.ignoredTypes',
    page: 'privacy',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoredTypesHeading',
    subtitleKey: 'clipboardIgnoredTypesNote',
  },
  {
    key: 'privacy.ignoredRegex',
    page: 'privacy',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoredRegexHeading',
    subtitleKey: 'clipboardIgnoredRegexNote',
  },

  // Network
  {
    key: 'network.proxyEnabled',
    page: 'network',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'useCustomProxy',
  },
  {
    key: 'network.proxyServer',
    page: 'network',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyServer',
    extraKeys: ['proxyProtocol', 'proxyHost', 'proxyPort'],
  },
  {
    key: 'network.proxyScopeTranslation',
    page: 'network',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeTranslation',
    extraKeys: ['proxyScope'],
  },
  {
    key: 'network.proxyScopeLinkPreview',
    page: 'network',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeLinkPreview',
    extraKeys: ['proxyScope'],
  },

  // Storage
  {
    key: 'storage.usage',
    page: 'storage',
    sectionTitleKey: 'storageUsageHeading',
    titleKey: 'clipboardStorageUsed',
    subtitleKey: 'clipboardStorageUsedHelp',
    extraKeys: ['clipboardManualCleanup'],
  },
  {
    key: 'storage.retentionPeriod',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'clipboardHistoryAge',
    subtitleKey: 'clipboardHistoryAgeHelp',
  },
  {
    key: 'storage.historyLimit',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'clipboardHistoryLimit',
    subtitleKey: 'clipboardHistoryLimitHelp',
  },
  {
    key: 'storage.storageLimit',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'clipboardStorageLimit',
    subtitleKey: 'clipboardStorageLimitHelp',
  },
  {
    key: 'storage.cleanupInterval',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'storageAutoCleanupInterval',
    subtitleKey: 'storageAutoCleanupIntervalHelp',
  },
  {
    key: 'storage.clearOnQuit',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'clipboardClearOnQuit',
  },
  {
    key: 'storage.clearSystemClipboard',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'clipboardClearSystemClipboard',
  },
  {
    key: 'storage.backup',
    page: 'storage',
    sectionTitleKey: 'backupAndMigration',
    titleKey: 'backupLocalLabel',
    subtitleKey: 'backupLocalDescription',
    extraKeys: ['backupExport', 'backupImport'],
  },
  {
    key: 'storage.dataDir',
    page: 'storage',
    sectionTitleKey: 'storageLocationHeading',
    titleKey: 'storageDataDir',
    subtitleKey: 'storageDataDirSubtitle',
  },
  {
    key: 'storage.logDir',
    page: 'storage',
    sectionTitleKey: 'storageLocationHeading',
    titleKey: 'storageLogDir',
    subtitleKey: 'storageLogDirDescription',
  },
] as const;

function scoreMatch(
  tokens: readonly string[],
  title: string,
  subtitle: string,
  extraText: string,
  sectionTitle: string,
  pageTitle: string,
): number | null {
  const titleLower = title.toLowerCase();
  const subtitleLower = subtitle.toLowerCase();
  const extraLower = extraText.toLowerCase();
  const sectionLower = sectionTitle.toLowerCase();
  const pageLower = pageTitle.toLowerCase();
  const combined = `${titleLower}\n${subtitleLower}\n${extraLower}\n${sectionLower}\n${pageLower}`;

  for (const token of tokens) {
    if (!combined.includes(token)) return null;
  }

  let score = 0;
  const fullQuery = tokens.join(' ');
  if (titleLower === fullQuery) score += 100;
  else if (titleLower.startsWith(fullQuery)) score += 70;
  else if (titleLower.includes(fullQuery)) score += 50;

  for (const token of tokens) {
    if (titleLower.includes(token)) score += 20;
    else if (subtitleLower.includes(token)) score += 10;
    else if (extraLower.includes(token)) score += 6;
    else if (sectionLower.includes(token)) score += 4;
    else if (pageLower.includes(token)) score += 2;
  }

  return score;
}

export function searchSettingsIndex(query: string, t: Translate): SettingsSearchResult[] {
  const normalized = query.trim().toLowerCase();
  if (!normalized) return [];
  const tokens = normalized.split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return [];

  const scored: { result: SettingsSearchResult; score: number; order: number }[] = [];

  for (let index = 0; index < SETTINGS_SEARCH_ENTRIES.length; index += 1) {
    const entry = SETTINGS_SEARCH_ENTRIES[index];
    let title = t(entry.titleKey);
    if (entry.titleArgs) {
      for (const [arg, value] of Object.entries(entry.titleArgs)) {
        title = title.replace(`{${arg}}`, value);
      }
    }
    const subtitle = entry.subtitleKey ? t(entry.subtitleKey) : undefined;
    const sectionTitle = t(entry.sectionTitleKey);
    const pageTitle = t(settingsPageTitleKey(entry.page));
    const extras = (entry.extraKeys ?? []).map((key) => t(key)).join('\n');
    const keywords = (entry.keywords ?? []).join('\n');
    const extraText = [extras, keywords].filter(Boolean).join('\n');

    const score = scoreMatch(tokens, title, subtitle ?? '', extraText, sectionTitle, pageTitle);
    if (score === null) continue;

    scored.push({
      result: {
        key: entry.key,
        page: entry.page,
        title,
        subtitle,
        sectionTitle,
        pageTitle,
        ...(entry.parentKey ? { parentKey: entry.parentKey } : {}),
      },
      score,
      order: index,
    });
  }

  scored.sort((left, right) => right.score - left.score || left.order - right.order);
  return scored.map((item) => item.result);
}
