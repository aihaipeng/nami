import {
  classifyPlainTextKind,
  decodeSmartBase64Text,
  hasPriorityNonStructuredPrefix,
  parseStructuredJson,
  type RecognizedText,
  type TextRecognitionResult,
} from './contentRecognition';
import {
  isSmartViewEnabled,
  resolveSmartViews,
  type SmartViewsItemKey,
  type SmartViewsOptions,
} from '../shared/smartViews';
import {
  computeNextCronRuns,
  describeCron,
  formatCronRunTime,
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
  parseSmartMath,
  parseSmartNumber,
  type SmartMath,
  type SmartNumber,
} from './smartMath';
import {
  parseSmartIp,
  type SmartIp,
  type SmartIpScope,
} from './smartNetwork';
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
  parseSmartMath,
  parseSmartNumber,
  parseSmartTable,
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
  SmartMath,
  SmartNumber,
  SmartTable,
  SmartTableFormat,
  UrlQueryParam,
  UrlQuerySource,
};

export interface SmartColor {
  kind: 'color';
  cssColor: string;
  hasAlpha: boolean;
  hex: string;
  rgb: string;
  hsl: string;
}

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
  cleanUrl: string | null;
  removedTrackingCount: number;
  hasQueryParams: boolean;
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

export type SmartDecodedEncoding = 'escape' | 'base64' | 'url' | 'html';

export interface SmartDecoded {
  kind: 'decoded';
  encoding: SmartDecodedEncoding;
}

export interface ResolvedSmartDecoded {
  encoding: SmartDecodedEncoding;
  text: string;
  jsonPretty: string | null;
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
  | SmartTimestamp
  | SmartDateTime
  | SmartUrl
  | SmartJwt
  | SmartImageData
  | SmartNumber
  | SmartMath
  | SmartCron
  | SmartId
  | SmartIp
  | SmartCurl
  | SmartTable
  | SmartMarkdown
  | SmartDecoded;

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

function isHexCharCode(code: number): boolean {
  return (code >= 48 && code <= 57) || (code >= 65 && code <= 70) || (code >= 97 && code <= 102);
}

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
const NUMBER_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)$/;
const PERCENT_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)%$/;
const ANGLE_RE = /^([+-]?(?:\d+\.?\d*|\.\d+))(deg|rad|grad|turn)?$/i;
const HEX_RE = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;
const DECODED_CONTROL_RE = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\ufffd]/;
const TRACKING_PARAMS = new Set([
  'fbclid', 'gclid', 'gbraid', 'wbraid', 'dclid', 'msclkid', 'twclid', 'ttclid', 'yclid', 'li_fat_id',
  'mc_cid', 'mc_eid', 'igshid', 'igsh', 'si', 'spm', 'spm_id_from', 'from_spmid', 'vd_source',
  'share_source', 'share_medium', 'share_plat', 'share_session_id', 'share_tag', 'share_times',
  'share_from', 'is_story_h5', 'buvid', 'up_id', 'ref_src', 'ref_url', '_hsenc', '_hsmi', 'mkt_tok',
  'oly_anon_id', 'oly_enc_id', 'rb_clickid', 'wickedid', 's_kwcid', 'ef_id', 'guccounter',
  'guce_referrer', 'guce_referrer_sig',
]);
const RFC2822_MONTHS: Record<string, number> = {
  jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6,
  jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12,
};
const COMMON_URL_ENCODED_TOKENS = new Set([
  '%20', '%2f', '%3a', '%3d', '%3f', '%26', '%2b', '%40', '%23', '%25', '%2c',
]);

const MIN_UNIX_SECONDS = 1_000_000_000; // 2001-09-09T01:46:40Z
const MAX_UNIX_SECONDS = 4_102_444_800; // 2100-01-01T00:00:00Z

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function parseBoundedNumber(token: string, min: number, max: number): number | null {
  if (!NUMBER_RE.test(token)) return null;
  const value = Number(token);
  return Number.isFinite(value) && value >= min && value <= max ? value : null;
}

function parseBoundedPercent(token: string, min = 0, max = 100): number | null {
  if (!PERCENT_RE.test(token)) return null;
  const value = Number(token.slice(0, -1));
  return Number.isFinite(value) && value >= min && value <= max ? value : null;
}

function parseAlpha(token: string): number | null {
  const percent = parseBoundedPercent(token);
  if (percent !== null) return percent / 100;
  return parseBoundedNumber(token, 0, 1);
}

function parseAngleDegrees(token: string): number | null {
  const match = ANGLE_RE.exec(token);
  if (!match) return null;
  const value = Number(match[1]);
  if (!Number.isFinite(value)) return null;
  const unit = (match[2] ?? 'deg').toLowerCase();
  if (unit === 'rad') return (value * 180) / Math.PI;
  if (unit === 'grad') return value * 0.9;
  if (unit === 'turn') return value * 360;
  return value;
}

