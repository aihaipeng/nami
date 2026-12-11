import type { MessageKey, Translate } from '../shared/i18n';

export type SettingsPageId =
  | 'general'
  | 'clipboard'
  | 'translation'
  | 'shortcuts'
  | 'storage'
  | 'system';

export type ClipboardSubTabId = 'behavior' | 'capture';
export type ShortcutDisclosureGroupId = 'window' | 'clipboard' | 'quickTranslate';

export interface SettingsSearchEntry {
  key: string;
  page: SettingsPageId;
  subTab?: ClipboardSubTabId;
  disclosureGroup?: ShortcutDisclosureGroupId;
  sectionTitleKey: MessageKey;
  titleKey: MessageKey;
  titleArgs?: Readonly<Record<string, string>>;
  subtitleKey?: MessageKey;
  extraKeys?: readonly MessageKey[];
  keywords?: readonly string[];
  parentKey?: string;
  secondary?: boolean;
}

export interface SettingsSearchResult {
  key: string;
  page: SettingsPageId;
  subTab?: ClipboardSubTabId;
  disclosureGroup?: ShortcutDisclosureGroupId;
  title: string;
  subtitle?: string;
  matchHint?: string;
  sectionTitle: string;
  pageTitle: string;
  parentKey?: string;
  secondary?: boolean;
}

export interface SettingsSearchSectionGroup {
  sectionTitle: string;
  items: SettingsSearchResult[];
}

export interface SettingsSearchPageGroup {
  key: `page.${SettingsPageId}`;
  page: SettingsPageId;
  pageTitle: string;
  pageMatched: boolean;
  sections: SettingsSearchSectionGroup[];
}

interface SettingsPageSearchEntry {
  page: SettingsPageId;
  keywords: readonly string[];
}

const SETTINGS_PAGE_ENTRIES: readonly SettingsPageSearchEntry[] = [
  { page: 'general', keywords: ['general', 'about', 'appearance', 'theme', '通用', '关于', '外观', '主题'] },
  { page: 'clipboard', keywords: ['clipboard', 'ignore', 'privacy', 'exclude', 'blocklist', '剪贴板', '粘贴板', '忽略', '隐私'] },
  { page: 'translation', keywords: ['translation', 'translate', '翻译'] },
  { page: 'shortcuts', keywords: ['shortcuts', 'hotkey', 'hotkeys', 'keybinding', 'keyboard', '快捷键', '热键', '键盘'] },
  { page: 'storage', keywords: ['storage', 'backup', 'retention', 'cleanup', '存储', '备份', '清理'] },
  { page: 'system', keywords: ['system', 'network', 'proxy', 'permission', 'permissions', 'diagnostics', 'log', 'logs', '系统', '网络', '代理', '权限', '诊断', '日志'] },
];

