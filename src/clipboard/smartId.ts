export interface SmartId {
  kind: 'id';
  format: 'uuid' | 'ulid' | 'objectId';
  typeLabel: string;
  epochMs: number | null;
  iso: string | null;
  timestampUnit: 'seconds' | 'milliseconds' | null;
  compact: string | null;
  uuidEquivalent: string | null;
  hex: string | null;
}

const UUID_RE = /^(?:urn:uuid:)?([0-9a-f]{8})-([0-9a-f]{4})-([0-9a-f]{4})-([0-9a-f]{4})-([0-9a-f]{12})$/i;
const WRAPPED_OBJECT_ID_RE = /^(?:new +)?ObjectId\( *['"]([0-9a-f]{24})['"] *\)$/i;
const BARE_OBJECT_ID_RE = /^[0-9a-f]{24}$/i;

// 100-nanosecond intervals between 1582-10-15T00:00:00Z and 1970-01-01T00:00:00Z.
const UUID_GREGORIAN_OFFSET_100NS = 122192928000000000n;
const MIN_ID_EPOCH_MS = 1_000_000_000_000; // 2001-09-09T01:46:40Z
const MAX_ID_EPOCH_MS = 4_102_444_800_000; // 2100-01-01T00:00:00Z
const MIN_BARE_OBJECT_ID_SECONDS = 1_262_304_000; // 2010-01-01T00:00:00Z
const MAX_BARE_OBJECT_ID_SECONDS = 2_208_988_800; // 2040-01-01T00:00:00Z

const CROCKFORD_ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
const CROCKFORD_VALUES = new Int8Array(128).fill(-1);
for (let i = 0; i < CROCKFORD_ALPHABET.length; i += 1) {
  const upper = CROCKFORD_ALPHABET.charCodeAt(i);
  CROCKFORD_VALUES[upper] = i;
  if (upper >= 65 && upper <= 90) {
    CROCKFORD_VALUES[upper + 32] = i;
  }
}

function isTrivialHexPattern(hex: string): boolean {
  const lower = hex.toLowerCase();
  const first = lower.charCodeAt(0);
  let allSame = true;
  for (let i = 1; i < lower.length; i += 1) {
    if (lower.charCodeAt(i) !== first) {
      allSame = false;
      break;
    }
  }
  if (allSame) return true;
  return '0123456789abcdef0123456789abcdef'.includes(lower)
    || 'fedcba9876543210fedcba9876543210'.includes(lower);
}

function extractGregorianUuidMs(ticks: bigint): number | null {
  if (ticks < UUID_GREGORIAN_OFFSET_100NS) return null;
  const ms = (ticks - UUID_GREGORIAN_OFFSET_100NS) / 10000n;
  if (ms < 0n || ms > BigInt(MAX_ID_EPOCH_MS)) return null;
  return Number(ms);
}

function parseUuid(trimmed: string): SmartId | null {
  if (trimmed.length !== 36 && trimmed.length !== 45) return null;
  const match = UUID_RE.exec(trimmed);
  if (!match) return null;

  const compact = `${match[1]}${match[2]}${match[3]}${match[4]}${match[5]}`.toLowerCase();
  if (compact === '00000000000000000000000000000000') {
    return {
      kind: 'id',
      format: 'uuid',
      typeLabel: 'Nil UUID',
      epochMs: null,
      iso: null,
      timestampUnit: null,
      compact,
      uuidEquivalent: null,
      hex: null,
    };
  }
  if (compact === 'ffffffffffffffffffffffffffffffff') {
    return {
      kind: 'id',
      format: 'uuid',
      typeLabel: 'Max UUID',
      epochMs: null,
      iso: null,
      timestampUnit: null,
      compact,
      uuidEquivalent: null,
      hex: null,
    };
  }

  const version = Number.parseInt(compact[12], 16);
  const variant = Number.parseInt(compact[16], 16);
  if (version < 1 || version > 8 || (variant & 0xc) !== 0x8) return null;

  let epochMs: number | null = null;
  if (version === 7) {
    const ms = Number.parseInt(compact.slice(0, 12), 16);
    if (Number.isSafeInteger(ms) && ms >= 0 && ms <= MAX_ID_EPOCH_MS) {
      epochMs = ms;
    }
  } else if (version === 1) {
    const ticks = BigInt(`0x${compact.slice(13, 16)}${compact.slice(8, 12)}${compact.slice(0, 8)}`);
    epochMs = extractGregorianUuidMs(ticks);
  } else if (version === 6) {
    const ticks = BigInt(`0x${compact.slice(0, 12)}${compact.slice(13, 16)}`);
    epochMs = extractGregorianUuidMs(ticks);
  }

  return {
    kind: 'id',
    format: 'uuid',
    typeLabel: `UUID v${version}`,
    epochMs,
    iso: epochMs !== null ? new Date(epochMs).toISOString() : null,
    timestampUnit: epochMs !== null ? 'milliseconds' : null,
    compact,
    uuidEquivalent: null,
    hex: null,
  };
}

function parseUlid(trimmed: string): SmartId | null {
  if (trimmed.length !== 26) return null;
  const firstCode = trimmed.charCodeAt(0);
  if (firstCode < 48 || firstCode > 55) return null; // '0'..'7'

  let hasDigit = false;
  let hasLetter = false;
  let allSame = true;
  let timestamp = 0;
  let bits = 0n;

  for (let i = 0; i < 26; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code >= 128) return null;
    const value = CROCKFORD_VALUES[code];
    if (value < 0) return null;
    if (code >= 48 && code <= 57) hasDigit = true;
    else hasLetter = true;
    if (i > 0 && code !== firstCode) allSame = false;
    if (i < 10) timestamp = timestamp * 32 + value;
    bits = (bits << 5n) | BigInt(value);
  }

  if (!hasDigit || !hasLetter || allSame) return null;
  if (timestamp < MIN_ID_EPOCH_MS || timestamp > MAX_ID_EPOCH_MS) return null;

  const hex32 = bits.toString(16).padStart(32, '0');
  const uuidEquivalent = `${hex32.slice(0, 8)}-${hex32.slice(8, 12)}-${hex32.slice(12, 16)}-${hex32.slice(16, 20)}-${hex32.slice(20)}`;
  return {
    kind: 'id',
    format: 'ulid',
    typeLabel: 'ULID',
    epochMs: timestamp,
    iso: new Date(timestamp).toISOString(),
    timestampUnit: 'milliseconds',
    compact: null,
    uuidEquivalent,
    hex: null,
  };
}

function parseObjectId(trimmed: string): SmartId | null {
  let rawHex: string | null = null;
  let wrapped = false;

  if (trimmed.length === 24) {
    if (!BARE_OBJECT_ID_RE.test(trimmed) || isTrivialHexPattern(trimmed)) return null;
    rawHex = trimmed.toLowerCase();
  } else if (trimmed.length >= 36 && trimmed.length <= 52) {
    const match = WRAPPED_OBJECT_ID_RE.exec(trimmed);
    if (!match) return null;
    rawHex = match[1].toLowerCase();
    wrapped = true;
  } else {
    return null;
  }

  const seconds = Number.parseInt(rawHex.slice(0, 8), 16);
  const minSeconds = wrapped ? MIN_ID_EPOCH_MS / 1000 : MIN_BARE_OBJECT_ID_SECONDS;
  const maxSeconds = wrapped ? MAX_ID_EPOCH_MS / 1000 : MAX_BARE_OBJECT_ID_SECONDS;
  if (!Number.isSafeInteger(seconds) || seconds < minSeconds || seconds > maxSeconds) return null;

  const epochMs = seconds * 1000;
  return {
    kind: 'id',
    format: 'objectId',
    typeLabel: 'ObjectId',
    epochMs,
    iso: new Date(epochMs).toISOString(),
    timestampUnit: 'seconds',
    compact: null,
    uuidEquivalent: null,
    hex: wrapped ? rawHex : null,
  };
}

export function parseSmartId(trimmed: string): SmartId | null {
  const len = trimmed.length;
  if (len < 24 || len > 52 || trimmed.indexOf('\n') !== -1 || trimmed.indexOf('\r') !== -1) return null;
  return parseUuid(trimmed) ?? parseUlid(trimmed) ?? parseObjectId(trimmed);
}
