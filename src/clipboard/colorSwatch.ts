export type SwatchTone = 'dark' | 'light';

const DARK_LUMINANCE_MAX = 0.045;
const LIGHT_LUMINANCE_MIN = 0.72;
const OKLCH_DARK_MAX = 0.36;
const OKLCH_LIGHT_MIN = 0.9;
const CHECK_DARK_THRESHOLD = 0.2;

function toLinearSrgb(channel: number): number {
  const c = Math.max(0, Math.min(255, channel)) / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function relativeLuminance(r: number, g: number, b: number): number {
  return 0.2126 * toLinearSrgb(r) + 0.7152 * toLinearSrgb(g) + 0.0722 * toLinearSrgb(b);
}

function hslToRgb(hDeg: number, sPct: number, lPct: number): [number, number, number] {
  const h = (((hDeg % 360) + 360) % 360) / 360;
  const s = Math.max(0, Math.min(100, sPct)) / 100;
  const l = Math.max(0, Math.min(100, lPct)) / 100;
  if (s === 0) {
    const v = Math.round(l * 255);
    return [v, v, v];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const hue2rgb = (t: number) => {
    let wrapped = t;
    if (wrapped < 0) wrapped += 1;
    if (wrapped > 1) wrapped -= 1;
    if (wrapped < 1 / 6) return p + (q - p) * 6 * wrapped;
    if (wrapped < 1 / 2) return q;
    if (wrapped < 2 / 3) return p + (q - p) * (2 / 3 - wrapped) * 6;
    return p;
  };
  return [hue2rgb(h + 1 / 3) * 255, hue2rgb(h) * 255, hue2rgb(h - 1 / 3) * 255];
}

function parseHexRgb(cssColor: string): [number, number, number] | null {
  const hex = cssColor.slice(1);
  let pairs: [string, string, string];
  if (hex.length === 3 || hex.length === 4) {
    pairs = [hex[0] + hex[0], hex[1] + hex[1], hex[2] + hex[2]];
  } else if (hex.length === 6 || hex.length === 8) {
    pairs = [hex.slice(0, 2), hex.slice(2, 4), hex.slice(4, 6)];
  } else {
    return null;
  }
  const r = Number.parseInt(pairs[0], 16);
  const g = Number.parseInt(pairs[1], 16);
  const b = Number.parseInt(pairs[2], 16);
  return Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b) ? null : [r, g, b];
}

function toneFromRgb(r: number, g: number, b: number): SwatchTone | undefined {
  const lum = relativeLuminance(r, g, b);
  if (lum < DARK_LUMINANCE_MAX) return 'dark';
  if (lum > LIGHT_LUMINANCE_MIN) return 'light';
  return undefined;
}

/**
 * Classifies an opaque swatch as `'dark'` or `'light'` when its luminance sits
 * close to dark/light window surfaces so CSS can apply a subtle hairline only
 * where needed and leave mid-contrast swatches borderless.
 */
export function swatchTone(cssColor: string, hasAlpha = false): SwatchTone | undefined {
  if (hasAlpha) return undefined;
  const trimmed = cssColor.trim();
  if (trimmed.startsWith('#')) {
    const rgb = parseHexRgb(trimmed);
    return rgb ? toneFromRgb(rgb[0], rgb[1], rgb[2]) : undefined;
  }

  const rgbMatch = /^rgb\(\s*([0-9.]+)(%?)\s+([0-9.]+)(%?)\s+([0-9.]+)(%?)(?:\s*\/[^)]+)?\s*\)$/i.exec(trimmed);
  if (rgbMatch) {
    const scale = (v: string, pct: string) => {
      const n = Number(v);
      return pct === '%' ? (n / 100) * 255 : n;
    };
    return toneFromRgb(
      scale(rgbMatch[1], rgbMatch[2]),
      scale(rgbMatch[3], rgbMatch[4]),
      scale(rgbMatch[5], rgbMatch[6]),
    );
  }

  const hslMatch = /^hsl\(\s*(-?[0-9.]+)(?:deg)?\s+([0-9.]+)%\s+([0-9.]+)%(?:\s*\/[^)]+)?\s*\)$/i.exec(trimmed);
  if (hslMatch) {
    const [r, g, b] = hslToRgb(Number(hslMatch[1]), Number(hslMatch[2]), Number(hslMatch[3]));
    return toneFromRgb(r, g, b);
  }

  const oklchMatch = /^oklch\(\s*([0-9.]+)(%?)\s+[^)]+\)$/i.exec(trimmed);
  if (oklchMatch) {
    const rawL = Number(oklchMatch[1]);
    const l = oklchMatch[2] === '%' ? rawL / 100 : rawL;
    if (l <= OKLCH_DARK_MAX) return 'dark';
    if (l >= OKLCH_LIGHT_MIN) return 'light';
    return undefined;
  }

  return undefined;
}

/** Picks a high-contrast checkmark ink color (`>= 4.2:1`) for a solid `#RRGGBB` swatch. */
export function swatchCheckColor(hex: string): '#141518' | '#FFFFFF' {
  const trimmed = hex.trim();
  const rgb = trimmed.startsWith('#') ? parseHexRgb(trimmed) : null;
  if (!rgb) return '#FFFFFF';
  return relativeLuminance(rgb[0], rgb[1], rgb[2]) > CHECK_DARK_THRESHOLD ? '#141518' : '#FFFFFF';
}
