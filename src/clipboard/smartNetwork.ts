export type SmartIpScope =
  | 'private'
  | 'public'
  | 'loopback'
  | 'linkLocal'
  | 'uniqueLocal'
  | 'cgnat'
  | 'multicast'
  | 'broadcast'
  | 'unspecified'
  | 'documentation'
  | 'reserved';

export interface SmartIp {
  kind: 'ip';
  version: 4 | 6;
  ip: string;
  prefix: number | null;
  scope: SmartIpScope;
  network: string | null;
  netmask: string | null;
  broadcast: string | null;
  hostRange: string | null;
  usableHosts: string | null;
  expanded: string | null;
  mappedIpv4: string | null;
  mappedIpv6: string | null;
  integer: string | null;
}

const IPV4_DOTTED_RE = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;
const HEX_GROUP_RE = /^[0-9a-fA-F]{1,4}$/;
const MAX_READABLE_IPV6_HOST_COUNT = 1_000_000_000_000n;

function parseBoundedUint(part: string, maxLen: number, maxValue: number): number | null {
  if (part.length < 1 || part.length > maxLen) return null;
  if (part.length > 1 && part.charCodeAt(0) === 48) return null;
  let value = 0;
  for (let i = 0; i < part.length; i += 1) {
    const c = part.charCodeAt(i);
    if (c < 48 || c > 57) return null;
    value = value * 10 + (c - 48);
  }
  return value <= maxValue ? value : null;
}

function intToIpv4(value: number): string {
  return `${(value >>> 24) & 255}.${(value >>> 16) & 255}.${(value >>> 8) & 255}.${value & 255}`;
}

function classifyIpv4Scope(a: number, b: number, c: number, d: number): SmartIpScope {
  if (a === 255 && b === 255 && c === 255 && d === 255) return 'broadcast';
  if (a === 0) return 'unspecified';
  if (a === 127) return 'loopback';
  if (a === 10) return 'private';
  if (a === 172 && b >= 16 && b <= 31) return 'private';
  if (a === 192 && b === 168) return 'private';
  if (a === 100 && b >= 64 && b <= 127) return 'cgnat';
  if (a === 169 && b === 254) return 'linkLocal';
  if (a >= 224 && a <= 239) return 'multicast';
  if (a >= 240) return 'reserved';
  if ((a === 192 && b === 0 && c === 2) || (a === 198 && b === 51 && c === 100) || (a === 203 && b === 0 && c === 113)) {
    return 'documentation';
  }
  if ((a === 192 && b === 0 && c === 0) || (a === 198 && (b & 0xfe) === 18)) {
    return 'reserved';
  }
  return 'public';
}

export function isRestrictedIpv4Address(host: string): boolean {
  const match = IPV4_DOTTED_RE.exec(host);
  if (!match) return false;
  const a = Number(match[1]);
  const b = Number(match[2]);
  const c = Number(match[3]);
  const d = Number(match[4]);
  if (a > 255 || b > 255 || c > 255 || d > 255) return true;
  return classifyIpv4Scope(a, b, c, d) !== 'public';
}

function parseIpv4Octets(ip: string): [number, number, number, number] | null {
  const parts = ip.split('.');
  if (parts.length !== 4) return null;
  const a = parseBoundedUint(parts[0], 3, 255);
  const b = parseBoundedUint(parts[1], 3, 255);
  const c = parseBoundedUint(parts[2], 3, 255);
  const d = parseBoundedUint(parts[3], 3, 255);
  return a !== null && b !== null && c !== null && d !== null ? [a, b, c, d] : null;
}

function parseIpv6SegmentList(tokens: string[], allowEmbeddedIpv4: boolean): number[] | null {
  const groups: number[] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    if (!token) return null;
    if (allowEmbeddedIpv4 && i === tokens.length - 1 && token.includes('.')) {
      const octets = parseIpv4Octets(token);
      if (!octets) return null;
      groups.push((octets[0] << 8) | octets[1], (octets[2] << 8) | octets[3]);
    } else {
      if (!HEX_GROUP_RE.test(token)) return null;
      groups.push(Number.parseInt(token, 16));
    }
  }
  return groups;
}

function parseIpv6Address(ip: string): bigint | null {
  if (ip.length < 2 || ip.length > 45 || !ip.includes(':') || ip.includes('%') || ip.includes(':::')) {
    return null;
  }
  for (let i = 0; i < ip.length; i += 1) {
    const ch = ip.charCodeAt(i);
    const isValid = ch === 58 // ':'
      || ch === 46 // '.'
      || (ch >= 48 && ch <= 57)
      || (ch >= 65 && ch <= 70)
      || (ch >= 97 && ch <= 102);
    if (!isValid) return null;
  }

  const dblIdx = ip.indexOf('::');
  let hextets: number[];
  if (dblIdx !== -1) {
    if (ip.indexOf('::', dblIdx + 2) !== -1) return null;
    const leftRaw = ip.slice(0, dblIdx);
    const rightRaw = ip.slice(dblIdx + 2);
    if (leftRaw.startsWith(':') || leftRaw.endsWith(':') || rightRaw.startsWith(':') || rightRaw.endsWith(':')) {
      return null;
    }
    const leftTokens = leftRaw ? leftRaw.split(':') : [];
    const rightTokens = rightRaw ? rightRaw.split(':') : [];
    const leftGroups = parseIpv6SegmentList(leftTokens, false);
    const rightGroups = parseIpv6SegmentList(rightTokens, true);
    if (!leftGroups || !rightGroups) return null;
    const total = leftGroups.length + rightGroups.length;
    if (total >= 8) return null;
    hextets = [...leftGroups, ...Array<number>(8 - total).fill(0), ...rightGroups];
  } else {
    if (ip.startsWith(':') || ip.endsWith(':')) return null;
    const groups = parseIpv6SegmentList(ip.split(':'), true);
    if (!groups || groups.length !== 8) return null;
    hextets = groups;
  }

  let addr = 0n;
  for (const h of hextets) {
    addr = (addr << 16n) | BigInt(h);
  }
  return addr;
}

