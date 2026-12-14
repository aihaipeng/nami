import type { MessageKey, Translate } from '../shared/i18n';

export type SettingsPageId =
  | 'general'
  | 'clipboard'
  | 'smartViews'
  | 'capture'
  | 'storage'
  | 'translation'
  | 'shortcuts'
  | 'advanced'
  | 'about';

export type ShortcutDisclosureGroupId = 'window' | 'clipboard' | 'quickTranslate';

export interface SettingsSearchEntry {
  key: string;
  page: SettingsPageId;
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
  { page: 'general', keywords: ['general', 'appearance', 'theme', 'permission', 'permissions', '通用', '外观', '主题', '权限'] },
  { page: 'clipboard', keywords: ['clipboard', 'paste', 'preview', 'search', '剪贴板', '粘贴板', '预览', '搜索'] },
  { page: 'smartViews', keywords: ['smart views', 'smart', 'preview', 'inspector', 'formatter', '智能视图', '智能', '预览', '解析'] },
  { page: 'capture', keywords: ['capture', 'record', 'privacy', 'ignore', 'exclude', 'blocklist', 'filter', '采集', '记录', '隐私', '忽略', '排除', '过滤'] },
  { page: 'storage', keywords: ['storage', 'history', 'retention', 'cleanup', 'backup', 'folder', 'data', '存储', '历史', '保留', '清理', '备份', '目录', '数据'] },
  { page: 'translation', keywords: ['translation', 'translate', '翻译'] },
  { page: 'shortcuts', keywords: ['shortcuts', 'hotkey', 'hotkeys', 'keybinding', 'keyboard', '快捷键', '热键', '键盘'] },
  { page: 'advanced', keywords: ['advanced', 'system', 'network', 'proxy', 'diagnostics', 'log', 'logs', '高级', '系统', '网络', '代理', '诊断', '日志'] },
  { page: 'about', keywords: ['about', 'version', 'github', '关于', '版本'] },
];

