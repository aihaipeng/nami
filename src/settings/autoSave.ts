import { useEffect, useLayoutEffect, useRef, useState, type ChangeEvent, type KeyboardEvent } from 'react';
import type { Translate } from '../shared/i18n';

export const SETTINGS_AUTO_SAVE_DELAY_MS = 2000;
export const RESTORED_NOTICE_MS = 4000;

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

export function parseNumberInRange(draft: string | null, min: number, max: number) {
  const trimmed = draft?.trim() ?? null;
  const parsed = trimmed !== null && /^\d+$/.test(trimmed) ? Number(trimmed) : Number.NaN;
  const valid = Number.isInteger(parsed) && parsed >= min && parsed <= max;
  const invalid = draft !== null && !valid;
  return { trimmed, parsed, valid, invalid };
}

export function formatNumberRangeNote(
  t: Translate,
  key: 'settingsNumberRangeError' | 'settingsNumberRestored',
  min: number,
  max: number,
  formatter = new Intl.NumberFormat(t.locale ?? 'en'),
) {
  return t(key)
    .replace('{min}', formatter.format(min))
    .replace('{max}', formatter.format(max));
}

export function useAutoSaveNumberSetting({
  saved,
  min,
  max,
  enabled = true,
  resetToken,
  onSave,
  onError,
}: {
  saved: number;
  min: number;
  max: number;
  enabled?: boolean;
  resetToken?: unknown;
  onSave: (value: number) => Promise<void>;
  onError: (failed: boolean) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const [restored, setRestored] = useState(false);
  const saving = useRef(false);
  const pending = useRef<number | null>(null);
  const inFlight = useRef<Promise<void> | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const restoreTimer = useRef<number | null>(null);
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

  const { parsed, valid, invalid } = parseNumberInRange(draft, min, max);

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  function clearRestored() {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
    setRestored(false);
  }

  function showRestored() {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
    }
    setRestored(true);
    restoreTimer.current = window.setTimeout(() => {
      restoreTimer.current = null;
      setRestored(false);
    }, RESTORED_NOTICE_MS);
  }

  function reset() {
    lastSelfSavedRef.current = null;
    draftSeq.current += 1;
    pending.current = null;
    clearAutoSave();
    clearRestored();
    setDraft(null);
    onErrorRef.current(false);
  }

  useEffect(() => () => {
    clearAutoSave();
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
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

  async function flush() {
    if (saving.current) {
      if (inFlight.current) await inFlight.current;
      return;
    }
    let task!: Promise<void>;
    task = (async () => {
      saving.current = true;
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
        activeSaveValueRef.current = null;
        onErrorRef.current(true);
      } finally {
        activeSaveValueRef.current = null;
        saving.current = false;
        if (inFlight.current === task) inFlight.current = null;
      }
    })();
    inFlight.current = task;
    await task;
    if (pending.current !== null) await flush();
  }

  const flushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
  flushRef.current = () => {
    if (enabled && draft !== null && valid && parsed !== savedRef.current) {
      clearAutoSave();
      pending.current = parsed;
      return flush().then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function edit(raw: string) {
    draftSeq.current += 1;
    setDraft(raw);
    onErrorRef.current(false);
    clearRestored();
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
    onFocus: () => { if (restored) clearRestored(); },
    onChange: (event: ChangeEvent<HTMLInputElement>) => edit(event.target.value),
    onBlur: () => {
      if (draft === null) return;
      clearAutoSave();
      if (!valid) {
        setDraft(null);
        showRestored();
      } else if (parsed === savedRef.current) {
        setDraft(null);
      } else {
        pending.current = parsed;
        void flush();
      }
    },
    onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => {
      if (event.key === 'Escape') {
        clearAutoSave();
        setDraft(null);
        onErrorRef.current(false);
        clearRestored();
      } else if (event.key === 'Enter' && valid && parsed !== savedRef.current) {
        event.preventDefault();
        clearAutoSave();
        pending.current = parsed;
        void flush();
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

  return { dirty, invalid, restored, reset, inputProps };
}
