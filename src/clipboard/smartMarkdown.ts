export interface SmartMarkdown {
  kind: 'markdown';
}

export type MarkdownInline =
  | { type: 'text'; text: string }
  | { type: 'code'; text: string }
  | { type: 'strong'; children: MarkdownInline[] }
  | { type: 'em'; children: MarkdownInline[] }
  | { type: 'del'; children: MarkdownInline[] }
  | { type: 'link'; href: string; children: MarkdownInline[] }
  | { type: 'image'; alt: string; href: string | null }
  | { type: 'break' };

export type MarkdownAlignment = 'left' | 'center' | 'right' | null;

export interface MarkdownListItem {
  checked: boolean | null;
  inlines: MarkdownInline[];
}

export type MarkdownBlock =
  | { type: 'heading'; level: 1 | 2 | 3 | 4 | 5 | 6; inlines: MarkdownInline[] }
  | { type: 'code'; lang: string | null; text: string }
  | { type: 'blockquote'; blocks: MarkdownBlock[] }
  | { type: 'list'; ordered: boolean; start: number; items: MarkdownListItem[] }
  | { type: 'table'; alignments: MarkdownAlignment[]; header: MarkdownInline[][]; rows: MarkdownInline[][][] }
  | { type: 'hr' }
  | { type: 'paragraph'; inlines: MarkdownInline[] };

const MAX_SMART_MARKDOWN_CHARS = 65_536;
const MAX_SMART_MARKDOWN_LINES = 1_500;
const MAX_BLOCKQUOTE_DEPTH = 4;
const MAX_INLINE_DEPTH = 4;
const MAX_MARKDOWN_LINK_URL_CHARS = 2_048;
export const MAX_MARKDOWN_TABLE_ROWS = 200;
export const MAX_MARKDOWN_TABLE_COLS = 30;

// Keep each pair of whitespace runs separated by a required token.
const FENCE_OPEN_RE = /^[ \t]{0,3}(`{3,}|~{3,})(?:[ \t]*([^\s`~]+))?[ \t]*$/;
const HEADING_RE = /^[ \t]{0,3}(#{1,6})[ \t](.+)$/;
const HR_RE = /^[ \t]{0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$/;
const TABLE_SEP_RE = /^[ \t]*(?:\|[ \t]*)?:?-{3,}:?[ \t]*(?:\|[ \t]*:?-{3,}:?[ \t]*)+(?:\|[ \t]*)?$/;
const UNORDERED_ITEM_RE = /^[ \t]{0,3}[-*+][ \t]+(.*)$/;
const ORDERED_ITEM_RE = /^[ \t]{0,3}(\d{1,6})\.[ \t]+(.*)$/;
const TASK_PREFIX_RE = /^\[([ xX])\][ \t]+(.*)$/;
const BLOCKQUOTE_RE = /^[ \t]{0,3}>[ \t]?(.*)$/;

function hasMarkdownLinkSignal(line: string): boolean {
  let pos = 0;
  while (pos < line.length) {
    const mid = line.indexOf('](', pos);
    if (mid < 0) return false;

    let open = mid - 1;
    let validLabel = false;
    while (open >= 0) {
      const ch = line.charCodeAt(open);
      if (ch === 91) { // '['
        validLabel = open + 1 < mid;
        break;
      }
      if (ch === 93 || ch === 10 || ch === 13) break;
      open -= 1;
    }

    const urlStart = mid + 2;
    const after = line.slice(urlStart, urlStart + 8).toLowerCase();
    const schemeLen = after.startsWith('https://')
      ? 8
      : after.startsWith('http://') || after.startsWith('mailto:')
        ? 7
        : 0;

    if (validLabel && schemeLen > 0) {
      const scanLimit = Math.min(line.length, urlStart + MAX_MARKDOWN_LINK_URL_CHARS);
      let cursor = urlStart + schemeLen;
      let hasBody = false;
      while (cursor < scanLimit) {
        const ch = line.charCodeAt(cursor);
        if (ch === 41) { // ')'
          if (hasBody) return true;
          break;
        }
        if (ch <= 32 || ch === 10 || ch === 13) break;
        hasBody = true;
        cursor += 1;
      }
      pos = Math.max(cursor, urlStart);
    } else {
      pos = urlStart;
    }
  }
  return false;
}

function hasMarkdownHintChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    if (
      ch === 96 // '`'
      || ch === 126 // '~'
      || ch === 124 // '|'
      || ch === 91 // '['
      || (ch === 35 && text.charCodeAt(i + 1) === 35) // '##'
    ) {
      return true;
    }
  }
  return false;
}

