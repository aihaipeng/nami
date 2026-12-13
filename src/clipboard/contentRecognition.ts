import { parseSmartCurl, stripShellPrompt } from './smartCurl';
import { parseSmartId } from './smartId';
import { parseSmartMarkdown } from './smartMarkdown';
import { parseSmartMath } from './smartMath';
import { isIpv4OrCidr } from './smartNetwork';
import { MAX_SMART_TABLE_CHARS, parseSmartTable } from './smartTable';
import {
  isClipboardFtpUrlTrimmed,
  parseClipboardColorTrimmed,
  parseClipboardEmailTrimmed,
  parseClipboardLinkTrimmed,
  trimClassifyNoiseBounds,
} from './textClassify';

export type PlainTextVisualKind =
  | 'plain'
  | 'json'
  | 'terminal'
  | 'sql'
  | 'code'
  | 'token'
  | 'time'
  | 'markdown'
  | 'table'
  | 'math'
  | 'ip'
  | 'id'
  | 'number'
  | 'filePath'
  | 'ftp'
  | 'curl'
  | 'imageData'
  | 'decoded';

export type RecognizedText =
  | { kind: 'plain' }
  | { kind: 'color'; cssColor: string; hasAlpha: boolean }
  | { kind: 'link'; prefix: string; host: string; rest: string; canonicalHost: string; httpPreviewable: boolean }
  | { kind: 'email'; prefix: string; local: string; domain: string }
  | { kind: 'json' }
  | { kind: 'terminal' }
  | { kind: 'sql' }
  | { kind: 'code' }
  | { kind: 'token' }
  | { kind: 'time' }
  | { kind: 'markdown' }
  | { kind: 'table' }
  | { kind: 'math' }
  | { kind: 'ip' }
  | { kind: 'id' }
  | { kind: 'number' }
  | { kind: 'filePath' }
  | { kind: 'ftp' }
  | { kind: 'curl' }
  | { kind: 'imageData' }
  | { kind: 'decoded' };

export interface TextRecognitionResult {
  leading: string;
  trimmed: string;
  trailing: string;
  match: RecognizedText;
}

const MIN_UNIX_SECONDS = 1_000_000_000; // 2001-09-09T01:46:40Z
const MAX_UNIX_SECONDS = 4_102_444_800; // 2100-01-01T00:00:00Z
const MAX_SAMPLE_CHARS = 2048;
const MAX_MULTILINE_SCAN = 40;

// --- O(1) first-word lookup sets ---

const CLI_GIT_SUBS = new Set([
  'add', 'bisect', 'branch', 'checkout', 'cherry-pick', 'clean', 'clone', 'commit', 'config',
  'diff', 'fetch', 'grep', 'init', 'log', 'merge', 'mv', 'pull', 'push', 'rebase', 'reflog',
  'remote', 'reset', 'restore', 'revert', 'rm', 'show', 'stash', 'status', 'submodule',
  'switch', 'tag', 'worktree',
]);
const CLI_JS_PM = new Set(['npm', 'pnpm', 'yarn', 'bun']);
const CLI_JS_PM_SUBS = new Set([
  'add', 'audit', 'build', 'ci', 'create', 'dev', 'dlx', 'exec', 'i', 'init', 'install',
  'link', 'ls', 'outdated', 'pack', 'publish', 'remove', 'rm', 'run', 'start', 'test',
  'uninstall', 'update', 'upgrade', 'why',
]);
const CLI_CARGO_SUBS = new Set([
  'add', 'bench', 'build', 'check', 'clean', 'clippy', 'doc', 'fetch', 'fix', 'fmt',
  'init', 'install', 'metadata', 'new', 'publish', 'remove', 'run', 'test', 'tree', 'update',
]);
const CLI_DOCKER_SUBS = new Set([
  'attach', 'build', 'compose', 'cp', 'create', 'down', 'exec', 'images', 'inspect', 'kill',
  'logs', 'network', 'ps', 'pull', 'push', 'restart', 'rm', 'rmi', 'run', 'start', 'stats',
  'stop', 'system', 'tag', 'up', 'volume',
]);
const CLI_GO_SUBS = new Set([
  'build', 'doc', 'env', 'fmt', 'generate', 'get', 'install', 'list', 'mod', 'run', 'test',
  'tool', 'vet', 'work',
]);
const CLI_OPS_TOOLS = new Set(['brew', 'kubectl', 'helm', 'gh', 'terraform', 'rustup']);
const CLI_OPS_SUBS = new Set([
  'apply', 'auth', 'create', 'delete', 'describe', 'destroy', 'edit', 'exec', 'fmt', 'get',
  'info', 'init', 'install', 'issue', 'list', 'logs', 'outdated', 'plan', 'pr', 'release',
  'repo', 'search', 'show', 'status', 'tap', 'uninstall', 'update', 'upgrade', 'validate',
  'workflow',
]);
const CLI_FLAG_TOOLS = new Set([
  'kubectl', 'helm', 'brew', 'curl', 'wget', 'ssh', 'scp', 'rsync', 'chmod', 'chown',
  'sqlite3', 'psql', 'mysql', 'redis-cli', 'ffmpeg', 'xcodebuild', 'rustup', 'rustc',
  'rg', 'grep', 'sed', 'awk', 'tar', 'terraform', 'gh', 'pytest', 'uv', 'pip', 'pip3',
  'python', 'python3',
]);
const CLI_FS_TOOLS = new Set(['find', 'ls', 'rm', 'cp', 'mv', 'mkdir', 'cat', 'head', 'tail']);
const CLI_ALL_COMMANDS = new Set([
  'git', 'npx', 'cargo', 'docker', 'go',
  ...CLI_JS_PM, ...CLI_OPS_TOOLS, ...CLI_FLAG_TOOLS, ...CLI_FS_TOOLS,
]);

const SQL_FIRST_WORDS = new Set([
  'select', 'insert', 'update', 'delete', 'create', 'alter', 'drop', 'with',
]);

const CODE_START_WORDS = new Set([
  'import', 'export', 'async', 'function', 'const', 'let', 'var', 'pub', 'fn', 'struct',
  'enum', 'trait', 'impl', 'mod', 'type', 'use', 'def', 'from', 'func', 'package',
]);

