export interface ParsedClipboardColor {
  kind: 'color';
  cssColor: string;
  hasAlpha: boolean;
}

export interface SmartColor {
  kind: 'color';
  cssColor: string;
  hasAlpha: boolean;
  hex: string;
  rgb: string;
  hsl: string;
}

const NUMBER_RE = /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)$/;
const PERCENT_RE = /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)%$/;
const ANGLE_RE = /^([+-]?(?:\d+(?:\.\d+)?|\.\d+))(deg|rad|grad|turn)?$/i;
const HEX_RE = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;
const COLOR_FN_RE = /^(rgba?|hsla?|oklch)\(\s*([^()]+)\s*\)$/i;

type ParsedColorAst =
  | { kind: 'hex'; lower: string }
  | {
    kind: 'rgb';
    unit: 'num' | 'pct';
    channels: [number, number, number];
    alpha: { css: string; value: number } | null;
  }
  | {
    kind: 'hsl';
    hueCss: string;
    hueDeg: number;
    sat: number;
    light: number;
    alpha: { css: string; value: number } | null;
  }
  | {
    kind: 'oklch';
    lCss: string;
    lVal: number;
    cCss: string;
    cVal: number;
    hueCss: string;
    hueDeg: number;
    alpha: { css: string; value: number } | null;
  };

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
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

function parseAngle(token: string): { css: string; deg: number } | null {
  const match = ANGLE_RE.exec(token);
  if (!match) return null;
  const value = Number(match[1]);
  if (!Number.isFinite(value)) return null;
  const unit = match[2] ? match[2].toLowerCase() : 'deg';
  let deg = value;
  if (unit === 'rad') deg = (value * 180) / Math.PI;
  else if (unit === 'grad') deg = value * 0.9;
  else if (unit === 'turn') deg = value * 360;
  return { css: `${value}${unit}`, deg };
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

function hasInvalidColorChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code >= 0x80 || (code < 0x20 && code !== 9) || code === 0x7f) {
      return true;
    }
  }
  return false;
}

function isYyyymmddDateHex(hex: string): boolean {
  if (hex.length !== 8 || !/^[0-9]{8}$/.test(hex)) return false;
  const year = Number(hex.slice(0, 4));
  const month = Number(hex.slice(4, 6));
  const day = Number(hex.slice(6, 8));
  return year >= 1900 && year <= 2199 && month >= 1 && month <= 12 && day >= 1 && day <= 31;
}

function parseCssColorAst(trimmed: string): ParsedColorAst | null {
  if (trimmed.length < 4 || trimmed.length > 96) return null;
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 35 && (c0 | 32) !== 114 && (c0 | 32) !== 104 && (c0 | 32) !== 111) return null; // #, r, h, o
  if (hasInvalidColorChar(trimmed)) return null;

  if (c0 === 35) {
    const hexMatch = HEX_RE.exec(trimmed);
    if (!hexMatch) return null;
    const hex = hexMatch[1];
    // 3-digit all-numeric hex: allow only monochrome shorthand grays (#000..#999)
    // to avoid false positives on issue/PR/HTTP numbers such as #123 or #404.
    if (hex.length === 3 && /^[0-9]{3}$/.test(hex) && !(hex[0] === hex[1] && hex[1] === hex[2])) {
      return null;
    }
    // Avoid 4-digit numeric references such as #2026 or #8080 unless hex letters appear.
    if (hex.length === 4 && /^[0-9]{4}$/.test(hex)) return null;
    // Avoid 8-digit YYYYMMDD date tags such as #20261215 while keeping #00000080 / #11223344.
    if (isYyyymmddDateHex(hex)) return null;
    return { kind: 'hex', lower: hex.toLowerCase() };
  }

  const fnMatch = COLOR_FN_RE.exec(trimmed);
  if (!fnMatch) return null;
  const fn = fnMatch[1].toLowerCase();
  const parsedArgs = splitColorArgs(fnMatch[2]);
  if (!parsedArgs) return null;
  const { channels, alpha: alphaToken } = parsedArgs;
  const alpha = alphaToken !== null ? parseAlpha(alphaToken) : null;
  if (alphaToken !== null && !alpha) return null;

  if (fn === 'rgb' || fn === 'rgba') {
    const nums = channels.map((token) => parseBoundedNumber(token, 0, 255));
    if (nums.every((n) => n !== null)) {
      return { kind: 'rgb', unit: 'num', channels: nums as [number, number, number], alpha };
    }
    const pcts = channels.map((token) => parseBoundedPercent(token));
    if (pcts.every((n) => n !== null)) {
      return { kind: 'rgb', unit: 'pct', channels: pcts as [number, number, number], alpha };
    }
    return null;
  }

  if (fn === 'hsl' || fn === 'hsla') {
    const angle = parseAngle(channels[0]);
    const sat = parseBoundedPercent(channels[1]);
    const light = parseBoundedPercent(channels[2]);
    if (!angle || sat === null || light === null) return null;
    return { kind: 'hsl', hueCss: angle.css, hueDeg: angle.deg, sat, light, alpha };
  }

  if (fn === 'oklch') {
    if (fnMatch[2].includes(',')) return null;
    const lPct = parseBoundedPercent(channels[0]);
    const lNum = lPct === null ? parseBoundedNumber(channels[0], 0, 1) : null;
    const lVal = lPct !== null ? lPct / 100 : lNum;
    const lCss = lPct !== null ? `${lPct}%` : lNum !== null ? `${lNum}` : null;
    const cPct = parseBoundedPercent(channels[1]);
    const cNum = cPct === null ? parseBoundedNumber(channels[1], 0, 1) : null;
    const cVal = cPct !== null ? (cPct / 100) * 0.4 : cNum;
    const cCss = cPct !== null ? `${cPct}%` : cNum !== null ? `${cNum}` : null;
    const angle = parseAngle(channels[2]);
    if (lVal === null || !lCss || cVal === null || !cCss || !angle) return null;
    return {
      kind: 'oklch',
      lCss,
      lVal,
      cCss,
      cVal,
      hueCss: angle.css,
      hueDeg: angle.deg,
      alpha,
    };
  }

  return null;
}

