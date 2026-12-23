// @vitest-environment jsdom
import { useRef } from 'react';
import { act, cleanup, render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useMeasuredSlidingThumb, useSegmentedGlide } from './useSegmentedGlide';

afterEach(cleanup);

function GlideProbe({ index }: { index: number }) {
  const epoch = useSegmentedGlide(index);
  return <span data-testid="epoch">{epoch}</span>;
}

function MeasuredProbe({ activeTab, labels }: { activeTab: string; labels: Record<string, string> }) {
  const ref = useRef<HTMLDivElement>(null);
  const measureKey = Object.entries(labels).map(([id, label]) => `${id}:${label}`).join('|');
  const thumb = useMeasuredSlidingThumb(ref, activeTab, measureKey);
  return (
    <div
      ref={ref}
      role="tablist"
      data-ready={String(thumb.ready)}
      data-animate={String(thumb.animate)}
      data-glide={String(thumb.glide)}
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

describe('useSegmentedGlide', () => {
  it('starts at 0 and increments only when index changes', () => {
    const { getByTestId, rerender } = render(<GlideProbe index={0} />);
    expect(getByTestId('epoch').textContent).toBe('0');

    rerender(<GlideProbe index={0} />);
    expect(getByTestId('epoch').textContent).toBe('0');

    rerender(<GlideProbe index={2} />);
    expect(getByTestId('epoch').textContent).toBe('1');

    rerender(<GlideProbe index={2} />);
    expect(getByTestId('epoch').textContent).toBe('1');

    rerender(<GlideProbe index={1} />);
    expect(getByTestId('epoch').textContent).toBe('2');
  });
});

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
    expect(tablist.dataset.glide).toBe('0');
  });

  it('measures initial position without animating, animates on activeKey change, and repositions without animating on measureKey change', () => {
    let resizeCallback: (() => void) | null = null;
    class MockResizeObserver {
      constructor(cb: () => void) {
        resizeCallback = cb;
      }
      observe() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', MockResizeObserver);

    const { getByRole, rerender } = render(
      <MeasuredProbe activeTab="a" labels={{ a: 'Alpha', b: 'Beta' }} />,
    );
    const tablist = getByRole('tablist');
    const tabA = tablist.querySelector<HTMLButtonElement>('[data-tab="a"]')!;
    const tabB = tablist.querySelector<HTMLButtonElement>('[data-tab="b"]')!;

    setLayoutMetrics(tabA, 2, 48);
    setLayoutMetrics(tabB, 52, 60);
    act(() => {
      resizeCallback?.();
    });
    // Initial non-zero measurement via ResizeObserver has ready=true, animate=false, glide=0
    rerender(<MeasuredProbe activeTab="a" labels={{ a: 'Alpha', b: 'Beta' }} />);
    expect(tablist.dataset.ready).toBe('true');
    expect(tablist.dataset.animate).toBe('false');
    expect(tablist.dataset.glide).toBe('0');
    expect(tablist.dataset.left).toBe('2');
    expect(tablist.dataset.width).toBe('48');

    // Switching activeKey sets animate=true and increments glide
    rerender(<MeasuredProbe activeTab="b" labels={{ a: 'Alpha', b: 'Beta' }} />);
    expect(tablist.dataset.ready).toBe('true');
    expect(tablist.dataset.animate).toBe('true');
    expect(tablist.dataset.glide).toBe('1');
    expect(tablist.dataset.left).toBe('52');
    expect(tablist.dataset.width).toBe('60');

    // Changing measureKey without changing activeKey updates geometry with animate=false and same glide
    setLayoutMetrics(tabB, 64, 72);
    rerender(<MeasuredProbe activeTab="b" labels={{ a: 'Alpha Long', b: 'Beta Long' }} />);
    expect(tablist.dataset.ready).toBe('true');
    expect(tablist.dataset.animate).toBe('false');
    expect(tablist.dataset.glide).toBe('1');
    expect(tablist.dataset.left).toBe('64');
    expect(tablist.dataset.width).toBe('72');
  });
});
