import { describe, expect, it } from 'vitest';
import { translator } from '../shared/i18n';
import { SETTINGS_SEARCH_ENTRIES, searchSettingsGrouped, searchSettingsIndex, type SettingsPageId } from './settingsSearchIndex';

describe('settingsSearchIndex', () => {
  it('indexes all nine flat Settings pages with unique setting keys', () => {
    const pages = new Set<SettingsPageId>(SETTINGS_SEARCH_ENTRIES.map((entry) => entry.page));
    expect(pages).toEqual(new Set<SettingsPageId>([
      'general',
      'clipboard',
      'smartViews',
      'capture',
      'storage',
      'translation',
      'shortcuts',
      'advanced',
      'about',
    ]));

    const keys = SETTINGS_SEARCH_ENTRIES.map((entry) => entry.key);
    expect(new Set(keys).size).toBe(keys.length);
  });

  it('matches settings dynamically across English and zh-CN titles, subtitles, and hints', () => {
    const en = translator('en');
    const zh = translator('zh-CN');

    expect(searchSettingsIndex('', en)).toEqual([]);
    expect(searchSettingsIndex('   ', en)).toEqual([]);

    const enWhitespace = searchSettingsIndex('show whitespace', en);
    expect(enWhitespace[0]?.key).toBe('clipboard.showInvisibleCharacters');
    expect(enWhitespace[0]?.page).toBe('clipboard');

    const zhWhitespace = searchSettingsIndex('显示空白字符', zh);
    expect(zhWhitespace[0]?.key).toBe('clipboard.showInvisibleCharacters');
    expect(zhWhitespace[0]?.title).toBe('显示空白字符');

    const enProxy = searchSettingsIndex('socks5', en);
    expect(enProxy[0]?.key).toBe('system.proxyServer');
    expect(enProxy[0]?.page).toBe('advanced');
    expect(enProxy[0]?.matchHint).toBe('socks5');
    const enProxyLabel = searchSettingsIndex('Custom Proxy', en);
    expect(enProxyLabel[0]?.key).toBe('system.proxyServer');
    expect(enProxyLabel[0]?.page).toBe('advanced');
    expect(searchSettingsIndex('Microsoft Translate', en).some((item) => item.key === 'system.proxyScopeMicrosoft' && item.page === 'advanced')).toBe(true);
    expect(searchSettingsIndex('谷歌翻译', zh).some((item) => item.key === 'system.proxyScopeGoogle' && item.page === 'advanced')).toBe(true);

    const enScreenRecording = searchSettingsIndex('Screen Recording', en);
    expect(enScreenRecording[0]?.key).toBe('system.screenRecording');
    expect(enScreenRecording[0]?.page).toBe('general');
    expect(enScreenRecording.some((item) => item.key === 'translation.screenRecording' && item.page === 'translation')).toBe(true);
    const enFullDiskAccess = searchSettingsIndex('Full Disk Access', en);
    expect(enFullDiskAccess[0]?.key).toBe('system.fullDiskAccess');
    expect(enFullDiskAccess[0]?.page).toBe('general');
    expect(searchSettingsIndex('完全磁盘访问', zh)[0]?.key).toBe('system.fullDiskAccess');
    expect(searchSettingsIndex('截图翻译', zh).some((item) => item.key === 'translation.screenshotTranslateEnabled' && item.sectionTitle === '快捷触发与窗口')).toBe(true);
    const zhAccessibility = searchSettingsIndex('辅助功能', zh);
    expect(zhAccessibility[0]?.key).toBe('system.accessibility');
    expect(zhAccessibility[0]?.page).toBe('general');
    const zhPrivacyAlias = searchSettingsIndex('隐私', zh);
    expect(zhPrivacyAlias.some((item) => item.page === 'capture' && item.key === 'clipboard.ignoreSecrets')).toBe(true);
    expect(searchSettingsIndex('通用剪贴板', zh).some((item) => item.page === 'capture' && item.key === 'clipboard.ignoredTypes')).toBe(true);
    expect(searchSettingsIndex('handoff', en).some((item) => item.page === 'capture' && item.key === 'clipboard.ignoredTypes')).toBe(true);
    expect(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.key === 'ignore.ignoreUniversal')).toBe(false);

    const zhRetention = searchSettingsIndex('保留周期', zh);
    expect(zhRetention[0]?.key).toBe('storage.retentionPeriod');
    expect(zhRetention[0]?.page).toBe('storage');
    expect(searchSettingsIndex('缓存', zh)[0]?.key).toBe('storage.cache');
    expect(searchSettingsIndex('Cache', en)[0]?.key).toBe('storage.cache');

    expect(searchSettingsIndex('退出时清理', zh)[0]?.key).toBe('storage.clearOnQuit');
    expect(searchSettingsIndex('退出时清理', zh)[0]?.sectionTitle).toBe('保留规则');
    expect(searchSettingsIndex('退出时清理', zh)[0]?.page).toBe('storage');
    expect(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.key === 'general.clearOnQuit' || entry.key === 'storage.clearSystemClipboard')).toBe(false);

    expect(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.key === 'general.checkUpdates' || entry.key === 'general.autoUpdates')).toBe(false);
    expect(searchSettingsIndex('GitHub', en)[0]).toMatchObject({ key: 'general.github', page: 'about', sectionTitle: 'About Nami' });
    expect(searchSettingsIndex('Version', en)[0]).toMatchObject({ key: 'general.version', page: 'about' });
    expect(searchSettingsIndex('Lunar', en).some((item) => item.key === 'general.theme')).toBe(true);
    expect(searchSettingsIndex('加密', zh).some((item) => item.key === 'storage.backup' && item.page === 'storage' && item.sectionTitle === '备份与数据目录')).toBe(true);
    expect(searchSettingsIndex('Log Folder', en)[0]).toMatchObject({ key: 'system.logDir', page: 'advanced', sectionTitle: 'Diagnostics' });

    const proxyGrouped = searchSettingsGrouped('proxy', en);
    expect(proxyGrouped[0]?.page).toBe('advanced');
    expect(proxyGrouped[0]?.pageMatched).toBe(true);
    expect(proxyGrouped[0]?.sections[0]?.items[0]?.key).toBe('system.proxyServer');

    const enShortcutHint = searchSettingsIndex('OCR', en);
    expect(enShortcutHint.some((item) => item.key === 'shortcuts.pastePlain' && item.page === 'shortcuts' && item.disclosureGroup === 'clipboard')).toBe(true);
    expect(enShortcutHint.some((item) => item.key === 'clipboard.autoImageOcr' && item.page === 'capture')).toBe(true);
    expect(searchSettingsIndex('自动识别图片文字', zh)[0]?.key).toBe('clipboard.autoImageOcr');
    expect(searchSettingsIndex('自动识别图片文字', zh)[0]?.sectionTitle).toBe('自动记录');
    expect(searchSettingsIndex('Paste', en).some((item) => item.key === 'shortcuts.clipboardPaste' && item.sectionTitle === 'Clipboard' && item.disclosureGroup === 'clipboard')).toBe(true);
    expect(searchSettingsIndex('Paste', en).some((item) => item.key === 'shortcuts.quickTranslatePaste' && item.sectionTitle === 'Quick Translate' && item.disclosureGroup === 'quickTranslate')).toBe(true);
    expect(searchSettingsIndex('Copy', en).some((item) => item.key === 'shortcuts.clipboardCopy' && item.sectionTitle === 'Clipboard')).toBe(true);
    expect(searchSettingsIndex('Copy', en).some((item) => item.key === 'shortcuts.quickTranslateCopy' && item.sectionTitle === 'Quick Translate')).toBe(true);
    expect(searchSettingsIndex('Switch Translation Service', en).some((item) => item.key === 'shortcuts.switchTranslationService' && item.sectionTitle === 'Quick Translate')).toBe(true);
    expect(searchSettingsIndex('切换语言', zh).some((item) => item.key === 'shortcuts.switchLanguage' && item.sectionTitle === '快速翻译')).toBe(true);
    expect(searchSettingsIndex('Quick Paste', en).some((item) => item.key === 'shortcuts.quickPaste' && item.disclosureGroup === 'clipboard')).toBe(true);
    expect(searchSettingsIndex('快速粘贴', zh).some((item) => item.key === 'shortcuts.quickPaste' && item.disclosureGroup === 'clipboard')).toBe(true);
    expect(searchSettingsIndex('Clear History', en).some((item) => item.key === 'shortcuts.clearHistory' && item.page === 'shortcuts' && item.disclosureGroup === 'clipboard')).toBe(true);
    expect(searchSettingsIndex('清空历史', zh).some((item) => item.key === 'shortcuts.clearHistory' && item.page === 'shortcuts' && item.disclosureGroup === 'clipboard')).toBe(true);
    expect(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.key === 'shortcuts.paste' || entry.key === 'shortcuts.copy' || entry.key === 'shortcuts.pasteSelection')).toBe(false);

    const enMenuBar = searchSettingsIndex('menu bar', en);
    expect(enMenuBar[0]?.key).toBe('general.showInMenuBar');
    expect(enMenuBar[0]?.page).toBe('general');

    const zhTray = searchSettingsIndex('托盘', zh);
    expect(zhTray[0]?.key).toBe('general.showInMenuBar');
    expect(zhTray[0]?.title).toBe('在菜单栏显示');

    expect(searchSettingsIndex('follow system', en).some((item) => item.key === 'general.locale')).toBe(false);
    expect(searchSettingsIndex('跟随系统', zh).some((item) => item.key === 'general.locale')).toBe(false);

    expect(searchSettingsIndex('Record Clipboard History', en)[0]?.sectionTitle).toBe('Capture');
    expect(searchSettingsIndex('开启剪贴板记录', zh)[0]?.sectionTitle).toBe('自动记录');
    expect(searchSettingsIndex('Paste Format', en)[0]?.sectionTitle).toBe('Paste & Actions');
    expect(searchSettingsIndex('粘贴格式', zh)[0]?.sectionTitle).toBe('粘贴与操作');
    expect(searchSettingsIndex('Thumbnail Height', en)[0]?.sectionTitle).toBe('Display & Preview');
    expect(searchSettingsIndex('缩略图高度', zh)[0]?.sectionTitle).toBe('显示与预览');
    expect(searchSettingsIndex('Link Previews', en)[0]).toMatchObject({ key: 'smartViews.linkPreview', page: 'smartViews', sectionTitle: 'URLs' });
    expect(searchSettingsIndex('链接预览', zh)[0]).toMatchObject({ key: 'smartViews.linkPreview', page: 'smartViews', sectionTitle: '网址' });
    expect(searchSettingsIndex('File Content Preview', en)[0]).toMatchObject({ key: 'smartViews.filePreview', page: 'smartViews', sectionTitle: 'Documents & Utilities' });
    expect(searchSettingsIndex('Image File Preview', en)[0]).toMatchObject({ key: 'smartViews.imageFilePreview', page: 'smartViews', sectionTitle: 'Images & Colors' });
    expect(searchSettingsIndex('图片文件预览', zh)[0]).toMatchObject({ key: 'smartViews.imageFilePreview', page: 'smartViews', sectionTitle: '图像与色彩' });
    expect(searchSettingsIndex('二、八、十、十六进制', zh)[0]).toMatchObject({ key: 'smartViews.numberBase', page: 'smartViews', sectionTitle: '开发与调试' });
    expect(searchSettingsIndex('snowflake', en).some((item) => item.key === 'smartViews.identifier')).toBe(false);
    expect(searchSettingsIndex('xml', en).some((item) => item.key === 'smartViews.json')).toBe(true);
    expect(searchSettingsIndex('TSV', zh).some((item) => item.key === 'smartViews.table')).toBe(true);
    expect(searchSettingsIndex('ipv6', en).some((item) => item.key === 'smartViews.ipCidr')).toBe(true);
    expect(searchSettingsIndex('Search Rule', en)[0]?.sectionTitle).toBe('Window & Search');
    expect(searchSettingsIndex('搜索规则', zh)[0]?.sectionTitle).toBe('窗口与搜索');

    const zhWindowPosition = searchSettingsIndex('窗口位置', zh);
    expect(zhWindowPosition.map((item) => item.key)).toEqual(['clipboard.windowPosition', 'translation.windowPosition']);
    expect(zhWindowPosition[0]?.sectionTitle).toBe('窗口与搜索');
    expect(zhWindowPosition[1]?.sectionTitle).toBe('快捷触发与窗口');
    expect(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.key === 'general.windowPosition')).toBe(false);

    // Aliases match legacy terms quietly without exposing retired wording in matchHint.
    const legacyTagMatch = searchSettingsIndex('书签', zh).find((item) => item.key === 'clipboard.keepFilterOnHide');
    expect(legacyTagMatch).toBeTruthy();
    expect(legacyTagMatch?.matchHint).not.toBe('书签');
    expect(searchSettingsIndex('Switch Detail View', en).some((item) => item.key === 'shortcuts.switchDetailView')).toBe(true);
    expect(searchSettingsIndex('悬停', zh).some((item) => item.key === 'clipboard.autoPreview')).toBe(true);
  });

  it('ranks exact title matches ahead of subtitle and section matches', () => {
    const en = translator('en');
    const results = searchSettingsIndex('Theme', en);
    expect(results[0]?.key).toBe('general.theme');
    expect(results[0]?.page).toBe('general');
  });

  it('groups page-level and section-indented item results in searchSettingsGrouped', () => {
    const en = translator('en');
    const zh = translator('zh-CN');

    expect(searchSettingsGrouped('   ', en)).toEqual([]);

    const translationEn = searchSettingsGrouped('Translation', en);
    expect(translationEn[0]).toMatchObject({
      key: 'page.translation',
      page: 'translation',
      pageTitle: 'Translation',
      pageMatched: true,
    });
    expect(translationEn[0]?.sections.length).toBeGreaterThan(0);

    const storageZh = searchSettingsGrouped('存储', zh);
    expect(storageZh[0]?.page).toBe('storage');
    expect(storageZh[0]?.pageMatched).toBe(true);
    expect(storageZh[0]?.sections.some((section) => section.items.length > 0)).toBe(true);

    const captureZh = searchSettingsGrouped('忽略', zh);
    expect(captureZh[0]?.page).toBe('capture');
    expect(captureZh[0]?.pageMatched).toBe(true);

    const smartViewsEn = searchSettingsGrouped('Smart Views', en);
    expect(smartViewsEn[0]).toMatchObject({ page: 'smartViews', pageTitle: 'Smart Views', pageMatched: true });
    expect(new Set(smartViewsEn[0]?.sections.map((section) => section.sectionTitle))).toEqual(new Set([
      'Documents & Utilities',
      'URLs',
      'Images & Colors',
      'Developer & Debugging',
    ]));

    const aboutEn = searchSettingsGrouped('About', en);
    expect(aboutEn[0]).toMatchObject({ page: 'about', pageTitle: 'About', pageMatched: true });

    const itemOnly = searchSettingsGrouped('show whitespace', en);
    expect(itemOnly[0]?.page).toBe('clipboard');
    expect(itemOnly[0]?.pageMatched).toBe(false);
    expect(itemOnly[0]?.sections[0]?.items[0]?.key).toBe('clipboard.showInvisibleCharacters');
  });
});
