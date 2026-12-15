import {
  parseClipboardColorTrimmed,
  type ParsedClipboardColor,
} from './smartColor';

export type { ParsedClipboardColor };

export type ClipboardSubtype = 'link' | 'email' | 'color';

export interface ParsedClipboardLink {
  kind: 'link';
  url: URL;
  scheme: 'http' | 'https';
  canonicalHost: string;
  httpPreviewable: boolean;
  prefix: string;
  host: string;
  rest: string;
}

export interface TruncatedLinkDisplay {
  leading: string;
  trailing: string;
  prefix: string;
  host: string;
  rest: string;
  canonicalHost: string | null;
  httpPreviewable: boolean;
}

export interface ParsedClipboardEmail {
  kind: 'email';
  prefix: string;
  local: string;
  domain: string;
}

const MAX_LINK_OR_EMAIL_UTF16 = 4096;
const CONTROL_RE = /[\x00-\x1f\x7f-\x9f\u2028\u2029]/;
const ZERO_WIDTH_RE = /[\u200b-\u200d\u2060\ufeff]/;
const NON_ASCII_ALPHA_TLD_RE = /^[\x00-\x7f\p{Alphabetic}]+$/u;
const EMAIL_LOCAL_PART_RE = /^[A-Za-z0-9_+-]+$/;
const NON_EMAIL_TLDS = new Set([
  'aac', 'alpha', 'apk', 'arpa', 'avi', 'avif', 'bak', 'beta', 'bin', 'bmp', 'bz2',
  'canary', 'cfg', 'cjs', 'class', 'conf', 'corp', 'cpp', 'cs', 'css', 'csv', 'cts',
  'cxx', 'dart', 'deb', 'dll', 'dmg', 'dng', 'doc', 'docx', 'dylib', 'env', 'eps',
  'exe', 'fig', 'flac', 'flv', 'gif', 'go', 'graphql', 'gz', 'heic', 'heif', 'home',
  'hpp', 'htm', 'html', 'icns', 'ico', 'img', 'ini', 'internal', 'intranet', 'invalid',
  'ipa', 'iso', 'jar', 'java', 'jpeg', 'jpg', 'js', 'json', 'jsonc', 'jsonl', 'jsx',
  'kt', 'lan', 'less', 'local', 'localdomain', 'localhost', 'lock', 'log', 'lua',
  'm4a', 'map', 'mjs', 'mkv', 'mov', 'mp3', 'mp4', 'msi', 'mts', 'nightly', 'ogg',
  'otf', 'pdf', 'php', 'pkg', 'plist', 'png', 'ppt', 'pptx', 'private', 'prod',
  'proto', 'psd', 'pyc', 'rar', 'raw', 'rb', 'rc', 'rpm', 'rtf', 'sass', 'scala',
  'scss', 'sketch', 'slack', 'snapshot', 'sql', 'staging', 'svelte', 'svg', 'swift',
  'tar', 'tgz', 'tif', 'tiff', 'tmp', 'toml', 'ts', 'tsv', 'tsx', 'ttf', 'txt', 'vue',
  'wasm', 'wav', 'webm', 'webp', 'wmv', 'woff', 'xd', 'xls', 'xlsx', 'xml', 'xz',
  'yaml', 'yml', 'zig', 'zip', 'zst',
]);
const VERSIONED_FILE_COLLIDING_TLDS = new Set(['ai', 'md', 'py', 'rs', 'sh', 'so']);
const ASCII_DNS_LABEL_RE = /^[A-Za-z0-9-]+$/;
const ASCII_ALPHA_RE = /^[A-Za-z]+$/;
const ASCII_DIGITS_RE = /^[0-9]+$/;
const ASCII_HEX_RE = /^[0-9A-Fa-f]+$/;

const FORBIDDEN_LINK_FIRST_CHARS = new Set(['(', '[', '{', "'", '"', '‘', '“', '《', '【']);
const FORBIDDEN_LINK_LAST_CHARS = new Set([',', ';', "'", '"', '。', '、', '，', '；', '：', '”', '’', '》', '】', '？', '！']);

function isEdgeNoiseCode(code: number): boolean {
  if (code === 32 || (code >= 9 && code <= 13) || code === 0x0085) return true;
  if (code < 0x00a0) return false;
  return code === 0x00a0
    || code === 0x1680
    || (code >= 0x2000 && code <= 0x200d)
    || code === 0x2028
    || code === 0x2029
    || code === 0x202f
    || code === 0x205f
    || code === 0x2060
    || code === 0x3000
    || code === 0xfeff;
}

