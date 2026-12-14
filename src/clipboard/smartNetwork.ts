export type SmartIpScope =
  | 'private'
  | 'public'
  | 'loopback'
  | 'linkLocal'
  | 'cgnat'
  | 'multicast'
  | 'broadcast'
  | 'unspecified'
  | 'documentation'
  | 'reserved';

export interface SmartIp {
  kind: 'ip';
  ip: string;
  prefix: number;
  scope: SmartIpScope;
  network: string;
  netmask: string;
  broadcast: string | null;
  hostRange: string;
  usableHosts: string;
}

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

const IPV4_DOTTED_RE = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;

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

export function parseSmartIp(trimmed: string): SmartIp | null {
  if (trimmed.length < 9 || trimmed.length > 18 || trimmed.indexOf('.') === -1) return null;
  const slashIdx = trimmed.indexOf('/');
  if (slashIdx === -1 || trimmed.indexOf('/', slashIdx + 1) !== -1) return null;
  const firstCode = trimmed.charCodeAt(0);
  if (firstCode < 48 || firstCode > 57) return null;

  const prefix = parseBoundedUint(trimmed.slice(slashIdx + 1), 2, 32);
  if (prefix === null) return null;

  const octets = parseIpv4Octets(trimmed.slice(0, slashIdx));
  if (!octets) return null;
  const [a, b, c, d] = octets;

  const ipInt = (((a << 24) | (b << 16) | (c << 8) | d) >>> 0);
  const ip = `${a}.${b}.${c}.${d}`;
  const scope = classifyIpv4Scope(a, b, c, d);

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
    ip,
    prefix,
    scope,
    network,
    netmask,
    broadcast,
    hostRange,
    usableHosts: usableHostsCount.toLocaleString('en'),
  };
}