function splitColorArgs(inner: string): { channels: string[]; alpha: string | null } | null {
  if (inner.includes(',')) {
    if (inner.includes('/')) return null;
    const parts = inner.split(',').map((part) => part.trim());
    if ((parts.length !== 3 && parts.length !== 4) || parts.some((part) => !part)) return null;
    return { channels: parts.slice(0, 3), alpha: parts[3] ?? null };
  }
  const slashParts = inner.split('/');
  if (slashParts.length > 2) return null;
  const channels = slashParts[0].trim().split(/\s+/).filter(Boolean);
  if (channels.length !== 3) return null;
  const alpha = slashParts.length === 2 ? slashParts[1].trim() : null;
  if (slashParts.length === 2 && (!alpha || /\s/.test(alpha))) return null;
  return { channels, alpha };
}

function hslToRgb(hDeg: number, sPct: number, lPct: number): [number, number, number] {
  const h = (((hDeg % 360) + 360) % 360) / 360;
  const s = clamp(sPct / 100, 0, 1);
  const l = clamp(lPct / 100, 0, 1);
  if (s === 0) {
    const gray = Math.round(l * 255);
    return [gray, gray, gray];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const hue2rgb = (t: number) => {
    let wrapped = t;
    if (wrapped < 0) wrapped += 1;
    if (wrapped > 1) wrapped -= 1;
    if (wrapped < 1 / 6) return p + (q - p) * 6 * wrapped;
    if (wrapped < 1 / 2) return q;
    if (wrapped < 2 / 3) return p + (q - p) * (2 / 3 - wrapped) * 6;
    return p;
  };
  return [
    Math.round(hue2rgb(h + 1 / 3) * 255),
    Math.round(hue2rgb(h) * 255),
    Math.round(hue2rgb(h - 1 / 3) * 255),
  ];
}

function oklchToRgb(l: number, c: number, hDeg: number): [number, number, number] {
  const rad = (hDeg * Math.PI) / 180;
  const a = c * Math.cos(rad);
  const b = c * Math.sin(rad);
  const l_ = l + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = l - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = l - 0.0894841775 * a - 1.2914855480 * b;
  const l3 = l_ * l_ * l_;
  const m3 = m_ * m_ * m_;
  const s3 = s_ * s_ * s_;
  const linR = +4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
  const linG = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
  const linB = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
  const toSrgb = (v: number) => {
    const clamped = clamp(v, 0, 1);
    const gamma = clamped <= 0.0031308 ? 12.92 * clamped : 1.055 * Math.pow(clamped, 1 / 2.4) - 0.055;
    return Math.round(clamp(gamma, 0, 1) * 255);
  };
  return [toSrgb(linR), toSrgb(linG), toSrgb(linB)];
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, Math.round(l * 100)];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [Math.round(h * 60) % 360, Math.round(s * 100), Math.round(l * 100)];
}

function formatAlpha(alpha: number): string {
  return String(Math.round(alpha * 1000) / 1000);
}

function toHexByte(value: number): string {
  return clamp(Math.round(value), 0, 255).toString(16).padStart(2, '0').toUpperCase();
}

function buildSmartColor(r: number, g: number, b: number, alpha: number, cssColor: string): SmartColor {
  const cr = clamp(Math.round(r), 0, 255);
  const cg = clamp(Math.round(g), 0, 255);
  const cb = clamp(Math.round(b), 0, 255);
  const ca = clamp(alpha, 0, 1);
  const hasAlpha = ca < 0.9995;
  const [h, s, l] = rgbToHsl(cr, cg, cb);
  const hex = hasAlpha
    ? `#${toHexByte(cr)}${toHexByte(cg)}${toHexByte(cb)}${toHexByte(ca * 255)}`
    : `#${toHexByte(cr)}${toHexByte(cg)}${toHexByte(cb)}`;
  const alphaText = formatAlpha(ca);
  const rgb = hasAlpha ? `rgba(${cr}, ${cg}, ${cb}, ${alphaText})` : `rgb(${cr}, ${cg}, ${cb})`;
  const hsl = hasAlpha ? `hsla(${h}, ${s}%, ${l}%, ${alphaText})` : `hsl(${h}, ${s}%, ${l}%)`;
  return { kind: 'color', cssColor, hasAlpha, hex, rgb, hsl };
}