function isAsciiString(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    if (value.charCodeAt(i) >= 0x80) return false;
  }
  return true;
}

export function trimClassifyNoiseBounds(raw: string): { leading: string; trimmed: string; trailing: string } {
  let start = 0;
  let end = raw.length;
  while (start < end && isEdgeNoiseCode(raw.charCodeAt(start))) start += 1;
  while (end > start && isEdgeNoiseCode(raw.charCodeAt(end - 1))) end -= 1;
  if (start === 0 && end === raw.length) {
    return { leading: '', trimmed: raw, trailing: '' };
  }
  return {
    leading: raw.slice(0, start),
    trimmed: raw.slice(start, end),
    trailing: raw.slice(end),
  };
}

function validSingleTokenBounds(value: string): boolean {
  return Boolean(value)
    && value.length <= MAX_LINK_OR_EMAIL_UTF16
    && !CONTROL_RE.test(value)
    && !ZERO_WIDTH_RE.test(value)
    && !/\s/.test(value)
    && !value.includes('\\');
}

function hasValidLinkSyntax(value: string): boolean {
  if (!value) return false;
  if (FORBIDDEN_LINK_FIRST_CHARS.has(value[0]) || FORBIDDEN_LINK_LAST_CHARS.has(value[value.length - 1])) {
    return false;
  }
  let parenDepth = 0;
  let bracketDepth = 0;
  let braceDepth = 0;
  for (let i = 0; i < value.length; i += 1) {
    const ch = value[i];
    if (ch === '<' || ch === '>' || ch === '"' || ch === '`') return false;
    if (ch === '(') {
      parenDepth += 1;
    } else if (ch === ')') {
      if (parenDepth === 0) return false;
      parenDepth -= 1;
    } else if (ch === '[') {
      bracketDepth += 1;
    } else if (ch === ']') {
      if (bracketDepth === 0) return false;
      bracketDepth -= 1;
    } else if (ch === '{') {
      braceDepth += 1;
    } else if (ch === '}') {
      if (braceDepth === 0) return false;
      braceDepth -= 1;
    }
  }
  return parenDepth === 0 && bracketDepth === 0 && braceDepth === 0;
}

function isStrictIpv4Literal(host: string): boolean {
  const parts = host.split('.');
  if (parts.length !== 4) return false;
  for (const part of parts) {
    if (!part || part.length > 3 || !ASCII_DIGITS_RE.test(part)) return false;
    if (part.length > 1 && part.startsWith('0')) return false;
    const num = Number(part);
    if (num < 0 || num > 255) return false;
  }
  return true;
}

function looksLikeNumericOrHexIp(host: string): boolean {
  if (!host) return false;
  return host.split('.').every((part) => {
    if (!part) return false;
    if (ASCII_DIGITS_RE.test(part)) return true;
    return (part.startsWith('0x') || part.startsWith('0X')) && part.length > 2 && ASCII_HEX_RE.test(part.slice(2));
  });
}

function isValidAsciiDnsLabel(label: string): boolean {
  return label.length > 0
    && label.length <= 63
    && !label.startsWith('-')
    && !label.endsWith('-')
    && ASCII_DNS_LABEL_RE.test(label);
}

function isValidPunycodeTld(label: string): boolean {
  const lower = label.toLowerCase();
  return lower.length >= 6
    && lower.length <= 63
    && lower.startsWith('xn--')
    && isValidAsciiDnsLabel(lower)
    && /[a-z]/.test(lower.slice(4));
}

function isValidAlphaTld(label: string): boolean {
  return label.length >= 2 && label.length <= 24 && ASCII_ALPHA_RE.test(label);
}

function isValidAlphaOrPunycodeTld(label: string): boolean {
  return isValidAlphaTld(label) || isValidPunycodeTld(label);
}

function isValidAsciiDomain(host: string): boolean {
  if (!host || host.length > 253 || !host.includes('.') || host.startsWith('.') || host.endsWith('.')) {
    return false;
  }
  const labels = host.split('.');
  for (const label of labels) {
    if (!isValidAsciiDnsLabel(label)) return false;
  }
  return isValidAlphaOrPunycodeTld(labels[labels.length - 1]);
}

function parsePort(portStr: string): number | null {
  if (!portStr || portStr.length > 5 || !ASCII_DIGITS_RE.test(portStr)) return null;
  const port = Number(portStr);
  return port >= 1 && port <= 65535 ? port : null;
}

