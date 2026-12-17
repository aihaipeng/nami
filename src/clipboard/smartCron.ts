export interface CronField {
  raw: string;
  wildcard: boolean;
  values: number[];
  valueSet: Set<number>;
}

export interface SmartCron {
  kind: 'cron';
  expression: string;
  second: CronField | null;
  minute: CronField;
  hour: CronField;
  dom: CronField;
  month: CronField;
  dow: CronField;
}

const MONTH_ALIASES: Record<string, number> = {
  jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6,
  jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12,
};

const DOW_ALIASES: Record<string, number> = {
  sun: 0, mon: 1, tue: 2, wed: 3, thu: 4, fri: 5, sat: 6,
};

const MAX_DAYS_IN_MONTH = [0, 31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

const ZH_DOW = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
const EN_DOW_FULL = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const EN_DOW_SHORT = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const EN_MONTHS = ['', 'Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function parseFieldAtom(token: string, min: number, max: number, aliases?: Record<string, number>): number | null {
  if (!token) return null;
  if (aliases) {
    const alias = aliases[token.toLowerCase()];
    if (alias !== undefined) return alias;
  }
  if (!/^\d{1,2}$/.test(token)) return null;
  const num = Number(token);
  return num >= min && num <= max ? num : null;
}

function parseCronField(
  raw: string,
  min: number,
  max: number,
  aliases?: Record<string, number>,
  normalizeSevenToZero = false,
  allowQuestionMark = false,
): CronField | null {
  if (!raw || raw.length > 48) return null;
  if (allowQuestionMark && raw === '?') {
    return { raw, wildcard: true, values: [], valueSet: new Set<number>() };
  }
  const wildcard = raw === '*';
  const segments = raw.split(',');
  if (segments.length > 24 || segments.some((seg) => !seg)) return null;

  const upperDefault = normalizeSevenToZero ? 6 : max;
  const maxStep = upperDefault - min + 1;
  const set = new Set<number>();

  for (const segment of segments) {
    const slashParts = segment.split('/');
    if (slashParts.length > 2) return null;
    const base = slashParts[0];
    let step = 1;
    if (slashParts.length === 2) {
      if (!/^[1-9]\d{0,1}$/.test(slashParts[1])) return null;
      step = Number(slashParts[1]);
      if (step < 1 || step > maxStep) return null;
    }

    let start: number;
    let end: number;
    if (base === '*') {
      start = min;
      end = upperDefault;
    } else if (base.includes('-')) {
      const rangeParts = base.split('-');
      if (rangeParts.length !== 2) return null;
      const a = parseFieldAtom(rangeParts[0], min, max, aliases);
      let b = parseFieldAtom(rangeParts[1], min, max, aliases);
      if (a === null || b === null) return null;
      if (normalizeSevenToZero && b === 0 && a > 0 && rangeParts[1].toLowerCase() === 'sun') {
        b = 7;
      }
      if (a > b) return null;
      start = a;
      end = b;
    } else {
      const value = parseFieldAtom(base, min, max, aliases);
      if (value === null) return null;
      start = value;
      end = slashParts.length === 2 ? upperDefault : value;
      if (start > end) {
        if (normalizeSevenToZero && start === 7 && slashParts.length === 2) {
          start = 0;
        } else {
          return null;
        }
      }
    }

    for (let current = start; current <= end; current += step) {
      set.add(normalizeSevenToZero && current === 7 ? 0 : current);
    }
  }

  if (set.size === 0) return null;
  const values = Array.from(set).sort((a, b) => a - b);
  return { raw, wildcard, values, valueSet: set };
}

function hasReachableCalendarDay(dom: CronField, month: CronField, dow: CronField): boolean {
  if (dom.wildcard || !dow.wildcard) return true;
  for (const m of month.values) {
    const maxDay = MAX_DAYS_IN_MONTH[m];
    if (dom.values.some((d) => d <= maxDay)) return true;
  }
  return false;
}

export function parseSmartCron(trimmed: string): SmartCron | null {
  if (
    trimmed.length < 9
    || trimmed.length > 120
    || trimmed.indexOf('\n') !== -1
    || trimmed.indexOf('\r') !== -1
    || (trimmed.indexOf(' ') === -1 && trimmed.indexOf('\t') === -1)
  ) {
    return null;
  }
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 42 && (c0 < 48 || c0 > 57)) return null; // '*' or '0'..'9'
  const fields = trimmed.split(/\s+/);
  if (fields.length !== 5 && fields.length !== 6) return null;

  // Require at least one wildcard '*' so plain numbers/dates/month fragments never match as cron.
  if (!fields.some((field) => field.includes('*'))) return null;
  // Reject 5-field multiplication expressions such as "2 * 3 * 4".
  if (
    fields.length === 5
    && fields[1] === '*'
    && fields[3] === '*'
    && /^\d+$/.test(fields[0])
    && /^\d+$/.test(fields[2])
    && /^\d+$/.test(fields[4])
  ) {
    return null;
  }

  const isSixField = fields.length === 6;
  const offset = isSixField ? 1 : 0;
  if (isSixField && fields[offset + 2] === '?' && fields[offset + 4] === '?') {
    return null;
  }

  const second = isSixField ? parseCronField(fields[0], 0, 59) : null;
  if (isSixField && !second) return null;

  const minute = parseCronField(fields[offset], 0, 59);
  const hour = parseCronField(fields[offset + 1], 0, 23);
  const dom = parseCronField(fields[offset + 2], 1, 31, undefined, false, isSixField);
  const month = parseCronField(fields[offset + 3], 1, 12, MONTH_ALIASES);
  const dow = parseCronField(fields[offset + 4], 0, 7, DOW_ALIASES, true, isSixField);
  if (!minute || !hour || !dom || !month || !dow) return null;
  if (!hasReachableCalendarDay(dom, month, dow)) return null;

  return {
    kind: 'cron',
    expression: fields.join(' '),
    second,
    minute,
    hour,
    dom,
    month,
    dow,
  };
}

