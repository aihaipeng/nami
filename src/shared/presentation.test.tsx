import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { ActivityBeam } from './ActivityBeam';
import { initialSnapshot } from './contracts';
import { messages, translator } from './i18n';
import { panelHorizontalPosition } from './FloatingPanel';

it('keeps dropdowns inside the visible native window within the larger fixed canvas', () => {
  expect(panelHorizontalPosition(441, 360, 441, 920)).toEqual({ left: 449, maxWidth: 360 });
  expect(panelHorizontalPosition(1300, 310, 441, 920)).toEqual({ left: 1043, maxWidth: 310 });
  expect(panelHorizontalPosition(0, 360, 0, 1361)).toEqual({ left: 8, maxWidth: 360 });
  expect(panelHorizontalPosition(250, 360, 0, 280)).toEqual({ left: 8, maxWidth: 264 });
});

describe('English presentation and nonverbal activity', () => {
  it('starts in English and retains translations for both languages', () => {
    expect(initialSnapshot.locale).toBe('en');
    expect(translator(initialSnapshot.locale)('translation')).toBe('Translate');
    for (const pair of Object.values(messages)) {
      expect(pair[0].length).toBeGreaterThan(0);
      expect(pair[1].length).toBeGreaterThan(0);
    }
  });

  it('names activity for assistive technology without visible loading text and unmounts when idle', () => {
    const markup = renderToStaticMarkup(<ActivityBeam label="Working" />);
    expect(markup).toContain('role="progressbar"');
    expect(markup).toContain('aria-label="Working"');
    expect(markup).not.toContain('>Working<');
    expect(markup).not.toContain('aria-valuenow');
    expect(renderToStaticMarkup(<ActivityBeam label="Working" active={false} />)).toBe('');
  });
});

describe('language choices and provider capabilities', () => {
  it('retains the existing labels and accent-insensitive language search', async () => {
    const { languages, matchesLanguage } = await import('./languages');
    expect(languages).toHaveLength(17);
    expect(languages.map(([code]) => code)).toEqual(['ar', 'zh-CN', 'zh-TW', 'nl', 'en', 'fr', 'de', 'id', 'it', 'ja', 'ko', 'pl', 'pt', 'ru', 'es', 'tr', 'vi']);
    expect(matchesLanguage('zh-CN', 'Chinese (Simplified)', 'ZH-cn')).toBe(true);
    expect(matchesLanguage('fr', 'French', '  french  ')).toBe(true);
    expect(matchesLanguage('pt', 'Portuguese (Brazil)', 'BRAZIL')).toBe(true);
    expect(matchesLanguage('fr', 'French', 'German')).toBe(false);
  });
});

