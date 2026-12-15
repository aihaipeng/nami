import type { MessageKey } from '../shared/i18n';

export type SmartUnitCategory = 'data' | 'duration' | 'temperature' | 'length' | 'weight';

export interface SmartUnitRow {
  key: string;
  labelKey: MessageKey;
  value: string;
}

export interface SmartUnit {
  kind: 'unit';
  category: SmartUnitCategory;
  rows: SmartUnitRow[];
}

const MAX_UNIT_LEN = 64;
const MAX_UNIT_MAGNITUDE = 1e15;

const ISO_DURATION_RE = /^P(?:(\d+(?:\.\d+)?)W|(?:(\d+(?:\.\d+)?)D)?(?:T(?:(\d+(?:\.\d+)?)H)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)S)?)?)$/i;
const SCALAR_UNIT_RE = /^([+-]?(?:\d+(?:\.\d+)?|\.\d+))(\s*)([^\s\d].*)$/;

function formatUnitNumber(value: number, maxDecimals = 4): string {
  if (!Number.isFinite(value)) return '0';
  const factor = 10 ** maxDecimals;
  const rounded = Math.round((value + Number.EPSILON) * factor) / factor;
  const normalized = Object.is(rounded, -0) ? 0 : rounded;
  if (Math.abs(normalized) >= 1e12 || (normalized !== 0 && Math.abs(normalized) < 1e-6)) {
    return Number(normalized.toPrecision(6)).toString();
  }
  return String(normalized);
}

const SI_DATA_UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'] as const;
const IEC_DATA_UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'] as const;

const SI_UNIT_POWERS: Record<string, number> = {
  byte: 0,
  bytes: 0,
  kb: 1,
  mb: 2,
  gb: 3,
  tb: 4,
  pb: 5,
};

const IEC_UNIT_POWERS: Record<string, number> = {
  kib: 1,
  mib: 2,
  gib: 3,
  tib: 4,
  pib: 5,
};

function pickBestScale(bytes: number, base: number, maxPow: number): number {
  let pow = 1;
  while (pow < maxPow && bytes >= base ** (pow + 1)) {
    pow += 1;
  }
  return pow;
}

function parseDataUnit(num: number, unitRaw: string): SmartUnit | null {
  if (num <= 0) return null;
  let bytes: number;
  let kind: 'byte' | 'si' | 'iec';

  if (unitRaw === 'B') {
    bytes = num;
    kind = 'byte';
  } else {
    const lower = unitRaw.toLowerCase();
    if (lower in SI_UNIT_POWERS) {
      const pow = SI_UNIT_POWERS[lower];
      bytes = num * (1000 ** pow);
      kind = pow === 0 ? 'byte' : 'si';
    } else if (lower in IEC_UNIT_POWERS) {
      const pow = IEC_UNIT_POWERS[lower];
      bytes = num * (1024 ** pow);
      kind = 'iec';
    } else {
      return null;
    }
  }

  if (!Number.isFinite(bytes) || bytes <= 0 || bytes > MAX_UNIT_MAGNITUDE) return null;

  const rows: SmartUnitRow[] = [];
  if (kind === 'byte') {
    const iecPow = pickBestScale(bytes, 1024, IEC_DATA_UNITS.length - 1);
    const siPow = pickBestScale(bytes, 1000, SI_DATA_UNITS.length - 1);
    rows.push({
      key: 'binary',
      labelKey: 'clipboardUnitBinary',
      value: `${formatUnitNumber(bytes / (1024 ** iecPow), 2)} ${IEC_DATA_UNITS[iecPow]}`,
    });
    rows.push({
      key: 'decimal',
      labelKey: 'clipboardUnitDecimal',
      value: `${formatUnitNumber(bytes / (1000 ** siPow), 2)} ${SI_DATA_UNITS[siPow]}`,
    });
  } else if (kind === 'si') {
    const iecPow = pickBestScale(bytes, 1024, IEC_DATA_UNITS.length - 1);
    rows.push({
      key: 'binary',
      labelKey: 'clipboardUnitBinary',
      value: `${formatUnitNumber(bytes / (1024 ** iecPow), 2)} ${IEC_DATA_UNITS[iecPow]}`,
    });
    rows.push({
      key: 'bytes',
      labelKey: 'clipboardUnitBytes',
      value: `${formatUnitNumber(bytes, 0)} B`,
    });
  } else {
    const siPow = pickBestScale(bytes, 1000, SI_DATA_UNITS.length - 1);
    rows.push({
      key: 'decimal',
      labelKey: 'clipboardUnitDecimal',
      value: `${formatUnitNumber(bytes / (1000 ** siPow), 2)} ${SI_DATA_UNITS[siPow]}`,
    });
    rows.push({
      key: 'bytes',
      labelKey: 'clipboardUnitBytes',
      value: `${formatUnitNumber(bytes, 0)} B`,
    });
  }

  return { kind: 'unit', category: 'data', rows };
}

