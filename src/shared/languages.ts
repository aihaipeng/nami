import google from './languages/google.json';
import edge from './languages/edge.json';
import apple from './languages/apple.json';
import zhNamesJson from './languages/zh-CN.json';
import type { ResolvedLocale, Translate } from './i18n';
import {
  getRuntimeProviderLanguages,
  normalizeSearchText,
  onRuntimeProviderLanguagesChange,
  resetRuntimeProviderLanguages,
  setRuntimeProviderLanguages,
  type CatalogLanguage,
  type TranslationEngine,
} from './runtimeLanguages';

export { normalizeSearchText, resetRuntimeProviderLanguages, setRuntimeProviderLanguages };
export type { CatalogLanguage, TranslationEngine };

export interface LanguageOption {
  code: string;
  name: string;
  searchText?: string;
}

const staticCatalog: Record<TranslationEngine, readonly CatalogLanguage[]> = { google, edge, apple };

export const languages = [
  ['ar', 'Arabic'], ['zh-CN', 'Chinese (Simplified)'], ['zh-TW', 'Chinese (Traditional)'],
  ['nl', 'Dutch'], ['en', 'English'], ['fr', 'French'], ['de', 'German'],
  ['id', 'Indonesian'], ['it', 'Italian'], ['ja', 'Japanese'], ['ko', 'Korean'],
  ['pl', 'Polish'], ['pt', 'Portuguese (Brazil)'], ['ru', 'Russian'],
  ['es', 'Spanish'], ['tr', 'Turkish'], ['vi', 'Vietnamese'],
] as const;

const zhNames: Readonly<Record<string, string>> = zhNamesJson;

const zhSearchAliases: Readonly<Record<string, string>> = {
  ar: '阿语 阿拉伯文',
  de: '德文',
  en: '英文 美式英语',
  'en-GB': '英式英语 英国英语',
  es: '西语 西班牙文',
  'es-MX': '墨西哥西班牙语',
  fr: '法文',
  'fr-CA': '加拿大法语',
  id: '印尼语 印尼文',
  it: '意语 意大利文',
  ja: '日文',
  ko: '韩文 朝鲜语',
  lzh: '文言文 古文',
  nb: '书面挪威语',
  nl: '荷兰文',
  pl: '波兰文',
  pt: '葡语 葡萄牙文 巴西葡萄牙语',
  'pt-PT': '欧洲葡萄牙语',
  ru: '俄文',
  th: '泰文',
  tr: '土耳其文',
  uk: '乌克兰文',
  vi: '越语 越南文',
  yue: '广东话 广府话 粤文',
  'zh-CN': '中文（简体） 汉语 普通话',
  'zh-HK': '香港中文 香港繁体',
  'zh-TW': '中文（繁体） 正体中文 台湾中文',
};

const names = new Map<string, string>([
  ...apple.map(({ code, name }) => [code, name] as const),
  ...edge.map(({ code, name }) => [code, name] as const),
  ...google.map(({ code, name }) => [code, name] as const),
  ...languages,
  ['zh-HK', 'Chinese (Hong Kong)'],
]);

const englishAliases = new Map<string, Set<string>>();
function recordEnglishAlias(code: string, name: string) {
  let set = englishAliases.get(code);
  if (!set) {
    set = new Set();
    englishAliases.set(code, set);
  }
  set.add(name);
}
for (const catalog of [apple, edge, google]) {
  for (const { code, name } of catalog) recordEnglishAlias(code, name);
}
for (const [code, name] of languages) recordEnglishAlias(code, name);
recordEnglishAlias('zh-HK', 'Chinese (Hong Kong)');

const runtimeZhNames = new Map<string, string | null>();
let zhDisplayNames: Intl.DisplayNames | null | undefined;
let zhCollator: Intl.Collator | null | undefined;

function getZhDisplayNames(): Intl.DisplayNames | null {
  if (zhDisplayNames !== undefined) return zhDisplayNames;
  try {
    zhDisplayNames = typeof Intl !== 'undefined' && 'DisplayNames' in Intl
      ? new Intl.DisplayNames(['zh-CN'], { type: 'language' })
      : null;
  } catch {
    zhDisplayNames = null;
  }
  return zhDisplayNames;
}

function compareZh(left: string, right: string): number {
  if (zhCollator === undefined) {
    try {
      zhCollator = new Intl.Collator('zh-CN');
    } catch {
      zhCollator = null;
    }
  }
  return zhCollator ? zhCollator.compare(left, right) : left.localeCompare(right, 'zh-CN');
}

function chineseLanguageName(code: string): string | undefined {
  const staticName = zhNames[code];
  if (staticName) return staticName;
  const cached = runtimeZhNames.get(code);
  if (cached !== undefined) return cached ?? undefined;
  let resolved: string | null = null;
  const displayNames = getZhDisplayNames();
  if (displayNames) {
    try {
      const candidate = displayNames.of(code);
      if (candidate && candidate.toLowerCase() !== code.toLowerCase() && /[\u4e00-\u9fff]/.test(candidate)) {
        resolved = candidate;
      }
    } catch {
      resolved = null;
    }
  }
  if (runtimeZhNames.size < 256) runtimeZhNames.set(code, resolved);
  return resolved ?? undefined;
}

function resolveDisplayLocale(localeOrT?: ResolvedLocale | Translate): ResolvedLocale {
  if (typeof localeOrT === 'string') return localeOrT;
  if (typeof localeOrT === 'function') return localeOrT.locale ?? 'en';
  return 'en';
}