function ipv6ToHextets(addr: bigint): number[] {
  const hextets = new Array<number>(8);
  for (let i = 7; i >= 0; i -= 1) {
    hextets[i] = Number((addr >> BigInt((7 - i) * 16)) & 0xffffn);
  }
  return hextets;
}

function formatIpv6Expanded(addr: bigint): string {
  return ipv6ToHextets(addr).map((h) => h.toString(16).padStart(4, '0')).join(':');
}

function formatIpv6Compressed(addr: bigint): string {
  if ((addr >> 32n) === 0xffffn) {
    const low = Number(addr & 0xffff_ffffn);
    return `::ffff:${intToIpv4(low)}`;
  }
  const hextets = ipv6ToHextets(addr);
  let bestStart = -1;
  let bestLen = 0;
  let curStart = -1;
  let curLen = 0;
  for (let i = 0; i < 8; i += 1) {
    if (hextets[i] === 0) {
      if (curStart === -1) {
        curStart = i;
        curLen = 1;
      } else {
        curLen += 1;
      }
      if (curLen > bestLen) {
        bestStart = curStart;
        bestLen = curLen;
      }
    } else {
      curStart = -1;
      curLen = 0;
    }
  }
  if (bestLen < 2) {
    return hextets.map((h) => h.toString(16)).join(':');
  }
  const before = hextets.slice(0, bestStart).map((h) => h.toString(16)).join(':');
  const after = hextets.slice(bestStart + bestLen).map((h) => h.toString(16)).join(':');
  return `${before}::${after}`;
}

function extractMappedIpv4(addr: bigint): string | null {
  if ((addr >> 32n) !== 0xffffn) return null;
  return intToIpv4(Number(addr & 0xffff_ffffn));
}

function classifyIpv6Scope(addr: bigint): SmartIpScope {
  if (addr === 0n) return 'unspecified';
  if (addr === 1n) return 'loopback';
  if ((addr >> 120n) === 0xffn) return 'multicast';
  if ((addr >> 118n) === 0x3fan) return 'linkLocal';
  if ((addr >> 121n) === 0x7en) return 'uniqueLocal';
  if ((addr >> 96n) === 0x20010db8n) return 'documentation';
  if ((addr >> 32n) === 0xffffn) {
    const low = Number(addr & 0xffff_ffffn);
    return classifyIpv4Scope((low >>> 24) & 255, (low >>> 16) & 255, (low >>> 8) & 255, low & 255);
  }
  if ((addr >> 125n) === 0x1n) return 'public';
  return 'reserved';
}

function formatIpv6UsableHosts(hostBits: number): string {
  const count = 1n << BigInt(hostBits);
  return count <= MAX_READABLE_IPV6_HOST_COUNT
    ? Number(count).toLocaleString('en')
    : `2^${hostBits}`;
}

export function isIpv4OrCidr(trimmed: string): boolean {
  const len = trimmed.length;
  if (len < 7 || len > 18 || trimmed.indexOf('.') === -1) return false;
  const firstCode = trimmed.charCodeAt(0);
  if (firstCode < 48 || firstCode > 57) return false;

  const slashIdx = trimmed.indexOf('/');
  let ipPart = trimmed;
  if (slashIdx !== -1) {
    if (trimmed.indexOf('/', slashIdx + 1) !== -1) return false;
    if (parseBoundedUint(trimmed.slice(slashIdx + 1), 2, 32) === null) return false;
    ipPart = trimmed.slice(0, slashIdx);
  }

  return parseIpv4Octets(ipPart) !== null;
}

export function isIpv6OrCidr(trimmed: string): boolean {
  const len = trimmed.length;
  if (len < 2 || len > 49 || !trimmed.includes(':')) return false;
  const slashIdx = trimmed.indexOf('/');
  let ipPart = trimmed;
  if (slashIdx !== -1) {
    if (trimmed.indexOf('/', slashIdx + 1) !== -1) return false;
    if (parseBoundedUint(trimmed.slice(slashIdx + 1), 3, 128) === null) return false;
    ipPart = trimmed.slice(0, slashIdx);
  }
  return parseIpv6Address(ipPart) !== null;
}

