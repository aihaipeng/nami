// Injected only into the isolated test WebView, after the real first page has rendered.
const list = document.querySelector('.clipboard-panel .history-list');
const items = list.querySelector('.history-items');
const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
const rows = () => [...items.querySelectorAll(':scope > .history-row')];
const mounted = id => items.querySelector(`[data-record-id="scroll-${id}"]`);
const fail = message => { throw new Error(message); };
const checkpoints = [];
let requests = 0, pending = 0, peak = 0, pages = 0, maxDom = 0, matched = 0, fault = '';
const pageSize = Number(items.dataset.loadedCount);
const bounded = mode === 'bounded'; // mode and fixtureRows are supplied by the isolated host.
const directions = { older: 0, newer: 0 };
let maxModels = pageSize, replyViewport;
const observeModels = count => {
  maxModels = Math.max(maxModels, Number(count));
  if (bounded && maxModels > 250) fault = `ordinary resident cap exceeded: ${maxModels}`;
};
const observer = new MutationObserver(changes => {
  for (const change of changes) observeModels(change.oldValue);
  observeModels(items.dataset.loadedCount);
});
observer.observe(items, { attributes: true, attributeFilter: ['data-loaded-count'], attributeOldValue: true });
const continuationUrl = window.__TAURI_INTERNALS__.convertFileSrc('clipboard_query', 'ipc');
const fetch = window.fetch.bind(window);
window.fetch = async (input, init) => {
  if (String(input) !== continuationUrl) return fetch(input, init);
  requests++;
  peak = Math.max(peak, ++pending);
  // Observe the actual reply through body consumption; don't issue another query or clone its records.
  try {
    const request = JSON.parse(init.body);
    const direction = request.direction ?? 'older';
    const response = await fetch(input, init);
    const json = response.json.bind(response);
    response.json = async () => {
      try {
        const data = await json();
        const { records, firstOrdinaryCursor: first, lastOrdinaryCursor: last } = data.page;
        // This isolated DB inserts scroll-(N-1)..scroll-0 with identical dates, sequence 1..N.
        // Validate against the *input boundary*, not the number of responses observed so far.
        const at = fixtureRows - request.cursor?.sequence;
        const start = bounded ? at + (direction === 'newer' ? -pageSize : 1) : (pages + 1) * pageSize;
        const count = direction === 'newer' ? Math.min(at, pageSize) : Math.min(fixtureRows - start, pageSize);
        const begin = Math.max(0, start);
        if (!Object.hasOwn(directions, direction) || !Number.isInteger(at) || !request.cursor ||
            records.length !== count || records.some((r, i) => r.id !== `scroll-${begin + i}`)) {
          fault = `invalid ${direction} page at sequence ${request.cursor?.sequence}`;
        } else if (bounded && records.length && (first?.sequence !== fixtureRows - begin || last?.sequence !== fixtureRows - begin - count + 1)) {
          fault = 'bounded response missing or incorrect ordinary boundary cursors';
        } else if (!bounded && (direction !== 'older' || first || last)) {
          fault = 'legacy mode received the bounded protocol';
        }
        replyViewport = {anchor: anchor(), top: list.scrollTop, models: items.dataset.loadedCount};
        directions[direction]++;
        pages++;
        return data;
      } finally { pending--; }
    };
    return response;
  } catch (error) { pending--; throw error; }
};
const anchor = () => {
  const top = list.getBoundingClientRect().top;
  const row = rows().find(r => r.getBoundingClientRect().bottom > top && !r.hidden);
  return row && { id: row.dataset.recordId, offset: row.getBoundingClientRect().top - top };
};
const wait = async (condition, label) => {
  for (let i = 0; i < 120; i++) {
    await frame();
    if (fault || peak > 1) fail(fault || `overlapping queries: ${peak}`);
    if (condition()) return;
  }
  fail(`${label}: models=${items.dataset.loadedCount}, top=${list.scrollTop}, pages=${pages}, requests=${requests}, pending=${pending}, anchor=${JSON.stringify(anchor())}`);
};
// The fixture uses uniform single-line rows. Measure the stride rather than assuming CSS pixels.
const indexOf = point => Number(point.id.slice('scroll-'.length));
let stride;
const logicalTop = point => indexOf(point) * stride - point.offset;
async function returnBounded(point) {
  for (let attempt = 0; attempt <= fixtureRows / pageSize; attempt++) {
    const before = anchor();
    const target = logicalTop(point);
    if (before.id === point.id && Math.abs(before.offset - point.offset) <= 1 && !pending) return;
    const oldTop = list.scrollTop;
    list.scrollTop += target - logicalTop(before);
    const landed = logicalTop(before) + list.scrollTop - oldTop;
    const needsPrepend = landed > target + 1;
    const previous = directions.newer;
    list.dispatchEvent(new Event('scroll'));
    await wait(() => {
      const a = anchor();
      // A prepend should move the local scrollbar, not the visible record.
      return !pending && a && Math.abs(logicalTop(a) - landed) <= 1 &&
        (!needsPrepend || (directions.newer > previous && list.scrollTop > 0));
    }, `bounded return ${point.id}`);
  }
  fail(`unreachable return anchor ${point.id}`);
}
const metrics = () => ({ mode, maxOrdinaryModels: maxModels, olderRequests: directions.older, newerRequests: directions.newer, ordinaryModels: Number(items.dataset.loadedCount), ordinaryDom: rows().length,
  maxSampledDom: maxDom, anchor: anchor(), scrollTop: list.scrollTop, firstPageRows: pageSize,
  continuationRequests: requests, completedPagesAfterFirst: pages, maxContinuationInFlight: peak,
  savedReturnAnchors: checkpoints.length - 1, matchedReturnAnchors: matched });