function languageSearchText(code: string, primaryName: string, extraEnglishName?: string): string | undefined {
  const parts = new Set<string>();
  const add = (value: string | undefined) => {
    if (value && value !== primaryName) parts.add(value);
  };
  add(extraEnglishName);
  add(names.get(code));
  const aliases = englishAliases.get(code);
  if (aliases) {
    for (const alias of aliases) add(alias);
  }
  add(chineseLanguageName(code));
  add(zhSearchAliases[code]);
  return parts.size > 0 ? [...parts].join(' ') : undefined;
}

export type LanguageSide = 'source' | 'target';

const providerLanguageCache = new Map<string, readonly LanguageOption[]>();

function activeCatalog(engine: TranslationEngine): readonly CatalogLanguage[] {
  return getRuntimeProviderLanguages(engine) ?? staticCatalog[engine];
}

function clearEngineCache(engine: TranslationEngine) {
  for (const key of providerLanguageCache.keys()) {
    const enginesPart = key.split(':')[0] ?? '';
    if (enginesPart.split(',').includes(engine)) providerLanguageCache.delete(key);
  }
}

function registerRuntimeAliases(engine: TranslationEngine) {
  const items = getRuntimeProviderLanguages(engine);
  if (!items) return;
  for (const item of items) {
    if (!names.has(item.code)) names.set(item.code, item.name);
    recordEnglishAlias(item.code, item.name);
  }
}

for (const engine of ['google', 'edge', 'apple'] as const) {
  registerRuntimeAliases(engine);
}

onRuntimeProviderLanguagesChange((engine) => {
  if (engine === null) {
    providerLanguageCache.clear();
    return;
  }
  registerRuntimeAliases(engine);
  clearEngineCache(engine);
});

export function autoDetectOption(t: Translate): LanguageOption {
  return { code: 'auto', name: t('autoDetect'), searchText: 'Auto-Detect 自动检测' };
}

export function providerLanguages(
  engine: TranslationEngine,
  side: LanguageSide,
  localeOrT?: ResolvedLocale | Translate,
): readonly LanguageOption[] {
  const locale = resolveDisplayLocale(localeOrT);
  const key = `${engine}:${side}:${locale}`;
  let cached = providerLanguageCache.get(key);
  if (!cached) {
    const items = activeCatalog(engine)
      .filter((language) => language[side])
      .map(({ code, name: catalogName }): LanguageOption => {
        const englishName = engine === 'apple' ? catalogName : (names.get(code) ?? catalogName);
        const displayName = locale === 'zh-CN' ? (chineseLanguageName(code) ?? englishName) : englishName;
        const searchText = languageSearchText(code, displayName, englishName);
        return searchText ? { code, name: displayName, searchText } : { code, name: displayName };
      });
    if (locale === 'zh-CN') {
      items.sort((left, right) => compareZh(left.name, right.name));
    }
    cached = items;
    providerLanguageCache.set(key, cached);
  }
  return cached;
}

export function providerLanguagesForEngines(
  engines: readonly TranslationEngine[],
  side: LanguageSide,
  localeOrT?: ResolvedLocale | Translate,
): readonly LanguageOption[] {
  if (engines.length === 0) return [];
  if (engines.length === 1) return providerLanguages(engines[0], side, localeOrT);
  const locale = resolveDisplayLocale(localeOrT);
  const key = `${engines.join(',')}:${side}:${locale}`;
  let cached = providerLanguageCache.get(key);
  if (!cached) {
    const seen = new Set<string>();
    const items: LanguageOption[] = [];
    for (const engine of engines) {
      for (const option of providerLanguages(engine, side, locale)) {
        if (seen.has(option.code)) continue;
        seen.add(option.code);
        items.push(option);
      }
    }
    if (locale === 'zh-CN') {
      items.sort((left, right) => compareZh(left.name, right.name));
    } else {
      items.sort((left, right) => left.name.localeCompare(right.name, 'en'));
    }
    cached = items;
    providerLanguageCache.set(key, cached);
  }
  return cached;
}

export function languageName(code: string, localeOrT?: ResolvedLocale | Translate) {
  const locale = resolveDisplayLocale(localeOrT);
  if (code === 'auto') {
    return typeof localeOrT === 'function' ? localeOrT('autoDetect') : (locale === 'zh-CN' ? '自动检测' : 'Auto-Detect');
  }
  if (code === 'mul') {
    return typeof localeOrT === 'function' ? localeOrT('multipleLanguages') : (locale === 'zh-CN' ? '多种语言' : 'Multiple languages');
  }
  if (code === 'und') {
    return typeof localeOrT === 'function' ? localeOrT('unknownLanguage') : (locale === 'zh-CN' ? '未知语言' : 'Unknown language');
  }
  if (locale === 'zh-CN') return chineseLanguageName(code) ?? names.get(code) ?? code;
  return names.get(code) ?? code;
}

export function supportsLanguage(engine: TranslationEngine, side: LanguageSide, code: string) {
  return side === 'source' && code === 'auto' || activeCatalog(engine).some((language) => language.code === code && language[side]);
}

export function supportsTranslation(engine: TranslationEngine, source: string, targets: string[]) {
  return supportsLanguage(engine, 'source', source) && targets.every((target) => supportsLanguage(engine, 'target', target));
}

export function matchesLanguage(code: string, name: string, query: string, searchText?: string) {
  const trimmed = query.trim();
  if (!trimmed) return true;
  const term = normalizeSearchText(trimmed);
  if (normalizeSearchText(name).includes(term) || normalizeSearchText(code).includes(term)) return true;
  const extra = searchText ?? languageSearchText(code, name);
  return Boolean(extra && normalizeSearchText(extra).includes(term));
}
