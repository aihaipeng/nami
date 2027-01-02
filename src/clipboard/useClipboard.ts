import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { jumpWindow, mergeWindow, reloadWindow, ORDINARY_LIMIT, ORDINARY_PAGE_SIZE, type Band, type PageDirection, type WindowPosition } from './ordinaryWindow';
import { VIRTUALIZE_THRESHOLD } from '../shared/virtualList';
import { resolveUpdatedPinState } from './clipboardFeedback';
import { hibernateMediaCaches, pruneExpiredMediaCaches } from './ClipboardMedia';
import { hibernateFaviconSessionCache, pruneExpiredLinkPreviewCaches } from './linkPreview';
import { classifyClipboardTextSubtype } from './textClassify';
import { resolveRecordBookmarkIds } from '../shared/bookmarks';
import {
  extractChangedRecordIds,
  type ClipboardChangedPayload,
  type ClipboardDeleteBatchResult,
} from '../shared/contracts';

export type ClipboardTextSubtype = 'link' | 'email' | 'color';
export type ClipboardFilterKind = 'text' | 'image' | 'files' | 'link' | 'email' | 'color';

export interface ClipboardRecord {
  title?: string;
  imageTextMatch?: boolean;
  imageTextEmpty?: boolean;
  hasFilePaths?: boolean;
  hasRichText?: boolean;
  isImageFile?: boolean;
  id: string;
  kind: 'text' | 'image' | 'files';
  textSubtype?: ClipboardTextSubtype;
  text: string;
  date: string;
  isFavorite: boolean;
  bookmarkId?: string | null;
  bookmarkIds?: string[];
  isPinned: boolean;
  sourceApp?: { name: string; iconDataUrl?: string | null } | null;
  imagePath?: string | null;
}
export type ClipboardKind = ClipboardFilterKind;
export function matchesKindFilter(
  record: Pick<ClipboardRecord, 'kind' | 'textSubtype' | 'isImageFile'>,
  kind: ClipboardFilterKind | null | undefined,
): boolean {
  if (!kind) return true;
  if (kind === 'text') return record.kind === 'text';
  if (kind === 'image') return record.kind === 'image' || (record.kind === 'files' && Boolean(record.isImageFile));
  if (kind === 'files') return record.kind === 'files';
  return record.kind === 'text' && record.textSubtype === kind;
}
export const classifyRecordTextSubtype = classifyClipboardTextSubtype;
const MAX_CACHED_FILTER_BUCKETS = 4;
const ACTIVE_CACHE_PRUNE_INTERVAL_MS = 5 * 60 * 1000;
// Keep up to 2 pages (~200 rows) warm across inactive filter buckets so recent
// category switches retain scroll position, while evicting deeply scrolled inactive buckets.
export const INACTIVE_BUCKET_MAX_RECORDS = 200;
const HIBERNATE_RETAINED_RECORDS = 50;
const HIBERNATE_DELAY_MS = 3_000;

export function pruneInactiveFilterBuckets(
  pages: Map<string, ClipboardPage>,
  invalidPages: Map<string, number>,
  activeKey: string,
  pinnedKey?: string,
  maxBuckets = MAX_CACHED_FILTER_BUCKETS,
  maxInactiveRecords = INACTIVE_BUCKET_MAX_RECORDS,
) {
  for (const [candidate, cached] of pages) {
    if (candidate === activeKey || candidate === pinnedKey) continue;
    if (!cached.bands && cached.records.length > maxInactiveRecords) {
      pages.delete(candidate);
      invalidPages.delete(candidate);
    }
  }
  if (pages.size <= maxBuckets) return;
  for (const candidate of pages.keys()) {
    if (pages.size <= maxBuckets) break;
    if (candidate === activeKey || candidate === pinnedKey) continue;
    pages.delete(candidate);
    invalidPages.delete(candidate);
  }
}
const cacheKey = (kind: ClipboardKind | null, bookmarkId: string | null) => `${kind ?? 'all'}:${bookmarkId ?? ''}`;
const keyHasBookmark = (key: string) => {
  const colon = key.indexOf(':');
  return colon >= 0 && colon < key.length - 1;
};
const matchesCache = (record: ClipboardRecord, key: string) => {
  const colon = key.indexOf(':');
  const kindPart = colon >= 0 ? key.slice(0, colon) : key;
  const bookmarkPart = colon >= 0 ? key.slice(colon + 1) : '';
  const kindMatches = kindPart === 'all' || matchesKindFilter(record, kindPart as ClipboardFilterKind);
  const bookmarkMatches = !bookmarkPart || resolveRecordBookmarkIds(record).includes(bookmarkPart);
  return kindMatches && bookmarkMatches;
};
export interface ClipboardCursor { pinned: boolean; createdAt: number; sequence: number; favoriteOrder?: number }
export interface ClipboardPage {
  firstOrdinaryCursor?: ClipboardCursor | null;
  lastOrdinaryCursor?: ClipboardCursor | null;
  ordinaryOffset?: number;
  windowStartIndex?: number;
  bands?: Band[];
  hasNewer?: boolean;
  homeSlotIds?: string[];
  records: ClipboardRecord[];
  cursor: ClipboardCursor | null;
  hasMore: boolean;
  totalRecords: number;
}
interface ClipboardWirePage extends Omit<ClipboardPage, 'records' | 'bands' | 'hasNewer' | 'homeSlotIds' | 'windowStartIndex'> {
  records: (Omit<ClipboardRecord, 'sourceApp' | 'imagePath'> & { sourceAppId: number | null })[];
  sources: Record<string, NonNullable<ClipboardRecord['sourceApp']>>;
}
function hydrate(page: ClipboardWirePage): ClipboardPage {
  return { ...page, records: page.records.map(({ sourceAppId, ...record }) => ({ ...record, sourceApp: sourceAppId === null ? null : page.sources[sourceAppId] })) };
}
const emptyPage: ClipboardPage = { records: [], cursor: null, hasMore: false, totalRecords: 0 };

/**
 * Truncates `text` to at most `maxScalars` Unicode scalar values (code points)
 * without allocating an intermediate character array like `[...text]`.
 */
export function truncateScalars(text: string, maxScalars: number): string {
  if (maxScalars <= 0 || text.length === 0) return '';
  if (text.length <= maxScalars) return text;
  let count = 0;
  let end = 0;
  for (const ch of text) {
    if (count >= maxScalars) break;
    end += ch.length;
    count += 1;
  }
  return end >= text.length ? text : text.slice(0, end);
}
const isImmediateChange = (payload: ClipboardChangedPayload) => typeof payload === 'object' && payload !== null && Boolean(payload.immediate);
const deletedRecordIdsFromChange = (payload: ClipboardChangedPayload): string[] => {
  if (typeof payload !== 'object' || payload === null || !payload.deleted) return [];
  return extractChangedRecordIds(payload);
};
const MAX_OWN_DELETED_ECHO_IDS = 512;
export const MAX_PENDING_DELETES = 256;
// Slightly wider than DELETE_REPEAT_START_INTERVAL_MS (80ms) so start-phase repeats
// coalesce cleanly into one batch IPC instead of tying on the exact same millisecond.
const DELETE_BATCH_WINDOW_MS = 95;
const DELETE_BATCH_MAX_SIZE = 24;

export interface ClipboardUpdateOutcome {
  ok: boolean;
  isPinned?: boolean;
  failedIds?: readonly string[];
  failureIndex?: number;
  failureCount?: number;
}

interface PendingDeleteEntry {
  recordId: string;
  deferRefill: boolean;
  onSettled?: (outcome: ClipboardUpdateOutcome) => void;
  resolve: (ok: boolean) => void;
}

