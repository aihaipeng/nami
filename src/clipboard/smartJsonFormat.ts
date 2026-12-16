const MAX_JSON_FORMAT_DEPTH = 64;
// Flat JSON up to 200,000 chars fits even after escaping, number normalization, and indentation.
const MAX_JSON_FORMAT_CHARS = 1_600_000;
const JSON_STRING_ESCAPE_RE = /["\\\u0000-\u001f\uD800-\uDFFF]/;

function jsonStringChars(value: string): number {
  return 2 + value.length * (JSON_STRING_ESCAPE_RE.test(value) ? 6 : 1);
}

function remainingJsonFormatChars(value: unknown, remaining: number, depth: number, pretty: boolean): number {
  if (remaining < 0) return remaining;
  if (typeof value === 'string') return remaining - jsonStringChars(value);
  if (typeof value === 'number') return remaining - String(value).length;
  if (typeof value !== 'object' || value === null) return remaining - 5;
  if (depth >= MAX_JSON_FORMAT_DEPTH) return -1;

  remaining -= 2 + (pretty ? 2 * depth : 0);
  const entrySpacing = pretty ? 2 * (depth + 1) + 2 : 1;
  if (Array.isArray(value)) {
    for (const item of value) {
      remaining = remainingJsonFormatChars(item, remaining - entrySpacing, depth + 1, pretty);
      if (remaining < 0) break;
    }
  } else {
    const record = value as Record<string, unknown>;
    const colonSpacing = pretty ? 2 : 1;
    for (const key of Object.keys(record)) {
      remaining -= entrySpacing + colonSpacing + jsonStringChars(key);
      remaining = remainingJsonFormatChars(record[key], remaining, depth + 1, pretty);
      if (remaining < 0) break;
    }
  }
  return remaining;
}

export function formatParsedJson(parsed: unknown, raw: string, pretty: boolean): string | null {
  // An opener after the root is required for nesting. Openers inside strings can also trigger the check.
  if (/[[{]/.test(raw.trimStart().slice(1))
    && remainingJsonFormatChars(parsed, MAX_JSON_FORMAT_CHARS, 0, pretty) < 0) return null;
  try {
    return pretty ? JSON.stringify(parsed, null, 2) : JSON.stringify(parsed);
  } catch {
    return null;
  }
}
