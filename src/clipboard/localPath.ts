export type LocalPathPlatform = 'macos' | 'windows' | 'linux' | 'other';

const MAX_LOCAL_PATH_CHARS = 4096;
const PATH_CONTROL_RE = /[\x00-\x1f\x7f\u2028\u2029]/;
const REGEX_LITERAL_META_RE = /[\^$[\]()|\\+*?]/;
const MACOS_ROOT_DIRS = new Set([
  'Applications', 'Library', 'System', 'Users', 'Volumes',
  'bin', 'cores', 'etc', 'home', 'nix', 'opt', 'private', 'sbin', 'tmp', 'usr', 'var',
]);
const WINDOWS_RESERVED_NAMES = new Set([
  'CON', 'PRN', 'AUX', 'NUL',
  'COM1', 'COM2', 'COM3', 'COM4', 'COM5', 'COM6', 'COM7', 'COM8', 'COM9',
  'LPT1', 'LPT2', 'LPT3', 'LPT4', 'LPT5', 'LPT6', 'LPT7', 'LPT8', 'LPT9',
]);

/** Validates a Windows drive path (`C:\...` or `C:/...`), rejecting stray colons and reserved device names. */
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

function unquoteLocalPath(value: string, allowTruncatedQuote: boolean): string | null {
  const first = value[0];
  const last = value[value.length - 1];
  if (first === '"' || first === '\'') {
    if (last === first) {
      const inner = value.slice(1, -1);
      if (inner.includes(first)) return null;
      return inner.trim();
    }
    if (allowTruncatedQuote) {
      const inner = value.slice(1);
      if (inner.includes(first)) return null;
      return inner.trimStart();
    }
  }
  return value;
}

function isAsciiLetter(code: number): boolean {
  return (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
}

/** Validates single-line plain text as a local file path scoped to the active OS platform without filesystem I/O. */
export function isLocalFilePathText(
  value: string,
  options?: { allowTruncatedQuote?: boolean; platform?: LocalPathPlatform },
): boolean {
  if (value.length < 2 || value.length > MAX_LOCAL_PATH_CHARS + 2 || PATH_CONTROL_RE.test(value)) {
    return false;
  }
  const unquoted = unquoteLocalPath(value, options?.allowTruncatedQuote ?? false);
  if (!unquoted || unquoted.length < 2 || unquoted.length > MAX_LOCAL_PATH_CHARS) return false;

  const platform = options?.platform;
  const allowMacos = platform === undefined || platform === 'other' || platform === 'macos';
  const allowWindows = platform === undefined || platform === 'other' || platform === 'windows';

  const first = unquoted[0];
  if (first === '~') {
    const second = unquoted[1];
    if (second === '/') return allowMacos || allowWindows;
    if (second === '\\') return allowWindows;
    return false;
  }
  if (first === '/') {
    if (!allowMacos) return false;
    if (unquoted[1] === '/') return false;
    const nextSlash = unquoted.indexOf('/', 1);
    const firstSegment = nextSlash === -1 ? unquoted.slice(1) : unquoted.slice(1, nextSlash);
    if (!MACOS_ROOT_DIRS.has(firstSegment)) return false;
    // Avoid matching regex literals such as `/tmp/[a-z]+/gi`.
    const lastSlash = unquoted.lastIndexOf('/');
    if (lastSlash > 1 && /^[dgimsuvy]*$/.test(unquoted.slice(lastSlash + 1))) {
      const body = unquoted.slice(1, lastSlash);
      if (REGEX_LITERAL_META_RE.test(body)) return false;
    }
    return true;
  }
  if (first === '\\') {
    if (!allowWindows) return false;
    if (unquoted.startsWith('\\\\?\\')) {
      return isSafeWindowsDrivePath(unquoted.slice(4));
    }
    return false; // Reject UNC shares like `\\server\share`.
  }
  if (isAsciiLetter(unquoted.charCodeAt(0)) && unquoted[1] === ':') {
    return allowWindows && isSafeWindowsDrivePath(unquoted);
  }
  return false;
}