function pruneRecordsFromPage(
  page: ClipboardPage,
  matches: (id: string) => boolean,
  totalDeltaOverride?: number,
): ClipboardPage {
  let hasRecordMatch = false;
  for (let i = 0; i < page.records.length; i += 1) {
    if (matches(page.records[i].id)) {
      hasRecordMatch = true;
      break;
    }
  }
  let hasBandMatch = false;
  if (page.bands) {
    outer: for (let i = 0; i < page.bands.length; i += 1) {
      const ids = page.bands[i].ids;
      for (let j = 0; j < ids.length; j += 1) {
        if (matches(ids[j])) {
          hasBandMatch = true;
          break outer;
        }
      }
    }
  }
  let hasHomeSlotMatch = false;
  if (page.homeSlotIds) {
    for (let i = 0; i < page.homeSlotIds.length; i += 1) {
      if (matches(page.homeSlotIds[i])) {
        hasHomeSlotMatch = true;
        break;
      }
    }
  }
  const hasExplicitDelta = totalDeltaOverride !== undefined && totalDeltaOverride > 0;
  if (!hasRecordMatch && !hasBandMatch && !hasHomeSlotMatch && !hasExplicitDelta) {
    return page;
  }

  let removed = 0;
  const records = hasRecordMatch
    ? page.records.filter((record) => {
      if (matches(record.id)) {
        removed += 1;
        return false;
      }
      return true;
    })
    : page.records;
  const bands = hasBandMatch && page.bands
    ? page.bands
        .map((band) => {
          const filtered = band.ids.filter((id) => !matches(id));
          return filtered.length !== band.ids.length ? { ...band, ids: filtered } : band;
        })
        .filter((band) => band.ids.length > 0)
    : page.bands;
  const homeSlotIds = hasHomeSlotMatch && page.homeSlotIds
    ? page.homeSlotIds.filter((id) => !matches(id))
    : page.homeSlotIds;
  const totalDelta = totalDeltaOverride !== undefined ? totalDeltaOverride : removed;
  return {
    ...page,
    records,
    totalRecords: Math.max(0, page.totalRecords - totalDelta),
    bands: bands && bands.length > 0 ? bands : undefined,
    ...(hasHomeSlotMatch ? { homeSlotIds } : {}),
  };
}

function filterPendingDeletes(page: ClipboardPage, pending: ReadonlySet<string>): ClipboardPage {
  if (pending.size === 0) return page;
  return pruneRecordsFromPage(page, (id) => pending.has(id));
}

function patchPageForDelete(cached: ClipboardPage, recordId: string, matchedBefore: boolean): ClipboardPage {
  return pruneRecordsFromPage(cached, (id) => id === recordId, Number(matchedBefore));
}
function placeCopied(records: ClipboardRecord[], mark: { id: string; date: string }, favoritesOnly = false) {
  const index = records.findIndex((record) => record.id === mark.id);
  if (index < 0) return records;
  const current = records[index];
  const record = current.date === mark.date ? current : { ...current, date: mark.date };
  if (record.isPinned || favoritesOnly) {
    if (record === current) return records;
    const next = records.slice();
    next[index] = record;
    return next;
  }
  let insert = 0;
  while (insert < records.length && records[insert].isPinned) insert += 1;
  if (insert === index && record === current) return records;
  const next = records.slice();
  next.splice(index, 1);
  next.splice(insert > index ? insert - 1 : insert, 0, record);
  return next;
}

// Keep local copy order only until the server acknowledges the changed copy date.
// Pinned records and Favorites views preserve their custom slot and only update display date.
function retainCopied(records: ClipboardRecord[], mark: { id: string; date: string; previousDate: string | undefined }, favoritesOnly = false) {
  const index = records.findIndex((record) => record.id === mark.id);
  if (index < 0) return { records, drop: false };
  if (records[index].isPinned || favoritesOnly) {
    if (records[index].date !== mark.previousDate) return { records, drop: true };
    return { records: placeCopied(records, mark, favoritesOnly), drop: false };
  }
  let head = 0;
  while (head < records.length && records[head].isPinned !== records[index].isPinned) head += 1;
  if (head === index || records[index].date !== mark.previousDate || Date.parse(records[head].date) >= Date.parse(mark.date)) return { records, drop: true };
  return { records: placeCopied(records, mark, false), drop: false };
}

function insertAtUnpinnedHead(records: ClipboardRecord[], record: ClipboardRecord) {
  let index = 0;
  while (index < records.length && records[index].isPinned) index += 1;
  records.splice(index, 0, record);
}

export function applyLocalReorder(
  records: readonly ClipboardRecord[],
  scope: 'pinned' | 'favorites',
  recordId: string,
  beforeId: string | null,
  afterId: string | null,
): { records: ClipboardRecord[]; applied: boolean; touchedTail: boolean } {
  const from = records.findIndex((record) => record.id === recordId);
  if (from < 0) return { records: records as ClipboardRecord[], applied: false, touchedTail: false };
  const record = records[from];
  if (scope === 'pinned' && !record.isPinned) return { records: records as ClipboardRecord[], applied: false, touchedTail: false };
  if (scope === 'favorites' && (record.isPinned || !record.isFavorite)) return { records: records as ClipboardRecord[], applied: false, touchedTail: false };

  const without = records.filter((item) => item.id !== recordId);
  let insertAt = -1;
  if (beforeId) {
    const idx = without.findIndex((item) => item.id === beforeId);
    if (idx >= 0) insertAt = idx + 1;
  }
  if (insertAt < 0 && afterId) {
    const idx = without.findIndex((item) => item.id === afterId);
    if (idx >= 0) insertAt = idx;
  }
  if (insertAt < 0) return { records: records as ClipboardRecord[], applied: false, touchedTail: false };

  const lastIndex = records.length - 1;
  const touchedTail = from === lastIndex || insertAt >= without.length;
  without.splice(insertAt, 0, record);
  return { records: without, applied: true, touchedTail };
}

function insertByLastCopy(records: ClipboardRecord[], record: ClipboardRecord) {
  if (record.isPinned) { records.unshift(record); return; }
  const time = Date.parse(record.date);
  let index = 0;
  while (index < records.length && records[index].isPinned) index += 1;
  while (index < records.length && Date.parse(records[index].date) >= time) index += 1;
  records.splice(index, 0, record);
}

function insertUnpinnedWithinPage(records: ClipboardRecord[], record: ClipboardRecord, hasMore: boolean) {
  const tail = records[records.length - 1];
  if (!hasMore || !tail || tail.isPinned || Date.parse(record.date) >= Date.parse(tail.date)) {
    insertByLastCopy(records, record);
  }
}

