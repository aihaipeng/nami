/** Offline same-Mac P0 baseline. No clipboard, app launcher, sampler or timing simulation.
 *
 *   node tools/resource-benchmark.ts plan --host lab-session-A --seed 42 > plan.json
 *   node tools/resource-benchmark.ts report --host lab-session-A --seed 42 observations.jsonl
 */
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32, deflateSync } from 'node:zlib';

export const APPS = ['Nami', 'EcoPaste', 'Maccy', 'CopyQ'] as const;
export const CORPORA = ['text', 'image', 'mixed'] as const;
export type Corpus = (typeof CORPORA)[number];
// Do not pretend the history-200 policy can reach depth 10000.
export const LOADS: Record<string, number> = {
  'warm-default-200': 200,
  'warm-aligned-200': 200,
  'deep-aligned-10000': 10000,
};
export const CHECKPOINTS = [
  'forward_1000',
  'forward_5000',
  'forward_10000',
  'reverse_5000',
  'reverse_1000',
  'reverse_top',
] as const;
export const RESOURCE_METRICS = ['group_footprint_bytes', 'logical_bytes', 'allocated_bytes'] as const;
export const HOTKEY = 'hotkey_to_actionable_us';
export const ROUNDS = 10;
export const MIN_SAMPLES = 30;
export const MAX_SAMPLES = 256;
export const MIN_GAIN_PERCENT = 5;
export const DEEP_BYTES = 'forward_10000_group_footprint_bytes';
export const STEADY_BYTES = ['steady_logical_bytes', 'steady_allocated_bytes'] as const;
export const STEADY_NS = 5_000_000_000;
// Freeze eligibility before seeing results. Default-policy runs stay diagnostic.
export const DEEP_REQUIRED = ['EcoPaste', 'CopyQ'] as const;
export const HEADLINES: Record<string, readonly [string, readonly string[], readonly string[], readonly string[]]> = {
  warm_hotkey_p95: ['warm-aligned-200', CORPORA, ['hotkey_p95_us'], APPS.slice(1)],
  deep_forward_footprint: ['deep-aligned-10000', CORPORA, [DEEP_BYTES], DEEP_REQUIRED],
  mixed_steady_disk: ['deep-aligned-10000', ['mixed'], STEADY_BYTES, DEEP_REQUIRED],
};
export const MAX_EVENTS = 12500;
const MAX_LINE_BYTES = 16384;
const MAX_SAFE_INT_63 = 2n ** 63n;
const MAX_UINT_64 = 2n ** 64n;

type Shape = readonly [number, number] | null;
export type FidelityItem = readonly [string, Shape, Buffer];

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isStrictInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value);
}

function isDurationOrBytes(value: unknown): value is number {
  return isStrictInt(value) && value > 0 && BigInt(value) < MAX_SAFE_INT_63;
}

function isLabel(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.length <= 128 && value.trim().length > 0;
}

function shake256Digest(input: Buffer, outputLength: number): Buffer {
  return createHash('shake256', { outputLength }).update(input).digest();
}

function source(corpus: string, n: number): FidelityItem {
  if (!(CORPORA as readonly string[]).includes(corpus) || !isStrictInt(n) || n < 0 || n >= 10000) {
    throw new Error('invalid corpus/item index');
  }
  const tag = Buffer.from(`nami-resource-v1:${n}:`, 'utf8');
  if (corpus === 'image' || (corpus === 'mixed' && n % 3 === 2)) {
    const nBytes = Buffer.alloc(4);
    nBytes.writeUInt32BE(n, 0);
    if (n % 128 === 125) {
      // A compressible screenshot-sized image, not a thumbnail proxy.
      const stripe = shake256Digest(tag, 1280 * 3 * 8);
      const chunks: Buffer[] = [nBytes, stripe.subarray(4)];
      for (let i = 0; i < 89; i++) chunks.push(stripe);
      return ['image/png', [1280, 720], Buffer.concat(chunks)];
    }
    const pixels = Buffer.concat([nBytes, shake256Digest(tag, 96 * 64 * 3 - 4)]);
    return ['image/png', [96, 64], pixels];
  }
  const text = Buffer.concat([
    tag,
    Buffer.from('合成 🌊\n', 'utf8'),
    Buffer.from(shake256Digest(tag, 128).toString('hex'), 'utf8'),
  ]);
  if (n % (corpus === 'mixed' ? 3 : 2) === 1) {
    return ['text/html', null, Buffer.concat([Buffer.from('<p><strong>', 'utf8'), text, Buffer.from('</strong></p>', 'utf8')])];
  }
  return ['text/plain', null, text];
}

