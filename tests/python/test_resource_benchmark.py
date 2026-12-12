"""Offline protocol tests: observations below are invented, never app timings."""
import importlib.util
import io
import json
from pathlib import Path
import struct
import subprocess
import sys
import zlib

import pytest

SCRIPT = Path(__file__).resolve().parents[2] / 'tools/resource_benchmark.py'
spec = importlib.util.spec_from_file_location('resource_benchmark', SCRIPT)
b = importlib.util.module_from_spec(spec)
spec.loader.exec_module(b)
pytestmark = pytest.mark.dfx_diagnostics


def decoded(mime, payload):
    if mime != 'image/png':
        payload.decode('utf-8')
        return mime, None, payload
    assert payload[:8] == b'\x89PNG\r\n\x1a\n'
    i, chunks = 8, {}
    while i < len(payload):
        n, kind = struct.unpack_from('>I4s', payload, i)
        chunks[kind] = data = payload[i + 8:i + 8 + n]
        assert struct.unpack_from('>I', payload, i + 8 + n)[0] == zlib.crc32(kind + data)
        i += n + 12
    assert i == len(payload) and chunks[b'IEND'] == b''
    w, h, *fmt = struct.unpack('>IIBBBBB', chunks[b'IHDR'])
    assert fmt == [8, 2, 0, 0, 0]
    rows = zlib.decompress(chunks[b'IDAT'])
    stride = 3 * w + 1
    assert len(rows) == h * stride and not any(rows[::stride])
    return mime, (w, h), b''.join(rows[i + 1:i + stride] for i in range(0, len(rows), stride))


@pytest.mark.parametrize('corpus,kinds', [('text', {'text/plain', 'text/html'}), ('image', {'image/png'}),
                                          ('mixed', {'text/plain', 'text/html', 'image/png'})])
def test_fixture_cardinality_and_observed_fidelity(corpus, kinds):
    events = [decoded(*b.fixture_event(corpus, i)) for i in range(250)]
    assert {e[0] for e in events} == kinds
    if 'image/png' in kinds:
        assert {shape for mime, shape, _ in events if mime == 'image/png'} == {(96, 64), (1280, 720)}
    assert len(set(events)) == 200
    assert events[4::5] == events[::5]
    assert [e for i, e in enumerate(events) if i % 5 != 4] == [
        decoded(*b.fixture_item(corpus, i)) for i in range(200)]
    assert b.fidelity_hash(events) == b._expected(corpus, 200)
    assert b.fidelity_hash(reversed(events)) != b._expected(corpus, 200)
    assert b.fixture_event(corpus, 12499) == b.fixture_event(corpus, 12495)
    assert b.fixture_event(corpus, 12498) != b.fixture_event(corpus, 0)
    with pytest.raises(ValueError):
        b.fixture_event(corpus, 12500)


def test_hash_checks_original_pixels_dimensions_and_rich_format():
    mime, (w, h), pixels = decoded(*b.fixture_event('image', 0))
    original = b.fidelity_hash([(mime, (w, h), pixels)])
    assert b.fidelity_hash([(mime, (h, w), pixels)]) != original
    assert b.fidelity_hash([(mime, (w, h), pixels[:-1] + bytes([pixels[-1] ^ 1]))]) != original
    rich, _, html = decoded(*b.fixture_event('text', 1))
    assert b'<strong>' in html
    assert b.fidelity_hash([(rich, None, html)]) != b.fidelity_hash([('text/plain', None, html)])


@pytest.fixture(scope='module')
def plan():
    return b.plan('lab-test-session', 42)


def test_frozen_schedule(plan):
    assert plan == b.plan('lab-test-session', 42)
    assert plan['plan_id'] != b.plan('other-session', 42)['plan_id']
    assert plan['slots'] != b.plan('lab-test-session', 43)['slots']
    assert plan['loads'] == {'warm-default-200': 200, 'warm-aligned-200': 200, 'deep-aligned-10000': 10000}
    slots = plan['slots']
    assert len(slots) == len({tuple(s.items()) for s in slots}) == 10 * 4 * 3 * 3
    assert {s['app'] for s in slots} == {'Nami', 'EcoPaste', 'Maccy', 'CopyQ'}
    assert {s['round'] for s in slots} == set(range(1, 11))
    assert plan['fixtures']['warm-default-200']['mixed'] != plan['fixtures']['deep-aligned-10000']['mixed']