export function parseHexRgb(cssColor: string): [number, number, number] | null {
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

export function hslToRgbChannels(hDeg: number, sPct: number, lPct: number): [number, number, number] {
  const h = (((hDeg % 360) + 360) % 360) / 360;
  const s = clamp(sPct / 100, 0, 1);
  const l = clamp(lPct / 100, 0, 1);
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

function oklchToRgb(l: number, c: number, hDeg: number): [number, number, number] {
  const rad = (hDeg * Math.PI) / 180;
  const a = c * Math.cos(rad);
  const b = c * Math.sin(rad);
  const l_ = l + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = l - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = l - 0.0894841775 * a - 1.2914855480 * b;
  const l3 = l_ * l_ * l_;
  const m3 = m_ * m_ * m_;
  const s3 = s_ * s_ * s_;
  const linR = +4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
  const linG = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
  const linB = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
  const toSrgb = (v: number) => {
    const clamped = clamp(v, 0, 1);
    const gamma = clamped <= 0.0031308 ? 12.92 * clamped : 1.055 * Math.pow(clamped, 1 / 2.4) - 0.055;
    return Math.round(clamp(gamma, 0, 1) * 255);
  };
  return [toSrgb(linR), toSrgb(linG), toSrgb(linB)];
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, Math.round(l * 100)];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [Math.round(h * 60) % 360, Math.round(s * 100), Math.round(l * 100)];
}

function formatAlpha(alpha: number): string {
  return String(Math.round(alpha * 1000) / 1000);
}

function toHexByte(value: number): string {
  return clamp(Math.round(value), 0, 255).toString(16).padStart(2, '0').toUpperCase();
}

function buildSmartColor(r: number, g: number, b: number, alpha: number, cssColor: string): SmartColor {
  const cr = clamp(Math.round(r), 0, 255);
  const cg = clamp(Math.round(g), 0, 255);
  const cb = clamp(Math.round(b), 0, 255);
  const ca = clamp(alpha, 0, 1);
  const hasAlpha = ca < 0.9995;
  const [h, s, l] = rgbToHsl(cr, cg, cb);
  const hex = hasAlpha
    ? `#${toHexByte(cr)}${toHexByte(cg)}${toHexByte(cb)}${toHexByte(ca * 255)}`
    : `#${toHexByte(cr)}${toHexByte(cg)}${toHexByte(cb)}`;
  const alphaText = formatAlpha(ca);
  const rgb = hasAlpha ? `rgba(${cr}, ${cg}, ${cb}, ${alphaText})` : `rgb(${cr}, ${cg}, ${cb})`;
  const hsl = hasAlpha ? `hsla(${h}, ${s}%, ${l}%, ${alphaText})` : `hsl(${h}, ${s}%, ${l}%)`;
  return { kind: 'color', cssColor, hasAlpha, hex, rgb, hsl };
}

export function parseClipboardColorTrimmed(value: string): ParsedClipboardColor | null {
  const ast = parseCssColorAst(value);
  if (!ast) return null;
  if (ast.kind === 'hex') {
    const { lower } = ast;
    const hasAlpha = lower.length === 4 ? lower[3] !== 'f' : lower.length === 8 ? lower.slice(6, 8) !== 'ff' : false;
    return { kind: 'color', cssColor: `#${lower}`, hasAlpha };
  }
  const hasAlpha = ast.alpha !== null && ast.alpha.value < 1;
  if (ast.kind === 'rgb') {
    const [r, g, b] = ast.channels;
    const suffix = ast.unit === 'pct' ? '%' : '';
    const cssColor = ast.alpha
      ? `rgb(${r}${suffix} ${g}${suffix} ${b}${suffix} / ${ast.alpha.css})`
      : `rgb(${r}${suffix} ${g}${suffix} ${b}${suffix})`;
    return { kind: 'color', cssColor, hasAlpha };
  }
  if (ast.kind === 'hsl') {
    const cssColor = ast.alpha
      ? `hsl(${ast.hueCss} ${ast.sat}% ${ast.light}% / ${ast.alpha.css})`
      : `hsl(${ast.hueCss} ${ast.sat}% ${ast.light}%)`;
    return { kind: 'color', cssColor, hasAlpha };
  }
  const cssColor = ast.alpha
    ? `oklch(${ast.lCss} ${ast.cCss} ${ast.hueCss} / ${ast.alpha.css})`
    : `oklch(${ast.lCss} ${ast.cCss} ${ast.hueCss})`;
  return { kind: 'color', cssColor, hasAlpha };
}

export function parseSmartColor(trimmed: string): SmartColor | null {
  const ast = parseCssColorAst(trimmed);
  if (!ast) return null;
  if (ast.kind === 'hex') {
    const { lower } = ast;
    const expanded = lower.length === 3 || lower.length === 4
      ? lower.split('').map((ch) => ch + ch).join('')
      : lower;
    const r = parseInt(expanded.slice(0, 2), 16);
    const g = parseInt(expanded.slice(2, 4), 16);
    const b = parseInt(expanded.slice(4, 6), 16);
    const a = expanded.length === 8 ? parseInt(expanded.slice(6, 8), 16) / 255 : 1;
    return buildSmartColor(r, g, b, a, `#${lower}`);
  }
  const alpha = ast.alpha ? ast.alpha.value : 1;
  if (ast.kind === 'rgb') {
    const [r, g, b] = ast.channels;
    if (ast.unit === 'num') {
      const css = alpha < 1 ? `rgb(${r} ${g} ${b} / ${formatAlpha(alpha)})` : `rgb(${r} ${g} ${b})`;
      return buildSmartColor(r, g, b, alpha, css);
    }
    const css = alpha < 1 ? `rgb(${r}% ${g}% ${b}% / ${formatAlpha(alpha)})` : `rgb(${r}% ${g}% ${b}%)`;
    return buildSmartColor((r / 100) * 255, (g / 100) * 255, (b / 100) * 255, alpha, css);
  }
  if (ast.kind === 'hsl') {
    const [r, g, b] = hslToRgbChannels(ast.hueDeg, ast.sat, ast.light);
    const css = alpha < 1
      ? `hsl(${ast.hueDeg}deg ${ast.sat}% ${ast.light}% / ${formatAlpha(alpha)})`
      : `hsl(${ast.hueDeg}deg ${ast.sat}% ${ast.light}%)`;
    return buildSmartColor(r, g, b, alpha, css);
  }
  const [r, g, b] = oklchToRgb(ast.lVal, ast.cVal, ast.hueDeg);
  const css = alpha < 1
    ? `oklch(${ast.lCss} ${ast.cCss} ${ast.hueDeg}deg / ${formatAlpha(alpha)})`
    : `oklch(${ast.lCss} ${ast.cCss} ${ast.hueDeg}deg)`;
  return buildSmartColor(r, g, b, alpha, css);
}