function pngChunk(kind: string, data: Buffer): Buffer {
  const kindBuf = Buffer.from(kind, 'ascii');
  const payload = Buffer.concat([kindBuf, data]);
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(payload) >>> 0, 0);
  return Buffer.concat([len, payload, crc]);
}

export function fixtureItem(corpus: string, index: number): readonly [string, Buffer] {
  const [mime, shape, data] = source(corpus, index);
  if (mime !== 'image/png' || shape === null) {
    return [mime, data];
  }
  const [width, height] = shape;
  const stride = width * 3;
  const rows = Buffer.alloc(height * (stride + 1));
  for (let y = 0; y < height; y++) {
    rows[y * (stride + 1)] = 0;
    data.copy(rows, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = 2;
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', header),
    pngChunk('IDAT', deflateSync(rows)),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
  return [mime, png];
}

function eventIndex(index: number): number {
  if (!isStrictInt(index) || index < 0 || index >= MAX_EVENTS) {
    throw new Error('invalid event index');
  }
  const block = Math.floor(index / 5);
  const pos = index % 5;
  return block * 4 + (pos % 4);
}

export function fixtureEvent(corpus: string, index: number): readonly [string, Buffer] {
  return fixtureItem(corpus, eventIndex(index));
}

export function fidelityHash(items: Iterable<FidelityItem>): string {
  const digest = createHash('sha256');
  let i = 0;
  for (const [mime, shape, data] of items) {
    if (i >= MAX_EVENTS || !['text/plain', 'text/html', 'image/png'].includes(mime)) {
      throw new Error('unsupported fidelity input');
    }
    digest.update(mime, 'utf8');
    digest.update(Buffer.from([0]));
    if (mime === 'image/png') {
      if (!shape || shape[0] <= 0 || shape[0] > 65535 || shape[1] <= 0 || shape[1] > 65535 || data.length !== shape[0] * shape[1] * 3) {
        throw new Error('unexpected RGB8 image size');
      }
      const dims = Buffer.alloc(4);
      dims.writeUInt16BE(shape[0], 0);
      dims.writeUInt16BE(shape[1], 2);
      digest.update(dims);
    } else if (shape !== null) {
      throw new Error('text has no dimensions');
    }
    const len = Buffer.alloc(8);
    len.writeBigUInt64BE(BigInt(data.length), 0);
    digest.update(len);
    digest.update(data);
    i += 1;
  }
  return digest.digest('hex');
}

const expectedCache = new Map<string, string>();
export function expectedDigest(corpus: string, count: number): string {
  const key = `${corpus}:${count}`;
  const cached = expectedCache.get(key);
  if (cached) return cached;
  const items: FidelityItem[] = [];
  const total = Math.floor((count * 5) / 4);
  for (let i = 0; i < total; i++) {
    items.push(source(corpus, eventIndex(i)));
  }
  const value = fidelityHash(items);
  if (expectedCache.size >= 6) {
    const first = expectedCache.keys().next().value;
    if (first !== undefined) expectedCache.delete(first);
  }
  expectedCache.set(key, value);
  return value;
}

function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) {
    return `[${value.map((item) => canonicalJson(item)).join(',')}]`;
  }
  if (isPlainObject(value)) {
    const keys = Object.keys(value).sort();
    return `{${keys.map((key) => `${JSON.stringify(key)}:${canonicalJson(value[key])}`).join(',')}}`;
  }
  return JSON.stringify(value);
}

