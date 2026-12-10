import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';

export type SettingsToastTone = 'success' | 'error';

export interface SettingsToastItem {
  id: number;
  tone: SettingsToastTone;
  message: string;
  exiting?: boolean;
}

export interface SettingsToastApi {
  success: (message: string) => void;
  error: (message: string) => void;
  clear: () => void;
}

export const SETTINGS_TOAST_VISIBLE_MS = 3000;
export const SETTINGS_TOAST_EXIT_MS = 160;
export const MAX_SETTINGS_TOASTS = 5;

const NOOP_TOAST_API: SettingsToastApi = {
  success: () => {},
  error: () => {},
  clear: () => {},
};

const SettingsToastApiContext = createContext<SettingsToastApi>(NOOP_TOAST_API);
const SettingsToastItemsContext = createContext<readonly SettingsToastItem[]>([]);

function prefersReducedMotion(): boolean {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function ToastBadgeIcon({ tone }: { tone: SettingsToastTone }) {
  return <span className="settings-toast-icon" data-tone={tone} aria-hidden="true">
    <svg viewBox="0 0 16 16" fill="none">
      {tone === 'success'
        ? <path d="M4.5 8.2L6.9 10.6L11.6 5.6" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" />
        : <path d="M5.2 5.2L10.8 10.8M10.8 5.2L5.2 10.8" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" />}
    </svg>
  </span>;
}

export function SettingsToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<SettingsToastItem[]>([]);
  const seqRef = useRef(0);
  const timersRef = useRef<Map<number, { hide?: number; exit?: number }>>(new Map());

  const cancelTimers = useCallback((id: number) => {
    const timers = timersRef.current.get(id);
    if (!timers) return;
    if (timers.hide !== undefined) window.clearTimeout(timers.hide);
    if (timers.exit !== undefined) window.clearTimeout(timers.exit);
    timersRef.current.delete(id);
  }, []);

  const clearAllTimers = useCallback(() => {
    for (const timers of timersRef.current.values()) {
      if (timers.hide !== undefined) window.clearTimeout(timers.hide);
      if (timers.exit !== undefined) window.clearTimeout(timers.exit);
    }
    timersRef.current.clear();
  }, []);

  const clear = useCallback(() => {
    clearAllTimers();
    setItems([]);
  }, [clearAllTimers]);

  const remove = useCallback((id: number) => {
    cancelTimers(id);
    setItems((current) => current.filter((item) => item.id !== id));
  }, [cancelTimers]);

  const push = useCallback((tone: SettingsToastTone, message: string) => {
    const trimmed = message.trim();
    if (!trimmed) return;
    const id = ++seqRef.current;

    const record: { hide?: number; exit?: number } = {};
    record.hide = window.setTimeout(() => {
      record.hide = undefined;
      if (prefersReducedMotion()) {
        remove(id);
        return;
      }
      setItems((current) => current.map((item) => (item.id === id ? { ...item, exiting: true } : item)));
      record.exit = window.setTimeout(() => {
        remove(id);
      }, SETTINGS_TOAST_EXIT_MS);
    }, SETTINGS_TOAST_VISIBLE_MS);
    timersRef.current.set(id, record);

    setItems((current) => {
      const next = [...current, { id, tone, message: trimmed }];
      return next.length > MAX_SETTINGS_TOASTS ? next.slice(next.length - MAX_SETTINGS_TOASTS) : next;
    });
  }, [remove]);

  useEffect(() => {
    const activeIds = new Set(items.map((item) => item.id));
    for (const id of [...timersRef.current.keys()]) {
      if (!activeIds.has(id)) cancelTimers(id);
    }
  }, [items, cancelTimers]);

  useEffect(() => clearAllTimers, [clearAllTimers]);

  const api = useMemo<SettingsToastApi>(() => ({
    success: (message: string) => push('success', message),
    error: (message: string) => push('error', message),
    clear,
  }), [push, clear]);

  return <SettingsToastApiContext.Provider value={api}>
    <SettingsToastItemsContext.Provider value={items}>
      {children}
    </SettingsToastItemsContext.Provider>
  </SettingsToastApiContext.Provider>;
}

export function useSettingsToast(): SettingsToastApi {
  return useContext(SettingsToastApiContext);
}

export function SettingsToastHost() {
  const items = useContext(SettingsToastItemsContext);
  const hostRef = useRef<HTMLDivElement>(null);
  const lastPromotedIdRef = useRef(0);
  const latestId = items.length > 0 ? items[items.length - 1].id : 0;

  useLayoutEffect(() => {
    const host = hostRef.current as (HTMLDivElement & {
      showPopover?: () => void;
      hidePopover?: () => void;
    }) | null;
    if (!host || typeof host.showPopover !== 'function' || typeof host.hidePopover !== 'function') {
      return;
    }
    try {
      if (items.length > 0) {
        if (!host.hasAttribute('popover')) {
          host.setAttribute('popover', 'manual');
        }
        const isOpen = host.matches(':popover-open');
        const hasOpenModal = Boolean(document.querySelector('dialog[open]'));
        const isNewToast = latestId > lastPromotedIdRef.current;
        if (!isOpen) {
          host.showPopover();
          lastPromotedIdRef.current = latestId;
        } else if (hasOpenModal && isNewToast) {
          host.hidePopover();
          host.showPopover();
          lastPromotedIdRef.current = latestId;
        }
      } else if (host.matches(':popover-open')) {
        host.hidePopover();
        lastPromotedIdRef.current = 0;
      }
    } catch {
      // Ignore top-layer popover errors in unsupported or detached states.
    }
  }, [items.length, latestId]);

  return <div
    ref={hostRef}
    className="settings-toast-host"
  >
    {items.map((item) => (
      <div
        key={item.id}
        className="settings-toast"
        role={item.tone === 'error' ? 'alert' : 'status'}
        data-tone={item.tone}
        data-exiting={item.exiting ? 'true' : undefined}
      >
        <ToastBadgeIcon tone={item.tone} />
        <span className="settings-toast-label">{item.message}</span>
      </div>
    ))}
  </div>;
}
