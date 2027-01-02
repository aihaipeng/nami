import { describe, expect, it } from 'vitest';
import {
  TRANSLATION_VARIANT_CACHE_MAX_BYTES,
  TRANSLATION_VARIANT_CACHE_MAX_ENTRIES,
  TranslationVariantCache,
} from './translationCache';

describe('TranslationVariantCache', () => {
  it('caches strictly under actualEngine and supports auto -> concrete source aliases', () => {
    const cache = new TranslationVariantCache();
    expect(cache.maxEntries).toBe(TRANSLATION_VARIANT_CACHE_MAX_ENTRIES);
    expect(cache.maxBytes).toBe(TRANSLATION_VARIANT_CACHE_MAX_BYTES);

    // Fallback produced by google must NOT pollute edge.
    cache.set('auto', 'zh-CN', 'Hello', {
      translatedText: '你好',
      actualEngine: 'google',
      resolvedSource: 'en',
      detections: [],
    });

    expect(cache.get('edge', 'auto', 'zh-CN', 'Hello')).toBeUndefined();
    expect(cache.get('google', 'auto', 'zh-CN', 'Hello')?.translatedText).toBe('你好');
    expect(cache.get('google', 'en', 'zh-CN', 'Hello')?.translatedText).toBe('你好');

    // Empty translations are ignored.
    cache.set('auto', 'ja', 'Hello', {
      translatedText: '',
      actualEngine: 'edge',
      resolvedSource: 'en',
      detections: [],
    });
    expect(cache.get('edge', 'auto', 'ja', 'Hello')).toBeUndefined();
  });

  it('enforces maxEntries and maxBytes LRU limits, rejects oversized entries, and supports scope deletion', () => {
    const cache = new TranslationVariantCache(3, 1024);
    for (let i = 0; i < 4; i++) {
      cache.set('en', 'zh-CN', `text-${i}`, {
        translatedText: `译文-${i}`,
        actualEngine: 'edge',
        resolvedSource: 'en',
        detections: [],
      }, i < 2 ? 'rec-a' : 'rec-b');
    }
    expect(cache.size).toBe(3);
    expect(cache.get('edge', 'en', 'zh-CN', 'text-0', 'rec-a')).toBeUndefined();
    expect(cache.get('edge', 'en', 'zh-CN', 'text-1', 'rec-a')).toBeTruthy();

    // Delete by scope clears only matching record entries.
    expect(cache.deleteByScope('rec-b')).toBe(2);
    expect(cache.size).toBe(1);

    // Oversized single entry (> maxBytes) is skipped without disturbing existing entries.
    cache.set('en', 'zh-CN', 'big', {
      translatedText: 'x'.repeat(800),
      actualEngine: 'google',
      resolvedSource: 'en',
      detections: [],
    }, 'rec-c');
    expect(cache.get('google', 'en', 'zh-CN', 'big', 'rec-c')).toBeUndefined();
    expect(cache.size).toBe(1);

    // trimToBytes evicts oldest entries down to target budget.
    cache.trimToBytes(0);
    expect(cache.size).toBe(0);
    expect(cache.bytes).toBe(0);
  });

  it('uses compact fingerprint keys so large drafts fit under 256 KB and alias auto -> concrete source', () => {
    const cache = new TranslationVariantCache();
    const sourceText = 'a'.repeat(70_000);
    const translated = '译'.repeat(20_000);
    cache.set('auto', 'zh-CN', sourceText, {
      translatedText: translated,
      actualEngine: 'edge',
      resolvedSource: 'en',
      detections: [],
    });
    expect(cache.bytes).toBeLessThanOrEqual(TRANSLATION_VARIANT_CACHE_MAX_BYTES);
    expect(cache.get('edge', 'auto', 'zh-CN', sourceText)?.translatedText).toBe(translated);
    expect(cache.get('edge', 'en', 'zh-CN', sourceText)?.translatedText).toBe(translated);
  });

  it('expires stale entries lazily on get() and eagerly via pruneExpired()', () => {
    const cache = new TranslationVariantCache(4, 8192, 60_000);
    const t0 = 1_000_000;
    cache.set('en', 'zh-CN', 'first', {
      translatedText: '一',
      actualEngine: 'edge',
      resolvedSource: 'en',
      detections: [],
    }, 'rec-1', t0);
    cache.set('en', 'zh-CN', 'second', {
      translatedText: '二',
      actualEngine: 'edge',
      resolvedSource: 'en',
      detections: [],
    }, 'rec-2', t0 + 30_000);

    expect(cache.get('edge', 'en', 'zh-CN', 'first', 'rec-1', t0 + 60_000)).toBeUndefined();
    expect(cache.size).toBe(1);
    expect(cache.get('edge', 'en', 'zh-CN', 'second', 'rec-2', t0 + 60_000)?.translatedText).toBe('二');

    expect(cache.pruneExpired(t0 + 90_000)).toBe(1);
    expect(cache.size).toBe(0);
    expect(cache.bytes).toBe(0);
  });
});