function sha256Bytes(text: string): Buffer {
  return createHash('sha256').update(text, 'utf8').digest();
}

export interface PlanSlot {
  readonly round: number;
  readonly load: string;
  readonly corpus: string;
  readonly app: string;
}

export interface BenchmarkPlan {
  readonly version: number;
  readonly host: string;
  readonly seed: number;
  readonly loads: Record<string, number>;
  readonly fixtures: Record<string, Record<string, string>>;
  readonly checkpoints: readonly string[];
  readonly resource_metrics: readonly string[];
  readonly raw_metric: string;
  readonly min_samples: number;
  readonly max_samples: number;
  readonly minimum_gain_percent: number;
  readonly median_confidence: number;
  readonly noise: string;
  readonly steady_interval_ns: number;
  readonly headlines: Record<
    string,
    { load: string; corpora: readonly string[]; metrics: readonly string[]; required_opponents: readonly string[] }
  >;
  readonly slots: readonly PlanSlot[];
  plan_id?: string;
}

export function plan(host: string, seed: number): BenchmarkPlan {
  if (!isLabel(host) || !isStrictInt(seed) || seed < 0 || BigInt(seed) >= MAX_UINT_64) {
    throw new Error('expected a short host/session label and unsigned 64-bit seed');
  }
  const fixtures: Record<string, Record<string, string>> = {};
  for (const [load, count] of Object.entries(LOADS)) {
    fixtures[load] = {};
    for (const corpus of CORPORA) {
      fixtures[load][corpus] = expectedDigest(corpus, count);
    }
  }
  const slots: PlanSlot[] = [];
  for (let r = 1; r <= ROUNDS; r++) {
    const pairs: Array<[string, string]> = [];
    for (const load of Object.keys(LOADS)) {
      for (const corpus of CORPORA) {
        pairs.push([load, corpus]);
      }
    }
    pairs.sort((a, b) =>
      Buffer.compare(sha256Bytes(`${seed}:${r}:(${a[0]}, ${a[1]})`), sha256Bytes(`${seed}:${r}:(${b[0]}, ${b[1]})`)),
    );
    for (const [load, corpus] of pairs) {
      const apps = [...APPS].sort((a, b) =>
        Buffer.compare(
          sha256Bytes(`${seed}:${r}:(${load}, ${corpus}, ${a})`),
          sha256Bytes(`${seed}:${r}:(${load}, ${corpus}, ${b})`),
        ),
      );
      for (const app of apps) {
        slots.push({ round: r, load, corpus, app });
      }
    }
  }
  const headlines: BenchmarkPlan['headlines'] = {};
  for (const [name, [load, corpora, metrics, required]] of Object.entries(HEADLINES)) {
    headlines[name] = { load, corpora, metrics, required_opponents: required };
  }
  const spec: BenchmarkPlan = {
    version: 2,
    host,
    seed,
    loads: { ...LOADS },
    fixtures,
    checkpoints: [...CHECKPOINTS],
    resource_metrics: [...RESOURCE_METRICS],
    raw_metric: HOTKEY,
    min_samples: MIN_SAMPLES,
    max_samples: MAX_SAMPLES,
    minimum_gain_percent: MIN_GAIN_PERCENT,
    median_confidence: 0.95,
    noise: 'max relative MAD of each app across paired rounds',
    steady_interval_ns: STEADY_NS,
    headlines,
    slots,
  };
  spec.plan_id = createHash('sha256').update(canonicalJson(spec), 'utf8').digest('hex');
  return spec;
}

function metricNames(load: string): string[] {
  return [
    'hotkey_p50_us',
    'hotkey_p95_us',
    ...RESOURCE_METRICS,
    ...STEADY_BYTES,
    ...(load.startsWith('deep') ? [...CHECKPOINTS, DEEP_BYTES] : []),
  ];
}

