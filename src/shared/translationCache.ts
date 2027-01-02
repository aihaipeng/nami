import type { LanguageDetection } from './contracts';
import { supportsLanguage, type TranslationEngine as Engine } from './languages';
import { translationFallbackChain } from './translationServices';

export const TRANSLATION_STRATEGY_VERSION = 1;
export const TRANSLATION_VARIANT_CACHE_MAX_ENTRIES = 16;
export const TRANSLATION_VARIANT_CACHE_MAX_BYTES = 256 * 1024;
export const TRANSLATION_VARIANT_CACHE_TTL_MS = 15 * 60 * 1000;
const VARIANT_METADATA_BYTES = 128;

export interface CachedTranslationVariant {
  translatedText: string;
  actualEngine: Engine;
  resolvedSource: string;
  detections: LanguageDetection[];
}

export interface TargetSlotState {
  targetLanguage: string;
  requestedEngine: Engine;
  actualEngine: Engine | null;
  manualLocked: boolean;
  text: string;
  pending: boolean;
  error: string | null;
  unsupportedReason: 'source' | 'target' | null;
  lastFailedEngine: Engine | null;
  requestRevision: number;
}

export function createTargetSlot(targetLanguage: string, engine: Engine): TargetSlotState {
  return {
    targetLanguage,
    requestedEngine: engine,
    actualEngine: null,
    manualLocked: false,
    text: '',
    pending: false,
    error: null,
    unsupportedReason: null,
    lastFailedEngine: null,
    requestRevision: 0,
  };
}

function utf16Bytes(value: string | null | undefined): number {
  return value ? value.length * 2 : 0;
}

function textFingerprint(text: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 5381;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    h1 ^= ch;
    h1 = Math.imul(h1, 0x01000193);
    h2 = Math.imul(h2, 33) ^ ch;
  }
  return `${text.length}:${(h1 >>> 0).toString(36)}:${(h2 >>> 0).toString(36)}`;
}

function variantCacheKey(
  engine: Engine,
  source: string,
  target: string,
  text: string,
  scope?: string,
): string {
  return JSON.stringify([scope ?? '', engine, source, target, TRANSLATION_STRATEGY_VERSION, textFingerprint(text)]);
}

function concreteSourceLanguage(requestedSource: string, resolvedSource: string): string | null {
  if (requestedSource !== 'auto') return null;
  if (!resolvedSource || resolvedSource === 'auto' || resolvedSource === 'und' || resolvedSource === 'mul') {
    return null;
  }
  return resolvedSource;
}

export function estimateTranslationVariantBytes(
  key: string,
  entry: CachedTranslationVariant,
): number {
  let bytes = VARIANT_METADATA_BYTES
    + utf16Bytes(key)
    + utf16Bytes(entry.translatedText)
    + utf16Bytes(entry.actualEngine)
    + utf16Bytes(entry.resolvedSource);
  for (const detection of entry.detections) {
    bytes += 32 + utf16Bytes(detection.rawLanguage) + utf16Bytes(detection.language);
  }
  return bytes;
}

interface StoredVariant {
  scope?: string;
  value: CachedTranslationVariant;
  bytes: number;
  expiresAt: number;
}

/**
 * Bounded LRU cache of successful translation outputs keyed strictly by `actualEngine`.
 * Failed engines are never recorded, preventing fallback results from polluting manual retries.
 */
export class TranslationVariantCache {
  private readonly entries = new Map<string, StoredVariant>();
  private totalBytes = 0;
  readonly maxEntries: number;
  readonly maxBytes: number;
  readonly ttlMs: number;

  constructor(
    maxEntries = TRANSLATION_VARIANT_CACHE_MAX_ENTRIES,
    maxBytes = TRANSLATION_VARIANT_CACHE_MAX_BYTES,
    ttlMs = TRANSLATION_VARIANT_CACHE_TTL_MS,
  ) {
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.ttlMs = ttlMs;
  }

  get size(): number {
    return this.entries.size;
  }

  get bytes(): number {
    return this.totalBytes;
  }

  get(
    engine: Engine,
    source: string,
    target: string,
    text: string,
    scope?: string,
    now = Date.now(),
  ): CachedTranslationVariant | undefined {
    const key = variantCacheKey(engine, source, target, text, scope);
    const existing = this.entries.get(key);
    if (!existing) return undefined;
    if (existing.expiresAt <= now) {
      this.entries.delete(key);
      this.totalBytes -= existing.bytes;
      return undefined;
    }
    this.entries.delete(key);
    this.entries.set(key, existing);
    return existing.value;
  }

