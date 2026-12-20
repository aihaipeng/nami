/** Offline protocol tests: observations below are invented, never app timings. */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32, inflateSync } from 'node:zlib';
import { describe, expect, it } from 'vitest';
import {
  type BenchmarkPlan,
  CHECKPOINTS,
  expectedDigest,
  fidelityHash,
  type FidelityItem,
  fixtureEvent,
  fixtureItem,
  HOTKEY,
  paired,
  parseObservations,
  plan as buildPlan,
  report as buildReport,
  RESOURCE_METRICS,
  STEADY_NS,
} from '../../tools/resource-benchmark.ts';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const SCRIPT = path.join(ROOT, 'tools/resource-benchmark.ts');

function decoded(mime: string, payload: Buffer): FidelityItem {
  if (mime !== 'image/png') {
    payload.toString('utf8');
    return [mime, null, payload];
  }
  expect(payload.subarray(0, 8)).toEqual(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
  let i = 8;
  const chunks = new Map<string, Buffer>();
  while (i < payload.length) {
    const n = payload.readUInt32BE(i);
    const kind = payload.subarray(i + 4, i + 8).toString('ascii');
    const data = payload.subarray(i + 8, i + 8 + n);
    chunks.set(kind, data);
    expect(payload.readUInt32BE(i + 8 + n)).toBe(crc32(payload.subarray(i + 4, i + 8 + n)) >>> 0);
    i += n + 12;
  }
  expect(i).toBe(payload.length);
  expect(chunks.get('IEND')).toEqual(Buffer.alloc(0));
  const ihdr = chunks.get('IHDR')!;
  const w = ihdr.readUInt32BE(0);
  const h = ihdr.readUInt32BE(4);
  expect([...ihdr.subarray(8)]).toEqual([8, 2, 0, 0, 0]);
  const rows = inflateSync(chunks.get('IDAT')!);
  const stride = 3 * w + 1;
  expect(rows.length).toBe(h * stride);
  const rgb = Buffer.alloc(w * h * 3);
  for (let y = 0; y < h; y++) {
    expect(rows[y * stride]).toBe(0);
    rows.copy(rgb, y * w * 3, y * stride + 1, (y + 1) * stride);
  }
  return [mime, [w, h], rgb];
}

function makeRow(spec: BenchmarkPlan, slot: BenchmarkPlan['slots'][number], run: number): Record<string, unknown> {
  const { round: r, load, corpus: c } = slot;
  const base = r + (slot.app === 'Nami' ? 100 : 200);
  const start = (run + 1) * 1e10;
  const metrics: Record<string, unknown> = {};
  for (const k of RESOURCE_METRICS) metrics[k] = base;
  metrics[HOTKEY] = Array.from({ length: 30 }, (_, i) => base + (29 - i));
  metrics.steady_disk_repeat = {
    first_ns: start + 2e9,
    repeat_ns: start + 8e9,
    logical_bytes: base,
    allocated_bytes: base,
  };
  if (load.startsWith('deep')) {
    metrics.forward_10000_sample = {
      arrived_ns: start + 1e7,
      sample_ns: start + 1e8,
      reverse_started_ns: start + 1e9,
      group_footprint_bytes: 2 * base,
    };
    const scroll: Record<string, number> = {};
    for (const cp of CHECKPOINTS) scroll[cp] = base;
    metrics.scroll_us = scroll;
  }
  return {
    ...slot,
    host: spec.host,
    plan_id: spec.plan_id,
    run_id: String(run),
    block_id: `block-${r}`,
    started_ns: start,
    ended_ns: start + 1e10,
    history_items: spec.loads[load],
    helpers_attributed: true,
    resources_sufficient: true,
    fidelity: spec.fixtures[load][c],
    metrics,
  };
}

function statuses(result: ReturnType<typeof buildReport>): Record<string, string> {
  return Object.fromEntries(Object.entries(result.conclusions).map(([k, c]) => [k, c.status]));
}

function markCapacityNa(row: Record<string, unknown>): void {
  row.na = 'Configured history maximum verified in lab: 5000 items';
  row.max_history_items = 5000;
  for (const key of [
    'metrics',
    'run_id',
    'block_id',
    'started_ns',
    'ended_ns',
    'history_items',
    'fidelity',
    'resources_sufficient',
    'helpers_attributed',
  ]) {
    delete row[key];
  }
}

const sessionPlan = buildPlan('lab-test-session', 42);
const freshObservations = () => sessionPlan.slots.map((s, i) => makeRow(sessionPlan, s, i));
const report = (rows: Iterable<unknown>) => buildReport('lab-test-session', 42, rows);

describe('tools/resource-benchmark.ts', () => {
  it.each([
    ['text', ['text/plain', 'text/html']],
    ['image', ['image/png']],
    ['mixed', ['text/plain', 'text/html', 'image/png']],
  ] as const)('fixture cardinality and observed fidelity for %s', (corpus, kinds) => {
    const events = Array.from({ length: 250 }, (_, i) => {
      const [mime, payload] = fixtureEvent(corpus, i);
      return decoded(mime, payload);
    });
    expect([...new Set(events.map((e) => e[0]))].sort()).toEqual([...kinds].sort());
    if ((kinds as readonly string[]).includes('image/png')) {
      const shapes = new Set(
        events.filter((e) => e[0] === 'image/png').map((e) => `${e[1]![0]}x${e[1]![1]}`),
      );
      expect(shapes).toEqual(new Set(['96x64', '1280x720']));
    }
    const keys = events.map(([m, s, b]) => `${m}:${s ? s.join('x') : ''}:${b.toString('hex')}`);
    expect(new Set(keys).size).toBe(200);
    for (let i = 0; i < 50; i++) {
      expect(keys[i * 5 + 4]).toBe(keys[i * 5]);
    }
    const nonReplay = events.filter((_, i) => i % 5 !== 4);
    const items = Array.from({ length: 200 }, (_, i) => {
      const [mime, payload] = fixtureItem(corpus, i);
      return decoded(mime, payload);
    });
    expect(fidelityHash(nonReplay)).toBe(fidelityHash(items));
    expect(fidelityHash(events)).toBe(expectedDigest(corpus, 200));
    expect(fidelityHash([...events].reverse())).not.toBe(expectedDigest(corpus, 200));
    expect(fixtureEvent(corpus, 12499)[1]).toEqual(fixtureEvent(corpus, 12495)[1]);
    expect(fixtureEvent(corpus, 12498)[1]).not.toEqual(fixtureEvent(corpus, 0)[1]);
    expect(() => fixtureEvent(corpus, 12500)).toThrow();
  });

  it('hash checks original pixels, dimensions, and rich format', () => {
    const [mime, shape, pixels] = decoded(...fixtureEvent('image', 0));
    const [w, h] = shape!;
    const original = fidelityHash([[mime, [w, h], pixels]]);
    expect(fidelityHash([[mime, [h, w], pixels]])).not.toBe(original);
    const flipped = Buffer.from(pixels);
    flipped[flipped.length - 1] ^= 1;
    expect(fidelityHash([[mime, [w, h], flipped]])).not.toBe(original);
    const [rich, , html] = decoded(...fixtureEvent('text', 1));
    expect(html.includes(Buffer.from('<strong>'))).toBe(true);
    expect(fidelityHash([[rich, null, html]])).not.toBe(fidelityHash([['text/plain', null, html]]));
  });

  it('frozen schedule is deterministic', () => {
    expect(sessionPlan).toEqual(buildPlan('lab-test-session', 42));
    expect(sessionPlan.plan_id).not.toBe(buildPlan('other-session', 42).plan_id);
    expect(sessionPlan.slots).not.toEqual(buildPlan('lab-test-session', 43).slots);
    expect(sessionPlan.loads).toEqual({
      'warm-default-200': 200,
      'warm-aligned-200': 200,
      'deep-aligned-10000': 10000,
    });
    expect(sessionPlan.slots).toHaveLength(10 * 4 * 3 * 3);
    expect(new Set(sessionPlan.slots.map((s) => JSON.stringify(s))).size).toBe(360);
    expect(new Set(sessionPlan.slots.map((s) => s.app))).toEqual(new Set(['Nami', 'EcoPaste', 'Maccy', 'CopyQ']));
    expect(new Set(sessionPlan.slots.map((s) => s.round))).toEqual(new Set([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]));
    expect(sessionPlan.fixtures['warm-default-200'].mixed).not.toBe(sessionPlan.fixtures['deep-aligned-10000'].mixed);
  });

  it('pairs by round and uses raw nearest-rank p95', () => {
    const result = report([...freshObservations()].reverse());
    expect(Object.values(statuses(result)).every((s) => s === 'lead')).toBe(true);
    expect(result.missing_slots).toEqual([]);
    expect(result.excluded).toEqual([]);
    const c = result.comparisons.find((item) => item.metric === 'hotkey_p95_us')!;
    expect(c.rounds).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    expect(c.pairs).toEqual(Array.from({ length: 10 }, (_, i) => [129 + i, 229 + i]));
    expect(c.difference_ci).toEqual([100, 100]);
    expect(c.gain_ci_percent![0]).toBeCloseTo(10000 / 237);
    expect(c.gain_ci_percent![1]).toBeCloseTo(10000 / 230);
    expect(c.median_gain_percent).toBeCloseTo((10000 / 233 + 10000 / 234) / 2);
  });

  it('exact two-sided order bounds and insufficient rounds', () => {
    const stats = paired(Array.from({ length: 10 }, (_, i) => [10, 11 + i] as const));
    expect(stats.ci_order).toBe(2);
    expect(stats.ci_coverage).toBe(1002 / 1024);
    expect(stats.difference_ci).toEqual([2, 9]);
    expect(stats.gain_ci_percent![0]).toBeCloseTo(200 / 12);
    expect(stats.gain_ci_percent![1]).toBeCloseTo(900 / 19);
    expect(paired(Array.from({ length: 5 }, () => [1, 2] as const)).difference_ci).toBeNull();
    const six = paired(Array.from({ length: 6 }, () => [1, 2] as const));
    expect(six.ci_coverage).toBe(62 / 64);
    expect(six.passes).toBe(false);
  });

  it('zero lower bound, practical margin, and baseline noise are vetoes', () => {
    const tied = paired([
      [100, 100], [100, 100],
      ...Array.from({ length: 8 }, () => [80, 100] as const),
    ]);
    expect(tied.median_gain_percent).toBe(20);
    expect(tied.difference_ci![0]).toBe(0);
    expect(tied.passes).toBe(false);
    expect(paired(Array.from({ length: 10 }, () => [95, 100] as const)).passes).toBe(false);
    const noisy = paired(Array.from({ length: 5 }, () => [[90, 100] as const, [180, 200] as const]).flat());
    expect(noisy.gain_ci_percent).toEqual([10, 10]);
    expect(noisy.difference_ci![0]).toBeGreaterThan(0);
    expect(noisy.noise_percent.opponent).toBeCloseTo(100 / 3);
    expect(noisy.passes).toBe(false);
  });

  it('capacity N/A scoped with required opponents', () => {
    const observations = freshObservations();
    for (const o of observations) {
      if ((o.load as string).startsWith('deep') && o.app === 'Maccy') markCapacityNa(o);
    }
    const result = report(observations);
    expect(new Set(Object.values(statuses(result)))).toEqual(new Set(['lead']));
    const disk = result.conclusions.mixed_steady_disk;
    expect(new Set(disk.required_opponents)).toEqual(new Set(['CopyQ', 'EcoPaste']));
    expect(disk.capacity_na).toEqual([
      {
        corpus: 'mixed',
        app: 'Maccy',
        max_history_items: 5000,
        reason: 'Configured history maximum verified in lab: 5000 items',
      },
    ]);
    expect(result.conclusions.warm_hotkey_p95.capacity_na).toEqual([]);
    expect(
      result.comparisons
        .filter((c) => c.competitor === 'Maccy' && c.load.startsWith('deep'))
        .every((c) => !c.passes),
    ).toBe(true);
  });

  it.each(['missing', 'one-na', 'one-missing', 'changed-reason', 'changed-cap', 'required-na'])(
    'missing or inconsistent is not an exemption (%s)',
    (testCase) => {
      let observations = freshObservations();
      const app = testCase === 'required-na' ? 'CopyQ' : 'Maccy';
      const slots = observations.filter(
        (o) => (o.load as string).startsWith('deep') && o.app === app && o.corpus === 'mixed',
      );
      for (const o of slots) {
        if (testCase === 'missing' || (testCase === 'one-missing' && o.round === 10)) {
          observations = observations.filter((item) => item !== o);
        } else if (testCase !== 'one-na' || o.round === 1) {
          markCapacityNa(o);
        }
      }
      if (testCase === 'changed-reason') slots[slots.length - 1].na = 'different explanation';
      if (testCase === 'changed-cap') slots[slots.length - 1].max_history_items = 4999;
      const result = report(observations);
      expect(statuses(result)).toEqual({
        warm_hotkey_p95: 'lead',
        deep_forward_footprint: 'inconclusive',
        mixed_steady_disk: 'inconclusive',
      });
      expect(result.conclusions.mixed_steady_disk.capacity_na).toEqual([]);
    },
  );

  it.each(['blank', 'sufficient-cap', 'measured'])('N/A needs explicit reason and capacity (%s)', (bad) => {
    const observations = freshObservations();
    const o = observations.find((item) => (item.load as string).startsWith('deep'))!;
    markCapacityNa(o);
    if (bad === 'blank') o.na = '  ';
    else if (bad === 'measured') o.history_items = 10000;
    else o.max_history_items = 10000;
    expect(() => report(observations)).toThrow(/capacity N\/A/);
  });

  it.each([
    '29-samples',
    'helpers_attributed',
    'resources_sufficient',
    'fidelity',
    'history_items',
    'reverse_top',
    'missing-opponent',
    'missing-round',
  ])('unqualified evidence is not ranked (%s)', (problem) => {
    let observations = freshObservations();
    const target = observations.find(
      (o) => (o.load as string).startsWith('deep') && o.app === 'CopyQ' && o.corpus === 'mixed',
    )!;
    if (problem === 'missing-round') observations = observations.filter((o) => o.round !== 7);
    else if (problem === 'missing-opponent') observations = observations.filter((o) => o.app !== 'EcoPaste');
    else if (problem === '29-samples') ((target.metrics as Record<string, unknown>)[HOTKEY] as number[]).pop();
    else if (problem === 'resources_sufficient' || problem === 'helpers_attributed') target[problem] = false;
    else if (problem === 'history_items') target.history_items = 200;
    else if (problem === 'fidelity') target.fidelity = '0'.repeat(64);
    else delete ((target.metrics as Record<string, unknown>).scroll_us as Record<string, number>)[problem];
    const result = report(observations);
    expect(result.excluded.length > 0 || result.missing_slots.length > 0).toBe(true);
    expect(statuses(result).mixed_steady_disk).toBe('inconclusive');
    expect(statuses(result).deep_forward_footprint).toBe('inconclusive');
    expect(statuses(result).warm_hotkey_p95).toBe(problem.startsWith('missing') ? 'inconclusive' : 'lead');
  });

  it.each(['absent', 'before-arrival', 'after-reversal', 'slower'])(
    'forward checkpoint not replaced by end of reverse (%s)',
    (bad) => {
      const observations = freshObservations();
      for (const o of observations) {
        if (o.app !== 'Nami' || !(o.load as string).startsWith('deep')) continue;
        const m = o.metrics as Record<string, Record<string, number>>;
        if (bad === 'absent') delete m.forward_10000_sample;
        else if (bad === 'before-arrival') m.forward_10000_sample.sample_ns = o.started_ns as number;
        else if (bad === 'after-reversal') m.forward_10000_sample.sample_ns = o.ended_ns as number;
        else m.forward_10000_sample.group_footprint_bytes *= 3;
      }
      expect(statuses(report(observations))).toEqual({
        warm_hotkey_p95: 'lead',
        mixed_steady_disk: 'lead',
        deep_forward_footprint: bad === 'slower' ? 'not_demonstrated' : 'inconclusive',
      });
    },
  );

  it.each(['logical_bytes', 'allocated_bytes', 'too-soon', 'missing', 'no-allocated'])(
    'disk requires both stable totals (%s)',
    (bad) => {
      const observations = freshObservations();
      const target = observations.find((o) => (o.load as string).startsWith('deep') && o.corpus === 'mixed')!;
      const m = target.metrics as Record<string, unknown>;
      if (bad === 'missing') delete m.steady_disk_repeat;
      else if (bad === 'no-allocated') delete m.allocated_bytes;
      else if (bad === 'too-soon') {
        const repeat = m.steady_disk_repeat as Record<string, number>;
        repeat.repeat_ns = repeat.first_ns + STEADY_NS - 1;
      } else {
        const repeat = m.steady_disk_repeat as Record<string, number>;
        repeat[bad] += 1;
      }
      expect(statuses(report(observations))).toEqual({
        warm_hotkey_p95: 'lead',
        deep_forward_footprint: 'lead',
        mixed_steady_disk: 'inconclusive',
      });
    },
  );

  it('stable but larger allocation is not a disk lead', () => {
    const observations = freshObservations();
    for (const o of observations) {
      if (o.app === 'Nami' && (o.load as string).startsWith('deep') && o.corpus === 'mixed') {
        const m = o.metrics as Record<string, unknown>;
        m.allocated_bytes = (m.allocated_bytes as number) * 3;
        (m.steady_disk_repeat as Record<string, number>).allocated_bytes = m.allocated_bytes as number;
      }
    }
    expect(statuses(report(observations))).toEqual({
      warm_hotkey_p95: 'lead',
      deep_forward_footprint: 'lead',
      mixed_steady_disk: 'not_demonstrated',
    });
  });

  it('diagnostics do not vote on unrelated claims', () => {
    const observations = freshObservations();
    const diagnostics = observations.filter((o) => o.load === 'warm-default-200');
    const result = report(observations.filter((o) => o.load !== 'warm-default-200'));
    expect(result.missing_slots).toHaveLength(diagnostics.length);
    expect(new Set(Object.values(statuses(result)))).toEqual(new Set(['lead']));
    expect(result.comparisons.some((c) => c.load === 'warm-default-200' && c.n === 0)).toBe(true);
  });

  it.each([
    'slot', 'run', 'block', 'split-block', 'host', 'plan_id', 'round',
    'copied-trace', 'overlap', 'impossible-window', 'searchable', 'nan',
    'bool', 'zero', 'huge', 'oversample',
  ])('rejects mixed, fabricated, or malformed rows (%s)', (bad) => {
    const observations = freshObservations();
    const a = observations[0];
    const other = observations.find((o) => o.round !== a.round)!;
    if (bad === 'slot') observations.push(a);
    else if (bad === 'run') other.run_id = a.run_id;
    else if (bad === 'block') other.block_id = a.block_id;
    else if (bad === 'split-block') a.block_id = 'different';
    else if (bad === 'host' || bad === 'plan_id' || bad === 'round') a[bad] = true;
    else if (bad === 'copied-trace') {
      const twin = observations.find(
        (o) => o.round !== a.round && o.app === a.app && o.load === a.load && o.corpus === a.corpus,
      )!;
      (twin.metrics as Record<string, unknown>)[HOTKEY] = [
        ...((a.metrics as Record<string, unknown>)[HOTKEY] as number[]),
      ];
    } else if (bad === 'impossible-window') a.ended_ns = (a.started_ns as number) + 1;
    else if (bad === 'overlap') other.started_ns = a.started_ns;
    else if (bad === 'searchable') (a.metrics as Record<string, unknown>).searchable_p95_us = 1;
    else if (bad === 'oversample') (a.metrics as Record<string, unknown>)[HOTKEY] = Array(257).fill(1);
    else {
      const valMap: Record<string, unknown> = { nan: Number.NaN, bool: true, zero: 0, huge: 2 ** 70 };
      ((a.metrics as Record<string, unknown>)[HOTKEY] as unknown[])[0] = valMap[bad];
    }
    expect(() => report(observations)).toThrow();
  });

  it('CLI empty report and malformed JSONL', () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-resource-bench-'));
    try {
      const jsonl = path.join(tmpDir, 'synthetic.jsonl');
      fs.writeFileSync(jsonl, '', 'utf8');
      const ok = spawnSync(process.execPath, [SCRIPT, 'report', '--host', 'cli-test', '--seed', '1', jsonl], {
        encoding: 'utf8',
      });
      expect(ok.status).toBe(0);
      const parsed = JSON.parse(ok.stdout) as ReturnType<typeof buildReport>;
      expect(new Set(Object.values(statuses(parsed)))).toEqual(new Set(['inconclusive']));
      expect(parsed.missing_slots).toHaveLength(360);

      fs.writeFileSync(jsonl, '{invalid}\n', 'utf8');
      const invalid = spawnSync(process.execPath, [SCRIPT, 'report', '--host', 'cli-test', '--seed', '1', jsonl], {
        encoding: 'utf8',
      });
      expect(invalid.status).not.toBe(0);
      expect(invalid.stdout).toBe('');

      expect(() => parseObservations(Buffer.from('{"round":1,"round":2}\n', 'utf8'))).toThrow(/duplicate JSON field/);
      expect(() => parseObservations(Buffer.alloc(16385, 0x20))).toThrow(/16384/);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
