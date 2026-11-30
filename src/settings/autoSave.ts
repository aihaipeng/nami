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
