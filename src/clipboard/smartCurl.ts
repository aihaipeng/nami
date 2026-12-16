import { formatParsedJson } from './smartJsonFormat';
import { parseClipboardLinkTrimmed, trimClassifyNoiseBounds } from './textClassify';

export type SmartCurl = {
  kind: 'curl';
};

export interface CurlHeader {
  name: string;
  value: string;
}

export interface ParsedCurlRequest {
  method: string;
  url: string;
  headers: CurlHeader[];
  body: string | null;
  bodyIsJson: boolean;
}

export const MAX_SMART_CURL_CHARS = 65_536;
export const MAX_SMART_CURL_HEADERS = 64;
const MAX_SMART_CURL_TOKENS = 512;

const CURL_COMMAND_RE = /^curl(?:\.exe)?$/i;
const CURL_PREFIX_RE = /^curl(?:\.exe)?(?:\s|\\)/i;

const OPTIONS_WITH_VALUE = new Set([
  '-X', '--request',
  '-H', '--header',
  '-d', '--data', '--data-raw', '--data-binary', '--data-ascii', '--data-urlencode', '--json',
  '-F', '--form', '--form-string',
  '-A', '--user-agent',
  '-e', '--referer',
  '-b', '--cookie',
  '-u', '--user',
  '--url',
  '-o', '--output',
  '-m', '--max-time',
  '--connect-timeout',
  '-x', '--proxy',
  '-U', '--proxy-user',
  '-c', '--cookie-jar',
  '-w', '--write-out',
  '-K', '--config',
  '--resolve',
  '--cacert', '--capath', '--cert', '--key', '-E',
  '--interface',
  '--retry', '--retry-delay', '--retry-max-time',
  '--max-redirs',
  '--limit-rate',
  '-r', '--range',
  '-T', '--upload-file',
  '--oauth2-bearer',
]);

const DATA_OPTIONS = new Set([
  '-d', '--data', '--data-raw', '--data-binary', '--data-ascii', '--data-urlencode', '--json',
]);

const FORM_OPTIONS = new Set(['-F', '--form', '--form-string']);

function decodeAnsiCEscape(text: string, index: number): { char: string; next: number } {
  const ch = text[index];
  if (ch === 'n') return { char: '\n', next: index + 1 };
  if (ch === 'r') return { char: '\r', next: index + 1 };
  if (ch === 't') return { char: '\t', next: index + 1 };
  if (ch === '\\' || ch === '\'' || ch === '"') return { char: ch, next: index + 1 };
  if (ch === 'x' && index + 2 < text.length) {
    const hex = text.slice(index + 1, index + 3);
    if (/^[0-9a-fA-F]{2}$/.test(hex)) {
      return { char: String.fromCharCode(parseInt(hex, 16)), next: index + 3 };
    }
  }
  if (ch === 'u' && index + 4 < text.length) {
    const hex = text.slice(index + 1, index + 5);
    if (/^[0-9a-fA-F]{4}$/.test(hex)) {
      return { char: String.fromCharCode(parseInt(hex, 16)), next: index + 5 };
    }
  }
  return { char: ch, next: index + 1 };
}