def row(plan, slot, run):
    r, load, c = slot['round'], slot['load'], slot['corpus']
    base = r + (100 if slot['app'] == 'Nami' else 200)
    start = (run+1)*10**10
    metrics = {k: base for k in b.RESOURCE_METRICS}
    metrics[b.HOTKEY] = [base + i for i in reversed(range(30))]
    metrics['steady_disk_repeat'] = dict(first_ns=start+2*10**9, repeat_ns=start+8*10**9,
                                         logical_bytes=base, allocated_bytes=base)
    if load.startswith('deep'):
        metrics['forward_10000_sample'] = dict(arrived_ns=start+10**7, sample_ns=start+10**8,
                                                reverse_started_ns=start+10**9,
                                                group_footprint_bytes=2*base)
        metrics['scroll_us'] = dict.fromkeys(b.CHECKPOINTS, base)
    return dict(**slot, host=plan['host'], plan_id=plan['plan_id'], run_id=str(run),
                block_id=f'block-{r}', started_ns=start, ended_ns=start+10**10,
                history_items=plan['loads'][load], helpers_attributed=True,
                resources_sufficient=True, fidelity=plan['fixtures'][load][c], metrics=metrics)


@pytest.fixture
def observations(plan):
    return [row(plan, s, i) for i, s in enumerate(plan['slots'])]


def report(rows):
    return b.report('lab-test-session', 42, rows)


def test_pairs_by_round_and_uses_raw_nearest_rank_p95(observations):
    result = report(reversed(observations))
    assert all(c['status'] == 'lead' for c in result['conclusions'].values())
    assert not result['missing_slots'] and not result['excluded']
    c = next(c for c in result['comparisons'] if c['metric'] == 'hotkey_p95_us')
    assert c['rounds'] == list(range(1, 11))
    assert c['pairs'] == [(128+r, 228+r) for r in range(1, 11)]
    assert c['difference_ci'] == [100, 100]
    assert c['gain_ci_percent'] == pytest.approx([10000/237, 10000/230])
    assert c['median_gain_percent'] == pytest.approx((10000/233 + 10000/234) / 2)


def test_exact_two_sided_order_bounds_and_insufficient_rounds():
    stats = b._paired([(10, 10+i) for i in range(1, 11)])
    assert stats['ci_order'] == 2 and stats['ci_coverage'] == 1002/1024
    assert stats['difference_ci'] == [2, 9]
    assert stats['gain_ci_percent'] == pytest.approx([200/12, 900/19])
    assert b._paired([(1, 2)]*5)['difference_ci'] is None
    six = b._paired([(1, 2)]*6)
    assert six['ci_coverage'] == 62/64 and not six['passes']


def test_zero_lower_bound_practical_margin_and_baseline_noise_are_vetoes():
    tied = b._paired([(100, 100)]*2 + [(80, 100)]*8)
    assert tied['median_gain_percent'] == 20 and tied['difference_ci'][0] == 0 and not tied['passes']
    assert not b._paired([(95, 100)]*10)['passes']  # exactly the minimum practical gain
    noisy = b._paired([(90, 100), (180, 200)]*5)
    assert noisy['gain_ci_percent'] == [10, 10] and noisy['difference_ci'][0] > 0
    assert noisy['noise_percent']['opponent'] == pytest.approx(100/3)
    assert not noisy['passes']


def statuses(result):
    return {k: c['status'] for k, c in result['conclusions'].items()}


def capacity_na(o):
    o['na'] = 'Configured history maximum verified in lab: 5000 items'
    o['max_history_items'] = 5000
    for key in ('metrics', 'run_id', 'block_id', 'started_ns', 'ended_ns', 'history_items', 'fidelity',
                'resources_sufficient', 'helpers_attributed'):
        del o[key]


