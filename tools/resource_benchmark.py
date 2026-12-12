"""Offline same-Mac P0 baseline. No clipboard, app launcher, sampler or timing simulation.

    python tools/resource_benchmark.py plan --host lab-session-A --seed 42 > plan.json
    python tools/resource_benchmark.py report --host lab-session-A --seed 42 observations.jsonl

Freeze the plan before measuring. The host label identifies one session, machine,
OS, power mode and set of app builds. Record these and settings in the lab log.
Use fixture_event(corpus, index) for MIME/payload in injection order. Every 5th
injection replays the first of the preceding four; 250/12500 events give exactly
200/10000 unique records. fixture_item(corpus, index) generates unique items.
Text includes plain and styled HTML; mixed adds PNG (small textures and
1280x720 synthetic panels). No resizing for comparison.
For observed content use fidelity_hash() on ordered (MIME, shape, bytes) events:
exact UTF-8 for text/HTML (shape=None), original decoded RGB8 and (w,h) for PNG.
Never supply the source digest in lieu of reading back synthetic test content.

One JSON object per slot in a JSONL file, in any order. Copy the slot identifiers
and add plan_id, actual host, block_id (one independent block per round) and
run_id (unique acquisition), started_ns and ended_ns (same boot monotonic clock).
For a capacity-limited load send only slot/plan/host identifiers, na (specific reason)
and max_history_items (verified capacity). Repeat both unchanged in all rounds.
Otherwise add history_items, fidelity (observed digest), resources_sufficient
and helpers_attributed (booleans), plus metrics with these fields:

  hotkey_to_actionable_us: 30..256 raw durations, resident app, hidden window,
    physical hotkey to first frame accepting selection, not visible/searchable.
  group_footprint_bytes: attributable app+helper physical footprint, PIDs deduped.
  logical_bytes, allocated_bytes: history DB, WAL, assets and cache together.
  steady_disk_repeat: {first_ns, repeat_ns, logical_bytes, allocated_bytes}.
    Take two complete inventories of quiescent roots at least 5 s apart; both
    totals must match the first logical_bytes/allocated_bytes above.
  forward_10000_sample: deep only, {arrived_ns, sample_ns, reverse_started_ns,
    group_footprint_bytes}; measure at the usable 10000th record BEFORE reversing.
  scroll_us: deep only, durations to a usable frame at each listed checkpoint
    during one forward and reverse traversal; warm runs omit this field.

Reset to the prescribed synthetic history for each run, fix viewport/input and
sampling conditions. group_footprint_bytes at the end is diagnostic, never the
forward checkpoint. Report three scoped conclusions, not an overall first place.
For each paired series use the tightest symmetric two-sided order-statistic
interval with >=95% median coverage (independent rounds). Require a positive
lower difference bound and lower percent-gain bound strictly above both 5% and
the observed noise floor: 100*MAD/median across rounds of each app separately,
taking the larger. This is a repeatability estimate, not an A/A calibration.
Metadata guards against accidental reuse, not fabricated labels or measurements.
"""
import argparse
from functools import lru_cache
from hashlib import sha256, shake_256
import json
from math import comb
from statistics import median
import struct
import sys
import zlib


APPS = ('Nami', 'EcoPaste', 'Maccy', 'CopyQ')
CORPORA = ('text', 'image', 'mixed')
# Do not pretend the history-200 policy can reach depth 10000.
LOADS = {'warm-default-200': 200, 'warm-aligned-200': 200, 'deep-aligned-10000': 10000}
CHECKPOINTS = ('forward_1000', 'forward_5000', 'forward_10000',
               'reverse_5000', 'reverse_1000', 'reverse_top')