function hasInvalidRawHostShape(rawHost: string): boolean {
  if (
    rawHost.includes('_')
    || rawHost.startsWith('.')
    || rawHost.endsWith('.')
    || rawHost.includes('..')
    || rawHost.includes('\u3002')
    || rawHost.includes('\uff0e')
    || rawHost.includes('\uff61')
  ) {
    return true;
  }
  if (!rawHost.startsWith('[')) {
    const lastDot = rawHost.lastIndexOf('.');
    if (lastDot !== -1) {
      const rawTld = rawHost.slice(lastDot + 1);
      if (!isAsciiString(rawTld) && !NON_ASCII_ALPHA_TLD_RE.test(rawTld)) {
        return true;
      }
    }
  }
  return false;
}

function parseUncredentialedUrl(candidate: string): { url: URL; canonicalHost: string } | null {
  let url: URL;
  try {
    url = new URL(candidate);
  } catch {
    return null;
  }
  if (!url.hostname || url.username || url.password) return null;
  return { url, canonicalHost: url.hostname.toLowerCase() };
}

function splitAuthorityHostPort(authority: string): { host: string; port: number | null } | null {
  if (!authority || authority.includes('@')) return null;
  if (authority.startsWith('[')) {
    const close = authority.indexOf(']');
    if (close === -1) return null;
    const host = authority.slice(0, close + 1);
    const rest = authority.slice(close + 1);
    if (!rest) return { host, port: null };
    if (!rest.startsWith(':')) return null;
    const port = parsePort(rest.slice(1));
    return port !== null ? { host, port } : null;
  }
  const colon = authority.indexOf(':');
  if (colon !== -1) {
    if (authority.indexOf(':', colon + 1) !== -1) return null;
    const host = authority.slice(0, colon);
    if (!host) return null;
    const port = parsePort(authority.slice(colon + 1));
    return port !== null ? { host, port } : null;
  }
  return { host: authority, port: null };
}

function explicitLinkScheme(value: string): { scheme: 'http' | 'https'; end: number } | null {
  if (value.length < 7) return null;
  if ((value.charCodeAt(0) | 32) !== 104) return null; // 'h'
  const head = value.slice(0, 8).toLowerCase();
  if (head.startsWith('https://')) return { scheme: 'https', end: 8 };
  if (head.startsWith('http://')) return { scheme: 'http', end: 7 };
  return null;
}

function explicitFtpSchemeEnd(value: string): number {
  if (value.length < 7 || (value.charCodeAt(0) | 32) !== 102) return 0; // 'f'
  const head = value.slice(0, 7).toLowerCase();
  if (head.startsWith('ftps://')) return 7;
  if (head.startsWith('ftp://')) return 6;
  return 0;
}

function findAuthorityEnd(afterScheme: string): number {
  for (let i = 0; i < afterScheme.length; i += 1) {
    const ch = afterScheme.charCodeAt(i);
    if (ch === 47 || ch === 63 || ch === 35) return i; // '/', '?', '#'
  }
  return afterScheme.length;
}

function parseExplicitSchemeUrl(
  value: string,
  schemeEnd: number,
): { url: URL; canonicalHost: string; authority: string; rest: string } | null {
  const afterScheme = value.slice(schemeEnd);
  if (!afterScheme || afterScheme[0] === '/') return null;
  const authorityEnd = findAuthorityEnd(afterScheme);
  const authority = afterScheme.slice(0, authorityEnd);
  const parsedAuthority = splitAuthorityHostPort(authority);
  if (!parsedAuthority) return null;
  const { host: rawHost, port } = parsedAuthority;
  if (hasInvalidRawHostShape(rawHost)) return null;
  const isIpv6 = rawHost.startsWith('[');
  const isIpv4 = !isIpv6 && isStrictIpv4Literal(rawHost);
  if (!isIpv6 && !isIpv4 && looksLikeNumericOrHexIp(rawHost)) return null;

  const parsed = parseUncredentialedUrl(value);
  if (!parsed) return null;
  const { url, canonicalHost } = parsed;
  if (isIpv6) {
    if (!canonicalHost.startsWith('[') || !canonicalHost.endsWith(']')) return null;
  } else if (isIpv4) {
    if (canonicalHost !== rawHost) return null;
  } else if (canonicalHost === 'localhost') {
    // Valid loopback host.
  } else if (canonicalHost.includes('.')) {
    if (!isValidAsciiDomain(canonicalHost)) return null;
  } else if (port === null || !isValidAsciiDnsLabel(canonicalHost) || ASCII_DIGITS_RE.test(canonicalHost)) {
    return null;
  }

  return {
    url,
    canonicalHost,
    authority,
    rest: afterScheme.slice(authorityEnd),
  };
}