function formatHumanDuration(totalMs: number): string {
  if (totalMs < 1000) {
    return `${formatUnitNumber(totalMs, 2)}ms`;
  }
  const roundedSeconds = Math.round((totalMs / 1000) * 1000) / 1000;
  if (roundedSeconds < 60) {
    return `${formatUnitNumber(roundedSeconds, 3)}s`;
  }
  let remSec = Math.floor(totalMs / 1000);
  const subMs = Math.round(totalMs - remSec * 1000);
  const parts: string[] = [];
  const weeks = Math.floor(remSec / 604_800);
  if (weeks > 0 && totalMs >= 604_800_000 * 2) {
    parts.push(`${weeks}w`);
    remSec %= 604_800;
  }
  const days = Math.floor(remSec / 86_400);
  if (days > 0) {
    parts.push(`${days}d`);
    remSec %= 86_400;
  }
  const hours = Math.floor(remSec / 3_600);
  if (hours > 0) {
    parts.push(`${hours}h`);
    remSec %= 3_600;
  }
  const minutes = Math.floor(remSec / 60);
  if (minutes > 0) {
    parts.push(`${minutes}m`);
    remSec %= 60;
  }
  if (remSec > 0 || subMs > 0) {
    const secValue = remSec + subMs / 1000;
    parts.push(`${formatUnitNumber(secValue, 3)}s`);
  }
  return parts.join(' ');
}

function formatIsoDuration(totalMs: number): string | null {
  const totalSec = totalMs / 1000;
  if (!Number.isFinite(totalSec) || totalSec < 1 || totalSec > 1e9) return null;
  let remMs = Math.round(totalMs);
  const days = Math.floor(remMs / 86_400_000);
  remMs %= 86_400_000;
  const hours = Math.floor(remMs / 3_600_000);
  remMs %= 3_600_000;
  const minutes = Math.floor(remMs / 60_000);
  remMs %= 60_000;
  const seconds = remMs / 1000;

  let out = 'P';
  if (days > 0) out += `${days}D`;
  if (hours > 0 || minutes > 0 || seconds > 0) {
    out += 'T';
    if (hours > 0) out += `${hours}H`;
    if (minutes > 0) out += `${minutes}M`;
    if (seconds > 0) out += `${formatUnitNumber(seconds, 3)}S`;
  }
  return out.length > 1 ? out : null;
}

function buildDurationUnit(
  totalMs: number,
  sourceKind: 'ms' | 's' | 'min' | 'hour' | 'day' | 'week' | 'iso',
): SmartUnit | null {
  if (!Number.isFinite(totalMs) || totalMs <= 0 || totalMs > MAX_UNIT_MAGNITUDE) return null;
  const totalSeconds = totalMs / 1000;
  const rows: SmartUnitRow[] = [];

  if (sourceKind === 'iso' || sourceKind !== 'ms') {
    const human = formatHumanDuration(totalMs);
    rows.push({ key: 'duration', labelKey: 'clipboardUnitDuration', value: human });
  } else if (totalMs >= 1000) {
    rows.push({ key: 'duration', labelKey: 'clipboardUnitDuration', value: formatHumanDuration(totalMs) });
  }

  if (sourceKind !== 's') {
    rows.push({
      key: 'seconds',
      labelKey: 'clipboardUnitSeconds',
      value: `${formatUnitNumber(totalSeconds, 4)} s`,
    });
  }

  if (sourceKind !== 'ms' && totalMs <= 1e12) {
    rows.push({
      key: 'milliseconds',
      labelKey: 'clipboardUnitMilliseconds',
      value: `${formatUnitNumber(totalMs, 2)} ms`,
    });
  }

  if (sourceKind !== 'iso') {
    const iso = formatIsoDuration(totalMs);
    if (iso) {
      rows.push({ key: 'iso', labelKey: 'clipboardUnitIsoDuration', value: iso });
    }
  }

  return rows.length > 0 ? { kind: 'unit', category: 'duration', rows } : null;
}

