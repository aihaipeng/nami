import {
  classifyPlainTextKind,
  hasPriorityNonStructuredPrefix,
  hasSingleRootSvgElement,
  parseStructuredJson,
  stripLeadingSvgProlog,
  stripTrailingHtmlComments,
  type LocalPathPlatform,
  type RecognizedText,
  type TextRecognitionResult,
} from './contentRecognition';
import { isLocalFilePathText } from './localPath';
import {
  isResolvedSmartViewEnabled,
  resolveSmartViews,
  SMART_DETAIL_MATCH_ITEMS,
  TEXT_ANALYSIS_SMART_ITEMS,
  type SmartViewsOptions,
} from '../shared/smartViews';
import { parseSmartColor, type SmartColor } from './smartColor';
import {
  computeNextCronRuns,
  describeCron,
  formatCronRunTime,
  formatCronRunTimeWithSeconds,
  parseSmartCron,
  type CronField,
  type SmartCron,
} from './smartCron';
import {
  parseCurlRequest,
  parseSmartCurl,
  type CurlHeader,
  type ParsedCurlRequest,
  type SmartCurl,
} from './smartCurl';
import {
  parseSmartId,
  type SmartId,
} from './smartId';
import {
  markdownToPlainText,
  parseMarkdownBlocks,
  parseSmartMarkdown,
  type MarkdownBlock,
  type MarkdownInline,
  type SmartMarkdown,
} from './smartMarkdown';
import {
  parseSmartNumber,
  type SmartNumber,
} from './smartMath';
import {
  parseSmartIp,
  type SmartIp,
  type SmartIpScope,
} from './smartNetwork';
import {
  formatSmartXml,
  parseSmartXml,
  type SmartXml,
} from './smartXml';
import {
  detectTableHeader,
  parseSmartTable,
  parseTableData,
  type ParsedSmartTable,
  type SmartTable,
  type SmartTableFormat,
} from './smartTable';
import {
  formatUrlQueryParamsJson,
  hasSmartUrlQueryParams,
  parseUrlQueryParams,
  type ParsedUrlQueryParams,
  type UrlQueryParam,
  type UrlQuerySource,
} from './smartUrlQuery';
import {
  isClipboardFtpUrlTrimmed,
  parseClipboardColorTrimmed,
  parseClipboardEmailTrimmed,
  parseClipboardLink,
  parseClipboardLinkTrimmed,
  trimClassifyNoiseBounds,
} from './textClassify';

export {
  computeNextCronRuns,
  describeCron,
  detectTableHeader,
  formatCronRunTime,
  formatCronRunTimeWithSeconds,
  formatSmartXml,
  formatUrlQueryParamsJson,
  hasSmartUrlQueryParams,
  markdownToPlainText,
  parseCurlRequest,
  parseMarkdownBlocks,
  parseSmartCron,
  parseSmartCurl,
  parseSmartId,
  parseSmartIp,
  parseSmartMarkdown,
  parseSmartNumber,
  parseSmartTable,
  parseSmartXml,
  parseTableData,
  parseUrlQueryParams,
};
export type {
  CronField,
  CurlHeader,
  MarkdownBlock,
  MarkdownInline,
  ParsedCurlRequest,
  ParsedSmartTable,
  ParsedUrlQueryParams,
  SmartCron,
  SmartCurl,
  SmartId,
  SmartIp,
  SmartIpScope,
  SmartMarkdown,
  SmartNumber,
  SmartTable,
  SmartTableFormat,
  SmartXml,
  UrlQueryParam,
  UrlQuerySource,
};

export interface SmartJson {
  kind: 'json';
}

export interface SmartTimestamp {
  kind: 'timestamp';
  unit: 'seconds' | 'milliseconds';
  epochMs: number;
  local: string;
  iso: string;
}

export interface SmartDateTime {
  kind: 'datetime';
  epochMs: number;
  unixSeconds: string;
  unixMilliseconds: string;
  local: string;
  iso: string;
  showLocal: boolean;
  showIso: boolean;
}

