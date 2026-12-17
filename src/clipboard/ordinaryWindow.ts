import type { ClipboardCursor, ClipboardPage, ClipboardRecord } from './useClipboard';
import { QUICK_PASTE_DIGITS } from '../shared/clipboardShortcuts';

export const ORDINARY_LIMIT = 250;
export const ORDINARY_PAGE_SIZE = 50;
export interface WindowPosition {
  edge: Pick<Band, 'input' | 'direction'>;
  count: number;
  pins: number;
  startIndex?: number;
}
export type PageDirection = 'older' | 'newer';
export interface Band {
  input: ClipboardCursor | null;
  direction: PageDirection;
  first: ClipboardCursor;
  last: ClipboardCursor;
  ids: string[];
}

function homeSlots(records: Iterable<ClipboardRecord>) {
  const slots: string[] = [];
  for (const row of records) {
    if (!row.isPinned) slots.push(row.id);
    if (slots.length === QUICK_PASTE_DIGITS.length) break;
  }
  return slots;
}

// Evict whole server pages: only their endpoints are valid seek keys, especially in bookmarks.
export function mergeWindow(previous: ClipboardPage | null, page: ClipboardPage, input: ClipboardCursor | null, direction: PageDirection): ClipboardPage {
  const newer = direction === 'newer';
  const incoming = page.records.filter(row => !row.isPinned);
  const band = incoming.length && page.firstOrdinaryCursor && page.lastOrdinaryCursor
    ? { input, direction, first: page.firstOrdinaryCursor, last: page.lastOrdinaryCursor, ids: incoming.map(row => row.id) } : null;
  if (!previous?.bands && (!band || previous?.records.some(row => !row.isPinned))) {
    if (!previous) return { ...page, windowStartIndex: page.ordinaryOffset ?? page.windowStartIndex ?? 0 };
    const rows = new Map(previous.records.map(row => [row.id, row]));
    for (const row of page.records) if (!rows.has(row.id)) rows.set(row.id, row);
    return { ...page, records: [...rows.values()], windowStartIndex: previous.windowStartIndex ?? 0 };
  }
  // A record can move between requests. Give the incoming page ownership once,
  // so evicting its former page cannot remove it from the surviving one.
  const incomingIds = new Set(page.records.map(row => row.id));
  const bands = (previous?.bands ?? []).flatMap(old => {
    if (!old.ids.some(id => incomingIds.has(id))) return [old];
    const ids = old.ids.filter(id => !incomingIds.has(id));
    return ids.length ? [{ ...old, ids }] : [];
  });
  if (band) {
    if (newer) bands.unshift(band); else bands.push(band);
  }
  const pins = new Map<string, ClipboardRecord>();
  const ordinary = new Map<string, ClipboardRecord>();
  const add = (rows: readonly ClipboardRecord[]) => {
    for (const row of rows) (row.isPinned ? pins : ordinary).set(row.id, row);
  };
  let prevOrdinaryCount = 0;
  if (previous) {
    for (const row of previous.records) {
      if (!row.isPinned && !incomingIds.has(row.id)) prevOrdinaryCount += 1;
    }
  }
  if (newer) add(page.records);
  if (previous) add(previous.records.filter(row => !incomingIds.has(row.id)));
  if (!newer) add(page.records);
  for (const id of pins.keys()) ordinary.delete(id);
  const prependedCount = newer ? Math.max(0, ordinary.size - prevOrdinaryCount) : 0;
  let hasNewer = newer ? page.hasMore : previous?.hasNewer ?? false;
  let hasMore = newer ? previous?.hasMore ?? true : page.hasMore;
  let windowStartIndex = 0;
  if (!previous) {
    windowStartIndex = page.ordinaryOffset ?? 0;
  } else if (newer) {
    windowStartIndex = hasNewer ? Math.max(0, (previous.windowStartIndex ?? 0) - prependedCount) : 0;
  } else {
    windowStartIndex = previous.windowStartIndex ?? 0;
  }
  let slots = previous?.homeSlotIds;
  while (ordinary.size > ORDINARY_LIMIT && bands.length > 1) {
    if (!hasNewer && !newer) slots = homeSlots(ordinary.values());
    const evicted = newer ? bands.pop()! : bands.shift()!;
    let evictedCount = 0;
    for (const id of evicted.ids) {
      if (ordinary.delete(id)) evictedCount += 1;
    }
    if (newer) hasMore = true;
    else {
      hasNewer = true;
      windowStartIndex += evictedCount;
    }
  }
  const first = bands[0]?.first;
  const last = bands.at(-1)?.last;
  return { ...page, records: [...pins.values(), ...ordinary.values()], bands: bands.length ? bands : undefined,
    firstOrdinaryCursor: first, lastOrdinaryCursor: last, hasNewer, hasMore, homeSlotIds: hasNewer ? slots : undefined,
    windowStartIndex, cursor: hasMore ? last ?? page.cursor : null };
}

