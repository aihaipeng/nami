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

export interface ParsedClipboardColor {
  kind: 'color';
  cssColor: string;
  hasAlpha: boolean;
}

const MAX_LINK_OR_EMAIL_UTF16 = 4096;
const CONTROL_RE = /[\x00-\x1f\x7f\u2028\u2029]/;
const NUMBER_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)$/;
const PERCENT_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)%$/;
const ANGLE_RE = /^([+-]?(?:\d+\.?\d*|\.\d+))(deg|rad|grad|turn)?$/i;
const HEX_RE = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;
const EMAIL_LOCAL_PART_RE = /^[A-Za-z0-9!#$%&'*+\-/=?^_`{|}~]+$/;
const ASCII_DNS_LABEL_RE = /^[A-Za-z0-9-]+$/;
const ASCII_ALPHA_RE = /^[A-Za-z]+$/;
const ASCII_DIGITS_RE = /^[0-9]+$/;
const ASCII_HEX_RE = /^[0-9A-Fa-f]+$/;

const FORBIDDEN_LINK_FIRST_CHARS = new Set(['(', '[', '{', "'", '"', '‘', '“', '《', '【']);
const FORBIDDEN_LINK_LAST_CHARS = new Set([',', ';', "'", '"', '。', '、', '，', '；', '：', '”', '’', '》', '】', '？', '！']);

function isEdgeNoiseCode(code: number): boolean {
  if (code === 32 || (code >= 9 && code <= 13)) return true;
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

/**
 * Curated conflict-free public web TLDs allowed for scheme-less bare domains.
 * Mirrors `BARE_DOMAIN_TLDS` in `src-tauri/src/clipboard/classify.rs`.
 */
export const BARE_DOMAIN_TLDS = new Set<string>([
  'ae', 'aero', 'ai', 'asia', 'au', 'biz', 'blog', 'br', 'ca', 'ch', 'cloud', 'cn', 'co', 'com',
  'coop', 'cz', 'de', 'dev', 'dk', 'edu', 'es', 'eu', 'fi', 'fm', 'fr', 'fyi', 'gg', 'gl', 'gov',
  'gr', 'hk', 'hu', 'icu', 'il', 'im', 'io', 'jp', 'kr', 'li', 'lol', 'lu', 'ly', 'me', 'moe',
  'museum', 'mx', 'net', 'news', 'nl', 'nu', 'nz', 'online', 'org', 'pro', 'pt', 'ro', 'ru',
  'se', 'sg', 'shop', 'site', 'su', 'tech', 'tr', 'tv', 'tw', 'ua', 'uk', 'us', 'vc', 'vip',
  'wiki', 'ws', 'wtf', 'xyz', 'za',
]);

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
    }
  }
  return parenDepth === 0 && bracketDepth === 0;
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
    && /[a-z0-9]/.test(lower.slice(4));
}

function isValidAlphaOrPunycodeTld(label: string): boolean {
  return (label.length >= 2 && label.length <= 24 && ASCII_ALPHA_RE.test(label))
    || isValidPunycodeTld(label);
}