def test_capacity_na_scoped_with_required_opponents(observations):
    for o in observations:
        if o['load'].startswith('deep') and o['app'] == 'Maccy':
            capacity_na(o)
    result = report(observations)
    assert set(statuses(result).values()) == {'lead'}
    disk = result['conclusions']['mixed_steady_disk']
    assert set(disk['required_opponents']) == {'CopyQ', 'EcoPaste'}
    assert disk['capacity_na'] == [dict(corpus='mixed', app='Maccy', max_history_items=5000,
                                       reason='Configured history maximum verified in lab: 5000 items')]
    assert not result['conclusions']['warm_hotkey_p95']['capacity_na']
    assert all(not c['passes'] for c in result['comparisons'] if c['competitor'] == 'Maccy'
               and c['load'].startswith('deep'))


@pytest.mark.parametrize('case', ['missing', 'one-na', 'one-missing', 'changed-reason', 'changed-cap', 'required-na'])
def test_missing_or_inconsistent_is_not_an_exemption(observations, case):
    app = 'CopyQ' if case == 'required-na' else 'Maccy'
    slots = [o for o in observations if o['load'].startswith('deep') and o['app'] == app and o['corpus'] == 'mixed']
    for o in slots:
        if case == 'missing' or (case == 'one-missing' and o['round'] == 10):
            observations.remove(o)
        elif case != 'one-na' or o['round'] == 1:
            capacity_na(o)
    if case == 'changed-reason':
        slots[-1]['na'] = 'different explanation'
    if case == 'changed-cap':
        slots[-1]['max_history_items'] = 4999
    result = report(observations)
    assert statuses(result) == dict(warm_hotkey_p95='lead', deep_forward_footprint='inconclusive',
                                    mixed_steady_disk='inconclusive')
    assert not result['conclusions']['mixed_steady_disk']['capacity_na']


@pytest.mark.parametrize('bad', ['blank', 'sufficient-cap', 'measured'])
def test_na_needs_an_explicit_reason_and_capacity(observations, bad):
    o = next(o for o in observations if o['load'].startswith('deep'))
    capacity_na(o)
    if bad == 'blank':
        o['na'] = '  '
    elif bad == 'measured':
        o['history_items'] = 10000
    else:
        o['max_history_items'] = 10000
    with pytest.raises(ValueError, match='capacity N/A'):
        report(observations)


@pytest.mark.parametrize('problem', ['29-samples', 'helpers_attributed', 'resources_sufficient', 'fidelity',
                                     'history_items', 'reverse_top', 'missing-opponent', 'missing-round'])
def test_unqualified_evidence_is_not_ranked(observations, problem):
    target = next(o for o in observations if o['load'].startswith('deep') and o['app'] == 'CopyQ'
                  and o['corpus'] == 'mixed')
    if problem == 'missing-round':
        observations = [o for o in observations if o['round'] != 7]
    elif problem == 'missing-opponent':
        observations = [o for o in observations if o['app'] != 'EcoPaste']
    elif problem == '29-samples':
        target['metrics'][b.HOTKEY].pop()
    elif problem in ('resources_sufficient', 'helpers_attributed'):
        target[problem] = False
    elif problem == 'history_items':
        target[problem] = 200
    elif problem == 'fidelity':
        target[problem] = '0' * 64
    else:
        del target['metrics']['scroll_us'][problem]
    result = report(observations)
    assert result['excluded'] or result['missing_slots']
    assert statuses(result)['mixed_steady_disk'] == statuses(result)['deep_forward_footprint'] == 'inconclusive'
    assert statuses(result)['warm_hotkey_p95'] == ('inconclusive' if problem.startswith('missing') else 'lead')


@pytest.mark.parametrize('bad', ['absent', 'before-arrival', 'after-reversal', 'slower'])
def test_forward_checkpoint_not_replaced_by_end_of_reverse(observations, bad):
    for o in observations:
        if o['app'] != 'Nami' or not o['load'].startswith('deep'):
            continue
        m = o['metrics']
        if bad == 'absent':
            del m['forward_10000_sample']
        elif bad == 'before-arrival':
            m['forward_10000_sample']['sample_ns'] = o['started_ns']
        elif bad == 'after-reversal':
            m['forward_10000_sample']['sample_ns'] = o['ended_ns']
        else:
            m['forward_10000_sample']['group_footprint_bytes'] *= 3
    assert statuses(report(observations)) == dict(warm_hotkey_p95='lead', mixed_steady_disk='lead',
        deep_forward_footprint='not_demonstrated' if bad == 'slower' else 'inconclusive')