function parseIsoDuration(trimmed: string): SmartUnit | null {
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 80 && c0 !== 112) return null; // 'P' or 'p'
  const match = ISO_DURATION_RE.exec(trimmed);
  if (!match) return null;
  const hasT = trimmed.indexOf('T') !== -1 || trimmed.indexOf('t') !== -1;
  const weeks = match[1] ? Number(match[1]) : 0;
  const days = match[2] ? Number(match[2]) : 0;
  const hours = match[3] ? Number(match[3]) : 0;
  const minutes = match[4] ? Number(match[4]) : 0;
  const seconds = match[5] ? Number(match[5]) : 0;

  if (match[1] === undefined && match[2] === undefined && match[3] === undefined && match[4] === undefined && match[5] === undefined) {
    return null;
  }
  if (hasT && match[3] === undefined && match[4] === undefined && match[5] === undefined) {
    return null;
  }

  const totalMs = (weeks * 604_800 + days * 86_400 + hours * 3_600 + minutes * 60 + seconds) * 1000;
  return buildDurationUnit(totalMs, 'iso');
}

function parseScalarDuration(num: number, hasSpace: boolean, unitRaw: string): SmartUnit | null {
  if (num <= 0) return null;
  const lower = unitRaw.toLowerCase();

  if (lower === 'ms' || lower === 'msec' || lower === 'millisecond' || lower === 'milliseconds') {
    return buildDurationUnit(num, 'ms');
  }
  if (unitRaw === 's' || (unitRaw.length > 1 && (lower === 'sec' || lower === 'secs' || lower === 'second' || lower === 'seconds'))) {
    return buildDurationUnit(num * 1000, 's');
  }
  if (lower === 'min' || lower === 'mins' || lower === 'minute' || lower === 'minutes') {
    return buildDurationUnit(num * 60_000, 'min');
  }
  if (unitRaw === 'h' || (unitRaw.length > 1 && (lower === 'hr' || lower === 'hrs' || lower === 'hour' || lower === 'hours'))) {
    return buildDurationUnit(num * 3_600_000, 'hour');
  }
  if ((hasSpace && unitRaw === 'd') || (unitRaw.length > 1 && (lower === 'day' || lower === 'days'))) {
    return buildDurationUnit(num * 86_400_000, 'day');
  }
  if ((hasSpace && unitRaw === 'w') || (unitRaw.length > 1 && (lower === 'wk' || lower === 'wks' || lower === 'week' || lower === 'weeks'))) {
    return buildDurationUnit(num * 604_800_000, 'week');
  }
  return null;
}

function parseTemperatureUnit(num: number, hasSpace: boolean, unitRaw: string): SmartUnit | null {
  const lower = unitRaw.toLowerCase();
  let source: 'c' | 'f' | 'k';
  let celsius: number;

  if (unitRaw === '°C' || unitRaw === '°c' || unitRaw === '℃' || lower === 'celsius') {
    source = 'c';
    celsius = num;
  } else if (unitRaw === '°F' || unitRaw === '°f' || unitRaw === '℉' || lower === 'fahrenheit') {
    source = 'f';
    celsius = ((num - 32) * 5) / 9;
  } else if (hasSpace && unitRaw === 'K') {
    source = 'k';
    celsius = num - 273.15;
  } else {
    return null;
  }

  if (!Number.isFinite(celsius) || celsius < -273.15 - 1e-9 || Math.abs(celsius) > 1e12) return null;
  const fahrenheit = (celsius * 9) / 5 + 32;
  const kelvin = Math.max(0, celsius + 273.15);

  const rows: SmartUnitRow[] = [];
  if (source !== 'c') {
    rows.push({ key: 'celsius', labelKey: 'clipboardUnitCelsius', value: `${formatUnitNumber(celsius, 2)} °C` });
  }
  if (source !== 'f') {
    rows.push({ key: 'fahrenheit', labelKey: 'clipboardUnitFahrenheit', value: `${formatUnitNumber(fahrenheit, 2)} °F` });
  }
  if (source !== 'k') {
    rows.push({ key: 'kelvin', labelKey: 'clipboardUnitKelvin', value: `${formatUnitNumber(kelvin, 2)} K` });
  }
  return { kind: 'unit', category: 'temperature', rows };
}