export function isValidCronExpression(trimmed: string): boolean {
  return parseSmartCron(trimmed) !== null;
}

function matchesCronDay(cron: SmartCron, date: Date): boolean {
  if (cron.dom.wildcard && cron.dow.wildcard) return true;
  const domMatch = cron.dom.valueSet.has(date.getDate());
  const dowMatch = cron.dow.valueSet.has(date.getDay());
  if (cron.dom.wildcard) return dowMatch;
  if (cron.dow.wildcard) return domMatch;
  return domMatch || dowMatch;
}

export function computeNextCronRuns(cron: SmartCron, nowMs = Date.now(), count = 3): Date[] {
  const results: Date[] = [];
  const hasSeconds = cron.second !== null;
  let cursor = new Date(nowMs);
  if (hasSeconds) {
    cursor.setMilliseconds(0);
    cursor = new Date(cursor.getTime() + 1_000);
  } else {
    cursor.setSeconds(0, 0);
    cursor = new Date(cursor.getTime() + 60_000);
  }
  const maxYear = cursor.getFullYear() + 8;

  for (let steps = 0; steps < 20_000 && results.length < count; steps += 1) {
    if (cursor.getFullYear() > maxYear) break;
    if (!cron.month.valueSet.has(cursor.getMonth() + 1)) {
      cursor = new Date(cursor.getFullYear(), cursor.getMonth() + 1, 1, 0, 0, 0, 0);
      continue;
    }
    if (!matchesCronDay(cron, cursor)) {
      cursor = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate() + 1, 0, 0, 0, 0);
      continue;
    }
    if (!cron.hour.valueSet.has(cursor.getHours())) {
      cursor = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate(), cursor.getHours() + 1, 0, 0, 0);
      continue;
    }
    if (!cron.minute.valueSet.has(cursor.getMinutes())) {
      cursor = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate(), cursor.getHours(), cursor.getMinutes() + 1, 0, 0);
      continue;
    }
    if (cron.second && !cron.second.valueSet.has(cursor.getSeconds())) {
      cursor = new Date(
        cursor.getFullYear(),
        cursor.getMonth(),
        cursor.getDate(),
        cursor.getHours(),
        cursor.getMinutes(),
        cursor.getSeconds() + 1,
        0,
      );
      continue;
    }
    results.push(new Date(cursor.getTime()));
    cursor = new Date(cursor.getTime() + (hasSeconds ? 1_000 : 60_000));
  }
  return results;
}

