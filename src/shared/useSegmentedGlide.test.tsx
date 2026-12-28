// @vitest-environment jsdom
import { useRef } from 'react';
import { act, cleanup, render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useMeasuredSlidingThumb } from './useSegmentedGlide';

afterEach(cleanup);

function MeasuredProbe({
  activeTab,
  labels,
  resetKey = '',
}: {
  activeTab: string;
  labels: Record<string, string>;
  resetKey?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const measureKey = Object.entries(labels).map(([id, label]) => `${id}:${label}`).join('|');
  const thumb = useMeasuredSlidingThumb(ref, activeTab, measureKey, resetKey);
  return (
    <div
      key={resetKey}
      ref={ref}
      role="tablist"
      data-ready={String(thumb.ready)}
      data-animate={String(thumb.animate)}
      data-left={String(thumb.left)}
      data-width={String(thumb.width)}
    >
      {Object.entries(labels).map(([id, label]) => (
        <button key={id} type="button" role="tab" data-tab={id} aria-selected={id === activeTab}>
          {label}
        </button>
      ))}
    </div>
  );
}

function setLayoutMetrics(el: HTMLElement, left: number, width: number) {
  Object.defineProperty(el, 'offsetLeft', { configurable: true, value: left });
  Object.defineProperty(el, 'offsetWidth', { configurable: true, value: width });
}

describe('useMeasuredSlidingThumb', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('stays ready=false when offsetWidth is 0', () => {
    const { getByRole } = render(
      <MeasuredProbe activeTab="a" labels={{ a: 'Alpha', b: 'Beta' }} />,
    );
    const tablist = getByRole('tablist');
    expect(tablist.dataset.ready).toBe('false');
    expect(tablist.dataset.animate).toBe('false');
  });

  it('measures initial position without animating, preserves animate=true across unchanged ResizeObserver callbacks, and repositions without animating on measureKey or resetKey changes', () => {
    let resizeCallback: (() => void) | null = null;
    let observerCount = 0;
    class MockResizeObserver {
      constructor(cb: () => void) {
        observerCount += 1;
        resizeCallback = cb;
      }
      observe() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', MockResizeObserver);

    const { getByRole, rerender } = render(
      <MeasuredProbe activeTab="a" labels={{ a: 'Alpha', b: 'Beta' }} resetKey="rec-1" />,
    );
    const tablist = getByRole('tablist');
    const tabA = tablist.querySelector<HTMLButtonElement>('[data-tab="a"]')!;
    const tabB = tablist.querySelector<HTMLButtonElement>('[data-tab="b"]')!;

    setLayoutMetrics(tabA, 2, 48);
    setLayoutMetrics(tabB, 52, 60);
    act(() => {
      resizeCallback?.();
    });
    // Initial non-zero measurement via ResizeObserver has ready=true, animate=false
    rerender(<MeasuredProbe activeTab="a" labels={{ a: 'Alpha', b: 'Beta' }} resetKey="rec-1" />);
    expect(tablist.dataset.ready).toBe('true');
    expect(tablist.dataset.animate).toBe('false');
    expect(tablist.dataset.left).toBe('2');
    expect(tablist.dataset.width).toBe('48');
    const countBeforeSwitch = observerCount;

    // Switching activeKey sets animate=true without rebuilding ResizeObserver
    rerender(<MeasuredProbe activeTab="b" labels={{ a: 'Alpha', b: 'Beta' }} resetKey="rec-1" />);
    expect(observerCount).toBe(countBeforeSwitch);
    expect(tablist.dataset.ready).toBe('true');
    expect(tablist.dataset.animate).toBe('true');
    expect(tablist.dataset.left).toBe('52');
    expect(tablist.dataset.width).toBe('60');

    // A ResizeObserver tick with unchanged geometry must NOT cancel animate=true
    act(() => {
      resizeCallback?.();
    });
    expect(tablist.dataset.animate).toBe('true');

    // Changing measureKey without changing activeKey updates geometry with animate=false
    setLayoutMetrics(tabB, 64, 72);
    rerender(<MeasuredProbe activeTab="b" labels={{ a: 'Alpha Long', b: 'Beta Long' }} resetKey="rec-1" />);
    expect(tablist.dataset.ready).toBe('true');
    expect(tablist.dataset.animate).toBe('false');
    expect(tablist.dataset.left).toBe('64');
    expect(tablist.dataset.width).toBe('72');

    // Changing resetKey remounts the tablist, rebinds ResizeObserver, and snaps without cross-record slide animation
    const countBeforeReset = observerCount;
    rerender(<MeasuredProbe activeTab="a" labels={{ a: 'Alpha Long', b: 'Beta Long' }} resetKey="rec-2" />);
    expect(observerCount).toBe(countBeforeReset + 1);
    const nextTablist = getByRole('tablist');
    const nextTabA = nextTablist.querySelector<HTMLButtonElement>('[data-tab="a"]')!;
    setLayoutMetrics(nextTabA, 2, 54);
    act(() => {
      resizeCallback?.();
    });
    expect(nextTablist.dataset.ready).toBe('true');
    expect(nextTablist.dataset.animate).toBe('false');
    expect(nextTablist.dataset.left).toBe('2');
    expect(nextTablist.dataset.width).toBe('54');
  });
});