window.deepScroll = { run: async (phase, total) => {
  window.deepScroll.result = { ready: false };
  try {
    if (phase === 'head') {
      if (pageSize !== 50 || anchor()?.id !== 'scroll-0' || list.clientHeight <= 0) fail('invalid first viewport');
      stride = mounted(1).getBoundingClientRect().top - mounted(0).getBoundingClientRect().top;
      if (!(stride > 0)) fail('unmeasurable row stride');
      checkpoints.push({ top: list.scrollTop, ...anchor() });
    } else if (phase === 'tail') {
      let reachedTail = false;
      for (let step = 1; step <= total / pageSize + 1; step++) {
        const previousOlder = directions.older;
        const before = anchor();
        const oldTop = list.scrollTop;
        list.scrollTop = list.scrollHeight;
        const landed = logicalTop(before) + list.scrollTop - oldTop;
        // Exercise the pending gate, not a serialized loop that bypasses the real near-end handler.
        for (let i = 0; i < 3; i++) list.dispatchEvent(new Event('scroll'));
        await wait(() => {
          const last = mounted(total - 1)?.getBoundingClientRect();
          reachedTail = last && last.bottom <= list.getBoundingClientRect().bottom + 1 && last.bottom > list.getBoundingClientRect().top;
          const committed = directions.older > previousOlder && list.scrollHeight - list.scrollTop - list.clientHeight > 180;
          return !pending && (reachedTail || committed);
        }, `forward step ${step}`);
        const a = anchor();
        if (!a || (bounded && Math.abs(logicalTop(a) - landed) > 1)) fail(`forward anchor drift at step ${step}: ${JSON.stringify({before, oldTop, stride, landed, replyViewport, after: a, actual: a && logicalTop(a), top: list.scrollTop, models: items.dataset.loadedCount})}`);
        checkpoints.push({ top: list.scrollTop, ...a });
        maxDom = Math.max(maxDom, rows().length);
        if (reachedTail) break;
      }
      if (!reachedTail || (!bounded && pages !== total / pageSize - 1) || pending || requests !== pages || peak !== 1) fail('incomplete continuation trace');
    } else {
      for (const point of checkpoints.slice(0, -1).reverse()) {
        if (bounded) await returnBounded(point);
        else list.scrollTop = point.top;
        await wait(() => { const a = anchor(); return a?.id === point.id && Math.abs(a.offset - point.offset) <= 1; }, `return ${point.id}`);
        matched++;
        maxDom = Math.max(maxDom, rows().length);
      }
      if (list.scrollTop !== 0 || anchor()?.id !== 'scroll-0') fail('did not return to first row');
      if (bounded && !(directions.older && directions.newer)) fail('missing bidirectional IPC evidence');
    }
    maxDom = Math.max(maxDom, rows().length);
    window.deepScroll.result = { ready: true, metrics: metrics() };
  } catch (error) { window.deepScroll.result = { ready: true, error: String(error) }; }
  finally { if (phase === 'returned' || window.deepScroll.result.error) { observer.disconnect(); window.fetch = fetch; } }
} };
return true;
