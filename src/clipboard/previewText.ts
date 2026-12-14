export const PREVIEW_MAX_PARAGRAPH_BYTES = 10_000;
export const PREVIEW_MAX_TOTAL_BYTES = 256 * 1024;
export const LARGE_DETAIL_CHUNK_MIN_CHARS = 16_000;
export const LARGE_DETAIL_CHUNK_LINES = 80;
export const LIST_TITLE_MAX_SCALARS = 256;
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

function isListWhitespaceCode(code: number): boolean {
  return (
    code === 0x20
    || (code >= 0x09 && code <= 0x0d)
    || code === 0x85
    || code === 0xa0
    || code === 0x1680
    || (code >= 0x2000 && code <= 0x200a)
    || code === 0x2028
    || code === 0x2029
    || code === 0x202f
    || code === 0x205f
    || code === 0x3000
    || code === 0xfeff
  );
}

function isHighSurrogate(code: number): boolean {
  return code >= 0xd800 && code <= 0xdbff;
}

function isLowSurrogate(code: number): boolean {
  return code >= 0xdc00 && code <= 0xdfff;
}

function decodeSurrogatePair(high: number, low: number): number {
  return ((high - 0xd800) << 10) + (low - 0xdc00) + 0x10000;
}

function isCleanListTitle(text: string, maxScalars: number): boolean {
  const len = text.length;
  if (len > maxScalars) return false;
  let prevSpace = true; // rejects leading space
  for (let i = 0; i < len; i += 1) {
    const code = text.charCodeAt(i);
    if (code === 0x20) {
      if (prevSpace) return false;
      prevSpace = true;
    } else if (code === 0xfffc || isListWhitespaceCode(code)) {
      return false;
    } else {
      prevSpace = false;
    }
  }
  return !prevSpace;
}

/**
 * Formats a clipboard list-row title into a high-density single line:
 * strips U+FFFC, trims surrounding whitespace, and collapses all line breaks,
 * indentation, and whitespace runs into a single ASCII space (bounded to
 * `maxScalars` Unicode scalars). Clean single-line strings return verbatim
 * with zero allocations.
 */
