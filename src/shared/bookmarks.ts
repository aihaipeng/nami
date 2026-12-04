import type { MessageKey } from './i18n';

export const MAX_BOOKMARK_GROUPS = 7;
export const MAX_BOOKMARK_NAME_CHARS = 24;

export type BookmarkColorId =
  | 'crimson'
  | 'coral'
  | 'amber'
  | 'olive'
  | 'emerald'
  | 'teal'
  | 'azure'
  | 'indigo'
  | 'violet'
  | 'magenta';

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
  { id: 'olive', labelKey: 'bookmarkColorOlive' },
  { id: 'emerald', labelKey: 'bookmarkColorEmerald' },
  { id: 'teal', labelKey: 'bookmarkColorTeal' },
  { id: 'azure', labelKey: 'bookmarkColorAzure' },
  { id: 'indigo', labelKey: 'bookmarkColorIndigo' },
  { id: 'violet', labelKey: 'bookmarkColorViolet' },
  { id: 'magenta', labelKey: 'bookmarkColorMagenta' },
];

const CONTROL_CHARS_RE = /[\u0000-\u001F\u007F]/g;

export function sanitizeBookmarkNameInput(raw: string): string {
  return raw.replace(CONTROL_CHARS_RE, '');
}

const VALID_COLOR_IDS = new Set<string>(BOOKMARK_COLORS.map((item) => item.id));

export function isBookmarkColorId(color: string | null | undefined): color is BookmarkColorId {
  return typeof color === 'string' && VALID_COLOR_IDS.has(color);
}

export function bookmarkColorVar(color: string | null | undefined): string {
  return `var(--bookmark-color-${isBookmarkColorId(color) ? color : 'amber'})`;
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
  const used = new Set(groups.map((group) => group.color));
  return BOOKMARK_COLORS.find((item) => !used.has(item.id))?.id ?? BOOKMARK_COLORS[0].id;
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
