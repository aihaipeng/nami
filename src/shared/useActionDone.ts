import { useCallback, useEffect, useRef, useState } from 'react';

function isPromiseLike<T>(value: unknown): value is PromiseLike<T> {
  return typeof value === 'object' && value !== null && 'then' in value && typeof (value as PromiseLike<T>).then === 'function';
}

const ANNOUNCEMENT_CLEAR_MS = 1600;

export function useActionDone(resetKey?: string) {
  const [doneKey, setDoneKey] = useState<string | null>(null);
  const [announcement, setAnnouncement] = useState('');
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const announceTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const announceFrame = useRef(0);
  const announcementRef = useRef('');
  const running = useRef<string | null>(null);
  const generation = useRef(0);
  const lastReset = useRef(resetKey);

  const cancelAnnouncement = useCallback(() => {
    clearTimeout(announceTimer.current);
    announceTimer.current = undefined;
    if (announceFrame.current && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(announceFrame.current);
    }
    announceFrame.current = 0;
    announcementRef.current = '';
    setAnnouncement('');
  }, []);

  useEffect(() => {
    if (lastReset.current !== resetKey) {
      lastReset.current = resetKey;
      ++generation.current;
      running.current = null;
      clearTimeout(timer.current);
      setDoneKey(null);
      cancelAnnouncement();
    }
  }, [resetKey, cancelAnnouncement]);

  useEffect(() => () => {
    ++generation.current;
    clearTimeout(timer.current);
    clearTimeout(announceTimer.current);
    if (announceFrame.current && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(announceFrame.current);
    }
  }, []);

  const clear = useCallback((key?: string) => {
    if (key === undefined) cancelAnnouncement();
    setDoneKey((value) => {
      if (key !== undefined && value !== key) return value;
      clearTimeout(timer.current);
      return null;
    });
  }, [cancelAnnouncement]);

  const announce = useCallback((message: string) => {
    if (!message) return;
    clearTimeout(announceTimer.current);
    announceTimer.current = undefined;
    if (announceFrame.current && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(announceFrame.current);
    }
    announceFrame.current = 0;
    const current = generation.current;
    const scheduleClear = () => {
      announceTimer.current = setTimeout(() => {
        announceTimer.current = undefined;
        if (current !== generation.current) return;
        announcementRef.current = '';
        setAnnouncement('');
      }, ANNOUNCEMENT_CLEAR_MS);
    };
    if (announcementRef.current === message) {
      announcementRef.current = '';
      setAnnouncement('');
      if (typeof requestAnimationFrame === 'function') {
        announceFrame.current = requestAnimationFrame(() => {
          announceFrame.current = 0;
          if (current !== generation.current) return;
          announcementRef.current = message;
          setAnnouncement(message);
          scheduleClear();
        });
      } else {
        announcementRef.current = message;
        setAnnouncement(message);
        scheduleClear();
      }
      return;
    }
    announcementRef.current = message;
    setAnnouncement(message);
    scheduleClear();
  }, []);

  function finish(key: string, current: number, result: boolean | void, animate: boolean, announcementText?: string) {
    if (current !== generation.current) return;
    if (result !== false && announcementText) announce(announcementText);
    if (animate && result !== false) {
      setDoneKey(key);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        setDoneKey((value) => (value === key ? null : value));
      }, 1000);
    } else if (!animate) {
      clear(key);
    }
  }

  function run(
    key: string,
    action: () => boolean | void | Promise<boolean | void>,
    options?: { lockWhileDone?: boolean; animate?: boolean; announcement?: string },
  ) {
    const lockWhileDone = options?.lockWhileDone ?? false;
    const animate = options?.animate ?? true;
    const announcementText = options?.announcement;
    if (lockWhileDone && (running.current === key || doneKey === key)) return;
    if (lockWhileDone) running.current = key;
    const current = generation.current;
    const outcome = action();
    if (!isPromiseLike<boolean | void>(outcome)) {
      if (lockWhileDone && running.current === key) running.current = null;
      finish(key, current, outcome, animate, announcementText);
      return;
    }
    void Promise.resolve(outcome).then(
      (result) => { finish(key, current, result, animate, announcementText); },
      () => {},
    ).finally(() => {
      if (lockWhileDone && current === generation.current && running.current === key) running.current = null;
    });
  }

  return { doneKey, announcement, announce, run, clear };
}