export interface SmartUrl {
  kind: 'url';
}

export interface SmartJwt {
  kind: 'jwt';
  algorithm: string | null;
  headerPretty: string;
  payloadPretty: string;
  issuedAtMs: number | null;
  notBeforeMs: number | null;
  expiresAtMs: number | null;
}

export type SmartImageExtension = 'svg' | 'png' | 'jpg' | 'gif' | 'webp' | 'avif' | 'bmp' | 'ico';

export interface SmartImageData {
  kind: 'imageData';
  sourceKind: 'svg' | 'data-uri';
  format: string;
  extension: SmartImageExtension;
}

export type SmartDetailMatch =
  | SmartColor
  | SmartJson
  | SmartXml
  | SmartTimestamp
  | SmartDateTime
  | SmartUrl
  | SmartJwt
  | SmartImageData
  | SmartNumber
  | SmartCron
  | SmartId
  | SmartIp
  | SmartCurl
  | SmartTable
  | SmartMarkdown;

export interface DetailTextAnalysis {
  recognized: TextRecognitionResult;
  smart: SmartDetailMatch | null;
}

const MAX_SMART_TEXT_CHARS = 200_000;
const UTF8_STRICT_DECODER = new TextDecoder('utf-8', { fatal: true });
const RELATIVE_TIME_FORMATTERS: Partial<Record<'zh-CN' | 'en', Intl.RelativeTimeFormat>> = {};

function hasLineBreak(text: string): boolean {
  return text.indexOf('\n') !== -1 || text.indexOf('\r') !== -1;
}

function hasAnyWhitespace(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    if (ch <= 32 || ch === 0x00a0) return true;
  }
  return false;
}

const WHITESPACE_RE = /\s/;
const STANDARD_BASE64_RE = /^[A-Za-z0-9+/]+={0,2}$/;

function isBase64UrlSlice(input: string, start: number, end: number): boolean {
  for (let i = start; i < end; i += 1) {
    const ch = input.charCodeAt(i);
    if (
      !(ch >= 65 && ch <= 90)
      && !(ch >= 97 && ch <= 122)
      && !(ch >= 48 && ch <= 57)
      && ch !== 45
      && ch !== 95
    ) {
      return false;
    }
  }
  return true;
}

function getRelativeTimeFormatter(locale: 'zh-CN' | 'en'): Intl.RelativeTimeFormat {
  let formatter = RELATIVE_TIME_FORMATTERS[locale];
  if (!formatter) {
    formatter = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
    RELATIVE_TIME_FORMATTERS[locale] = formatter;
  }
  return formatter;
}
const RFC2822_MONTHS: Record<string, number> = {
  jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6,
  jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12,
};

const MIN_UNIX_SECONDS = 1_420_070_400; // 2015-01-01T00:00:00Z
const MAX_UNIX_SECONDS = 2_051_222_400; // 2035-01-01T00:00:00Z
const MAX_JWT_EXP_SECONDS = 4_102_444_800; // 2100-01-01T00:00:00Z

export { parseSmartColor, type SmartColor };

export function parseSmartJson(trimmed: string): SmartJson | null {
  const parsed = parseStructuredJson(trimmed, MAX_SMART_TEXT_CHARS);
  return parsed === undefined ? null : { kind: 'json' };
}