export function isIpOrCidr(trimmed: string): boolean {
  return isIpv4OrCidr(trimmed) || isIpv6OrCidr(trimmed);
}

function parseSmartIpv4(trimmed: string): SmartIp | null {
  if (trimmed.length < 7 || trimmed.length > 18 || trimmed.indexOf('.') === -1) return null;
  const firstCode = trimmed.charCodeAt(0);
  if (firstCode < 48 || firstCode > 57) return null;

  const slashIdx = trimmed.indexOf('/');
  let prefix: number | null = null;
  let ipPart = trimmed;
  if (slashIdx !== -1) {
    if (trimmed.indexOf('/', slashIdx + 1) !== -1) return null;
    prefix = parseBoundedUint(trimmed.slice(slashIdx + 1), 2, 32);
    if (prefix === null) return null;
    ipPart = trimmed.slice(0, slashIdx);
  }

  const octets = parseIpv4Octets(ipPart);
  if (!octets) return null;
  const [a, b, c, d] = octets;

  const ipInt = (((a << 24) | (b << 16) | (c << 8) | d) >>> 0);
  const ip = `${a}.${b}.${c}.${d}`;
  const scope = classifyIpv4Scope(a, b, c, d);

  if (prefix === null) {
    return {
      kind: 'ip',
      version: 4,
      ip,
      prefix: null,
      scope,
      network: null,
      netmask: null,
      broadcast: null,
      hostRange: null,
      usableHosts: null,
      expanded: null,
      mappedIpv4: null,
      mappedIpv6: `::ffff:${ip}`,
      integer: String(ipInt),
    };
  }

  const maskInt = prefix === 0 ? 0 : (0xffffffff << (32 - prefix)) >>> 0;
  const networkInt = (ipInt & maskInt) >>> 0;
  const broadcastInt = (networkInt | (~maskInt >>> 0)) >>> 0;
  const network = intToIpv4(networkInt);
  const netmask = intToIpv4(maskInt);

  let broadcast: string | null = null;
  let hostRange: string;
  let usableHostsCount: number;
  if (prefix === 32) {
    hostRange = network;
    usableHostsCount = 1;
  } else if (prefix === 31) {
    hostRange = `${network} - ${intToIpv4(broadcastInt)}`;
    usableHostsCount = 2;
  } else {
    broadcast = intToIpv4(broadcastInt);
    hostRange = `${intToIpv4((networkInt + 1) >>> 0)} - ${intToIpv4((broadcastInt - 1) >>> 0)}`;
    usableHostsCount = 2 ** (32 - prefix) - 2;
  }

  return {
    kind: 'ip',
    version: 4,
    ip,
    prefix,
    scope,
    network,
    netmask,
    broadcast,
    hostRange,
    usableHosts: usableHostsCount.toLocaleString('en'),
    expanded: null,
    mappedIpv4: null,
    mappedIpv6: null,
    integer: null,
  };
}

function parseSmartIpv6(trimmed: string): SmartIp | null {
  if (trimmed.length < 2 || trimmed.length > 49 || !trimmed.includes(':')) return null;
  const slashIdx = trimmed.indexOf('/');
  let prefix: number | null = null;
  let ipPart = trimmed;
  if (slashIdx !== -1) {
    if (trimmed.indexOf('/', slashIdx + 1) !== -1) return null;
    prefix = parseBoundedUint(trimmed.slice(slashIdx + 1), 3, 128);
    if (prefix === null) return null;
    ipPart = trimmed.slice(0, slashIdx);
  }

  const addr = parseIpv6Address(ipPart);
  if (addr === null) return null;

  const ip = formatIpv6Compressed(addr);
  const expanded = formatIpv6Expanded(addr);
  const mappedIpv4 = extractMappedIpv4(addr);
  const scope = classifyIpv6Scope(addr);

  if (prefix === null) {
    return {
      kind: 'ip',
      version: 6,
      ip,
      prefix: null,
      scope,
      network: null,
      netmask: null,
      broadcast: null,
      hostRange: null,
      usableHosts: null,
      expanded,
      mappedIpv4,
      mappedIpv6: null,
      integer: null,
    };
  }

  const hostBits = 128 - prefix;
  const mask = hostBits === 128 ? 0n : (((1n << 128n) - 1n) ^ ((1n << BigInt(hostBits)) - 1n));
  const networkInt = addr & mask;
  const lastInt = networkInt | ((1n << BigInt(hostBits)) - 1n);
  const networkBase = formatIpv6Compressed(networkInt);
  const hostRange = prefix === 128
    ? networkBase
    : `${networkBase} - ${formatIpv6Compressed(lastInt)}`;

  return {
    kind: 'ip',
    version: 6,
    ip,
    prefix,
    scope,
    network: `${networkBase}/${prefix}`,
    netmask: null,
    broadcast: null,
    hostRange,
    usableHosts: formatIpv6UsableHosts(hostBits),
    expanded,
    mappedIpv4,
    mappedIpv6: null,
    integer: null,
  };
}

export function parseSmartIp(trimmed: string): SmartIp | null {
  return parseSmartIpv4(trimmed) ?? parseSmartIpv6(trimmed);
}
