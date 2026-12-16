export interface SmartNumber {
  kind: 'number';
  dec: string;
  hex: string;
  bin: string;
  oct: string;
  permissions: string | null;
}

function formatUnixPermissions(mode: number): string {
  const special = (mode >> 9) & 0o7;
  const owner = (mode >> 6) & 0o7;
  const group = (mode >> 3) & 0o7;
  const other = mode & 0o7;

  const triplet = (bits: number, specialBit: boolean, specialLower: string, specialUpper: string) => {
    const r = (bits & 4) ? 'r' : '-';
    const w = (bits & 2) ? 'w' : '-';
    const exec = Boolean(bits & 1);
    const x = specialBit ? (exec ? specialLower : specialUpper) : (exec ? 'x' : '-');
    return `${r}${w}${x}`;
  };

  return (
    triplet(owner, Boolean(special & 4), 's', 'S')
    + triplet(group, Boolean(special & 2), 's', 'S')
    + triplet(other, Boolean(special & 1), 't', 'T')
  );
}

function buildSmartNumber(value: bigint, permissions: string | null): SmartNumber {
  return {
    kind: 'number',
    dec: value.toString(10),
    hex: `0x${value.toString(16).toUpperCase()}`,
    bin: `0b${value.toString(2)}`,
    oct: `0o${value.toString(8)}`,
    permissions,
  };
}

export function parseSmartNumber(trimmed: string): SmartNumber | null {
  if (trimmed.length < 3 || trimmed.length > 96 || trimmed.indexOf('\n') !== -1 || trimmed.indexOf('\r') !== -1) return null;
  if (trimmed.charCodeAt(0) !== 48) return null; // Must start with '0' (0x / 0b / 0o).

  // Hex literal: 0xFF, 0x1A_2B (1..16 hex digits)
  const hexMatch = /^0[xX]([0-9a-fA-F](?:_?[0-9a-fA-F]){0,15})$/.exec(trimmed);
  if (hexMatch) {
    const clean = hexMatch[1].replace(/_/g, '');
    return buildSmartNumber(BigInt(`0x${clean}`), null);
  }

  // Binary literal: 0b1010, 0b1111_0000 (1..64 binary digits)
  const binMatch = /^0[bB]([01](?:_?[01]){0,63})$/.exec(trimmed);
  if (binMatch) {
    const clean = binMatch[1].replace(/_/g, '');
    return buildSmartNumber(BigInt(`0b${clean}`), null);
  }

  // Octal literal: 0o755, 0o4755 (1..22 octal digits)
  const octMatch = /^0[oO]([0-7](?:_?[0-7]){0,21})$/.exec(trimmed);
  if (octMatch) {
    const clean = octMatch[1].replace(/_/g, '');
    const value = BigInt(`0o${clean}`);
    const permissions = clean.length >= 3 && clean.length <= 4 && value <= 0o7777n
      ? formatUnixPermissions(Number(value))
      : null;
    return buildSmartNumber(value, permissions);
  }

  return null;
}