export function formatSmartJson(raw: string, mode: 'pretty' | 'minified'): string | null {
  if (!raw || raw.length > MAX_SMART_TEXT_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  const parsed = parseStructuredJson(trimmed, MAX_SMART_TEXT_CHARS);
  if (parsed === undefined) return null;
  const formatted = mode === 'pretty' ? JSON.stringify(parsed, null, 2) : JSON.stringify(parsed);
  return formatted === trimmed ? trimmed : formatted;
}

export function formatLocalTimestamp(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatRelativeTime(epochMs: number, locale: 'zh-CN' | 'en', nowMs = Date.now()): string {
  const diffSec = Math.round((epochMs - nowMs) / 1000);
  if (Math.abs(diffSec) < 5) return locale === 'zh-CN' ? '刚刚' : 'just now';
  const rtf = getRelativeTimeFormatter(locale);
  const abs = Math.abs(diffSec);
  if (abs < 60) return rtf.format(diffSec, 'second');
  if (abs < 3600) return rtf.format(Math.round(diffSec / 60), 'minute');
  if (abs < 86_400) return rtf.format(Math.round(diffSec / 3600), 'hour');
  if (abs < 86_400 * 30) return rtf.format(Math.round(diffSec / 86_400), 'day');
  if (abs < 86_400 * 365) return rtf.format(Math.round(diffSec / (86_400 * 30)), 'month');
  return rtf.format(Math.round(diffSec / (86_400 * 365)), 'year');
}

export function parseSmartTimestamp(trimmed: string): SmartTimestamp | null {
  const len = trimmed.length;
  if (len !== 10 && len !== 13) return null;
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 49 && c0 !== 50) return null; // '1' or '2'
  for (let i = 1; i < len; i += 1) {
    const ch = trimmed.charCodeAt(i);
    if (ch < 48 || ch > 57) return null;
  }

  const raw = Number(trimmed);
  if (!Number.isSafeInteger(raw)) return null;
  const seconds = len === 10 ? raw : raw / 1000;
  if (seconds < MIN_UNIX_SECONDS || seconds > MAX_UNIX_SECONDS) return null;

  const unit: SmartTimestamp['unit'] = len === 10 ? 'seconds' : 'milliseconds';
  const epochMs = len === 10 ? raw * 1000 : raw;
  const date = new Date(epochMs);
  if (Number.isNaN(date.getTime())) return null;
  return { kind: 'timestamp', unit, epochMs, local: formatLocalTimestamp(date), iso: date.toISOString() };
}

function isValidCalendarDate(year: number, month: number, day: number): boolean {
  if (year < 1970 || year > 2100 || month < 1 || month > 12 || day < 1) return false;
  const maxDay = new Date(Date.UTC(year, month, 0)).getUTCDate();
  return day <= maxDay;
}

function isValidTime(hour: number, minute: number, second: number): boolean {
  return hour >= 0 && hour <= 23 && minute >= 0 && minute <= 59 && second >= 0 && second <= 59;
}

function parseTimezoneOffsetMs(token: string): number | null {
  const upper = token.toUpperCase();
  if (upper === 'Z' || upper === 'GMT' || upper === 'UTC') return 0;
  const match = /^([+-])(\d{2}):?(\d{2})$/.exec(token);
  if (!match) return null;
  const sign = match[1] === '+' ? 1 : -1;
  const hours = Number(match[2]);
  const minutes = Number(match[3]);
  if (hours > 14 || minutes > 59 || (hours === 14 && minutes > 0)) return null;
  return sign * (hours * 60 + minutes) * 60_000;
}

function buildSmartDateTime(epochMs: number, trimmed: string): SmartDateTime | null {
  if (!Number.isFinite(epochMs)) return null;
  const date = new Date(epochMs);
  if (Number.isNaN(date.getTime())) return null;
  const local = formatLocalTimestamp(date);
  const iso = date.toISOString();
  const isAlreadyIsoUtc = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?Z$/i.test(trimmed);
  return {
    kind: 'datetime',
    epochMs,
    unixSeconds: String(Math.floor(epochMs / 1000)),
    unixMilliseconds: String(epochMs),
    local,
    iso,
    showLocal: local !== trimmed,
    showIso: !isAlreadyIsoUtc && iso !== trimmed,
  };
}

export function parseSmartDateTime(trimmed: string): SmartDateTime | null {
  if (trimmed.length < 10 || trimmed.length > 64 || hasLineBreak(trimmed)) return null;
  const c0 = trimmed.charCodeAt(0);
  const isDigit = c0 >= 48 && c0 <= 57;
  const isAsciiLetter = (c0 >= 65 && c0 <= 90) || (c0 >= 97 && c0 <= 122);
  if (!isDigit && !isAsciiLetter) return null;

  if (isDigit && trimmed.charCodeAt(4) === 45) {
    const isoMatch = /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|[+-]\d{2}:?\d{2})?)?$/i.exec(trimmed);
    if (isoMatch) {
      const year = Number(isoMatch[1]);
      const month = Number(isoMatch[2]);
      const day = Number(isoMatch[3]);
      if (!isValidCalendarDate(year, month, day)) return null;
      const hasTime = isoMatch[4] !== undefined;
      const hour = hasTime ? Number(isoMatch[4]) : 0;
      const minute = hasTime ? Number(isoMatch[5]) : 0;
      const second = isoMatch[6] !== undefined ? Number(isoMatch[6]) : 0;
      const ms = isoMatch[7] !== undefined ? Number(isoMatch[7].slice(0, 3).padEnd(3, '0')) : 0;
      if (!isValidTime(hour, minute, second)) return null;
      if (isoMatch[8]) {
        const offsetMs = parseTimezoneOffsetMs(isoMatch[8]);
        if (offsetMs === null) return null;
        return buildSmartDateTime(Date.UTC(year, month - 1, day, hour, minute, second, ms) - offsetMs, trimmed);
      }
      return buildSmartDateTime(new Date(year, month - 1, day, hour, minute, second, ms).getTime(), trimmed);
    }
  } else if (isDigit && trimmed.charCodeAt(4) === 47) {
    const slashMatch = /^(\d{4})\/(\d{1,2})\/(\d{1,2})[ T](\d{1,2}):(\d{2})(?::(\d{2}))?$/.exec(trimmed);
    if (slashMatch) {
      const year = Number(slashMatch[1]);
      const month = Number(slashMatch[2]);
      const day = Number(slashMatch[3]);
      const hour = Number(slashMatch[4]);
      const minute = Number(slashMatch[5]);
      const second = slashMatch[6] !== undefined ? Number(slashMatch[6]) : 0;
      if (!isValidCalendarDate(year, month, day) || !isValidTime(hour, minute, second)) return null;
      return buildSmartDateTime(new Date(year, month - 1, day, hour, minute, second, 0).getTime(), trimmed);
    }
  }

  if (trimmed.indexOf(':') === -1) return null;
  const rfcMatch = /^(?:(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun),\s*)?(\d{1,2})\s+(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\s+(\d{4})\s+(\d{2}):(\d{2})(?::(\d{2}))?\s+(GMT|UTC|[+-]\d{4})$/i.exec(trimmed);
  if (rfcMatch) {
    const day = Number(rfcMatch[1]);
    const month = RFC2822_MONTHS[rfcMatch[2].toLowerCase()];
    const year = Number(rfcMatch[3]);
    const hour = Number(rfcMatch[4]);
    const minute = Number(rfcMatch[5]);
    const second = rfcMatch[6] !== undefined ? Number(rfcMatch[6]) : 0;
    const offsetMs = parseTimezoneOffsetMs(rfcMatch[7]);
    if (!month || offsetMs === null || !isValidCalendarDate(year, month, day) || !isValidTime(hour, minute, second)) return null;
    return buildSmartDateTime(Date.UTC(year, month - 1, day, hour, minute, second, 0) - offsetMs, trimmed);
  }

  return null;
}