function tokenizeShell(input: string): string[] | null {
  const tokens: string[] = [];
  let i = 0;
  const len = input.length;

  while (i < len) {
    // Skip whitespace and unquoted backslash line continuations.
    while (i < len) {
      const ch = input[i];
      if (ch === ' ' || ch === '\t' || ch === '\r' || ch === '\n') {
        i += 1;
        continue;
      }
      if (ch === '\\' && (input[i + 1] === '\n' || (input[i + 1] === '\r' && input[i + 2] === '\n'))) {
        i += input[i + 1] === '\r' ? 3 : 2;
        continue;
      }
      break;
    }
    if (i >= len) break;

    // Stop at shell pipeline / command separator outside quotes (e.g. `curl ... | jq .`).
    const stopCh = input[i];
    if (stopCh === '|' || stopCh === ';' || stopCh === '&' || stopCh === '>' || stopCh === '<') {
      break;
    }

    let token = '';
    while (i < len) {
      const ch = input[i];
      if (ch === ' ' || ch === '\t' || ch === '\r' || ch === '\n') break;
      if (ch === '|' || ch === ';' || ch === '&' || ch === '>' || ch === '<') break;

      // Backslash outside quotes.
      if (ch === '\\') {
        if (input[i + 1] === '\n' || (input[i + 1] === '\r' && input[i + 2] === '\n')) {
          i += input[i + 1] === '\r' ? 3 : 2;
          break;
        }
        if (i + 1 < len) {
          token += input[i + 1];
          i += 2;
          continue;
        }
        return null;
      }

      // ANSI-C single-quoted string $'...' (used by Chrome DevTools Copy as cURL).
      if (ch === '$' && input[i + 1] === '\'') {
        i += 2;
        let closed = false;
        while (i < len) {
          if (input[i] === '\'') {
            i += 1;
            closed = true;
            break;
          }
          if (input[i] === '\\' && i + 1 < len) {
            const decoded = decodeAnsiCEscape(input, i + 1);
            token += decoded.char;
            i = decoded.next;
            continue;
          }
          token += input[i];
          i += 1;
        }
        if (!closed) return null;
        continue;
      }

      // Standard single-quoted string '...'.
      if (ch === '\'') {
        i += 1;
        let closed = false;
        while (i < len) {
          if (input[i] === '\'') {
            i += 1;
            closed = true;
            break;
          }
          token += input[i];
          i += 1;
        }
        if (!closed) return null;
        continue;
      }

      // Double-quoted string "...".
      if (ch === '"') {
        i += 1;
        let closed = false;
        while (i < len) {
          if (input[i] === '"') {
            i += 1;
            closed = true;
            break;
          }
          if (input[i] === '\\' && i + 1 < len) {
            const next = input[i + 1];
            if (next === '\n' || (next === '\r' && input[i + 2] === '\n')) {
              i += next === '\r' ? 3 : 2;
              continue;
            }
            if (next === '"' || next === '\\' || next === '$' || next === '`') {
              token += next;
              i += 2;
              continue;
            }
          }
          token += input[i];
          i += 1;
        }
        if (!closed) return null;
        continue;
      }

      token += ch;
      i += 1;
    }

    tokens.push(token);
    if (tokens.length > MAX_SMART_CURL_TOKENS) return null;
  }

  return tokens;
}

function parseHeaderEntry(raw: string): CurlHeader | null {
  const colonIdx = raw.indexOf(':');
  if (colonIdx <= 0) return null;
  const name = raw.slice(0, colonIdx).trim();
  if (!name) return null;
  return { name, value: raw.slice(colonIdx + 1).trim() };
}

function extractHttpUrl(candidate: string): string | null {
  if (!candidate || candidate.length > 4096) return null;
  const parsed = parseClipboardLinkTrimmed(candidate);
  if (!parsed || !parsed.httpPreviewable) return null;
  // Require an explicit scheme or well-formed host (parseClipboardLinkTrimmed validates both).
  return parsed.url.toString();
}

function parseCurlJsonBody(body: string): object | null {
  const trimmed = body.trim();
  if (!trimmed || trimmed.length > MAX_SMART_CURL_CHARS) return null;
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 123 && c0 !== 91) return null; // '{' or '['
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return parsed !== null && typeof parsed === 'object' ? parsed : null;
  } catch {
    return null;
  }
}

interface ScannedCurl {
  method: string;
  url: string;
  hasStructuredDetails: boolean;
  headers: CurlHeader[];
  body: string | null;
}

