import { describe, expect, it } from 'vitest';
import { translator } from '../shared/i18n';
import { SETTINGS_SEARCH_ENTRIES, searchSettingsIndex, type SettingsPageId } from './settingsSearchIndex';

describe('settingsSearchIndex', () => {
  it('indexes all seven Settings pages with unique setting keys', () => {
    const pages = new Set<SettingsPageId>(SETTINGS_SEARCH_ENTRIES.map((entry) => entry.page));
    expect(pages).toEqual(new Set<SettingsPageId>([
      'general',
      'clipboard',
      'translation',
      'shortcuts',
      'privacy',
      'network',
      'storage',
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
    expect(enProxy).toEqual([]);
    const enProxyLabel = searchSettingsIndex('Custom Proxy', en);
    expect(enProxyLabel[0]?.key).toBe('network.proxyEnabled');
    expect(enProxyLabel[0]?.page).toBe('network');

    const zhRetention = searchSettingsIndex('保留周期', zh);
    expect(zhRetention[0]?.key).toBe('storage.retentionPeriod');
    expect(zhRetention[0]?.page).toBe('storage');

    const enShortcutHint = searchSettingsIndex('OCR', en);
    expect(enShortcutHint.some((item) => item.key === 'shortcuts.pastePlain' && item.page === 'shortcuts')).toBe(true);
    expect(searchSettingsIndex('Paste', en).some((item) => item.key === 'shortcuts.clipboardPaste' && item.sectionTitle === 'Clipboard')).toBe(true);
    expect(searchSettingsIndex('Paste', en).some((item) => item.key === 'shortcuts.quickTranslatePaste' && item.sectionTitle === 'Quick Translate')).toBe(true);
    expect(searchSettingsIndex('Copy', en).some((item) => item.key === 'shortcuts.clipboardCopy' && item.sectionTitle === 'Clipboard')).toBe(true);
    expect(searchSettingsIndex('Copy', en).some((item) => item.key === 'shortcuts.quickTranslateCopy' && item.sectionTitle === 'Quick Translate')).toBe(true);
    expect(searchSettingsIndex('Switch Translation Service', en).some((item) => item.key === 'shortcuts.switchTranslationService' && item.sectionTitle === 'Quick Translate')).toBe(true);
    expect(searchSettingsIndex('切换语言', zh).some((item) => item.key === 'shortcuts.switchLanguage' && item.sectionTitle === '快速翻译')).toBe(true);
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
    expect(searchSettingsIndex('开启剪贴板记录', zh)[0]?.sectionTitle).toBe('采集');
    expect(searchSettingsIndex('Paste Format', en)[0]?.sectionTitle).toBe('Paste & Actions');
    expect(searchSettingsIndex('粘贴格式', zh)[0]?.sectionTitle).toBe('粘贴与操作');
    expect(searchSettingsIndex('Thumbnail Height', en)[0]?.sectionTitle).toBe('Display & Preview');
    expect(searchSettingsIndex('缩略图高度', zh)[0]?.sectionTitle).toBe('显示与预览');
    expect(searchSettingsIndex('Web Page Info', en)[0]?.sectionTitle).toBe('Display & Preview');
    expect(searchSettingsIndex('网页信息', zh)[0]?.sectionTitle).toBe('显示与预览');
    expect(searchSettingsIndex('Search Rule', en)[0]?.sectionTitle).toBe('Window & Search');
    expect(searchSettingsIndex('搜索规则', zh)[0]?.sectionTitle).toBe('窗口与搜索');

    const zhWindowPosition = searchSettingsIndex('窗口位置', zh);
    expect(zhWindowPosition.map((item) => item.key)).toEqual(['clipboard.windowPosition', 'translation.windowPosition']);
    expect(zhWindowPosition[0]?.sectionTitle).toBe('显示与预览');
    expect(zhWindowPosition[1]?.sectionTitle).toBe('快速翻译');
    expect(SETTINGS_SEARCH_ENTRIES.some((entry) => entry.key === 'general.windowPosition')).toBe(false);
  });

  it('ranks exact title matches ahead of subtitle and section matches', () => {
    const en = translator('en');
    const results = searchSettingsIndex('Theme', en);
    expect(results[0]?.key).toBe('general.theme');
    expect(results[0]?.page).toBe('general');
  });
});
