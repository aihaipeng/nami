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

const STRONG_SIGNAL_RE = /\*\*(?!\s)[^*\r\n]+?(?<!\s)\*\*|~~(?!\s)[^~\r\n]+?(?<!\s)~~/;
const LINK_SIGNAL_RE = /!?\[[^\[\]\r\n]+\]\((?:https?:\/\/|mailto:|\/|#)[^)\s\r\n]+\)/i;
const INLINE_CODE_SIGNAL_RE = /`[^`\r\n]+`/;
const CODE_LINE_RE = /^(?:import\s+|export\s+|from\s+\S+\s+import\s+|def\s+\w+\s*\(|class\s+\w+|function\s+\w+|(?:const|let|var)\s+\w+\s*=|pub\s+(?:fn|struct|enum|mod)\s+|fn\s+\w+\s*\(|package\s+\w+|#include\b)/;

function isSqlSelectFromLine(stripped: string): boolean {
  if (!stripped.startsWith('SELECT') || stripped.length < 13) return false;
  let i = 6;
  while (i < stripped.length) {
    const code = stripped.charCodeAt(i);
    if (code !== 32 && (code < 9 || code > 13)) break;
    i += 1;
  }
  if (i === 6 || i >= stripped.length) return false;
  let searchFrom = i + 1;
  while (searchFrom < stripped.length) {
    const idx = stripped.indexOf('FROM', searchFrom);
    if (idx === -1) return false;
    const prev = stripped.charCodeAt(idx - 1);
    const prevIsWs = prev === 32 || (prev >= 9 && prev <= 13);
    const next = idx + 4 < stripped.length ? stripped.charCodeAt(idx + 4) : 32;
    const nextIsBoundary = !(
      (next >= 48 && next <= 57)
      || (next >= 65 && next <= 90)
      || (next >= 97 && next <= 122)
      || next === 95
    );
    if (prevIsWs && nextIsBoundary) return true;
    searchFrom = idx + 4;
  }
  return false;
}

function hasMarkdownHintChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    if (
      ch === 35 // '#'
      || ch === 96 // '`'
      || ch === 42 // '*'
      || ch === 126 // '~'
      || ch === 124 // '|'
      || ch === 62 // '>'
      || ch === 91 // '['
      || ch === 45 // '-'
      || ch === 43 // '+'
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

function exceedsMarkdownLineLimit(text: string, maxLines: number): boolean {
  let lineCount = 1;
  let nlIdx = text.indexOf('\n');
  while (nlIdx !== -1) {
    lineCount += 1;
    if (lineCount > maxLines) return true;
    nlIdx = text.indexOf('\n', nlIdx + 1);
  }
  return false;
}

export function parseSmartMarkdown(trimmed: string): SmartMarkdown | null {
  if (trimmed.length < 8 || trimmed.length > MAX_SMART_MARKDOWN_CHARS || !hasMarkdownHintChar(trimmed)) {
    return null;
  }
  if (trimmed.startsWith('#!')) return null;
  if (exceedsMarkdownLineLimit(trimmed, MAX_SMART_MARKDOWN_LINES)) return null;

  const lines = trimmed.split(/\r?\n/);
  let inFenceCode = 0;
  let inFenceLen = 0;
  let hasHeading = false;
  let hasEmphasis = false;
  let hasLink = false;
  let hasBlockquote = false;
  let hasInlineCode = false;
  let hasHr = false;
  let listItemCount = 0;
  let hasTaskItem = false;
  let nonEmptyLines = 0;
  let codeLikeLines = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (inFenceCode !== 0) {
      if (isRepeatedFenceChar(line.trim(), inFenceCode, inFenceLen)) {
        return { kind: 'markdown' };
      }
      continue;
    }

    const fenceOpen = FENCE_OPEN_RE.exec(line);
    if (fenceOpen) {
      inFenceCode = fenceOpen[1].charCodeAt(0);
      inFenceLen = fenceOpen[1].length;
      continue;
    }

    const stripped = line.trim();
    if (!stripped) continue;
    nonEmptyLines += 1;

    if (
      !hasLink
      && !hasEmphasis
      && (CODE_LINE_RE.test(stripped) || isSqlSelectFromLine(stripped) || stripped.endsWith(';') || stripped.endsWith('{') || stripped === '}')
    ) {
      codeLikeLines += 1;
    }

    if (i + 1 < lines.length && line.includes('|') && TABLE_SEP_RE.test(lines[i + 1])) {
      if (splitTableRow(line).length >= 2) return { kind: 'markdown' };
    }
    if (!hasHeading && HEADING_RE.test(line)) hasHeading = true;
    if (!hasHr && HR_RE.test(line)) hasHr = true;
    if (!hasBlockquote && BLOCKQUOTE_RE.test(line) && stripped.length > 1) hasBlockquote = true;
    if (!hasEmphasis && STRONG_SIGNAL_RE.test(line)) hasEmphasis = true;
    if (!hasLink && line.includes('](') && LINK_SIGNAL_RE.test(line)) hasLink = true;
    if (!hasInlineCode && INLINE_CODE_SIGNAL_RE.test(line)) hasInlineCode = true;

    if (listItemCount < 2 && !hasTaskItem) {
      const unordered = UNORDERED_ITEM_RE.exec(line);
      if (unordered) {
        listItemCount += 1;
        if (TASK_PREFIX_RE.test(unordered[1])) hasTaskItem = true;
      } else if (ORDERED_ITEM_RE.test(line)) {
        listItemCount += 1;
      }
    }

    if (hasLink || hasEmphasis) {
      let signals = 0;
      if (hasHeading) signals += 1;
      if (hasEmphasis) signals += 1;
      if (hasLink) signals += 1;
      if (hasBlockquote) signals += 1;
      if (hasInlineCode) signals += 1;
      if (hasHr) signals += 1;
      if (listItemCount >= 2 || hasTaskItem) signals += 1;
      if (signals >= 2) return { kind: 'markdown' };
    }
  }

  // Exclude code/config snippets (e.g. Python/Shell/JS files with `# comments`) when no strong Markdown prose exists.
  if (!hasLink && !hasEmphasis && nonEmptyLines >= 2 && codeLikeLines / nonEmptyLines >= 0.4) {
    return null;
  }

  let signals = 0;
  if (hasHeading) signals += 1;
  if (hasEmphasis) signals += 1;
  if (hasLink) signals += 1;
  if (hasBlockquote) signals += 1;
  if (hasInlineCode) signals += 1;
  if (hasHr) signals += 1;
  if (listItemCount >= 2 || hasTaskItem) signals += 1;

  return signals >= 2 ? { kind: 'markdown' } : null;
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
