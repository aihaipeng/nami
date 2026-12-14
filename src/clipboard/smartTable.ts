export type SmartTableFormat = 'tsv' | 'csv';

export type SmartTable = {
  kind: 'table';
  format: SmartTableFormat;
  rowCount: number;
  colCount: number;
};

export type ParsedSmartTable = {
  format: SmartTableFormat;
  hasHeader: boolean;
  rows: string[][];
};

export const MAX_SMART_TABLE_CHARS = 65_536;
export const MAX_SMART_TABLE_ROWS = 200;
export const MAX_SMART_TABLE_COLS = 30;

const CODE_LINE_PREFIX_RE = /^(?:\/\/|\/\*|#include\b|#define\b|import\s|export\s|const\s|let\s|var\s|function\s|def\s|class\s|return\s|SELECT\s|INSERT\s|UPDATE\s|DELETE\s|CREATE\s)/i;
const CODE_TAIL_RE = /[;{}]$/;
const SENTENCE_END_RE = /[.?!。？！]$/;
const DATA_VALUE_CELL_RE = /^(?:[+-]?(?:[$€£¥]?\d[\d,]*(?:\.\d+)?%?)|true|false|null|yes|no|\d{4}[-/]\d{1,2}[-/]\d{1,2}(?:[ T]\d{1,2}:\d{2}(?::\d{2})?)?|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|https?:\/\/\S+|[^\s@]+@(?:[^\s@.]+\.)+[^\s@.]+)$/i;

function isDataValueCell(cell: string): boolean {
  return cell.length <= 256 && DATA_VALUE_CELL_RE.test(cell);
}

function stripEdgeNewlines(raw: string): string {
  let start = 0;
  let end = raw.length;
  if (end > 0 && raw.charCodeAt(0) === 0xfeff) start = 1;
  while (start < end && (raw.charCodeAt(start) === 10 || raw.charCodeAt(start) === 13)) start += 1;
  while (end > start && (raw.charCodeAt(end - 1) === 10 || raw.charCodeAt(end - 1) === 13)) end -= 1;
  return start === 0 && end === raw.length ? raw : raw.slice(start, end);
}

type DelimitedParseResult = {
  rows: string[][];
  unquotedSpacedAfterComma: number;
  totalFollowingCells: number;
};

function parseDelimited(text: string, delimiter: '\t' | ','): DelimitedParseResult | null {
  const rows: string[][] = [];
  let row: string[] = [];
  let i = 0;
  const len = text.length;
  let unquotedSpacedAfterComma = 0;
  let totalFollowingCells = 0;

  while (i <= len) {
    let cell = '';
    const isFollowing = row.length > 0;
    if (i < len && text[i] === '"') {
      i += 1;
      let closed = false;
      while (i < len) {
        const ch = text[i];
        if (ch === '"') {
          if (i + 1 < len && text[i + 1] === '"') {
            cell += '"';
            i += 2;
            continue;
          }
          i += 1;
          closed = true;
          break;
        }
        cell += ch;
        i += 1;
      }
      if (!closed) return null;
      // After a closing quote, RFC 4180 only permits delimiter, line break, or EOF.
      if (i < len && text[i] !== delimiter && text[i] !== '\n' && text[i] !== '\r') {
        return null;
      }
      if (isFollowing) totalFollowingCells += 1;
    } else {
      const start = i;
      while (i < len && text[i] !== delimiter && text[i] !== '\n' && text[i] !== '\r') {
        i += 1;
      }
      cell = text.slice(start, i);
      if (isFollowing) {
        totalFollowingCells += 1;
        if (delimiter === ',' && cell.length > 0 && cell[0] === ' ') {
          unquotedSpacedAfterComma += 1;
        }
      }
      if (delimiter === ',') {
        cell = cell.trim();
      }
    }

    row.push(cell);
    if (row.length > MAX_SMART_TABLE_COLS) return null;

    if (i < len && text[i] === delimiter) {
      i += 1;
      continue;
    }

    if (i < len && text[i] === '\r') {
      i += 1;
      if (i < len && text[i] === '\n') i += 1;
    } else if (i < len && text[i] === '\n') {
      i += 1;
    }

    const isBlankLine = row.length === 1 && row[0].trim() === '';
    if (!isBlankLine) {
      rows.push(row);
      if (rows.length > MAX_SMART_TABLE_ROWS) return null;
    }
    row = [];

    if (i >= len) break;
  }

  return { rows, unquotedSpacedAfterComma, totalFollowingCells };
}

function hasConsistentColumns(rows: string[][]): number {
  if (rows.length === 0) return 0;
  const cols = rows[0].length;
  if (cols < 2 || cols > MAX_SMART_TABLE_COLS) return 0;
  for (let r = 1; r < rows.length; r += 1) {
    if (rows[r].length !== cols) return 0;
  }
  return cols;
}

function looksLikeCodeRows(rows: string[][]): boolean {
  let codeLike = 0;
  for (const row of rows) {
    const first = row[0].trim();
    const last = row[row.length - 1].trim();
    if (CODE_LINE_PREFIX_RE.test(first) || CODE_TAIL_RE.test(last)) {
      codeLike += 1;
    }
  }
  return codeLike > 0 && codeLike * 2 >= rows.length;
}

function validateTsv(text: string): string[][] | null {
  if (!text.includes('\t')) return null;
  const parsed = parseDelimited(text, '\t');
  if (!parsed) return null;
  const { rows } = parsed;
  const cols = hasConsistentColumns(rows);
  if (cols === 0) return null;

  let nonEmptyCells = 0;
  let hasNonEmptyFirstCol = false;
  for (const row of rows) {
    if (row[0].trim().length > 0) hasNonEmptyFirstCol = true;
    for (const cell of row) {
      if (cell.trim().length > 0) nonEmptyCells += 1;
    }
  }
  if (!hasNonEmptyFirstCol || nonEmptyCells < 2) return null;

  if (rows.length === 1) {
    // Single-row TSV (e.g. copying one full Excel row for cell-by-cell form filling):
    // require >= 3 columns and reject indented / code-like single lines.
    if (cols < 3) return null;
    if (rows[0][0].trim().length === 0) return null;
    if (looksLikeCodeRows(rows)) return null;
    return rows;
  }

  if (looksLikeCodeRows(rows)) return null;
  return rows;
}

function validateCsv(text: string): string[][] | null {
  if (!text.includes(',')) return null;
  const trimmed = text.trim();
  if (
    (trimmed.startsWith('{') && trimmed.endsWith('}'))
    || (trimmed.startsWith('[') && trimmed.endsWith(']'))
  ) {
    return null;
  }

  const parsed = parseDelimited(text, ',');
  if (!parsed) return null;
  const { rows, unquotedSpacedAfterComma, totalFollowingCells } = parsed;
  const cols = hasConsistentColumns(rows);
  if (cols === 0) return null;

  // Strict dimension gate: prevents single-line lists and 2-line 2-column prose collisions.
  const meetsDimensions = (rows.length >= 2 && cols >= 3) || (rows.length >= 3 && cols >= 2);
  if (!meetsDimensions) return null;

  let nonEmptyCells = 0;
  let sentenceEndedRows = 0;
  let dataValueCells = 0;
  let totalTrimmedLength = 0;
  const totalCells = rows.length * cols;

  for (const row of rows) {
    let rowTrimmedLast = '';
    for (const cell of row) {
      const value = cell.trim();
      if (value.length > 0) {
        nonEmptyCells += 1;
        totalTrimmedLength += value.length;
        rowTrimmedLast = value;
        if (isDataValueCell(value)) dataValueCells += 1;
      }
    }
    if (rowTrimmedLast && SENTENCE_END_RE.test(rowTrimmedLast)) {
      sentenceEndedRows += 1;
    }
  }

  if (nonEmptyCells * 2 < totalCells) return null;
  if (looksLikeCodeRows(rows)) return null;

  // Reject natural-language prose lines separated by ", " with sentence punctuation and no data values.
  const mostlySpacedCommas = totalFollowingCells > 0 && unquotedSpacedAfterComma === totalFollowingCells;
  const avgCellLen = nonEmptyCells > 0 ? totalTrimmedLength / nonEmptyCells : 0;
  if (sentenceEndedRows * 2 >= rows.length && dataValueCells === 0 && (mostlySpacedCommas || avgCellLen > 20)) {
    return null;
  }

  return rows;
}

export function detectTableHeader(rows: string[][]): boolean {
  if (rows.length < 2) return false;
  const first = rows[0];
  const seen = new Set<string>();
  let firstTotalLen = 0;

  for (const rawCell of first) {
    const cell = rawCell.trim();
    if (!cell || cell.length > 48 || cell.includes('\n') || cell.includes('\r')) return false;
    if (isDataValueCell(cell) || SENTENCE_END_RE.test(cell)) return false;
    const key = cell.toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    firstTotalLen += cell.length;
  }

  let bodyHasDataValue = false;
  let bodyTotalLen = 0;
  let bodyNonEmpty = 0;
  for (let r = 1; r < rows.length; r += 1) {
    for (const rawCell of rows[r]) {
      const cell = rawCell.trim();
      if (!cell) continue;
      bodyNonEmpty += 1;
      bodyTotalLen += cell.length;
      if (isDataValueCell(cell)) bodyHasDataValue = true;
    }
  }

  if (bodyHasDataValue) return true;
  const firstAvgLen = firstTotalLen / first.length;
  const bodyAvgLen = bodyNonEmpty > 0 ? bodyTotalLen / bodyNonEmpty : 0;
  return firstAvgLen <= 24 && (bodyAvgLen === 0 || firstAvgLen <= bodyAvgLen * 1.5);
}

export function parseSmartTable(raw: string): SmartTable | null {
  if (!raw || raw.length > MAX_SMART_TABLE_CHARS) return null;
  const text = stripEdgeNewlines(raw);
  if (!text || text.length < 3) return null;

  const tsvRows = validateTsv(text);
  if (tsvRows) {
    return { kind: 'table', format: 'tsv', rowCount: tsvRows.length, colCount: tsvRows[0].length };
  }

  const csvRows = validateCsv(text);
  if (csvRows) {
    return { kind: 'table', format: 'csv', rowCount: csvRows.length, colCount: csvRows[0].length };
  }

  return null;
}

export function parseTableData(raw: string, format: SmartTableFormat): ParsedSmartTable | null {
  if (!raw || raw.length > MAX_SMART_TABLE_CHARS) return null;
  const text = stripEdgeNewlines(raw);
  if (!text) return null;
  const rows = format === 'tsv' ? validateTsv(text) : validateCsv(text);
  if (!rows) return null;
  return {
    format,
    hasHeader: detectTableHeader(rows),
    rows,
  };
}
