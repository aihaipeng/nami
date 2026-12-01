export const PREVIEW_MAX_PARAGRAPH_BYTES = 10_000;
export const LARGE_DETAIL_CHUNK_MIN_CHARS = 16_000;
export const LARGE_DETAIL_CHUNK_LINES = 80;
export const LIST_MIDDLE_TRUNCATE_MIN_UNITS = 28;
export const LIST_MIDDLE_TRUNCATE_MAX_TAIL_UNITS = 14;

export interface TruncatedPreviewText {
  text: string;
  truncated: boolean;
}

export interface DetailTextChunk {
  text: string;
  lines: number;
}

/**
 * Counts Unicode scalar values (code points) without allocating an intermediate
 * array like `Array.from(text)` or `[...text]`.
 */
export function countUnicodeScalars(text: string): number {
  let count = 0;
  const len = text.length;
  for (let i = 0; i < len; i += 1) {
    const code = text.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < len) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) i += 1;
    }
    count += 1;
  }
  return count;
}

/**
 * Returns true if `text` contains at least `min` Unicode scalar values, with an
 * O(1) fast path when UTF-16 length is already outside `[min, min * 2)` and early exit at `min`.
 */
export function hasAtLeastUnicodeScalars(text: string, min: number): boolean {
  if (min <= 0) return true;
  if (text.length < min) return false;
  if (text.length >= min * 2) return true;
  let count = 0;
  const len = text.length;
  for (let i = 0; i < len; i += 1) {
    const code = text.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < len) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) i += 1;
    }
    count += 1;
    if (count >= min) return true;
  }
  return false;
}

/**
 * Strips U+FFFC OBJECT REPLACEMENT CHARACTER from single-line list titles to
 * prevent CoreText line-truncation hangs on macOS 26 (mirrors Maccy).
 */
export function stripUnsafeTitleScalars(text: string): string {
  return text.includes('\uFFFC') ? text.replaceAll('\uFFFC', '') : text;
}

/**
 * Formats a clipboard list-row title to match Maccy `HistoryItem.generateTitle()`
 * + `ListItemTitleView` `.lineLimit(1)`: strips U+FFFC, trims surrounding
 * whitespace/newlines, and keeps only the first non-empty line rather than
 * concatenating subsequent lines with spaces.
 */
export function formatListTitle(text: string): string {
  const trimmed = stripUnsafeTitleScalars(text).trim();
  if (!trimmed) return '';
  const breakIdx = trimmed.search(/[\r\n\u0085\u2028\u2029]/);
  return breakIdx === -1 ? trimmed : trimmed.slice(0, breakIdx).trimEnd();
}

function codePointDisplayUnits(cp: number): number {
  if (
    (cp >= 0x1100 && cp <= 0x115f)
    || (cp >= 0x2e80 && cp <= 0xa4cf)
    || (cp >= 0xac00 && cp <= 0xd7a3)
    || (cp >= 0xf900 && cp <= 0xfaff)
    || (cp >= 0xfe10 && cp <= 0xfe6f)
    || (cp >= 0xff00 && cp <= 0xff60)
    || (cp >= 0xffe0 && cp <= 0xffe6)
    || cp >= 0x1f000
  ) {
    return 2;
  }
  return 1;
}

/**
 * Splits a single-line title into `[head, tail]` on a valid Unicode scalar
 * boundary for pure-CSS middle truncation (mirroring Maccy `.truncationMode(.middle)`),
 * preserving `head + tail === text` with zero DOM measurement overhead.
 */