describe('provider-specific language catalogs', () => {
  it('keeps each provider capability separate and does not send display summaries as language codes', async () => {
    const { providerLanguages, supportsLanguage, supportsTranslation, languageName } = await import('./languages');
    expect(providerLanguages('google', 'target').some(({ code }) => code === 'eo')).toBe(true);
    expect(providerLanguages('edge', 'target').some(({ code }) => code === 'eo')).toBe(false);
    expect(providerLanguages('edge', 'source').some(({ code }) => code === 'lzh')).toBe(true);
    expect(providerLanguages('google', 'source').some(({ code }) => code === 'lzh')).toBe(false);
    expect(supportsLanguage('google', 'source', 'zh-TW')).toBe(true);
    expect(supportsTranslation('google', 'auto', ['en', 'eo'])).toBe(true);
    expect(supportsTranslation('edge', 'auto', ['en', 'eo'])).toBe(false);
    for (const engine of ['google', 'edge'] as const) {
      expect(supportsLanguage(engine, 'source', 'auto')).toBe(true);
      for (const code of ['auto', 'mul', 'und', 'not-a-language']) expect(supportsLanguage(engine, 'target', code)).toBe(false);
    }
    expect(languageName('mul')).toBe('Multiple languages');
    expect(languageName('und')).toBe('Unknown language');
    expect(languageName('unknown-provider-code')).toBe('unknown-provider-code');
    expect(languageName('pt')).toBe('Portuguese (Brazil)');
    expect(languageName('zh-HK')).toBe('Chinese (Hong Kong)');
  });

  it('supports runtime provider language overrides for Apple Translate and resets cleanly', async () => {
    const {
      providerLanguages,
      supportsLanguage,
      setRuntimeProviderLanguages,
      resetRuntimeProviderLanguages,
    } = await import('./languages');
    try {
      expect(providerLanguages('apple', 'target')).toHaveLength(21);
      expect(supportsLanguage('apple', 'target', 'da')).toBe(false);
      expect(supportsLanguage('apple', 'target', 'zh-HK')).toBe(false);

      setRuntimeProviderLanguages('apple', [
        { code: 'en', name: 'English', source: true, target: true },
        { code: 'da', name: 'Danish', source: true, target: true },
        { code: 'zh-HK', name: 'Chinese (Hong Kong)', source: true, target: true },
      ]);
      expect(providerLanguages('apple', 'target').map((l) => l.code)).toEqual(['en', 'da', 'zh-HK']);
      expect(supportsLanguage('apple', 'target', 'da')).toBe(true);
      expect(supportsLanguage('apple', 'source', 'zh-HK')).toBe(true);
    } finally {
      resetRuntimeProviderLanguages();
    }
    expect(providerLanguages('apple', 'target')).toHaveLength(21);
    expect(supportsLanguage('apple', 'target', 'da')).toBe(false);
  });

  it('localizes all provider language catalogs into Simplified Chinese with zero duplicates and bilingual search', async () => {
    const {
      languageName,
      matchesLanguage,
      providerLanguages,
      resetRuntimeProviderLanguages,
      setRuntimeProviderLanguages,
    } = await import('./languages');
    const { localizeTranslationError } = await import('./translationServices');
    const zh = translator('zh-CN');
    const en = translator('en');

    expect(zh.locale).toBe('zh-CN');
    expect(en.locale).toBe('en');
    expect(languageName('auto', zh)).toBe('自动检测');
    expect(languageName('mul', zh)).toBe('多种语言');
    expect(languageName('und', zh)).toBe('未知语言');
    expect(languageName('pt', zh)).toBe('葡萄牙语（巴西）');
    expect(languageName('pt-PT', zh)).toBe('葡萄牙语（葡萄牙）');
    expect(languageName('en', zh)).toBe('英语');
    expect(languageName('en-GB', zh)).toBe('英语（英国）');
    expect(languageName('zh-CN', zh)).toBe('简体中文');
    expect(languageName('zh-TW', zh)).toBe('繁体中文');
    expect(languageName('zh-HK', zh)).toBe('中文（香港）');
    expect(languageName('lzh', zh)).toBe('中文（文言文）');
    expect(languageName('pt', en)).toBe('Portuguese (Brazil)');
    expect(languageName('unknown-provider-code', zh)).toBe('unknown-provider-code');

    for (const engine of ['google', 'edge', 'apple'] as const) {
      const zhList = providerLanguages(engine, 'target', zh);
      const seenNames = new Set<string>();
      for (const item of zhList) {
        expect(item.name, `${engine}:${item.code} should contain CJK`).toMatch(/[\u4e00-\u9fff]/);
        expect(seenNames.has(item.name), `duplicate zh-CN name "${item.name}" in ${engine}`).toBe(false);
        seenNames.add(item.name);
      }
    }

    // Chinese dropdowns sort by Chinese collation (阿拉伯语 before 简体中文 before 英语 before 祖鲁语).
    const zhGoogle = providerLanguages('google', 'target', zh);
    const idxAr = zhGoogle.findIndex((item) => item.code === 'ar');
    const idxZhCn = zhGoogle.findIndex((item) => item.code === 'zh-CN');
    const idxEn = zhGoogle.findIndex((item) => item.code === 'en');
    const idxZu = zhGoogle.findIndex((item) => item.code === 'zu');
    expect(idxAr).toBeGreaterThanOrEqual(0);
    expect(idxAr).toBeLessThan(idxZhCn);
    expect(idxZhCn).toBeLessThan(idxEn);
    expect(idxEn).toBeLessThan(idxZu);

    // Bilingual search works in both zh-CN and en modes, including common Chinese aliases.
    const ptZh = zhGoogle.find((item) => item.code === 'pt')!;
    expect(matchesLanguage(ptZh.code, ptZh.name, '葡萄牙', ptZh.searchText)).toBe(true);
    expect(matchesLanguage(ptZh.code, ptZh.name, 'Brazil', ptZh.searchText)).toBe(true);
    expect(matchesLanguage(ptZh.code, ptZh.name, 'pt', ptZh.searchText)).toBe(true);
    expect(matchesLanguage(ptZh.code, ptZh.name, '巴西葡萄牙语', ptZh.searchText)).toBe(true);

    const zhCnEn = providerLanguages('google', 'target', en).find((item) => item.code === 'zh-CN')!;
    expect(matchesLanguage(zhCnEn.code, zhCnEn.name, '简体中文', zhCnEn.searchText)).toBe(true);
    expect(matchesLanguage(zhCnEn.code, zhCnEn.name, 'zh-cn', zhCnEn.searchText)).toBe(true);

    const idZh = zhGoogle.find((item) => item.code === 'id')!;
    expect(matchesLanguage(idZh.code, idZh.name, '印尼语', idZh.searchText)).toBe(true);

    // Runtime-discovered Apple Translate languages localize cleanly into zh-CN too.
    try {
      setRuntimeProviderLanguages('apple', [
        { code: 'zh-HK', name: 'Chinese (Hong Kong)', source: true, target: true },
        { code: 'da', name: 'Danish', source: true, target: true },
        { code: 'en-GB', name: 'English (UK)', source: true, target: true },
      ]);
      expect(providerLanguages('apple', 'target', zh).map((item) => [item.code, item.name])).toEqual([
        ['da', '丹麦语'],
        ['en-GB', '英语（英国）'],
        ['zh-HK', '中文（香港）'],
      ]);
    } finally {
      resetRuntimeProviderLanguages();
    }

    // Known backend translation errors localize concisely in both zh-CN and en, while unknown strings pass through.
    expect(localizeTranslationError('All translation services failed.', zh)).toBe('所有翻译服务均失败');
    expect(localizeTranslationError('All translation services failed.', en)).toBe('All translation services failed');
    expect(localizeTranslationError('The translation request timed out. Try again.', zh)).toBe('翻译请求超时');
    expect(localizeTranslationError('The translation request timed out. Try again.', en)).toBe('Translation request timed out');
    expect(localizeTranslationError('The translation service request failed (HTTP 503). Try again.', zh)).toBe('翻译失败（HTTP 503）');
    expect(localizeTranslationError('The translation service request failed (HTTP 503). Try again.', en)).toBe('Translation failed (HTTP 503)');
    expect(localizeTranslationError('Apple Translate language pack is not downloaded.', zh)).toBe('尚未下载 Apple Translate 语言包');
    expect(localizeTranslationError('Apple Translate language pack is not downloaded.', en)).toBe('Apple Translate language pack not downloaded');
    expect(localizeTranslationError('Custom provider failure', zh)).toBe('Custom provider failure');
  });
});
