// Deterministic driver tests, not native measurements. Every prepend rebases local scrollTop.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const deepScrollSource = readFileSync(
  new URL('../../src-tauri/src/ui_tests/deep_scroll.rs', import.meta.url),
  'utf8',
).replaceAll('\r\n', '\n');
const startMarker = 'const DEEP_SCROLL_PROBE_SCRIPT: &str = r##"\n';
const endMarker = '\n"##;';
const startIdx = deepScrollSource.indexOf(startMarker);
const endIdx = deepScrollSource.indexOf(endMarker, startIdx + startMarker.length);
if (startIdx === -1 || endIdx === -1) {
  throw new Error('Failed to extract DEEP_SCROLL_PROBE_SCRIPT from src-tauri/src/ui_tests/deep_scroll.rs');
}
const probeScript = deepScrollSource.slice(startIdx + startMarker.length, endIdx);

interface ProbeMetrics {
  newerRequests: number;
  maxOrdinaryModels: number;
  matchedReturnAnchors: number;
}

interface ProbeWindow {
  __TAURI_INTERNALS__: { convertFileSrc: () => string };
  fetch: (url: string, init: { body: string }) => Promise<{ json: () => Promise<unknown> }>;
  deepScroll?: {
    run: (phase: 'head' | 'tail' | 'returned', total: number) => Promise<void>;
    result: { ready: boolean; error?: string; metrics?: ProbeMetrics };
  };
}

type ProbeDriver = (
  win: ProbeWindow,
  doc: { querySelector: () => unknown },
  Observer: new (cb: (changes: Array<{ oldValue: string }>) => void) => { observe: () => void; disconnect: () => void },
  raf: (cb: () => void) => unknown,
  mode: 'legacy' | 'bounded',
  fixtureRows: number,
) => boolean;

const inject = new Function(
  'window',
  'document',
  'MutationObserver',
  'requestAnimationFrame',
  'mode',
  'fixtureRows',
  probeScript,
) as ProbeDriver;

async function exercise(
  mode: 'legacy' | 'bounded',
  { wire = mode, limit = 250, drift = 0 }: { wire?: 'legacy' | 'bounded'; limit?: number; drift?: number } = {},
): Promise<ProbeMetrics> {
  const total = 1000;
  const stride = 34;
  const viewport = 510;
  let first = 0;
  let end = 50;
  let top = 0;
  let busy = false;
  let observe: (changes: Array<{ oldValue: string }>) => void = () => {};

  const row = (id: number) => ({
    dataset: { recordId: `scroll-${id}` },
    getBoundingClientRect: () => {
      const y = (id - first) * stride - top;
      return { top: y, bottom: y + stride };
    },
  });
  const rows = () =>
    Array.from({ length: 18 }, (_, i) => first + Math.floor(top / stride) + i)
      .filter((id) => id < end)
      .map(row);
  const items = {
    dataset: { loadedCount: '50' },
    querySelectorAll: rows,
    querySelector: (selector: string) => rows().find((r) => selector.includes(`"${r.dataset.recordId}"`)),
  };
  const cursor = (id: number) => ({ sequence: total - id });
  const win: ProbeWindow = {
    __TAURI_INTERNALS__: { convertFileSrc: () => 'query' },
    fetch: async (_url, init) => {
      const { cursor: at, direction } = JSON.parse(init.body) as { cursor: { sequence: number }; direction?: string };
      const start = total - at.sequence + (direction === 'newer' ? -50 : 1);
      return {
        json: async () => ({
          page: {
            records: Array.from({ length: 50 }, (_, i) => ({ id: `scroll-${start + i}` })),
            ...(wire === 'bounded' && { firstOrdinaryCursor: cursor(start), lastOrdinaryCursor: cursor(start + 49) }),
          },
        }),
      };
    },
  };
  const list = {
    querySelector: () => items,
    get scrollTop() {
      return top;
    },
    set scrollTop(y: number) {
      top = Math.max(0, Math.min(y, this.scrollHeight - viewport));
    },
    get scrollHeight() {
      return (end - first) * stride;
    },
    clientHeight: viewport,
    getBoundingClientRect: () => ({ top: 0, bottom: viewport }),
    async dispatchEvent() {
      const newer = first > 0 && top < 180;
      if (busy || (!newer && (end === total || this.scrollHeight - top - viewport >= 180))) return;
      busy = true;
      const body = JSON.stringify({ cursor: cursor(newer ? first : end - 1), ...(newer && { direction: 'newer' }) });
      await (await win.fetch('query', { body })).json();
      const old = first;
      const oldValue = items.dataset.loadedCount;
      if (newer) {
        first -= 50;
        end = Math.min(end, first + limit);
      } else {
        end += 50;
        if (wire === 'bounded') first = Math.max(0, end - limit);
      }
      top += (old - first) * stride + (newer ? drift : 0);
      items.dataset.loadedCount = String(end - first);
      observe([{ oldValue }]);
      busy = false;
    },
  };
  class Observer {
    constructor(callback: (changes: Array<{ oldValue: string }>) => void) {
      observe = callback;
    }
    observe() {}
    disconnect() {}
  }
  inject(win, { querySelector: () => list }, Observer, setImmediate, mode, total);
  for (const phase of ['head', 'tail', 'returned'] as const) {
    await win.deepScroll!.run(phase, total);
    if (win.deepScroll!.result.error) throw new Error(win.deepScroll!.result.error);
  }
  return win.deepScroll!.result.metrics!;
}

describe('deep scroll probe driver', () => {
  it('legacy keeps the forward-only trace; bounded revisits evicted anchors using newer IPC', async () => {
    const legacy = await exercise('legacy');
    expect(legacy.newerRequests).toBe(0);
    const bounded = await exercise('bounded');
    expect(bounded.newerRequests).toBeGreaterThan(0);
    expect(bounded.maxOrdinaryModels).toBe(250);
    expect(bounded.matchedReturnAnchors).toBe(20);
  });

  it('wrong protocol, excess residency and prepend anchor drift are failures', async () => {
    await expect(exercise('bounded', { wire: 'legacy' })).rejects.toThrow(/boundary cursors/);
    await expect(exercise('legacy', { wire: 'bounded' })).rejects.toThrow(/legacy mode/);
    await expect(exercise('bounded', { limit: 300 })).rejects.toThrow(/resident cap exceeded/);
    await expect(exercise('bounded', { drift: 5 })).rejects.toThrow(/bounded return/);
  });
});
