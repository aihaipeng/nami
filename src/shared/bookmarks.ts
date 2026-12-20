import type { MessageKey } from './i18n';

export const MAX_BOOKMARK_GROUPS = 5;
export const MAX_RECORD_BOOKMARKS = 3;
export const MAX_BOOKMARK_NAME_CHARS = 24;

export type BookmarkColorId =
  | 'crimson'
  | 'coral'
  | 'amber'
  | 'emerald'
  | 'teal'
  | 'azure'
  | 'violet'
  | 'magenta'
  | 'brown'
  | 'slate';

export interface BookmarkGroup {
  id: string;
  name: string;
  color: BookmarkColorId;
  position: number;
  createdAt: number;
}

export interface BookmarkColorOption {
  id: BookmarkColorId;
  labelKey: MessageKey;
}

export const BOOKMARK_COLORS: readonly BookmarkColorOption[] = [
  { id: 'crimson', labelKey: 'bookmarkColorCrimson' },
  { id: 'coral', labelKey: 'bookmarkColorCoral' },
  { id: 'amber', labelKey: 'bookmarkColorAmber' },
  { id: 'emerald', labelKey: 'bookmarkColorEmerald' },
  { id: 'teal', labelKey: 'bookmarkColorTeal' },
  { id: 'azure', labelKey: 'bookmarkColorAzure' },
  { id: 'violet', labelKey: 'bookmarkColorViolet' },
  { id: 'magenta', labelKey: 'bookmarkColorMagenta' },
  { id: 'brown', labelKey: 'bookmarkColorBrown' },
  { id: 'slate', labelKey: 'bookmarkColorSlate' },
];

export const DEFAULT_BOOKMARK_COLOR_ORDER: readonly BookmarkColorId[] = [
  'azure',
  'crimson',
  'emerald',
  'amber',
  'violet',
  'coral',
  'teal',
  'magenta',
  'brown',
  'slate',
];

const LEGACY_COLOR_MAP: Record<string, BookmarkColorId> = {
  olive: 'emerald',
  indigo: 'azure',
};

const CONTROL_CHARS_RE = /[\u0000-\u001F\u007F]/g;

export function sanitizeBookmarkNameInput(raw: string): string {
  return raw.replace(CONTROL_CHARS_RE, '');
}

const VALID_COLOR_IDS = new Set<string>(BOOKMARK_COLORS.map((item) => item.id));

export function isBookmarkColorId(color: string | null | undefined): color is BookmarkColorId {
  return typeof color === 'string' && VALID_COLOR_IDS.has(color);
}

export function normalizeBookmarkColorId(color: string | null | undefined): BookmarkColorId {
  if (isBookmarkColorId(color)) return color;
  if (typeof color === 'string' && color in LEGACY_COLOR_MAP) return LEGACY_COLOR_MAP[color];
  return 'amber';
}

export function bookmarkColorVar(color: string | null | undefined): string {
  return `var(--bookmark-color-${normalizeBookmarkColorId(color)})`;
}

export function bookmarkCheckVar(color: string | null | undefined): string {
  return `var(--bookmark-check-${normalizeBookmarkColorId(color)})`;
}

export function nextDefaultBookmarkName(groups: readonly BookmarkGroup[], prefix: string): string {
  const used = new Set(groups.map((group) => group.name.trim().toLowerCase()));
  for (let index = 1; index <= MAX_BOOKMARK_GROUPS + 16; index += 1) {
    const candidate = `${prefix}${index}`;
    if (!used.has(candidate.trim().toLowerCase())) return candidate;
  }
  return `${prefix}${groups.length + 1}`;
}

export function nextDefaultBookmarkColor(groups: readonly BookmarkGroup[]): BookmarkColorId {
  const used = new Set(groups.map((group) => normalizeBookmarkColorId(group.color)));
  return DEFAULT_BOOKMARK_COLOR_ORDER.find((id) => !used.has(id)) ?? DEFAULT_BOOKMARK_COLOR_ORDER[0];
}

export function usedBookmarkColors(
  groups: readonly BookmarkGroup[],
  excludeId?: string,
): Map<BookmarkColorId, BookmarkGroup> {
  const map = new Map<BookmarkColorId, BookmarkGroup>();
  for (const group of groups) {
    if (group.id === excludeId) continue;
    const color = normalizeBookmarkColorId(group.color);
    if (!map.has(color)) map.set(color, group);
  }
  return map;
}

export function resolveRecordBookmarkIds(
  record: { bookmarkId?: string | null; bookmarkIds?: readonly string[] | null } | null | undefined,
  groups?: readonly BookmarkGroup[],
): string[] {
  if (!record) return [];
  const raw = record.bookmarkIds && record.bookmarkIds.length > 0
    ? record.bookmarkIds
    : (record.bookmarkId ? [record.bookmarkId] : []);
  const validGroupIds = groups ? new Set(groups.map((group) => group.id)) : null;
  const result: string[] = [];
  for (const id of raw) {
    if (!id || result.includes(id)) continue;
    if (validGroupIds && !validGroupIds.has(id)) continue;
    result.push(id);
    if (result.length >= MAX_RECORD_BOOKMARKS) break;
  }
  return result;
}

export type BookmarkNameError = 'empty' | 'tooLong' | 'duplicate' | null;

export function validateBookmarkName(
  raw: string,
  groups: readonly BookmarkGroup[],
  excludeId?: string,
): BookmarkNameError {
  const trimmed = raw.trim();
  if (!trimmed) return 'empty';
  let scalarCount = 0;
  for (const _ch of trimmed) {
    scalarCount += 1;
    if (scalarCount > MAX_BOOKMARK_NAME_CHARS) return 'tooLong';
  }
  const lower = trimmed.toLowerCase();
  const duplicate = groups.some((group) => group.id !== excludeId && group.name.trim().toLowerCase() === lower);
  return duplicate ? 'duplicate' : null;
}