export function settingsPageTitleKey(page: SettingsPageId): MessageKey {
  switch (page) {
    case 'smartViews':
      return 'smartViewsPage';
    case 'capture':
      return 'capturePage';
    case 'storage':
      return 'storagePage';
    case 'translation':
      return 'translationPage';
    case 'shortcuts':
      return 'shortcutsPage';
    case 'advanced':
      return 'advancedPage';
    case 'about':
      return 'settingsAboutHeading';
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

  // Clipboard — Window & Search
  {
    key: 'clipboard.windowPosition',
    page: 'clipboard',
    sectionTitleKey: 'clipboardWindowSearch',
    titleKey: 'windowPosition',
    extraKeys: ['windowPositionLast', 'windowPositionCenter', 'windowPositionMouse', 'windowPositionCursor'],
  },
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
    keywords: ['bookmark', 'type', 'filter', '书签', '筛选', '当前筛选'],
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
    subtitleKey: 'clipboardPromoteOnPasteSubtitle',
    keywords: ['promote', 'top', 'unpinned', '顶部', '未置顶'],
  },
  {
    key: 'clipboard.deleteConfirmPolicy',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardDeleteConfirmPolicy',
    extraKeys: ['clipboardDeleteConfirmMarked', 'clipboardDeleteConfirmAlways', 'clipboardDeleteConfirmNever'],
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
      'clipboardMouseActionNone',
    ],
  },
  {
    key: 'clipboard.middleClickAction',
    page: 'clipboard',
    sectionTitleKey: 'clipboardPasteActions',
    titleKey: 'clipboardMiddleClickAction',
    extraKeys: [
      'clipboardMouseActionPaste',
      'clipboardMouseActionCopy',
      'clipboardMouseActionToggleDetail',
      'clipboardMouseActionNone',
    ],
  },

  // Clipboard — Display & Preview
  {
    key: 'clipboard.imageHeight',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardImageHeight',
    subtitleKey: 'clipboardImageHeightHelp',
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
    subtitleKey: 'clipboardPreviewDelayHelp',
  },
  {
    key: 'clipboard.showInvisibleCharacters',
    page: 'clipboard',
    sectionTitleKey: 'clipboardDisplayPreview',
    titleKey: 'clipboardShowInvisibleCharacters',
    subtitleKey: 'clipboardShowInvisibleCharactersSubtitle',
  },

  // Smart Views — Documents & Utilities
  {
    key: 'smartViews.markdown',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDocsUtilities',
    titleKey: 'smartViewsMarkdown',
    subtitleKey: 'smartViewsMarkdownSubtitle',
    keywords: ['markdown', 'md', 'preview', '排版', '预览'],
  },
  {
    key: 'smartViews.table',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDocsUtilities',
    titleKey: 'smartViewsTable',
    subtitleKey: 'smartViewsTableSubtitle',
    keywords: ['table', 'csv', 'tsv', '表格'],
  },
  {
    key: 'smartViews.filePreview',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDocsUtilities',
    titleKey: 'smartViewsFilePreview',
    subtitleKey: 'smartViewsFilePreviewSubtitle',
    keywords: ['file', 'content', 'text', 'code', 'preview', 'single file', 'tab', '文件', '内容', '预览'],
  },
  {
    key: 'smartViews.dateTime',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDocsUtilities',
    titleKey: 'smartViewsDateTime',
    subtitleKey: 'smartViewsDateTimeSubtitle',
    keywords: ['timestamp', 'datetime', 'unix', 'iso', 'time', 'date', '时间戳', '日期'],
  },
  {
    key: 'smartViews.math',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDocsUtilities',
    titleKey: 'smartViewsMath',
    subtitleKey: 'smartViewsMathSubtitle',
    keywords: ['math', 'arithmetic', 'expression', '计算', '算式'],
  },

  // Smart Views — URLs
  {
    key: 'smartViews.linkPreview',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupUrls',
    titleKey: 'clipboardLinkPreviews',
    subtitleKey: 'clipboardLinkPreviewsSubtitle',
    extraKeys: ['smartViewsLinkPreviewInfo'],
    keywords: ['link', 'preview', 'favicon', 'title', 'cover', 'network', 'request', 'web page info', '网页', '链接', '预览', '联网', '网络请求', '网页信息'],
  },
  {
    key: 'smartViews.urlParams',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupUrls',
    titleKey: 'smartViewsUrlParams',
    subtitleKey: 'smartViewsUrlParamsSubtitle',
    keywords: ['url', 'query', 'params', 'clean', 'tracking', '网址', '参数', '追踪'],
  },

  // Smart Views — Images & Colors
  {
    key: 'smartViews.imageFilePreview',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupImagesColors',
    titleKey: 'smartViewsImageFilePreview',
    subtitleKey: 'smartViewsImageFilePreviewSubtitle',
    keywords: ['image', 'file', 'photo', 'thumbnail', 'preview', 'png', 'jpg', 'svg', '图片', '文件', '缩略图', '预览'],
  },
  {
    key: 'smartViews.inlineImage',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupImagesColors',
    titleKey: 'smartViewsInlineImage',
    subtitleKey: 'smartViewsInlineImageSubtitle',
    keywords: ['svg', 'data uri', 'base64', 'image', 'preview', '内嵌', '图片'],
  },
  {
    key: 'smartViews.imageQr',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupImagesColors',
    titleKey: 'smartViewsImageQr',
    subtitleKey: 'smartViewsImageQrSubtitle',
    keywords: ['qr', 'code', 'barcode', '图片', '二维码'],
  },
  {
    key: 'smartViews.imagePalette',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupImagesColors',
    titleKey: 'smartViewsImagePalette',
    subtitleKey: 'smartViewsImagePaletteSubtitle',
    keywords: ['image', 'palette', 'dominant', 'color', '图片', '主色调', '色板'],
  },
  {
    key: 'smartViews.color',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupImagesColors',
    titleKey: 'smartViewsColor',
    subtitleKey: 'smartViewsColorSubtitle',
    keywords: ['color', 'hex', 'rgb', 'hsl', 'swatch', '颜色', '色值'],
  },

  // Smart Views — Developer & Debugging
  {
    key: 'smartViews.json',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsJson',
    subtitleKey: 'smartViewsJsonSubtitle',
    keywords: ['json', 'format', 'minify', 'pretty', '格式化', '压缩'],
  },
  {
    key: 'smartViews.curl',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsCurl',
    subtitleKey: 'smartViewsCurlSubtitle',
    keywords: ['curl', 'http', 'request', 'header', 'body', '请求'],
  },
  {
    key: 'smartViews.decoded',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsDecoded',
    subtitleKey: 'smartViewsDecodedSubtitle',
    keywords: ['decode', 'base64', 'url', 'percent', 'html', 'entity', 'escape', '编码', '解码'],
  },
  {
    key: 'smartViews.jwt',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsJwt',
    subtitleKey: 'smartViewsJwtSubtitle',
    keywords: ['jwt', 'token', 'header', 'payload', 'exp', '令牌'],
  },
  {
    key: 'smartViews.cron',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsCron',
    subtitleKey: 'smartViewsCronSubtitle',
    keywords: ['cron', 'schedule', '调度', '定时'],
  },
  {
    key: 'smartViews.numberBase',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsNumberBase',
    subtitleKey: 'smartViewsNumberBaseSubtitle',
    keywords: ['number', 'hex', 'binary', 'octal', 'chmod', 'permission', '进制', '权限'],
  },
  {
    key: 'smartViews.identifier',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsIdentifier',
    subtitleKey: 'smartViewsIdentifierSubtitle',
    keywords: ['uuid', 'ulid', 'snowflake', 'objectid', 'id', '标识符'],
  },
  {
    key: 'smartViews.ipCidr',
    page: 'smartViews',
    sectionTitleKey: 'smartViewsGroupDevDebugging',
    titleKey: 'smartViewsIpCidr',
    subtitleKey: 'smartViewsIpCidrSubtitle',
    keywords: ['ip', 'ipv4', 'cidr', 'subnet', 'network', '子网', '网段'],
  },

  // Capture Rules — Capture
  {
    key: 'clipboard.captureEnabled',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardRecordingEnabled',
  },
  {
    key: 'clipboard.typeText',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'text',
    subtitleKey: 'clipboardCaptureTextSubtitle',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.typeImage',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardImages',
    subtitleKey: 'clipboardCaptureImageSubtitle',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.typeFiles',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardFiles',
    subtitleKey: 'clipboardCaptureFilesSubtitle',
    extraKeys: ['clipboardRecordingTypes'],
  },
  {
    key: 'clipboard.autoImageOcr',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardAutoImageOcr',
    subtitleKey: 'clipboardAutoImageOcrHelp',
    keywords: ['ocr', 'image text', 'extract', 'index', 'recognize', '识图', '图片文本', '图片文字', '自动获取', '自动识别', '索引', '文字识别'],
  },
  {
    key: 'clipboard.maxTextSize',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardMaxTextSize',
    subtitleKey: 'clipboardMaxTextSizeHelp',
  },
  {
    key: 'clipboard.maxImageSize',
    page: 'capture',
    sectionTitleKey: 'capture',
    titleKey: 'clipboardMaxImageSize',
    subtitleKey: 'clipboardMaxImageSizeHelp',
  },

  // Capture Rules — Ignore Rules
  {
    key: 'clipboard.ignoreSecrets',
    page: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoreSecrets',
    subtitleKey: 'clipboardIgnoreSecretsNote',
    keywords: ['privacy', 'ignore', 'secrets', 'jwt', 'ssh', 'api key', 'token', '隐私', '忽略', '敏感', '密钥', '凭据'],
  },
  {
    key: 'clipboard.excludedApps',
    page: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardExcludedAppsHeading',
    keywords: ['privacy', 'ignore', 'exclude', 'app', 'password', 'keychain', '隐私', '忽略', '排除应用', '忽略应用', '密码'],
  },
  {
    key: 'clipboard.ignoredTypes',
    page: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoredTypesHeading',
    subtitleKey: 'clipboardIgnoredTypesNote',
    keywords: ['privacy', 'ignore', 'type', 'pasteboard', 'universal', 'handoff', '1password', '隐私', '忽略', '剪贴板类型', '通用剪贴板'],
  },
  {
    key: 'clipboard.ignoredRegex',
    page: 'capture',
    sectionTitleKey: 'clipboardIgnoreRulesHeading',
    titleKey: 'clipboardIgnoredRegexHeading',
    subtitleKey: 'clipboardIgnoredRegexNote',
    keywords: ['privacy', 'ignore', 'regex', 'pattern', '隐私', '忽略', '正则'],
  },

  // Storage — Retention Rules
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

  // Storage — Usage & Cleanup, Backup & Data Folder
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
      'clipboardLinks',
      'clipboardEmails',
      'clipboardColors',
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
    key: 'storage.backup',
    page: 'storage',
    sectionTitleKey: 'backupAndFoldersHeading',
    titleKey: 'backupLocalLabel',
    subtitleKey: 'backupLocalDescription',
    extraKeys: ['backupExport', 'backupImport'],
    keywords: ['backup', 'export', 'import', 'password', 'encrypt', 'restore', 'merge', 'replace', '备份', '导出', '导入', '密码', '加密', '恢复'],
  },
  {
    key: 'storage.dataDir',
    page: 'storage',
    sectionTitleKey: 'backupAndFoldersHeading',
    titleKey: 'storageDataDir',
    subtitleKey: 'storageDataDirSubtitle',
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
    sectionTitleKey: 'translationTriggersHeading',
    titleKey: 'quickTranslate',
    extraKeys: ['enableQuickTranslate'],
    keywords: ['quick translate', 'selection', '快速翻译', '选字翻译', '划词翻译'],
  },
  {
    key: 'translation.autofillSelectedText',
    page: 'translation',
    sectionTitleKey: 'translationTriggersHeading',
    titleKey: 'autofillSelectedText',
    keywords: ['autofill', 'selection', 'selected text', 'selection translate', '自动填充', '所选文本', '划词', '划词翻译', '选字'],
  },
  {
    key: 'translation.accessibility',
    page: 'translation',
    sectionTitleKey: 'translationTriggersHeading',
    titleKey: 'accessibility',
    subtitleKey: 'quickTranslatePermissionNote',
    parentKey: 'translation.quickTranslateEnabled',
    secondary: true,
  },
  {
    key: 'translation.screenshotTranslateEnabled',
    page: 'translation',
    sectionTitleKey: 'translationTriggersHeading',
    titleKey: 'screenshotTranslate',
    keywords: ['screenshot', 'capture', 'ocr', 'image', '截图', '框选', '截图翻译', '识图'],
  },
  {
    key: 'translation.screenRecording',
    page: 'translation',
    sectionTitleKey: 'translationTriggersHeading',
    titleKey: 'screenRecording',
    subtitleKey: 'screenshotTranslatePermissionNote',
    parentKey: 'translation.screenshotTranslateEnabled',
    secondary: true,
  },
  {
    key: 'translation.windowPosition',
    page: 'translation',
    sectionTitleKey: 'translationTriggersHeading',
    titleKey: 'windowPosition',
    extraKeys: ['windowPositionLast', 'windowPositionCenter', 'windowPositionMouse', 'windowPositionCursor'],
  },
  {
    key: 'translation.resultOrder',
    page: 'translation',
    sectionTitleKey: 'translationTriggersHeading',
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
    secondary: true,
  },
  {
    key: 'shortcuts.focusSearch',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'focusSearch',
    secondary: true,
  },
  {
    key: 'shortcuts.switchItem',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'switchItem',
    secondary: true,
  },
  {
    key: 'shortcuts.pin',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'pinWindow',
    secondary: true,
  },
  {
    key: 'shortcuts.showShortcuts',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'showShortcuts',
    secondary: true,
  },
  {
    key: 'shortcuts.openSettings',
    page: 'shortcuts',
    disclosureGroup: 'window',
    sectionTitleKey: 'hotkeyGroupWindow',
    titleKey: 'openSettings',
    secondary: true,
  },
  {
    key: 'shortcuts.pastePlain',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPastePlain',
    keywords: ['plain text', 'file paths', 'ocr', '纯文本', '去格式', '文件路径', '识别文字'],
    secondary: true,
  },
  {
    key: 'shortcuts.translate',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'translation',
    secondary: true,
  },
  {
    key: 'shortcuts.pinRecord',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPin',
    secondary: true,
  },
  {
    key: 'shortcuts.favorite',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutFavorite',
    secondary: true,
  },
  {
    key: 'shortcuts.delete',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutDelete',
    secondary: true,
  },
  {
    key: 'shortcuts.clipboardPaste',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardMenuPaste',
    keywords: ['paste', 'enter', '粘贴', '粘贴选中项', '回车'],
    secondary: true,
  },
  {
    key: 'shortcuts.clipboardCopy',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'copy',
    secondary: true,
  },
  {
    key: 'shortcuts.quickPaste',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardQuickPaste',
    titleArgs: { count: '10' },
    secondary: true,
  },
  {
    key: 'shortcuts.quickPastePinned',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardQuickPastePinned',
    keywords: ['pinned', 'quick paste', 'letter', '置顶', '字母', '快速粘贴'],
    secondary: true,
  },
  {
    key: 'shortcuts.preview',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutPreview',
    secondary: true,
  },
  {
    key: 'shortcuts.openTarget',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'clipboardShortcutOpenTarget',
    secondary: true,
  },
  {
    key: 'shortcuts.note',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'toggleRecordNote',
    secondary: true,
  },
  {
    key: 'shortcuts.openFilterMenu',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'openFilterMenu',
    secondary: true,
  },
  {
    key: 'shortcuts.switchCategory',
    page: 'shortcuts',
    disclosureGroup: 'clipboard',
    sectionTitleKey: 'clipboard',
    titleKey: 'switchCategory',
    secondary: true,
  },
  {
    key: 'shortcuts.quickTranslatePaste',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'clipboardMenuPaste',
    keywords: ['paste', 'enter', '粘贴', '粘贴译文', '回车'],
    secondary: true,
  },
  {
    key: 'shortcuts.quickTranslateCopy',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'copy',
    secondary: true,
  },
  {
    key: 'shortcuts.switchTranslationService',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'switchTranslationService',
    keywords: ['shift+tab', 'tab', 'service', 'engine', 'translation', '切换翻译服务', '翻译引擎', '翻译服务'],
    secondary: true,
  },
  {
    key: 'shortcuts.switchLanguage',
    page: 'shortcuts',
    disclosureGroup: 'quickTranslate',
    sectionTitleKey: 'quickTranslate',
    titleKey: 'switchLanguage',
    keywords: ['tab', 'language', 'switch language', '切换语言', '语言'],
    secondary: true,
  },

  // General — System Permissions (indexed after primary feature pages so feature toggles win exact-title tiebreaks)
  {
    key: 'system.accessibility',
    page: 'general',
    sectionTitleKey: 'systemPermission',
    titleKey: 'accessibility',
    subtitleKey: 'accessibilityPermissionSubtitle',
    keywords: ['accessibility', 'permission', 'auto paste', 'selection', 'cursor', '辅助功能', '权限', '自动粘贴', '划词', '光标'],
  },
  {
    key: 'system.screenRecording',
    page: 'general',
    sectionTitleKey: 'systemPermission',
    titleKey: 'screenRecording',
    subtitleKey: 'screenRecordingPermissionSubtitle',
    keywords: ['screen recording', 'screen capture', 'screenshot', 'permission', '屏幕录制', '录屏', '截图', '权限'],
    parentKey: 'system.accessibility',
  },

  // Advanced — Proxy, Diagnostics
  {
    key: 'system.proxyServer',
    page: 'advanced',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyServer',
    extraKeys: ['proxyProtocol', 'proxyHost', 'proxyPort', 'proxyImportFromSystem'],
    keywords: ['network', 'proxy', 'custom proxy', 'system proxy', 'http', 'https', 'socks5', '网络', '代理', '自定义代理', '系统代理'],
  },
  {
    key: 'system.proxyScopeMicrosoft',
    page: 'advanced',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeMicrosoft',
    extraKeys: ['proxyScope'],
    keywords: ['network', 'proxy', 'edge', 'microsoft', 'translation', 'cloud translation', '网络', '代理', '微软', '微软翻译', '云端翻译'],
  },
  {
    key: 'system.proxyScopeGoogle',
    page: 'advanced',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeGoogle',
    extraKeys: ['proxyScope'],
    keywords: ['network', 'proxy', 'google', 'translation', 'cloud translation', '网络', '代理', '谷歌', '谷歌翻译', '云端翻译'],
  },
  {
    key: 'system.proxyScopeLinkPreview',
    page: 'advanced',
    sectionTitleKey: 'networkProxyHeading',
    titleKey: 'proxyScopeLinkPreview',
    extraKeys: ['proxyScope'],
    keywords: ['network', 'proxy', 'link', 'preview', 'web', '网络', '代理', '网页', '网址', '链接', '预览'],
  },
  {
    key: 'system.logDir',
    page: 'advanced',
    sectionTitleKey: 'settingsDiagnosticsHeading',
    titleKey: 'storageLogDir',
    subtitleKey: 'storageLogDirDescription',
    keywords: ['log', 'logs', 'diagnostics', '日志', '诊断'],
  },

  // About
  {
    key: 'general.version',
    page: 'about',
    sectionTitleKey: 'settingsAboutNamiHeading',
    titleKey: 'settingsVersionLabel',
    keywords: ['version', 'about', 'nami', '版本', '关于'],
  },
  {
    key: 'general.github',
    page: 'about',
    sectionTitleKey: 'settingsAboutNamiHeading',
    titleKey: 'settingsGithub',
    extraKeys: ['settingsOpenAction'],
    keywords: ['github', 'repo', 'repository', 'source', 'open source', 'aihaipeng', 'nami', '仓库', '源码', '开源'],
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