function comb(n: number, k: number): number {
  if (k < 0 || k > n) return 0;
  let result = 1;
  for (let i = 1; i <= k; i++) {
    result = (result * (n - k + i)) / i;
  }
  return result;
}

function median(values: readonly number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

export interface PairedStats {
  n: number;
  median_difference: number | null;
  difference_ci: [number, number] | null;
  median_gain_percent: number | null;
  gain_ci_percent: [number, number] | null;
  ci_order: number | null;
  ci_coverage: number | null;
  noise_percent: { nami?: number; opponent?: number };
  required_gain_percent: number;
  passes: boolean;
}

export function paired(pairs: ReadonlyArray<readonly [number, number]>): PairedStats {
  const n = pairs.length;
  const differences = pairs.map(([nami, other]) => other - nami).sort((a, b) => a - b);
  const gains = pairs.map(([nami, other]) => (100 * (other - nami)) / other).sort((a, b) => a - b);
  // For 1-based order k the excluded binomial tails are 2*P(Bin(n,1/2)<k).
  let tail = 0;
  let k = 0;
  let coverage: number | null = null;
  const totalOutcomes = 2 ** n;
  for (let i = 0; i < Math.floor(n / 2); i++) {
    tail += comb(n, i);
    if (40 * tail > totalOutcomes) break; // two tails together exceed 5%
    k = i + 1;
    coverage = 1 - (2 * tail) / totalOutcomes;
  }
  const diffCi: [number, number] | null = k ? [differences[k - 1], differences[n - k]] : null;
  const gainCi: [number, number] | null = k ? [gains[k - 1], gains[n - k]] : null;

  const relativeMad = (series: readonly number[]): number => {
    const center = median(series);
    return (100 * median(series.map((v) => Math.abs(v - center)))) / center;
  };

  const noisePercent: { nami?: number; opponent?: number } = {};
  const noise: number[] = [];
  if (n > 0) {
    const namiNoise = relativeMad(pairs.map(([a]) => a));
    const oppNoise = relativeMad(pairs.map(([, b]) => b));
    noise.push(namiNoise, oppNoise);
    noisePercent.nami = namiNoise;
    noisePercent.opponent = oppNoise;
  }
  const floor = Math.max(MIN_GAIN_PERCENT, ...noise);
  return {
    n,
    median_difference: n > 0 ? median(differences) : null,
    difference_ci: diffCi,
    median_gain_percent: n > 0 ? median(gains) : null,
    gain_ci_percent: gainCi,
    ci_order: k || null,
    ci_coverage: coverage,
    noise_percent: noisePercent,
    required_gain_percent: floor,
    passes: n === ROUNDS && diffCi !== null && gainCi !== null && diffCi[0] > 0 && gainCi[0] > floor,
  };
}

function extractMetrics(
  row: Record<string, unknown>,
  spec: BenchmarkPlan,
): { metrics: Record<string, number>; reasons: string[] } {
  const load = row.load as string;
  const corpus = row.corpus as string;
  const reasons: string[] = [];
  if ('na' in row) {
    const cap = row.max_history_items;
    const naKeys = new Set(['round', 'load', 'corpus', 'app', 'plan_id', 'host', 'na', 'max_history_items']);
    const keys = Object.keys(row);
    const sameKeys = keys.length === naKeys.size && keys.every((k) => naKeys.has(k));
    if (!isLabel(row.na) || !sameKeys || !isStrictInt(cap) || cap <= 0 || cap >= LOADS[load]) {
      throw new Error('capacity N/A requires a reason, insufficient capacity and no metrics');
    }
    return { metrics: {}, reasons: [`N/A: ${row.na}`] };
  }
  for (const key of ['resources_sufficient', 'helpers_attributed']) {
    if (row[key] !== true) reasons.push(`${key} not confirmed`);
  }
  if (row.fidelity !== spec.fixtures[load][corpus]) {
    reasons.push('fidelity mismatch or absent');
  }
  if (!isStrictInt(row.history_items) || row.history_items !== LOADS[load]) {
    reasons.push('history depth mismatch or absent');
  }
  const data = row.metrics === undefined ? {} : row.metrics;
  const deep = load.startsWith('deep');
  const allowed = new Set<string>([
    HOTKEY,
    ...RESOURCE_METRICS,
    'steady_disk_repeat',
    ...(deep ? ['scroll_us', 'forward_10000_sample'] : []),
  ]);
  if (!isPlainObject(data) || Object.keys(data).some((k) => !allowed.has(k))) {
    throw new Error('unknown metric or wrong load');
  }
  const result: Record<string, number> = {};
  for (const key of RESOURCE_METRICS) {
    if (key in data) result[key] = data[key] as number;
  }
  const scroll = data.scroll_us === undefined ? {} : data.scroll_us;
  const checkpointSet = new Set<string>(CHECKPOINTS);
  if (!isPlainObject(scroll) || Object.keys(scroll).some((k) => !checkpointSet.has(k))) {
    throw new Error('invalid scroll checkpoints');
  }
  for (const [k, v] of Object.entries(scroll)) {
    result[k] = v as number;
  }
  const raw = data[HOTKEY] === undefined ? [] : data[HOTKEY];
  if (
    !Array.isArray(raw)
    || raw.length > MAX_SAMPLES
    || !raw.every(isDurationOrBytes)
    || !Object.values(result).every(isDurationOrBytes)
  ) {
    throw new Error('invalid raw samples, duration or byte count');
  }
  if (raw.length >= MIN_SAMPLES) {
    const ordered = [...raw].sort((a, b) => a - b);
    for (const p of [50, 95]) {
      result[`hotkey_p${p}_us`] = ordered[Math.floor((raw.length * p + 99) / 100) - 1];
    }
  } else {
    reasons.push('insufficient raw hotkey samples');
  }
  if (deep && Object.keys(scroll).length !== checkpointSet.size) {
    reasons.push('incomplete traversal');
  }
  if (!('group_footprint_bytes' in result)) {
    reasons.push('missing group footprint');
  }
  if (reasons.length > 0) {
    return { metrics: {}, reasons };
  }

  const start = row.started_ns as number;
  const end = row.ended_ns as number;
  if ('forward_10000_sample' in data) {
    const sample = data.forward_10000_sample;
    const keys = ['arrived_ns', 'sample_ns', 'reverse_started_ns', 'group_footprint_bytes'] as const;
    if (!isPlainObject(sample) || !keys.every((k) => isDurationOrBytes(sample[k]))) {
      throw new Error('invalid forward_10000_sample');
    }
    const arrived = sample.arrived_ns as number;
    const sampleNs = sample.sample_ns as number;
    const reverseStarted = sample.reverse_started_ns as number;
    if (start <= arrived && arrived <= sampleNs && sampleNs < reverseStarted && reverseStarted <= end) {
      result[DEEP_BYTES] = sample.group_footprint_bytes as number;
    }
  }
  if ('steady_disk_repeat' in data) {
    const sample = data.steady_disk_repeat;
    const keys = ['first_ns', 'repeat_ns', 'logical_bytes', 'allocated_bytes'] as const;
    if (!isPlainObject(sample) || !keys.every((k) => isDurationOrBytes(sample[k]))) {
      throw new Error('invalid steady_disk_repeat');
    }
    const firstNs = sample.first_ns as number;
    const repeatNs = sample.repeat_ns as number;
    if (
      start <= firstNs
      && firstNs <= repeatNs - STEADY_NS
      && repeatNs <= end
      && sample.logical_bytes === result.logical_bytes
      && sample.allocated_bytes === result.allocated_bytes
    ) {
      result.steady_logical_bytes = sample.logical_bytes as number;
      result.steady_allocated_bytes = sample.allocated_bytes as number;
    }
  }
  return { metrics: result, reasons: [] };
}

interface Comparison extends PairedStats {
  load: string;
  corpus: string;
  competitor: string;
  metric: string;
  rounds: number[];
  pairs: Array<[number, number]>;
}

function buildConclusions(
  comparisons: readonly Comparison[],
  na: Map<string, Array<readonly [string, number]>>,
) {
  const conclusions: Record<string, {
    status: string;
    load: string;
    required_opponents: readonly string[];
    capacity_na: Array<{ corpus: string; app: string; reason: string; max_history_items: number }>;
    incomplete: Array<{ corpus: string; app: string; metric: string }>;
    not_leading: Array<{ corpus: string; app: string; metric: string }>;
  }> = {};
  for (const [name, [load, corpora, metrics, required]] of Object.entries(HEADLINES)) {
    const incomplete: Array<{ corpus: string; app: string; metric: string }> = [];
    const notLeading: Array<{ corpus: string; app: string; metric: string }> = [];
    const skipped: Array<{ corpus: string; app: string; reason: string; max_history_items: number }> = [];
    for (const c of comparisons) {
      if (c.load !== load || !corpora.includes(c.corpus) || !metrics.includes(c.metric)) continue;
      const app = c.competitor;
      const corpus = c.corpus;
      const reasons = na.get(`${load}\0${corpus}\0${app}`) ?? [];
      const distinctReasons = new Set(reasons.map(([reason, cap]) => `${reason}\0${cap}`));
      if (!required.includes(app) && reasons.length === ROUNDS && distinctReasons.size === 1) {
        if (c.metric === metrics[0]) {
          const [reason, cap] = reasons[0];
          skipped.push({ corpus, app, reason, max_history_items: cap });
        }
        continue;
      }
      const cell = { corpus, app, metric: c.metric };
      if (c.n !== ROUNDS) incomplete.push(cell);
      else if (!c.passes) notLeading.push(cell);
    }
    let status: string;
    if (incomplete.length > 0) {
      status = 'inconclusive';
    } else if (notLeading.length > 0) {
      status = 'not_demonstrated';
    } else {
      status = 'lead';
    }
    conclusions[name] = {
      status,
      load,
      required_opponents: required,
      capacity_na: skipped,
      incomplete,
      not_leading: notLeading,
    };
  }
  return conclusions;
}

function slotKey(load: string, corpus: string, app: string, round: number): string {
  return `${load}\0${corpus}\0${app}\0${round}`;
}

function compareTuples(a: readonly [string, string, string, number], b: readonly [string, string, string, number]): number {
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
  }
  return a[3] - b[3];
}

