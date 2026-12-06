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

    const enSound = searchSettingsIndex('sound feedback', en);
    expect(enSound[0]?.key).toBe('clipboard.soundFeedback');
    expect(enSound[0]?.page).toBe('clipboard');

    const zhSound = searchSettingsIndex('音效反馈', zh);
    expect(zhSound[0]?.key).toBe('clipboard.soundFeedback');
    expect(zhSound[0]?.title).toBe('拷贝与粘贴音效反馈');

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

    const enMenuBar = searchSettingsIndex('menu bar', en);
    expect(enMenuBar[0]?.key).toBe('general.showInMenuBar');
    expect(enMenuBar[0]?.page).toBe('general');

    const zhTray = searchSettingsIndex('托盘', zh);
    expect(zhTray[0]?.key).toBe('general.showInMenuBar');
    expect(zhTray[0]?.title).toBe('在菜单栏显示');

    expect(searchSettingsIndex('follow system', en).some((item) => item.key === 'general.locale')).toBe(false);
    expect(searchSettingsIndex('跟随系统', zh).some((item) => item.key === 'general.locale')).toBe(false);
  });

  it('ranks exact title matches ahead of subtitle and section matches', () => {
    const en = translator('en');
    const results = searchSettingsIndex('Theme', en);
    expect(results[0]?.key).toBe('general.theme');
    expect(results[0]?.page).toBe('general');
  });
});