  private writeKey(key: string, value: CachedTranslationVariant, scope?: string, now = Date.now()): boolean {
    if (this.maxEntries <= 0 || this.maxBytes <= 0 || this.ttlMs <= 0) return false;
    const bytes = estimateTranslationVariantBytes(key, value);
    if (bytes > this.maxBytes) return false;
    this.pruneExpired(now);
    const previous = this.entries.get(key);
    if (previous) {
      this.totalBytes -= previous.bytes;
      this.entries.delete(key);
    }
    while (this.entries.size >= this.maxEntries || this.totalBytes + bytes > this.maxBytes) {
      const oldestKey = this.entries.keys().next().value;
      if (oldestKey === undefined) break;
      const oldest = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldest) this.totalBytes -= oldest.bytes;
    }
    this.entries.set(key, { scope, value, bytes, expiresAt: now + this.ttlMs });
    this.totalBytes += bytes;
    return true;
  }

  set(
    requestedSource: string,
    target: string,
    text: string,
    entry: CachedTranslationVariant,
    scope?: string,
    now = Date.now(),
  ): void {
    if (!entry.translatedText) return;
    this.writeKey(variantCacheKey(entry.actualEngine, requestedSource, target, text, scope), entry, scope, now);
    const concrete = concreteSourceLanguage(requestedSource, entry.resolvedSource);
    if (concrete) {
      this.writeKey(variantCacheKey(entry.actualEngine, concrete, target, text, scope), entry, scope, now);
    }
  }

  pruneExpired(now = Date.now()): number {
    let removed = 0;
    for (const [key, stored] of this.entries) {
      if (stored.expiresAt > now) continue;
      this.entries.delete(key);
      this.totalBytes -= stored.bytes;
      removed += 1;
    }
    return removed;
  }

  trimToBytes(maxAllowedBytes: number): void {
    const limit = Math.max(0, maxAllowedBytes);
    while (this.totalBytes > limit) {
      const oldestKey = this.entries.keys().next().value;
      if (oldestKey === undefined) break;
      const oldest = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldest) this.totalBytes -= oldest.bytes;
    }
  }

  deleteByScope(scope: string): number {
    let removed = 0;
    for (const [key, stored] of this.entries) {
      if (stored.scope !== scope) continue;
      this.entries.delete(key);
      this.totalBytes -= stored.bytes;
      removed += 1;
    }
    return removed;
  }

  clear(): void {
    this.entries.clear();
    this.totalBytes = 0;
  }
}

export function lookupCachedTranslationVariant(
  cache: TranslationVariantCache,
  engine: Engine,
  allowFallback: boolean,
  appleAvailable: boolean,
  source: string,
  target: string,
  text: string,
  scope?: string,
): CachedTranslationVariant | undefined {
  const direct = cache.get(engine, source, target, text, scope);
  if (direct) return direct;
  if (!allowFallback) return undefined;
  if (supportsLanguage(engine, 'source', source) && supportsLanguage(engine, 'target', target)) {
    return undefined;
  }
  const fallbackEngine = translationFallbackChain(engine, appleAvailable).find(
    (candidate) => candidate !== engine
      && supportsLanguage(candidate, 'source', source)
      && supportsLanguage(candidate, 'target', target),
  );
  return fallbackEngine ? cache.get(fallbackEngine, source, target, text, scope) : undefined;
}

export function slotNeedsAutoFallbackReeval(slot: TargetSlotState, nextAutoFallback: boolean): boolean {
  if (slot.manualLocked) return false;
  if (nextAutoFallback) {
    return slot.unsupportedReason !== null || slot.error !== null;
  }
  return (slot.actualEngine !== null && slot.actualEngine !== slot.requestedEngine) || slot.pending;
}

export function isUniformSlotEngine(
  sourceEngine: Engine,
  slots: readonly [TargetSlotState, TargetSlotState],
  nextEngine: Engine,
): boolean {
  return sourceEngine === nextEngine
    && slots.every((slot) => (
      slot.requestedEngine === nextEngine
      && (slot.actualEngine ?? nextEngine) === nextEngine
      && !slot.error
      && !slot.unsupportedReason
      && Boolean(slot.text)
    ));
}