export function parseSmartColor(trimmed: string): SmartColor | null {
  if (trimmed.length < 4 || trimmed.length > 96 || hasLineBreak(trimmed)) return null;
  const c0 = trimmed.charCodeAt(0);
  if (
    c0 !== 35 // '#'
    && c0 !== 114 && c0 !== 82 // 'r' / 'R'
    && c0 !== 104 && c0 !== 72 // 'h' / 'H'
    && c0 !== 111 && c0 !== 79 // 'o' / 'O'
  ) {
    return null;
  }
  const hexMatch = c0 === 35 ? HEX_RE.exec(trimmed) : null;
  if (hexMatch) {
    const raw = hexMatch[1];
    if (raw.length === 4 && /^[0-9]{4}$/.test(raw)) return null;
    const lower = raw.toLowerCase();
    const expanded = lower.length === 3 || lower.length === 4
      ? lower.split('').map((ch) => ch + ch).join('')
      : lower;
    const r = parseInt(expanded.slice(0, 2), 16);
    const g = parseInt(expanded.slice(2, 4), 16);
    const b = parseInt(expanded.slice(4, 6), 16);
    const a = expanded.length === 8 ? parseInt(expanded.slice(6, 8), 16) / 255 : 1;
    return buildSmartColor(r, g, b, a, `#${lower}`);
  }

  const fnMatch = /^(rgba?|hsla?|oklch)\(\s*([^()]+)\s*\)$/i.exec(trimmed);
  if (!fnMatch) return null;
  const fn = fnMatch[1].toLowerCase();
  const parsedArgs = splitColorArgs(fnMatch[2]);
  if (!parsedArgs) return null;
  const { channels, alpha: alphaToken } = parsedArgs;
  const alpha = alphaToken !== null ? parseAlpha(alphaToken) : 1;
  if (alpha === null) return null;

  if (fn === 'rgb' || fn === 'rgba') {
    const nums = channels.map((token) => parseBoundedNumber(token, 0, 255));
    if (nums.every((n) => n !== null)) {
      const [r, g, b] = nums;
      const css = alpha < 1 ? `rgb(${r} ${g} ${b} / ${formatAlpha(alpha)})` : `rgb(${r} ${g} ${b})`;
      return buildSmartColor(r, g, b, alpha, css);
    }
    const pcts = channels.map((token) => parseBoundedPercent(token));
    if (pcts.every((n) => n !== null)) {
      const [r, g, b] = pcts;
      const css = alpha < 1 ? `rgb(${r}% ${g}% ${b}% / ${formatAlpha(alpha)})` : `rgb(${r}% ${g}% ${b}%)`;
      return buildSmartColor((r / 100) * 255, (g / 100) * 255, (b / 100) * 255, alpha, css);
    }
    return null;
  }

  if (fn === 'hsl' || fn === 'hsla') {
    const hue = parseAngleDegrees(channels[0]);
    const sat = parseBoundedPercent(channels[1]);
    const light = parseBoundedPercent(channels[2]);
    if (hue === null || sat === null || light === null) return null;
    const [r, g, b] = hslToRgb(hue, sat, light);
    const css = alpha < 1 ? `hsl(${hue}deg ${sat}% ${light}% / ${formatAlpha(alpha)})` : `hsl(${hue}deg ${sat}% ${light}%)`;
    return buildSmartColor(r, g, b, alpha, css);
  }

  if (fn === 'oklch') {
    if (fnMatch[2].includes(',')) return null;
    const lPct = parseBoundedPercent(channels[0]);
    const lNum = lPct === null ? parseBoundedNumber(channels[0], 0, 1) : null;
    const lVal = lPct !== null ? lPct / 100 : lNum;
    const cPct = parseBoundedPercent(channels[1]);
    const cNum = cPct === null ? parseBoundedNumber(channels[1], 0, 1) : null;
    const cVal = cPct !== null ? (cPct / 100) * 0.4 : cNum;
    const hue = parseAngleDegrees(channels[2]);
    if (lVal === null || cVal === null || hue === null) return null;
    const [r, g, b] = oklchToRgb(lVal, cVal, hue);
    const css = alpha < 1
      ? `oklch(${channels[0]} ${channels[1]} ${hue}deg / ${formatAlpha(alpha)})`
      : `oklch(${channels[0]} ${channels[1]} ${hue}deg)`;
    return buildSmartColor(r, g, b, alpha, css);
  }

  return null;
}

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
  if (c0 < 49 || c0 > 52) return null;
  for (let i = 1; i < len; i += 1) {
    const ch = trimmed.charCodeAt(i);
    if (ch < 48 || ch > 57) return null;
  }
  const unit: 'seconds' | 'milliseconds' = len === 10 ? 'seconds' : 'milliseconds';
  const raw = Number(trimmed);
  if (!Number.isSafeInteger(raw)) return null;
  const seconds = unit === 'seconds' ? raw : raw / 1000;
  if (seconds < MIN_UNIX_SECONDS || seconds > MAX_UNIX_SECONDS) return null;
  const epochMs = unit === 'seconds' ? raw * 1000 : raw;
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

function isTrackingParam(key: string): boolean {
  const lower = key.toLowerCase();
  return lower.startsWith('utm_') || TRACKING_PARAMS.has(lower);
}

function parseSmartUrlFromUrl(trimmed: string, url: URL): SmartUrl | null {
  let removedTrackingCount = 0;
  const kept: Array<[string, string]> = [];
  if (url.search.length > 1) {
    for (const [key, value] of url.searchParams.entries()) {
      if (isTrackingParam(key)) removedTrackingCount += 1;
      else kept.push([key, value]);
    }
  }

  let cleanUrl: string | null = null;
  if (removedTrackingCount > 0) {
    const clean = new URL(url.toString());
    clean.search = '';
    for (const [key, value] of kept) clean.searchParams.append(key, value);
    const serialized = clean.toString();
    if (serialized !== trimmed) {
      cleanUrl = serialized;
    } else {
      removedTrackingCount = 0;
    }
  }

  const hasQueryParams = hasSmartUrlQueryParams(url);
  if (cleanUrl === null && !hasQueryParams) return null;

  return {
    kind: 'url',
    cleanUrl,
    removedTrackingCount,
    hasQueryParams,
  };
}