export function formatListTitle(text: string, maxScalars = LIST_TITLE_MAX_SCALARS): string {
  const len = text.length;
  if (len === 0 || maxScalars <= 0) return '';
  if (isCleanListTitle(text, maxScalars)) return text;

  let out = '';
  let scalars = 0;
  let pendingSpace = false;
  let segStart = -1;
  let i = 0;

  while (i < len && scalars < maxScalars) {
    const code = text.charCodeAt(i);
    if (code === 0xfffc) {
      if (segStart !== -1) {
        out += text.slice(segStart, i);
        segStart = -1;
      }
      i += 1;
      continue;
    }
    if (isListWhitespaceCode(code)) {
      // Keep a single interior ASCII space inside the current slice to minimize concatenations.
      if (
        code === 0x20
        && segStart !== -1
        && scalars + 1 < maxScalars
        && i + 1 < len
      ) {
        const nextCode = text.charCodeAt(i + 1);
        if (nextCode !== 0xfffc && !isListWhitespaceCode(nextCode)) {
          i += 1;
          scalars += 1;
          continue;
        }
      }
      if (segStart !== -1) {
        out += text.slice(segStart, i);
        segStart = -1;
      }
      if (scalars > 0) pendingSpace = true;
      i += 1;
      continue;
    }

    if (pendingSpace) {
      if (scalars + 1 >= maxScalars) break;
      out += ' ';
      scalars += 1;
      pendingSpace = false;
    }

    if (segStart === -1) segStart = i;
    const step = isHighSurrogate(code) && i + 1 < len && isLowSurrogate(text.charCodeAt(i + 1)) ? 2 : 1;
    i += step;
    scalars += 1;
  }

  if (segStart !== -1) {
    out += text.slice(segStart, i);
  }
  return out;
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
 * preserving `head + tail === text` with zero intermediate array or DOM overhead.
 */
export function splitMiddleTruncate(
  text: string,
  maxTailUnits = LIST_MIDDLE_TRUNCATE_MAX_TAIL_UNITS,
): [string, string] | null {
  const len = text.length;
  // Each code point adds at most 2 display units, so short strings can never reach the threshold.
  if (len * 2 < LIST_MIDDLE_TRUNCATE_MIN_UNITS) return null;

  let totalUnits = 0;
  let scalarCount = 0;
  for (let i = 0; i < len; ) {
    const code = text.charCodeAt(i);
    let cp = code;
    let step = 1;
    if (isHighSurrogate(code) && i + 1 < len) {
      const next = text.charCodeAt(i + 1);
      if (isLowSurrogate(next)) {
        cp = decodeSurrogatePair(code, next);
        step = 2;
      }
    }
    totalUnits += codePointDisplayUnits(cp);
    scalarCount += 1;
    i += step;
  }
  if (totalUnits < LIST_MIDDLE_TRUNCATE_MIN_UNITS || scalarCount < 2) {
    return null;
  }

  const targetTailUnits = Math.min(Math.floor(totalUnits * 0.42), maxTailUnits);
  let tailUnits = 0;
  let splitOffset = len;
  let tailScalars = 0;
  while (splitOffset > 0 && tailScalars < scalarCount - 1 && tailUnits < targetTailUnits) {
    let prev = splitOffset - 1;
    let cp = text.charCodeAt(prev);
    if (isLowSurrogate(cp) && prev > 0) {
      const high = text.charCodeAt(prev - 1);
      if (isHighSurrogate(high)) {
        cp = decodeSurrogatePair(high, cp);
        prev -= 1;
      }
    }
    splitOffset = prev;
    tailScalars += 1;
    tailUnits += codePointDisplayUnits(cp);
  }
  if (splitOffset <= 0 || splitOffset >= len) {
    return null;
  }
  return [text.slice(0, splitOffset), text.slice(splitOffset)];
}

/**
 * Caps preview text at the first paragraph exceeding `maxParagraphBytes` UTF-8
 * bytes on a valid Unicode scalar boundary (mirrors Maccy `SizedString`).
 * Only affects detail preview rendering; stored/copied/edited text stays intact.
 */
export function truncatePreviewByParagraphBytes(
  text: string,
  maxParagraphBytes = PREVIEW_MAX_PARAGRAPH_BYTES,
  maxTotalBytes = PREVIEW_MAX_TOTAL_BYTES,
): TruncatedPreviewText {
  const paragraphLimit = Math.max(0, maxParagraphBytes);
  const totalLimit = Math.max(0, maxTotalBytes);
  if (paragraphLimit === 0 || totalLimit === 0) {
    return { text: '', truncated: text.length > 0 };
  }
  // Every UTF-16 code unit encodes to at most 3 UTF-8 bytes (a 4-byte astral
  // scalar uses 2 UTF-16 units = 2 bytes/unit), so <= min(paragraphLimit, totalLimit)/3 cannot exceed either limit.
  const fastLimit = Math.min(paragraphLimit, totalLimit);
  if (text.length * 3 <= fastLimit) {
    return { text, truncated: false };
  }

  let paragraphBytes = 0;
  let totalBytes = 0;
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
      const breakBytes = code <= 0x7f ? 1 : code <= 0x7ff ? 2 : 3;
      if (totalBytes + breakBytes > totalLimit) {
        return { text: text.slice(0, i), truncated: true };
      }
      totalBytes += breakBytes;
      paragraphBytes = 0;
      i += 1;
      continue;
    }
    if (code === 0x0d) {
      const step = i + 1 < len && text.charCodeAt(i + 1) === 0x0a ? 2 : 1;
      if (totalBytes + step > totalLimit) {
        return { text: text.slice(0, i), truncated: true };
      }
      totalBytes += step;
      paragraphBytes = 0;
      i += step;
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

    if (paragraphBytes + charBytes > paragraphLimit || totalBytes + charBytes > totalLimit) {
      return { text: text.slice(0, i), truncated: true };
    }
    paragraphBytes += charBytes;
    totalBytes += charBytes;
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
