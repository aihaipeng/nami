import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';

export function useSegmentedGlide(index: number): number {
  const prevRef = useRef(index);
  const [epoch, setEpoch] = useState(0);
  useEffect(() => {
    if (prevRef.current !== index) {
      prevRef.current = index;
      setEpoch((value) => value + 1);
    }
  }, [index]);
  return epoch;
}

export type MeasuredThumbState = {
  ready: boolean;
  animate: boolean;
  glide: number;
  left: number;
  width: number;
};

const EMPTY_MEASURED_THUMB: MeasuredThumbState = {
  ready: false,
  animate: false,
  glide: 0,
  left: 0,
  width: 0,
};

export function useMeasuredSlidingThumb(
  containerRef: RefObject<HTMLElement | null>,
  activeKey: string,
  measureKey: string,
): MeasuredThumbState {
  const [state, setState] = useState<MeasuredThumbState>(EMPTY_MEASURED_THUMB);
  const hasMeasuredRef = useRef(false);
  const prevActiveKeyRef = useRef(activeKey);
  const activeKeyRef = useRef(activeKey);
  const glideRef = useRef(0);
  activeKeyRef.current = activeKey;

  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const measure = () => {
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
        setState({ ready: true, animate: false, glide: 0, left, width });
        return;
      }

      if (prevActiveKeyRef.current !== currentActiveKey) {
        prevActiveKeyRef.current = currentActiveKey;
        glideRef.current += 1;
        setState({ ready: true, animate: true, glide: glideRef.current, left, width });
        return;
      }

      setState((prev) => {
        if (prev.ready && !prev.animate && prev.left === left && prev.width === width) {
          return prev;
        }
        return { ready: true, animate: false, glide: glideRef.current, left, width };
      });
    };

    measure();

    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(container);
    for (const child of container.querySelectorAll<HTMLElement>('[role="tab"], [role="radio"]')) {
      observer.observe(child);
    }
    return () => { observer.disconnect(); };
  }, [containerRef, activeKey, measureKey]);

  return state;
}