export function isClipboardFtpUrlTrimmed(value: string, summaryTruncated = false): boolean {
  const schemeEnd = explicitFtpSchemeEnd(value);
  if (schemeEnd === 0 || !validSingleTokenBounds(value)) return false;
  if (hasValidLinkSyntax(value) && parseExplicitSchemeUrl(value, schemeEnd) !== null) {
    return true;
  }
  if (!summaryTruncated) return false;
  const afterScheme = value.slice(schemeEnd);
  if (!afterScheme || afterScheme[0] === '/') return false;
  const authorityEnd = findAuthorityEnd(afterScheme);
  return parseExplicitSchemeUrl(value.slice(0, schemeEnd + authorityEnd), schemeEnd) !== null;
}

export function parseClipboardLinkTrimmed(value: string): ParsedClipboardLink | null {
  if (value.indexOf('.') === -1 && value.indexOf(':') === -1) return null;
  if (!validSingleTokenBounds(value) || !hasValidLinkSyntax(value)) return null;

  const explicit = explicitLinkScheme(value);
  if (explicit) {
    const parsed = parseExplicitSchemeUrl(value, explicit.end);
    if (!parsed) return null;
    return {
      kind: 'link',
      url: parsed.url,
      scheme: explicit.scheme,
      canonicalHost: parsed.canonicalHost,
      httpPreviewable: true,
      prefix: value.slice(0, explicit.end),
      host: parsed.authority,
      rest: parsed.rest,
    };
  }

  // Without an explicit `http(s)://` scheme, only strict ASCII `www.` domains are accepted.
  if (value.length <= 4 || value.slice(0, 4).toLowerCase() !== 'www.') return null;
  const authorityEnd = findAuthorityEnd(value);
  const authority = value.slice(0, authorityEnd);
  const parsedAuthority = splitAuthorityHostPort(authority);
  if (!parsedAuthority) return null;
  const { host: rawHost } = parsedAuthority;
  const rawTld = rawHost.slice(rawHost.lastIndexOf('.') + 1);
  if (
    rawHost.length > 253
    || !isAsciiString(rawHost)
    || hasInvalidRawHostShape(rawHost)
    || rawHost.slice(0, 4).toLowerCase() !== 'www.'
    || !rawHost.slice(4).includes('.')
    || looksLikeNumericOrHexIp(rawHost)
    || !isValidAsciiDomain(rawHost)
    || !isValidAlphaTld(rawTld)
    || NON_EMAIL_TLDS.has(rawTld.toLowerCase())
  ) {
    return null;
  }

  const parsed = parseUncredentialedUrl(`https://${value}`);
  if (!parsed) return null;
  const { url, canonicalHost } = parsed;
  if (
    !isValidAsciiDomain(canonicalHost)
    || !canonicalHost.startsWith('www.')
    || !canonicalHost.slice(4).includes('.')
    || !isValidAlphaTld(canonicalHost.slice(canonicalHost.lastIndexOf('.') + 1))
  ) {
    return null;
  }

  return {
    kind: 'link',
    url,
    scheme: 'https',
    canonicalHost,
    httpPreviewable: true,
    prefix: '',
    host: authority,
    rest: value.slice(authorityEnd),
  };
}

export function parseClipboardLink(raw: string): ParsedClipboardLink | null {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  return trimmed ? parseClipboardLinkTrimmed(trimmed) : null;
}

/**
 * Extracts display slices and canonical host for a record already verified as
 * `textSubtype === 'link'` by the backend even when the 256-char list summary
 * was truncated mid-path/query/escape.
 */