export function jumpWindow(previous: ClipboardPage | null, page: ClipboardPage, requestedOffset: number): ClipboardPage {
  const pins = new Map<string, ClipboardRecord>();
  if (previous) {
    for (const row of previous.records) {
      if (row.isPinned) pins.set(row.id, row);
    }
  }
  const ordinary: ClipboardRecord[] = [];
  for (const row of page.records) {
    if (row.isPinned) pins.set(row.id, row);
    else ordinary.push(row);
  }
  const windowStartIndex = page.ordinaryOffset ?? Math.max(0, Math.floor(requestedOffset));
  const hasNewer = windowStartIndex > 0;
  const hasMore = page.hasMore;
  const slots = hasNewer
    ? (previous?.homeSlotIds ?? (previous && !previous.hasNewer ? homeSlots(previous.records) : undefined))
    : undefined;
  const bands: Band[] | undefined = ordinary.length && page.firstOrdinaryCursor && page.lastOrdinaryCursor
    ? [{ input: null, direction: 'older', first: page.firstOrdinaryCursor, last: page.lastOrdinaryCursor, ids: ordinary.map(row => row.id) }]
    : undefined;
  return {
    ...page,
    records: [...pins.values(), ...ordinary],
    bands,
    firstOrdinaryCursor: page.firstOrdinaryCursor,
    lastOrdinaryCursor: page.lastOrdinaryCursor,
    hasNewer,
    hasMore,
    homeSlotIds: slots,
    windowStartIndex,
    cursor: hasMore ? page.lastOrdinaryCursor ?? page.cursor : null,
  };
}

// Exclusive keysets: restart at the saved request boundary, not page 1 of history.
export async function reloadWindow(
  window: ClipboardPage,
  read: (cursor: ClipboardCursor | null, direction?: PageDirection) => Promise<ClipboardPage>,
  position: WindowPosition | undefined,
  reloadCount: number,
) {
  const input = position?.edge.input ?? null;
  const direction = position?.edge.direction ?? 'older';
  if (input && position) {
    if (!window.bands && !input.pinned) {
      // Bulk deletion past the boundary: try the surviving adjacent side first.
      const opposite = direction === 'older' ? 'newer' : 'older';
      window = mergeWindow(null, await read(input, opposite), input, opposite);
    }
    // Mixed head pages contain pins and digit slots. Their I/O budget depends on
    // the resident pins, never the distance to the deep ordinary window.
    const pins = new Map<string, ClipboardRecord>();
    let head: ClipboardPage = { records: [], totalRecords: 0, hasMore: false, cursor: null };
    let cursor: ClipboardCursor | null = null;
    const maxHeadPages = Math.ceil(position.pins / ORDINARY_PAGE_SIZE) + 2;
    for (let i = 0; i < maxHeadPages; i++) {
      const page = await read(cursor);
      for (const row of page.records) if (row.isPinned) pins.set(row.id, row);
      head = mergeWindow(head, { ...page, records: page.records.filter(row => !row.isPinned) }, cursor, 'older');
      cursor = page.cursor;
      if (!page.hasMore || !cursor || head.records.length >= QUICK_PASTE_DIGITS.length) break;
    }
    const slots = homeSlots(head.records);
    if (!window.bands || (!slots.length && head.hasMore)) return { ...head, records: [...pins.values(), ...head.records] };
    window.hasNewer = window.records.find(row => !row.isPinned)?.id !== slots[0];
    window.homeSlotIds = window.hasNewer ? slots : undefined;
    window.windowStartIndex = window.hasNewer ? (position.startIndex ?? window.windowStartIndex ?? 0) : 0;
    window.records = [...pins.values(), ...window.records.filter(row => !row.isPinned && !pins.has(row.id))];
  }
  const wanted = Math.min(ORDINARY_LIMIT, position?.count ?? reloadCount);
  const pinPages = !input && position ? Math.ceil(position.pins / ORDINARY_PAGE_SIZE) : 0;
  for (let i = 1; i < pinPages + ORDINARY_LIMIT / ORDINARY_PAGE_SIZE && window.hasMore && window.cursor; i++) {
    const count = position ? window.records.filter(row => !row.isPinned).length : window.records.length;
    if (count >= wanted && (!pinPages || window.records.length - count >= position!.pins)) break;
    const at = window.cursor;
    const more = mergeWindow(window, await read(at), at, 'older');
    if (more.records.length <= window.records.length) { window = more; break; }
    window = more;
  }
  return window;
}
