import { describe, expect, it } from 'vitest';
import {
  CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES,
  CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES,
  ClipboardTranslationCache,
  estimateClipboardTranslationBytes,
  type CachedClipboardTranslation,
} from './translationSession';

function makeEntry(recordId: string, draft = 'Hello world', primary = '你好世界'): Omit<CachedClipboardTranslation, 'bytes'> {
  return {
    recordId,
    draft,
    activeTab: 'primary',
    source: 'auto',
    detectedSource: 'en',
    primary: 'zh-CN',
    secondary: 'en',
    cachedResults: [primary, draft],
    completedOutput: {
      id: `out-${recordId}`,
      text: draft,
      sourceLanguage: 'en',
      translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
      targetLanguages: ['zh-CN', 'en'],
      translations: [primary, draft],
    },
    partial: null,
    partialEngine: null,
    partialTicket: null,
    failedRequest: null,
    notice: null,
    serviceError: null,
    sessionEngine: null,
    translating: false,
    retrying: false,
    syncedPreferences: { sourceLanguage: 'auto', primaryLanguage: 'zh-CN', secondaryLanguage: 'en' },
  };
}

describe('ClipboardTranslationCache', () => {
  it('enforces the 20-entry LRU limit and refreshes recency on get()', () => {
    const cache = new ClipboardTranslationCache();
    expect(cache.maxEntries).toBe(CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES);
    expect(cache.maxBytes).toBe(CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES);

    for (let i = 1; i <= 20; i++) {
      expect(cache.set(`rec-${i}`, makeEntry(`rec-${i}`))).toEqual([]);
    }
    expect(cache.size).toBe(20);

    // Touch rec-1 so rec-2 becomes the least recently used entry.
    expect(cache.get('rec-1')?.recordId).toBe('rec-1');

    // Inserting rec-21 evicts rec-2 (not rec-1).
    expect(cache.set('rec-21', makeEntry('rec-21'))).toEqual(['rec-2']);
    expect(cache.size).toBe(20);
    expect(cache.peek('rec-1')).toBeTruthy();
    expect(cache.peek('rec-2')).toBeUndefined();
    expect(cache.peek('rec-21')).toBeTruthy();
  });

  it('enforces the 1 MiB byte budget via LRU eviction and rejects single oversized entries', () => {
    const cache = new ClipboardTranslationCache(20, 4096);
    const largeText = 'a'.repeat(300); // ~300*2*4 = ~2400+ bytes across draft/results/output
    const entryA = makeEntry('a', largeText, largeText);
    const entryB = makeEntry('b', largeText, largeText);
    const sizeA = estimateClipboardTranslationBytes(entryA);
    expect(sizeA).toBeGreaterThan(2048);
    expect(sizeA).toBeLessThan(4096);

    expect(cache.set('a', entryA)).toEqual([]);
    expect(cache.bytes).toBe(sizeA);

    // Adding b exceeds 4096 bytes so a must be evicted first.
    expect(cache.set('b', entryB)).toEqual(['a']);
    expect(cache.size).toBe(1);
    expect(cache.peek('a')).toBeUndefined();
    expect(cache.peek('b')).toBeTruthy();
    expect(cache.bytes).toBe(estimateClipboardTranslationBytes(entryB));

    // Oversized single entry (> maxBytes) is rejected without disturbing existing entries.
    const huge = makeEntry('huge', 'x'.repeat(2000), 'y'.repeat(2000));
    expect(estimateClipboardTranslationBytes(huge)).toBeGreaterThan(4096);
    expect(cache.set('huge', huge)).toEqual(['huge']);
    expect(cache.peek('huge')).toBeUndefined();
    expect(cache.peek('b')).toBeTruthy();
  });

  it('updates byte accounting accurately on overwrite, delete, and clear', () => {
    const cache = new ClipboardTranslationCache();
    cache.set('rec-1', makeEntry('rec-1', 'short', '短'));
    const initialBytes = cache.bytes;
    cache.set('rec-1', makeEntry('rec-1', 'much longer text'.repeat(10), '更长的译文'.repeat(10)));
    expect(cache.size).toBe(1);
    expect(cache.bytes).toBeGreaterThan(initialBytes);

    expect(cache.delete('rec-1')).toBe(true);
    expect(cache.size).toBe(0);
    expect(cache.bytes).toBe(0);
    expect(cache.delete('rec-1')).toBe(false);

    cache.set('rec-2', makeEntry('rec-2'));
    cache.clear();
    expect(cache.size).toBe(0);
    expect(cache.bytes).toBe(0);
  });
});