function parseSmartUrlFromUrl(url: URL): SmartUrl | null {
  return hasSmartUrlQueryParams(url) ? { kind: 'url' } : null;
}

export function parseSmartUrl(trimmed: string): SmartUrl | null {
  if (!trimmed.includes('?')) return null;
  const parsed = parseClipboardLinkTrimmed(trimmed);
  if (!parsed || !parsed.httpPreviewable) return null;
  return parseSmartUrlFromUrl(parsed.url);
}

function decodeBase64Bytes(input: string, urlSafe: boolean): Uint8Array | null {
  if (input.length === 0 || input.length % 4 === 1) return null;
  const normalized = urlSafe ? input.replace(/-/g, '+').replace(/_/g, '/') : input;
  const padLen = (4 - (normalized.length % 4)) % 4;
  const padded = padLen ? `${normalized}${'='.repeat(padLen)}` : normalized;
  try {
    const binary = atob(padded);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
    return bytes;
  } catch {
    return null;
  }
}

function decodeUtf8Strict(bytes: Uint8Array): string | null {
  try {
    return UTF8_STRICT_DECODER.decode(bytes);
  } catch {
    return null;
  }
}

function parseJwtClaimEpochMs(value: unknown): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  if (value < 0 || value > MAX_JWT_EXP_SECONDS) return null;
  return Math.round(value * 1000);
}

