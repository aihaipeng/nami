import google from './languages/google.json';
import edge from './languages/edge.json';
import apple from './languages/apple.json';
import type { Translate } from './i18n';

export interface CatalogLanguage {
  code: string;
  name: string;
  source: boolean;
  target: boolean;
}

const staticCatalog: Record<TranslationEngine, readonly CatalogLanguage[]> = { google, edge, apple };
const runtimeCatalog: Partial<Record<TranslationEngine, readonly CatalogLanguage[]>> = {};

export const languages = [
  ['ar', 'Arabic'], ['zh-CN', 'Chinese (Simplified)'], ['zh-TW', 'Chinese (Traditional)'],
  ['nl', 'Dutch'], ['en', 'English'], ['fr', 'French'], ['de', 'German'],
  ['id', 'Indonesian'], ['it', 'Italian'], ['ja', 'Japanese'], ['ko', 'Korean'],
  ['pl', 'Polish'], ['pt', 'Portuguese (Brazil)'], ['ru', 'Russian'],
  ['es', 'Spanish'], ['tr', 'Turkish'], ['vi', 'Vietnamese'],
] as const;

const names = new Map<string, string>([
  ...apple.map(({ code, name }) => [code, name] as const),
  ...edge.map(({ code, name }) => [code, name] as const),
  ...google.map(({ code, name }) => [code, name] as const),
  ...languages,
  ['zh-HK', 'Chinese (Hong Kong)'],
]);

export type TranslationEngine = 'google' | 'edge' | 'apple';
export type LanguageSide = 'source' | 'target';

const providerLanguageCache = new Map<string, readonly { code: string; name: string }[]>();

function activeCatalog(engine: TranslationEngine): readonly CatalogLanguage[] {
  return runtimeCatalog[engine] ?? staticCatalog[engine];
}

export function setRuntimeProviderLanguages(
  engine: TranslationEngine,
  items: readonly CatalogLanguage[] | undefined,
) {
  if (items && items.length > 0) {
    runtimeCatalog[engine] = items;
    for (const item of items) {
      if (!names.has(item.code)) names.set(item.code, item.name);
    }
  } else {
    delete runtimeCatalog[engine];
  }
  providerLanguageCache.delete(`${engine}:source`);
  providerLanguageCache.delete(`${engine}:target`);
}

export function resetRuntimeProviderLanguages() {
  for (const engine of ['google', 'edge', 'apple'] as const) {
    delete runtimeCatalog[engine];
  }
  providerLanguageCache.clear();
}

export function providerLanguages(engine: TranslationEngine, side: LanguageSide) {
  const key = `${engine}:${side}`;
  let cached = providerLanguageCache.get(key);
  if (!cached) {
    cached = activeCatalog(engine)
      .filter((language) => language[side])
      .map(({ code, name }) => ({ code, name: engine === 'apple' ? name : languageName(code) }));
    providerLanguageCache.set(key, cached);
  }
  return cached;
}

export function languageName(code: string, t?: Translate) {
  if (code === 'auto') return t ? t('autoDetect') : 'Auto-Detect';
  if (code === 'mul') return t ? t('multipleLanguages') : 'Multiple languages';
  if (code === 'und') return t ? t('unknownLanguage') : 'Unknown language';
  return names.get(code) ?? code;
}

export function supportsLanguage(engine: TranslationEngine, side: LanguageSide, code: string) {
  return side === 'source' && code === 'auto' || activeCatalog(engine).some((language) => language.code === code && language[side]);
}

export function supportsTranslation(engine: TranslationEngine, source: string, targets: string[]) {
  return supportsLanguage(engine, 'source', source) && targets.every((target) => supportsLanguage(engine, 'target', target));
}

const normalizedCache = new Map<string, string>();

export function normalizeSearchText(value: string) {
  let normalized = normalizedCache.get(value);
  if (normalized === undefined) {
    normalized = value.normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
    if (normalizedCache.size < 2048) normalizedCache.set(value, normalized);
  }
  return normalized;
}

export function matchesLanguage(code: string, name: string, query: string) {
  const trimmed = query.trim();
  if (!trimmed) return true;
  const term = normalizeSearchText(trimmed);
  return normalizeSearchText(name).includes(term) || normalizeSearchText(code).includes(term);
}
