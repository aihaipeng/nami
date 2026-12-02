import {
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
  | 'time';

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
  | { kind: 'time' };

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

function isValidJwtHeader(segment: string): boolean {
  if (segment.length < 8 || segment.length > 256 || !BASE64URL_RE.test(segment)) return false;
  const normalized = segment.replace(/-/g, '+').replace(/_/g, '/');
  const padLen = (4 - (normalized.length % 4)) % 4;
  if (padLen === 3) return false;
  const padded = padLen ? `${normalized}${'='.repeat(padLen)}` : normalized;
  try {
    const decoded = atob(padded);
    if (decoded.length < 6 || decoded.charCodeAt(0) !== 123) return false;
    const parsed: unknown = JSON.parse(decoded);
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return false;
    const record = parsed as Record<string, unknown>;
    return typeof record.alg === 'string' || typeof record.typ === 'string';
  } catch {
    return false;
  }
}

function isJwtToken(sample: string, summaryTruncated: boolean): boolean {
  if (sample.length < 20 || !sample.startsWith('eyJ') || hasAnyWhitespace(sample)) return false;
  const dot1 = sample.indexOf('.');
  if (dot1 < 8 || dot1 > 256) return false;
  if (!isValidJwtHeader(sample.slice(0, dot1))) return false;
  const dot2 = sample.indexOf('.', dot1 + 1);
  if (dot2 === -1) {
    if (!summaryTruncated) return false;
    const payload = sample.slice(dot1 + 1);
    return payload.length >= 8 && BASE64URL_RE.test(payload);
  }
  if (dot2 - dot1 - 1 < 8) return false;
  if (!BASE64URL_RE.test(sample.slice(dot1 + 1, dot2))) return false;
  if (sample.indexOf('.', dot2 + 1) !== -1) return false;
  const sig = sample.slice(dot2 + 1);
  return sig.length === 0 || BASE64URL_RE.test(sig);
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

function isTokenByFirstWord(sample: string, word: string, wordEnd: number, summaryTruncated: boolean): boolean {
  if (sample.startsWith('eyJ') && isJwtToken(sample, summaryTruncated)) return true;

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
  if (!CLI_ALL_COMMANDS.has(cmd)) return false;
  const argStart = skipHorizontalSpaces(sample, cmdEnd);
  if (argStart === cmdEnd || argStart >= sample.length) return false;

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
      const subStart = skipHorizontalSpaces(sample, next.end);
      if (subStart === next.end || subStart >= sample.length) return true;
      const sub = readWord(sample, subStart);
      return CLI_DOCKER_SUBS.has(sub.word);
    }
    return CLI_DOCKER_SUBS.has(next.word);
  }
  if (CLI_OPS_TOOLS.has(cmd) && CLI_OPS_SUBS.has(next.word)) return true;

  const rest = sample.slice(argStart);
  if (CLI_FLAG_TOOLS.has(cmd) && CLI_FLAG_ARG_RE.test(rest)) return true;
  if (CLI_FS_TOOLS.has(cmd) && CLI_FS_ARG_RE.test(rest)) return true;
  return false;
}

function tryMatchTerminal(sample: string): boolean {
  let pos = 0;
  if (sample.charCodeAt(0) === 36) { // '$'
    const afterDollar = skipHorizontalSpaces(sample, 1);
    if (afterDollar === 1 || afterDollar >= sample.length) return false;
    pos = afterDollar;
  }
  let first = readWord(sample, pos);
  if (first.word === 'sudo') {
    const afterSudo = skipHorizontalSpaces(sample, first.end);
    if (afterSudo === first.end || afterSudo >= sample.length) return false;
    first = readWord(sample, afterSudo);
  }
  return first.word.length > 0 && isTerminalCommand(sample, first.word, first.end);
}

// --- SQL ---