export function report(host: string, seed: number, observations: Iterable<unknown>) {
  const spec = plan(host, seed);
  const expected = new Map<string, [string, string, string, number]>();
  for (const s of spec.slots) {
    expected.set(slotKey(s.load, s.corpus, s.app, s.round), [s.load, s.corpus, s.app, s.round]);
  }
  const seen = new Map<string, Record<string, number>>();
  const blocks = new Map<number, string>();
  const usedBlocks = new Set<string>();
  const runs = new Set<string>();
  const excluded: Array<{ slot: [string, string, string, number]; reasons: string[] }> = [];
  const windows = new Map<string, [number, number]>();
  const traces = new Set<string>();
  const na = new Map<string, Array<readonly [string, number]>>();

  for (const rawRow of observations) {
    if (!isPlainObject(rawRow) || rawRow.host !== host || rawRow.plan_id !== spec.plan_id) {
      throw new Error('host/plan mismatch');
    }
    const load = rawRow.load;
    const corpus = rawRow.corpus;
    const app = rawRow.app;
    const round = rawRow.round;
    if (
      typeof load !== 'string'
      || typeof corpus !== 'string'
      || typeof app !== 'string'
      || !isStrictInt(round)
    ) {
      throw new Error('unexpected or duplicate observation slot');
    }
    const key = slotKey(load, corpus, app, round);
    if (!expected.has(key) || seen.has(key)) {
      throw new Error('unexpected or duplicate observation slot');
    }
    let start = 0;
    let end = 0;
    if (!('na' in rawRow)) {
      const block = rawRow.block_id;
      const run = rawRow.run_id;
      if (!isLabel(block) || !isLabel(run) || runs.has(run)) {
        throw new Error('missing acquisition identifiers or reused run_id');
      }
      if ((blocks.has(round) && blocks.get(round) !== block) || (!blocks.has(round) && usedBlocks.has(block))) {
        throw new Error('inconsistent or reused independent block_id');
      }
      blocks.set(round, block);
      usedBlocks.add(block);
      runs.add(run);
      if (!isDurationOrBytes(rawRow.started_ns) || !isDurationOrBytes(rawRow.ended_ns) || rawRow.ended_ns <= rawRow.started_ns) {
        throw new Error('invalid acquisition window');
      }
      start = rawRow.started_ns;
      end = rawRow.ended_ns;
      windows.set(key, [start, end]);
    }
    const { metrics, reasons } = extractMetrics(rawRow, spec);
    seen.set(key, metrics);
    if ('na' in rawRow) {
      const groupKey = `${load}\0${corpus}\0${app}`;
      const list = na.get(groupKey) ?? [];
      list.push([rawRow.na as string, rawRow.max_history_items as number]);
      na.set(groupKey, list);
    }
    if (reasons.length > 0) {
      excluded.push({ slot: [load, corpus, app, round], reasons });
    } else {
      // Exact trace reuse cannot establish independent rounds, even with fresh labels.
      const raw = (rawRow.metrics as Record<string, unknown>)[HOTKEY] as number[];
      const sumUs = raw.reduce((acc, value) => acc + value, 0);
      if (sumUs * 1000 > end - start) {
        throw new Error('raw hotkey durations exceed acquisition window');
      }
      const traceBuf = Buffer.alloc(raw.length * 8);
      for (let i = 0; i < raw.length; i++) {
        traceBuf.writeBigUInt64BE(BigInt(raw[i]), i * 8);
      }
      const trace = `${load}\0${corpus}\0${app}\0${createHash('sha256').update(traceBuf).digest('hex')}`;
      if (traces.has(trace)) {
        throw new Error('reused raw hotkey trace across rounds');
      }
      traces.add(trace);
    }
  }

  let previousEnd = 0;
  for (const s of spec.slots) {
    const key = slotKey(s.load, s.corpus, s.app, s.round);
    const window = windows.get(key);
    if (window) {
      const [start, end] = window;
      if (start < previousEnd) {
        throw new Error('acquisitions overlap or violate frozen order');
      }
      previousEnd = end;
    }
  }

  const comparisons: Comparison[] = [];
  for (const load of Object.keys(LOADS)) {
    for (const corpus of CORPORA) {
      for (const app of APPS.slice(1)) {
        for (const metric of metricNames(load)) {
          const rounds: number[] = [];
          const pairs: Array<[number, number]> = [];
          for (let r = 1; r <= ROUNDS; r++) {
            const a = seen.get(slotKey(load, corpus, APPS[0], r));
            const b = seen.get(slotKey(load, corpus, app, r));
            if (a && b && metric in a && metric in b) {
              rounds.push(r);
              pairs.push([a[metric], b[metric]]);
            }
          }
          comparisons.push({ load, corpus, competitor: app, metric, rounds, pairs, ...paired(pairs) });
        }
      }
    }
  }

  const missingSlots = [...expected.entries()]
    .filter(([key]) => !seen.has(key))
    .map(([, tuple]) => tuple)
    .sort(compareTuples);
  excluded.sort((a, b) => compareTuples(a.slot, b.slot));

  return {
    plan_id: spec.plan_id,
    missing_slots: missingSlots,
    excluded,
    comparisons,
    conclusions: buildConclusions(comparisons, na),
  };
}

