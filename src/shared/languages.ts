import google from './languages/google.json';
import edge from './languages/edge.json';
import apple from './languages/apple.json';
import type { Translate } from './i18n';

const catalog = { google, edge, apple };

export const languages = [
  ['ar', 'Arabic'], ['zh-CN', 'Chinese (Simplified)'], ['zh-TW', 'Chinese (Traditional)'],
  ['nl', 'Dutch'], ['en', 'English'], ['fr', 'French'], ['de', 'German'],
  ['id', 'Indonesian'], ['it', 'Italian'], ['ja', 'Japanese'], ['ko', 'Korean'],
  ['pl', 'Polish'], ['pt', 'Portuguese (Brazil)'], ['ru', 'Russian'],
  ['es', 'Spanish'], ['tr', 'Turkish'], ['vi', 'Vietnamese'],
] as const;

const names = new Map<string, string>([...catalog.apple.map(({ code, name }) => [code, name] as const), ...catalog.edge.map(({ code, name }) => [code, name] as const), ...catalog.google.map(({ code, name }) => [code, name] as const), ...languages]);

export type TranslationEngine = keyof typeof catalog;
export type LanguageSide = 'source' | 'target';

const providerLanguageCache = new Map<string, readonly { code: string; name: string }[]>();

export function providerLanguages(engine: TranslationEngine, side: LanguageSide) {
  const key = `${engine}:${side}`;
  let cached = providerLanguageCache.get(key);
  if (!cached) {
    cached = catalog[engine]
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
  return side === 'source' && code === 'auto' || catalog[engine].some((language) => language.code === code && language[side]);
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