export function parseSmartUrl(trimmed: string): SmartUrl | null {
  if (!trimmed.includes('?')) return null;
  const parsed = parseClipboardLinkTrimmed(trimmed);
  if (!parsed || !parsed.httpPreviewable) return null;
  return parseSmartUrlFromUrl(trimmed, parsed.url);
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
  if (value < 0 || value > MAX_UNIX_SECONDS) return null;
  return Math.round(value * 1000);
}

export function parseSmartJwt(trimmed: string): SmartJwt | null {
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
      headerPretty: JSON.stringify(headerRecord, null, 2),
      payloadPretty: JSON.stringify(payloadRecord, null, 2),
      issuedAtMs: parseJwtClaimEpochMs(payloadRecord.iat),
      notBeforeMs: parseJwtClaimEpochMs(payloadRecord.nbf),
      expiresAtMs: parseJwtClaimEpochMs(payloadRecord.exp),
    };
  } catch {
    return null;
  }
}

function isPrintableDecodedText(text: string, minLength = 2): boolean {
  return text.length >= minLength && !DECODED_CONTROL_RE.test(text);
}

function tryPrettyJson(text: string): string | null {
  return formatSmartJson(text, 'pretty');
}

function isProseIsolatedEscape(input: string, start: number, endExclusive: number): boolean {
  const prevWs = start === 0 || /\s/.test(input[start - 1]);
  const nextCh = input[endExclusive];
  const nextBoundary = nextCh === undefined || /[\s.,;:!?)]/.test(nextCh);
  return prevWs && nextBoundary;
}

function unescapeTextSequences(input: string): {
  text: string;
  unicodeCount: number;
  strongCount: number;
  nonIsolatedStrongCount: number;
  standardCount: number;
  unknownCount: number;
  hasUnescapedDoubleQuote: boolean;
} {
  const parts: string[] = [];
  let plainStart = 0;
  let unicodeCount = 0;
  let strongCount = 0;
  let nonIsolatedStrongCount = 0;
  let standardCount = 0;
  let unknownCount = 0;
  let hasUnescapedDoubleQuote = false;
  const flushPlain = (end: number) => {
    if (end > plainStart) parts.push(input.slice(plainStart, end));
  };
  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i];
    if (ch !== '\\' || i + 1 >= input.length) {
      if (ch === '"') hasUnescapedDoubleQuote = true;
      continue;
    }
    flushPlain(i);
    const next = input[i + 1];
    if (next === 'u') {
      if (input[i + 2] === '{') {
        const end = input.indexOf('}', i + 3);
        const hex = end > i + 3 ? input.slice(i + 3, end) : '';
        if (/^[0-9a-fA-F]{1,6}$/.test(hex)) {
          const cp = parseInt(hex, 16);
          if (cp <= 0x10ffff) {
            parts.push(String.fromCodePoint(cp));
            unicodeCount += 1;
            i = end;
            plainStart = i + 1;
            continue;
          }
        }
      } else {
        const hex = input.slice(i + 2, i + 6);
        if (/^[0-9a-fA-F]{4}$/.test(hex)) {
          parts.push(String.fromCharCode(parseInt(hex, 16)));
          unicodeCount += 1;
          i += 5;
          plainStart = i + 1;
          continue;
        }
      }
      unknownCount += 1;
      parts.push('\\u');
      i += 1;
    } else if (next === 'r' && input[i + 2] === '\\' && input[i + 3] === 'n') {
      parts.push('\r\n');
      strongCount += 2;
      standardCount += 2;
      if (!isProseIsolatedEscape(input, i, i + 4)) nonIsolatedStrongCount += 2;
      i += 3;
    } else if (next === 'n') {
      parts.push('\n');
      strongCount += 1;
      standardCount += 1;
      if (!isProseIsolatedEscape(input, i, i + 2)) nonIsolatedStrongCount += 1;
      i += 1;
    } else if (next === 'r') {
      parts.push('\r');
      strongCount += 1;
      standardCount += 1;
      if (!isProseIsolatedEscape(input, i, i + 2)) nonIsolatedStrongCount += 1;
      i += 1;
    } else if (next === 't') {
      parts.push('\t');
      strongCount += 1;
      standardCount += 1;
      if (!isProseIsolatedEscape(input, i, i + 2)) nonIsolatedStrongCount += 1;
      i += 1;
    } else if (next === 'b') {
      parts.push('\b'); standardCount += 1; i += 1;
    } else if (next === 'f') {
      parts.push('\f'); standardCount += 1; i += 1;
    } else if (next === '"') {
      parts.push('"'); strongCount += 1; nonIsolatedStrongCount += 1; standardCount += 1; i += 1;
    } else if (next === '\'' || next === '\\' || next === '/') {
      parts.push(next); standardCount += 1; i += 1;
    } else {
      unknownCount += 1;
      parts.push(`\\${next}`);
      i += 1;
    }
    plainStart = i + 1;
  }
  flushPlain(input.length);
  return {
    text: parts.length === 1 ? parts[0] : parts.join(''),
    unicodeCount,
    strongCount,
    nonIsolatedStrongCount,
    standardCount,
    unknownCount,
    hasUnescapedDoubleQuote,
  };
}