function scanCurlTokens(tokens: string[], collectPayload: boolean): ScannedCurl | null {
  if (tokens.length < 2 || !CURL_COMMAND_RE.test(tokens[0])) return null;

  let explicitMethod: string | null = null;
  let headFlag = false;
  let getFlag = false;
  let url: string | null = null;
  let headerCount = 0;
  let hasBody = false;
  let usedJsonFlag = false;
  let hasContentType = false;
  let hasAccept = false;
  const headers: CurlHeader[] = [];
  const dataParts: string[] = [];
  const formParts: string[] = [];

  const pushHeader = (name: string, value: string) => {
    headerCount += 1;
    if (headerCount > MAX_SMART_CURL_HEADERS) return false;
    const lower = name.toLowerCase();
    if (lower === 'content-type') hasContentType = true;
    if (lower === 'accept') hasAccept = true;
    if (collectPayload) headers.push({ name, value });
    return true;
  };

  let i = 1;
  while (i < tokens.length) {
    const tok = tokens[i];
    if (!tok) {
      i += 1;
      continue;
    }

    // Handle `--option=value` long option syntax.
    let opt = tok;
    let inlineValue: string | null = null;
    if (tok.startsWith('--')) {
      const eqIdx = tok.indexOf('=');
      if (eqIdx > 2) {
        opt = tok.slice(0, eqIdx);
        inlineValue = tok.slice(eqIdx + 1);
      }
    } else if (tok.length > 2 && tok[0] === '-' && tok[1] !== '-') {
      // Short option attached value like `-XPOST`, `-HAccept:...`, `-d{...}` or combined flags like `-sSL`.
      const shortOpt = tok.slice(0, 2);
      if (OPTIONS_WITH_VALUE.has(shortOpt)) {
        opt = shortOpt;
        inlineValue = tok.slice(2);
      } else {
        // Combined short flags (e.g. `-sSL`, `-iL`, `-Gs`).
        for (let k = 1; k < tok.length; k += 1) {
          if (tok[k] === 'I') headFlag = true;
          else if (tok[k] === 'G') getFlag = true;
        }
        i += 1;
        continue;
      }
    }

    const consumeValue = (): string | null => {
      if (inlineValue !== null) return inlineValue;
      if (i + 1 >= tokens.length) return null;
      i += 1;
      return tokens[i];
    };

    if (opt === '-X' || opt === '--request') {
      const val = consumeValue();
      if (!val || !/^[A-Za-z][A-Za-z0-9_-]{0,15}$/.test(val)) return null;
      explicitMethod = val.toUpperCase();
    } else if (opt === '-I' || opt === '--head') {
      headFlag = true;
    } else if (opt === '-G' || opt === '--get') {
      getFlag = true;
    } else if (opt === '--url') {
      const val = consumeValue();
      if (!val) return null;
      const parsed = extractHttpUrl(val);
      if (parsed && !url) url = parsed;
    } else if (opt === '-H' || opt === '--header') {
      const val = consumeValue();
      if (val === null) return null;
      const entry = parseHeaderEntry(val);
      if (entry && !pushHeader(entry.name, entry.value)) return null;
    } else if (opt === '-A' || opt === '--user-agent') {
      const val = consumeValue();
      if (val === null) return null;
      if (val && !pushHeader('User-Agent', val)) return null;
    } else if (opt === '-e' || opt === '--referer') {
      const val = consumeValue();
      if (val === null) return null;
      if (val && !pushHeader('Referer', val)) return null;
    } else if (opt === '-b' || opt === '--cookie') {
      const val = consumeValue();
      if (val === null) return null;
      if (val.includes('=') && !pushHeader('Cookie', val)) return null;
    } else if (opt === '-u' || opt === '--user') {
      const val = consumeValue();
      if (val === null) return null;
      if (val && !pushHeader('Authorization', `Basic ${val}`)) return null;
    } else if (opt === '--oauth2-bearer') {
      const val = consumeValue();
      if (val === null) return null;
      if (val && !pushHeader('Authorization', `Bearer ${val}`)) return null;
    } else if (DATA_OPTIONS.has(opt)) {
      const val = consumeValue();
      if (val === null) return null;
      hasBody = true;
      if (opt === '--json') usedJsonFlag = true;
      if (collectPayload) dataParts.push(val);
    } else if (FORM_OPTIONS.has(opt)) {
      const val = consumeValue();
      if (val === null) return null;
      hasBody = true;
      if (collectPayload) formParts.push(val);
    } else if (OPTIONS_WITH_VALUE.has(opt)) {
      const val = consumeValue();
      if (val === null) return null;
    } else if (!tok.startsWith('-')) {
      if (!url) {
        const parsed = extractHttpUrl(tok);
        if (parsed) url = parsed;
      }
    }

    i += 1;
  }

  if (!url) return null;

  if (usedJsonFlag && collectPayload) {
    if (!hasContentType && headerCount < MAX_SMART_CURL_HEADERS) {
      headers.push({ name: 'Content-Type', value: 'application/json' });
      headerCount += 1;
    }
    if (!hasAccept && headerCount < MAX_SMART_CURL_HEADERS) {
      headers.push({ name: 'Accept', value: 'application/json' });
      headerCount += 1;
    }
  }

  const method = explicitMethod
    ?? (getFlag ? 'GET' : hasBody ? 'POST' : headFlag ? 'HEAD' : 'GET');

  // Skip trivial bare commands like `curl https://example.com` that need no structured breakdown.
  const hasStructuredDetails = headerCount > 0 || hasBody || explicitMethod !== null || headFlag || getFlag || url.includes('?');
  if (!hasStructuredDetails) return null;

  let body: string | null = null;
  if (collectPayload && hasBody) {
    if (dataParts.length > 0) body = dataParts.join('&');
    else if (formParts.length > 0) body = formParts.join('\n');
  }

  return { method, url, hasStructuredDetails, headers, body };
}