export function parseSmartJwt(
  trimmed: string,
  { includePretty = true }: { includePretty?: boolean } = {},
): SmartJwt | null {
  const len = trimmed.length;
  if (len < 20 || len > MAX_SMART_TEXT_CHARS || !trimmed.startsWith('eyJ')) return null;
  // First 8 chars must be valid Base64URL (rejects malformed prefixes before scanning for '.').
  if (!isBase64UrlSlice(trimmed, 0, 8)) return null;
  const dot1 = trimmed.indexOf('.', 8);
  if (dot1 === -1) return null;
  const dot2 = trimmed.indexOf('.', dot1 + 1);
  if (dot2 - dot1 - 1 < 8 || trimmed.indexOf('.', dot2 + 1) !== -1) return null;
  if (
    !isBase64UrlSlice(trimmed, 8, dot1)
    || !isBase64UrlSlice(trimmed, dot1 + 1, dot2)
    || !isBase64UrlSlice(trimmed, dot2 + 1, len)
  ) {
    return null;
  }
  const headerBytes = decodeBase64Bytes(trimmed.slice(0, dot1), true);
  const payloadBytes = decodeBase64Bytes(trimmed.slice(dot1 + 1, dot2), true);
  if (!headerBytes || !payloadBytes) return null;
  const headerText = decodeUtf8Strict(headerBytes);
  const payloadText = decodeUtf8Strict(payloadBytes);
  if (!headerText || !payloadText) return null;
  try {
    const header: unknown = JSON.parse(headerText);
    const payload: unknown = JSON.parse(payloadText);
    if (typeof header !== 'object' || header === null || Array.isArray(header)) return null;
    if (typeof payload !== 'object' || payload === null || Array.isArray(payload)) return null;
    const headerRecord = header as Record<string, unknown>;
    const payloadRecord = payload as Record<string, unknown>;
    if (typeof headerRecord.alg !== 'string' && typeof headerRecord.typ !== 'string') return null;
    return {
      kind: 'jwt',
      algorithm: typeof headerRecord.alg === 'string' ? headerRecord.alg : null,
      headerPretty: includePretty ? JSON.stringify(headerRecord, null, 2) : '',
      payloadPretty: includePretty ? JSON.stringify(payloadRecord, null, 2) : '',
      issuedAtMs: parseJwtClaimEpochMs(payloadRecord.iat),
      notBeforeMs: parseJwtClaimEpochMs(payloadRecord.nbf),
      expiresAtMs: parseJwtClaimEpochMs(payloadRecord.exp),
    };
  } catch {
    return null;
  }
}

const IMAGE_DATA_URI_HEADER_RE = /^data:image\/(png|jpe?g|gif|webp|svg\+xml|avif|bmp|x-icon|vnd\.microsoft\.icon|ico)((?:;[a-z0-9.+-]+=[a-z0-9.+-]+)*)(;base64)?$/i;

const IMAGE_FORMATS: Record<string, { label: string; extension: SmartImageExtension }> = {
  png: { label: 'PNG', extension: 'png' },
  jpg: { label: 'JPEG', extension: 'jpg' },
  jpeg: { label: 'JPEG', extension: 'jpg' },
  gif: { label: 'GIF', extension: 'gif' },
  webp: { label: 'WebP', extension: 'webp' },
  'svg+xml': { label: 'SVG', extension: 'svg' },
  avif: { label: 'AVIF', extension: 'avif' },
  bmp: { label: 'BMP', extension: 'bmp' },
  'x-icon': { label: 'ICO', extension: 'ico' },
  'vnd.microsoft.icon': { label: 'ICO', extension: 'ico' },
  ico: { label: 'ICO', extension: 'ico' },
};

