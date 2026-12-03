export type TranslationEngine = 'google' | 'edge' | 'apple';

export interface CatalogLanguage {
  code: string;
  name: string;
  source: boolean;
  target: boolean;
}

const runtimeCatalog: Partial<Record<TranslationEngine, readonly CatalogLanguage[]>> = {};
const listeners = new Set<(engine: TranslationEngine | null) => void>();

export function getRuntimeProviderLanguages(engine: TranslationEngine): readonly CatalogLanguage[] | undefined {
  return runtimeCatalog[engine];
}

export function onRuntimeProviderLanguagesChange(listener: (engine: TranslationEngine | null) => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function setRuntimeProviderLanguages(
  engine: TranslationEngine,
  items: readonly CatalogLanguage[] | undefined,
) {
  if (items && items.length > 0) {
    runtimeCatalog[engine] = items;
  } else {
    delete runtimeCatalog[engine];
  }
  for (const listener of listeners) listener(engine);
}

export function resetRuntimeProviderLanguages() {
  for (const engine of ['google', 'edge', 'apple'] as const) {
    delete runtimeCatalog[engine];
  }
  for (const listener of listeners) listener(null);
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
