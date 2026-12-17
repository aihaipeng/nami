import { useCallback, useLayoutEffect, useRef, useState, type RefObject } from 'react';

const MAX_SAVED_POSITIONS = 16;

export function useRecordBrowser(
  session: number | undefined,
  active: boolean,
  list: RefObject<HTMLDivElement | null>,
  dataReady: () => boolean = () => true,
  contentVersion: () => unknown = () => undefined,
  filterKey: string | null = null,
  onScrollRestored?: () => void,
  keepQueryOnReset = false,
  trackDomAnchor: boolean | (() => boolean) = true,
) {
  const [query, setQuery] = useState('');
  const [bookmarkId, setBookmarkId] = useState<string | null>(null);
  const positions = useRef(new Map<string, { top: number }>());
  const restoring = useRef<{ top: number } | null>(null);
  const previous = useRef({ query, bookmarkId, active, session, filterKey });
  const anchor = useRef<{ id: string; offset: number; element?: HTMLElement } | null>(null);
  const previousContent = useRef<unknown>(undefined);
  function remember() {
    if (restoring.current && !dataReady()) return;
    restoring.current = null;
    const element = list.current;
    const scrollTop = element?.scrollTop ?? 0;
    const posKey = `${filterKey ?? ''}:${bookmarkId ?? ''}`;
    positions.current.delete(posKey);
    positions.current.set(posKey, { top: scrollTop });
    if (positions.current.size > MAX_SAVED_POSITIONS) {
      const oldest = positions.current.keys().next().value;
      if (oldest !== undefined) positions.current.delete(oldest);
    }
    if (!element || scrollTop <= 0) {
      anchor.current = null;
      return;
    }
    const shouldTrackAnchor = typeof trackDomAnchor === 'function' ? trackDomAnchor() : trackDomAnchor;
    if (!shouldTrackAnchor) {
      anchor.current = null;
      return;
    }
    const existing = anchor.current?.element;
    if (existing && existing.isConnected && !existing.hidden && element.contains(existing)) {
      const top = existing.offsetTop;
      const bottom = top + existing.offsetHeight;
      if (top <= scrollTop && bottom > scrollTop && existing.dataset.recordId) {
        anchor.current = { id: existing.dataset.recordId, offset: top - scrollTop, element: existing };
        return;
      }
    }
    const rows = element.querySelectorAll<HTMLElement>('.history-items > .history-row:not([hidden])');
    let match: HTMLElement | undefined;
    for (const row of rows) {
      if (row.offsetTop + row.offsetHeight > scrollTop) {
        match = row;
        break;
      }
    }
    anchor.current = match?.dataset.recordId
      ? { id: match.dataset.recordId, offset: match.offsetTop - scrollTop, element: match }
      : null;
  }
  useLayoutEffect(() => {
    const ready = dataReady();
    const version = contentVersion();
    const old = previous.current;
    const reset = old.session !== session;
    const changedQuery = old.query !== query;
    const stateChanged = reset || changedQuery || old.bookmarkId !== bookmarkId || old.filterKey !== filterKey || old.active !== active;
    if (!stateChanged && previousContent.current === version && !restoring.current) return;
    if (reset || changedQuery) { positions.current.clear(); anchor.current = null; restoring.current = null; }
    if (reset && !keepQueryOnReset) setQuery('');
    if (active && (reset || changedQuery || old.bookmarkId !== bookmarkId || old.filterKey !== filterKey || !old.active)) {
      const saved = reset || changedQuery ? undefined : positions.current.get(`${filterKey ?? ''}:${bookmarkId ?? ''}`);
      restoring.current = saved ?? { top: 0 };
      anchor.current = null;
    } else if (active && previousContent.current !== version && anchor.current && list.current) {
      const row = anchor.current.element && anchor.current.element.isConnected && !anchor.current.element.hidden && list.current.contains(anchor.current.element) && anchor.current.element.dataset.recordId === anchor.current.id
        ? anchor.current.element
        : [...list.current.querySelectorAll<HTMLElement>('.history-items > .history-row:not([hidden])')].find((candidate) => candidate.dataset.recordId === anchor.current?.id);
      if (row) {
        list.current.scrollTop = row.offsetTop - anchor.current.offset;
        anchor.current.element = row;
      }
    }
    if (active && restoring.current && (ready || restoring.current.top === 0)) {
      const saved = restoring.current;
      list.current?.scrollTo({ top: saved.top });
      onScrollRestored?.();
      if (ready && (list.current?.scrollHeight ?? 0) - (list.current?.clientHeight ?? 0) >= saved.top) restoring.current = null;
    }
    previous.current = { query, bookmarkId, active, session, filterKey };
    previousContent.current = version;
  });
  function restoreScroll() {
    const saved = restoring.current ?? positions.current.get(`${filterKey ?? ''}:${bookmarkId ?? ''}`) ?? { top: 0 };
    restoring.current = saved;
    list.current?.scrollTo({ top: saved.top });
    onScrollRestored?.();
  }
  const clearPositions = useCallback(() => {
    positions.current.clear();
    anchor.current = null;
    restoring.current = null;
  }, []);
  const resetQuery = useCallback(() => {
    clearPositions();
    setQuery('');
  }, [clearPositions]);
  const resetBookmark = useCallback(() => {
    clearPositions();
    setBookmarkId(null);
  }, [clearPositions]);
  function clearPosition(nextBookmarkId: string | null, nextFilterKey: string | null) {
    positions.current.delete(`${nextFilterKey ?? ''}:${nextBookmarkId ?? ''}`);
  }
  function changeQuery(value: string) { remember(); setQuery(value); }
  function changeBookmarkId(value: string | null) { remember(); setBookmarkId(value); }
  return { query, setQuery: changeQuery, resetQuery, bookmarkId, setBookmarkId: changeBookmarkId, resetBookmark, remember, restoreScroll, clearPosition, clearPositions };
}