function parseLengthUnit(num: number, hasSpace: boolean, unitRaw: string): SmartUnit | null {
  if (num <= 0) return null;
  const lower = unitRaw.toLowerCase();
  let meters: number;
  let source: 'mm' | 'cm' | 'm' | 'km' | 'in' | 'ft' | 'yd' | 'mi';

  if (unitRaw === 'mm' || lower === 'millimeter' || lower === 'millimeters') {
    source = 'mm';
    meters = num * 0.001;
  } else if (unitRaw === 'cm' || lower === 'centimeter' || lower === 'centimeters') {
    source = 'cm';
    meters = num * 0.01;
  } else if ((hasSpace && unitRaw === 'm') || lower === 'meter' || lower === 'meters') {
    source = 'm';
    meters = num;
  } else if (unitRaw === 'km' || lower === 'kilometer' || lower === 'kilometers') {
    source = 'km';
    meters = num * 1000;
  } else if ((hasSpace && unitRaw === 'in') || lower === 'inch' || lower === 'inches') {
    source = 'in';
    meters = num * 0.0254;
  } else if (unitRaw === 'ft' || lower === 'foot' || lower === 'feet') {
    source = 'ft';
    meters = num * 0.3048;
  } else if (unitRaw === 'yd' || lower === 'yard' || lower === 'yards') {
    source = 'yd';
    meters = num * 0.9144;
  } else if (unitRaw === 'mi' || lower === 'mile' || lower === 'miles') {
    source = 'mi';
    meters = num * 1609.344;
  } else {
    return null;
  }

  if (!Number.isFinite(meters) || meters <= 0 || meters > MAX_UNIT_MAGNITUDE) return null;

  const inches = meters / 0.0254;
  const feet = meters / 0.3048;
  const miles = meters / 1609.344;
  const cm = meters * 100;
  const km = meters / 1000;

  const rows: SmartUnitRow[] = [];
  if (source === 'mm' || source === 'cm') {
    rows.push({ key: 'in', labelKey: 'clipboardUnitInches', value: `${formatUnitNumber(inches, 2)} in` });
    if (feet >= 0.5) {
      rows.push({ key: 'ft', labelKey: 'clipboardUnitFeet', value: `${formatUnitNumber(feet, 2)} ft` });
    }
    if (meters >= 1 && source === 'cm') {
      rows.push({ key: 'm', labelKey: 'clipboardUnitMeters', value: `${formatUnitNumber(meters, 3)} m` });
    }
  } else if (source === 'm') {
    rows.push({ key: 'ft', labelKey: 'clipboardUnitFeet', value: `${formatUnitNumber(feet, 2)} ft` });
    rows.push({ key: 'in', labelKey: 'clipboardUnitInches', value: `${formatUnitNumber(inches, 2)} in` });
  } else if (source === 'km') {
    rows.push({ key: 'mi', labelKey: 'clipboardUnitMiles', value: `${formatUnitNumber(miles, 3)} mi` });
    rows.push({ key: 'ft', labelKey: 'clipboardUnitFeet', value: `${formatUnitNumber(feet, 1)} ft` });
  } else if (source === 'in') {
    rows.push({ key: 'cm', labelKey: 'clipboardUnitCentimeters', value: `${formatUnitNumber(cm, 2)} cm` });
    rows.push({ key: 'mm', labelKey: 'clipboardUnitMillimeters', value: `${formatUnitNumber(meters * 1000, 1)} mm` });
    if (meters >= 1) {
      rows.push({ key: 'm', labelKey: 'clipboardUnitMeters', value: `${formatUnitNumber(meters, 3)} m` });
    }
  } else if (source === 'ft' || source === 'yd') {
    rows.push({ key: 'm', labelKey: 'clipboardUnitMeters', value: `${formatUnitNumber(meters, 3)} m` });
    rows.push({ key: 'cm', labelKey: 'clipboardUnitCentimeters', value: `${formatUnitNumber(cm, 1)} cm` });
  } else {
    rows.push({ key: 'km', labelKey: 'clipboardUnitKilometers', value: `${formatUnitNumber(km, 3)} km` });
    rows.push({ key: 'm', labelKey: 'clipboardUnitMeters', value: `${formatUnitNumber(meters, 1)} m` });
  }

  return { kind: 'unit', category: 'length', rows };
}