function validateStandardBase64(input: string): { clean: string; hasWhitespace: boolean } | null {
  const hasWhitespace = WHITESPACE_RE.test(input);
  const clean = hasWhitespace ? input.replace(/\s+/g, '') : input;
  if (clean.length < 8 || clean.length % 4 === 1 || !STANDARD_BASE64_RE.test(clean)) return null;
  return { clean, hasWhitespace };
}

function parseInlineSvgEnvelope(raw: string): { svg: string; openEnd: number } | null {
  const svg = stripTrailingHtmlComments(stripLeadingSvgProlog(raw));
  if (svg.length < 11 || !/^<svg(?=[\s>])/i.test(svg) || svg.slice(-6).toLowerCase() !== '</svg>') {
    return null;
  }
  const openEnd = svg.indexOf('>');
  if (openEnd === -1 || !hasSingleRootSvgElement(svg)) return null;
  return { svg, openEnd };
}

function normalizeSvgMarkup(svg: string, openEnd: number): string {
  const openTag = svg.slice(0, openEnd + 1);
  return /\bxmlns\s*=/i.test(openTag)
    ? svg
    : `${svg.slice(0, 4)} xmlns="http://www.w3.org/2000/svg"${svg.slice(4)}`;
}

type ParsedImageData =
  | {
    kind: 'base64';
    header: string;
    subtype: string;
    params: string;
    format: string;
    extension: SmartImageExtension;
    clean: string;
    hasWhitespace: boolean;
  }
  | { kind: 'data-svg'; svg: string; openEnd: number }
  | { kind: 'inline-svg'; svg: string; openEnd: number };

function parseImageDataDescriptor(trimmed: string): ParsedImageData | null {
  if (trimmed.length < 15) return null;
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 60 && c0 !== 100 && c0 !== 68) return null; // '<', 'd', 'D'

  if (c0 === 100 || c0 === 68) {
    const commaIdx = trimmed.indexOf(',');
    if (commaIdx < 11 || commaIdx > 160 || commaIdx + 1 >= trimmed.length) return null;
    const header = trimmed.slice(0, commaIdx);
    const match = IMAGE_DATA_URI_HEADER_RE.exec(header);
    if (!match) return null;
    const subtype = match[1].toLowerCase();
    const spec = IMAGE_FORMATS[subtype];
    if (!spec) return null;
    const payload = trimmed.slice(commaIdx + 1);

    if (match[3]) {
      const validated = validateStandardBase64(payload);
      if (!validated) return null;
      return {
        kind: 'base64',
        header,
        subtype,
        params: match[2] ?? '',
        format: spec.label,
        extension: spec.extension,
        clean: validated.clean,
        hasWhitespace: validated.hasWhitespace,
      };
    }

    if (subtype !== 'svg+xml') return null;
    let decoded = payload;
    try {
      decoded = decodeURIComponent(payload);
    } catch {
      // Allow unencoded inline SVG inside data:image/svg+xml,...
    }
    const envelope = parseInlineSvgEnvelope(decoded);
    return envelope ? { kind: 'data-svg', ...envelope } : null;
  }

  const envelope = parseInlineSvgEnvelope(trimmed);
  return envelope ? { kind: 'inline-svg', ...envelope } : null;
}

export function parseSmartImageData(trimmed: string): SmartImageData | null {
  if (trimmed.length > MAX_SMART_TEXT_CHARS) return null;
  const parsed = parseImageDataDescriptor(trimmed);
  if (!parsed) return null;

  if (parsed.kind === 'base64') {
    return {
      kind: 'imageData',
      sourceKind: 'data-uri',
      format: parsed.format,
      extension: parsed.extension,
    };
  }

  return {
    kind: 'imageData',
    sourceKind: parsed.kind === 'data-svg' ? 'data-uri' : 'svg',
    format: 'SVG',
    extension: 'svg',
  };
}