function splitTableRow(line: string, maxCols = MAX_MARKDOWN_TABLE_COLS): string[] {
  let trimmed = line.trim();
  if (trimmed.startsWith('|')) trimmed = trimmed.slice(1);
  if (trimmed.endsWith('|') && !trimmed.endsWith('\\|')) trimmed = trimmed.slice(0, -1);
  const cells: string[] = [];
  let current = '';
  for (let i = 0; i < trimmed.length; i += 1) {
    if (trimmed[i] === '\\' && trimmed[i + 1] === '|') {
      current += '|';
      i += 1;
    } else if (trimmed[i] === '|') {
      cells.push(current.trim());
      if (cells.length >= maxCols) return cells;
      current = '';
    } else {
      current += trimmed[i];
    }
  }
  if (cells.length < maxCols) {
    cells.push(current.trim());
  }
  return cells;
}

function parseTableAlignments(line: string, expectedCols: number): MarkdownAlignment[] | null {
  if (!TABLE_SEP_RE.test(line)) return null;
  const cells = splitTableRow(line, expectedCols);
  if (cells.length < 2) return null;
  const alignments: MarkdownAlignment[] = [];
  for (let i = 0; i < expectedCols; i += 1) {
    const cell = (cells[i] ?? '---').trim();
    const left = cell.startsWith(':');
    const right = cell.endsWith(':');
    if (left && right) alignments.push('center');
    else if (right) alignments.push('right');
    else if (left) alignments.push('left');
    else alignments.push(null);
  }
  return alignments;
}

function isSafeLinkHref(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();
  if (lower.startsWith('http://') || lower.startsWith('https://') || lower.startsWith('mailto:')) {
    return trimmed;
  }
  return null;
}

function isRepeatedFenceChar(trimmedLine: string, fenceCode: number, minLen: number): boolean {
  if (trimmedLine.length < minLen) return false;
  for (let i = 0; i < trimmedLine.length; i += 1) {
    if (trimmedLine.charCodeAt(i) !== fenceCode) return false;
  }
  return true;
}

function isHorizontalSpace(code: number): boolean {
  return code === 32 || code === 9;
}

function trimHeadingTitle(title: string): string {
  let start = 0;
  let end = title.length;
  // The original heading grammar requires at least one character in the title.
  while (start + 1 < end && isHorizontalSpace(title.charCodeAt(start))) start += 1;
  while (end > start + 1 && isHorizontalSpace(title.charCodeAt(end - 1))) end -= 1;
  while (end > start + 1 && title.charCodeAt(end - 1) === 35) end -= 1;
  while (end > start + 1 && isHorizontalSpace(title.charCodeAt(end - 1))) end -= 1;
  return title.slice(start, end);
}