function parseWeightUnit(num: number, unitRaw: string): SmartUnit | null {
  if (num <= 0) return null;
  const lower = unitRaw.toLowerCase();
  let grams: number;
  let source: 'mg' | 'g' | 'kg' | 'oz' | 'lb' | 'ton';

  if (unitRaw === 'mg' || lower === 'milligram' || lower === 'milligrams') {
    source = 'mg';
    grams = num * 0.001;
  } else if (unitRaw === 'g' || lower === 'gram' || lower === 'grams') {
    source = 'g';
    grams = num;
  } else if (lower === 'kg' || lower === 'kilogram' || lower === 'kilograms') {
    source = 'kg';
    grams = num * 1000;
  } else if (lower === 'oz' || lower === 'ounce' || lower === 'ounces') {
    source = 'oz';
    grams = num * 28.349523125;
  } else if (lower === 'lb' || lower === 'lbs' || lower === 'pound' || lower === 'pounds') {
    source = 'lb';
    grams = num * 453.59237;
  } else if (lower === 'ton' || lower === 'tons' || lower === 'tonne' || lower === 'tonnes') {
    source = 'ton';
    grams = num * 1_000_000;
  } else {
    return null;
  }

  if (!Number.isFinite(grams) || grams <= 0 || grams > MAX_UNIT_MAGNITUDE) return null;

  const kg = grams / 1000;
  const ounces = grams / 28.349523125;
  const pounds = grams / 453.59237;

  const rows: SmartUnitRow[] = [];
  if (source === 'mg' || source === 'g') {
    rows.push({ key: 'oz', labelKey: 'clipboardUnitOunces', value: `${formatUnitNumber(ounces, 3)} oz` });
    if (pounds >= 0.1) {
      rows.push({ key: 'lb', labelKey: 'clipboardUnitPounds', value: `${formatUnitNumber(pounds, 3)} lb` });
    }
    if (grams >= 1000) {
      rows.push({ key: 'kg', labelKey: 'clipboardUnitKilograms', value: `${formatUnitNumber(kg, 3)} kg` });
    }
  } else if (source === 'kg' || source === 'ton') {
    rows.push({ key: 'lb', labelKey: 'clipboardUnitPounds', value: `${formatUnitNumber(pounds, 2)} lb` });
    if (source === 'ton') {
      rows.push({ key: 'kg', labelKey: 'clipboardUnitKilograms', value: `${formatUnitNumber(kg, 1)} kg` });
    } else {
      rows.push({ key: 'oz', labelKey: 'clipboardUnitOunces', value: `${formatUnitNumber(ounces, 1)} oz` });
    }
  } else if (source === 'oz') {
    rows.push({ key: 'g', labelKey: 'clipboardUnitGrams', value: `${formatUnitNumber(grams, 2)} g` });
    if (kg >= 1) {
      rows.push({ key: 'kg', labelKey: 'clipboardUnitKilograms', value: `${formatUnitNumber(kg, 3)} kg` });
    }
    if (ounces >= 16) {
      rows.push({ key: 'lb', labelKey: 'clipboardUnitPounds', value: `${formatUnitNumber(pounds, 2)} lb` });
    }
  } else {
    rows.push({ key: 'kg', labelKey: 'clipboardUnitKilograms', value: `${formatUnitNumber(kg, 3)} kg` });
    if (grams < 5000) {
      rows.push({ key: 'g', labelKey: 'clipboardUnitGrams', value: `${formatUnitNumber(grams, 1)} g` });
    } else {
      rows.push({ key: 'oz', labelKey: 'clipboardUnitOunces', value: `${formatUnitNumber(ounces, 1)} oz` });
    }
  }

  return { kind: 'unit', category: 'weight', rows };
}

export function parseSmartUnit(trimmed: string): SmartUnit | null {
  const len = trimmed.length;
  if (len < 2 || len > MAX_UNIT_LEN || trimmed.indexOf('\n') !== -1 || trimmed.indexOf('\r') !== -1) {
    return null;
  }

  const iso = parseIsoDuration(trimmed);
  if (iso) return iso;

  const c0 = trimmed.charCodeAt(0);
  if (
    !(c0 >= 48 && c0 <= 57) // '0'..'9'
    && c0 !== 43 // '+'
    && c0 !== 45 // '-'
    && c0 !== 46 // '.'
  ) {
    return null;
  }

  const match = SCALAR_UNIT_RE.exec(trimmed);
  if (!match) return null;
  const num = Number(match[1]);
  if (!Number.isFinite(num) || Math.abs(num) > MAX_UNIT_MAGNITUDE) return null;
  const hasSpace = match[2].length > 0;
  const unitRaw = match[3].trim();
  if (!unitRaw) return null;

  return parseDataUnit(num, unitRaw)
    ?? parseScalarDuration(num, hasSpace, unitRaw)
    ?? parseTemperatureUnit(num, hasSpace, unitRaw)
    ?? parseLengthUnit(num, hasSpace, unitRaw)
    ?? parseWeightUnit(num, unitRaw);
}
