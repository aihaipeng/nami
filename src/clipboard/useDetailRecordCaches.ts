import { useRef } from 'react';
import type { ClipboardDetailData } from './detailViewDescriptors';
import { releaseImagePaletteCanvas } from './imagePalette';
import { evictDetailLinkPreviewCacheByRecordId } from './linkPreview';
import type { DetailTextAnalysis } from './smartDetail';

export const MAX_PALETTE_CACHE_ENTRIES = 256;
export const DETAIL_TRANSIENT_CACHE_TTL_MS = 10 * 60 * 1000;
const MAX_DETAIL_CACHE_ENTRIES = 6;
const MAX_DETAIL_CACHE_BYTES = 512 * 1024;
const MAX_FILE_TEXT_PREVIEW_CACHE_ENTRIES = 4;
const MAX_FILE_TEXT_PREVIEW_CACHE_BYTES = 256 * 1024;
const MAX_SMART_TAB_CACHE_ENTRIES = 8;
const MAX_SMART_TAB_CACHE_BYTES = 512 * 1024;
export const MAX_DETAIL_ANALYSIS_CACHE_ENTRIES = 16;
export const MAX_DETAIL_ANALYSIS_CACHE_BYTES = 512 * 1024;

// Color palettes are tiny string arrays (<=5 hex codes) and outlive detail collapse/hibernation.
const detailPaletteCache = new Map<string, string[]>();

export function clearDetailPaletteCache() {
  detailPaletteCache.clear();
}

interface FileTextPreviewCacheEntry {
  text: string;
  isCode: boolean;
  truncated: boolean;
  bytes: number;
  expiresAt: number;
}

interface SmartTabCacheEntry {
  recordId: string;
  tabKey: string;
  rawText: string;
  value: unknown;
  bytes: number;
  expiresAt: number;
}

interface DetailAnalysisCacheEntry {
  configKey: string;
  rawText: string;
  value: DetailTextAnalysis;
  bytes: number;
  expiresAt: number;
}

function estimateDetailAnalysisBytes(rawText: string, value: DetailTextAnalysis): number {
  let total = rawText.length * 2 + 64;
  if (value.recognized) {
    const { leading, trimmed, trailing, match } = value.recognized;
    if (trimmed !== rawText) {
      total += (leading.length + trimmed.length + trailing.length) * 2;
    }
    total += estimateSmartTabValueBytes(match);
  }
  if (value.smart) {
    total += estimateSmartTabValueBytes(value.smart);
  }
  return total;
}

function estimateSmartTabValueBytes(value: unknown, depth = 0): number {
  if (value === null || value === undefined) return 8;
  if (typeof value === 'string') return value.length * 2;
  if (typeof value !== 'object') return 8;
  if (depth > 16) return 32;
  if (Array.isArray(value)) {
    let total = 32;
    for (let i = 0; i < value.length; i += 1) {
      total += estimateSmartTabValueBytes(value[i], depth + 1);
    }
    return total;
  }
  let total = 32;
  for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
    total += k.length * 2 + estimateSmartTabValueBytes(v, depth + 1);
  }
  return total;
}

function estimateDetailCacheBytes(record: ClipboardDetailData): number {
  let total = (
    record.text.length
    + (record.ocrText?.length ?? 0)
    + (record.title?.length ?? 0)
    + (record.linkPreview?.title?.length ?? 0)
    + (record.linkPreview?.imageUrl?.length ?? 0)
    + (record.linkPreview?.finalUrl?.length ?? 0)
    + (record.imagePalette ? record.imagePalette.length * 7 : 0)
  ) * 2;
  for (const file of record.files) {
    total += (file.path.length + file.name.length + (file.iconDataUrl?.length ?? 0)) * 2;
  }
  return total;
}

