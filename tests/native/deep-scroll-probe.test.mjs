// Deterministic driver tests, not native measurements. Every prepend rebases local scrollTop.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const inject = new Function('window', 'document', 'MutationObserver', 'requestAnimationFrame', 'mode', 'fixtureRows',
  readFileSync(new URL('./deep-scroll.js', import.meta.url), 'utf8'));
async function exercise(mode, { wire = mode, limit = 250, drift = 0 } = {}) {
  const total = 1000, stride = 34, viewport = 510;
  let first = 0, end = 50, top = 0, busy = false, observe;
  const row = id => ({ dataset: {recordId: `scroll-${id}`}, getBoundingClientRect: () => {
    const y = (id - first) * stride - top;
    return { top: y, bottom: y + stride };
  }});
  const rows = () => Array.from({length: 18}, (_,i) => first + Math.floor(top / stride) + i).filter(id => id < end).map(row);
  const items = { dataset: {loadedCount: '50'}, querySelectorAll: rows,
    querySelector: selector => rows().find(r => selector.includes(`"${r.dataset.recordId}"`)) };
  const cursor = id => ({ sequence: total - id });
  const window = { __TAURI_INTERNALS__: {convertFileSrc: () => 'query'}, fetch: async (_, init) => {
    const {cursor: at, direction} = JSON.parse(init.body);
    const start = total - at.sequence + (direction === 'newer' ? -50 : 1);
    return {json: async () => ({page: {records: Array.from({length: 50}, (_,i) => ({id: `scroll-${start+i}`})),
      ...(wire === 'bounded' && {firstOrdinaryCursor: cursor(start), lastOrdinaryCursor: cursor(start+49)})}})};
  }};
  const list = { querySelector: () => items, get scrollTop() { return top; },
    set scrollTop(y) { top = Math.max(0, Math.min(y, this.scrollHeight - viewport)); },
    get scrollHeight() { return (end-first)*stride; }, clientHeight: viewport,
    getBoundingClientRect: () => ({top: 0, bottom: viewport}), async dispatchEvent() {
      const newer = first > 0 && top < 180;
      if (busy || (!newer && (end === total || this.scrollHeight - top - viewport >= 180))) return;
      busy = true;
      const body = JSON.stringify({cursor: cursor(newer ? first : end-1), ...(newer && {direction: 'newer'})});
      await (await window.fetch('query', {body})).json();
      const old = first, oldValue = items.dataset.loadedCount;
      if (newer) { first -= 50; end = Math.min(end, first + limit); }
      else { end += 50; if (wire === 'bounded') first = Math.max(0, end-limit); }
      top += (old-first)*stride + (newer ? drift : 0);
      items.dataset.loadedCount = String(end-first); observe([{oldValue}]); busy = false;
    } };
  class Observer { constructor(callback) { observe = callback; } observe() {} disconnect() {} }
  inject(window, {querySelector: () => list}, Observer, setImmediate, mode, total);
  for (const phase of ['head','tail','returned']) {
    await window.deepScroll.run(phase,total);
    if (window.deepScroll.result.error) throw new Error(window.deepScroll.result.error);
  }
  return window.deepScroll.result.metrics;
}

test('legacy keeps the forward-only trace; bounded revisits evicted anchors using newer IPC', async () => {
  const legacy = await exercise('legacy');
  assert.equal(legacy.newerRequests, 0);
  const bounded = await exercise('bounded');
  assert.ok(bounded.newerRequests > 0);
  assert.equal(bounded.maxOrdinaryModels, 250);
  assert.equal(bounded.matchedReturnAnchors, 20);
});
test('wrong protocol, excess residency and prepend anchor drift are failures', async () => {
  await assert.rejects(exercise('bounded', {wire:'legacy'}), /boundary cursors/);
  await assert.rejects(exercise('legacy', {wire:'bounded'}), /legacy mode/);
  await assert.rejects(exercise('bounded', {limit:300}), /resident cap exceeded/);
  await assert.rejects(exercise('bounded', {drift:5}), /bounded return/);
});