function isBareDomainTld(label: string): boolean {
  const lower = label.toLowerCase();
  return BARE_DOMAIN_TLDS.has(lower) || isValidPunycodeTld(lower);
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
  return rawHost.includes('_')
    || rawHost.startsWith('.')
    || rawHost.endsWith('.')
    || rawHost.includes('..');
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

  if (value.startsWith('/') || value.startsWith('.')) return null;
  const authorityEnd = findAuthorityEnd(value);
  const authority = value.slice(0, authorityEnd);
  const parsedAuthority = splitAuthorityHostPort(authority);
  if (!parsedAuthority) return null;
  const { host: rawHost } = parsedAuthority;
  if (
    rawHost.startsWith('[')
    || hasInvalidRawHostShape(rawHost)
    || !rawHost.includes('.')
    || looksLikeNumericOrHexIp(rawHost)
  ) {
    return null;
  }

  const isWww = rawHost.length > 4 && rawHost.slice(0, 4).toLowerCase() === 'www.';
  if (isWww && !rawHost.slice(4).includes('.')) return null;

  // Fast-reject non-matching ASCII bare hosts (e.g. JWTs, README.md, v1.2.3) before constructing URL.
  if (rawHost.length > 253) return null;
  if (isAsciiString(rawHost)) {
    if (!isValidAsciiDomain(rawHost)) return null;
    if (!isWww) {
      const rawTld = rawHost.slice(rawHost.lastIndexOf('.') + 1);
      if (!isBareDomainTld(rawTld)) return null;
    }
  }

  const parsed = parseUncredentialedUrl(`https://${value}`);
  if (!parsed) return null;
  const { url, canonicalHost } = parsed;
  if (!isValidAsciiDomain(canonicalHost)) return null;

  if (isWww) {
    if (!canonicalHost.startsWith('www.') || !canonicalHost.slice(4).includes('.')) return null;
  } else {
    const tld = canonicalHost.slice(canonicalHost.lastIndexOf('.') + 1);
    if (!isBareDomainTld(tld)) return null;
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
  if (!trimmed || CONTROL_RE.test(trimmed) || /\s/.test(trimmed)) return null;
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
  const schemeEnd = explicit ? explicit.end : 0;
  const afterScheme = trimmed.slice(schemeEnd);
  if (!afterScheme || afterScheme[0] === '/') return null;
  const authorityEnd = findAuthorityEnd(afterScheme);
  const authority = afterScheme.slice(0, authorityEnd);
  if (!authority || authority.includes('@')) return null;
  const parsedAuthority = splitAuthorityHostPort(authority);
  if (!parsedAuthority) return null;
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
  if (local.length > 64 || domain.length > 253 || !domain.includes('.')) return null;
  if (prefix && (local.includes('?') || local.includes('#'))) return null;
  if (!local.split('.').every((part) => part.length > 0 && EMAIL_LOCAL_PART_RE.test(part))) return null;
  if (!isValidAsciiDomain(domain)) return null;
  return { kind: 'email', prefix, local, domain };
}

export function parseClipboardEmail(raw: string): ParsedClipboardEmail | null {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  return trimmed ? parseClipboardEmailTrimmed(trimmed) : null;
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

function parseAlpha(token: string): { css: string; value: number } | null {
  const percent = parseBoundedPercent(token);
  if (percent !== null) return { css: `${percent}%`, value: percent / 100 };
  const number = parseBoundedNumber(token, 0, 1);
  if (number !== null) return { css: `${number}`, value: number };
  return null;
}

function parseAngle(token: string): string | null {
  const match = ANGLE_RE.exec(token);
  if (!match) return null;
  const value = Number(match[1]);
  if (!Number.isFinite(value)) return null;
  return `${value}${match[2] ? match[2].toLowerCase() : 'deg'}`;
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

export function parseClipboardColorTrimmed(value: string): ParsedClipboardColor | null {
  if (value.length < 4 || value.length > 96) return null;
  const c0 = value.charCodeAt(0);
  if (c0 !== 35 && (c0 | 32) !== 114 && (c0 | 32) !== 104 && (c0 | 32) !== 111) return null; // #, r, h, o
  if (value.indexOf('\n') !== -1 || value.indexOf('\r') !== -1) return null;
  const hexMatch = HEX_RE.exec(value);
  if (hexMatch) {
    const hex = hexMatch[1];
    // Avoid 4-digit numeric references such as #2026 or #8080 unless hex letters appear.
    if (hex.length === 4 && /^[0-9]{4}$/.test(hex)) return null;
    const lower = hex.toLowerCase();
    const hasAlpha = lower.length === 4 ? lower[3] !== 'f' : lower.length === 8 ? lower.slice(6, 8) !== 'ff' : false;
    return { kind: 'color', cssColor: `#${lower}`, hasAlpha };
  }

  const fnMatch = /^(rgba?|hsla?|oklch)\(\s*([^()]+)\s*\)$/i.exec(value);
  if (!fnMatch) return null;
  const fn = fnMatch[1].toLowerCase();
  const parsedArgs = splitColorArgs(fnMatch[2]);
  if (!parsedArgs) return null;
  const { channels, alpha: alphaToken } = parsedArgs;
  const alpha = alphaToken !== null ? parseAlpha(alphaToken) : null;
  if (alphaToken !== null && !alpha) return null;
  const hasAlpha = alpha !== null && alpha.value < 1;

  if (fn === 'rgb' || fn === 'rgba') {
    const nums = channels.map((token) => parseBoundedNumber(token, 0, 255));
    if (nums.every((n) => n !== null)) {
      const [r, g, b] = nums;
      const cssColor = alpha ? `rgb(${r} ${g} ${b} / ${alpha.css})` : `rgb(${r} ${g} ${b})`;
      return { kind: 'color', cssColor, hasAlpha };
    }
    const pcts = channels.map((token) => parseBoundedPercent(token));
    if (pcts.every((n) => n !== null)) {
      const [r, g, b] = pcts;
      const cssColor = alpha ? `rgb(${r}% ${g}% ${b}% / ${alpha.css})` : `rgb(${r}% ${g}% ${b}%)`;
      return { kind: 'color', cssColor, hasAlpha };
    }
    return null;
  }

  if (fn === 'hsl' || fn === 'hsla') {
    const hue = parseAngle(channels[0]);
    const sat = parseBoundedPercent(channels[1]);
    const light = parseBoundedPercent(channels[2]);
    if (!hue || sat === null || light === null) return null;
    const cssColor = alpha ? `hsl(${hue} ${sat}% ${light}% / ${alpha.css})` : `hsl(${hue} ${sat}% ${light}%)`;
    return { kind: 'color', cssColor, hasAlpha };
  }

  if (fn === 'oklch') {
    if (fnMatch[2].includes(',')) return null;
    const lPct = parseBoundedPercent(channels[0]);
    const lNum = lPct === null ? parseBoundedNumber(channels[0], 0, 1) : null;
    const lCss = lPct !== null ? `${lPct}%` : lNum !== null ? `${lNum}` : null;
    const cPct = parseBoundedPercent(channels[1]);
    const cNum = cPct === null ? parseBoundedNumber(channels[1], 0, 1) : null;
    const cCss = cPct !== null ? `${cPct}%` : cNum !== null ? `${cNum}` : null;
    const hue = parseAngle(channels[2]);
    if (!lCss || !cCss || !hue) return null;
    const cssColor = alpha ? `oklch(${lCss} ${cCss} ${hue} / ${alpha.css})` : `oklch(${lCss} ${cCss} ${hue})`;
    return { kind: 'color', cssColor, hasAlpha };
  }

  return null;
}

export function classifyClipboardTextSubtype(raw: string): ClipboardSubtype | undefined {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return undefined;
  if (parseClipboardLinkTrimmed(trimmed)) return 'link';
  if (parseClipboardEmailTrimmed(trimmed)) return 'email';
  if (parseClipboardColorTrimmed(trimmed)) return 'color';
  return undefined;
}
