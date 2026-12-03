import { useEffect, useRef, useState } from 'react';

export type ActivityTracker = (delta: 1 | -1) => void;

const DEFAULT_ACTIVITY_DELAY_MS = 300;
const ACTIVITY_BEAM_FADE_OUT_MS = 700;
const FADE_OUT_CLEANUP_BUFFER_MS = 50;

const ACTIVITY_BEAM_LAYERS = (
  <span className="activity-beam-sweep" aria-hidden="true">
    <span className="activity-beam-glow" />
    <span className="activity-beam-glow" />
    <span className="activity-beam-glow" />
    <span className="activity-beam-glow" />
    <span className="activity-beam-glow" />
    <span className="activity-beam-glow" />
  </span>
);

export function beginActivity(activity?: ActivityTracker): () => void {
  if (!activity) return () => {};
  let active = true;
  activity(1);
  return () => {
    if (!active) return;
    active = false;
    activity(-1);
  };
}

function prefersReducedMotion() {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

type ActivityPhase = 'idle' | 'visible' | 'exiting';

export function ActivityBeam({
  label,
  active = true,
  delay = DEFAULT_ACTIVITY_DELAY_MS,
}: {
  label: string;
  active?: boolean;
  delay?: number;
}) {
  const [phase, setPhase] = useState<ActivityPhase>('idle');
  const mountedRef = useRef(false);
  const phaseRef = useRef<ActivityPhase>('idle');
  const cleanupTimerRef = useRef<number | null>(null);
  phaseRef.current = phase;

  const clearCleanupTimer = () => {
    if (cleanupTimerRef.current !== null) {
      window.clearTimeout(cleanupTimerRef.current);
      cleanupTimerRef.current = null;
    }
  };

  useEffect(() => {
    const alreadyMounted = mountedRef.current;
    mountedRef.current = true;
    clearCleanupTimer();

    if (active) {
      if (phaseRef.current === 'visible') return;
      if (delay <= 0) {
        if (alreadyMounted || prefersReducedMotion()) {
          setPhase('visible');
          return;
        }
        const frame = window.requestAnimationFrame(() => setPhase('visible'));
        return () => window.cancelAnimationFrame(frame);
      }
      const timer = window.setTimeout(() => setPhase('visible'), delay);
      return () => window.clearTimeout(timer);
    }

    if (phaseRef.current === 'idle') return;
    if (prefersReducedMotion()) {
      setPhase('idle');
      return;
    }
    setPhase('exiting');
    const timer = window.setTimeout(() => {
      cleanupTimerRef.current = null;
      setPhase('idle');
    }, ACTIVITY_BEAM_FADE_OUT_MS + FADE_OUT_CLEANUP_BUFFER_MS);
    cleanupTimerRef.current = timer;
    return () => {
      if (cleanupTimerRef.current === timer) clearCleanupTimer();
    };
  }, [active, delay]);

  const visible = active && phase === 'visible';
  if (!active && phase === 'idle') {
    return null;
  }

  return (
    <div
      className="activity-beam"
      role={active ? 'progressbar' : undefined}
      aria-label={label}
      aria-hidden={!active}
      data-visible={visible}
      onTransitionEnd={(event) => {
        if (
          !active
          && phaseRef.current === 'exiting'
          && event.target === event.currentTarget
          && event.propertyName === 'opacity'
        ) {
          clearCleanupTimer();
          setPhase('idle');
        }
      }}
    >
      {phase !== 'idle' ? ACTIVITY_BEAM_LAYERS : null}
    </div>
  );
}