export function useClipboard(native: boolean, query: string, bookmarkId: string | null, deferRefresh?: () => boolean, kind: ClipboardKind | null = null, rulesKey = '', panelActive = true, viewport?: { capture(): { id: string; preserve(): void } | null; scrollTop(): number; frozen(): boolean; deleteBurstActive?: () => boolean }) {
  const searchKey = query.trim() ? rulesKey : '';
  const [page, setPage] = useState(emptyPage);
  const [loading, setLoading] = useState(native);
  const [showActivity, setShowActivity] = useState(native);
  const [queryError, setQueryError] = useState<'load' | 'invalidRegex' | 'tooBroad' | 'timeout' | null>(null);
  const [writeError, setWriteError] = useState(false);
  const [captureError, setCaptureError] = useState(false);
  const [connection, setConnection] = useState(0);
  const active = useRef(false);
  const ready = useRef(false);
  const lifecycle = useRef(0);
  const request = useRef(0);
  const latest = useRef(page);
  const filters = useRef({ query, bookmarkId, kind, searchKey });
  const loadedFilters = useRef({ query, bookmarkId, kind, searchKey });
  const morePending = useRef(false);
  const resetPending = useRef(false);
  const jumpPendingRef = useRef(false);
  const pendingJumpOffsetRef = useRef<number | null>(null);
  const jumpToOffsetRef = useRef<(rawOffset: number) => void>(() => {});
  const flushPendingDeletesRef = useRef<() => void>(() => {});
  const pages = useRef(new Map<string, ClipboardPage>());
  const invalidPages = useRef(new Map<string, number>());
  // Same bound as the browser's saved category positions. No record payloads here.
  const positions = useRef(new Map<string, WindowPosition>());
  const setCachedPage = useCallback((key: string, value: ClipboardPage) => {
    positions.current.delete(key);
    if ((value.bands?.length && (value.hasNewer || value.bands.length > 1 || value.bands[0].input))
      || (value.firstOrdinaryCursor === null && value.records.length > ORDINARY_PAGE_SIZE)) {
      const { input = null, direction = 'older' } = value.bands?.[0] ?? {};
      const count = value.records.reduce((n, row) => n + Number(!row.isPinned), 0);
      positions.current.set(key, { edge: { input, direction }, count, pins: value.records.length - count, startIndex: value.windowStartIndex ?? 0 });
      if (positions.current.size > 16) positions.current.delete(positions.current.keys().next().value!);
    }
    pages.current.delete(key);
    pages.current.set(key, value);
    const activeKey = cacheKey(filters.current.kind, filters.current.bookmarkId);
    pruneInactiveFilterBuckets(pages.current, invalidPages.current, activeKey, key);
  }, []);
  const defaultPage = useRef<{ page: ClipboardPage; revision: number } | null>(null);
  const defaultRevision = useRef(0);
  const deferred = useRef<'local' | 'external' | null>(null);
  const hiddenDirty = useRef(false);
  const hibernating = useRef(false);
  const localWrites = useRef(0);
  const deleteWrites = useRef(0);
  const writeQueue = useRef(Promise.resolve());
  const ownDeletedEchoIds = useRef(new Set<string>());
  const pendingDeleteIds = useRef(new Set<string>());
  const pendingDeleteQueue = useRef<PendingDeleteEntry[]>([]);
  const pendingDeleteFlushTimer = useRef<number | null>(null);
  const deleteDrainScheduled = useRef(false);
  const pendingBurstSettle = useRef(false);
  const burstNeedsReconcile = useRef(false);
  const copiedMark = useRef<{ id: string; date: string; previousDate: string | undefined } | null>(null);
  const copyEpoch = useRef(0);
  const shouldDefer = useRef(deferRefresh);
  shouldDefer.current = deferRefresh;
  const panelActiveRef = useRef(panelActive);
  panelActiveRef.current = panelActive;

  const view = useRef(viewport);
  view.current = viewport;
  const frozenRefresh = useRef(false);
  const fetchPage = useCallback(async (append = false, animate = true, direction: PageDirection = 'older') => {
    if (!native || !active.current || !ready.current) return;
    if (view.current?.frozen() && latest.current.bands && (!append || latest.current.records.filter(row => !row.isPinned).length + ORDINARY_PAGE_SIZE > ORDINARY_LIMIT)) {
      if (!append) frozenRefresh.current = true;
      return;
    }
    if (hibernating.current) {
      if (!append) hiddenDirty.current = true;
      return;
    }
    if (hiddenDirty.current) {
      if (!panelActiveRef.current || localWrites.current || append) return;
      hiddenDirty.current = false;
      deferred.current = null;
      pages.current.clear();
      invalidPages.current.clear();
    }
    const loaded = loadedFilters.current;
    const scope = filters.current;
    const sameFilter = loaded.query === scope.query && loaded.searchKey === scope.searchKey && loaded.bookmarkId === scope.bookmarkId && loaded.kind === scope.kind;
    if (append && (morePending.current || resetPending.current || !sameFilter || !(direction === 'older' ? latest.current.hasMore : latest.current.hasNewer))) return;
    const current = append ? request.current : ++request.current;
    const epochAtStart = copyEpoch.current;
    const cursor = append ? (direction === 'newer' ? latest.current.firstOrdinaryCursor : latest.current.cursor) ?? null : null;
    const preserve = sameFilter && latest.current.bands && (append || latest.current.hasNewer || shouldDefer.current?.());
    const startTop = view.current?.scrollTop();
    const startAnchor = preserve ? view.current?.capture() : null;
    const queryFilters = { ...filters.current };
    const cacheRevision = defaultRevision.current;
    if (append) morePending.current = true;
    else {
      resetPending.current = true;
      morePending.current = false;
      burstNeedsReconcile.current = false;
      pendingJumpOffsetRef.current = null;
      jumpPendingRef.current = false;
    }
    setLoading(true); setShowActivity(animate); setQueryError(null);
    try {
      const targetKey = cacheKey(queryFilters.kind, queryFilters.bookmarkId);
      const queryPage = (cursor: ClipboardCursor | null, direction: PageDirection) => invoke<{ page: ClipboardWirePage }>('clipboard_query', {
        query: queryFilters.query, favoritesOnly: Boolean(queryFilters.bookmarkId),
        ...(queryFilters.bookmarkId ? { bookmarkId: queryFilters.bookmarkId } : {}),
        ...(queryFilters.kind ? { kind: queryFilters.kind } : {}), cursor,
        ...(direction === 'newer' ? { direction } : {}),
      });
      const position = append ? undefined : positions.current.get(targetKey);
      const input = position?.edge.input ?? cursor;
      const order = position?.edge.direction ?? direction;
      const hadPendingDeletesBeforeQuery = pendingDeleteIds.current.size > 0;
      const result = await queryPage(input, order);
      if (!active.current || current !== request.current) return;
      const resident = sameFilter ? latest.current : null;
      const hydratedPage = hydrate(result.page);
      const filteredPage = filterPendingDeletes(hydratedPage, pendingDeleteIds.current);
      let tombstonesApplied = filteredPage !== hydratedPage || hadPendingDeletesBeforeQuery || pendingDeleteIds.current.size > 0;
      let merged = mergeWindow(
        append ? latest.current : null,
        filteredPage,
        input,
        order,
      );
      const reloadCount = invalidPages.current.get(targetKey) ?? 0;
      if (!append && (position || reloadCount > merged.records.length)) {
        merged = await reloadWindow(merged, async (cursor, direction = 'older') => {
          const next = await queryPage(cursor, direction);
          if (!active.current || current !== request.current) throw new Error('superseded');
          const nextHydrated = hydrate(next.page);
          const nextFiltered = filterPendingDeletes(nextHydrated, pendingDeleteIds.current);
          if (nextFiltered !== nextHydrated || pendingDeleteIds.current.size > 0) {
            tombstonesApplied = true;
          }
          return nextFiltered;
        }, position, reloadCount);
        if (!active.current || current !== request.current) return;
      }
      if (tombstonesApplied && (localWrites.current > 0 || pendingDeleteQueue.current.length > 0 || pendingDeleteIds.current.size > 0)) {
        burstNeedsReconcile.current = true;
        pendingBurstSettle.current = true;
      }
      if (view.current?.frozen() && resident?.bands) {
        if (!append) { frozenRefresh.current = true; return; }
        if (resident.bands.some(band => !merged.bands?.includes(band))) return;
      }
      let anchor = startTop === view.current?.scrollTop() ? startAnchor : preserve ? view.current?.capture() : null;
      if (append && anchor) {
        const anchorId = anchor.id;
        if (!merged.records.some(row => row.id === anchorId)) {
          if (view.current?.deleteBurstActive?.() || (direction === 'older' && !merged.hasNewer)) {
            const surviving = preserve ? view.current?.capture() : null;
            anchor = surviving && merged.records.some(row => row.id === surviving.id) ? surviving : null;
          } else {
            return;
          }
        }
      }
      anchor?.preserve();
      if (epochAtStart === copyEpoch.current && copiedMark.current) {
        const applied = retainCopied(merged.records, copiedMark.current, Boolean(queryFilters.bookmarkId));
        merged.records = applied.records;
        if (applied.drop) copiedMark.current = null;
      }
      if (!append) {
        loadedFilters.current = queryFilters;
        const home = queryFilters.bookmarkId || merged.hasNewer ? null : merged;
        if (!queryFilters.query && !queryFilters.kind && home && home.records.length <= 100 && cacheRevision === defaultRevision.current) defaultPage.current = { page: home, revision: cacheRevision };
      }
      setCachedPage(targetKey, merged);
      invalidPages.current.delete(targetKey);
      setCaptureError(false);
      latest.current = merged;
      setPage(merged);
    } catch (reason) {
      if (active.current && current === request.current) {
        const code = reason instanceof Error ? reason.message : reason;
        const failure = code === 'clipboard_invalid_regex'
          ? 'invalidRegex'
          : code === 'clipboard_search_too_broad'
            ? 'tooBroad'
            : code === 'clipboard_search_timeout'
              ? 'timeout'
              : 'load';
        if (failure !== 'load') { latest.current = emptyPage; setPage(emptyPage); }
        setQueryError(failure);
      }
    } finally {
      if (active.current && current === request.current) {
        if (append) morePending.current = false;
        else resetPending.current = false;
        setLoading(false); setShowActivity(false);
        const queuedJump = pendingJumpOffsetRef.current;
        if (queuedJump !== null && !jumpPendingRef.current) {
          pendingJumpOffsetRef.current = null;
          jumpToOffsetRef.current(queuedJump);
        }
      }
    }
  }, [native, setCachedPage]);

  const jumpToOffset = useCallback((rawOffset: number) => {
    if (!native || !active.current || !ready.current) return;
    const offset = Math.max(0, Math.floor(rawOffset));
    if (jumpPendingRef.current || resetPending.current || morePending.current) {
      pendingJumpOffsetRef.current = offset;
      return;
    }
    jumpPendingRef.current = true;
    pendingJumpOffsetRef.current = null;
    const current = request.current;
    const queryFilters = { ...filters.current };
    const targetKey = cacheKey(queryFilters.kind, queryFilters.bookmarkId);
    const cacheRevision = defaultRevision.current;
    void (async () => {
      try {
        const hadPendingDeletesBeforeJump = pendingDeleteIds.current.size > 0;
        const result = await invoke<{ page: ClipboardWirePage }>('clipboard_query', {
          query: queryFilters.query,
          favoritesOnly: Boolean(queryFilters.bookmarkId),
          ...(queryFilters.bookmarkId ? { bookmarkId: queryFilters.bookmarkId } : {}),
          ...(queryFilters.kind ? { kind: queryFilters.kind } : {}),
          cursor: null,
          ...(offset > 0 ? { ordinaryOffset: offset } : {}),
        });
        if (!active.current || current !== request.current) return;
        const rawJumpPage = hydrate(result.page);
        const hydrated = filterPendingDeletes(rawJumpPage, pendingDeleteIds.current);
        if ((hydrated !== rawJumpPage || hadPendingDeletesBeforeJump || pendingDeleteIds.current.size > 0)
          && (localWrites.current > 0 || pendingDeleteQueue.current.length > 0 || pendingDeleteIds.current.size > 0)) {
          burstNeedsReconcile.current = true;
          pendingBurstSettle.current = true;
        }
        const nextPage = offset > 0
          ? jumpWindow(latest.current, hydrated, offset)
          : mergeWindow(null, hydrated, null, 'older');
        if (offset === 0 && !queryFilters.bookmarkId && !nextPage.hasNewer && !queryFilters.query && !queryFilters.kind && nextPage.records.length <= 100 && cacheRevision === defaultRevision.current) {
          defaultPage.current = { page: nextPage, revision: cacheRevision };
        }
        loadedFilters.current = queryFilters;
        setCachedPage(targetKey, nextPage);
        invalidPages.current.delete(targetKey);
        setCaptureError(false);
        latest.current = nextPage;
        setPage(nextPage);
      } catch {
        // Transient jump errors will be surfaced if normal pagination fails.
      } finally {
        if (active.current && current === request.current) {
          jumpPendingRef.current = false;
          const queued = pendingJumpOffsetRef.current;
          pendingJumpOffsetRef.current = null;
          if (queued !== null && queued !== offset) {
            jumpToOffsetRef.current(queued);
          }
        } else {
          jumpPendingRef.current = false;
          pendingJumpOffsetRef.current = null;
        }
      }
    })();
  }, [native, setCachedPage]);
  jumpToOffsetRef.current = jumpToOffset;

  useEffect(() => {
    active.current = true;
    ++lifecycle.current;
    morePending.current = false;
    let disposed = false;
    const removers: (() => void)[] = [];
    if (native) void (async () => {
      for (const subscribe of [
        () => listen<ClipboardChangedPayload>('clipboard_changed', ({ payload }) => {
          if (disposed) return;
          const deletedIds = deletedRecordIdsFromChange(payload);
          if (deletedIds.length > 0 && deletedIds.every((id) => ownDeletedEchoIds.current.has(id))) {
            for (const id of deletedIds) ownDeletedEchoIds.current.delete(id);
            if (!panelActiveRef.current) {
              hiddenDirty.current = true;
              pages.current.clear();
              invalidPages.current.clear();
              defaultPage.current = null;
            }
            return;
          }
          const immediate = isImmediateChange(payload);
          ++defaultRevision.current;
          setCaptureError(false);
          if (!panelActiveRef.current) {
            hiddenDirty.current = true;
            deferred.current = 'external';
            pages.current.clear();
            invalidPages.current.clear();
            defaultPage.current = null;
          } else if (view.current?.deleteBurstActive?.()) {
            deferred.current = 'external';
          } else if (localWrites.current > deleteWrites.current) {
            deferred.current ??= 'local';
          } else if (localWrites.current > 0) {
            // Only delete writes are in flight and this change did not match ownDeletedEchoIds:
            // treat it as an external capture, retention cleanup, or detail-pane delete.
            deferred.current = 'external';
            pendingBurstSettle.current = true;
          } else if (shouldDefer.current?.() && !immediate) {
            deferred.current = 'external';
          } else {
            const currentKey = cacheKey(filters.current.kind, filters.current.bookmarkId);
            const preserveCount = immediate && shouldDefer.current?.() ? latest.current.records.length : 0;
            hiddenDirty.current = false;
            if (immediate) copiedMark.current = null;
            pages.current.clear();
            invalidPages.current.clear();
            if (preserveCount > HIBERNATE_RETAINED_RECORDS) invalidPages.current.set(currentKey, preserveCount);
            deferred.current = null;
            void fetchPage(false, false);
          }
        }),
        () => listen<string>('clipboard_capture_error', () => { if (!disposed) setCaptureError(true); }),
      ]) {
        const remove = await subscribe();
        if (disposed) { remove(); return; }
        removers.push(remove);
      }
      ready.current = true;
      await fetchPage();
    })().catch(() => { if (!disposed) { setQueryError('load'); setLoading(false); setShowActivity(false); } });
    return () => { flushPendingDeletesRef.current(); disposed = true; active.current = false; ready.current = false; jumpPendingRef.current = false; pendingJumpOffsetRef.current = null; ownDeletedEchoIds.current.clear(); pendingBurstSettle.current = false; burstNeedsReconcile.current = false; pages.current.clear(); invalidPages.current.clear(); defaultPage.current = null; ++defaultRevision.current; ++request.current; removers.forEach((remove) => remove()); };
  }, [native, fetchPage, connection]);

  useEffect(() => {
    if (panelActive) {
      if (hiddenDirty.current) void fetchPage(false, false);
      const pruneTimer = window.setInterval(() => {
        pruneExpiredLinkPreviewCaches();
        pruneExpiredMediaCaches();
      }, ACTIVE_CACHE_PRUNE_INTERVAL_MS);
      return () => { window.clearInterval(pruneTimer); };
    }
    flushPendingDeletesRef.current();
    hibernateFaviconSessionCache();
    const timer = window.setTimeout(() => {
      if (panelActiveRef.current) return;
      hibernating.current = true;
      ++request.current;
      const key = cacheKey(filters.current.kind, filters.current.bookmarkId);
      const current = latest.current;
      const trim = current.records.length > HIBERNATE_RETAINED_RECORDS;
      hiddenDirty.current ||= trim || resetPending.current || invalidPages.current.has(key) || deferred.current === 'external';
      morePending.current = false;
      resetPending.current = false;
      jumpPendingRef.current = false;
      pendingJumpOffsetRef.current = null;
      setLoading(false); setShowActivity(false);

      // A sliced prefix has no authoritative continuation cursor until the first page is fetched again.
      const retained = trim ? { ...current, records: [...current.records.filter(row => row.isPinned), ...current.records.filter(row => !row.isPinned).slice(0, HIBERNATE_RETAINED_RECORDS)], cursor: null, hasMore: false } : current;
      const keepCurrent = !hiddenDirty.current && pages.current.has(key);
      const evictedCache = pages.current.size > (keepCurrent ? 1 : 0)
        || ((!keepCurrent || defaultPage.current?.page.records !== retained.records) && defaultPage.current !== null);
      pages.current.clear();
      invalidPages.current.clear();
      hibernateMediaCaches();
      if (keepCurrent) pages.current.set(key, retained);
      if (!keepCurrent || defaultPage.current?.page.records !== retained.records) defaultPage.current = null;
      latest.current = retained;
      // Publish cache eviction when records were trimmed or off-screen caches were dropped,
      // while avoiding redundant React re-renders on an already-clean hidden WKWebView.
      if (trim || evictedCache) setPage(trim ? retained : { ...retained });
    }, HIBERNATE_DELAY_MS);
    return () => { window.clearTimeout(timer); hibernating.current = false; };
  }, [panelActive, fetchPage]);

  useEffect(() => {
    const bookmarkChanged = filters.current.bookmarkId !== bookmarkId;
    const kindChanged = filters.current.kind !== kind;
    const queryChanged = filters.current.query !== query || filters.current.searchKey !== searchKey;
    if (!queryChanged && !bookmarkChanged && !kindChanged) return;
    flushPendingDeletesRef.current();
    setWriteError(false);
    if (queryChanged) {
      positions.current.clear();
      pages.current.clear();
      invalidPages.current.clear();
      setQueryError(null);
    }
    filters.current = { query, bookmarkId, kind, searchKey };
    resetPending.current = true;
    ++request.current;
    pendingJumpOffsetRef.current = null;
    jumpPendingRef.current = false;
    if (!ready.current) return;
    const targetKey = cacheKey(kind, bookmarkId);
    const cached = (!queryChanged && !invalidPages.current.has(targetKey) ? pages.current.get(targetKey) : undefined)
      ?? (!positions.current.has(targetKey) && !query && !kind && !bookmarkId && defaultPage.current?.revision === defaultRevision.current ? defaultPage.current.page : undefined);
    if (cached) {
      latest.current = cached;
      loadedFilters.current = { query, bookmarkId, kind, searchKey };
      setCachedPage(targetKey, cached);
      resetPending.current = false;
      morePending.current = false;
      setPage(cached); setLoading(false); setShowActivity(false); setQueryError(null);
      // A category switch should show new copies even if the previous list was scrolled.
      if (deferred.current === 'external') {
        if (!localWrites.current) {
          invalidPages.current.set(targetKey, cached.records.length);
          void fetchPage(false, false);
        } else {
          pendingBurstSettle.current = true;
        }
      }
      return;
    }
    if (!queryChanged && (bookmarkChanged || kindChanged)) {
      // Show known matches immediately; the database still supplies the complete first page.
      const sourcePage = !query && defaultPage.current?.revision === defaultRevision.current
        ? defaultPage.current.page
        : latest.current;
      const filtered = sourcePage.records.filter(
        (record) => (!bookmarkId || resolveRecordBookmarkIds(record).includes(bookmarkId)) && matchesKindFilter(record, kind),
      );
      const preview = { ...emptyPage, records: filtered, totalRecords: filtered.length, cursor: null, hasMore: false };
      pruneInactiveFilterBuckets(pages.current, invalidPages.current, targetKey);
      latest.current = preview;
      setPage(preview);
      void fetchPage(false, false);
      return;
    }
    if (!query) { void fetchPage(false, false); return; }
    setLoading(true); setShowActivity(false);
    const timer = window.setTimeout(() => { void fetchPage(); }, 150);
    return () => window.clearTimeout(timer);
  }, [query, bookmarkId, kind, searchKey, fetchPage, setCachedPage]);

  const applyBookmarkPatch = useCallback((
    recordId: string,
    targetBookmarkIds: string[],
    previous: ClipboardRecord | undefined,
    prevDefaultRevision: number,
  ) => {
    if (!previous || latest.current.hasNewer) {
      pages.current.clear(); invalidPages.current.clear(); deferred.current = null; void fetchPage(false, false);
      return;
    }
    const inDefaultView = !filters.current.query && !filters.current.kind && !filters.current.bookmarkId;
    const updated: ClipboardRecord = {
      ...previous,
      bookmarkIds: targetBookmarkIds,
      bookmarkId: targetBookmarkIds.length > 0 ? targetBookmarkIds[targetBookmarkIds.length - 1] : null,
      isFavorite: targetBookmarkIds.length > 0,
    };
    if (defaultPage.current) {
      const def = defaultPage.current.page;
      const hadDef = def.records.some((record) => record.id === recordId);
      const nextRevision = inDefaultView && defaultPage.current.revision === prevDefaultRevision
        ? defaultRevision.current
        : defaultPage.current.revision;
      if (hadDef) {
        defaultPage.current = { revision: nextRevision, page: { ...def, records: def.records.map((record) => record.id === recordId ? updated : record) } };
      }
    }
    const pinOrder = new Map(latest.current.records.filter((record) => record.isPinned).map((record, index) => [record.id, index]));
    for (const [key, cached] of pages.current) {
      const before = matchesCache(previous, key);
      const after = matchesCache(updated, key);
      const totalRecords = cached.totalRecords + Number(after) - Number(before);
      if (cached.bands && after && !cached.records.some(row => row.id === recordId)) {
        pages.current.delete(key);
        continue;
      }
      if (invalidPages.current.has(key)) {
        invalidPages.current.set(key, invalidPages.current.get(key)! + Number(after) - Number(before));
        pages.current.set(key, { ...cached, totalRecords });
        continue;
      }
      const records = cached.records.filter((record) => record.id !== recordId);
      if (after) {
        const oldIndex = cached.records.findIndex((record) => record.id === recordId);
        if (oldIndex < 0 && updated.isPinned) {
          if (!pinOrder.has(recordId) || records.some((record) => record.isPinned && !pinOrder.has(record.id))) {
            invalidPages.current.set(key, cached.records.length + Number(after) - Number(before));
            pages.current.set(key, { ...cached, totalRecords });
            continue;
          }
          const index = records.findIndex((record) => !record.isPinned || pinOrder.get(record.id)! > pinOrder.get(recordId)!);
          records.splice(index < 0 ? records.length : index, 0, updated);
        } else if (oldIndex < 0) {
          if (keyHasBookmark(key)) insertAtUnpinnedHead(records, updated);
          else insertUnpinnedWithinPage(records, updated, cached.hasMore);
        } else {
          records.splice(oldIndex, 0, updated);
        }
      }
      pages.current.set(key, { ...cached, records, totalRecords });
    }
    const next = pages.current.get(cacheKey(filters.current.kind, filters.current.bookmarkId));
    if (next) { if (next.bands && shouldDefer.current?.()) view.current?.capture()?.preserve(); latest.current = next; setPage(next); }
  }, [fetchPage]);

  const settleDeleteBurst = useCallback(() => {
    flushPendingDeletesRef.current();
    if (!native || !active.current || !ready.current) {
      pendingBurstSettle.current = false;
      return;
    }
    if (localWrites.current > 0 || pendingDeleteQueue.current.length > 0) {
      pendingBurstSettle.current = true;
      return;
    }
    pendingBurstSettle.current = false;
    const loaded = loadedFilters.current;
    const scope = filters.current;
    const sameFilter = loaded.query === scope.query
      && loaded.searchKey === scope.searchKey
      && loaded.bookmarkId === scope.bookmarkId
      && loaded.kind === scope.kind;
    const current = latest.current;
    const ordinaryCount = current.records.reduce((count, row) => count + Number(!row.isPinned), 0);
    const underfilled = current.hasMore && !current.hasNewer && ordinaryCount < ORDINARY_PAGE_SIZE;
    const needsSync = deferred.current === 'external'
      || hiddenDirty.current
      || burstNeedsReconcile.current
      || underfilled;
    if (!panelActiveRef.current) {
      if (needsSync) hiddenDirty.current = true;
      return;
    }
    if (resetPending.current || !sameFilter) return;
    if (deferred.current === 'external'
      || hiddenDirty.current
      || burstNeedsReconcile.current
      || (underfilled && !shouldDefer.current?.())) {
      deferred.current = null;
      burstNeedsReconcile.current = false;
      pages.current.clear();
      invalidPages.current.clear();
      void fetchPage(false, false);
      return;
    }
    if (underfilled && shouldDefer.current?.()) {
      deferred.current ??= 'local';
    } else if (deferred.current === 'local') {
      deferred.current = null;
    }
  }, [native, fetchPage]);

  const finishLocalWrite = useCallback((release: () => void) => {
    --localWrites.current;
    release();
    if (panelActiveRef.current && hiddenDirty.current && localWrites.current === 0 && pendingDeleteQueue.current.length === 0) {
      void fetchPage(false, false);
    } else if (localWrites.current === 0 && pendingDeleteQueue.current.length === 0 && pendingBurstSettle.current) {
      settleDeleteBurst();
    }
  }, [fetchPage, settleDeleteBurst]);

  const drainPendingDeletes = useCallback(() => {
    if (!native || deleteDrainScheduled.current || pendingDeleteQueue.current.length === 0) return;
    deleteDrainScheduled.current = true;
    const session = lifecycle.current;
    const pending = writeQueue.current;
    let release!: () => void;
    writeQueue.current = new Promise<void>((resolve) => { release = resolve; });
    ++localWrites.current;
    ++deleteWrites.current;
    void (async () => {
      await pending;
      let needsImmediateRefill = false;
      try {
        while (pendingDeleteQueue.current.length > 0) {
          const batch = pendingDeleteQueue.current.splice(0, DELETE_BATCH_MAX_SIZE);
          const ids = batch.map((entry) => entry.recordId);
          for (const id of ids) {
            ownDeletedEchoIds.current.add(id);
          }
          while (ownDeletedEchoIds.current.size > MAX_OWN_DELETED_ECHO_IDS) {
            const oldest = ownDeletedEchoIds.current.values().next().value;
            if (oldest === undefined) break;
            ownDeletedEchoIds.current.delete(oldest);
          }
          try {
            if (ids.length === 1) {
              await invoke('clipboard_record_update', { recordId: ids[0], action: 'delete' });
            } else {
              await invoke<ClipboardDeleteBatchResult>('clipboard_records_delete_batch', { recordIds: ids });
            }
            for (const id of ids) {
              pendingDeleteIds.current.delete(id);
            }
            const alive = active.current && session === lifecycle.current;
            for (const entry of batch) {
              if (!entry.deferRefill) needsImmediateRefill = true;
              if (alive) entry.onSettled?.({ ok: true });
              entry.resolve(alive);
            }
          } catch {
            const aborted = pendingDeleteQueue.current.splice(0);
            const allFailed = [...batch, ...aborted];
            const failedIds = allFailed.map((entry) => entry.recordId);
            for (const id of failedIds) {
              pendingDeleteIds.current.delete(id);
              ownDeletedEchoIds.current.delete(id);
            }
            deferred.current = 'external';
            burstNeedsReconcile.current = true;
            pages.current.clear();
            invalidPages.current.clear();
            defaultPage.current = null;
            const alive = active.current && session === lifecycle.current;
            if (alive) {
              setWriteError(true);
              for (let idx = 0; idx < allFailed.length; idx += 1) {
                const entry = allFailed[idx];
                entry.onSettled?.({
                  ok: false,
                  failedIds,
                  failureIndex: idx,
                  failureCount: allFailed.length,
                });
                entry.resolve(false);
              }
              if (panelActiveRef.current) {
                void fetchPage(false, false);
              } else {
                hiddenDirty.current = true;
              }
            } else {
              for (const entry of allFailed) {
                entry.resolve(false);
              }
            }
            break;
          }
        }
      } finally {
        deleteDrainScheduled.current = false;
        --deleteWrites.current;
        if (pendingDeleteQueue.current.length > 0) {
          flushPendingDeletesRef.current();
        }
        if (needsImmediateRefill && !view.current?.deleteBurstActive?.()) {
          pendingBurstSettle.current = true;
        }
        finishLocalWrite(release);
      }
    })();
  }, [native, fetchPage, finishLocalWrite]);

  const flushPendingDeletes = useCallback(() => {
    if (pendingDeleteFlushTimer.current !== null) {
      window.clearTimeout(pendingDeleteFlushTimer.current);
      pendingDeleteFlushTimer.current = null;
    }
    if (pendingDeleteQueue.current.length > 0) {
      drainPendingDeletes();
    }
  }, [drainPendingDeletes]);
  flushPendingDeletesRef.current = flushPendingDeletes;

  const applyOptimisticDelete = useCallback((recordId: string, prevDefaultRevision: number, inPlaceBurst: boolean) => {
    const previous = latest.current.records.find((record) => record.id === recordId)
      ?? defaultPage.current?.page.records.find((record) => record.id === recordId);
    const inDefaultView = !filters.current.query && !filters.current.kind && !filters.current.bookmarkId;
    if (latest.current.hasNewer || morePending.current) {
      burstNeedsReconcile.current = true;
    }
    const currentKey = cacheKey(filters.current.kind, filters.current.bookmarkId);
    if (defaultPage.current) {
      const def = defaultPage.current.page;
      const hadDef = def.records.some((record) => record.id === recordId);
      const nextRevision = inDefaultView && defaultPage.current.revision === prevDefaultRevision
        ? defaultRevision.current
        : defaultPage.current.revision;
      if (hadDef) {
        const patchedDef = patchPageForDelete(def, recordId, true);
        const defOrdinaryCount = patchedDef.records.reduce((count, row) => count + Number(!row.isPinned), 0);
        const underfilledDef = patchedDef.hasMore && defOrdinaryCount < ORDINARY_PAGE_SIZE;
        defaultPage.current = {
          revision: underfilledDef ? defaultPage.current.revision : nextRevision,
          page: patchedDef,
        };
      }
    }
    for (const [key, cached] of pages.current) {
      const before = previous ? matchesCache(previous, key) : cached.records.some((record) => record.id === recordId);
      const totalRecords = Math.max(0, cached.totalRecords - Number(before));
      if (invalidPages.current.has(key)) {
        invalidPages.current.set(key, Math.max(0, invalidPages.current.get(key)! - Number(before)));
        pages.current.set(key, { ...cached, totalRecords });
        continue;
      }
      if (cached.bands && cached.hasNewer && !(inPlaceBurst && key === currentKey)) {
        pages.current.delete(key);
        continue;
      }
      pages.current.set(key, patchPageForDelete(cached, recordId, before));
    }
    const hadInLatest = latest.current.records.some((record) => record.id === recordId);
    const next = pages.current.get(currentKey)
      ?? (hadInLatest ? patchPageForDelete(latest.current, recordId, true) : latest.current);
    if (next !== latest.current) {
      if (next.bands && shouldDefer.current?.()) view.current?.capture()?.preserve();
      latest.current = next;
      setPage(next);
    }
  }, []);

  const setBookmarks = useCallback(async (
    recordId: string,
    targetBookmarkIds: string[] | ((current: ClipboardRecord | undefined) => string[]),
  ): Promise<boolean> => {
    if (!native || !active.current) return false;
    setWriteError(false);
    const session = lifecycle.current;
    const prevDefaultRevision = defaultRevision.current;
    ++defaultRevision.current;
    const pending = writeQueue.current;
    let release!: () => void;
    writeQueue.current = new Promise<void>((resolve) => { release = resolve; });
    ++localWrites.current;
    await pending;
    if (!active.current || session !== lifecycle.current) { finishLocalWrite(release); return false; }
    const previous = latest.current.records.find((record) => record.id === recordId)
      ?? defaultPage.current?.page.records.find((record) => record.id === recordId);
    const resolvedIds = resolveRecordBookmarkIds({
      bookmarkIds: typeof targetBookmarkIds === 'function' ? targetBookmarkIds(previous) : targetBookmarkIds,
    });
    try {
      await invoke('clipboard_record_update', { recordId, action: 'bookmark', bookmarkIds: resolvedIds });
      if (!active.current || session !== lifecycle.current) return false;
      applyBookmarkPatch(recordId, resolvedIds, previous, prevDefaultRevision);
      return true;
    } catch {
      if (active.current && session === lifecycle.current) setWriteError(true);
      return false;
    } finally {
      finishLocalWrite(release);
    }
  }, [native, applyBookmarkPatch, finishLocalWrite]);

  const setBookmark = useCallback((
    recordId: string,
    targetBookmarkId: string | null | ((current: ClipboardRecord | undefined) => string | null),
  ) => setBookmarks(recordId, (current) => {
    const next = typeof targetBookmarkId === 'function' ? targetBookmarkId(current) : targetBookmarkId;
    return next ? [next] : [];
  }), [setBookmarks]);

  const update = useCallback((
    recordId: string,
    action: 'favorite' | 'pin' | 'delete',
    onSettled?: (outcome: ClipboardUpdateOutcome) => void,
    options?: { batch?: boolean; deferRefill?: boolean },
  ): Promise<boolean> => {
    if (!native || !active.current) return Promise.resolve(false);
    setWriteError(false);
    const prevDefaultRevision = defaultRevision.current;
    ++defaultRevision.current;

    if (action === 'delete') {
      if (pendingDeleteIds.current.has(recordId)) {
        onSettled?.({ ok: true });
        return Promise.resolve(true);
      }
      pendingDeleteIds.current.add(recordId);
      const deferRefill = Boolean(options?.deferRefill || options?.batch);
      applyOptimisticDelete(recordId, prevDefaultRevision, deferRefill);
      return new Promise<boolean>((resolve) => {
        pendingDeleteQueue.current.push({
          recordId,
          deferRefill,
          onSettled,
          resolve,
        });
        if (options?.batch) {
          if (pendingDeleteQueue.current.length >= DELETE_BATCH_MAX_SIZE) {
            flushPendingDeletes();
          } else if (pendingDeleteFlushTimer.current === null) {
            pendingDeleteFlushTimer.current = window.setTimeout(() => {
              pendingDeleteFlushTimer.current = null;
              flushPendingDeletes();
            }, DELETE_BATCH_WINDOW_MS);
          }
        } else {
          flushPendingDeletes();
        }
      });
    }

    return (async () => {
      const session = lifecycle.current;
      const pending = writeQueue.current;
      let release!: () => void;
      writeQueue.current = new Promise<void>((resolve) => { release = resolve; });
      ++localWrites.current;
      await pending;
      if (!active.current || session !== lifecycle.current) { finishLocalWrite(release); return false; }
      const previous = latest.current.records.find((record) => record.id === recordId);
      try {
        const updateResult = await invoke<{ isPinned?: boolean } | void>('clipboard_record_update', { recordId, action });
        if (!active.current || session !== lifecycle.current) return false;
        const resolvedPinned = action === 'pin'
          ? resolveUpdatedPinState(updateResult, previous ? !previous.isPinned : undefined)
          : undefined;
        if (action === 'pin') copiedMark.current = null;
        const inDefaultView = !filters.current.query && !filters.current.kind && !filters.current.bookmarkId;
        const canPatchInPlace = !latest.current.hasNewer && !(action === 'pin' && latest.current.bands) && previous !== undefined
          && (shouldDefer.current?.() || action === 'favorite');
        if (!canPatchInPlace) {
          pages.current.clear(); invalidPages.current.clear(); deferred.current = null; void fetchPage(false, false);
        } else {
          const updated = {
            ...previous,
            ...(action === 'favorite'
              ? { isFavorite: !previous.isFavorite }
              : { isPinned: !previous.isPinned }),
          };
          const currentKey = cacheKey(filters.current.kind, filters.current.bookmarkId);
          const pinOrder = new Map(latest.current.records.filter((record) => record.isPinned).map((record, index) => [record.id, index]));
          if (defaultPage.current) {
            const def = defaultPage.current.page;
            const hadDef = def.records.some((record) => record.id === recordId);
            const nextRevision = inDefaultView && defaultPage.current.revision === prevDefaultRevision
              ? defaultRevision.current
              : defaultPage.current.revision;
            if (action === 'favorite' && hadDef) {
              defaultPage.current = { revision: nextRevision, page: { ...def, records: def.records.map((record) => record.id === recordId ? updated : record) } };
            } else if (action === 'pin') {
              const defRecords = def.records.filter((record) => record.id !== recordId);
              if (updated.isPinned) insertByLastCopy(defRecords, updated);
              else insertUnpinnedWithinPage(defRecords, updated, def.hasMore);
              defaultPage.current = {
                revision: nextRevision,
                page: { ...def, records: defRecords },
              };
            }
          }
          for (const [key, cached] of pages.current) {
            const before = matchesCache(previous, key);
            const after = matchesCache(updated, key);
            const totalRecords = Math.max(0, cached.totalRecords + Number(after) - Number(before));
            if (invalidPages.current.has(key)) {
              invalidPages.current.set(key, Math.max(0, invalidPages.current.get(key)! + Number(after) - Number(before)));
              pages.current.set(key, { ...cached, totalRecords }); continue;
            }
            if (cached.bands && (action === 'pin' || cached.hasNewer || (after && !cached.records.some(row => row.id === recordId)))) {
              pages.current.delete(key);
              continue;
            }
            const records = cached.records.filter((record) => record.id !== recordId);
            if (after) {
              if (action === 'pin') {
                if (updated.isPinned) insertByLastCopy(records, updated);
                else insertUnpinnedWithinPage(records, updated, cached.hasMore);
              } else {
                const oldIndex = cached.records.findIndex((record) => record.id === recordId);
                if (oldIndex < 0 && updated.isPinned) {
                  if (!pinOrder.has(recordId) || records.some((record) => record.isPinned && !pinOrder.has(record.id))) {
                    invalidPages.current.set(key, cached.records.length + Number(after) - Number(before));
                    pages.current.set(key, { ...cached, totalRecords }); continue;
                  }
                  const index = records.findIndex((record) => !record.isPinned || pinOrder.get(record.id)! > pinOrder.get(recordId)!);
                  records.splice(index < 0 ? records.length : index, 0, updated);
                } else if (oldIndex < 0) {
                  if (action === 'favorite' && keyHasBookmark(key)) insertAtUnpinnedHead(records, updated);
                  else insertUnpinnedWithinPage(records, updated, cached.hasMore);
                } else records.splice(oldIndex, 0, updated);
              }
            }
            pages.current.set(key, { ...cached, records, totalRecords });
          }
          const next = pages.current.get(currentKey);
          if (next) { if (next.bands && shouldDefer.current?.()) view.current?.capture()?.preserve(); latest.current = next; setPage(next); }
        }
        onSettled?.({ ok: true, ...(resolvedPinned !== undefined ? { isPinned: resolvedPinned } : {}) });
        return true;
      } catch {
        if (active.current && session === lifecycle.current) {
          setWriteError(true);
          onSettled?.({ ok: false });
        }
        return false;
      } finally {
        finishLocalWrite(release);
      }
    })();
  }, [native, applyOptimisticDelete, flushPendingDeletes, fetchPage, finishLocalWrite]);

  const saveEdit = useCallback(async (recordId: string, payload: { title: string; text?: string }) => {
    const session = lifecycle.current;
    const pending = writeQueue.current;
    let release!: () => void;
    writeQueue.current = new Promise<void>((resolve) => { release = resolve; });
    ++localWrites.current;
    await pending;
    try {
      if (!active.current || session !== lifecycle.current) throw new Error('unmounted');
      await invoke('clipboard_record_update', { recordId, action: 'edit', ...payload });
    } finally {
      finishLocalWrite(release);
    }
  }, [finishLocalWrite]);

  const noteCopied = useCallback((recordId: string) => {
    copyEpoch.current += 1;
    const mark = { id: recordId, date: new Date().toISOString(), previousDate: latest.current.records.find(({ id }) => id === recordId)?.date };
    copiedMark.current = mark;
    if (latest.current.bands) {
      copiedMark.current = null;
      pages.current.clear();
      defaultPage.current = null;
      void fetchPage(false, false);
      return;
    }
    for (const [key, cached] of pages.current) {
      if (cached.bands) { pages.current.delete(key); continue; }
      pages.current.set(key, { ...cached, records: placeCopied(cached.records, mark, keyHasBookmark(key)) });
    }
    if (defaultPage.current) {
      defaultPage.current = {
        ...defaultPage.current,
        page: { ...defaultPage.current.page, records: placeCopied(defaultPage.current.page.records, mark, false) },
      };
    }
    latest.current = { ...latest.current, records: placeCopied(latest.current.records, mark, Boolean(filters.current.bookmarkId)) };
    setPage(latest.current);
  }, [fetchPage]);

  const reorder = useCallback(async (
    scope: 'pinned' | 'favorites',
    recordId: string,
    beforeId: string | null,
    afterId: string | null,
  ): Promise<boolean> => {
    if (!native || !active.current) return false;
    setWriteError(false);
    const session = lifecycle.current;
    const prevDefaultRevision = defaultRevision.current;
    ++defaultRevision.current;
    if (scope === 'pinned' || copiedMark.current?.id === recordId) copiedMark.current = null;

    const currentApplied = applyLocalReorder(latest.current.records, scope, recordId, beforeId, afterId);
    const touchedTail = currentApplied.touchedTail;
    if (currentApplied.applied) {
      const nextCurrent = { ...latest.current, records: currentApplied.records };
      latest.current = nextCurrent;
      setPage(nextCurrent);
    }

    if (defaultPage.current && scope === 'pinned') {
      const defResult = applyLocalReorder(defaultPage.current.page.records, 'pinned', recordId, beforeId, afterId);
      const inDefaultView = !filters.current.query && !filters.current.kind && !filters.current.bookmarkId;
      const nextRevision = inDefaultView && defaultPage.current.revision === prevDefaultRevision
        ? defaultRevision.current
        : defaultPage.current.revision;
      if (defResult.applied) {
        defaultPage.current = { revision: nextRevision, page: { ...defaultPage.current.page, records: defResult.records } };
      } else {
        defaultPage.current = null;
      }
    }

    const activeBookmarkId = scope === 'favorites' ? filters.current.bookmarkId : null;
    for (const [key, cached] of pages.current) {
      if (scope === 'favorites') {
        const colon = key.indexOf(':');
        const keyBookmarkId = colon >= 0 ? key.slice(colon + 1) : '';
        if (!keyBookmarkId || keyBookmarkId !== (activeBookmarkId ?? '')) continue;
      }
      if (invalidPages.current.has(key)) continue;
      const res = applyLocalReorder(cached.records, scope, recordId, beforeId, afterId);
      if (res.applied) {
        pages.current.set(key, { ...cached, records: res.records });
      } else if (cached.records.some((record) => record.id === recordId)) {
        invalidPages.current.set(key, cached.records.length);
      }
    }

    const pending = writeQueue.current;
    let release!: () => void;
    writeQueue.current = new Promise<void>((resolve) => { release = resolve; });
    ++localWrites.current;
    await pending;
    if (!active.current || session !== lifecycle.current) {
      finishLocalWrite(release);
      return false;
    }
    try {
      await invoke('clipboard_record_reorder', {
        scope,
        recordId,
        beforeId,
        afterId,
        ...(activeBookmarkId ? { bookmarkId: activeBookmarkId } : {}),
      });
      if (!active.current || session !== lifecycle.current) return false;
      if ((scope === 'favorites' && latest.current.bands) || (touchedTail && latest.current.hasMore)) {
        const currentKey = cacheKey(filters.current.kind, filters.current.bookmarkId);
        invalidPages.current.set(currentKey, latest.current.records.length);
        void fetchPage(false, false);
      }
      return true;
    } catch {
      if (active.current && session === lifecycle.current) {
        setWriteError(true);
        pages.current.clear();
        invalidPages.current.clear();
        defaultPage.current = null;
        void fetchPage(false, false);
      }
      return false;
    } finally {
      finishLocalWrite(release);
    }
  }, [native, fetchPage, finishLocalWrite]);

  function applyEdit(recordId: string, detail: { title: string; text: string }) {
    ++defaultRevision.current;
    const previous = latest.current.records.find((record) => record.id === recordId);
    if (!active.current || !previous) return;
    const needle = filters.current.query.trim().toLowerCase();
    const matches = previous.imageTextMatch || detail.text.toLowerCase().includes(needle) || detail.title.toLowerCase().includes(needle);
    const nextSubtype = previous.kind === 'text' ? classifyRecordTextSubtype(detail.text) : undefined;
    const updated: ClipboardRecord = {
      ...previous,
      title: detail.title,
      text: truncateScalars(detail.text, 256),
      ...(nextSubtype ? { textSubtype: nextSubtype } : { textSubtype: undefined }),
    };
    if (defaultPage.current) defaultPage.current.page = { ...defaultPage.current.page, records: defaultPage.current.page.records.map((record) => record.id === recordId ? updated : record) };
    if (filters.current.searchKey) {
      pages.current.clear(); invalidPages.current.clear();
      latest.current = emptyPage; setPage(emptyPage);
      void fetchPage(false, false);
      return;
    }
    const patch = (cached: ClipboardPage, key: string): ClipboardPage => {
      const before = matchesCache(previous, key);
      const after = matchesCache(updated, key) && matches;
      const records = cached.records.flatMap((record) => record.id !== recordId ? [record] : after ? [updated] : []);
      const totalRecords = cached.totalRecords + Number(after) - Number(before);
      return { ...cached, records, totalRecords, hasMore: cached.hasMore && records.length < totalRecords };
    };
    for (const [key, cached] of [...pages.current.entries()]) {
      const before = matchesCache(previous, key);
      const after = matchesCache(updated, key) && matches;
      if (!before && after) {
        // Reclassified record now belongs to a cached category whose exact sort slot is owned by SQLite.
        pages.current.delete(key);
        invalidPages.current.delete(key);
        continue;
      }
      pages.current.set(key, patch(cached, key));
    }
    const currentKey = cacheKey(filters.current.kind, filters.current.bookmarkId);
    if (latest.current.bands && shouldDefer.current?.()) view.current?.capture()?.preserve();
    latest.current = pages.current.get(currentKey) ?? patch(latest.current, currentKey);
    setPage(latest.current);
  }

  const restoringDefault = !query && !kind && !bookmarkId && (loadedFilters.current.query !== query || loadedFilters.current.bookmarkId !== bookmarkId || loadedFilters.current.kind !== kind);
  const clearingSearch = !query && loadedFilters.current.query !== '';
  const home = !positions.current.has(cacheKey(kind, bookmarkId)) && defaultPage.current?.revision === defaultRevision.current ? defaultPage.current.page : null;
  const searchChanged = loadedFilters.current.searchKey !== searchKey;
  const sameQueryCache = !searchChanged && loadedFilters.current.query === query && !invalidPages.current.has(cacheKey(kind, bookmarkId))
    ? pages.current.get(cacheKey(kind, bookmarkId))
    : undefined;
  const restoredDefaultPage = restoringDefault ? (sameQueryCache ?? home ?? null) : null;
  let displayedPage: ClipboardPage;
  if (restoringDefault) {
    displayedPage = restoredDefaultPage ?? emptyPage;
  } else if (searchChanged || clearingSearch) {
    displayedPage = emptyPage;
  } else if (filters.current.query === query && (loadedFilters.current.bookmarkId !== bookmarkId || loadedFilters.current.kind !== kind)) {
    displayedPage = sameQueryCache ?? page;
  } else {
    displayedPage = page;
  }
  const retainedRecords = useMemo(() => {
    let displayedUnpinned = 0;
    let displayedPinned = 0;
    const displayedIds = new Set<string>();
    for (const record of displayedPage.records) {
      displayedIds.add(record.id);
      if (record.isPinned) displayedPinned += 1;
      else displayedUnpinned += 1;
    }
    const wantUnpinned = displayedUnpinned <= VIRTUALIZE_THRESHOLD;
    const wantPinned = displayedPinned <= VIRTUALIZE_THRESHOLD;
    if (!wantUnpinned && !wantPinned) return displayedPage.records;
    const extra = new Map<string, ClipboardRecord>();
    let ordinaryCount = displayedUnpinned;
    const collect = (source: readonly ClipboardRecord[]) => {
      for (const record of source) {
        if (displayedIds.has(record.id) || extra.has(record.id)) continue;
        if (record.isPinned) {
          if (!wantPinned) continue;
        } else {
          if (!wantUnpinned || ordinaryCount >= ORDINARY_LIMIT) continue;
          ordinaryCount++;
        }
        extra.set(record.id, record);
      }
    };
    if (defaultPage.current) collect(defaultPage.current.page.records);
    for (const cached of pages.current.values()) {
      collect(cached.records);
    }
    return extra.size === 0 ? displayedPage.records : [...displayedPage.records, ...extra.values()];
  }, [displayedPage, page]);
  function refresh() {
    setWriteError(false);
    ++defaultRevision.current;
    if (ready.current) void fetchPage();
    else setConnection((value) => value + 1);
  }
  const refreshPending = panelActive && hiddenDirty.current;
  // Keep Retry available for an unacknowledged write even if a background search also failed.
  const searchError = writeError || queryError === 'load' ? null : queryError;
  const hasRestoredDefault = Boolean(restoredDefaultPage);
  const filtersMatchLoaded = !searchChanged
    && loadedFilters.current.query === query
    && ((loadedFilters.current.bookmarkId === bookmarkId && loadedFilters.current.kind === kind) || Boolean(sameQueryCache));
  const displayReady = !refreshPending && (hasRestoredDefault || filtersMatchLoaded);
  const isLoading = refreshPending || (!hasRestoredDefault && (loading || clearingSearch));
  const activityVisible = restoringDefault || clearingSearch ? false : showActivity;
  const invalidateBookmarks = useCallback(() => {
    ++defaultRevision.current;
    defaultPage.current = null;
    pages.current.clear();
    invalidPages.current.clear();
    if (ready.current) void fetchPage(false, false);
  }, [fetchPage]);
  function thaw() {
    if (!frozenRefresh.current || view.current?.frozen()) return;
    frozenRefresh.current = false;
    void fetchPage(false, false);
  }
  function forgetWindow(kind: ClipboardKind | null, bookmark: string | null) {
    const key = cacheKey(kind, bookmark);
    positions.current.delete(key);
    if (pages.current.get(key)?.hasNewer) pages.current.delete(key);
  }
  function refreshDeferred() {
    if (view.current?.deleteBurstActive?.() || localWrites.current > 0 || pendingDeleteQueue.current.length > 0) return;
    if (!deferred.current || latest.current.hasNewer || shouldDefer.current?.()) return;
    deferred.current = null;
    burstNeedsReconcile.current = false;
    pages.current.clear(); invalidPages.current.clear();
    void fetchPage(false, false);
  }
  const pendingDeleteCount = useCallback(() => pendingDeleteIds.current.size, []);
  return { applyEdit, saveEdit, noteCopied, reorder, setBookmark, setBookmarks, invalidateBookmarks, page: displayedPage, displayReady, retainedRecords, loading: isLoading, showActivity: activityVisible, error: writeError || queryError !== null || captureError, searchError, queryError, captureError, writeError, update, flushPendingDeletes, settleDeleteBurst, pendingDeleteCount, refreshDeferred, loadMore: (direction?: PageDirection) => fetchPage(true, true, direction), jumpToOffset, thaw, forgetWindow, refresh };
}
