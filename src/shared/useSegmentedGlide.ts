import { useCallback, useLayoutEffect, useRef, useState, type RefObject } from 'react';

export type MeasuredThumbState = {
  ready: boolean;
  animate: boolean;
  left: number;
  width: number;
};

const EMPTY_MEASURED_THUMB: MeasuredThumbState = {
  ready: false,
  animate: false,
  left: 0,
  width: 0,
};

export function useMeasuredSlidingThumb(
  containerRef: RefObject<HTMLElement | null>,
  activeKey: string,
  measureKey: string,
  resetKey = '',
): MeasuredThumbState {
  const [state, setState] = useState<MeasuredThumbState>(EMPTY_MEASURED_THUMB);
  const hasMeasuredRef = useRef(false);
  const prevActiveKeyRef = useRef(activeKey);
  const prevResetKeyRef = useRef(resetKey);
  const activeKeyRef = useRef(activeKey);
  activeKeyRef.current = activeKey;

  const measure = useCallback(() => {
    const container = containerRef.current;
    if (!container) return;

    const activeButton = container.querySelector<HTMLElement>(
      '[role="tab"][aria-selected="true"], [role="radio"][aria-checked="true"]',
    );
    if (!activeButton) {
      setState((prev) => (prev.ready ? EMPTY_MEASURED_THUMB : prev));
      return;
    }
    const left = activeButton.offsetLeft;
    const width = activeButton.offsetWidth;
    if (width <= 0) {
      setState((prev) => (prev.ready ? EMPTY_MEASURED_THUMB : prev));
      return;
    }

    const currentActiveKey = activeKeyRef.current;
    if (!hasMeasuredRef.current) {
      hasMeasuredRef.current = true;
      prevActiveKeyRef.current = currentActiveKey;
      setState({ ready: true, animate: false, left, width });
      return;
    }

    if (prevActiveKeyRef.current !== currentActiveKey) {
      prevActiveKeyRef.current = currentActiveKey;
      setState({ ready: true, animate: true, left, width });
      return;
    }

    setState((prev) => {
      if (prev.ready && prev.left === left && prev.width === width) {
        return prev;
      }
      return { ready: true, animate: false, left, width };
    });
  }, [containerRef]);

  useLayoutEffect(() => {
    if (prevResetKeyRef.current !== resetKey) {
      prevResetKeyRef.current = resetKey;
      hasMeasuredRef.current = false;
      prevActiveKeyRef.current = activeKey;
    }
    measure();
  }, [measure, activeKey, measureKey, resetKey]);

  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!container || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(container);
    for (const child of container.querySelectorAll<HTMLElement>('[role="tab"], [role="radio"]')) {
      observer.observe(child);
    }
    return () => { observer.disconnect(); };
  }, [containerRef, measure, measureKey, resetKey]);

  return state;
}