export function settingsPageTitleKey(page: SettingsPageId): MessageKey {
  switch (page) {
    case 'translation':
      return 'translationPage';
    case 'shortcuts':
      return 'shortcutsPage';
    case 'storage':
      return 'storagePage';
    case 'system':
      return 'systemPage';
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
    keywords: ['lunar', 'nebula', 'fjord', 'moss', 'sakura', 'dune', '月影', '星云', '峡湾', '苔原', '初樱', '沙丘'],
  },
  {
    key: 'general.version',
    page: 'general',
    sectionTitleKey: 'settingsAboutHeading',
    titleKey: 'settingsVersionLabel',
    keywords: ['version', 'about', 'nami', '版本', '关于'],
  },
  {
    key: 'general.github',
    page: 'general',
    sectionTitleKey: 'settingsAboutHeading',
    titleKey: 'settingsGithub',
    extraKeys: ['settingsOpenAction'],
    keywords: ['github', 'repo', 'repository', 'source', 'open source', 'aihaipeng', 'nami', '仓库', '源码', '开源'],
  },

  // Clipboard — Behavior & Display: Paste & Actions
  {
    key: 'clipboard.pasteFormat',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardPasteFormat',
    extraKeys: ['clipboardPasteOriginal', 'clipboardPastePlain'],
  },
  {
    key: 'clipboard.promoteOnPaste',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardPromoteOnPaste',
    keywords: ['promote', 'top', 'pin', '置顶', '顶部'],
  },
  {
    key: 'clipboard.deleteConfirmPolicy',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardDeleteConfirmPolicy',
    extraKeys: ['clipboardDeleteConfirmMarked', 'clipboardDeleteConfirmAlways', 'clipboardDeleteConfirmNever'],
  },
  {
    key: 'clipboard.leftClickAction',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardLeftClickAction',
    extraKeys: [
      'clipboardLeftClickPaste',
      'clipboardLeftDoubleClickPaste',
      'clipboardLeftClickCopy',
      'clipboardLeftDoubleClickCopy',
      'clipboardMouseActionNone',
    ],
  },
  {
    key: 'clipboard.middleClickAction',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardMiddleClickAction',
    extraKeys: [
      'clipboardMouseActionPaste',
      'clipboardMouseActionCopy',
      'clipboardMouseActionToggleDetail',
      'clipboardMouseActionNone',
    ],
  },

  // Clipboard — Behavior & Display: Window & Search
  {
    key: 'clipboard.windowPosition',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'windowPosition',
    extraKeys: ['windowPositionLast', 'windowPositionCenter', 'windowPositionMouse', 'windowPositionCursor'],
  },
  {
    key: 'clipboard.openFocus',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'recordsOpenFocus',
    extraKeys: ['recordsFocusSearch', 'recordsFocusList'],
  },
  {
    key: 'clipboard.searchRule',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'clipboardSearchRule',
    extraKeys: ['clipboardSearchExact', 'clipboardSearchFuzzy', 'clipboardSearchRegex', 'clipboardSearchMixed'],
  },
  {
    key: 'clipboard.keepSearchOnHide',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'clipboardKeepSearchOnHide',
  },
  {
    key: 'clipboard.keepFilterOnHide',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'clipboardKeepFilterOnHide',
  },

  // Clipboard — Behavior & Display: Display & Preview
  {
    key: 'clipboard.imageHeight',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardImageHeight',
    subtitleKey: 'clipboardImageHeightHelp',
  },
  {
    key: 'clipboard.autoPreview',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardAutoPreview',
    subtitleKey: 'clipboardAutoPreviewSubtitle',
  },
  {
    key: 'clipboard.previewDelay',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardPreviewDelay',
    subtitleKey: 'clipboardPreviewDelayHelp',
  },
  {
    key: 'clipboard.showInvisibleCharacters',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardShowInvisibleCharacters',
    subtitleKey: 'clipboardShowInvisibleCharactersSubtitle',
  },
  {
    key: 'clipboard.linkPreviews',
    page: 'clipboard',
    subTab: 'behavior',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardLinkPreviews',
    subtitleKey: 'clipboardLinkPreviewsSubtitle',
  },

  // Clipboard — Capture & Ignore: Capture
  {
    key: 'clipboard.captureEnabled',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardRecordingEnabled',
  },
  {
    key: 'clipboard.typeText',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'text',
    subtitleKey: 'clipboardCaptureTextSubtitle',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.typeImage',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardImages',
    subtitleKey: 'clipboardCaptureImageSubtitle',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.typeFiles',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardFiles',
    subtitleKey: 'clipboardCaptureFilesSubtitle',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.autoImageOcr',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardAutoImageOcr',
    subtitleKey: 'clipboardAutoImageOcrHelp',
    keywords: ['ocr', 'image text', 'extract', 'index', 'recognize', '识图', '图片文本', '自动获取', '索引', '文字识别'],
  },
  {
    key: 'clipboard.maxTextSize',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardMaxTextSize',
    subtitleKey: 'clipboardMaxTextSizeHelp',
  },
  {
    key: 'clipboard.maxImageSize',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardMaxImageSize',
    subtitleKey: 'clipboardMaxImageSizeHelp',
  },

  // Clipboard — Capture & Ignore: Ignore Rules
  {
    key: 'clipboard.ignoreSecrets',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoreSecrets',
    subtitleKey: 'clipboardIgnoreSecretsNote',
    keywords: ['privacy', 'ignore', 'secrets', 'password', 'jwt', 'ssh', 'api key', '隐私', '忽略', '敏感', '密码'],
  },
  {
    key: 'clipboard.excludedApps',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardExcludedAppsHeading',
    keywords: ['privacy', 'ignore', 'exclude', 'app', '隐私', '忽略', '排除应用', '忽略应用'],
  },
  {
    key: 'clipboard.ignoredTypes',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoredTypesHeading',
    keywords: ['privacy', 'ignore', 'type', 'pasteboard', 'universal', 'handoff', '1password', '隐私', '忽略', '剪贴板类型', '通用剪贴板'],
  },
  {
    key: 'clipboard.ignoredRegex',
    page: 'clipboard',
    subTab: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoredRegexHeading',
    subtitleKey: 'clipboardIgnoredRegexNote',
    keywords: ['privacy', 'ignore', 'regex', 'pattern', '隐私', '忽略', '正则'],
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
    subtitleKey: 'translationAutoFallbackSubtitle',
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
  },
  {
    key: 'translation.appleLanguages',
    page: 'translation',
    sectionTitleKey: 'settingsServiceAndLanguages',
    titleKey: 'appleTranslateLanguages',
    subtitleKey: 'appleTranslateLanguagesSubtitle',
    extraKeys: ['openTranslationLanguages'],
    parentKey: 'translation.engine',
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
    keywords: ['autofill', 'selection', 'selected text', 'selection translate', '自动填充', '所选文本', '划词', '划词翻译', '选字'],
  },
  {
    key: 'translation.accessibility',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'accessibility',
    subtitleKey: 'quickTranslatePermissionNote',
    parentKey: 'translation.quickTranslateEnabled',
    secondary: true,
  },
  {
    key: 'translation.screenshotTranslateEnabled',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'screenshotTranslate',
    keywords: ['screenshot', 'capture', 'ocr', 'image', '截图', '框选', '截图翻译', '识图'],
  },
  {
    key: 'translation.screenRecording',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'screenRecording',
    subtitleKey: 'screenshotTranslatePermissionNote',
    parentKey: 'translation.screenshotTranslateEnabled',
    secondary: true,
  },
  {
    key: 'translation.resultOrder',
    page: 'translation',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'translationResultOrder',
    subtitleKey: 'translationResultOrderSubtitle',
    extraKeys: ['translateTabPrimary', 'translateTabSecondary', 'translateTabSource', 'clipboardImage'],
    keywords: ['order', 'sort', 'reorder', 'focus', '排列', '排序', '聚焦'],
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
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'hideWindow',
  },
  {
    key: 'shortcuts.focusSearch',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'focusSearch',
  },
  {
    key: 'shortcuts.switchItem',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'switchItem',
  },
  {
    key: 'shortcuts.pin',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'pinWindow',
  },
  {
    key: 'shortcuts.showShortcuts',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'showShortcuts',
  },
  {
    key: 'shortcuts.openSettings',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'openSettings',
  },
  {
    key: 'shortcuts.pastePlain',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPastePlain',
    keywords: ['plain text', 'file paths', 'ocr', '纯文本', '去格式', '文件路径', '识别文字'],
  },
  {
    key: 'shortcuts.translate',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'translation',
  },
  {
    key: 'shortcuts.pinRecord',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPin',
  },
  {
    key: 'shortcuts.favorite',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutFavorite',
  },
  {
    key: 'shortcuts.delete',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutDelete',
  },
  {
    key: 'shortcuts.clipboardPaste',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardMenuPaste',
    keywords: ['paste', 'enter', '粘贴', '粘贴选中项', '回车'],
  },
  {
    key: 'shortcuts.clipboardCopy',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'copy',
  },
  {
    key: 'shortcuts.quickPaste',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardQuickPaste',
    titleArgs: { count: '10' },
  },
  {
    key: 'shortcuts.preview',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPreview',
  },
  {
    key: 'shortcuts.openTarget',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutOpenTarget',
  },
  {
    key: 'shortcuts.note',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'toggleRecordNote',
  },
  {
    key: 'shortcuts.openFilterMenu',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'openFilterMenu',
  },
  {
    key: 'shortcuts.switchCategory',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'switchCategory',
  },
  {
    key: 'shortcuts.quickTranslatePaste',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'clipboardMenuPaste',
    keywords: ['paste', 'enter', '粘贴', '粘贴译文', '回车'],
  },
  {
    key: 'shortcuts.quickTranslateCopy',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'copy',
  },
  {
    key: 'shortcuts.switchTranslationService',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'switchTranslationService',
    keywords: ['shift+tab', 'tab', 'service', 'engine', 'translation', '切换翻译服务', '翻译引擎', '翻译服务'],
  },
  {
    key: 'shortcuts.switchLanguage',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'switchLanguage',
    keywords: ['tab', 'language', 'switch language', '切换语言', '语言'],
  },

  // Storage & Backup
  {
    key: 'storage.usage',
    page: 'storage',
    sectionTitleKey: 'storageUsageCleanupHeading',
    titleKey: 'storageHistoryTotal',
    extraKeys: [
      'storageHistoryHeading',
      'storageBreakdownTextHelp',
      'storageBreakdownPlainTextHelp',
      'storageBreakdownImageHelp',
      'storageBreakdownFilesHelp',
      'storageBreakdownLinkHelp',
      'storageBreakdownEmailHelp',
      'storageBreakdownColorHelp',
      'storageBreakdownOrdinaryHelp',
      'storageBreakdownBookmarksHelp',
      'storageBreakdownPinnedHelp',
      'storageViewOverview',
      'storageViewDetailed',
      'storageViewStatus',
    ],
    keywords: ['storage', 'history', 'cleanup', 'clear', 'bookmark', 'pinned', '存储', '历史', '清理', '书签', '置顶'],
  },
  {
    key: 'storage.cache',
    page: 'storage',
    sectionTitleKey: 'storageUsageCleanupHeading',
    titleKey: 'storageCacheRowLabel',
    subtitleKey: 'storageBreakdownCacheHelp',
    keywords: ['storage', 'cache', 'temp', 'thumbnail', 'cleanup', 'clear', '存储', '缓存', '临时', '缩略图', '清理'],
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
    key: 'storage.clearOnQuit',
    page: 'storage',
    sectionTitleKey: 'clipboardHistoryStorage',
    titleKey: 'clipboardClearOnQuit',
    subtitleKey: 'clipboardClearOnQuitSubtitle',
    keywords: ['quit', 'exit', 'clear', 'cleanup', 'history', '退出', '清理', '历史'],
  },
  {
    key: 'storage.backup',
    page: 'storage',
    sectionTitleKey: 'backupAndMigration',
    titleKey: 'backupLocalLabel',
    subtitleKey: 'backupLocalDescription',
    extraKeys: ['backupExport', 'backupImport'],
    keywords: ['backup', 'export', 'import', 'password', 'encrypt', 'restore', 'merge', 'replace', '备份', '导出', '导入', '密码', '加密', '恢复'],
  },
  {
    key: 'storage.dataDir',
    page: 'storage',
    sectionTitleKey: 'storageDataFolderHeading',
    titleKey: 'storageDataDir',
    subtitleKey: 'storageDataDirSubtitle',
  },

  // System & Network (indexed after feature pages so primary features win exact-title tiebreaks)
  {
    key: 'system.accessibility',
    page: 'system',
    sectionTitleKey: 'systemPermission',
    titleKey: 'accessibility',
    subtitleKey: 'accessibilityPermissionSubtitle',
    keywords: ['accessibility', 'permission', 'auto paste', 'selection', 'cursor', '辅助功能', '权限', '自动粘贴', '划词', '光标'],
  },
  {
    key: 'system.screenRecording',
    page: 'system',
    sectionTitleKey: 'systemPermission',
    titleKey: 'screenRecording',
    subtitleKey: 'screenRecordingPermissionSubtitle',
    keywords: ['screen recording', 'screen capture', 'screenshot', 'permission', '屏幕录制', '录屏', '截图', '权限'],
    parentKey: 'system.accessibility',
  },
  {
    key: 'system.proxyServer',
    page: 'system',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyServer',
    extraKeys: ['proxyProtocol', 'proxyHost', 'proxyPort', 'proxyImportFromSystem'],
    keywords: ['network', 'proxy', 'custom proxy', 'system proxy', 'http', 'https', 'socks5', '网络', '代理', '自定义代理', '系统代理'],
  },
  {
    key: 'system.proxyScopeMicrosoft',
    page: 'system',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeMicrosoft',
    extraKeys: ['proxyScope'],
    keywords: ['network', 'proxy', 'edge', 'microsoft', 'translation', 'cloud translation', '网络', '代理', '微软', '微软翻译', '云端翻译'],
  },
  {
    key: 'system.proxyScopeGoogle',
    page: 'system',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeGoogle',
    extraKeys: ['proxyScope'],
    keywords: ['network', 'proxy', 'google', 'translation', 'cloud translation', '网络', '代理', '谷歌', '谷歌翻译', '云端翻译'],
  },
  {
    key: 'system.proxyScopeLinkPreview',
    page: 'system',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeLinkPreview',
    extraKeys: ['proxyScope'],
    keywords: ['network', 'proxy', 'link', 'preview', 'web', '网络', '代理', '网页', '链接', '预览'],
  },
  {
    key: 'system.logDir',
    page: 'system',
    sectionTitleKey: 'settingsDiagnosticsHeading',
    titleKey: 'storageLogDir',
    subtitleKey: 'storageLogDirDescription',
    keywords: ['log', 'logs', 'diagnostics', '日志', '诊断'],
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

function buildMatchHint(
  tokens: readonly string[],
  title: string,
  subtitle: string | undefined,
  extraValues: readonly string[],
  keywords: readonly string[],
): string | undefined {
  const titleLower = title.toLowerCase();
  if (tokens.every((token) => titleLower.includes(token))) return undefined;

  if (subtitle) {
    const subtitleLower = subtitle.toLowerCase();
    if (tokens.some((token) => subtitleLower.includes(token))) {
      return subtitle;
    }
  }

  for (const extra of extraValues) {
    const lower = extra.toLowerCase();
    if (tokens.some((token) => lower.includes(token))) {
      return extra;
    }
  }

  const matchedKeyword = keywords.find((kw) => tokens.some((token) => kw.toLowerCase().includes(token)));
  if (matchedKeyword) return matchedKeyword;
  return subtitle;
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
    const extraValues = (entry.extraKeys ?? []).map((key) => t(key));
    const keywords = entry.keywords ?? [];
    const extraText = [...extraValues, ...keywords].filter(Boolean).join('\n');

    const rawScore = scoreMatch(tokens, title, subtitle ?? '', extraText, sectionTitle, pageTitle);
    if (rawScore === null) continue;
    const score = entry.secondary ? rawScore - 1 : rawScore;

    const matchHint = buildMatchHint(tokens, title, subtitle, extraValues, keywords);

    scored.push({
      result: {
        key: entry.key,
        page: entry.page,
        ...(entry.subTab ? { subTab: entry.subTab } : {}),
        ...(entry.disclosureGroup ? { disclosureGroup: entry.disclosureGroup } : {}),
        title,
        subtitle,
        ...(matchHint ? { matchHint } : {}),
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

export function searchSettingsGrouped(query: string, t: Translate): SettingsSearchPageGroup[] {
  const normalized = query.trim().toLowerCase();
  if (!normalized) return [];
  const tokens = normalized.split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return [];

  const pageScores = new Map<SettingsPageId, { score: number; order: number; matched: boolean }>();
  for (let index = 0; index < SETTINGS_PAGE_ENTRIES.length; index += 1) {
    const entry = SETTINGS_PAGE_ENTRIES[index];
    const title = t(settingsPageTitleKey(entry.page));
    const score = scoreMatch(tokens, title, '', entry.keywords.join('\n'), '', '');
    pageScores.set(entry.page, { score: score ?? -1, order: index, matched: score !== null });
  }

  const matchedItems = searchSettingsIndex(query, t);
  const itemsByPage = new Map<SettingsPageId, SettingsSearchResult[]>();
  const itemTopRank = new Map<SettingsPageId, number>();
  matchedItems.forEach((item, rank) => {
    const bucket = itemsByPage.get(item.page);
    if (bucket) bucket.push(item);
    else {
      itemsByPage.set(item.page, [item]);
      itemTopRank.set(item.page, rank);
    }
  });

  const groups: { group: SettingsSearchPageGroup; priority: number; itemRank: number; order: number }[] = [];
  for (const entry of SETTINGS_PAGE_ENTRIES) {
    const pageMeta = pageScores.get(entry.page)!;
    const pageItems = itemsByPage.get(entry.page) ?? [];
    if (!pageMeta.matched && pageItems.length === 0) continue;

    const sectionMap = new Map<string, SettingsSearchResult[]>();
    for (const item of pageItems) {
      const list = sectionMap.get(item.sectionTitle);
      if (list) list.push(item);
      else sectionMap.set(item.sectionTitle, [item]);
    }
    const sections: SettingsSearchSectionGroup[] = Array.from(sectionMap, ([sectionTitle, items]) => ({
      sectionTitle,
      items,
    }));

    groups.push({
      group: {
        key: `page.${entry.page}`,
        page: entry.page,
        pageTitle: t(settingsPageTitleKey(entry.page)),
        pageMatched: pageMeta.matched,
        sections,
      },
      priority: pageMeta.matched ? pageMeta.score : -1,
      itemRank: itemTopRank.get(entry.page) ?? Number.MAX_SAFE_INTEGER,
      order: pageMeta.order,
    });
  }

  groups.sort((left, right) => (
    right.priority - left.priority
    || left.itemRank - right.itemRank
    || left.order - right.order
  ));
  return groups.map((entry) => entry.group);
}