function isAsciiAlphaNum(code: number): boolean {
  return (code >= 48 && code <= 57) || (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
}

function isAsciiPunct(code: number): boolean {
  return (
    (code >= 33 && code <= 47)
    || (code >= 58 && code <= 64)
    || (code >= 91 && code <= 96)
    || (code >= 123 && code <= 126)
  );
}

function exceedsMaxLines(text: string, fromPos: number, countedLines: number): boolean {
  let lines = countedLines;
  let pos = fromPos;
  while (pos <= text.length) {
    lines += 1;
    if (lines > MAX_SMART_MARKDOWN_LINES) return true;
    const nl = text.indexOf('\n', pos);
    if (nl === -1) return false;
    pos = nl + 1;
  }
  return false;
}

function finishMarkdownMatch(text: string, fromPos: number, countedLines: number): SmartMarkdown | null {
  return exceedsMaxLines(text, fromPos, countedLines) ? null : { kind: 'markdown' };
}

function hasNonWhitespaceSlice(line: string, from: number, to: number): boolean {
  for (let k = from; k < to; k += 1) {
    if (!isHorizontalSpace(line.charCodeAt(k))) return true;
  }
  return false;
}

function isSubheadingLine(line: string): boolean {
  const len = line.length;
  let i = 0;
  while (i < len && i < 3 && isHorizontalSpace(line.charCodeAt(i))) {
    i += 1;
  }
  let hashes = 0;
  while (i < len && line.charCodeAt(i) === 35) {
    hashes += 1;
    i += 1;
    if (hashes > 6) return false;
  }
  if (hashes < 2 || i >= len || !isHorizontalSpace(line.charCodeAt(i))) return false;

  let start = i + 1;
  while (start < len && isHorizontalSpace(line.charCodeAt(start))) start += 1;
  let end = len;
  while (end > start && isHorizontalSpace(line.charCodeAt(end - 1))) end -= 1;
  if (end > start && line.charCodeAt(end - 1) === 35) {
    let hashStart = end;
    while (hashStart > start && line.charCodeAt(hashStart - 1) === 35) hashStart -= 1;
    if (hashStart === start || isHorizontalSpace(line.charCodeAt(hashStart - 1))) {
      end = hashStart;
      while (end > start && isHorizontalSpace(line.charCodeAt(end - 1))) end -= 1;
    }
  }
  for (let k = start; k < end; k += 1) {
    const code = line.charCodeAt(k);
    if (code >= 0x80 || isAsciiAlphaNum(code)) return true;
  }
  return false;
}

function hasClosedBold(line: string): boolean {
  let i = line.indexOf('**');
  if (i === -1) return false;
  const len = line.length;
  let openEnd = -1;
  while (i !== -1 && i + 4 < len) {
    const prev = i > 0 ? line.charCodeAt(i - 1) : 0;
    const next = line.charCodeAt(i + 2);
    if (prev !== 92 && prev !== 42 && !isHorizontalSpace(next) && next !== 42) {
      openEnd = i + 2;
      break;
    }
    i = line.indexOf('**', i + 2);
  }
  if (openEnd === -1) return false;

  let close = line.indexOf('**', openEnd + 1);
  while (close !== -1) {
    const beforeClose = line.charCodeAt(close - 1);
    const afterClose = close + 2 < len ? line.charCodeAt(close + 2) : 0;
    if (
      beforeClose !== 92
      && !isHorizontalSpace(beforeClose)
      && beforeClose !== 42
      && afterClose !== 42
      && !(isAsciiPunct(beforeClose) && isAsciiAlphaNum(afterClose))
    ) {
      return true;
    }
    close = line.indexOf('**', close + 1);
  }
  return false;
}

function nextSingleBacktick(line: string, from: number): number {
  const len = line.length;
  let idx = line.indexOf('`', from);
  while (idx !== -1) {
    if (idx + 1 < len && line.charCodeAt(idx + 1) === 96) {
      while (idx < len && line.charCodeAt(idx) === 96) idx += 1;
      idx = idx < len ? line.indexOf('`', idx) : -1;
      continue;
    }
    if (idx > 0 && line.charCodeAt(idx - 1) === 96) {
      idx = line.indexOf('`', idx + 1);
      continue;
    }
    return idx;
  }
  return -1;
}

function hasInlineCodeSpan(line: string): boolean {
  let open = nextSingleBacktick(line, 0);
  while (open !== -1) {
    const prev = open > 0 ? line.charCodeAt(open - 1) : 0;
    if (prev === 92 || prev === 61) {
      open = nextSingleBacktick(line, open + 1);
      continue;
    }
    let close = nextSingleBacktick(line, open + 1);
    while (close !== -1 && line.charCodeAt(close - 1) === 92) {
      close = nextSingleBacktick(line, close + 1);
    }
    if (close === -1) return false;
    if (hasNonWhitespaceSlice(line, open + 1, close)) return true;
    open = nextSingleBacktick(line, close + 1);
  }
  return false;
}

function isTopLevelListLine(line: string): boolean {
  const len = line.length;
  if (len < 3) return false;
  const c0 = line.charCodeAt(0);
  if (c0 === 45 || c0 === 42 || c0 === 43) {
    return isHorizontalSpace(line.charCodeAt(1)) && hasNonWhitespaceSlice(line, 2, len) && !HR_RE.test(line);
  }
  let digits = 0;
  while (digits < len && digits < 6) {
    const code = line.charCodeAt(digits);
    if (code < 48 || code > 57) break;
    digits += 1;
  }
  if (digits >= 1 && digits + 2 < len && line.charCodeAt(digits) === 46) {
    if (isHorizontalSpace(line.charCodeAt(digits + 1))) {
      return hasNonWhitespaceSlice(line, digits + 2, len);
    }
  }
  return false;
}

/**
 * Zero-heuristic Markdown detector (single-pass cursor scan, no array allocation).
 * Matches only unambiguous Markdown anchors:
 * 1. Paired fenced code block (```...``` or ~~~...~~~)
 * 2. GFM table header + separator row (|---|---|)
 * 3. Standard Markdown link/image [label](https://... | http://... | mailto:...)
 * 4. ATX subheading (##..###### + alphanumeric/non-ASCII title) paired with
 *    a deterministic companion (closed **bold**, `inline code`, or >= 2 top-level list items)
 */
export function parseSmartMarkdown(trimmed: string): SmartMarkdown | null {
  const len = trimmed.length;
  if (len < 8 || len > MAX_SMART_MARKDOWN_CHARS || !hasMarkdownHintChar(trimmed)) {
    return null;
  }
  if (trimmed.startsWith('#!')) return null;

  let inFenceCode = 0;
  let inFenceLen = 0;
  let lineCount = 0;
  let prevLine = '';
  let hasPrevLine = false;
  let hasSubheading = false;
  let hasCompanion = false;
  let topLevelListCount = 0;
  let pos = 0;

  while (pos <= len) {
    let nl = trimmed.indexOf('\n', pos);
    if (nl === -1) nl = len;
    const rawEnd = nl > pos && trimmed.charCodeAt(nl - 1) === 13 ? nl - 1 : nl;
    const line = trimmed.slice(pos, rawEnd);
    pos = nl + 1;

    lineCount += 1;
    if (lineCount > MAX_SMART_MARKDOWN_LINES) return null;

    if (inFenceCode !== 0) {
      if (isRepeatedFenceChar(line.trim(), inFenceCode, inFenceLen)) {
        return finishMarkdownMatch(trimmed, pos, lineCount);
      }
      if (nl === len) break;
      continue;
    }

    const fenceOpen = FENCE_OPEN_RE.exec(line);
    if (fenceOpen) {
      inFenceCode = fenceOpen[1].charCodeAt(0);
      inFenceLen = fenceOpen[1].length;
      hasPrevLine = false;
      if (nl === len) break;
      continue;
    }

    if (hasPrevLine && prevLine.includes('|') && TABLE_SEP_RE.test(line)) {
      if (splitTableRow(prevLine).length >= 2) {
        return finishMarkdownMatch(trimmed, pos, lineCount);
      }
    }

    if (line.includes('](') && hasMarkdownLinkSignal(line)) {
      return finishMarkdownMatch(trimmed, pos, lineCount);
    }

    if (!hasSubheading && isSubheadingLine(line)) {
      hasSubheading = true;
    }
    if (!hasCompanion) {
      if (hasClosedBold(line) || hasInlineCodeSpan(line)) {
        hasCompanion = true;
      } else if (isTopLevelListLine(line)) {
        topLevelListCount += 1;
        if (topLevelListCount >= 2) {
          hasCompanion = true;
        }
      }
    }
    if (hasSubheading && hasCompanion) {
      return finishMarkdownMatch(trimmed, pos, lineCount);
    }

    prevLine = line;
    hasPrevLine = true;
    if (nl === len) break;
  }

  return null;
}

function findClosingDelimiter(text: string, from: number, delimiter: string): number {
  const singleStar = delimiter === '*';
  let idx = text.indexOf(delimiter, from);
  while (idx !== -1) {
    if (idx > from) {
      const before = text.charCodeAt(idx - 1);
      // Reject escaped, whitespace-preceded, or (for single `*`) a trailing `*` whose
      // preceding `*` was already rejected as part of a `**` run.
      if (before !== 92 && before !== 32 && before !== 9 && (!singleStar || before !== 42)) {
        return idx;
      }
    }
    idx = text.indexOf(delimiter, idx + 1);
  }
  return -1;
}

function parseInlines(input: string, depth = 0): MarkdownInline[] {
  const nodes: MarkdownInline[] = [];
  const len = input.length;
  let plain = '';
  let plainStart = -1;

  const flushPlain = (end = i) => {
    if (plainStart !== -1 && end > plainStart) {
      plain += input.slice(plainStart, end);
      plainStart = -1;
    }
    if (plain) {
      nodes.push({ type: 'text', text: plain });
      plain = '';
    }
  };

  const noCloseDelims = new Set<string>();
  let minUnmatchedTickLen = Number.POSITIVE_INFINITY;
  let noCloseBracket = false;
  let cachedCloseBracket = -2;
  let noCloseParen = false;
  let failedUrlScanChars = 0;
  const failedUrlScanBudget = Math.max(8_192, len * 2);

  let i = 0;
  while (i < len) {
    const ch = input[i];

    // Hard line break represented by '\n' inside a paragraph.
    if (ch === '\n') {
      flushPlain();
      nodes.push({ type: 'break' });
      i += 1;
      continue;
    }

    // Backslash escape for punctuation.
    if (ch === '\\' && i + 1 < len && /[!#()*+\-.[\]_`{}~\\|>]/.test(input[i + 1])) {
      if (plainStart !== -1) {
        plain += input.slice(plainStart, i);
        plainStart = -1;
      }
      plain += input[i + 1];
      i += 2;
      continue;
    }

    // Inline code span.
    if (ch === '`') {
      let tickEnd = i;
      while (tickEnd < len && input[tickEnd] === '`') tickEnd += 1;
      const ticks = input.slice(i, tickEnd);
      const close = ticks.length >= minUnmatchedTickLen ? -1 : input.indexOf(ticks, tickEnd);
      if (close !== -1) {
        flushPlain(i);
        const inner = input.slice(tickEnd, close);
        const trimmedCode = inner.length >= 2 && inner.startsWith(' ') && inner.endsWith(' ') && inner.trim().length > 0
          ? inner.slice(1, -1)
          : inner;
        nodes.push({ type: 'code', text: trimmedCode });
        i = close + ticks.length;
        continue;
      }
      minUnmatchedTickLen = Math.min(minUnmatchedTickLen, ticks.length);
      if (plainStart === -1) plainStart = i;
      i = tickEnd;
      continue;
    }

    // Image or Link: ![alt](url) or [label](url)
    if (depth < MAX_INLINE_DEPTH && !noCloseBracket && (ch === '[' || (ch === '!' && input[i + 1] === '['))) {
      const isImage = ch === '!';
      const labelStart = isImage ? i + 2 : i + 1;
      if (cachedCloseBracket < labelStart) {
        cachedCloseBracket = input.indexOf(']', labelStart);
        if (cachedCloseBracket === -1) noCloseBracket = true;
      }
      const labelEnd = cachedCloseBracket;
      if (labelEnd !== -1 && input[labelEnd + 1] === '(' && !noCloseParen) {
        const urlStart = labelEnd + 2;
        const urlScanEnd = Math.min(len, urlStart + MAX_MARKDOWN_LINK_URL_CHARS);
        let urlEnd = -1;
        let parenDepth = 0;
        let stoppedEarly = false;
        let sawCloseParen = false;
        let j = urlStart;
        for (; j < urlScanEnd; j += 1) {
          const code = input.charCodeAt(j);
          if (code <= 0x20 || code === 0x7f) {
            stoppedEarly = true;
            break;
          }
          if (code === 40) {
            parenDepth += 1;
            if (parenDepth > 16) {
              stoppedEarly = true;
              break;
            }
          } else if (code === 41) {
            sawCloseParen = true;
            if (parenDepth === 0) {
              urlEnd = j;
              break;
            }
            parenDepth -= 1;
          }
        }
        if (urlEnd === -1) {
          failedUrlScanChars += j - urlStart;
          if ((!stoppedEarly && j === len && !sawCloseParen) || failedUrlScanChars > failedUrlScanBudget) {
            noCloseParen = true;
          }
        }
        if (urlEnd !== -1) {
          const rawLabel = input.slice(labelStart, labelEnd);
          const rawUrl = input.slice(urlStart, urlEnd).trim();
          const safeHref = isSafeLinkHref(rawUrl);
          flushPlain();
          if (isImage) {
            nodes.push({ type: 'image', alt: rawLabel.trim(), href: safeHref });
          } else if (safeHref) {
            nodes.push({ type: 'link', href: safeHref, children: parseInlines(rawLabel, depth + 1) });
          } else {
            // Downgrade unsafe/non-HTTP schemes (e.g. javascript:, data:) to inert text.
            nodes.push(...parseInlines(rawLabel, depth + 1));
          }
          i = urlEnd + 1;
          continue;
        }
      }
    }

    // Strong (**...**) or Strikethrough (~~...~~)
    if (depth < MAX_INLINE_DEPTH && ((ch === '*' && input[i + 1] === '*') || (ch === '~' && input[i + 1] === '~'))) {
      const delim = ch + ch;
      if (!noCloseDelims.has(delim) && i + 2 < len && input[i + 2] !== ' ' && input[i + 2] !== '\t') {
        const close = findClosingDelimiter(input, i + 2, delim);
        if (close !== -1) {
          flushPlain();
          const children = parseInlines(input.slice(i + 2, close), depth + 1);
          nodes.push({ type: ch === '*' ? 'strong' : 'del', children });
          i = close + 2;
          continue;
        }
        noCloseDelims.add(delim);
      }
    }

    // Emphasis (*...*) — deliberately avoids `_` to prevent breaking snake_case identifiers,
    // and never splits the second `*` of an unmatched `**` delimiter run into a bogus opener.
    if (
      depth < MAX_INLINE_DEPTH
      && ch === '*'
      && input[i + 1] !== '*'
      && (i === 0 || input[i - 1] !== '*')
      && !noCloseDelims.has('*')
      && i + 1 < len
      && input[i + 1] !== ' '
      && input[i + 1] !== '\t'
    ) {
      const close = findClosingDelimiter(input, i + 1, '*');
      if (close !== -1) {
        flushPlain();
        nodes.push({ type: 'em', children: parseInlines(input.slice(i + 1, close), depth + 1) });
        i = close + 1;
        continue;
      }
      noCloseDelims.add('*');
    }

    if (plainStart === -1) plainStart = i;
    i += 1;
  }

  flushPlain(len);
  return nodes;
}

function isBlockStarter(lines: string[], index: number): boolean {
  const line = lines[index];
  if (!line.trim()) return true;
  if (FENCE_OPEN_RE.test(line) || HEADING_RE.test(line) || HR_RE.test(line) || BLOCKQUOTE_RE.test(line)) {
    return true;
  }
  if (UNORDERED_ITEM_RE.test(line) || ORDERED_ITEM_RE.test(line)) return true;
  if (index + 1 < lines.length && line.includes('|') && TABLE_SEP_RE.test(lines[index + 1])) return true;
  return false;
}

function parseBlockLines(lines: string[], depth = 0): MarkdownBlock[] {
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i += 1;
      continue;
    }

    // 1. Fenced code block
    const fenceOpen = FENCE_OPEN_RE.exec(line);
    if (fenceOpen) {
      const fenceCode = fenceOpen[1].charCodeAt(0);
      const fenceLen = fenceOpen[1].length;
      const lang = fenceOpen[2] ? fenceOpen[2] : null;
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length) {
        if (isRepeatedFenceChar(lines[i].trim(), fenceCode, fenceLen)) {
          i += 1;
          break;
        }
        codeLines.push(lines[i]);
        i += 1;
      }
      blocks.push({ type: 'code', lang, text: codeLines.join('\n') });
      continue;
    }

    // 2. ATX Heading
    const heading = HEADING_RE.exec(line);
    if (heading) {
      const level = heading[1].length as 1 | 2 | 3 | 4 | 5 | 6;
      blocks.push({ type: 'heading', level, inlines: parseInlines(trimHeadingTitle(heading[2])) });
      i += 1;
      continue;
    }

    // 3. Horizontal rule
    if (HR_RE.test(line)) {
      blocks.push({ type: 'hr' });
      i += 1;
      continue;
    }

    // 4. GFM Table
    if (i + 1 < lines.length && line.includes('|') && TABLE_SEP_RE.test(lines[i + 1])) {
      const headerCells = splitTableRow(line, MAX_MARKDOWN_TABLE_COLS);
      const alignments = headerCells.length >= 2 ? parseTableAlignments(lines[i + 1], headerCells.length) : null;
      if (alignments) {
        const header = headerCells.map((cell) => parseInlines(cell));
        const rows: MarkdownInline[][][] = [];
        i += 2;
        while (i < lines.length && lines[i].trim() && lines[i].includes('|')) {
          if (rows.length < MAX_MARKDOWN_TABLE_ROWS) {
            const rawCells = splitTableRow(lines[i], headerCells.length);
            const normalized: MarkdownInline[][] = [];
            for (let col = 0; col < headerCells.length; col += 1) {
              normalized.push(parseInlines(rawCells[col] ?? ''));
            }
            rows.push(normalized);
          }
          i += 1;
        }
        blocks.push({ type: 'table', alignments, header, rows });
        continue;
      }
    }

    // 5. Blockquote
    if (BLOCKQUOTE_RE.test(line)) {
      const quoteLines: string[] = [];
      while (i < lines.length) {
        const match = BLOCKQUOTE_RE.exec(lines[i]);
        if (!match) break;
        quoteLines.push(match[1]);
        i += 1;
      }
      const nested = depth < MAX_BLOCKQUOTE_DEPTH
        ? parseBlockLines(quoteLines, depth + 1)
        : [{ type: 'paragraph' as const, inlines: parseInlines(quoteLines.join('\n')) }];
      blocks.push({ type: 'blockquote', blocks: nested });
      continue;
    }

    // 6. Unordered / Ordered List (with optional GFM task checkbox)
    const unorderedMatch = UNORDERED_ITEM_RE.exec(line);
    const orderedMatch = unorderedMatch ? null : ORDERED_ITEM_RE.exec(line);
    if (unorderedMatch || orderedMatch) {
      const ordered = Boolean(orderedMatch);
      const start = orderedMatch ? Number.parseInt(orderedMatch[1], 10) || 1 : 1;
      const items: MarkdownListItem[] = [];
      while (i < lines.length) {
        const match = ordered ? ORDERED_ITEM_RE.exec(lines[i]) : UNORDERED_ITEM_RE.exec(lines[i]);
        if (!match) break;
        const body = ordered ? match[2] : match[1];
        const task = !ordered ? TASK_PREFIX_RE.exec(body) : null;
        if (task) {
          items.push({ checked: task[1].toLowerCase() === 'x', inlines: parseInlines(task[2]) });
        } else {
          items.push({ checked: null, inlines: parseInlines(body) });
        }
        i += 1;
      }
      blocks.push({ type: 'list', ordered, start, items });
      continue;
    }

    // 7. Paragraph
    const paraLines: string[] = [line.trimEnd()];
    i += 1;
    while (i < lines.length && !isBlockStarter(lines, i)) {
      paraLines.push(lines[i].trimEnd());
      i += 1;
    }
    blocks.push({ type: 'paragraph', inlines: parseInlines(paraLines.join('\n')) });
  }

  return blocks;
}

