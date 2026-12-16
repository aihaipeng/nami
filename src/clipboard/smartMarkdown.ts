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

const FENCE_OPEN_RE = /^[ \t]{0,3}(`{3,}|~{3,})[ \t]*([^\s`~]*)[ \t]*$/;
const HEADING_RE = /^[ \t]{0,3}(#{1,6})[ \t]+(.+?)[ \t]*#*[ \t]*$/;
const HR_RE = /^[ \t]{0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$/;
const TABLE_SEP_RE = /^[ \t]*\|?[ \t]*:?-{3,}:?[ \t]*(?:\|[ \t]*:?-{3,}:?[ \t]*)+\|?[ \t]*$/;
const UNORDERED_ITEM_RE = /^[ \t]{0,3}[-*+][ \t]+(.*)$/;
const ORDERED_ITEM_RE = /^[ \t]{0,3}(\d{1,6})\.[ \t]+(.*)$/;
const TASK_PREFIX_RE = /^\[([ xX])\][ \t]+(.*)$/;
const BLOCKQUOTE_RE = /^[ \t]{0,3}>[ \t]?(.*)$/;

const LINK_SIGNAL_RE = /!?\[[^\[\]\r\n]+\]\((?:https?:\/\/|mailto:)[^)\s\r\n]+\)/i;

function hasMarkdownHintChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    if (
      ch === 96 // '`'
      || ch === 126 // '~'
      || ch === 124 // '|'
      || ch === 91 // '['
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

/**
 * Zero-heuristic Markdown detector (single-pass cursor scan, no array allocation).
 * Matches only unambiguous Markdown anchors:
 * 1. Paired fenced code block (```...``` or ~~~...~~~)
 * 2. GFM table header + separator row (|---|---|)
 * 3. Standard Markdown link/image [label](https://... | http://... | mailto:...)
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
        return { kind: 'markdown' };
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
      if (splitTableRow(prevLine).length >= 2) return { kind: 'markdown' };
    }

    if (line.includes('](') && LINK_SIGNAL_RE.test(line)) {
      return { kind: 'markdown' };
    }

    prevLine = line;
    hasPrevLine = true;
    if (nl === len) break;
  }

  return null;
}

function findClosingDelimiter(text: string, from: number, delimiter: string): number {
  let idx = text.indexOf(delimiter, from);
  while (idx !== -1) {
    if (idx > from && text.charCodeAt(idx - 1) !== 92) { // not escaped
      const before = text.charCodeAt(idx - 1);
      if (before !== 32 && before !== 9) return idx;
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

    // Emphasis (*...*) — deliberately avoids `_` to prevent breaking snake_case identifiers.
    if (depth < MAX_INLINE_DEPTH && ch === '*' && input[i + 1] !== '*' && !noCloseDelims.has('*') && i + 1 < len && input[i + 1] !== ' ' && input[i + 1] !== '\t') {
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
      blocks.push({ type: 'heading', level, inlines: parseInlines(heading[2]) });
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
