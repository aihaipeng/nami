import { parseClipboardLinkTrimmed, trimClassifyNoiseBounds } from './textClassify';

export const MAX_URL_QUERY_PARAMS = 64;
const SINGLE_PARAM_MIN_VALUE_LEN = 16;

export type UrlQuerySource = 'query' | 'hash';

export interface UrlQueryParam {
  key: string;
  value: string;
}

export interface ParsedUrlQueryParams {
  source: UrlQuerySource;
  params: UrlQueryParam[];
  truncated: boolean;
}

const UTF8_DECODER = new TextDecoder('utf-8', { fatal: true });

function hexNibble(code: number): number {
  if (code >= 48 && code <= 57) return code - 48;
  if (code >= 65 && code <= 70) return code - 55;
  if (code >= 97 && code <= 102) return code - 87;
  return -1;
}

function decodePercentLenient(input: string): string {
  let out = '';
  let i = 0;
  while (i < input.length) {
    if (input.charCodeAt(i) !== 37) {
      const next = input.indexOf('%', i);
      if (next === -1) {
        out += input.slice(i);
        break;
      }
      out += input.slice(i, next);
      i = next;
      continue;
    }

    const start = i;
    const bytes: number[] = [];
    while (i + 2 < input.length && input.charCodeAt(i) === 37) {
      const hi = hexNibble(input.charCodeAt(i + 1));
      const lo = hexNibble(input.charCodeAt(i + 2));
      if (hi === -1 || lo === -1) break;
      bytes.push((hi << 4) | lo);
      i += 3;
    }

    if (bytes.length === 0) {
      out += '%';
      i += 1;
      continue;
    }

    try {
      out += UTF8_DECODER.decode(new Uint8Array(bytes));
    } catch {
      out += input.slice(start, i);
    }
  }
  return out;
}

function decodeFormComponent(raw: string): string {
  const hasPlus = raw.indexOf('+') !== -1;
  const hasPercent = raw.indexOf('%') !== -1;
  if (!hasPlus && !hasPercent) return raw;
  const spaced = hasPlus ? raw.replace(/\+/g, ' ') : raw;
  if (!hasPercent) return spaced;
  try {
    return decodeURIComponent(spaced);
  } catch {
    return decodePercentLenient(spaced);
  }
}

function extractRawUrlQuery(url: URL): { source: UrlQuerySource; rawQuery: string } | null {
  if (url.search.length > 1) {
    return { source: 'query', rawQuery: url.search.slice(1) };
  }
  if (url.hash.length > 2) {
    const qIdx = url.hash.indexOf('?');
    if (qIdx !== -1 && qIdx + 1 < url.hash.length) {
      return { source: 'hash', rawQuery: url.hash.slice(qIdx + 1) };
    }
  }
  return null;
}

function forEachQuerySegment(
  rawQuery: string,
  visit: (rawKey: string, rawValue: string) => boolean | void,
): void {
  let pos = 0;
  while (pos < rawQuery.length) {
    const amp = rawQuery.indexOf('&', pos);
    const end = amp === -1 ? rawQuery.length : amp;
    if (end > pos) {
      const seg = rawQuery.slice(pos, end);
      const eq = seg.indexOf('=');
      const rawKey = eq === -1 ? seg : seg.slice(0, eq);
      const rawValue = eq === -1 ? '' : seg.slice(eq + 1);
      if ((rawKey.length > 0 || rawValue.length > 0) && visit(rawKey, rawValue) === false) {
        return;
      }
    }
    if (amp === -1) break;
    pos = amp + 1;
  }
}

/**
 * Lightweight stage-1 detector for `analyzeDetailText`: determines whether a
 * parsed URL warrants the `Raw | Params` detail tab without allocating a param
 * array. Triggers when there are at least 2 valid params, or 1 param whose
 * key/value changes under decoding or whose decoded value is >= 16 chars.
 */
export function hasSmartUrlQueryParams(url: URL): boolean {
  const extracted = extractRawUrlQuery(url);
  if (!extracted) return false;

  let count = 0;
  let firstRawKey = '';
  let firstRawValue = '';

  forEachQuerySegment(extracted.rawQuery, (rawKey, rawValue) => {
    count += 1;
    if (count >= 2) return false;
    firstRawKey = rawKey;
    firstRawValue = rawValue;
    return true;
  });

  if (count >= 2) return true;
  if (count === 0) return false;
  const decodedKey = decodeFormComponent(firstRawKey);
  const decodedValue = decodeFormComponent(firstRawValue);
  return decodedKey !== firstRawKey
    || decodedValue !== firstRawValue
    || decodedValue.length >= SINGLE_PARAM_MIN_VALUE_LEN;
}

/**
 * Stage-2 on-demand parser called only when the user opens the `Params` tab.
 * Performs single-pass standard form decoding, preserves duplicate keys in
 * source order, and caps output at `MAX_URL_QUERY_PARAMS`.
 */
export function parseUrlQueryParams(raw: string): ParsedUrlQueryParams | null {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  if (!trimmed || trimmed.length > 4096 || !trimmed.includes('?')) return null;
  const link = parseClipboardLinkTrimmed(trimmed);
  if (!link || !link.httpPreviewable) return null;

  const extracted = extractRawUrlQuery(link.url);
  if (!extracted) return null;

  const params: UrlQueryParam[] = [];
  let truncated = false;

  forEachQuerySegment(extracted.rawQuery, (rawKey, rawValue) => {
    if (params.length >= MAX_URL_QUERY_PARAMS) {
      truncated = true;
      return false;
    }
    params.push({
      key: decodeFormComponent(rawKey),
      value: decodeFormComponent(rawValue),
    });
    return true;
  });

  if (params.length === 0) return null;
  return { source: extracted.source, params, truncated };
}

/**
 * Serializes decoded query parameters into pretty JSON, automatically grouping
 * repeated keys into arrays while preventing prototype pollution via a
 * null-prototype map.
 */
export function formatUrlQueryParamsJson(params: readonly UrlQueryParam[]): string {
  const grouped: Record<string, string | string[]> = Object.create(null);
  for (const { key, value } of params) {
    const existing = grouped[key];
    if (existing === undefined) {
      grouped[key] = value;
    } else if (Array.isArray(existing)) {
      existing.push(value);
    } else {
      grouped[key] = [existing, value];
    }
  }
  return JSON.stringify(grouped, null, 2);
}