export function parseMarkdownBlocks(raw: string): MarkdownBlock[] {
  const capped = raw.length > MAX_SMART_MARKDOWN_CHARS ? raw.slice(0, MAX_SMART_MARKDOWN_CHARS) : raw;
  const rawLines = capped.split(/\r?\n/);
  const lines = rawLines.length > MAX_SMART_MARKDOWN_LINES ? rawLines.slice(0, MAX_SMART_MARKDOWN_LINES) : rawLines;
  return parseBlockLines(lines, 0);
}

function inlinesToPlainText(inlines: MarkdownInline[]): string {
  let out = '';
  for (const node of inlines) {
    if (node.type === 'text' || node.type === 'code') {
      out += node.text;
    } else if (node.type === 'break') {
      out += '\n';
    } else if (node.type === 'image') {
      if (node.alt) out += node.alt;
    } else if (node.type === 'link') {
      const label = inlinesToPlainText(node.children);
      out += label || node.href;
    } else {
      out += inlinesToPlainText(node.children);
    }
  }
  return out;
}

function blocksToPlainParts(blocks: MarkdownBlock[]): string[] {
  const parts: string[] = [];
  for (const block of blocks) {
    if (block.type === 'heading' || block.type === 'paragraph') {
      const text = inlinesToPlainText(block.inlines).trim();
      if (text) parts.push(text);
    } else if (block.type === 'code') {
      parts.push(block.text);
    } else if (block.type === 'blockquote') {
      const nested = blocksToPlainParts(block.blocks).join('\n\n');
      if (nested) parts.push(nested);
    } else if (block.type === 'list') {
      const lines = block.items.map((item, idx) => {
        const body = inlinesToPlainText(item.inlines).trim();
        if (block.ordered) return `${block.start + idx}. ${body}`;
        if (item.checked !== null) return `${item.checked ? '[x]' : '[ ]'} ${body}`;
        return `• ${body}`;
      });
      if (lines.length > 0) parts.push(lines.join('\n'));
    } else if (block.type === 'table') {
      const tableLines: string[] = [
        block.header.map((cell) => inlinesToPlainText(cell).trim()).join('\t'),
        ...block.rows.map((row) => row.map((cell) => inlinesToPlainText(cell).trim()).join('\t')),
      ];
      parts.push(tableLines.join('\n'));
    }
  }
  return parts;
}

export function markdownToPlainText(blocks: MarkdownBlock[]): string {
  return blocksToPlainParts(blocks).join('\n\n');
}