/**
 * Lazily builds the canonical `data:image/*` URI only when the user opens the
 * on-demand preview, avoiding eager SVG `encodeURIComponent` and duplicate string
 * retention during normal plain-text browsing.
 */
export function buildSmartImageDataSrc(raw: string): string | null {
  if (!raw || raw.length > MAX_SMART_TEXT_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  const parsed = parseImageDataDescriptor(trimmed);
  if (!parsed) return null;

  if (parsed.kind === 'base64') {
    const canonicalHeader = `data:image/${parsed.subtype}${parsed.params};base64`;
    return !parsed.hasWhitespace && parsed.header === canonicalHeader
      ? trimmed
      : `${canonicalHeader},${parsed.clean}`;
  }

  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(normalizeSvgMarkup(parsed.svg, parsed.openEnd))}`;
}

function analyzeNonStructuredSmartDetail(
  trimmed: string,
  raw: string,
  includeJwtPretty = true,
  platform?: LocalPathPlatform,
): SmartDetailMatch | null {
  const primary = parseSmartTimestamp(trimmed)
    ?? parseSmartDateTime(trimmed)
    ?? parseSmartJwt(trimmed, { includePretty: includeJwtPretty })
    ?? parseSmartImageData(trimmed)
    ?? parseSmartXml(trimmed)
    ?? parseSmartCron(trimmed)
    ?? parseSmartNumber(trimmed)
    ?? parseSmartIp(trimmed)
    ?? parseSmartId(trimmed)
    ?? parseSmartCurl(trimmed);
  if (primary) return primary;

  if (!hasPriorityNonStructuredPrefix(trimmed, platform)) {
    return parseSmartTable(raw) ?? parseSmartMarkdown(trimmed);
  }

  return null;
}

export function isSmartDetailMatchEnabled(match: SmartDetailMatch, smartViews: SmartViewsOptions): boolean {
  return isResolvedSmartViewEnabled(smartViews, SMART_DETAIL_MATCH_ITEMS[match.kind]);
}

function hasAnyTextSmartViewEnabled(smartViews: SmartViewsOptions): boolean {
  return TEXT_ANALYSIS_SMART_ITEMS.some((item) => isResolvedSmartViewEnabled(smartViews, item));
}

function resolveFallbackMatch(
  trimmed: string,
  smart: SmartDetailMatch | null,
  platform?: LocalPathPlatform,
): RecognizedText {
  if (smart?.kind === 'timestamp' || smart?.kind === 'datetime' || smart?.kind === 'cron') {
    return { kind: 'time' };
  }
  if (smart?.kind === 'jwt') {
    return { kind: 'token' };
  }
  if (smart?.kind === 'xml') {
    return { kind: 'code' };
  }
  if (
    smart?.kind === 'imageData'
    || smart?.kind === 'number'
    || smart?.kind === 'id'
    || smart?.kind === 'ip'
    || smart?.kind === 'curl'
    || smart?.kind === 'table'
    || smart?.kind === 'markdown'
  ) {
    return { kind: smart.kind };
  }
  return { kind: classifyPlainTextKind(trimmed, false, { skipJson: true, skipStructured: true, platform }) };
}

/**
 * Unified single-pass detail analyzer combining L1 text recognition and L2 smart
 * detail parsing. Guarantees exact 1:1 consistency between JSON recognition and
 * auto-formatted JSON display while eliminating duplicate trims, URL parses, and
 * JSON.parse passes.
 */
export function analyzeDetailText(
  raw: string,
  smartViews?: Partial<SmartViewsOptions> | null,
  platform?: LocalPathPlatform,
): DetailTextAnalysis {
  const { leading, trimmed, trailing } = trimClassifyNoiseBounds(raw);
  const makeResult = (match: RecognizedText, smart: SmartDetailMatch | null = null): DetailTextAnalysis => ({
    recognized: { leading, trimmed, trailing, match },
    smart,
  });
  if (!trimmed) return makeResult({ kind: 'plain' });

  const resolved = smartViews ? resolveSmartViews(smartViews) : null;

  if (trimmed.length <= 4096 && !hasAnyWhitespace(trimmed)) {
    const link = parseClipboardLinkTrimmed(trimmed);
    if (link) {
      const smart = (!resolved || isResolvedSmartViewEnabled(resolved, 'urlParams'))
        && raw.length <= MAX_SMART_TEXT_CHARS
        && link.httpPreviewable
        && trimmed.includes('?')
        ? parseSmartUrlFromUrl(link.url)
        : null;
      return makeResult({
        kind: 'link',
        prefix: link.prefix,
        host: link.host,
        rest: link.rest,
        canonicalHost: link.canonicalHost,
        httpPreviewable: link.httpPreviewable,
      }, smart);
    }
    const email = parseClipboardEmailTrimmed(trimmed);
    if (email) {
      return makeResult({
        kind: 'email',
        prefix: email.prefix,
        local: email.local,
        domain: email.domain,
      });
    }
    if (isClipboardFtpUrlTrimmed(trimmed)) {
      return makeResult({ kind: 'ftp' });
    }
  }

  const color = parseClipboardColorTrimmed(trimmed);
  if (color) {
    const smart = (!resolved || isResolvedSmartViewEnabled(resolved, 'color')) && raw.length <= MAX_SMART_TEXT_CHARS
      ? parseSmartColor(trimmed)
      : null;
    return makeResult(color, smart);
  }

  if (isLocalFilePathText(trimmed, { platform })) {
    return makeResult({ kind: 'filePath' }, null);
  }

  if (raw.length > MAX_SMART_TEXT_CHARS) {
    return makeResult({ kind: classifyPlainTextKind(trimmed, false, { skipJson: true, platform }) });
  }

  if (resolved && !hasAnyTextSmartViewEnabled(resolved)) {
    return makeResult({ kind: classifyPlainTextKind(trimmed, false, { rawTableInput: raw, platform }) }, null);
  }

  const json = parseSmartJson(trimmed);
  if (json) {
    return makeResult({ kind: 'json' }, !resolved || isResolvedSmartViewEnabled(resolved, 'json') ? json : null);
  }

  const includeJwtPretty = !resolved || isResolvedSmartViewEnabled(resolved, 'jwt');
  const rawSmart = analyzeNonStructuredSmartDetail(trimmed, raw, includeJwtPretty, platform);
  const match = resolveFallbackMatch(trimmed, rawSmart, platform);
  const smart = rawSmart && (!resolved || isSmartDetailMatchEnabled(rawSmart, resolved)) ? rawSmart : null;
  return makeResult(match, smart);
}

export function analyzeSmartDetail(raw: string, platform?: LocalPathPlatform): SmartDetailMatch | null {
  if (!raw || raw.length > MAX_SMART_TEXT_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return null;
  if (trimmed.length <= 4096 && !hasAnyWhitespace(trimmed)) {
    const link = parseClipboardLinkTrimmed(trimmed);
    if (link) {
      return link.httpPreviewable && trimmed.includes('?')
        ? parseSmartUrlFromUrl(link.url)
        : null;
    }
    if (parseClipboardEmailTrimmed(trimmed)) return null;
    if (isClipboardFtpUrlTrimmed(trimmed)) return null;
  }
  const color = parseSmartColor(trimmed);
  if (color) return color;
  if (isLocalFilePathText(trimmed, { platform })) return null;
  return parseSmartJson(trimmed) ?? analyzeNonStructuredSmartDetail(trimmed, raw, true, platform);
}

export function isOpenableQrLink(raw: string): boolean {
  const parsed = parseClipboardLink(raw);
  return Boolean(parsed?.httpPreviewable);
}