export function useDetailRecordCaches(onInvalidateRecord?: (recordId: string) => void) {
  const onInvalidateRecordRef = useRef(onInvalidateRecord);
  onInvalidateRecordRef.current = onInvalidateRecord;

  const paletteRecord = useRef<string | null>(null);
  const detailCacheRef = useRef(new Map<string, { record: ClipboardDetailData; bytes: number; expiresAt: number }>());
  const detailCacheBytesRef = useRef(0);
  const fileTextPreviewCacheRef = useRef(new Map<string, FileTextPreviewCacheEntry>());
  const fileTextPreviewCacheBytesRef = useRef(0);
  const paletteCacheRef = useRef(detailPaletteCache);
  const smartTabCacheRef = useRef(new Map<string, SmartTabCacheEntry>());
  const smartTabCacheBytesRef = useRef(0);
  const detailAnalysisCacheRef = useRef(new Map<string, DetailAnalysisCacheEntry>());
  const detailAnalysisCacheBytesRef = useRef(0);

  const clearFileTextPreviewCache = () => {
    fileTextPreviewCacheRef.current.clear();
    fileTextPreviewCacheBytesRef.current = 0;
  };

  const getFileTextPreviewCache = (key: string, now = Date.now()) => {
    const cache = fileTextPreviewCacheRef.current;
    const entry = cache.get(key);
    if (!entry) return undefined;
    cache.delete(key);
    if (entry.expiresAt <= now) {
      fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - entry.bytes);
      return undefined;
    }
    entry.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
    cache.set(key, entry);
    return entry;
  };

  const deleteFileTextPreviewCacheForRecord = (recordId: string) => {
    const prefix = `${recordId}:`;
    for (const [key, entry] of fileTextPreviewCacheRef.current.entries()) {
      if (!key.startsWith(prefix)) continue;
      fileTextPreviewCacheRef.current.delete(key);
      fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - entry.bytes);
    }
  };

  const putFileTextPreviewCache = (key: string, text: string, isCode: boolean, truncated: boolean, now = Date.now()) => {
    const cache = fileTextPreviewCacheRef.current;
    const existing = cache.get(key);
    if (existing) {
      cache.delete(key);
      fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - existing.bytes);
    }
    const bytes = text.length * 2;
    if (bytes > MAX_FILE_TEXT_PREVIEW_CACHE_BYTES) return;
    cache.set(key, { text, isCode, truncated, bytes, expiresAt: now + DETAIL_TRANSIENT_CACHE_TTL_MS });
    fileTextPreviewCacheBytesRef.current += bytes;
    while (cache.size > MAX_FILE_TEXT_PREVIEW_CACHE_ENTRIES || fileTextPreviewCacheBytesRef.current > MAX_FILE_TEXT_PREVIEW_CACHE_BYTES) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      const removed = cache.get(oldest);
      cache.delete(oldest);
      if (removed) {
        fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - removed.bytes);
      }
    }
  };

  const clearDetailAnalysisCache = () => {
    detailAnalysisCacheRef.current.clear();
    detailAnalysisCacheBytesRef.current = 0;
  };

  const deleteDetailAnalysisCacheEntry = (key: string) => {
    const existing = detailAnalysisCacheRef.current.get(key);
    if (!existing) return;
    detailAnalysisCacheRef.current.delete(key);
    detailAnalysisCacheBytesRef.current = Math.max(0, detailAnalysisCacheBytesRef.current - existing.bytes);
  };

  const deleteDetailAnalysisCacheForRecord = (recordId: string) => {
    deleteDetailAnalysisCacheEntry(recordId);
  };

  const getOrComputeDetailAnalysis = (
    recordId: string,
    configKey: string,
    rawText: string,
    compute: () => DetailTextAnalysis,
    now = Date.now(),
  ): DetailTextAnalysis => {
    const cache = detailAnalysisCacheRef.current;
    const existing = cache.get(recordId);
    if (existing) {
      if (existing.expiresAt > now && existing.configKey === configKey && existing.rawText === rawText) {
        cache.delete(recordId);
        existing.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
        cache.set(recordId, existing);
        return existing.value;
      }
      deleteDetailAnalysisCacheEntry(recordId);
    }
    const value = compute();
    const bytes = estimateDetailAnalysisBytes(rawText, value);
    if (bytes <= MAX_DETAIL_ANALYSIS_CACHE_BYTES) {
      cache.set(recordId, { configKey, rawText, value, bytes, expiresAt: now + DETAIL_TRANSIENT_CACHE_TTL_MS });
      detailAnalysisCacheBytesRef.current += bytes;
      while (cache.size > MAX_DETAIL_ANALYSIS_CACHE_ENTRIES || detailAnalysisCacheBytesRef.current > MAX_DETAIL_ANALYSIS_CACHE_BYTES) {
        const oldest = cache.keys().next().value;
        if (oldest === undefined) break;
        deleteDetailAnalysisCacheEntry(oldest);
      }
    }
    return value;
  };

  const clearSmartTabCache = () => {
    smartTabCacheRef.current.clear();
    smartTabCacheBytesRef.current = 0;
    clearDetailAnalysisCache();
  };

  const deleteSmartTabCacheEntry = (key: string) => {
    const existing = smartTabCacheRef.current.get(key);
    if (!existing) return;
    smartTabCacheRef.current.delete(key);
    smartTabCacheBytesRef.current = Math.max(0, smartTabCacheBytesRef.current - existing.bytes);
  };

  const deleteSmartTabCacheForRecord = (recordId: string) => {
    for (const [key, entry] of smartTabCacheRef.current.entries()) {
      if (entry.recordId === recordId) {
        smartTabCacheRef.current.delete(key);
        smartTabCacheBytesRef.current = Math.max(0, smartTabCacheBytesRef.current - entry.bytes);
      }
    }
    deleteDetailAnalysisCacheForRecord(recordId);
  };

  const deleteSmartTabCacheByTabKeys = (tabKeys: readonly string[]) => {
    for (const [key, entry] of smartTabCacheRef.current.entries()) {
      if (tabKeys.includes(entry.tabKey)) {
        smartTabCacheRef.current.delete(key);
        smartTabCacheBytesRef.current = Math.max(0, smartTabCacheBytesRef.current - entry.bytes);
      }
    }
  };

  const getOrComputeSmartTab = <T,>(
    recordId: string,
    tabKey: string,
    rawText: string,
    compute: () => T,
    now = Date.now(),
  ): T => {
    const cache = smartTabCacheRef.current;
    const key = `${recordId}:${tabKey}`;
    const existing = cache.get(key);
    if (existing) {
      if (existing.expiresAt > now && existing.rawText === rawText) {
        cache.delete(key);
        existing.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
        cache.set(key, existing);
        return existing.value as T;
      }
      deleteSmartTabCacheEntry(key);
    }
    const value = compute();
    const bytes = estimateSmartTabValueBytes(value) + rawText.length * 2;
    if (bytes <= MAX_SMART_TAB_CACHE_BYTES) {
      cache.set(key, { recordId, tabKey, rawText, value, bytes, expiresAt: now + DETAIL_TRANSIENT_CACHE_TTL_MS });
      smartTabCacheBytesRef.current += bytes;
      while (cache.size > MAX_SMART_TAB_CACHE_ENTRIES || smartTabCacheBytesRef.current > MAX_SMART_TAB_CACHE_BYTES) {
        const oldest = cache.keys().next().value;
        if (oldest === undefined) break;
        deleteSmartTabCacheEntry(oldest);
      }
    }
    return value;
  };

  const getPaletteCache = (recordId: string) => {
    const cache = paletteCacheRef.current;
    const entry = cache.get(recordId);
    if (!entry) return undefined;
    cache.delete(recordId);
    cache.set(recordId, entry);
    return entry;
  };

  const putPaletteCache = (recordId: string, colors: string[]) => {
    const cache = paletteCacheRef.current;
    cache.delete(recordId);
    while (cache.size >= MAX_PALETTE_CACHE_ENTRIES) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
    }
    cache.set(recordId, colors);
  };

  const clearDetailCache = () => {
    detailCacheRef.current.clear();
    detailCacheBytesRef.current = 0;
  };

  const detailCacheGet = (recordId: string, now = Date.now()) => {
    const cache = detailCacheRef.current;
    const entry = cache.get(recordId);
    if (!entry) return undefined;
    cache.delete(recordId);
    if (entry.expiresAt <= now) {
      detailCacheBytesRef.current = Math.max(0, detailCacheBytesRef.current - entry.bytes);
      return undefined;
    }
    entry.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
    cache.set(recordId, entry);
    return entry.record;
  };

  const deleteDetailCache = (recordId: string) => {
    const existing = detailCacheRef.current.get(recordId);
    if (!existing) return;
    detailCacheRef.current.delete(recordId);
    detailCacheBytesRef.current = Math.max(0, detailCacheBytesRef.current - existing.bytes);
  };

  const cachePut = (record: ClipboardDetailData, now = Date.now()) => {
    const cache = detailCacheRef.current;
    deleteDetailCache(record.id);
    const bytes = estimateDetailCacheBytes(record);
    if (bytes > MAX_DETAIL_CACHE_BYTES) return;
    cache.set(record.id, { record, bytes, expiresAt: now + DETAIL_TRANSIENT_CACHE_TTL_MS });
    detailCacheBytesRef.current += bytes;
    while (cache.size > MAX_DETAIL_CACHE_ENTRIES || detailCacheBytesRef.current > MAX_DETAIL_CACHE_BYTES) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      deleteDetailCache(oldest);
    }
  };

  const invalidateRecordCaches = (recordId: string) => {
    deleteDetailCache(recordId);
    deleteFileTextPreviewCacheForRecord(recordId);
    deleteSmartTabCacheForRecord(recordId);
    const prefix = `${recordId}:`;
    for (const key of paletteCacheRef.current.keys()) {
      if (key === recordId || key.startsWith(prefix)) {
        paletteCacheRef.current.delete(key);
      }
    }
    if (paletteRecord.current === recordId || paletteRecord.current?.startsWith(prefix)) {
      paletteRecord.current = null;
    }
    evictDetailLinkPreviewCacheByRecordId(recordId);
    onInvalidateRecordRef.current?.(recordId);
  };

  const pruneExpiredTransientCaches = (activeRecordId?: string | null, now = Date.now()): number => {
    let removed = 0;
    const activePrefix = activeRecordId ? `${activeRecordId}:` : null;
    for (const [id, entry] of detailCacheRef.current) {
      if (id === activeRecordId) {
        entry.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
        continue;
      }
      if (entry.expiresAt <= now) {
        deleteDetailCache(id);
        removed += 1;
      }
    }
    for (const [key, entry] of fileTextPreviewCacheRef.current) {
      if (activePrefix && key.startsWith(activePrefix)) {
        entry.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
        continue;
      }
      if (entry.expiresAt <= now) {
        fileTextPreviewCacheRef.current.delete(key);
        fileTextPreviewCacheBytesRef.current = Math.max(0, fileTextPreviewCacheBytesRef.current - entry.bytes);
        removed += 1;
      }
    }
    for (const [key, entry] of smartTabCacheRef.current) {
      if (entry.recordId === activeRecordId) {
        entry.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
        continue;
      }
      if (entry.expiresAt <= now) {
        deleteSmartTabCacheEntry(key);
        removed += 1;
      }
    }
    for (const [id, entry] of detailAnalysisCacheRef.current) {
      if (id === activeRecordId) {
        entry.expiresAt = now + DETAIL_TRANSIENT_CACHE_TTL_MS;
        continue;
      }
      if (entry.expiresAt <= now) {
        deleteDetailAnalysisCacheEntry(id);
        removed += 1;
      }
    }
    return removed;
  };

  const clearTransientDetailCaches = () => {
    clearDetailCache();
    clearFileTextPreviewCache();
    clearSmartTabCache();
    paletteRecord.current = null;
    releaseImagePaletteCanvas();
  };

  const clearAllDetailCaches = () => {
    clearTransientDetailCaches();
    clearDetailPaletteCache();
  };

  return {
    paletteRecord,
    paletteCacheRef,
    clearFileTextPreviewCache,
    getFileTextPreviewCache,
    putFileTextPreviewCache,
    clearSmartTabCache,
    deleteSmartTabCacheForRecord,
    deleteSmartTabCacheByTabKeys,
    getOrComputeSmartTab,
    getOrComputeDetailAnalysis,
    getPaletteCache,
    putPaletteCache,
    clearDetailCache,
    detailCacheGet,
    deleteDetailCache,
    cachePut,
    invalidateRecordCaches,
    pruneExpiredTransientCaches,
    clearTransientDetailCaches,
    clearAllDetailCaches,
  };
}