RESOURCE_METRICS = ('group_footprint_bytes', 'logical_bytes', 'allocated_bytes')
HOTKEY = 'hotkey_to_actionable_us'
ROUNDS, MIN_SAMPLES, MAX_SAMPLES = 10, 30, 256
MIN_GAIN_PERCENT = 5
DEEP_BYTES = 'forward_10000_group_footprint_bytes'
STEADY_BYTES = ('steady_logical_bytes', 'steady_allocated_bytes')
STEADY_NS = 5_000_000_000
# Freeze eligibility before seeing results. Default-policy runs stay diagnostic.
DEEP_REQUIRED = ('EcoPaste', 'CopyQ')
HEADLINES = {
    'warm_hotkey_p95': ('warm-aligned-200', CORPORA, ('hotkey_p95_us',), APPS[1:]),
    'deep_forward_footprint': ('deep-aligned-10000', CORPORA, (DEEP_BYTES,), DEEP_REQUIRED),
    'mixed_steady_disk': ('deep-aligned-10000', ('mixed',), STEADY_BYTES, DEEP_REQUIRED),
}
MAX_EVENTS = 12500


def _source(corpus, n):
    if corpus not in CORPORA or type(n) is not int or not 0 <= n < 10000:
        raise ValueError('invalid corpus/item index')
    tag = f'nami-resource-v1:{n}:'.encode()
    if corpus == 'image' or (corpus == 'mixed' and n % 3 == 2):
        if n % 128 == 125:
            # A compressible screenshot-sized image, not a thumbnail proxy.
            shape = (1280, 720)
            stripe = shake_256(tag).digest(1280 * 3 * 8)
            pixels = n.to_bytes(4, 'big') + stripe[4:] + stripe * 89
        else:
            shape = (96, 64)
            pixels = n.to_bytes(4, 'big') + shake_256(tag).digest(96 * 64 * 3 - 4)
        return 'image/png', shape, pixels
    text = tag + '合成 🌊\n'.encode() + shake_256(tag).hexdigest(128).encode()
    if n % (3 if corpus == 'mixed' else 2) == 1:
        return 'text/html', None, b'<p><strong>' + text + b'</strong></p>'
    return 'text/plain', None, text


def _chunk(kind, data):
    chunk = kind + data
    return struct.pack('>I', len(data)) + chunk + struct.pack('>I', zlib.crc32(chunk))


def fixture_item(corpus, index):
    """Generate one unique indexed item, without materializing a corpus."""
    mime, shape, data = _source(corpus, index)
    if mime != 'image/png':
        return mime, data
    width, height = shape
    stride = width * 3
    rows = b''.join(b'\0' + data[i:i + stride] for i in range(0, len(data), stride))
    header = struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0)
    return mime, (b'\x89PNG\r\n\x1a\n' + _chunk(b'IHDR', header)
                  + _chunk(b'IDAT', zlib.compress(rows)) + _chunk(b'IEND', b''))


def _event_index(index):
    if type(index) is not int or not 0 <= index < MAX_EVENTS:
        raise ValueError('invalid event index')
    block, pos = divmod(index, 5)
    return block * 4 + pos % 4


def fixture_event(corpus, index):
    return fixture_item(corpus, _event_index(index))


def fidelity_hash(items):
    digest = sha256()
    for i, (mime, shape, data) in enumerate(items):
        if i >= MAX_EVENTS or mime not in ('text/plain', 'text/html', 'image/png'):
            raise ValueError('unsupported fidelity input')
        digest.update(mime.encode() + b'\0')
        if mime == 'image/png':
            width, height = shape
            if not (0 < width <= 65535 and 0 < height <= 65535 and len(data) == width * height * 3):
                raise ValueError('unexpected RGB8 image size')
            digest.update(struct.pack('>HH', width, height))
        elif shape is not None:
            raise ValueError('text has no dimensions')
        digest.update(struct.pack('>Q', len(data)))
        digest.update(data)
    return digest.hexdigest()