const RFC2822_MONTHS: Record<string, number> = {
  jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6,
  jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12,
};
const RFC2822_WEEKDAYS = new Set(['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun']);
const CRON_DOW_ALIASES: Record<string, number> = {
  sun: 0, mon: 1, tue: 2, wed: 3, thu: 4, fri: 5, sat: 6,
};
const MAX_DAYS_IN_MONTH = [0, 31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

const CLI_FLAG_ARG_RE = /^(?:-[A-Za-z0-9]|--[A-Za-z0-9]|\S*[/@=.~:+])/;
const CLI_FS_ARG_RE = /^(?:-[A-Za-z]+|[./~])/;
const CODE_START_RE = /^(?:import\s+(?:type\s+)?[\w*{]|export\s+(?:default\s+|const\s+|let\s+|function\s+|async\s+|class\s+|type\s+|interface\s+|enum\s+)|(?:export\s+)?(?:async\s+)?function\s+[A-Za-z_$]|(?:const|let|var)\s+[A-Za-z_${[][\w$,\s{}[\]:]*=\s*\S|(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:fn|struct|enum|trait|impl|mod|type)\s+[A-Za-z_]|use\s+[A-Za-z_][A-Za-z0-9_]*::|def\s+[A-Za-z_]\w*\s*\(|from\s+[A-Za-z_][\w.]*\s+import\s+|func\s+(?:\([^)]+\)\s+)?[A-Za-z_]\w*\s*\(|#include\s+[<"]|package\s+[a-z_][\w.]*\s*;?|@(?:media|keyframes|supports|layer)\s+)/;
const SINGLE_LINE_CSS_RE = /^[.#@:[\w][^{\n]{0,80}\{\s*[a-z-]+\s*:\s*[^;\n]+;?\s*\}$/;
const HTML_START_RE = /^(?:<!DOCTYPE\s+html\b|<!doctype\s+html\b|<\?xml\b|<[A-Za-z][A-Za-z0-9:-]*(?:\s+[^<>]*?)?>)/;
const COMMENT_LINE_RE = /^(?:\/\/|\/\*|\*\/|\*\s|#!)/;
const CODE_KEYWORD_START_RE = /^(?:if|else|for|while|switch|case|return|try|catch|finally|throw|break|continue|class|struct|enum|trait|impl|match|loop|async|await|const|let|var|function|export|import|pub|fn|def|func|package|using|namespace|type|interface)\b/;
const PROSE_PUNCT_RE = /[。，、；！？（）【】《》—]/;
const QUOTE_RE = /["'`]/;
const BASE64URL_RE = /^[A-Za-z0-9_-]+$/;
const BASE64_PUBKEY_RE = /^[A-Za-z0-9+/]{32,}={0,2}(?:\s+\S.*)?$/;
const BEARER_TOKEN_RE = /^[A-Za-z0-9._~+/=-]{16,}$/;
const API_KEY_BODY_RE = /^[A-Za-z0-9_-]+$/;
const ISO_DATETIME_RE = /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d{1,9})?)?(Z|[+-]\d{2}:?\d{2})?)?$/i;
const SLASH_DATETIME_RE = /^(\d{4})\/(\d{1,2})\/(\d{1,2})[ T](\d{1,2}):(\d{2})(?::(\d{2}))?$/;
const RFC2822_RE = /^(?:(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun),\s*)?(\d{1,2})\s+(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\s+(\d{4})\s+(\d{2}):(\d{2})(?::(\d{2}))?\s+(GMT|UTC|[+-]\d{4})$/i;

function isWordChar(code: number): boolean {
  return (
    (code >= 65 && code <= 90)
    || (code >= 97 && code <= 122)
    || (code >= 48 && code <= 57)
    || code === 95
    || code === 45
  );
}

function skipSpaces(text: string, index: number): number {
  let i = index;
  while (i < text.length && text.charCodeAt(i) === 32) i += 1;
  return i;
}

function skipHorizontalSpaces(text: string, index: number): number {
  let i = index;
  while (i < text.length) {
    const ch = text.charCodeAt(i);
    if (ch === 32 || ch === 9) i += 1;
    else break;
  }
  return i;
}

function readWord(text: string, start: number): { word: string; end: number } {
  let i = start;
  const len = text.length;
  while (i < len && isWordChar(text.charCodeAt(i))) i += 1;
  return { word: text.slice(start, i), end: i };
}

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

// --- JSON ---

export const MAX_STRUCTURED_JSON_CHARS = 200_000;

const TRUNCATED_JSON_OBJECT_RE = /^\{\s*"[^"\r\n]+"\s*:/;
const TRUNCATED_JSON_OBJ_ARRAY_RE = /^\[\s*\{\s*"[^"\r\n]+"\s*:/;
const TRUNCATED_JSON_ARRAY_RE = /^\[\s*(?:"[^"\r\n]*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null)\s*,/;
const TRUNCATED_JSON_NESTED_ARRAY_RE = /^\[\s*\[\s*(?:"[^"\r\n]*"|-?(?:0|[1-9]\d*)|true|false|null|\{|\[)/;

function hasOwnKey(obj: object): boolean {
  for (const _ in obj) return true;
  return false;
}

export function isStructuredJsonValue(parsed: unknown): boolean {
  if (Array.isArray(parsed)) {
    return parsed.length >= 2
      || (parsed.length === 1 && ((typeof parsed[0] === 'object' && parsed[0] !== null) || typeof parsed[0] === 'string'));
  }
  return typeof parsed === 'object' && parsed !== null && hasOwnKey(parsed);
}

export function parseStructuredJson(trimmed: string, maxChars = MAX_STRUCTURED_JSON_CHARS): unknown | undefined {
  const len = trimmed.length;
  if (len < 3 || len > maxChars) return undefined;
  const first = trimmed.charCodeAt(0);
  const last = trimmed.charCodeAt(len - 1);
  if (!((first === 123 && last === 125) || (first === 91 && last === 93))) return undefined;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return isStructuredJsonValue(parsed) ? parsed : undefined;
  } catch {
    return undefined;
  }
}

function isTruncatedJsonPrefix(sample: string): boolean {
  if (sample.charCodeAt(0) === 123) {
    return TRUNCATED_JSON_OBJECT_RE.test(sample);
  }
  return TRUNCATED_JSON_OBJ_ARRAY_RE.test(sample)
    || TRUNCATED_JSON_ARRAY_RE.test(sample)
    || TRUNCATED_JSON_NESTED_ARRAY_RE.test(sample);
}

function isJsonText(value: string, sample: string, summaryTruncated: boolean): boolean {
  if (parseStructuredJson(value, MAX_STRUCTURED_JSON_CHARS) !== undefined) return true;
  return summaryTruncated && isTruncatedJsonPrefix(sample);
}

// --- Token / Secret / JWT / Key ---

function parseJwtJsonSegment(segment: string): Record<string, unknown> | null {
  if (segment.length < 2 || segment.length % 4 === 1 || !BASE64URL_RE.test(segment)) return null;
  const normalized = segment.replace(/-/g, '+').replace(/_/g, '/');
  const padLen = (4 - (normalized.length % 4)) % 4;
  if (padLen === 3) return null;
  const padded = padLen ? `${normalized}${'='.repeat(padLen)}` : normalized;
  try {
    const binary = atob(padded);
    if (binary.length < 2) return null;
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
    const decoded = UTF8_STRICT_DECODER.decode(bytes);
    if (decoded.length < 2 || decoded.charCodeAt(0) !== 123) return null;
    const parsed: unknown = JSON.parse(decoded);
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return null;
    return parsed as Record<string, unknown>;
  } catch {
    return null;
  }
}

function isJwtToken(value: string, sample: string, summaryTruncated: boolean): boolean {
  if (summaryTruncated) {
    if (sample.length < 20 || !sample.startsWith('eyJ') || hasAnyWhitespace(sample)) return false;
    const dot1 = sample.indexOf('.');
    if (dot1 < 8 || dot1 > 256) return false;
    const header = parseJwtJsonSegment(sample.slice(0, dot1));
    if (!header || (typeof header.alg !== 'string' && typeof header.typ !== 'string')) return false;
    const dot2 = sample.indexOf('.', dot1 + 1);
    if (dot2 === -1) {
      const payload = sample.slice(dot1 + 1);
      return payload.length >= 8 && BASE64URL_RE.test(payload);
    }
    if (dot2 - dot1 - 1 < 8) return false;
    if (!BASE64URL_RE.test(sample.slice(dot1 + 1, dot2))) return false;
    if (sample.indexOf('.', dot2 + 1) !== -1) return false;
    const sig = sample.slice(dot2 + 1);
    return sig.length === 0 || BASE64URL_RE.test(sig);
  }

  if (
    value.length < 20
    || value.length > MAX_SMART_VISUAL_TEXT_CHARS
    || !value.startsWith('eyJ')
    || hasAnyWhitespace(value)
  ) {
    return false;
  }
  const dot1 = value.indexOf('.', 8);
  if (dot1 === -1) return false;
  const dot2 = value.indexOf('.', dot1 + 1);
  if (dot2 - dot1 - 1 < 8 || value.indexOf('.', dot2 + 1) !== -1) return false;
  const sig = value.slice(dot2 + 1);
  if (sig.length > 0 && !BASE64URL_RE.test(sig)) return false;
  const header = parseJwtJsonSegment(value.slice(0, dot1));
  if (!header || (typeof header.alg !== 'string' && typeof header.typ !== 'string')) return false;
  return parseJwtJsonSegment(value.slice(dot1 + 1, dot2)) !== null;
}

function isPemBlock(sample: string): boolean {
  if (!sample.startsWith('-----BEGIN ')) return false;
  const nl = sample.indexOf('\n');
  const firstLine = (nl === -1 ? sample : sample.slice(0, nl)).trimEnd();
  return firstLine.length >= 22 && firstLine.endsWith('-----');
}

const TOKEN_PREFIX_MIN_LEN: ReadonlyArray<readonly [prefix: string, minLen: number]> = [
  ['ghp_', 20],
  ['gho_', 20],
  ['ghu_', 20],
  ['ghs_', 20],
  ['ghr_', 20],
  ['github_pat_', 30],
  ['glpat-', 20],
  ['xoxb-', 20],
  ['xoxp-', 20],
  ['xoxa-', 20],
  ['xoxr-', 20],
  ['xoxs-', 20],
  ['sk_live_', 20],
  ['sk_test_', 20],
  ['pk_live_', 20],
  ['sk-', 24],
];

function isTokenByFirstWord(
  value: string,
  sample: string,
  word: string,
  wordEnd: number,
  summaryTruncated: boolean,
  skipJwt = false,
): boolean {
  if (!skipJwt && sample.startsWith('eyJ') && isJwtToken(value, sample, summaryTruncated)) return true;

  if (
    word === 'ssh-ed25519'
    || word === 'ssh-rsa'
    || word === 'ssh-dss'
    || word.startsWith('ecdsa-sha2-')
    || word.startsWith('sk-ssh-')
    || word.startsWith('sk-ecdsa-')
  ) {
    if (hasLineBreak(sample)) return false;
    const restStart = skipHorizontalSpaces(sample, wordEnd);
    return restStart > wordEnd && BASE64_PUBKEY_RE.test(sample.slice(restStart));
  }

  if (word === 'Bearer' || word === 'bearer') {
    if (hasLineBreak(sample)) return false;
    const restStart = skipHorizontalSpaces(sample, wordEnd);
    return restStart > wordEnd && BEARER_TOKEN_RE.test(sample.slice(restStart));
  }

  if (wordEnd !== sample.length) return false; // Single whitespace-free token only below.

  for (const [prefix, minLen] of TOKEN_PREFIX_MIN_LEN) {
    if (word.startsWith(prefix)) {
      return sample.length >= minLen && API_KEY_BODY_RE.test(sample);
    }
  }
  if (word.startsWith('AIza')) {
    return sample.length === 39 && API_KEY_BODY_RE.test(sample);
  }
  if (word.startsWith('AKIA') || word.startsWith('ASIA')) {
    return sample.length === 20 && /^[A-Z0-9]{20}$/.test(sample);
  }
  return false;
}

// --- Time / Timestamp / DateTime / Cron ---

function daysInCalendarMonth(year: number, month: number): number {
  if (month === 2) {
    return (year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0)) ? 29 : 28;
  }
  return month === 4 || month === 6 || month === 9 || month === 11 ? 30 : 31;
}

function isValidDateParts(year: number, month: number, day: number): boolean {
  return year >= 1970 && year <= 2100 && month >= 1 && month <= 12 && day >= 1 && day <= daysInCalendarMonth(year, month);
}

function isValidTimeParts(hour: number, minute: number, second: number): boolean {
  return hour >= 0 && hour <= 23 && minute >= 0 && minute <= 59 && second >= 0 && second <= 59;
}

function isValidTzOffset(token: string): boolean {
  const upper = token.toUpperCase();
  if (upper === 'Z' || upper === 'GMT' || upper === 'UTC') return true;
  const match = /^[+-](\d{2}):?(\d{2})$/.exec(token);
  if (!match) return false;
  const hours = Number(match[1]);
  const minutes = Number(match[2]);
  return hours <= 14 && minutes <= 59 && !(hours === 14 && minutes > 0);
}

function isUnixTimestampText(value: string): boolean {
  const len = value.length;
  if (len !== 10 && len !== 13) return false;
  for (let i = 0; i < len; i += 1) {
    const ch = value.charCodeAt(i);
    if (ch < 48 || ch > 57) return false;
  }
  const num = Number(value);
  const seconds = len === 10 ? num : num / 1000;
  return seconds >= MIN_UNIX_SECONDS && seconds <= MAX_UNIX_SECONDS;
}

function isDateTimeText(value: string): boolean {
  if (value.length < 10 || value.length > 64 || hasLineBreak(value)) return false;
  const c0 = value.charCodeAt(0);
  if (c0 >= 48 && c0 <= 57) {
    const iso = ISO_DATETIME_RE.exec(value);
    if (iso) {
      const year = Number(iso[1]);
      const month = Number(iso[2]);
      const day = Number(iso[3]);
      if (!isValidDateParts(year, month, day)) return false;
      if (iso[4] !== undefined) {
        const hour = Number(iso[4]);
        const minute = Number(iso[5]);
        const second = iso[6] !== undefined ? Number(iso[6]) : 0;
        if (!isValidTimeParts(hour, minute, second)) return false;
      }
      return iso[7] ? isValidTzOffset(iso[7]) : true;
    }

    const slash = SLASH_DATETIME_RE.exec(value);
    if (slash) {
      return isValidDateParts(Number(slash[1]), Number(slash[2]), Number(slash[3]))
        && isValidTimeParts(Number(slash[4]), Number(slash[5]), slash[6] !== undefined ? Number(slash[6]) : 0);
    }
  }

  const rfc = RFC2822_RE.exec(value);
  if (rfc) {
    const month = RFC2822_MONTHS[rfc[2].toLowerCase()];
    if (!month) return false;
    return isValidDateParts(Number(rfc[3]), month, Number(rfc[1]))
      && isValidTimeParts(Number(rfc[4]), Number(rfc[5]), rfc[6] !== undefined ? Number(rfc[6]) : 0)
      && isValidTzOffset(rfc[7]);
  }
  return false;
}

function parseCronAtom(token: string, min: number, max: number, aliases?: Record<string, number>): number {
  if (!token) return -1;
  if (aliases) {
    const alias = aliases[token.toLowerCase()];
    if (alias !== undefined) return alias;
  }
  if (token.length > 2) return -1;
  for (let i = 0; i < token.length; i += 1) {
    const ch = token.charCodeAt(i);
    if (ch < 48 || ch > 57) return -1;
  }
  const num = Number(token);
  return num >= min && num <= max ? num : -1;
}

// Returns a bitmask (for max <= 31) or 1 (non-zero valid sentinel for minute) or 0 (invalid).
function validateCronField(
  raw: string,
  min: number,
  max: number,
  aliases?: Record<string, number>,
  normalizeSevenToZero = false,
): number {
  if (!raw || raw.length > 48) return 0;
  const upperDefault = normalizeSevenToZero ? 6 : max;
  const maxStep = upperDefault - min + 1;
  const useBitmask = max <= 31;
  let mask = 0;
  let segCount = 0;
  let segStart = 0;

  while (segStart <= raw.length) {
    let segEnd = raw.indexOf(',', segStart);
    if (segEnd === -1) segEnd = raw.length;
    segCount += 1;
    if (segCount > 24 || segEnd === segStart) return 0;

    const seg = raw.slice(segStart, segEnd);
    const slashIdx = seg.indexOf('/');
    if (slashIdx !== -1 && seg.indexOf('/', slashIdx + 1) !== -1) return 0;
    const base = slashIdx === -1 ? seg : seg.slice(0, slashIdx);
    let step = 1;
    if (slashIdx !== -1) {
      const stepStr = seg.slice(slashIdx + 1);
      if (!/^[1-9]\d?$/.test(stepStr)) return 0;
      step = Number(stepStr);
      if (step < 1 || step > maxStep) return 0;
    }

    let start: number;
    let end: number;
    if (base === '*') {
      start = min;
      end = upperDefault;
    } else {
      const dashIdx = base.indexOf('-');
      if (dashIdx !== -1) {
        if (base.indexOf('-', dashIdx + 1) !== -1) return 0;
        const a = parseCronAtom(base.slice(0, dashIdx), min, max, aliases);
        const rightStr = base.slice(dashIdx + 1);
        let b = parseCronAtom(rightStr, min, max, aliases);
        if (a === -1 || b === -1) return 0;
        if (normalizeSevenToZero && b === 0 && a > 0 && rightStr.toLowerCase() === 'sun') {
          b = 7;
        }
        if (a > b) return 0;
        start = a;
        end = b;
      } else {
        const val = parseCronAtom(base, min, max, aliases);
        if (val === -1) return 0;
        start = val;
        end = slashIdx !== -1 ? upperDefault : val;
        if (start > end) {
          if (normalizeSevenToZero && start === 7 && slashIdx !== -1) start = 0;
          else return 0;
        }
      }
    }

    if (useBitmask) {
      for (let cur = start; cur <= end; cur += step) {
        const bit = normalizeSevenToZero && cur === 7 ? 0 : cur;
        mask |= (1 << bit);
      }
    } else {
      mask = 1;
    }

    if (segEnd === raw.length) break;
    segStart = segEnd + 1;
  }

  return mask;
}

function isCronText(value: string): boolean {
  if (value.length < 9 || value.length > 120 || hasLineBreak(value)) return false;
  const fields: string[] = [];
  let hasCronMarker = false;
  let i = 0;
  const len = value.length;

  while (i < len) {
    i = skipHorizontalSpaces(value, i);
    if (i >= len) break;
    if (fields.length === 5) return false;
    const start = i;
    while (i < len) {
      const ch = value.charCodeAt(i);
      if (ch === 32 || ch === 9) break;
      if (
        ch === 42 || ch === 47 || ch === 44 || ch === 45
        || (ch >= 65 && ch <= 90) || (ch >= 97 && ch <= 122)
      ) {
        hasCronMarker = true;
      }
      i += 1;
    }
    fields.push(value.slice(start, i));
  }

  if (fields.length !== 5 || !hasCronMarker) return false;
  const [f0, f1, f2, f3, f4] = fields;

  // Reject multiplication expressions such as "2 * 3 * 4".
  if (f1 === '*' && f3 === '*' && /^\d+$/.test(f0) && /^\d+$/.test(f2) && /^\d+$/.test(f4)) {
    return false;
  }

  if (!validateCronField(f0, 0, 59) || !validateCronField(f1, 0, 23)) return false;
  const domMask = validateCronField(f2, 1, 31);
  const monthMask = domMask ? validateCronField(f3, 1, 12, RFC2822_MONTHS) : 0;
  if (!monthMask || !validateCronField(f4, 0, 7, CRON_DOW_ALIASES, true)) return false;

  // Reachable calendar day check (when dom is constrained and dow is wildcard).
  if (f2 !== '*' && f4 === '*') {
    for (let m = 1; m <= 12; m += 1) {
      if ((monthMask & (1 << m)) === 0) continue;
      for (let d = 1; d <= MAX_DAYS_IN_MONTH[m]; d += 1) {
        if ((domMask & (1 << d)) !== 0) return true;
      }
    }
    return false;
  }

  return true;
}

// --- Terminal / CLI ---

function isTerminalCommand(sample: string, cmd: string, cmdEnd: number): boolean {
  if (!CLI_ALL_COMMANDS.has(cmd) || sample.charCodeAt(cmdEnd) !== 32) return false;
  const argStart = skipSpaces(sample, cmdEnd);
  if (argStart >= sample.length) return false;

  if (cmd === 'npx') {
    const ch = sample.charCodeAt(argStart);
    return ch > 32;
  }

  const next = readWord(sample, argStart);
  if (cmd === 'git') return CLI_GIT_SUBS.has(next.word) && (next.end === sample.length || !isWordChar(sample.charCodeAt(next.end)));
  if (CLI_JS_PM.has(cmd)) return CLI_JS_PM_SUBS.has(next.word);
  if (cmd === 'cargo') return CLI_CARGO_SUBS.has(next.word);
  if (cmd === 'go') return CLI_GO_SUBS.has(next.word);
  if (cmd === 'docker') {
    if (next.word === 'compose') {
      if (next.end === sample.length) return true;
      if (sample.charCodeAt(next.end) !== 32) return false;
      const subStart = skipSpaces(sample, next.end);
      if (subStart >= sample.length) return true;
      const sub = readWord(sample, subStart);
      return CLI_DOCKER_SUBS.has(sub.word);
    }
    return CLI_DOCKER_SUBS.has(next.word);
  }
  if (CLI_OPS_TOOLS.has(cmd) && CLI_OPS_SUBS.has(next.word)) return true;

  const rest = sample.slice(argStart);
  if (cmd === 'chmod' && /^[0-7]{3,4}(?:\s|$)/.test(rest)) return true;
  if (CLI_FLAG_TOOLS.has(cmd) && CLI_FLAG_ARG_RE.test(rest)) return true;
  if (CLI_FS_TOOLS.has(cmd) && CLI_FS_ARG_RE.test(rest)) return true;
  return false;
}

function tryMatchTerminal(sample: string): boolean {
  let pos = 0;
  if (sample.charCodeAt(0) === 36) { // '$'
    if (sample.charCodeAt(1) !== 32) return false;
    pos = skipSpaces(sample, 1);
    if (pos >= sample.length) return false;
  }
  let first = readWord(sample, pos);
  if (first.word === 'sudo') {
    if (sample.charCodeAt(first.end) !== 32) return false;
    const afterSudo = skipSpaces(sample, first.end);
    if (afterSudo >= sample.length) return false;
    first = readWord(sample, afterSudo);
  }
  return first.word.length > 0 && isTerminalCommand(sample, first.word, first.end);
}

// --- SQL ---

function isSqlText(sample: string, firstWordLower: string, wordEnd: number): boolean {
  if (!SQL_FIRST_WORDS.has(firstWordLower) || wordEnd >= sample.length) return false;
  const sep = sample.charCodeAt(wordEnd);
  if (sep !== 32 && sep !== 10 && sep !== 13) return false;
  const rest = sample.slice(wordEnd);
  if (firstWordLower === 'select') return /\bFROM\b/i.test(rest);
  if (firstWordLower === 'insert') return /^\s+INTO\b/i.test(rest);
  if (firstWordLower === 'update') return /^\s+\S+\s+SET\b/i.test(rest);
  if (firstWordLower === 'delete') return /^\s+FROM\b/i.test(rest);
  if (firstWordLower === 'create') return /^\s+(?:OR\s+REPLACE\s+)?(?:TABLE|INDEX|VIEW|FUNCTION|TRIGGER)\b/i.test(rest);
  if (firstWordLower === 'alter') return /^\s+TABLE\b/i.test(rest);
  if (firstWordLower === 'drop') return /^\s+(?:TABLE|INDEX|VIEW)\b/i.test(rest);
  if (firstWordLower === 'with') return /^\s+[A-Za-z_][A-Za-z0-9_]*\s+AS\s*\(/i.test(rest);
  return false;
}

// --- Generic Code / Markup / Multiline Heuristic ---

function isHtmlMarkup(sample: string): boolean {
  return HTML_START_RE.test(sample)
    && (
      /<\/[A-Za-z]/.test(sample)
      || /\/>/.test(sample)
      || /^<!DOCTYPE\b|^<\?xml\b/i.test(sample)
      || /\s[A-Za-z_:][\w:.-]*\s*=\s*["']/.test(sample)
    );
}

function isCodeLikeLine(line: string, trimmed: string): boolean {
  if (COMMENT_LINE_RE.test(trimmed)) return true;
  if (PROSE_PUNCT_RE.test(trimmed) && !QUOTE_RE.test(trimmed)) return false;
  if (CODE_KEYWORD_START_RE.test(trimmed)) return true;
  const lastChar = trimmed.charCodeAt(trimmed.length - 1);
  if (lastChar === 123 || lastChar === 125 || lastChar === 59) return true; // '{', '}', ';'
  if (lastChar === 41 && /[A-Za-z0-9_$\]]\([^)]*\)$/.test(trimmed)) return true; // ')'
  if (/(?:=>|->|===|!==|\&\&|\|\|)/.test(trimmed)) return true;
  if (/^[A-Za-z_$.[\]0-9]+\s*(?::=|=)\s*\S/.test(trimmed)) return true;
  if (/^(?:  +|\t)\S/.test(line) && (/[{}();=]/.test(trimmed) || /\b[A-Za-z_$]\w*\([^)\n]*\)/.test(trimmed))) return true;
  return false;
}

function isProseLine(trimmed: string): boolean {
  if (/^(?:\/\/|\/\*|\*|#)/.test(trimmed)) return false;
  if (PROSE_PUNCT_RE.test(trimmed) && !QUOTE_RE.test(trimmed)) return true;
  if (/[\u4e00-\u9fff]{4,}/.test(trimmed) && !QUOTE_RE.test(trimmed) && !/[{};=]/.test(trimmed)) return true;
  if (/[A-Za-z\u4e00-\u9fff]/.test(trimmed) && !/[{};=<>]|=>|->|::/.test(trimmed)) {
    let words = 0;
    let inWord = false;
    for (let i = 0; i < trimmed.length; i += 1) {
      const ch = trimmed.charCodeAt(i);
      const ws = ch <= 32;
      if (!ws && !inWord) {
        words += 1;
        if (words >= 4) return true;
        inWord = true;
      } else if (ws) {
        inWord = false;
      }
    }
  }
  return false;
}

// Single-pass zero-array-allocation multiline code heuristic (capped at 40 non-empty lines).
function isMultilineCode(sample: string): boolean {
  let nonEmptyLines = 0;
  let codeLikeLines = 0;
  let proseLines = 0;

  let indented = 0;
  let hasIndentedEndPunct = false;
  let hasKeyValueColon = false;
  let hasOpenBraceEnd = false;
  let hasCloseBraceLine = false;
  let semicolonEnds = 0;
  let hasCommentLine = false;

  let pos = 0;
  const len = sample.length;
  while (pos <= len && nonEmptyLines < MAX_MULTILINE_SCAN) {
    let nl = sample.indexOf('\n', pos);
    if (nl === -1) nl = len;
    const rawEnd = nl > pos && sample.charCodeAt(nl - 1) === 13 ? nl - 1 : nl;
    const line = sample.slice(pos, rawEnd);
    pos = nl + 1;

    const trimmed = line.trim();
    if (!trimmed) continue;

    nonEmptyLines += 1;
    if (isProseLine(trimmed)) {
      proseLines += 1;
      // Since nonEmptyLines is capped at MAX_MULTILINE_SCAN, proseLines * 4 >= cap guarantees rejection.
      if (proseLines * 4 >= MAX_MULTILINE_SCAN) return false;
    }
    if (isCodeLikeLine(line, trimmed)) codeLikeLines += 1;

    const firstCh = line.charCodeAt(0);
    if (firstCh === 9 || (firstCh === 32 && line.charCodeAt(1) === 32)) {
      indented += 1;
    }
    const lastCh = trimmed.charCodeAt(trimmed.length - 1);
    if (lastCh === 123 || lastCh === 125 || lastCh === 40 || lastCh === 41 || lastCh === 59) {
      hasIndentedEndPunct = true;
    }
    if (!hasKeyValueColon && /:\s*\S/.test(trimmed)) hasKeyValueColon = true;
    if (lastCh === 123) hasOpenBraceEnd = true;
    if (!hasCloseBraceLine && /^\}[;,]?$/.test(trimmed)) hasCloseBraceLine = true;
    if (lastCh === 59) semicolonEnds += 1;
    if (!hasCommentLine && (trimmed.startsWith('//') || trimmed.startsWith('/*') || trimmed.startsWith('*/'))) {
      hasCommentLine = true;
    }
  }

  if (nonEmptyLines < 2) return false;
  if (codeLikeLines * 2 < nonEmptyLines || proseLines * 4 >= nonEmptyLines) {
    return false;
  }

  let signals = 0;
  if (indented >= 1 && (hasIndentedEndPunct || (indented >= 2 && hasKeyValueColon))) signals += 1;
  if (hasOpenBraceEnd && hasCloseBraceLine) signals += 1;
  if (semicolonEnds >= 2) signals += 1;
  if (/(?:=>|->|::|===|!==|\&\&|\|\|)/.test(sample)) signals += 1;
  if (hasCommentLine) signals += 1;
  if (/\b[A-Za-z_$]\w*\([^)\n]*\)\s*(?:\{|;|\.)/.test(sample)) signals += 1;
  return signals >= 2;
}

// --- Extra visual classifiers (filePath / imageData / number / curl / base64 / table / markdown) ---

const MAX_LOCAL_PATH_CHARS = 4096;
const MAX_SMART_VISUAL_TEXT_CHARS = 200_000;
const PATH_CONTROL_RE = /[\x00-\x1f\x7f\u2028\u2029]/;
const REGEX_LITERAL_META_RE = /[\^$[\]()|\\+*?]/;
const WINDOWS_RESERVED_NAMES = new Set([
  'CON', 'PRN', 'AUX', 'NUL',
  'COM1', 'COM2', 'COM3', 'COM4', 'COM5', 'COM6', 'COM7', 'COM8', 'COM9',
  'LPT1', 'LPT2', 'LPT3', 'LPT4', 'LPT5', 'LPT6', 'LPT7', 'LPT8', 'LPT9',
]);
const HEX_NUM_RE = /^0[xX][0-9a-fA-F](?:_?[0-9a-fA-F]){0,15}$/;
const BIN_NUM_RE = /^0[bB][01](?:_?[01]){0,63}$/;
const OCT_NUM_RE = /^0[oO][0-7](?:_?[0-7]){0,21}$/;
const CLASSIC_OCT_PERM_RE = /^0[0-7]{3}$/;
const IMAGE_DATA_URI_PREFIX_RE = /^data:image\/(?:png|jpe?g|gif|webp|svg\+xml|avif|bmp|x-icon|vnd\.microsoft\.icon|ico)(?:;[a-z0-9.+-]+=[a-z0-9.+-]+)*(?:;base64)?,/i;
const IMAGE_DATA_BASE64_BODY_RE = /^[A-Za-z0-9+/]+={0,2}$/;
const TRUNCATED_CURL_URL_RE = /https?:\/\/[^\s'"`]+/i;
const TRUNCATED_CURL_SIGNAL_RE = /(?:^|\s)(?:-[XHdFGIAebu]|--(?:request|header|data(?:-(?:raw|binary|ascii|urlencode))?|json|form(?:-string)?|head|get|user(?:-agent)?|referer|cookie|oauth2-bearer))(?:\s|=|$)/;
const TRUNCATED_FENCE_OPEN_RE = /^[ \t]{0,3}(?:`{3,}|~{3,})[ \t]*[^\s`~]*[ \t]*\r?\n\S/;
const DECODED_BASE64_CONTROL_RE = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\ufffd]/;
const UTF8_STRICT_DECODER = new TextDecoder('utf-8', { fatal: true });

function isSafeWindowsDrivePath(drivePath: string): boolean {
  if (drivePath.length < 3 || !/^[A-Za-z]:[\\/]/.test(drivePath)) return false;
  const rest = drivePath.slice(2);
  if (rest.includes(':')) return false;
  for (const segment of rest.split(/[\\/]/)) {
    if (!segment) continue;
    const stem = segment.split('.')[0].replace(/[ .]+$/, '').toUpperCase();
    if (stem && WINDOWS_RESERVED_NAMES.has(stem)) return false;
  }
  return true;
}

function isLocalFilePathText(value: string): boolean {
  if (value.length < 2 || value.length > MAX_LOCAL_PATH_CHARS + 2 || hasLineBreak(value) || PATH_CONTROL_RE.test(value)) {
    return false;
  }
  let unquoted = value;
  const first = value[0];
  const last = value[value.length - 1];
  if ((first === '"' && last === '"') || (first === '\'' && last === '\'')) {
    const inner = value.slice(1, -1);
    if (inner.includes(first)) return false;
    unquoted = inner.trim();
  }
  if (unquoted.length < 2 || unquoted.length > MAX_LOCAL_PATH_CHARS) return false;

  const c0 = unquoted.charCodeAt(0);
  if (c0 === 126) { // '~'
    const c1 = unquoted.charCodeAt(1);
    return c1 === 47 || c1 === 92; // '~/' or '~\'
  }
  if (c0 === 47) { // '/'
    if (unquoted.charCodeAt(1) === 47) return false; // '//'
    if (unquoted === '/dev' || unquoted.startsWith('/dev/')) return false;
    // Avoid matching regex literals such as `/^[a-z]+$/gi`.
    const lastSlash = unquoted.lastIndexOf('/');
    if (lastSlash > 1 && /^[dgimsuvy]*$/.test(unquoted.slice(lastSlash + 1))) {
      const body = unquoted.slice(1, lastSlash);
      if (REGEX_LITERAL_META_RE.test(body)) return false;
    }
    return true;
  }
  if (c0 === 92) { // '\\'
    if (unquoted.startsWith('\\\\?\\')) {
      return isSafeWindowsDrivePath(unquoted.slice(4));
    }
    return false; // Reject UNC shares like `\\server\share`.
  }
  if (((c0 >= 65 && c0 <= 90) || (c0 >= 97 && c0 <= 122)) && unquoted.charCodeAt(1) === 58) {
    return isSafeWindowsDrivePath(unquoted);
  }
  return false;
}

function isNumericLiteralText(value: string): boolean {
  if (value.length < 3 || value.length > 96 || value.charCodeAt(0) !== 48 || hasLineBreak(value)) {
    return false;
  }
  const c1 = value.charCodeAt(1);
  if (c1 === 120 || c1 === 88) return HEX_NUM_RE.test(value);
  if (c1 === 98 || c1 === 66) return BIN_NUM_RE.test(value);
  if (c1 === 111 || c1 === 79) return OCT_NUM_RE.test(value);
  return CLASSIC_OCT_PERM_RE.test(value);
}

function stripLeadingSvgProlog(raw: string): string {
  let rest = raw.trimStart();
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
  return rest;
}

function stripTrailingHtmlComments(raw: string): string {
  let rest = raw.trimEnd();
  while (rest.endsWith('-->')) {
    const start = rest.lastIndexOf('<!--');
    if (start === -1) break;
    rest = rest.slice(0, start).trimEnd();
  }
  return rest;
}

function isInlineSvgText(value: string, sample: string, summaryTruncated: boolean): boolean {
  const head = stripLeadingSvgProlog(sample);
  if (!/^<svg(?=[\s>])/i.test(head)) return false;
  if (summaryTruncated) return true;
  if (value.length > MAX_SMART_VISUAL_TEXT_CHARS || head.indexOf('>') === -1) return false;
  const tail = stripTrailingHtmlComments(value);
  return tail.length >= 11 && tail.slice(-6).toLowerCase() === '</svg>';
}

function isImageDataUriText(value: string, sample: string, summaryTruncated: boolean): boolean {
  if (sample.length < 15) return false;
  const match = IMAGE_DATA_URI_PREFIX_RE.exec(sample);
  if (!match) return false;
  const prefix = match[0];
  const lowerPrefix = prefix.toLowerCase();
  const isBase64 = lowerPrefix.endsWith(';base64,');
  const isSvg = lowerPrefix.startsWith('data:image/svg+xml');
  if (summaryTruncated) {
    return sample.length > prefix.length;
  }
  if (value.length > MAX_SMART_VISUAL_TEXT_CHARS) return false;
  const payload = value.slice(prefix.length);
  if (!payload) return false;
  if (isBase64) {
    const clean = /\s/.test(payload) ? payload.replace(/\s+/g, '') : payload;
    return clean.length >= 8 && clean.length % 4 !== 1 && IMAGE_DATA_BASE64_BODY_RE.test(clean);
  }
  if (!isSvg) return false;
  let decoded = payload;
  try {
    decoded = decodeURIComponent(payload);
  } catch {
    // Allow unencoded inline SVG in data:image/svg+xml,...
  }
  return isInlineSvgText(decoded, decoded.slice(0, MAX_SAMPLE_CHARS), false);
}

function isCurlCommandText(value: string, sample: string, summaryTruncated: boolean): boolean {
  if (!summaryTruncated) {
    return parseSmartCurl(value) !== null;
  }
  const normalizedSample = stripShellPrompt(sample);
  if (parseSmartCurl(normalizedSample) !== null) return true;
  const urlMatch = TRUNCATED_CURL_URL_RE.exec(normalizedSample);
  if (!urlMatch) return false;
  return urlMatch[0].includes('?') || TRUNCATED_CURL_SIGNAL_RE.test(normalizedSample);
}

function isStrictReadableDecodedText(text: string): boolean {
  if (text.length < 3 || DECODED_BASE64_CONTROL_RE.test(text)) return false;
  let readable = 0;
  let total = 0;
  for (const ch of text) {
    total += 1;
    const code = ch.codePointAt(0)!;
    if (
      code === 0x09 || code === 0x0a || code === 0x0d
      || (code >= 0x20 && code <= 0x7e)
      || (code >= 0x00a0 && code <= 0x024f)
      || (code >= 0x2000 && code <= 0x206f)
      || (code >= 0x3000 && code <= 0x30ff)
      || (code >= 0x4e00 && code <= 0x9fff)
      || (code >= 0xac00 && code <= 0xd7af)
      || (code >= 0xff00 && code <= 0xffef)
      || (code >= 0x1f300 && code <= 0x1faff)
    ) {
      readable += 1;
    }
  }
  return total > 0 && readable / total >= 0.9;
}

export function decodeSmartBase64Text(trimmed: string): string | null {
  if (
    trimmed.length < 8
    || trimmed.length > MAX_SMART_VISUAL_TEXT_CHARS
    || trimmed.indexOf(' ') !== -1
    || trimmed.indexOf('\t') !== -1
  ) {
    return null;
  }
  const compact = hasLineBreak(trimmed) ? trimmed.replace(/[\r\n]+/g, '') : trimmed;
  const len = compact.length;
  if (len < 8 || len % 4 === 1) return null;

  let bodyEnd = len;
  if (compact.charCodeAt(bodyEnd - 1) === 61) bodyEnd -= 1;
  if (bodyEnd > 0 && compact.charCodeAt(bodyEnd - 1) === 61) bodyEnd -= 1;
  if (bodyEnd === 0) return null;

  let hasStandardOnly = false;
  let hasUrlSafeOnly = false;
  let allHex = true;
  let allLower = true;
  let allUpper = true;
  for (let i = 0; i < bodyEnd; i += 1) {
    const c = compact.charCodeAt(i);
    if (c >= 65 && c <= 90) {
      allLower = false;
      if (c > 70) allHex = false;
    } else if (c >= 97 && c <= 122) {
      allUpper = false;
      if (c > 102) allHex = false;
    } else if (c >= 48 && c <= 57) {
      allLower = false;
      allUpper = false;
    } else if (c === 43 || c === 47) {
      hasStandardOnly = true;
      allHex = false;
      allLower = false;
      allUpper = false;
    } else if (c === 45 || c === 95) {
      hasUrlSafeOnly = true;
      allHex = false;
      allLower = false;
      allUpper = false;
    } else {
      return null;
    }
  }
  if (hasStandardOnly && hasUrlSafeOnly) return null;

  const isUrlSafe = hasUrlSafeOnly;
  const padded = bodyEnd < len;
  if (!padded) {
    if (len < 16 || allHex || allLower || allUpper) return null;
    if (hasUrlSafeOnly && /^[a-z0-9]+(?:[-_][a-z0-9]+)+$/.test(compact)) return null;
  }

  const normalized = isUrlSafe ? compact.replace(/-/g, '+').replace(/_/g, '/') : compact;
  const padLen = (4 - (normalized.length % 4)) % 4;
  if (padLen === 3) return null;
  const b64 = padLen ? `${normalized}${'='.repeat(padLen)}` : normalized;
  let binary: string;
  try {
    binary = atob(b64);
  } catch {
    return null;
  }
  if (binary.length < 3) return null;
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  let decoded: string;
  try {
    decoded = UTF8_STRICT_DECODER.decode(bytes);
  } catch {
    return null;
  }
  if (!decoded || decoded === trimmed || !isStrictReadableDecodedText(decoded)) return null;
  return decoded;
}

function isTableText(value: string, sample: string, summaryTruncated: boolean): boolean {
  if (sample.indexOf('\t') === -1 && sample.indexOf(',') === -1) return false;
  if (!summaryTruncated) {
    return value.length <= MAX_SMART_TABLE_CHARS && parseSmartTable(value) !== null;
  }
  const lastNl = sample.lastIndexOf('\n');
  if (lastNl === -1) {
    return sample.indexOf('\t') !== -1 && parseSmartTable(sample) !== null;
  }
  const completePrefix = sample.slice(0, lastNl);
  if (completePrefix.indexOf('\n') !== -1) {
    return parseSmartTable(completePrefix) !== null;
  }
  return completePrefix.indexOf('\t') !== -1
    && sample.indexOf('\t', lastNl + 1) !== -1
    && parseSmartTable(completePrefix) !== null;
}

function isMarkdownText(value: string, sample: string, summaryTruncated: boolean): boolean {
  if (!summaryTruncated) {
    return parseSmartMarkdown(value) !== null;
  }
  return parseSmartMarkdown(sample) !== null || TRUNCATED_FENCE_OPEN_RE.test(sample);
}

function classifyStructuredFallback(
  value: string,
  sample: string,
  multiline: boolean,
  summaryTruncated: boolean,
  rawTableInput?: string,
  skipStructured = false,
): PlainTextVisualKind {
  if (!skipStructured) {
    const tableValue = rawTableInput ?? value;
    const tableSample = tableValue === value
      ? sample
      : (tableValue.length > MAX_SAMPLE_CHARS ? tableValue.slice(0, MAX_SAMPLE_CHARS) : tableValue);
    if (isTableText(tableValue, tableSample, summaryTruncated)) return 'table';
    if (isMarkdownText(value, sample, summaryTruncated)) return 'markdown';
  }
  return multiline && isMultilineCode(sample) ? 'code' : 'plain';
}

// --- Unified O(1)-dispatched classifier ---

function startsWithLocalFilePath(
  value: string,
  sample: string,
  c0: number,
  multiline: boolean,
): boolean {
  return !multiline
    && (c0 === 47 || c0 === 126 || c0 === 92 || c0 === 34 || c0 === 39
      || (((c0 >= 65 && c0 <= 90) || (c0 >= 97 && c0 <= 122)) && sample.charCodeAt(1) === 58))
    && isLocalFilePathText(value);
}

export function hasPriorityNonStructuredPrefix(trimmed: string): boolean {
  const len = trimmed.length;
  if (len < 2) return false;

  const sample = len > MAX_SAMPLE_CHARS ? trimmed.slice(0, MAX_SAMPLE_CHARS) : trimmed;
  const c0 = sample.charCodeAt(0);
  const multiline = sample.indexOf('\n') !== -1;

  if (startsWithLocalFilePath(trimmed, sample, c0, multiline)) {
    return true;
  }

  if (len < 3) return false;
  if (c0 === 91) return !multiline && SINGLE_LINE_CSS_RE.test(sample);
  if (c0 === 60) return isHtmlMarkup(sample);
  if (c0 === 35) {
    return sample.charCodeAt(1) === 33
      || (sample.startsWith('#include') && CODE_START_RE.test(sample))
      || (!multiline && SINGLE_LINE_CSS_RE.test(sample));
  }
  if (c0 === 45) return isPemBlock(sample);
  if (c0 === 46 || c0 === 64 || c0 === 58) {
    return (c0 === 64 && CODE_START_RE.test(sample)) || (!multiline && SINGLE_LINE_CSS_RE.test(sample));
  }
  if (c0 === 36) return tryMatchTerminal(sample);

  if ((c0 >= 65 && c0 <= 90) || (c0 >= 97 && c0 <= 122)) {
    const { word, end } = readWord(sample, 0);
    const lowerWord = word.toLowerCase();
    if (isTokenByFirstWord(trimmed, sample, word, end, false, true)) return true;
    if ((word === 'sudo' || CLI_ALL_COMMANDS.has(word)) && tryMatchTerminal(sample)) return true;
    if (SQL_FIRST_WORDS.has(lowerWord) && isSqlText(sample, lowerWord, end)) return true;
    if (sample.charCodeAt(end) !== 9 && CODE_START_WORDS.has(word) && CODE_START_RE.test(sample)) return true;
    if (!multiline && sample.indexOf('{') !== -1 && SINGLE_LINE_CSS_RE.test(sample)) return true;
  }

  return false;
}

export function classifyPlainTextKind(
  value: string,
  summaryTruncated = false,
  options?: { skipJson?: boolean; skipStructured?: boolean; rawTableInput?: string },
): PlainTextVisualKind {
  const rawTableInput = options?.rawTableInput;
  const skipStructured = options?.skipStructured ?? false;
  const len = value.length;
  if (len < 2) return 'plain';

  const sample = len > MAX_SAMPLE_CHARS ? value.slice(0, MAX_SAMPLE_CHARS) : value;
  const c0 = sample.charCodeAt(0);
  const multiline = sample.indexOf('\n') !== -1;

  // 0. Local file paths ('/', '~/', '~\', 'C:\', 'C:/', '\\?\C:\', or symmetrically quoted)
  if (startsWithLocalFilePath(value, sample, c0, multiline)) {
    return 'filePath';
  }

  if (len < 3) return 'plain';

  // 1. JSON ('{' or '[') or attribute-selector CSS ('[attr] { ... }')
  if (c0 === 123 || c0 === 91) {
    if (!options?.skipJson && isJsonText(value, sample, summaryTruncated)) return 'json';
    if (c0 === 91 && !multiline && SINGLE_LINE_CSS_RE.test(sample)) return 'code';
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 2. Inline SVG / HTML / XML ('<')
  if (c0 === 60) {
    if (isInlineSvgText(value, sample, summaryTruncated)) return 'imageData';
    if (isHtmlMarkup(sample)) return 'code';
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 3. Shebang / #include / #id CSS / Markdown heading ('#')
  if (c0 === 35) {
    if (sample.charCodeAt(1) === 33) return 'terminal'; // '#!'
    if (sample.startsWith('#include') && CODE_START_RE.test(sample)) return 'code';
    if (!multiline && SINGLE_LINE_CSS_RE.test(sample)) return 'code';
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 4. PEM block / negative math / Markdown list ('-')
  if (c0 === 45) {
    if (isPemBlock(sample)) return 'token';
    if (!multiline && !summaryTruncated && parseSmartMath(value) !== null) return 'math';
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 5. Numeric, '*', '(', '+' start -> time / number / ip / id / math / base64
  if ((c0 >= 48 && c0 <= 57) || c0 === 42 || c0 === 40 || c0 === 43) {
    if (!multiline && !summaryTruncated) {
      if ((c0 >= 48 && c0 <= 57) || c0 === 42) {
        if (c0 !== 42 && isUnixTimestampText(value)) return 'time';
        if (c0 !== 42 && isDateTimeText(value)) return 'time';
        if (isCronText(value)) return 'time';
      }
      if (c0 === 48 && isNumericLiteralText(value)) return 'number';
      if (c0 >= 48 && c0 <= 57 && isIpv4OrCidr(value)) return 'ip';
      if (c0 >= 48 && c0 <= 57 && len >= 24 && len <= 52 && parseSmartId(value) !== null) return 'id';
      if (c0 !== 42 && parseSmartMath(value) !== null) return 'math';
      if (c0 >= 48 && c0 <= 57 && !skipStructured && decodeSmartBase64Text(value) !== null) return 'decoded';
    } else if (c0 >= 48 && c0 <= 57 && !summaryTruncated && !skipStructured && decodeSmartBase64Text(value) !== null) {
      return 'decoded';
    }
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 6. CSS selector / at-rule / leading decimal math ('.', '@', ':')
  if (c0 === 46 || c0 === 64 || c0 === 58) {
    if (c0 === 64 && CODE_START_RE.test(sample)) return 'code';
    if (!multiline && SINGLE_LINE_CSS_RE.test(sample)) return 'code';
    if (c0 === 46 && !multiline && !summaryTruncated && parseSmartMath(value) !== null) return 'math';
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 7. Non-ASCII start (e.g. CJK prose / CJK table / CJK markdown)
  if (c0 >= 0x80) {
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 8. '$' shell prompt prefix (including '$ curl ...')
  if (c0 === 36) {
    if (sample.charCodeAt(1) === 32) {
      const afterDollar = skipSpaces(sample, 1);
      if (afterDollar < sample.length) {
        const cmd = readWord(sample, afterDollar).word.toLowerCase();
        if ((cmd === 'curl' || cmd === 'curl.exe') && isCurlCommandText(value, sample, summaryTruncated)) {
          return 'curl';
        }
      }
      if (tryMatchTerminal(sample)) return 'terminal';
    }
    return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
  }

  // 9. ASCII letter start -> O(1) first-word dispatch
  if ((c0 >= 65 && c0 <= 90) || (c0 >= 97 && c0 <= 122)) {
    // 9a. Image data URI ('data:image/...')
    if ((c0 === 100 || c0 === 68) && isImageDataUriText(value, sample, summaryTruncated)) {
      return 'imageData';
    }

    // 9a'. FTP / FTPS transfer URL ('ftp://...' or 'ftps://...')
    if ((c0 === 102 || c0 === 70) && isClipboardFtpUrlTrimmed(value, summaryTruncated)) {
      return 'ftp';
    }

    const { word, end } = readWord(sample, 0);
    const lowerWord = word.toLowerCase();

    // 9b. Token / JWT / SSH / Bearer / API key
    if (isTokenByFirstWord(value, sample, word, end, summaryTruncated)) return 'token';

    // 9c. Structured cURL HTTP request (bare `curl https://...` falls through to terminal)
    if (lowerWord === 'curl' && isCurlCommandText(value, sample, summaryTruncated)) {
      return 'curl';
    }

    // 9d. Terminal / CLI (including 'sudo ...' and 'chmod ...')
    if (word === 'sudo' || CLI_ALL_COMMANDS.has(word)) {
      if (tryMatchTerminal(sample)) return 'terminal';
    }

    // 9e. SQL
    if (SQL_FIRST_WORDS.has(lowerWord) && isSqlText(sample, lowerWord, end)) {
      return 'sql';
    }

    // 9f. RFC 2822 weekday date ("Mon, 03 Dec 2026 ...")
    if (!multiline && !summaryTruncated && RFC2822_WEEKDAYS.has(lowerWord) && isDateTimeText(value)) {
      return 'time';
    }

    // 9g. Identifiers starting with ASCII letters (UUID / urn:uuid: / ObjectId("...") / hex ObjectId)
    if (!multiline && !summaryTruncated && len >= 24 && len <= 52 && parseSmartId(value) !== null) {
      return 'id';
    }

    // 9h. Code start declarations
    if (sample.charCodeAt(end) !== 9 && CODE_START_WORDS.has(word) && CODE_START_RE.test(sample)) {
      return 'code';
    }

    // 9i. Single-line CSS element selector (e.g. "div { color: red; }")
    if (!multiline && sample.indexOf('{') !== -1 && SINGLE_LINE_CSS_RE.test(sample)) {
      return 'code';
    }

    // 9j. Decodable Base64 text
    if (!summaryTruncated && !skipStructured && decodeSmartBase64Text(value) !== null) {
      return 'decoded';
    }
  }

  // 10. Structured fallback (table / markdown / multiline code)
  return classifyStructuredFallback(value, sample, multiline, summaryTruncated, rawTableInput, skipStructured);
}

export function isCodeText(value: string): boolean {
  const kind = classifyPlainTextKind(value);
  return kind === 'code' || kind === 'json' || kind === 'terminal' || kind === 'sql' || kind === 'curl';
}

const TRANSLATABLE_TEXT_KINDS: ReadonlySet<RecognizedText['kind']> = new Set([
  'plain',
  'markdown',
  'table',
]);

export function isTranslatableTextKind(kind: RecognizedText['kind'] | null | undefined): boolean {
  return kind != null && TRANSLATABLE_TEXT_KINDS.has(kind);
}

export function recognizeClipboardText(raw: string, summaryTruncated = false): TextRecognitionResult {
  const { leading, trimmed, trailing } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return { leading, trimmed, trailing, match: { kind: 'plain' } };

  // Links and emails are always single whitespace-free tokens <= 4096 UTF-16 units.
  if (trimmed.length <= 4096 && !hasAnyWhitespace(trimmed)) {
    const link = parseClipboardLinkTrimmed(trimmed);
    if (link) {
      return {
        leading,
        trimmed,
        trailing,
        match: {
          kind: 'link',
          prefix: link.prefix,
          host: link.host,
          rest: link.rest,
          canonicalHost: link.canonicalHost,
          httpPreviewable: link.httpPreviewable,
        },
      };
    }
    const email = parseClipboardEmailTrimmed(trimmed);
    if (email) {
      return {
        leading,
        trimmed,
        trailing,
        match: {
          kind: 'email',
          prefix: email.prefix,
          local: email.local,
          domain: email.domain,
        },
      };
    }
  }

  const color = parseClipboardColorTrimmed(trimmed);
  if (color) return { leading, trimmed, trailing, match: color };
  const plainKind = classifyPlainTextKind(trimmed, summaryTruncated, { rawTableInput: raw });
  return { leading, trimmed, trailing, match: { kind: plainKind } };
}