export function splitMiddleTruncate(
  text: string,
  maxTailUnits = LIST_MIDDLE_TRUNCATE_MAX_TAIL_UNITS,
): [string, string] | null {
  // Each code point adds at most 2 display units, so short strings can never reach the threshold.
  if (text.length * 2 < LIST_MIDDLE_TRUNCATE_MIN_UNITS) return null;
  const scalars = Array.from(text);
  const units = new Array<number>(scalars.length);
  let totalUnits = 0;
  for (let i = 0; i < scalars.length; i += 1) {
    const unit = codePointDisplayUnits(scalars[i].codePointAt(0) ?? 0);
    units[i] = unit;
    totalUnits += unit;
  }
  if (totalUnits < LIST_MIDDLE_TRUNCATE_MIN_UNITS) {
    return null;
  }
  const targetTailUnits = Math.min(Math.floor(totalUnits * 0.42), maxTailUnits);
  let tailUnits = 0;
  let splitIdx = scalars.length;
  while (splitIdx > 1 && tailUnits < targetTailUnits) {
    splitIdx -= 1;
    tailUnits += units[splitIdx];
  }
  if (splitIdx <= 0 || splitIdx >= scalars.length) {
    return null;
  }
  return [scalars.slice(0, splitIdx).join(''), scalars.slice(splitIdx).join('')];
}

/**
 * Caps preview text at the first paragraph exceeding `maxParagraphBytes` UTF-8
 * bytes on a valid Unicode scalar boundary (mirrors Maccy `SizedString`).
 * Only affects detail preview rendering; stored/copied/edited text stays intact.
 */
export function truncatePreviewByParagraphBytes(
  text: string,
  maxParagraphBytes = PREVIEW_MAX_PARAGRAPH_BYTES,
): TruncatedPreviewText {
  const limit = Math.max(0, maxParagraphBytes);
  if (limit === 0) {
    return { text: '', truncated: text.length > 0 };
  }
  // Every UTF-16 code unit encodes to at most 3 UTF-8 bytes (a 4-byte astral
  // scalar uses 2 UTF-16 units = 2 bytes/unit), so <= limit/3 cannot exceed limit.
  if (text.length * 3 <= limit) {
    return { text, truncated: false };
  }

  let paragraphBytes = 0;
  let i = 0;
  const len = text.length;
  while (i < len) {
    const code = text.charCodeAt(i);
    if (
      code === 0x0a
      || code === 0x0b
      || code === 0x0c
      || code === 0x85
      || code === 0x2028
      || code === 0x2029
    ) {
      paragraphBytes = 0;
      i += 1;
      continue;
    }
    if (code === 0x0d) {
      paragraphBytes = 0;
      i += i + 1 < len && text.charCodeAt(i + 1) === 0x0a ? 2 : 1;
      continue;
    }

    let charBytes: number;
    let step = 1;
    if (code <= 0x7f) {
      charBytes = 1;
    } else if (code <= 0x7ff) {
      charBytes = 2;
    } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < len) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        charBytes = 4;
        step = 2;
      } else {
        charBytes = 3;
      }
    } else {
      charBytes = 3;
    }

    if (paragraphBytes + charBytes > limit) {
      return { text: text.slice(0, i), truncated: true };
    }
    paragraphBytes += charBytes;
    i += step;
  }

  return { text, truncated: false };
}

/**
 * Splits large multi-line detail text into line-bounded blocks so WebKit can
 * skip off-screen layout/paint via `content-visibility: auto`.
 */
export function splitLargeDetailChunks(
  text: string,
  minChars = LARGE_DETAIL_CHUNK_MIN_CHARS,
  linesPerChunk = LARGE_DETAIL_CHUNK_LINES,
): DetailTextChunk[] | null {
  if (text.length < minChars) {
    return null;
  }

  const chunks: DetailTextChunk[] = [];
  let chunkStart = 0;
  let lineCount = 1;
  let pos = 0;

  while (pos < text.length) {
    const nl = text.indexOf('\n', pos);
    if (nl === -1) {
      break;
    }
    if (lineCount >= linesPerChunk) {
      chunks.push({ text: text.slice(chunkStart, nl), lines: lineCount });
      chunkStart = nl + 1;
      lineCount = 1;
    } else {
      lineCount += 1;
    }
    pos = nl + 1;
  }

  if (chunks.length === 0) {
    return null;
  }
  chunks.push({ text: text.slice(chunkStart), lines: lineCount });
  return chunks;
}