export function formatCronRunTime(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function formatCronRunTimeWithSeconds(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${formatCronRunTime(date)}:${pad(date.getSeconds())}`;
}

function pad2(value: number): string {
  return String(value).padStart(2, '0');
}

function parseStepOnly(raw: string): number | null {
  const match = /^\*\/([1-9]\d*)$/.exec(raw);
  return match ? Number(match[1]) : null;
}

function parseSimpleRange(raw: string, aliases?: Record<string, number>): [number, number] | null {
  const parts = raw.split('-');
  if (parts.length !== 2 || raw.includes(',') || raw.includes('/')) return null;
  const a = parseFieldAtom(parts[0], 0, 59, aliases);
  const b = parseFieldAtom(parts[1], 0, 59, aliases);
  if (a === null || b === null) return null;
  return [a, b];
}

function describeDow(dow: CronField, locale: 'zh-CN' | 'en'): string {
  const vals = dow.values;
  if (vals.length === 5 && vals[0] === 1 && vals[4] === 5) {
    return locale === 'zh-CN' ? '工作日' : 'Mon–Fri';
  }
  if (vals.length === 2 && vals[0] === 0 && vals[1] === 6) {
    return locale === 'zh-CN' ? '周末' : 'weekends';
  }
  if (vals.length === 1) {
    return locale === 'zh-CN' ? `每${ZH_DOW[vals[0]]}` : `every ${EN_DOW_FULL[vals[0]]}`;
  }
  const range = parseSimpleRange(dow.raw, DOW_ALIASES);
  if (range) {
    const start = range[0] === 7 ? 0 : range[0];
    const end = range[1] === 7 ? 0 : range[1];
    return locale === 'zh-CN' ? `${ZH_DOW[start]}至${ZH_DOW[end]}` : `${EN_DOW_SHORT[start]}–${EN_DOW_SHORT[end]}`;
  }
  return locale === 'zh-CN'
    ? vals.map((d) => ZH_DOW[d]).join('、')
    : vals.map((d) => EN_DOW_SHORT[d]).join(', ');
}

function formatEveryEn(step: number, unit: string, capitalize = false): string {
  const prefix = capitalize ? 'Every' : 'every';
  return step === 1 ? `${prefix} ${unit}` : `${prefix} ${step} ${unit}s`;
}

function describeMonth(month: CronField, locale: 'zh-CN' | 'en'): string {
  const step = parseStepOnly(month.raw);
  if (step !== null) return locale === 'zh-CN' ? `每 ${step} 个月` : formatEveryEn(step, 'month');
  if (month.values.length === 1) {
    return locale === 'zh-CN' ? `${month.values[0]} 月` : EN_MONTHS[month.values[0]];
  }
  const range = parseSimpleRange(month.raw, MONTH_ALIASES);
  if (range) {
    return locale === 'zh-CN' ? `${range[0]}–${range[1]} 月` : `${EN_MONTHS[range[0]]}–${EN_MONTHS[range[1]]}`;
  }
  return locale === 'zh-CN'
    ? `${month.values.join('、')} 月`
    : month.values.map((m) => EN_MONTHS[m]).join(', ');
}

function describeDom(dom: CronField, locale: 'zh-CN' | 'en'): string {
  const step = parseStepOnly(dom.raw);
  if (step !== null) return locale === 'zh-CN' ? `每 ${step} 天` : formatEveryEn(step, 'day');
  if (dom.values.length === 1) {
    return locale === 'zh-CN' ? `${dom.values[0]} 日` : `day ${dom.values[0]}`;
  }
  const range = parseSimpleRange(dom.raw);
  if (range) {
    return locale === 'zh-CN' ? `${range[0]}–${range[1]} 日` : `days ${range[0]}–${range[1]}`;
  }
  return locale === 'zh-CN'
    ? `${dom.values.join('、')} 日`
    : `days ${dom.values.join(', ')}`;
}

function describeTime(minute: CronField, hour: CronField, locale: 'zh-CN' | 'en'): { text: string; needsDailyPrefix: boolean } {
  const minStep = parseStepOnly(minute.raw);
  const hourStep = parseStepOnly(hour.raw);
  const hourRange = parseSimpleRange(hour.raw);

  if (minute.wildcard && hour.wildcard) {
    return { text: locale === 'zh-CN' ? '每分钟' : 'Every minute', needsDailyPrefix: false };
  }
  if (minStep !== null && hour.wildcard) {
    return {
      text: locale === 'zh-CN' ? `每 ${minStep} 分钟` : formatEveryEn(minStep, 'minute', true),
      needsDailyPrefix: false,
    };
  }
  if (minStep !== null && hourRange) {
    const span = `${pad2(hourRange[0])}:00–${pad2(hourRange[1])}:59`;
    return {
      text: locale === 'zh-CN' ? `${span} 每 ${minStep} 分钟` : `${formatEveryEn(minStep, 'minute', true)}, ${span}`,
      needsDailyPrefix: false,
    };
  }
  if (minute.values.length === 1 && hour.wildcard) {
    const m = minute.values[0];
    if (m === 0) return { text: locale === 'zh-CN' ? '每小时整点' : 'Every hour', needsDailyPrefix: false };
    return {
      text: locale === 'zh-CN' ? `每小时第 ${m} 分` : `At minute ${m} of every hour`,
      needsDailyPrefix: false,
    };
  }
  if (minute.values.length === 1 && hourStep !== null) {
    const m = minute.values[0];
    if (locale === 'zh-CN') {
      const hourPrefix = hourStep === 1 ? '每小时' : `每 ${hourStep} 小时`;
      return { text: m === 0 ? hourPrefix : `${hourPrefix}第 ${m} 分`, needsDailyPrefix: false };
    }
    if (m === 0) {
      return { text: formatEveryEn(hourStep, 'hour', true), needsDailyPrefix: false };
    }
    const text = hourStep === 1
      ? `At minute ${m} of every hour`
      : `At minute ${m}, ${formatEveryEn(hourStep, 'hour')}`;
    return { text, needsDailyPrefix: false };
  }
  if (minute.values.length === 1 && hour.values.length === 1) {
    const hhmm = `${pad2(hour.values[0])}:${pad2(minute.values[0])}`;
    return { text: locale === 'zh-CN' ? hhmm : `at ${hhmm}`, needsDailyPrefix: true };
  }
  if (minute.values.length === 1 && hour.values.length <= 4 && !hour.raw.includes('-') && !hour.raw.includes('/')) {
    const times = hour.values.map((h) => `${pad2(h)}:${pad2(minute.values[0])}`);
    return {
      text: locale === 'zh-CN' ? times.join('、') : `at ${times.join(', ')}`,
      needsDailyPrefix: true,
    };
  }
  let minPart: string;
  if (minute.wildcard) {
    minPart = locale === 'zh-CN' ? '每分钟' : 'every minute';
  } else if (minStep !== null) {
    minPart = locale === 'zh-CN' ? `每 ${minStep} 分钟` : formatEveryEn(minStep, 'minute');
  } else {
    minPart = locale === 'zh-CN' ? `第 ${minute.raw} 分` : `minute ${minute.raw}`;
  }

  let hourPart = '';
  if (!hour.wildcard) {
    if (hourRange) {
      hourPart = `${pad2(hourRange[0])}:00–${pad2(hourRange[1])}:59`;
    } else if (hourStep !== null) {
      hourPart = locale === 'zh-CN' ? `每 ${hourStep} 小时` : formatEveryEn(hourStep, 'hour');
    } else {
      hourPart = locale === 'zh-CN' ? `${hour.raw} 时` : `hour ${hour.raw}`;
    }
  }
  if (locale === 'zh-CN') {
    return { text: hourPart ? `${hourPart} ${minPart}` : minPart, needsDailyPrefix: false };
  }
  const combined = hourPart ? `${minPart}, ${hourPart}` : minPart;
  return { text: combined.charAt(0).toUpperCase() + combined.slice(1), needsDailyPrefix: false };
}

function describeTimeWithSecond(
  second: CronField | null,
  minute: CronField,
  hour: CronField,
  locale: 'zh-CN' | 'en',
): { text: string; needsDailyPrefix: boolean } {
  if (!second || (second.values.length === 1 && second.values[0] === 0)) {
    return describeTime(minute, hour, locale);
  }
  const secStep = parseStepOnly(second.raw);
  if (second.wildcard && minute.wildcard && hour.wildcard) {
    return { text: locale === 'zh-CN' ? '每秒' : 'Every second', needsDailyPrefix: false };
  }
  if (secStep !== null && minute.wildcard && hour.wildcard) {
    return {
      text: locale === 'zh-CN' ? `每 ${secStep} 秒` : (secStep === 1 ? 'Every second' : `Every ${secStep} seconds`),
      needsDailyPrefix: false,
    };
  }
  if (second.values.length === 1 && minute.wildcard && hour.wildcard) {
    return {
      text: locale === 'zh-CN' ? `每分钟第 ${second.values[0]} 秒` : `At second ${second.values[0]} of every minute`,
      needsDailyPrefix: false,
    };
  }
  if (second.values.length === 1 && minute.values.length === 1 && hour.values.length === 1) {
    const hhmmss = `${pad2(hour.values[0])}:${pad2(minute.values[0])}:${pad2(second.values[0])}`;
    return { text: locale === 'zh-CN' ? hhmmss : `at ${hhmmss}`, needsDailyPrefix: true };
  }
  const base = describeTime(minute, hour, locale);
  const secSuffix = second.wildcard
    ? (locale === 'zh-CN' ? '每秒' : 'every second')
    : secStep !== null
      ? (locale === 'zh-CN' ? `每 ${secStep} 秒` : (secStep === 1 ? 'every second' : `every ${secStep} seconds`))
      : (locale === 'zh-CN' ? `第 ${second.raw} 秒` : `second ${second.raw}`);
  return {
    text: locale === 'zh-CN' ? `${base.text} ${secSuffix}` : `${base.text}, ${secSuffix}`,
    needsDailyPrefix: base.needsDailyPrefix,
  };
}

export function describeCron(cron: SmartCron, locale: 'zh-CN' | 'en'): string {
  const time = describeTimeWithSecond(cron.second, cron.minute, cron.hour, locale);
  const allDays = cron.dom.wildcard && cron.month.wildcard && cron.dow.wildcard;

  if (allDays) {
    if (!time.needsDailyPrefix) return time.text;
    return locale === 'zh-CN' ? `每天 ${time.text}` : `Every day ${time.text}`;
  }

  if (locale === 'zh-CN') {
    const parts: string[] = [];
    if (!cron.month.wildcard) parts.push(describeMonth(cron.month, 'zh-CN'));
    if (!cron.dom.wildcard && !cron.dow.wildcard) {
      parts.push(`每月 ${describeDom(cron.dom, 'zh-CN')}或${describeDow(cron.dow, 'zh-CN')}`);
    } else if (!cron.dom.wildcard) {
      const domText = describeDom(cron.dom, 'zh-CN');
      parts.push(cron.month.wildcard && !domText.startsWith('每') ? `每月 ${domText}` : domText);
    } else if (!cron.dow.wildcard) {
      parts.push(describeDow(cron.dow, 'zh-CN'));
    }
    parts.push(time.text);
    return parts.join(' ');
  }

  const enParts: string[] = [];
  const timePhrase = time.needsDailyPrefix ? `At ${time.text.slice(3)}` : time.text;
  enParts.push(timePhrase);

  if (!cron.dom.wildcard && !cron.dow.wildcard) {
    enParts.push(`on ${describeDom(cron.dom, 'en')} or ${describeDow(cron.dow, 'en')}`);
  } else if (!cron.dom.wildcard) {
    const domText = describeDom(cron.dom, 'en');
    enParts.push(domText.startsWith('every') ? domText : `on ${domText}`);
  } else if (!cron.dow.wildcard) {
    enParts.push(describeDow(cron.dow, 'en'));
  }

  if (!cron.month.wildcard) {
    const monText = describeMonth(cron.month, 'en');
    enParts.push(monText.startsWith('every') ? monText : `in ${monText}`);
  }

  return enParts.join(', ');
}