@pytest.mark.parametrize('bad', ['logical_bytes', 'allocated_bytes', 'too-soon', 'missing', 'no-allocated'])
def test_disk_requires_both_stable_totals(observations, bad):
    target = next(o for o in observations if o['load'].startswith('deep') and o['corpus'] == 'mixed')
    m = target['metrics']
    if bad == 'missing':
        del m['steady_disk_repeat']
    elif bad == 'no-allocated':
        del m['allocated_bytes']
    elif bad == 'too-soon':
        m['steady_disk_repeat']['repeat_ns'] = m['steady_disk_repeat']['first_ns'] + b.STEADY_NS - 1
    else:
        m['steady_disk_repeat'][bad] += 1
    assert statuses(report(observations)) == dict(warm_hotkey_p95='lead', deep_forward_footprint='lead',
                                                mixed_steady_disk='inconclusive')


def test_stable_but_larger_allocation_is_not_a_disk_lead(observations):
    for o in observations:
        if o['app'] == 'Nami' and o['load'].startswith('deep') and o['corpus'] == 'mixed':
            o['metrics']['allocated_bytes'] *= 3
            o['metrics']['steady_disk_repeat']['allocated_bytes'] = o['metrics']['allocated_bytes']
    assert statuses(report(observations)) == dict(warm_hotkey_p95='lead', deep_forward_footprint='lead',
                                                 mixed_steady_disk='not_demonstrated')


def test_diagnostics_do_not_vote_on_unrelated_claims(observations):
    diagnostics = [o for o in observations if o['load'] == 'warm-default-200']
    result = report(o for o in observations if o not in diagnostics)
    assert len(result['missing_slots']) == len(diagnostics)
    assert set(statuses(result).values()) == {'lead'}
    assert any(c['n'] == 0 for c in result['comparisons'] if c['load'] == 'warm-default-200')


@pytest.mark.parametrize('bad', ['slot', 'run', 'block', 'split-block', 'host', 'plan_id', 'round',
                                 'copied-trace', 'overlap', 'impossible-window', 'searchable', 'nan', 'bool', 'zero', 'huge', 'oversample'])
def test_reject_mixed_fabricated_or_malformed_rows(observations, bad):
    a = observations[0]
    other = next(o for o in observations if o['round'] != a['round'])
    if bad == 'slot':
        observations.append(a)
    elif bad == 'run':
        other['run_id'] = a['run_id']
    elif bad == 'block':
        other['block_id'] = a['block_id']
    elif bad == 'split-block':
        a['block_id'] = 'different'
    elif bad in ('host', 'plan_id', 'round'):
        a[bad] = True
    elif bad == 'copied-trace':
        copy = next(o for o in observations if o['round'] != a['round'] and
                    all(o[k] == a[k] for k in ('app', 'load', 'corpus')))
        copy['metrics'][b.HOTKEY] = list(a['metrics'][b.HOTKEY])
    elif bad == 'impossible-window':
        a['ended_ns'] = a['started_ns'] + 1
    elif bad == 'overlap':
        other['started_ns'] = a['started_ns']
    elif bad == 'searchable':
        a['metrics']['searchable_p95_us'] = 1
    elif bad == 'oversample':
        a['metrics'][b.HOTKEY] = [1] * 257
    else:
        a['metrics'][b.HOTKEY][0] = {'nan': float('nan'), 'bool': True, 'zero': 0, 'huge': 2**70}[bad]
    with pytest.raises(ValueError):
        report(observations)


def test_cli_empty_report_and_malformed_jsonl(tmp_path):
    path = tmp_path / 'synthetic.jsonl'
    path.touch()
    cmd = [sys.executable, str(SCRIPT), 'report', '--host', 'cli-test', '--seed', '1', str(path)]
    result = json.loads(subprocess.check_output(cmd))
    assert set(statuses(result).values()) == {'inconclusive'} and len(result['missing_slots']) == 360
    path.write_text('{invalid}\n', encoding='utf-8')
    invalid = subprocess.run(cmd, capture_output=True)
    assert invalid.returncode and not invalid.stdout
    for data in (b'{"round":1,"round":2}\n', b' ' * 16385):
        with pytest.raises(ValueError):
            list(b._observations(io.BytesIO(data)))