@lru_cache(maxsize=6)  # Only the six fixed corpus digests, never the payloads.
def _expected(corpus, count):
    return fidelity_hash(_source(corpus, _event_index(i)) for i in range(count * 5 // 4))


def _label(value):
    return isinstance(value, str) and 0 < len(value) <= 128 and bool(value.strip())


def plan(host, seed):
    if not _label(host) or type(seed) is not int or not 0 <= seed < 2**64:
        raise ValueError('expected a short host/session label and unsigned 64-bit seed')
    fixtures = {load: {c: _expected(c, count) for c in CORPORA} for load, count in LOADS.items()}
    slots = []
    for r in range(1, ROUNDS + 1):
        # Hash sorting freezes the seeded shuffle independently of Python's PRNG version.
        def order(key):
            return sha256(f'{seed}:{r}:{key}'.encode()).digest()
        for load, corpus in sorted(((l, c) for l in LOADS for c in CORPORA), key=order):
            for app in sorted(APPS, key=lambda a: order((load, corpus, a))):
                slots.append(dict(round=r, load=load, corpus=corpus, app=app))
    headlines = {name: dict(load=load, corpora=corpora, metrics=metrics, required_opponents=apps)
                 for name, (load, corpora, metrics, apps) in HEADLINES.items()}
    spec = dict(version=2, host=host, seed=seed, loads=LOADS.copy(), fixtures=fixtures,
                checkpoints=CHECKPOINTS, resource_metrics=RESOURCE_METRICS, raw_metric=HOTKEY,
                min_samples=MIN_SAMPLES, max_samples=MAX_SAMPLES, minimum_gain_percent=MIN_GAIN_PERCENT,
                median_confidence=0.95, noise='max relative MAD of each app across paired rounds',
                steady_interval_ns=STEADY_NS, headlines=headlines, slots=slots)
    spec['plan_id'] = sha256(json.dumps(spec, sort_keys=True, separators=(',', ':')).encode()).hexdigest()
    return spec


def _metric_names(load):
    return ('hotkey_p50_us', 'hotkey_p95_us', *RESOURCE_METRICS,
            *STEADY_BYTES, *((*CHECKPOINTS, DEEP_BYTES) if load.startswith('deep') else ()))


def _duration_or_bytes(v):
    return type(v) is int and 0 < v < 2**63


def _metrics(row, spec):
    load, corpus = row['load'], row['corpus']
    reasons = []
    if 'na' in row:
        cap = row.get('max_history_items')
        na_keys = {'round', 'load', 'corpus', 'app', 'plan_id', 'host', 'na', 'max_history_items'}
        if not _label(row['na']) or row.keys() != na_keys or type(cap) is not int or not 0 < cap < LOADS[load]:
            raise ValueError('capacity N/A requires a reason, insufficient capacity and no metrics')
        return {}, ['N/A: ' + row['na']]
    for k in ('resources_sufficient', 'helpers_attributed'):
        if row.get(k) is not True:
            reasons.append(k + ' not confirmed')
    if row.get('fidelity') != spec['fixtures'][load][corpus]:
        reasons.append('fidelity mismatch or absent')
    if type(row.get('history_items')) is not int or row['history_items'] != LOADS[load]:
        reasons.append('history depth mismatch or absent')
    data = row.get('metrics', {})
    deep = load.startswith('deep')
    allowed = {HOTKEY, *RESOURCE_METRICS, 'steady_disk_repeat'} | (
        {'scroll_us', 'forward_10000_sample'} if deep else set())
    if not isinstance(data, dict) or data.keys() - allowed:
        raise ValueError('unknown metric or wrong load')
    result = {k: data[k] for k in RESOURCE_METRICS if k in data}
    scroll = data.get('scroll_us', {})
    if not isinstance(scroll, dict) or scroll.keys() - set(CHECKPOINTS):
        raise ValueError('invalid scroll checkpoints')
    result.update(scroll)
    raw = data.get(HOTKEY, [])
    if (not isinstance(raw, list) or len(raw) > MAX_SAMPLES or
            not all(_duration_or_bytes(v) for v in (*raw, *result.values()))):
        raise ValueError('invalid raw samples, duration or byte count')
    if len(raw) >= MIN_SAMPLES:
        ordered = sorted(raw)
        for p in (50, 95):
            result[f'hotkey_p{p}_us'] = ordered[(len(raw) * p + 99) // 100 - 1]
    else:
        reasons.append('insufficient raw hotkey samples')
    if deep and scroll.keys() != set(CHECKPOINTS):
        reasons.append('incomplete traversal')
    if 'group_footprint_bytes' not in result:
        reasons.append('missing group footprint')
    if reasons:
        return {}, reasons

    start, end = row['started_ns'], row['ended_ns']
    if 'forward_10000_sample' in data:
        sample = data['forward_10000_sample']
        keys = ('arrived_ns', 'sample_ns', 'reverse_started_ns', 'group_footprint_bytes')
        if not isinstance(sample, dict) or not all(_duration_or_bytes(sample.get(k)) for k in keys):
            raise ValueError('invalid forward_10000_sample')
        if start <= sample['arrived_ns'] <= sample['sample_ns'] < sample['reverse_started_ns'] <= end:
            result[DEEP_BYTES] = sample['group_footprint_bytes']
    if 'steady_disk_repeat' in data:
        sample = data['steady_disk_repeat']
        keys = ('first_ns', 'repeat_ns', 'logical_bytes', 'allocated_bytes')
        if not isinstance(sample, dict) or not all(_duration_or_bytes(sample.get(k)) for k in keys):
            raise ValueError('invalid steady_disk_repeat')
        if (start <= sample['first_ns'] <= sample['repeat_ns'] - STEADY_NS and sample['repeat_ns'] <= end
                and all(sample[k] == result.get(k) for k in ('logical_bytes', 'allocated_bytes'))):
            result.update(steady_logical_bytes=sample['logical_bytes'],
                          steady_allocated_bytes=sample['allocated_bytes'])
    return result, []


def _paired(pairs):
    n = len(pairs)
    differences = sorted(other - nami for nami, other in pairs)
    gains = sorted(100 * (other - nami) / other for nami, other in pairs)
    # For 1-based order k the excluded binomial tails are 2*P(Bin(n,1/2)<k).
    tail, k, coverage = 0, 0, None
    for i in range(n // 2):
        tail += comb(n, i)
        if 40 * tail > 2**n:  # two tails together exceed 5%
            break
        k, coverage = i + 1, 1 - 2 * tail / 2**n
    diff_ci = [differences[k-1], differences[-k]] if k else None
    gain_ci = [gains[k-1], gains[-k]] if k else None

    def relative_mad(series):
        center = median(series)
        return 100 * median(abs(v - center) for v in series) / center

    noise = [relative_mad(series) for series in zip(*pairs)]
    floor = max([MIN_GAIN_PERCENT, *noise])
    return dict(n=n, median_difference=median(differences) if n else None, difference_ci=diff_ci,
                median_gain_percent=median(gains) if n else None, gain_ci_percent=gain_ci,
                ci_order=k or None, ci_coverage=coverage, noise_percent=dict(zip(('nami', 'opponent'), noise)),
                required_gain_percent=floor,
                passes=n == ROUNDS and diff_ci[0] > 0 and gain_ci[0] > floor)


def _conclusions(comparisons, na):
    conclusions = {}
    for name, (load, corpora, metrics, required) in HEADLINES.items():
        incomplete, not_leading, skipped = [], [], []
        for c in comparisons:
            if c['load'] != load or c['corpus'] not in corpora or c['metric'] not in metrics:
                continue
            app, corpus = c['competitor'], c['corpus']
            reasons = na.get((load, corpus, app), [])
            if app not in required and len(reasons) == ROUNDS and len(set(reasons)) == 1:
                if c['metric'] == metrics[0]:
                    reason, cap = reasons[0]
                    skipped.append(dict(corpus=corpus, app=app, reason=reason, max_history_items=cap))
                continue
            cell = dict(corpus=corpus, app=app, metric=c['metric'])
            if c['n'] != ROUNDS:
                incomplete.append(cell)
            elif not c['passes']:
                not_leading.append(cell)
        status = 'inconclusive' if incomplete else 'not_demonstrated' if not_leading else 'lead'
        conclusions[name] = dict(status=status, load=load, required_opponents=required, capacity_na=skipped,
                                 incomplete=incomplete, not_leading=not_leading)
    return conclusions


def report(host, seed, observations):
    spec = plan(host, seed)
    identifiers = ('load', 'corpus', 'app', 'round')
    expected = {tuple(s[k] for k in identifiers) for s in spec['slots']}
    seen, blocks, runs, excluded = {}, {}, set(), []
    windows, traces, na = {}, set(), {}
    for row in observations:
        if not isinstance(row, dict) or row.get('host') != host or row.get('plan_id') != spec['plan_id']:
            raise ValueError('host/plan mismatch')
        key = tuple(row.get(k) for k in identifiers)
        if (not all(isinstance(v, str) for v in key[:3]) or type(key[3]) is not int
                or key not in expected or key in seen):
            raise ValueError('unexpected or duplicate observation slot')
        if 'na' not in row:
            r, block, run = key[3], row.get('block_id'), row.get('run_id')
            if not _label(block) or not _label(run) or run in runs:
                raise ValueError('missing acquisition identifiers or reused run_id')
            if (r in blocks and blocks[r] != block) or (r not in blocks and block in blocks.values()):
                raise ValueError('inconsistent or reused independent block_id')
            blocks[r] = block
            runs.add(run)
            start, end = row.get('started_ns'), row.get('ended_ns')
            if not all(_duration_or_bytes(v) for v in (start, end)) or end <= start:
                raise ValueError('invalid acquisition window')
            windows[key] = (start, end)
        seen[key], reasons = _metrics(row, spec)
        if 'na' in row:
            na.setdefault(key[:3], []).append((row['na'], row['max_history_items']))
        if reasons:
            excluded.append(dict(slot=key, reasons=reasons))
        else:
            # Exact trace reuse cannot establish independent rounds, even with fresh labels.
            raw = row['metrics'][HOTKEY]
            if sum(raw) * 1000 > end - start:
                raise ValueError('raw hotkey durations exceed acquisition window')
            trace = (*key[:3], sha256(struct.pack(f'>{len(raw)}Q', *raw)).digest())
            if trace in traces:
                raise ValueError('reused raw hotkey trace across rounds')
            traces.add(trace)

    previous_end = 0
    for slot in spec['slots']:
        key = tuple(slot[k] for k in identifiers)
        if key in windows:
            start, end = windows[key]
            if start < previous_end:
                raise ValueError('acquisitions overlap or violate frozen order')
            previous_end = end

    comparisons = []
    for load in LOADS:
        for corpus in CORPORA:
            for app in APPS[1:]:
                for metric in _metric_names(load):
                    rounds, pairs = [], []
                    for r in range(1, ROUNDS + 1):
                        a = seen.get((load, corpus, APPS[0], r), {})
                        b = seen.get((load, corpus, app, r), {})
                        if metric in a and metric in b:
                            rounds.append(r)
                            pairs.append((a[metric], b[metric]))
                    comparisons.append(dict(load=load, corpus=corpus, competitor=app, metric=metric,
                                            rounds=rounds, pairs=pairs, **_paired(pairs)))
    return dict(plan_id=spec['plan_id'], missing_slots=sorted(expected - seen.keys()),
                excluded=sorted(excluded, key=lambda e: e['slot']), comparisons=comparisons,
                conclusions=_conclusions(comparisons, na))


def _unique_fields(fields):
    obj = dict(fields)
    if len(fields) != len(obj):
        raise ValueError('duplicate JSON field')
    return obj


def _observations(stream):
    while line := stream.readline(16385):
        if len(line) > 16384:
            raise ValueError('observation line exceeds 16384 bytes')
        yield json.loads(line, object_pairs_hook=_unique_fields)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for cmd in ('plan', 'report'):
        sub = commands.add_parser(cmd)
        sub.add_argument('--host', required=True)
        sub.add_argument('--seed', type=int, required=True)
        if cmd == 'report':
            sub.add_argument('observations', type=argparse.FileType('rb'))
    args = parser.parse_args()
    try:
        if args.command == 'plan':
            result = plan(args.host, args.seed)
        else:
            with args.observations as stream:
                result = report(args.host, args.seed, _observations(stream))
    except (ValueError, RecursionError) as exc:
        parser.error(str(exc))
    json.dump(result, sys.stdout, indent=2, allow_nan=False)
    print()


if __name__ == '__main__':
    main()