/** Reject duplicate object keys at any nesting depth before parsing JSON. */
function assertUniqueJsonKeys(text: string): void {
  let i = 0;
  const skipWs = () => {
    while (i < text.length && (text[i] === ' ' || text[i] === '\t' || text[i] === '\r' || text[i] === '\n')) i += 1;
  };
  const readString = (): string => {
    const start = i;
    i += 1;
    while (i < text.length) {
      const ch = text[i];
      if (ch === '\\') {
        i += 2;
      } else if (ch === '"') {
        i += 1;
        return JSON.parse(text.slice(start, i)) as string;
      } else {
        i += 1;
      }
    }
    throw new Error('unterminated JSON string');
  };
  const walk = (): void => {
    skipWs();
    const ch = text[i];
    if (ch === '{') {
      i += 1;
      skipWs();
      if (text[i] === '}') {
        i += 1;
        return;
      }
      const keys = new Set<string>();
      for (;;) {
        skipWs();
        if (text[i] !== '"') throw new Error('expected JSON object key');
        const key = readString();
        if (keys.has(key)) throw new Error('duplicate JSON field');
        keys.add(key);
        skipWs();
        if (text[i] !== ':') throw new Error('expected colon');
        i += 1;
        walk();
        skipWs();
        if (text[i] === ',') {
          i += 1;
        } else if (text[i] === '}') {
          i += 1;
          return;
        } else {
          throw new Error('expected comma or closing brace');
        }
      }
    } else if (ch === '[') {
      i += 1;
      skipWs();
      if (text[i] === ']') {
        i += 1;
        return;
      }
      for (;;) {
        walk();
        skipWs();
        if (text[i] === ',') {
          i += 1;
        } else if (text[i] === ']') {
          i += 1;
          return;
        } else {
          throw new Error('expected comma or closing bracket');
        }
      }
    } else if (ch === '"') {
      readString();
    } else {
      while (i < text.length && !' \t\r\n,}]'.includes(text[i])) i += 1;
    }
  };
  walk();
}

