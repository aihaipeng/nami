import { describe, expect, it } from 'vitest';
import {
  CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES,
  CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES,
  ClipboardTranslationCache,
  estimateClipboardTranslationBytes,
  type CachedClipboardTranslation,
} from './translationSession';

import { createTargetSlot } from '../shared/translationCache';

function makeEntry(recordId: string, draft = 'Hello world', primary = '你好世界'): Omit<CachedClipboardTranslation, 'bytes'> {
  return {
    recordId,
    draft,
    activeTab: 'primary',
    userPickedTab: false,
    source: 'auto',
    detectedSource: 'en',
    primary: 'zh-CN',
    secondary: 'en',
    sourceEngine: 'edge',
    sessionBaseEngine: null,
    sourceManualLocked: false,
    slots: [
      { ...createTargetSlot('zh-CN', 'edge'), actualEngine: 'edge', text: primary },
      { ...createTargetSlot('en', 'edge'), actualEngine: 'edge', text: draft },
    ],
    retryingSlots: [false, false],
    notice: null,
    serviceError: null,
    syncedPreferences: { sourceLanguage: 'auto', primaryLanguage: 'zh-CN', secondaryLanguage: 'en' },
  };
}

describe('ClipboardTranslationCache', () => {
  it('enforces the bounded LRU limit and refreshes recency on get()', () => {
    const cache = new ClipboardTranslationCache();
    expect(cache.maxEntries).toBe(CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES);
    expect(cache.maxBytes).toBe(CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES);

    for (let i = 1; i <= CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES; i++) {
      expect(cache.set(`rec-${i}`, makeEntry(`rec-${i}`))).toEqual([]);
    }
    expect(cache.size).toBe(CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES);

    // Touch rec-1 so rec-2 becomes the least recently used entry.
    expect(cache.get('rec-1')?.recordId).toBe('rec-1');

    // Inserting one more evicts rec-2 (not rec-1).
    const nextId = `rec-${CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES + 1}`;
    expect(cache.set(nextId, makeEntry(nextId))).toEqual(['rec-2']);
    expect(cache.size).toBe(CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES);
    expect(cache.peek('rec-1')).toBeTruthy();
    expect(cache.peek('rec-2')).toBeUndefined();
    expect(cache.peek(nextId)).toBeTruthy();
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

  it('expires stale entries on TTL while preserving keepRecordId during active pruning', () => {
    const cache = new ClipboardTranslationCache(8, CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES, 60_000);
    const t0 = 2_000_000;
    cache.set('rec-active', makeEntry('rec-active', 'active', '活跃'), t0);
    cache.set('rec-idle', makeEntry('rec-idle', 'idle', '闲置'), t0);
    cache.set('rec-fresh', makeEntry('rec-fresh', 'fresh', '新鲜'), t0 + 40_000);

    // Active record stays protected and gets its TTL refreshed while expired inactive record is evicted.
    expect(cache.pruneExpired(t0 + 65_000, 'rec-active')).toEqual(['rec-idle']);
    expect(cache.size).toBe(2);
    expect(cache.peek('rec-idle', t0 + 65_000)).toBeUndefined();
    expect(cache.peek('rec-active', t0 + 65_000)).toBeTruthy();
    expect(cache.peek('rec-fresh', t0 + 65_000)).toBeTruthy();

    // Active reads with ignoreExpiry survive clock jumps / sleep wakeups and refresh TTL.
    expect(cache.peek('rec-active', t0 + 200_000, { ignoreExpiry: true })?.recordId).toBe('rec-active');
    expect(cache.peek('rec-active', t0 + 210_000)?.recordId).toBe('rec-active');

    // Once unprotected and past refreshed TTL, expired entries drop cleanly and byte count returns to 0.
    expect(cache.pruneExpired(t0 + 300_000)).toEqual(['rec-active', 'rec-fresh']);
    expect(cache.size).toBe(0);
    expect(cache.bytes).toBe(0);
  });
});