export function extractTruncatedLinkDisplay(raw: string): TruncatedLinkDisplay | null {
  const { leading, trimmed, trailing } = trimClassifyNoiseBounds(raw);
  if (!trimmed || CONTROL_RE.test(trimmed) || ZERO_WIDTH_RE.test(trimmed) || /\s/.test(trimmed)) return null;
  const full = parseClipboardLinkTrimmed(trimmed);
  if (full) {
    return {
      leading,
      trailing,
      prefix: full.prefix,
      host: full.host,
      rest: full.rest,
      canonicalHost: full.canonicalHost,
      httpPreviewable: full.httpPreviewable,
    };
  }
  const explicit = explicitLinkScheme(trimmed);
  const isWww = !explicit && trimmed.length > 4 && trimmed.slice(0, 4).toLowerCase() === 'www.';
  if (!explicit && !isWww) return null;
  const schemeEnd = explicit ? explicit.end : 0;
  const afterScheme = trimmed.slice(schemeEnd);
  if (!afterScheme || afterScheme[0] === '/') return null;
  const authorityEnd = findAuthorityEnd(afterScheme);
  const authority = afterScheme.slice(0, authorityEnd);
  if (!authority || authority.includes('@')) return null;
  const parsedAuthority = splitAuthorityHostPort(authority);
  if (!parsedAuthority) return null;
  if (hasInvalidRawHostShape(parsedAuthority.host)) return null;
  if (isWww) {
    const { host } = parsedAuthority;
    const tld = host.slice(host.lastIndexOf('.') + 1).toLowerCase();
    if (!isAsciiString(host) || !host.slice(4).includes('.') || NON_EMAIL_TLDS.has(tld)) {
      return null;
    }
  }
  const httpPreviewable = true;
  let canonicalHost: string | null = null;
  try {
    const probe = new URL(`${explicit ? `${explicit.scheme}://` : 'https://'}${authority}`);
    canonicalHost = probe.hostname ? probe.hostname.toLowerCase() : null;
  } catch {
    canonicalHost = null;
  }
  return {
    leading,
    trailing,
    prefix: trimmed.slice(0, schemeEnd),
    host: authority,
    rest: afterScheme.slice(authorityEnd),
    canonicalHost,
    httpPreviewable,
  };
}

function isNonEmailBareDomain(domain: string): boolean {
  const lowerDomain = domain.toLowerCase();
  const lastDot = lowerDomain.lastIndexOf('.');
  if (lastDot === -1) return true;
  const tld = lowerDomain.slice(lastDot + 1);
  if (NON_EMAIL_TLDS.has(tld)) return true;
  const firstDot = lowerDomain.indexOf('.');
  const first = lowerDomain.slice(0, firstDot);
  // Reject Retina asset scale suffixes such as `logo@2x.ai` or `sprite@4x.io`.
  if (first.length === 2 && first.charCodeAt(0) >= 49 && first.charCodeAt(0) <= 57 && first.charCodeAt(1) === 120) {
    return true;
  }
  // Reject 2-label versioned filenames with colliding ccTLDs such as `draft@v2.md` or `main@v2.rs`.
  return firstDot === lastDot
    && first.length >= 2
    && first.charCodeAt(0) === 118
    && ASCII_DIGITS_RE.test(first.slice(1))
    && VERSIONED_FILE_COLLIDING_TLDS.has(tld);
}

export function parseClipboardEmailTrimmed(value: string): ParsedClipboardEmail | null {
  if (value.length < 5 || value.indexOf('@') <= 0) return null;
  if (!validSingleTokenBounds(value)) return null;
  let prefix = '';
  let address = value;
  if (value.length > 7 && (value.charCodeAt(0) | 32) === 109 && value.slice(0, 7).toLowerCase() === 'mailto:') {
    const rest = value.slice(7);
    if (!rest || rest.startsWith('/')) return null;
    prefix = value.slice(0, 7);
    address = rest;
  }
  const at = address.indexOf('@');
  if (at <= 0 || address.indexOf('@', at + 1) !== -1) return null;
  const local = address.slice(0, at);
  const domain = address.slice(at + 1);
  if (local.startsWith('-') || local.startsWith('+')) return null;
  if (local.length > 64 || domain.length > 253 || !domain.includes('.')) return null;
  if (!local.split('.').every((part) => part.length > 0 && EMAIL_LOCAL_PART_RE.test(part))) return null;
  if (!isValidAsciiDomain(domain)) return null;
  if (!prefix && isNonEmailBareDomain(domain)) return null;
  return { kind: 'email', prefix, local, domain };
}

export function parseClipboardEmail(raw: string): ParsedClipboardEmail | null {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  return trimmed ? parseClipboardEmailTrimmed(trimmed) : null;
}

export { parseClipboardColorTrimmed };

export function classifyClipboardTextSubtype(raw: string): ClipboardSubtype | undefined {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return undefined;
  if (parseClipboardLinkTrimmed(trimmed)) return 'link';
  if (parseClipboardEmailTrimmed(trimmed)) return 'email';
  if (parseClipboardColorTrimmed(trimmed)) return 'color';
  return undefined;
}
