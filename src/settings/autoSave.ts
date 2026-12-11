import { useEffect, useLayoutEffect, useRef, useState, type ChangeEvent, type KeyboardEvent } from 'react';
import type { Translate } from '../shared/i18n';

export const SETTINGS_AUTO_SAVE_DELAY_MS = 2000;

export type SettingsFlushReason = 'close' | 'navigate';
export type SettingsFlushOutcome = 'ok' | 'blocked';
type SettingsFlushHandler = (reason: SettingsFlushReason) => SettingsFlushOutcome | Promise<SettingsFlushOutcome>;

const flushHandlers = new Set<SettingsFlushHandler>();

export function registerSettingsFlush(handler: SettingsFlushHandler): () => void {
  flushHandlers.add(handler);
  return () => {
    flushHandlers.delete(handler);
  };
}

export function flushSettingsBeforeClose(
  reason: SettingsFlushReason = 'close',
): SettingsFlushOutcome | Promise<SettingsFlushOutcome> {
  const pending: Promise<SettingsFlushOutcome>[] = [];
  for (const handler of [...flushHandlers]) {
    const result = handler(reason);
    if (result === 'blocked') return 'blocked';
    if (result !== 'ok') pending.push(result.catch(() => 'ok' as const));
  }
  if (pending.length === 0) return 'ok';
  return Promise.all(pending).then((results) => (results.includes('blocked') ? 'blocked' : 'ok'));
}

export function formatOutOfRange(t: Translate, min: number, max: number): string {
  return t('settingsOutOfRange').replace('{min}', String(min)).replace('{max}', String(max));
}

export function parseNumberInRange(draft: string | null, min: number, max: number) {
  const trimmed = draft?.trim() ?? null;
  const parsed = trimmed !== null && /^\d+$/.test(trimmed) ? Number(trimmed) : Number.NaN;
  const valid = Number.isInteger(parsed) && parsed >= min && parsed <= max;
  const invalid = draft !== null && !valid;
  return { trimmed, parsed, valid, invalid };
}

export function useAutoSaveNumberSetting({
  saved,
  min,
  max,
  enabled = true,
  resetToken,
  onSave,
  onError,
  onInvalidSubmit,
}: {
  saved: number;
  min: number;
  max: number;
  enabled?: boolean;
  resetToken?: unknown;
  onSave: (value: number) => Promise<void>;
  onError: (failed: boolean) => void;
  onInvalidSubmit?: () => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const saving = useRef(false);
  const pending = useRef<number | null>(null);
  const inFlight = useRef<Promise<boolean> | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const draftSeq = useRef(0);
  const savedRef = useRef(saved);
  savedRef.current = saved;
  const prevSavedRef = useRef(saved);
  const prevResetTokenRef = useRef(resetToken);
  const activeSaveValueRef = useRef<number | null>(null);
  const lastSelfSavedRef = useRef<number | null>(null);
  const onSaveRef = useRef(onSave);
  onSaveRef.current = onSave;
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  const onInvalidSubmitRef = useRef(onInvalidSubmit);
  onInvalidSubmitRef.current = onInvalidSubmit;

  const { parsed, valid, invalid } = parseNumberInRange(draft, min, max);

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  function reset() {
    lastSelfSavedRef.current = null;
    draftSeq.current += 1;
    pending.current = null;
    clearAutoSave();
    setDraft(null);
    onErrorRef.current(false);
  }

  useEffect(() => () => {
    clearAutoSave();
  }, []);

  useLayoutEffect(() => {
    if (prevSavedRef.current === saved) return;
    prevSavedRef.current = saved;
    if (activeSaveValueRef.current === saved) {
      return;
    }
    if (lastSelfSavedRef.current === saved) {
      lastSelfSavedRef.current = null;
      return;
    }
    reset();
  }, [saved]);

  useLayoutEffect(() => {
    if (prevResetTokenRef.current === resetToken) return;
    prevResetTokenRef.current = resetToken;
    reset();
  }, [resetToken]);

  async function flush(): Promise<boolean> {
    if (saving.current) {
      if (inFlight.current) return inFlight.current;
      return true;
    }
    let task!: Promise<boolean>;
    task = (async () => {
      saving.current = true;
      let ok = true;
      try {
        let savedSeq = draftSeq.current;
        while (pending.current !== null) {
          const value = pending.current;
          pending.current = null;
          savedSeq = draftSeq.current;
          if (value === savedRef.current) continue;
          activeSaveValueRef.current = value;
          await onSaveRef.current(value);
          activeSaveValueRef.current = null;
          lastSelfSavedRef.current = value;
          savedRef.current = value;
        }
        if (pending.current === null && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
          setDraft(null);
        }
      } catch {
        ok = false;
        activeSaveValueRef.current = null;
        pending.current = null;
        clearAutoSave();
        setDraft(null);
        onErrorRef.current(true);
      } finally {
        activeSaveValueRef.current = null;
        saving.current = false;
        if (inFlight.current === task) inFlight.current = null;
      }
      if (pending.current !== null) {
        return flush();
      }
      return ok;
    })();
    inFlight.current = task;
    return task;
  }

  const flushRef = useRef<() => SettingsFlushOutcome | Promise<SettingsFlushOutcome>>(() => 'ok');
  flushRef.current = () => {
    if (enabled && draft !== null && valid && parsed !== savedRef.current) {
      clearAutoSave();
      pending.current = parsed;
      return flush().then((ok) => (ok ? 'ok' : 'blocked'));
    }
    if (inFlight.current) {
      return inFlight.current.then((ok) => (ok ? 'ok' : 'blocked'));
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function edit(raw: string) {
    if (!enabled) return;
    draftSeq.current += 1;
    setDraft(raw);
    onErrorRef.current(false);
    clearAutoSave();
    const { parsed: value, valid: nextValid } = parseNumberInRange(raw, min, max);
    if (!nextValid || value === savedRef.current) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      pending.current = value;
      void flush();
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  const inputProps = {
    value: draft ?? String(saved),
    'aria-invalid': invalid || undefined,
    onChange: (event: ChangeEvent<HTMLInputElement>) => edit(event.target.value),
    onBlur: () => {
      if (!enabled || draft === null) return;
      clearAutoSave();
      if (!valid) {
        setDraft(null);
      } else if (parsed === savedRef.current) {
        setDraft(null);
      } else {
        pending.current = parsed;
        void flush();
      }
    },
    onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => {
      if (!enabled) return;
      if (event.key === 'Escape') {
        if (draft !== null) {
          event.preventDefault();
          event.stopPropagation();
        }
        reset();
      } else if (event.key === 'Enter') {
        event.preventDefault();
        if (valid && parsed !== savedRef.current) {
          clearAutoSave();
          pending.current = parsed;
          void flush();
        } else if (invalid) {
          onInvalidSubmitRef.current?.();
        }
      } else if (
        (event.key === 'ArrowUp' || event.key === 'ArrowDown')
        && !event.shiftKey
        && !event.altKey
        && !event.ctrlKey
        && !event.metaKey
      ) {
        event.preventDefault();
        const base = valid ? parsed : savedRef.current;
        const next = Math.min(max, Math.max(min, base + (event.key === 'ArrowUp' ? 1 : -1)));
        edit(String(next));
      }
    },
  };

  const dirty = draft !== null && (!valid || parsed !== saved);

  return { dirty, invalid, reset, inputProps };
}