function decodeSmartEscapeText(trimmed: string): string | null {
  if (trimmed.length < 4 || trimmed.length > MAX_SMART_TEXT_CHARS || !trimmed.includes('\\')) return null;

  // 1. Valid JSON-quoted string literal (e.g. "{\"ok\":true,\n\"n\":1}" or "C:\\Users\\Alice").
  if (
    trimmed.charCodeAt(0) === 34
    && trimmed.charCodeAt(trimmed.length - 1) === 34
    && trimmed.length >= 6
    && /\\(?:u[0-9a-fA-F]{4}|["\\/bfnrt])/.test(trimmed)
  ) {
    try {
      const parsed: unknown = JSON.parse(trimmed);
      if (typeof parsed === 'string' && parsed !== trimmed.slice(1, -1) && isPrintableDecodedText(parsed)) {
        return parsed;
      }
    } catch {
      // Fall through to unquoted escape handling.
    }
  }

  // Multi-line unquoted escapes are only valid for >= 2 Unicode escapes (\uXXXX) without shebang.
  const hasRealNewline = hasLineBreak(trimmed);
  if (hasRealNewline) {
    if (trimmed.startsWith('#!')) return null;
    const firstU = trimmed.indexOf('\\u');
    if (firstU === -1 || trimmed.indexOf('\\u', firstU + 2) === -1) return null;
  }

  // Reject Windows/UNC paths (leading or embedded), regex literals, and braced LaTeX commands.
  if (
    /(?:^|[\s"'(=])(?:[A-Za-z]:\\|\\\\[A-Za-z0-9._-]+\\)/.test(trimmed)
    || (trimmed.charCodeAt(0) === 47 && /^\/.+\/[dgimsuvy]*$/.test(trimmed))
    || /\\(?:frac|text(?:bf|it|tt|rm)?|begin|end|sqrt|sum|int)\{/.test(trimmed)
  ) {
    return null;
  }

  const unescaped = unescapeTextSequences(trimmed);
  const hasEmbeddedSingleQuoted = trimmed.includes("'")
    && /(?:^|[\s(=:,])'[^'\r\n]*\\[uUnrtbf"'\\][^'\r\n]*'(?:$|[\s),;])/.test(trimmed);

  // 2. Unicode escape sequences (\uXXXX / \u{XXXXX}).
  if (unescaped.unicodeCount > 0) {
    if (hasRealNewline) {
      if (
        unescaped.unicodeCount < 2
        || unescaped.unknownCount > 0
        || unescaped.hasUnescapedDoubleQuote
        || hasEmbeddedSingleQuoted
      ) {
        return null;
      }
    } else if (
      unescaped.unicodeCount === 1
      && (unescaped.hasUnescapedDoubleQuote || hasEmbeddedSingleQuoted || unescaped.unknownCount > 0)
    ) {
      return null;
    }
  } else {
    // 3. Unquoted non-Unicode escapes: only single-line escaped payloads without raw quotes/code literals.
    if (
      hasRealNewline
      || unescaped.unknownCount > 0
      || unescaped.hasUnescapedDoubleQuote
      || hasEmbeddedSingleQuoted
      || unescaped.strongCount < 2
      || unescaped.nonIsolatedStrongCount < 1
    ) {
      return null;
    }
  }

  const minLength = unescaped.unicodeCount > 0 ? 1 : 2;
  if (unescaped.text === trimmed || !isPrintableDecodedText(unescaped.text, minLength)) return null;
  return unescaped.text;
}

export function parseSmartEscape(trimmed: string): SmartDecoded | null {
  return decodeSmartEscapeText(trimmed) !== null ? { kind: 'decoded', encoding: 'escape' } : null;
}

const MAX_HTML_ENTITY_TOKEN_LEN = 12;
const RAW_HTML_TAG_RE = /<(?:!DOCTYPE\b|[a-zA-Z][a-zA-Z0-9:-]*(?:\s[^<>\r\n]*)?\/?|\/[a-zA-Z][a-zA-Z0-9:-]*)>/;
const HTML_NAMED_ENTITIES = new Map<string, string>([
  ['amp', '&'], ['AMP', '&'],
  ['lt', '<'], ['LT', '<'],
  ['gt', '>'], ['GT', '>'],
  ['quot', '"'], ['QUOT', '"'],
  ['apos', '\''],
  ['nbsp', '\u00a0'],
  ['ndash', '–'], ['mdash', '—'], ['hellip', '…'],
  ['lsquo', '‘'], ['rsquo', '’'], ['ldquo', '“'], ['rdquo', '”'],
  ['bull', '•'], ['middot', '·'],
  ['laquo', '«'], ['raquo', '»'], ['lsaquo', '‹'], ['rsaquo', '›'],
  ['copy', '©'], ['COPY', '©'], ['reg', '®'], ['REG', '®'], ['trade', '™'],
  ['deg', '°'], ['plusmn', '±'], ['times', '×'], ['divide', '÷'],
  ['ne', '≠'], ['le', '≤'], ['ge', '≥'], ['infin', '∞'],
  ['larr', '←'], ['rarr', '→'], ['uarr', '↑'], ['darr', '↓'], ['harr', '↔'],
  ['euro', '€'], ['pound', '£'], ['yen', '¥'], ['cent', '¢'],
  ['sect', '§'], ['para', '¶'],
]);

function isAllowedHtmlCodePoint(cp: number): boolean {
  if (!Number.isInteger(cp)) return false;
  if (cp === 9 || cp === 10 || cp === 13) return true;
  if (cp >= 0x20 && cp <= 0x7e) return true;
  return cp >= 0xa0 && cp <= 0x10ffff && (cp < 0xd800 || cp > 0xdfff);
}

function decodeHtmlEntityToken(token: string): {
  value: string;
  numeric: boolean;
  nonAsciiNumeric: boolean;
  strong: boolean;
  isLt: boolean;
  isGt: boolean;
} | null {
  if (token.length < 2 || token.length > MAX_HTML_ENTITY_TOKEN_LEN) return null;
  if (token.charCodeAt(0) === 35) { // '#'
    let cp = -1;
    const second = token.charCodeAt(1);
    if (second === 120 || second === 88) { // 'x' | 'X'
      if (token.length < 3 || token.length > 8) return null;
      for (let i = 2; i < token.length; i += 1) {
        if (!isHexCharCode(token.charCodeAt(i))) return null;
      }
      cp = Number.parseInt(token.slice(2), 16);
    } else {
      if (token.length > 8) return null;
      for (let i = 1; i < token.length; i += 1) {
        const c = token.charCodeAt(i);
        if (c < 48 || c > 57) return null;
      }
      cp = Number.parseInt(token.slice(1), 10);
    }
    if (!isAllowedHtmlCodePoint(cp)) return null;
    return {
      value: String.fromCodePoint(cp),
      numeric: true,
      nonAsciiNumeric: cp >= 0x80,
      strong: true,
      isLt: cp === 60,
      isGt: cp === 62,
    };
  }
  const mapped = HTML_NAMED_ENTITIES.get(token);
  if (mapped === undefined) return null;
  const isLt = mapped === '<';
  const isGt = mapped === '>';
  return {
    value: mapped,
    numeric: false,
    nonAsciiNumeric: false,
    strong: isLt || isGt || mapped === '"' || mapped === '\'',
    isLt,
    isGt,
  };
}

function decodeSmartHtmlEntitiesText(trimmed: string): string | null {
  const len = trimmed.length;
  if (len < 4 || len > MAX_SMART_TEXT_CHARS || !trimmed.includes('&') || !trimmed.includes(';')) {
    return null;
  }

  const parts: string[] = [];
  let plainStart = 0;
  let totalCount = 0;
  let strongCount = 0;
  let numericCount = 0;
  let nonAsciiNumericCount = 0;
  let hasLt = false;
  let hasGt = false;

  let idx = trimmed.indexOf('&');
  while (idx !== -1) {
    const searchEnd = Math.min(len, idx + MAX_HTML_ENTITY_TOKEN_LEN + 2);
    let semi = -1;
    for (let j = idx + 1; j < searchEnd; j += 1) {
      const ch = trimmed.charCodeAt(j);
      if (ch === 59) { // ';'
        semi = j;
        break;
      }
      if (ch === 38 || ch <= 32) break; // '&' or whitespace
    }
    if (semi !== -1) {
      const decodedEntity = decodeHtmlEntityToken(trimmed.slice(idx + 1, semi));
      if (decodedEntity) {
        if (idx > plainStart) parts.push(trimmed.slice(plainStart, idx));
        parts.push(decodedEntity.value);
        plainStart = semi + 1;
        totalCount += 1;
        if (decodedEntity.strong) strongCount += 1;
        if (decodedEntity.numeric) numericCount += 1;
        if (decodedEntity.nonAsciiNumeric) nonAsciiNumericCount += 1;
        if (decodedEntity.isLt) hasLt = true;
        if (decodedEntity.isGt) hasGt = true;
        idx = trimmed.indexOf('&', semi + 1);
        continue;
      }
    }
    idx = trimmed.indexOf('&', idx + 1);
  }

  if (totalCount === 0) return null;

  // Avoid noisy duplicate cards on ordinary HTML documents containing routine &amp;/&nbsp;/&copy;.
  if (RAW_HTML_TAG_RE.test(trimmed)) {
    if (!(hasLt && hasGt) && nonAsciiNumericCount === 0 && numericCount < 2) {
      return null;
    }
  } else if (hasLineBreak(trimmed) && strongCount === 0 && totalCount < 2) {
    return null;
  }

  if (plainStart < len) parts.push(trimmed.slice(plainStart));
  const decoded = parts.length === 1 ? parts[0] : parts.join('');
  if (decoded === trimmed || !isPrintableDecodedText(decoded, 1)) return null;
  return decoded;
}

export function parseSmartHtmlEntities(trimmed: string): SmartDecoded | null {
  return decodeSmartHtmlEntitiesText(trimmed) !== null ? { kind: 'decoded', encoding: 'html' } : null;
}

function decodeSmartPercentEncodedText(trimmed: string, knownNotLink = false): string | null {
  const len = trimmed.length;
  if (len < 3 || len > MAX_SMART_TEXT_CHARS || !trimmed.includes('%') || hasLineBreak(trimmed)) return null;
  if (!knownNotLink && (parseClipboardLinkTrimmed(trimmed) || isClipboardFtpUrlTrimmed(trimmed))) return null;

  let count = 0;
  let firstToken = '';
  let idx = trimmed.indexOf('%');
  while (idx !== -1 && idx + 2 < len) {
    if (isHexCharCode(trimmed.charCodeAt(idx + 1)) && isHexCharCode(trimmed.charCodeAt(idx + 2))) {
      count += 1;
      if (count === 1) firstToken = trimmed.slice(idx, idx + 3);
      else break;
      idx = trimmed.indexOf('%', idx + 3);
    } else {
      idx = trimmed.indexOf('%', idx + 1);
    }
  }
  if (count === 0) return null;
  if (count === 1 && !COMMON_URL_ENCODED_TOKENS.has(firstToken.toLowerCase())) return null;
  try {
    const decoded = decodeURIComponent(trimmed);
    if (decoded === trimmed || !isPrintableDecodedText(decoded)) return null;
    return decoded;
  } catch {
    return null;
  }
}

export function parseSmartPercentEncoded(trimmed: string, knownNotLink = false): SmartDecoded | null {
  return decodeSmartPercentEncodedText(trimmed, knownNotLink) !== null ? { kind: 'decoded', encoding: 'url' } : null;
}

export function parseSmartBase64(trimmed: string): SmartDecoded | null {
  return decodeSmartBase64Text(trimmed) !== null ? { kind: 'decoded', encoding: 'base64' } : null;
}

/**
 * On-demand lazy decoder called only when the user switches to the Decoded tab.
 */
export function resolveSmartDecoded(raw: string, encoding: SmartDecodedEncoding): ResolvedSmartDecoded | null {
  if (!raw || raw.length > MAX_SMART_TEXT_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return null;

  let text: string | null = null;
  if (encoding === 'escape') text = decodeSmartEscapeText(trimmed);
  else if (encoding === 'html') text = decodeSmartHtmlEntitiesText(trimmed);
  else if (encoding === 'url') text = decodeSmartPercentEncodedText(trimmed, true);
  else text = decodeSmartBase64Text(trimmed);

  if (text === null) return null;
  return {
    encoding,
    text,
    jsonPretty: tryPrettyJson(text),
  };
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

function stripSvgProlog(raw: string): string {
  let rest = raw.trim();
  while (true) {
    if (rest.startsWith('<?xml')) {
      const end = rest.indexOf('?>');
      if (end === -1) return '';
      rest = rest.slice(end + 2).trimStart();
    } else if (/^<!DOCTYPE\s+svg\b/i.test(rest)) {
      const end = rest.indexOf('>');
      if (end === -1) return '';
      rest = rest.slice(end + 1).trimStart();
    } else if (rest.startsWith('<!--')) {
      const end = rest.indexOf('-->');
      if (end === -1) return '';
      rest = rest.slice(end + 3).trimStart();
    } else {
      break;
    }
  }
  while (rest.endsWith('-->')) {
    const start = rest.lastIndexOf('<!--');
    if (start === -1) break;
    rest = rest.slice(0, start).trimEnd();
  }
  return rest;
}

function parseInlineSvgEnvelope(raw: string): { svg: string; openEnd: number } | null {
  const svg = stripSvgProlog(raw);
  if (svg.length < 11 || !/^<svg(?=[\s>])/i.test(svg) || svg.slice(-6).toLowerCase() !== '</svg>') {
    return null;
  }
  const openEnd = svg.indexOf('>');
  return openEnd === -1 ? null : { svg, openEnd };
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

function analyzeNonStructuredSmartDetail(trimmed: string, raw: string, allowDecodedTail = true): SmartDetailMatch | null {
  const primary = parseSmartTimestamp(trimmed)
    ?? parseSmartDateTime(trimmed)
    ?? parseSmartJwt(trimmed)
    ?? parseSmartImageData(trimmed)
    ?? parseSmartNumber(trimmed)
    ?? parseSmartCron(trimmed)
    ?? parseSmartMath(trimmed)
    ?? parseSmartId(trimmed)
    ?? parseSmartIp(trimmed)
    ?? parseSmartCurl(trimmed);
  if (primary) return primary;

  if (!hasPriorityNonStructuredPrefix(trimmed)) {
    const structured = parseSmartBase64(trimmed)
      ?? parseSmartTable(raw)
      ?? parseSmartMarkdown(trimmed);
    if (structured) return structured;
  }

  if (!allowDecodedTail) return null;

  return parseSmartEscape(trimmed)
    ?? parseSmartHtmlEntities(trimmed)
    ?? parseSmartPercentEncoded(trimmed, true);
}

const SMART_DETAIL_MATCH_ITEMS: Record<SmartDetailMatch['kind'], SmartViewsItemKey> = {
  color: 'color',
  url: 'urlParams',
  json: 'json',
  timestamp: 'dateTime',
  datetime: 'dateTime',
  jwt: 'jwt',
  imageData: 'inlineImage',
  number: 'numberBase',
  cron: 'cron',
  math: 'math',
  id: 'identifier',
  ip: 'ipCidr',
  curl: 'curl',
  table: 'table',
  markdown: 'markdown',
  decoded: 'decoded',
};

const TEXT_ANALYSIS_SMART_ITEMS: readonly SmartViewsItemKey[] = [
  'json',
  'dateTime',
  'jwt',
  'inlineImage',
  'numberBase',
  'cron',
  'math',
  'identifier',
  'ipCidr',
  'curl',
  'decoded',
  'table',
  'markdown',
];

export function isSmartDetailMatchEnabled(match: SmartDetailMatch, smartViews: SmartViewsOptions): boolean {
  return isSmartViewEnabled(smartViews, SMART_DETAIL_MATCH_ITEMS[match.kind]);
}

function hasAnyTextSmartViewEnabled(smartViews: SmartViewsOptions): boolean {
  return TEXT_ANALYSIS_SMART_ITEMS.some((item) => isSmartViewEnabled(smartViews, item));
}

function resolveFallbackMatch(trimmed: string, smart: SmartDetailMatch | null): RecognizedText {
  if (smart?.kind === 'timestamp' || smart?.kind === 'datetime' || smart?.kind === 'cron') {
    return { kind: 'time' };
  }
  if (smart?.kind === 'jwt') {
    return { kind: 'token' };
  }
  if (
    smart?.kind === 'imageData'
    || smart?.kind === 'math'
    || smart?.kind === 'id'
    || smart?.kind === 'ip'
    || smart?.kind === 'curl'
    || smart?.kind === 'table'
    || smart?.kind === 'markdown'
  ) {
    return { kind: smart.kind };
  }
  if (smart?.kind === 'decoded' && smart.encoding === 'base64') {
    return { kind: 'decoded' };
  }
  return { kind: classifyPlainTextKind(trimmed, false, { skipJson: true, skipStructured: true }) };
}

/**
 * Unified single-pass detail analyzer combining L1 text recognition and L2 smart
 * detail parsing. Guarantees exact 1:1 consistency between JSON recognition and
 * auto-formatted JSON display while eliminating duplicate trims, URL parses, and
 * JSON.parse passes.
 */
export function analyzeDetailText(raw: string, smartViews?: Partial<SmartViewsOptions> | null): DetailTextAnalysis {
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
      const smart = (!resolved || isSmartViewEnabled(resolved, 'urlParams'))
        && raw.length <= MAX_SMART_TEXT_CHARS
        && link.httpPreviewable
        && trimmed.includes('?')
        ? parseSmartUrlFromUrl(trimmed, link.url)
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
    const smart = (!resolved || isSmartViewEnabled(resolved, 'color')) && raw.length <= MAX_SMART_TEXT_CHARS
      ? parseSmartColor(trimmed)
      : null;
    return makeResult(color, smart);
  }

  if (raw.length > MAX_SMART_TEXT_CHARS) {
    return makeResult({ kind: classifyPlainTextKind(trimmed, false, { skipJson: true }) });
  }

  if (resolved && !hasAnyTextSmartViewEnabled(resolved)) {
    return makeResult({ kind: classifyPlainTextKind(trimmed, false, { rawTableInput: raw }) }, null);
  }

  const json = parseSmartJson(trimmed);
  if (json) {
    return makeResult({ kind: 'json' }, !resolved || isSmartViewEnabled(resolved, 'json') ? json : null);
  }

  const allowDecodedTail = !resolved || isSmartViewEnabled(resolved, 'decoded');
  const rawSmart = analyzeNonStructuredSmartDetail(trimmed, raw, allowDecodedTail);
  const match = resolveFallbackMatch(trimmed, rawSmart);
  const smart = rawSmart && (!resolved || isSmartDetailMatchEnabled(rawSmart, resolved)) ? rawSmart : null;
  return makeResult(match, smart);
}

export function analyzeSmartDetail(raw: string): SmartDetailMatch | null {
  if (!raw || raw.length > MAX_SMART_TEXT_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return null;
  const color = parseSmartColor(trimmed);
  if (color) return color;
  if (trimmed.length <= 4096 && !hasAnyWhitespace(trimmed)) {
    const link = parseClipboardLinkTrimmed(trimmed);
    if (link) {
      return link.httpPreviewable && trimmed.includes('?')
        ? parseSmartUrlFromUrl(trimmed, link.url)
        : null;
    }
    if (isClipboardFtpUrlTrimmed(trimmed)) return null;
  }
  return parseSmartJson(trimmed) ?? analyzeNonStructuredSmartDetail(trimmed, raw);
}

export function isOpenableQrLink(raw: string): boolean {
  const parsed = parseClipboardLink(raw);
  return Boolean(parsed?.httpPreviewable);
}
