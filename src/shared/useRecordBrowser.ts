import { useLayoutEffect, useRef, useState, type RefObject } from 'react';

export function useRecordBrowser(session: number | undefined, active: boolean, list: RefObject<HTMLDivElement | null>, dataReady: () => boolean = () => true, contentVersion: () => unknown = () => undefined, filterKey: string | null = null, onScrollRestored?: () => void) {
  const [query, setQuery] = useState('');
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const positions = useRef(new Map<string, { top: number }>());
  const restoring = useRef<{ top: number } | null>(null);
  const previous = useRef({ query, favoritesOnly, active, session, filterKey });
  const anchor = useRef<{ id: string; offset: number; element?: HTMLElement } | null>(null);
  const previousContent = useRef<unknown>(undefined);
  function remember() {
    if (restoring.current && !dataReady()) return;
    restoring.current = null;
    const element = list.current;
    const scrollTop = element?.scrollTop ?? 0;
    positions.current.set(`${filterKey ?? ''}:${favoritesOnly}`, { top: scrollTop });
    if (!element || scrollTop <= 0) {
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
    const stateChanged = reset || changedQuery || old.favoritesOnly !== favoritesOnly || old.filterKey !== filterKey || old.active !== active;
    if (!stateChanged && previousContent.current === version && !restoring.current) return;
    if (reset || changedQuery) { positions.current.clear(); anchor.current = null; restoring.current = null; }
    if (reset) { setQuery(''); setFavoritesOnly(false); }
    if (active && (reset || changedQuery || old.favoritesOnly !== favoritesOnly || old.filterKey !== filterKey || !old.active)) {
      const saved = reset || changedQuery ? undefined : positions.current.get(`${filterKey ?? ''}:${favoritesOnly}`);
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
    previous.current = { query, favoritesOnly, active, session, filterKey };
    previousContent.current = version;
  });
  function restoreScroll() {
    const saved = restoring.current ?? positions.current.get(`${filterKey ?? ''}:${favoritesOnly}`) ?? { top: 0 };
    restoring.current = saved;
    list.current?.scrollTo({ top: saved.top });
    onScrollRestored?.();
  }
  function clearPosition(nextFavorites: boolean, nextFilterKey: string | null) {
    positions.current.delete(`${nextFilterKey ?? ''}:${nextFavorites}`);
  }
  function changeQuery(value: string) { remember(); setQuery(value); }
  function toggleFavorites() { remember(); setFavoritesOnly((value) => !value); }
  return { query, setQuery: changeQuery, favoritesOnly, setFavoritesOnly, toggleFavorites, remember, restoreScroll, clearPosition };
}