function isSqlText(sample: string, firstWordLower: string, wordEnd: number): boolean {
  if (!SQL_FIRST_WORDS.has(firstWordLower)) return false;
  if (wordEnd >= sample.length || sample.charCodeAt(wordEnd) > 32) return false;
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

// --- Unified O(1)-dispatched classifier ---

export function classifyPlainTextKind(
  value: string,
  summaryTruncated = false,
  options?: { skipJson?: boolean },
): PlainTextVisualKind {
  const len = value.length;
  if (len < 3) return 'plain';

  const sample = len > MAX_SAMPLE_CHARS ? value.slice(0, MAX_SAMPLE_CHARS) : value;
  const c0 = sample.charCodeAt(0);
  const multiline = sample.indexOf('\n') !== -1;

  // 1. JSON ('{' or '[') or attribute-selector CSS ('[attr] { ... }')
  if (c0 === 123 || c0 === 91) {
    if (!options?.skipJson && isJsonText(value, sample, summaryTruncated)) return 'json';
    if (c0 === 91 && !multiline && SINGLE_LINE_CSS_RE.test(sample)) return 'code';
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 2. HTML / XML / SVG ('<')
  if (c0 === 60) {
    if (isHtmlMarkup(sample)) return 'code';
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 3. Shebang / #include / #id CSS ('#')
  if (c0 === 35) {
    if (sample.charCodeAt(1) === 33) return 'terminal'; // '#!'
    if (sample.startsWith('#include') && CODE_START_RE.test(sample)) return 'code';
    if (!multiline && SINGLE_LINE_CSS_RE.test(sample)) return 'code';
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 4. PEM block ('-')
  if (c0 === 45 && isPemBlock(sample)) {
    return 'token';
  }

  // 5. Numeric or '*' start -> Unix timestamp / DateTime / Cron (single-line only)
  if ((c0 >= 48 && c0 <= 57) || c0 === 42) {
    if (!multiline && !summaryTruncated) {
      if (isUnixTimestampText(value)) return 'time';
      if (c0 !== 42 && isDateTimeText(value)) return 'time';
      if (isCronText(value)) return 'time';
    }
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 6. CSS selector / at-rule ('.', '@', ':')
  if (c0 === 46 || c0 === 64 || c0 === 58) {
    if (c0 === 64 && CODE_START_RE.test(sample)) return 'code';
    if (!multiline && SINGLE_LINE_CSS_RE.test(sample)) return 'code';
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 7. Non-ASCII start (e.g. CJK prose) -> fast skip all ASCII keyword/CLI/SQL/Token checks
  if (c0 >= 0x80) {
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 8. '$' shell prompt prefix
  if (c0 === 36) {
    if (tryMatchTerminal(sample)) return 'terminal';
    return multiline && isMultilineCode(sample) ? 'code' : 'plain';
  }

  // 9. ASCII letter start -> O(1) first-word dispatch
  if ((c0 >= 65 && c0 <= 90) || (c0 >= 97 && c0 <= 122)) {
    const { word, end } = readWord(sample, 0);

    // 9a. Token / JWT / SSH / Bearer / API key
    if (isTokenByFirstWord(sample, word, end, summaryTruncated)) return 'token';

    // 9b. Terminal / CLI (including 'sudo ...')
    if (word === 'sudo' || CLI_ALL_COMMANDS.has(word)) {
      if (tryMatchTerminal(sample)) return 'terminal';
    }

    // 9c. SQL
    const lowerWord = word.toLowerCase();
    if (SQL_FIRST_WORDS.has(lowerWord) && isSqlText(sample, lowerWord, end)) {
      return 'sql';
    }

    // 9d. RFC 2822 weekday date ("Mon, 03 Dec 2026 ...")
    if (!multiline && !summaryTruncated && RFC2822_WEEKDAYS.has(lowerWord) && isDateTimeText(value)) {
      return 'time';
    }

    // 9e. Code start declarations
    if (CODE_START_WORDS.has(word) && CODE_START_RE.test(sample)) {
      return 'code';
    }

    // 9f. Single-line CSS element selector (e.g. "div { color: red; }")
    if (!multiline && sample.indexOf('{') !== -1 && SINGLE_LINE_CSS_RE.test(sample)) {
      return 'code';
    }
  }

  // 10. Multiline code heuristic fallback
  return multiline && isMultilineCode(sample) ? 'code' : 'plain';
}

export function isCodeText(value: string): boolean {
  const kind = classifyPlainTextKind(value);
  return kind === 'code' || kind === 'json' || kind === 'terminal' || kind === 'sql';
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
  const plainKind = classifyPlainTextKind(trimmed, summaryTruncated);
  return { leading, trimmed, trailing, match: { kind: plainKind } };
}