export function parseObservations(buffer: Buffer): unknown[] {
  const results: unknown[] = [];
  let offset = 0;
  while (offset < buffer.length) {
    let newlineIdx = buffer.indexOf(0x0a, offset);
    if (newlineIdx === -1) newlineIdx = buffer.length;
    const end = newlineIdx < buffer.length ? newlineIdx + 1 : newlineIdx;
    if (end - offset > MAX_LINE_BYTES) {
      throw new Error('observation line exceeds 16384 bytes');
    }
    const line = buffer.subarray(offset, newlineIdx).toString('utf8');
    offset = end;
    assertUniqueJsonKeys(line);
    results.push(JSON.parse(line));
  }
  return results;
}

function usageExit(message: string): never {
  console.error(message);
  process.exit(2);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const command = args[0];
  if (command !== 'plan' && command !== 'report') {
    usageExit('Usage: node tools/resource-benchmark.ts plan|report --host <label> --seed <uint> [observations.jsonl]');
  }
  let host: string | undefined;
  let seedRaw: string | undefined;
  const positional: string[] = [];
  for (let i = 1; i < args.length; i++) {
    const arg = args[i];
    if (arg === '--host') {
      host = args[++i];
    } else if (arg === '--seed') {
      seedRaw = args[++i];
    } else {
      positional.push(arg);
    }
  }
  if (!host || seedRaw === undefined || !/^\d+$/.test(seedRaw)) {
    usageExit('Expected --host <label> and --seed <uint>');
  }
  const seed = Number.parseInt(seedRaw, 10);
  try {
    let result: unknown;
    if (command === 'plan') {
      if (positional.length !== 0) usageExit('Unexpected arguments for plan');
      result = plan(host, seed);
    } else {
      if (positional.length !== 1) usageExit('Expected observations JSONL path');
      result = report(host, seed, parseObservations(fs.readFileSync(positional[0])));
    }
    console.log(JSON.stringify(result, null, 2));
  } catch (error) {
    usageExit(error instanceof Error ? error.message : String(error));
  }
}
