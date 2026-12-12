import type { ClipboardCursor, ClipboardPage, ClipboardRecord } from './useClipboard';
import { QUICK_PASTE_DIGITS } from '../shared/clipboardShortcuts';

export const ORDINARY_LIMIT = 250;
export const ORDINARY_PAGE_SIZE = 50;
export interface WindowPosition {
  edge: Pick<Band, 'input' | 'direction'>;
  count: number;
  pins: number;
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
    if (!previous) return page;
    const rows = new Map(previous.records.map(row => [row.id, row]));
    for (const row of page.records) if (!rows.has(row.id)) rows.set(row.id, row);
    return { ...page, records: [...rows.values()] };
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
  if (newer) add(page.records);
  if (previous) add(previous.records.filter(row => !incomingIds.has(row.id)));
  if (!newer) add(page.records);
  for (const id of pins.keys()) ordinary.delete(id);
  let hasNewer = newer ? page.hasMore : previous?.hasNewer ?? false;
  let hasMore = newer ? previous?.hasMore ?? true : page.hasMore;
  let slots = previous?.homeSlotIds;
  while (ordinary.size > ORDINARY_LIMIT && bands.length > 1) {
    if (!hasNewer && !newer) slots = homeSlots(ordinary.values());
    const evicted = newer ? bands.pop()! : bands.shift()!;
    for (const id of evicted.ids) ordinary.delete(id);
    if (newer) hasMore = true; else hasNewer = true;
  }
  const first = bands[0]?.first;
  const last = bands.at(-1)?.last;
  return { ...page, records: [...pins.values(), ...ordinary.values()], bands: bands.length ? bands : undefined,
    firstOrdinaryCursor: first, lastOrdinaryCursor: last, hasNewer, hasMore, homeSlotIds: hasNewer ? slots : undefined,
    cursor: hasMore ? last ?? page.cursor : null };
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