export function stripShellPrompt(text: string): string {
  let out = text;
  if (out.startsWith('$') && out.charCodeAt(1) === 32) {
    let i = 2;
    while (i < out.length && out.charCodeAt(i) === 32) i += 1;
    if (i >= out.length) return '';
    out = out.slice(i);
  }
  if (out.startsWith('sudo') && (out.charCodeAt(4) === 32 || out.charCodeAt(4) === 9)) {
    let i = 5;
    while (i < out.length && (out.charCodeAt(i) === 32 || out.charCodeAt(i) === 9)) i += 1;
    if (i >= out.length) return '';
    out = out.slice(i);
  }
  return out;
}

/**
 * Lightweight detection marker for cURL commands.
 * Performs O(1) prefix & size rejection, allocates no formatted JSON or retained headers.
 */
export function parseSmartCurl(trimmed: string): SmartCurl | null {
  const normalized = stripShellPrompt(trimmed);
  if (!normalized || normalized.length > MAX_SMART_CURL_CHARS) return null;
  if (!CURL_PREFIX_RE.test(normalized)) return null;
  const tokens = tokenizeShell(normalized);
  if (!tokens) return null;
  return scanCurlTokens(tokens, false) ? { kind: 'curl' } : null;
}

/**
 * On-demand lazy parser called only when the user switches to the Request tab.
 */
export function parseCurlRequest(raw: string): ParsedCurlRequest | null {
  const { trimmed } = trimClassifyNoiseBounds(raw);
  const normalized = stripShellPrompt(trimmed);
  if (!normalized || normalized.length > MAX_SMART_CURL_CHARS) return null;
  if (!CURL_PREFIX_RE.test(normalized)) return null;
  const tokens = tokenizeShell(normalized);
  if (!tokens) return null;
  const scanned = scanCurlTokens(tokens, true);
  if (!scanned) return null;

  let body = scanned.body;
  let bodyIsJson = false;
  if (body !== null) {
    const parsed = parseCurlJsonBody(body);
    if (parsed !== null) {
      body = formatParsedJson(parsed, body, true) ?? body;
      bodyIsJson = true;
    }
  }

  return {
    method: scanned.method,
    url: scanned.url,
    headers: scanned.headers,
    body,
    bodyIsJson,
  };
}
