import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { AppSnapshot, TranslationLane, TranslationOutput, TranslationPreferences } from '../shared/contracts';
import { inputWithinLimits } from '../shared/input';
import { supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import {
  createTargetSlot,
  isUniformSlotEngine,
  lookupCachedTranslationVariant,
  TRANSLATION_VARIANT_CACHE_MAX_BYTES,
  TRANSLATION_VARIANT_CACHE_MAX_ENTRIES,
  TranslationVariantCache,
  type CachedTranslationVariant,
  type TargetSlotState,
} from '../shared/translationCache';
import { unsupportedLanguageReason } from '../shared/translationServices';

export type TranslationTab = 'source' | 'primary' | 'secondary';
export type PartialTranslation = {
  id: string;
  translations: string[];
  sourceLanguage: string;
  errors: (string | null)[];
  targetEngines?: Engine[];
};
export type ClipboardTranslationContext = { recordId: string; text: string; error: string | null };

export interface CachedClipboardTranslation {
  recordId: string;
  draft: string;
  activeTab: TranslationTab;
  source: string;
  detectedSource: string | null;
  primary: string;
  secondary: string;
  sourceEngine: Engine;
  sessionBaseEngine: Engine | null;
  sourceManualLocked: boolean;
  slots: [TargetSlotState, TargetSlotState];
  retryingSlots: [boolean, boolean];
  notice: 'inputLimit' | null;
  serviceError: string | null;
  syncedPreferences: Pick<TranslationPreferences, 'sourceLanguage' | 'primaryLanguage' | 'secondaryLanguage'>;
  bytes: number;
}

export const CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES = 20;
export const CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES = 1024 * 1024;
const ENTRY_METADATA_BYTES = 256;

function stringBytes(value: string | null | undefined): number {
  return value ? value.length * 2 : 0;
}

export function estimateClipboardTranslationBytes(
  entry: Omit<CachedClipboardTranslation, 'bytes'>,
): number {
  let total = ENTRY_METADATA_BYTES
    + stringBytes(entry.recordId)
    + stringBytes(entry.draft)
    + stringBytes(entry.serviceError)
    + stringBytes(entry.source)
    + stringBytes(entry.detectedSource)
    + stringBytes(entry.primary)
    + stringBytes(entry.secondary);
  for (const slot of entry.slots) {
    total += 64
      + stringBytes(slot.targetLanguage)
      + stringBytes(slot.text)
      + stringBytes(slot.error);
  }
  return total;
}

export class ClipboardTranslationCache {
  private readonly entries = new Map<string, CachedClipboardTranslation>();
  private totalBytes = 0;
  readonly maxEntries: number;
  readonly maxBytes: number;

  constructor(
    maxEntries = CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES,
    maxBytes = CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES,
  ) {
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
  }

  get size(): number {
    return this.entries.size;
  }

  get bytes(): number {
    return this.totalBytes;
  }

  keys(): string[] {
    return [...this.entries.keys()];
  }

  peek(recordId: string): CachedClipboardTranslation | undefined {
    return this.entries.get(recordId);
  }

  get(recordId: string): CachedClipboardTranslation | undefined {
    const existing = this.entries.get(recordId);
    if (!existing) return undefined;
    this.entries.delete(recordId);
    this.entries.set(recordId, existing);
    return existing;
  }

  set(recordId: string, entry: Omit<CachedClipboardTranslation, 'bytes'>): string[] {
    const bytes = estimateClipboardTranslationBytes(entry);
    const sized: CachedClipboardTranslation = { ...entry, bytes };
    const previous = this.entries.get(recordId);
    if (previous) {
      this.totalBytes -= previous.bytes;
      this.entries.delete(recordId);
    }
    if (bytes > this.maxBytes || this.maxEntries <= 0) {
      return [recordId];
    }
    const evicted: string[] = [];
    while (this.entries.size >= this.maxEntries || this.totalBytes + bytes > this.maxBytes) {
      const oldestKey = this.entries.keys().next().value;
      if (oldestKey === undefined) break;
      const oldest = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldest) this.totalBytes -= oldest.bytes;
      evicted.push(oldestKey);
    }
    this.entries.set(recordId, sized);
    this.totalBytes += bytes;
    return evicted;
  }

  delete(recordId: string): boolean {
    const existing = this.entries.get(recordId);
    if (!existing) return false;
    this.totalBytes -= existing.bytes;
    this.entries.delete(recordId);
    return true;
  }

  clear(): void {
    this.entries.clear();
    this.totalBytes = 0;
  }
}

export interface ClipboardTranslationSession {
  entry: CachedClipboardTranslation | null;
  popupResetSeq: number;
  selectTab: (recordId: string, tab: TranslationTab) => void;
  changeLanguage: (recordId: string, side: 'source' | 'primary' | 'secondary', value: string) => void;
  selectEngine: (recordId: string, nextEngine: Engine) => void;
  retryTranslation: (recordId: string, engine?: Engine, slotIndex?: 0 | 1) => void;
  forgetRecord: (recordId: string) => void;
  invalidateIfTextChanged: (recordId: string, text: string) => void;
}

function makeEmptyEntry(
  recordId: string,
  preferences: TranslationPreferences,
  engine: Engine,
): Omit<CachedClipboardTranslation, 'bytes'> {
  return {
    recordId,
    draft: '',
    activeTab: 'primary',
    source: preferences.sourceLanguage,
    detectedSource: null,
    primary: preferences.primaryLanguage,
    secondary: preferences.secondaryLanguage,
    sourceEngine: engine,
    sessionBaseEngine: null,
    sourceManualLocked: false,
    slots: [
      createTargetSlot(preferences.primaryLanguage, engine),
      createTargetSlot(preferences.secondaryLanguage, engine),
    ],
    retryingSlots: [false, false],
    notice: null,
    serviceError: null,
    syncedPreferences: {
      sourceLanguage: preferences.sourceLanguage,
      primaryLanguage: preferences.primaryLanguage,
      secondaryLanguage: preferences.secondaryLanguage,
    },
  };
}

export function useClipboardTranslationSession({
  snapshot,
  command,
  native,
  active,
  translateActive,
  recordId,
  openNamiToTranslate,
  clipboardReadError,
}: {
  snapshot: AppSnapshot;
  command: (name: string, args?: Record<string, unknown>) => Promise<void>;
  native: boolean;
  active: boolean;
  translateActive: boolean;
  recordId: string | null;
  openNamiToTranslate: string;
  clipboardReadError: string;
}): ClipboardTranslationSession {
  const cacheRef = useRef(new ClipboardTranslationCache());
  const variantCacheRef = useRef(
    new TranslationVariantCache(TRANSLATION_VARIANT_CACHE_MAX_ENTRIES, TRANSLATION_VARIANT_CACHE_MAX_BYTES),
  );
  const sessionGenRef = useRef(0);
  const entryEpochsRef = useRef(new Map<string, number>());
  const activeBackendRecordRef = useRef<string | null>(null);
  const cancellationRef = useRef<Promise<unknown> | null>(null);
  const previousGlobalEngineRef = useRef<Engine>(snapshot.translationEngine);
  const lastBroadcastPrefsRef = useRef<TranslationPreferences>(snapshot.translationPreferences);
  const snapshotRef = useRef(snapshot);
  const nativeRef = useRef(native);
  const commandRef = useRef(command);
  const recordIdRef = useRef(recordId);
  const translateActiveRef = useRef(translateActive);
  const openNamiTextRef = useRef(openNamiToTranslate);
  const readErrorTextRef = useRef(clipboardReadError);
  const transientEntryRef = useRef<CachedClipboardTranslation | null>(null);

  snapshotRef.current = snapshot;
  nativeRef.current = native;
  commandRef.current = command;
  recordIdRef.current = recordId;
  translateActiveRef.current = translateActive;
  openNamiTextRef.current = openNamiToTranslate;
  readErrorTextRef.current = clipboardReadError;

  const [, setVersion] = useState(0);
  const [popupResetSeq, setPopupResetSeq] = useState(0);
  const bump = useCallback(() => {
    setVersion((v) => v + 1);
  }, []);

  const enforceCombinedByteBudget = useCallback(() => {
    const remainingForVariants = Math.max(0, CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES - cacheRef.current.bytes);
    variantCacheRef.current.trimToBytes(remainingForVariants);
  }, []);

  const notifyEvicted = useCallback((evicted: string[], keepActiveId?: string) => {
    const toForget = keepActiveId ? evicted.filter((id) => id !== keepActiveId) : evicted;
    for (const id of toForget) {
      variantCacheRef.current.deleteByScope(id);
    }
    if (toForget.length > 0) {
      void commandRef.current('clipboard_detail_mode_forget', { recordIds: toForget });
    }
  }, []);

  const writeEntry = useCallback((
    targetId: string,
    next: Omit<CachedClipboardTranslation, 'bytes'>,
    options?: { keepTransientIfOversized?: boolean },
  ) => {
    const previousTransientId = transientEntryRef.current?.recordId ?? null;
    const evicted = cacheRef.current.set(targetId, next);
    const oversized = evicted.includes(targetId);
    const forgotten = [...evicted];
    if (oversized) {
      if (options?.keepTransientIfOversized) {
        if (previousTransientId && previousTransientId !== targetId) {
          forgotten.push(previousTransientId);
        }
        transientEntryRef.current = { ...next, bytes: estimateClipboardTranslationBytes(next) };
      } else if (transientEntryRef.current?.recordId === targetId) {
        transientEntryRef.current = null;
      }
      notifyEvicted(forgotten, options?.keepTransientIfOversized ? targetId : undefined);
    } else {
      if (transientEntryRef.current?.recordId === targetId) {
        transientEntryRef.current = null;
      }
      notifyEvicted(forgotten);
    }
    enforceCombinedByteBudget();
    bump();
  }, [bump, enforceCombinedByteBudget, notifyEvicted]);

  const readEntry = useCallback((targetId: string, touch = false): CachedClipboardTranslation | undefined => {
    if (transientEntryRef.current?.recordId === targetId) return transientEntryRef.current;
    return touch ? cacheRef.current.get(targetId) : cacheRef.current.peek(targetId);
  }, []);

  const bumpEpoch = useCallback((targetId: string): number => {
    const next = (entryEpochsRef.current.get(targetId) ?? 0) + 1;
    entryEpochsRef.current.set(targetId, next);
    return next;
  }, []);

  const recordVariant = useCallback((
    targetId: string,
    requestedSource: string,
    targetLanguage: string,
    text: string,
    entry: CachedTranslationVariant,
  ) => {
    variantCacheRef.current.set(requestedSource, targetLanguage, text, entry, targetId);
    enforceCombinedByteBudget();
  }, [enforceCombinedByteBudget]);

  const cancelBackendIfOwned = useCallback((targetId?: string, options?: { clearSession?: boolean; lane?: TranslationLane }) => {
    if (!nativeRef.current) return;
    const clearSession = options?.clearSession === true;
    const lane = options?.lane;
    if (!clearSession && targetId !== undefined && activeBackendRecordRef.current !== targetId) return;
    if (!lane || lane === 'all' || clearSession) {
      activeBackendRecordRef.current = null;
    }
    const prev = cancellationRef.current ?? Promise.resolve();
    const next = prev
      .then(() => invoke('translation_cancel', {
        scope: 'clipboard',
        ...(clearSession ? { clearSession: true } : {}),
        ...(lane && !clearSession ? { lane } : {}),
      }))
      .catch(() => {})
      .finally(() => {
        if (cancellationRef.current === next) cancellationRef.current = null;
      });
    cancellationRef.current = next;
  }, []);

  const evaluateSupport = useCallback((
    engine: Engine,
    allowFallback: boolean,
    sourceLanguage: string,
    targetLanguage: string,
  ): 'source' | 'target' | null => unsupportedLanguageReason(
    engine,
    allowFallback,
    snapshotRef.current.capabilities.appleTranslation,
    sourceLanguage,
    targetLanguage,
  ), []);

  const updateSlotInEntry = useCallback((
    targetId: string,
    slotIndex: 0 | 1,
    updater: (entry: CachedClipboardTranslation, slot: TargetSlotState) => {
      entryPatch?: Partial<Omit<CachedClipboardTranslation, 'bytes' | 'slots'>>;
      slot: TargetSlotState;
      retrying?: boolean;
    },
    keepTransient?: boolean,
  ) => {
    const latest = readEntry(targetId);
    if (!latest) return;
    const result = updater(latest, latest.slots[slotIndex]);
    const nextSlots: [TargetSlotState, TargetSlotState] = slotIndex === 0
      ? [result.slot, latest.slots[1]]
      : [latest.slots[0], result.slot];
    const nextRetrying: [boolean, boolean] = result.retrying === undefined
      ? latest.retryingSlots
      : slotIndex === 0
        ? [result.retrying, latest.retryingSlots[1]]
        : [latest.retryingSlots[0], result.retrying];
    writeEntry(targetId, {
      ...latest,
      ...result.entryPatch,
      slots: nextSlots,
      retryingSlots: nextRetrying,
    }, { keepTransientIfOversized: keepTransient ?? targetId === recordIdRef.current });
  }, [readEntry, writeEntry]);

  const translateSingleSlot = useCallback(async (
    targetId: string,
    slotIndex: 0 | 1,
    text: string,
    sourceLanguage: string,
    targetLanguage: string,
    engine: Engine,
    manualLocked: boolean,
    options?: { isRetry?: boolean; skipCache?: boolean; preserveDetected?: boolean },
  ) => {
    const existing = readEntry(targetId);
    if (!existing) return;
    const snap = snapshotRef.current;
    const allowFallback = !manualLocked && (snap.translationPreferences.autoFallback ?? true);
    const lane: TranslationLane = slotIndex === 0 ? 'primary' : 'secondary';

    if (snap.storageError) {
      updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
        entryPatch: { notice: null, serviceError: null },
        slot: { ...prev, targetLanguage, requestedEngine: engine, manualLocked, pending: false },
        retrying: false,
      }), true);
      return;
    }

    if (!inputWithinLimits(text)) {
      bumpEpoch(targetId);
      cancelBackendIfOwned(targetId);
      writeEntry(targetId, {
        ...existing,
        notice: 'inputLimit',
        serviceError: null,
        detectedSource: null,
        slots: [
          { ...existing.slots[0], text: '', actualEngine: null, pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
          { ...existing.slots[1], text: '', actualEngine: null, pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
        ],
        retryingSlots: [false, false],
      }, { keepTransientIfOversized: true });
      return;
    }

    const unsupported = evaluateSupport(engine, allowFallback, sourceLanguage, targetLanguage);
    if (unsupported) {
      cancelBackendIfOwned(targetId, { lane });
      updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
        entryPatch: { notice: null, serviceError: null },
        slot: {
          ...prev,
          targetLanguage,
          requestedEngine: engine,
          actualEngine: null,
          manualLocked,
          text: '',
          pending: false,
          error: null,
          unsupportedReason: unsupported,
          lastFailedEngine: null,
          requestRevision: prev.requestRevision + 1,
        },
        retrying: false,
      }), true);
      return;
    }

    const cachedHit = options?.skipCache
      ? undefined
      : lookupCachedTranslationVariant(
        variantCacheRef.current,
        engine,
        allowFallback,
        snap.capabilities.appleTranslation,
        sourceLanguage,
        targetLanguage,
        text,
        targetId,
      );
    if (cachedHit) {
      cancelBackendIfOwned(targetId, { lane });
      updateSlotInEntry(targetId, slotIndex, (latest, prev) => {
        const resolved = sourceLanguage === 'auto' && !latest.detectedSource && cachedHit.resolvedSource && cachedHit.resolvedSource !== 'auto'
          ? cachedHit.resolvedSource
          : latest.detectedSource;
        const nextSourceEngine = sourceLanguage === 'auto' && !latest.detectedSource && resolved && !latest.sourceManualLocked
          ? cachedHit.actualEngine
          : latest.sourceEngine;
        return {
          entryPatch: {
            notice: null,
            serviceError: null,
            detectedSource: resolved,
            sourceEngine: nextSourceEngine,
          },
          slot: {
            ...prev,
            targetLanguage,
            requestedEngine: engine,
            actualEngine: cachedHit.actualEngine,
            manualLocked,
            text: cachedHit.translatedText,
            pending: false,
            error: null,
            unsupportedReason: null,
            lastFailedEngine: null,
            requestRevision: prev.requestRevision + 1,
          },
          retrying: false,
        };
      }, true);
      return;
    }

    if (!nativeRef.current) {
      cancelBackendIfOwned(targetId, { lane });
      updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
        entryPatch: { notice: null, serviceError: null },
        slot: {
          ...prev,
          targetLanguage,
          requestedEngine: engine,
          actualEngine: null,
          manualLocked,
          text: '',
          pending: false,
          error: openNamiTextRef.current,
          unsupportedReason: null,
          lastFailedEngine: engine,
          requestRevision: prev.requestRevision + 1,
        },
        retrying: false,
      }), true);
      return;
    }

    const sessionGen = sessionGenRef.current;
    const epoch = entryEpochsRef.current.get(targetId) ?? 0;
    const nextSlotRevision = existing.slots[slotIndex].requestRevision + 1;
    if (existing.slots[slotIndex].pending) {
      cancelBackendIfOwned(targetId, { lane });
    }
    activeBackendRecordRef.current = targetId;
    updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
      entryPatch: { notice: null, serviceError: null },
      slot: {
        ...prev,
        targetLanguage,
        requestedEngine: engine,
        actualEngine: null,
        manualLocked,
        text: '',
        pending: true,
        error: null,
        unsupportedReason: null,
        lastFailedEngine: null,
        requestRevision: nextSlotRevision,
      },
      retrying: Boolean(options?.isRetry),
    }), true);

    try {
      if (cancellationRef.current) await cancellationRef.current;
      const beforeInvoke = readEntry(targetId);
      if (
        sessionGenRef.current !== sessionGen
        || (entryEpochsRef.current.get(targetId) ?? 0) !== epoch
        || !beforeInvoke
        || beforeInvoke.slots[slotIndex].requestRevision !== nextSlotRevision
      ) {
        return;
      }
      const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', {
        text,
        source: sourceLanguage,
        targets: [targetLanguage],
        scope: 'clipboard',
        lane,
        ...(manualLocked || engine !== snap.translationEngine ? { retryEngine: engine } : {}),
        ...(allowFallback ? {} : { allowFallback: false }),
      });
      const latest = readEntry(targetId);
      if (
        sessionGenRef.current !== sessionGen
        || (entryEpochsRef.current.get(targetId) ?? 0) !== epoch
        || !latest
        || latest.slots[slotIndex].requestRevision !== nextSlotRevision
      ) {
        return;
      }
      if ('partial' in result) {
        const translatedText = result.partial.translations[0] ?? '';
        const slotError = result.partial.errors[0] ?? null;
        const actualEngine = result.partial.targetEngines?.[0] ?? engine;
        if (!slotError && translatedText) {
          recordVariant(targetId, sourceLanguage, targetLanguage, text, {
            translatedText,
            actualEngine,
            resolvedSource: result.partial.sourceLanguage,
            detections: [],
          });
          const resolved = result.partial.sourceLanguage === 'auto' ? null : result.partial.sourceLanguage;
          const shouldSetDetected = sourceLanguage === 'auto' && Boolean(resolved) && (!options?.preserveDetected || !latest.detectedSource);
          updateSlotInEntry(targetId, slotIndex, (cur, prev) => ({
            entryPatch: shouldSetDetected
              ? {
                detectedSource: resolved,
                sourceEngine: cur.sourceManualLocked ? cur.sourceEngine : actualEngine,
              }
              : undefined,
            slot: {
              ...prev,
              actualEngine,
              text: translatedText,
              pending: false,
              error: null,
              unsupportedReason: null,
              lastFailedEngine: null,
            },
            retrying: false,
          }));
        } else {
          updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
            slot: {
              ...prev,
              actualEngine: null,
              text: '',
              pending: false,
              error: slotError ?? 'Translation failed',
              unsupportedReason: null,
              lastFailedEngine: engine,
            },
            retrying: false,
          }));
        }
      } else {
        const translatedText = result.translations[0] ?? '';
        const actualEngine = result.translation.targetEngines?.[0] ?? result.translation.engine ?? engine;
        if (translatedText) {
          recordVariant(targetId, sourceLanguage, targetLanguage, text, {
            translatedText,
            actualEngine,
            resolvedSource: result.sourceLanguage,
            detections: result.translation.detections,
          });
        }
        const resolved = result.sourceLanguage === 'auto' ? null : result.sourceLanguage;
        const shouldSetDetected = sourceLanguage === 'auto' && Boolean(resolved) && (!options?.preserveDetected || !latest.detectedSource);
        updateSlotInEntry(targetId, slotIndex, (cur, prev) => ({
          entryPatch: shouldSetDetected
            ? {
              detectedSource: resolved,
              sourceEngine: cur.sourceManualLocked ? cur.sourceEngine : actualEngine,
            }
            : undefined,
          slot: {
            ...prev,
            actualEngine,
            text: translatedText,
            pending: false,
            error: null,
            unsupportedReason: null,
            lastFailedEngine: null,
          },
          retrying: false,
        }));
      }
    } catch (error) {
      const latest = readEntry(targetId);
      if (
        sessionGenRef.current !== sessionGen
        || (entryEpochsRef.current.get(targetId) ?? 0) !== epoch
        || !latest
        || latest.slots[slotIndex].requestRevision !== nextSlotRevision
      ) {
        return;
      }
      if (String(error) === 'cancelled') {
        updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
          slot: { ...prev, pending: false },
          retrying: false,
        }));
        return;
      }
      updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
        slot: {
          ...prev,
          actualEngine: null,
          text: '',
          pending: false,
          error: String(error),
          unsupportedReason: null,
          lastFailedEngine: engine,
        },
        retrying: false,
      }));
    }
  }, [bumpEpoch, cancelBackendIfOwned, evaluateSupport, readEntry, recordVariant, updateSlotInEntry, writeEntry]);

  const translateEntry = useCallback(async (
    targetId: string,
    base: Omit<CachedClipboardTranslation, 'bytes'>,
    text: string,
    sourceLanguage: string,
    targetLanguages: [string, string],
    options: {
      engine?: Engine;
      resetLocks?: boolean;
      forceManualLock?: boolean;
    } = {},
  ) => {
    const epoch = bumpEpoch(targetId);
    const sessionGen = sessionGenRef.current;
    cancelBackendIfOwned(targetId);
    const snap = snapshotRef.current;
    const globalAutoFallback = snap.translationPreferences.autoFallback ?? true;
    const baseEngine = options.engine ?? base.sessionBaseEngine ?? snap.translationEngine;

    let nextSourceEngine = base.sourceEngine;
    let nextSessionBaseEngine = base.sessionBaseEngine;
    let nextSourceManualLocked = base.sourceManualLocked;
    let slotConfigs: [{ engine: Engine; manualLocked: boolean }, { engine: Engine; manualLocked: boolean }];

    if (options.resetLocks) {
      nextSourceEngine = baseEngine;
      nextSessionBaseEngine = null;
      nextSourceManualLocked = false;
      slotConfigs = [
        { engine: baseEngine, manualLocked: false },
        { engine: baseEngine, manualLocked: false },
      ];
    } else if (options.forceManualLock) {
      nextSourceEngine = baseEngine;
      nextSessionBaseEngine = baseEngine;
      nextSourceManualLocked = true;
      slotConfigs = [
        { engine: baseEngine, manualLocked: true },
        { engine: baseEngine, manualLocked: true },
      ];
    } else {
      slotConfigs = [
        { engine: base.slots[0].requestedEngine, manualLocked: base.slots[0].manualLocked },
        { engine: base.slots[1].requestedEngine, manualLocked: base.slots[1].manualLocked },
      ];
    }

    const normalizedBase: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...base,
      source: sourceLanguage,
      primary: targetLanguages[0],
      secondary: targetLanguages[1],
      sourceEngine: nextSourceEngine,
      sessionBaseEngine: nextSessionBaseEngine,
      sourceManualLocked: nextSourceManualLocked,
      notice: null,
      serviceError: null,
      retryingSlots: [false, false],
    };

    if (snap.storageError) {
      writeEntry(targetId, {
        ...normalizedBase,
        slots: [
          { ...base.slots[0], targetLanguage: targetLanguages[0], requestedEngine: slotConfigs[0].engine, manualLocked: slotConfigs[0].manualLocked, pending: false },
          { ...base.slots[1], targetLanguage: targetLanguages[1], requestedEngine: slotConfigs[1].engine, manualLocked: slotConfigs[1].manualLocked, pending: false },
        ],
      }, { keepTransientIfOversized: true });
      return;
    }

    if (!inputWithinLimits(text)) {
      writeEntry(targetId, {
        ...normalizedBase,
        notice: 'inputLimit',
        detectedSource: null,
        slots: [
          { ...base.slots[0], targetLanguage: targetLanguages[0], requestedEngine: slotConfigs[0].engine, actualEngine: null, manualLocked: slotConfigs[0].manualLocked, text: '', pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
          { ...base.slots[1], targetLanguage: targetLanguages[1], requestedEngine: slotConfigs[1].engine, actualEngine: null, manualLocked: slotConfigs[1].manualLocked, text: '', pending: false, error: null, unsupportedReason: null, lastFailedEngine: null },
        ],
      }, { keepTransientIfOversized: true });
      return;
    }

    const evaluations = ([0, 1] as const).map((index) => {
      const cfg = slotConfigs[index];
      const allowFallback = !cfg.manualLocked && globalAutoFallback;
      const unsupported = evaluateSupport(cfg.engine, allowFallback, sourceLanguage, targetLanguages[index]);
      const cached = unsupported
        ? undefined
        : lookupCachedTranslationVariant(
          variantCacheRef.current,
          cfg.engine,
          allowFallback,
          snap.capabilities.appleTranslation,
          sourceLanguage,
          targetLanguages[index],
          text,
          targetId,
        );
      return { index, cfg, allowFallback, unsupported, cached };
    });

    const missing = evaluations.filter((item) => !item.unsupported && !item.cached);

    if (missing.length === 0) {
      const firstHit = evaluations[0].cached ?? evaluations[1].cached;
      const resolved = sourceLanguage === 'auto' && firstHit?.resolvedSource && firstHit.resolvedSource !== 'auto'
        ? firstHit.resolvedSource
        : null;
      writeEntry(targetId, {
        ...normalizedBase,
        detectedSource: resolved,
        sourceEngine: firstHit && !nextSourceManualLocked ? firstHit.actualEngine : nextSourceEngine,
        slots: [0, 1].map((index) => {
          const item = evaluations[index];
          return {
            ...base.slots[index],
            targetLanguage: targetLanguages[index],
            requestedEngine: item.cfg.engine,
            actualEngine: item.cached?.actualEngine ?? null,
            manualLocked: item.cfg.manualLocked,
            text: item.cached?.translatedText ?? '',
            pending: false,
            error: null,
            unsupportedReason: item.unsupported,
            lastFailedEngine: null,
          };
        }) as [TargetSlotState, TargetSlotState],
      }, { keepTransientIfOversized: true });
      return;
    }

    if (
      missing.length === 2
      && missing[0].cfg.engine === missing[1].cfg.engine
      && missing[0].allowFallback === missing[1].allowFallback
    ) {
      const batchEngine = missing[0].cfg.engine;
      const batchManualLocked = missing[0].cfg.manualLocked;
      const batchAllowFallback = missing[0].allowFallback;
      if (!nativeRef.current) {
        writeEntry(targetId, {
          ...normalizedBase,
          detectedSource: null,
          slots: [0, 1].map((index) => ({
            ...base.slots[index],
            targetLanguage: targetLanguages[index],
            requestedEngine: batchEngine,
            actualEngine: null,
            manualLocked: batchManualLocked,
            text: '',
            pending: false,
            error: openNamiTextRef.current,
            unsupportedReason: null,
            lastFailedEngine: batchEngine,
          })) as [TargetSlotState, TargetSlotState],
        }, { keepTransientIfOversized: true });
        return;
      }

      const startRevs: [number, number] = [
        base.slots[0].requestRevision + 1,
        base.slots[1].requestRevision + 1,
      ];
      activeBackendRecordRef.current = targetId;
      writeEntry(targetId, {
        ...normalizedBase,
        detectedSource: null,
        slots: [0, 1].map((index) => ({
          ...base.slots[index],
          targetLanguage: targetLanguages[index],
          requestedEngine: batchEngine,
          actualEngine: null,
          manualLocked: batchManualLocked,
          text: '',
          pending: true,
          error: null,
          unsupportedReason: null,
          lastFailedEngine: null,
          requestRevision: startRevs[index],
        })) as [TargetSlotState, TargetSlotState],
      }, { keepTransientIfOversized: true });

      try {
        if (cancellationRef.current) await cancellationRef.current;
        if (sessionGenRef.current !== sessionGen || entryEpochsRef.current.get(targetId) !== epoch) return;
        const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', {
          text,
          source: sourceLanguage,
          targets: targetLanguages,
          scope: 'clipboard',
          ...(batchManualLocked || batchEngine !== snap.translationEngine ? { retryEngine: batchEngine } : {}),
          ...(batchAllowFallback ? {} : { allowFallback: false }),
        });
        if (sessionGenRef.current !== sessionGen || entryEpochsRef.current.get(targetId) !== epoch) return;
        const latest = readEntry(targetId);
        if (!latest) return;
        if ('partial' in result) {
          let firstSuccessEngine: Engine | null = null;
          const nextSlots = ([0, 1] as const).map((index) => {
            if (latest.slots[index].requestRevision !== startRevs[index]) return latest.slots[index];
            const translatedText = result.partial.translations[index] ?? '';
            const slotError = result.partial.errors[index] ?? null;
            const actualEngine = result.partial.targetEngines?.[index] ?? batchEngine;
            if (!slotError && translatedText) {
              if (!firstSuccessEngine) firstSuccessEngine = actualEngine;
              recordVariant(targetId, sourceLanguage, targetLanguages[index], text, {
                translatedText,
                actualEngine,
                resolvedSource: result.partial.sourceLanguage,
                detections: [],
              });
              return {
                ...latest.slots[index],
                actualEngine,
                text: translatedText,
                pending: false,
                error: null,
                unsupportedReason: null,
                lastFailedEngine: null,
              };
            }
            return {
              ...latest.slots[index],
              actualEngine: null,
              text: '',
              pending: false,
              error: slotError ?? 'Translation failed',
              unsupportedReason: null,
              lastFailedEngine: batchEngine,
            };
          }) as [TargetSlotState, TargetSlotState];
          const resolved = result.partial.sourceLanguage === 'auto' ? null : result.partial.sourceLanguage;
          writeEntry(targetId, {
            ...latest,
            detectedSource: resolved,
            sourceEngine: firstSuccessEngine && !latest.sourceManualLocked ? firstSuccessEngine : latest.sourceEngine,
            slots: nextSlots,
            retryingSlots: [false, false],
          }, { keepTransientIfOversized: targetId === recordIdRef.current });
        } else {
          let firstSuccessEngine: Engine | null = null;
          const nextSlots = ([0, 1] as const).map((index) => {
            if (latest.slots[index].requestRevision !== startRevs[index]) return latest.slots[index];
            const translatedText = result.translations[index] ?? '';
            const actualEngine = result.translation.targetEngines?.[index] ?? result.translation.engine ?? batchEngine;
            if (translatedText) {
              if (!firstSuccessEngine) firstSuccessEngine = actualEngine;
              recordVariant(targetId, sourceLanguage, targetLanguages[index], text, {
                translatedText,
                actualEngine,
                resolvedSource: result.sourceLanguage,
                detections: result.translation.detections,
              });
            }
            return {
              ...latest.slots[index],
              actualEngine,
              text: translatedText,
              pending: false,
              error: null,
              unsupportedReason: null,
              lastFailedEngine: null,
            };
          }) as [TargetSlotState, TargetSlotState];
          const resolved = result.sourceLanguage === 'auto' ? null : result.sourceLanguage;
          writeEntry(targetId, {
            ...latest,
            detectedSource: resolved,
            sourceEngine: firstSuccessEngine && !latest.sourceManualLocked ? firstSuccessEngine : latest.sourceEngine,
            slots: nextSlots,
            retryingSlots: [false, false],
          }, { keepTransientIfOversized: targetId === recordIdRef.current });
        }
      } catch (error) {
        if (sessionGenRef.current !== sessionGen || entryEpochsRef.current.get(targetId) !== epoch) return;
        const latest = readEntry(targetId);
        if (!latest) return;
        if (String(error) === 'cancelled') {
          const hasAnyContent = latest.slots.some((slot) => Boolean(slot.text || slot.error || slot.unsupportedReason))
            || latest.serviceError !== null;
          if (!hasAnyContent) {
            cacheRef.current.delete(targetId);
            variantCacheRef.current.deleteByScope(targetId);
            if (transientEntryRef.current?.recordId === targetId) transientEntryRef.current = null;
            void commandRef.current('clipboard_detail_mode_forget', { recordIds: [targetId] });
            bump();
          } else {
            writeEntry(targetId, {
              ...latest,
              slots: [
                latest.slots[0].requestRevision === startRevs[0] ? { ...latest.slots[0], pending: false } : latest.slots[0],
                latest.slots[1].requestRevision === startRevs[1] ? { ...latest.slots[1], pending: false } : latest.slots[1],
              ],
              retryingSlots: [false, false],
            }, { keepTransientIfOversized: targetId === recordIdRef.current });
          }
        } else {
          writeEntry(targetId, {
            ...latest,
            slots: ([0, 1] as const).map((index) => {
              if (latest.slots[index].requestRevision !== startRevs[index]) return latest.slots[index];
              return {
                ...latest.slots[index],
                actualEngine: null,
                text: '',
                pending: false,
                error: String(error),
                unsupportedReason: null,
                lastFailedEngine: batchEngine,
              };
            }) as [TargetSlotState, TargetSlotState],
            retryingSlots: [false, false],
          }, { keepTransientIfOversized: targetId === recordIdRef.current });
        }
      } finally {
        if (activeBackendRecordRef.current === targetId && entryEpochsRef.current.get(targetId) === epoch) {
          activeBackendRecordRef.current = null;
        }
      }
      return;
    }

    // Mixed state (one cached/unsupported or slots have distinct engines/locks): persist base then run slots independently.
    const firstHit = evaluations[0].cached ?? evaluations[1].cached;
    writeEntry(targetId, {
      ...normalizedBase,
      detectedSource: sourceLanguage === 'auto' && firstHit?.resolvedSource && firstHit.resolvedSource !== 'auto'
        ? firstHit.resolvedSource
        : null,
      slots: [
        { ...base.slots[0], targetLanguage: targetLanguages[0], requestedEngine: slotConfigs[0].engine, manualLocked: slotConfigs[0].manualLocked },
        { ...base.slots[1], targetLanguage: targetLanguages[1], requestedEngine: slotConfigs[1].engine, manualLocked: slotConfigs[1].manualLocked },
      ],
    }, { keepTransientIfOversized: true });
    await Promise.all(([0, 1] as const).map((index) => {
      const item = evaluations[index];
      return translateSingleSlot(targetId, index, text, sourceLanguage, targetLanguages[index], item.cfg.engine, item.cfg.manualLocked);
    }));
  }, [bump, bumpEpoch, cancelBackendIfOwned, evaluateSupport, readEntry, recordVariant, translateSingleSlot, writeEntry]);

  const receiveContext = useCallback((context: ClipboardTranslationContext) => {
    setPopupResetSeq((seq) => seq + 1);
    variantCacheRef.current.deleteByScope(context.recordId);
    const snap = snapshotRef.current;
    const preferred = snap.translationPreferences;
    const fresh: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...makeEmptyEntry(context.recordId, preferred, snap.translationEngine),
      draft: context.text,
      serviceError: context.error ? context.error : null,
    };
    const targets: [string, string] = [preferred.primaryLanguage, preferred.secondaryLanguage];
    if (context.text.trim()) {
      void translateEntry(context.recordId, fresh, context.text, preferred.sourceLanguage, targets, {
        engine: snap.translationEngine,
        resetLocks: true,
      });
    } else {
      bumpEpoch(context.recordId);
      cancelBackendIfOwned(context.recordId);
      writeEntry(context.recordId, fresh, { keepTransientIfOversized: true });
    }
  }, [bumpEpoch, cancelBackendIfOwned, translateEntry, writeEntry]);

  const applyPreferencesToEntry = useCallback((
    targetId: string,
    previous: Pick<TranslationPreferences, 'sourceLanguage' | 'primaryLanguage' | 'secondaryLanguage'>,
    preferences: TranslationPreferences,
  ) => {
    const existing = readEntry(targetId);
    if (!existing) return;
    const nextSource = preferences.sourceLanguage === previous.sourceLanguage ? existing.source : preferences.sourceLanguage;
    const nextPrimary = preferences.primaryLanguage === previous.primaryLanguage ? existing.primary : preferences.primaryLanguage;
    const nextSecondary = preferences.secondaryLanguage === previous.secondaryLanguage ? existing.secondary : preferences.secondaryLanguage;
    const syncedPreferences = {
      sourceLanguage: preferences.sourceLanguage,
      primaryLanguage: preferences.primaryLanguage,
      secondaryLanguage: preferences.secondaryLanguage,
    };
    if (nextSource === existing.source && nextPrimary === existing.primary && nextSecondary === existing.secondary) {
      writeEntry(targetId, { ...existing, syncedPreferences }, { keepTransientIfOversized: targetId === recordIdRef.current });
      return;
    }
    const sourceChanged = nextSource !== existing.source;
    const primaryChanged = nextPrimary !== existing.primary;
    const secondaryChanged = nextSecondary !== existing.secondary;
    const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...existing,
      source: nextSource,
      primary: nextPrimary,
      secondary: nextSecondary,
      detectedSource: sourceChanged ? null : existing.detectedSource,
      syncedPreferences,
    };
    if (!existing.draft.trim()) {
      writeEntry(targetId, updated, { keepTransientIfOversized: targetId === recordIdRef.current });
      return;
    }
    const targets: [string, string] = [nextPrimary, nextSecondary];
    if (sourceChanged || (primaryChanged && secondaryChanged)) {
      void translateEntry(targetId, updated, existing.draft, nextSource, targets);
    } else if (primaryChanged) {
      writeEntry(targetId, updated, { keepTransientIfOversized: targetId === recordIdRef.current });
      void translateSingleSlot(targetId, 0, existing.draft, nextSource, nextPrimary, existing.slots[0].requestedEngine, existing.slots[0].manualLocked, {
        preserveDetected: true,
      });
    } else {
      writeEntry(targetId, updated, { keepTransientIfOversized: targetId === recordIdRef.current });
      void translateSingleSlot(targetId, 1, existing.draft, nextSource, nextSecondary, existing.slots[1].requestedEngine, existing.slots[1].manualLocked, {
        preserveDetected: true,
      });
    }
  }, [readEntry, translateEntry, translateSingleSlot, writeEntry]);

  // Clear entire session cache when clipboard window hides or recordsSession advances.
  useEffect(() => {
    if (!snapshot.window.clipboardVisible) {
      ++sessionGenRef.current;
      cacheRef.current.clear();
      variantCacheRef.current.clear();
      transientEntryRef.current = null;
      entryEpochsRef.current.clear();
      cancelBackendIfOwned(undefined, { clearSession: true });
      bump();
    }
  }, [snapshot.window.clipboardVisible, snapshot.window.recordsSession, cancelBackendIfOwned, bump]);

  const lastSessionRef = useRef(snapshot.window.recordsSession);
  useEffect(() => {
    if (lastSessionRef.current !== snapshot.window.recordsSession) {
      lastSessionRef.current = snapshot.window.recordsSession;
      ++sessionGenRef.current;
      cacheRef.current.clear();
      variantCacheRef.current.clear();
      transientEntryRef.current = null;
      entryEpochsRef.current.clear();
      cancelBackendIfOwned(undefined, { clearSession: true });
      bump();
    }
  }, [snapshot.window.recordsSession, cancelBackendIfOwned, bump]);

  // Forget only the explicitly exited record when staying on the same record & detail stays visible.
  const prevWindowRef = useRef({
    visible: snapshot.window.clipboardDetailVisible,
    id: snapshot.window.clipboardDetailId,
    translate: snapshot.window.clipboardDetailTranslate,
  });
  useEffect(() => {
    const prev = prevWindowRef.current;
    const curr = {
      visible: snapshot.window.clipboardDetailVisible,
      id: snapshot.window.clipboardDetailId,
      translate: snapshot.window.clipboardDetailTranslate,
    };
    prevWindowRef.current = curr;
    if (prev.translate && !curr.translate && prev.visible && curr.visible && prev.id != null && prev.id === curr.id) {
      bumpEpoch(prev.id);
      cacheRef.current.delete(prev.id);
      variantCacheRef.current.deleteByScope(prev.id);
      if (transientEntryRef.current?.recordId === prev.id) transientEntryRef.current = null;
      cancelBackendIfOwned(prev.id);
      bump();
    }
  }, [
    snapshot.window.clipboardDetailVisible,
    snapshot.window.clipboardDetailId,
    snapshot.window.clipboardDetailTranslate,
    bumpEpoch,
    cancelBackendIfOwned,
    bump,
  ]);

  // Cleanup on unmount.
  useEffect(() => () => {
    ++sessionGenRef.current;
    cacheRef.current.clear();
    variantCacheRef.current.clear();
    transientEntryRef.current = null;
    entryEpochsRef.current.clear();
    if (nativeRef.current) {
      activeBackendRecordRef.current = null;
      void invoke('translation_cancel', { scope: 'clipboard', clearSession: true }).catch(() => {});
    }
  }, []);

  // Listen for clipboard_translation_ready across the entire visible clipboard session so
  // switching records never drops a delivery or misses a re-translate trigger.
  useEffect(() => {
    if (!native || !snapshot.window.clipboardVisible) return;
    let disposed = false;
    const take = async () => {
      const context = await invoke<ClipboardTranslationContext | null>('clipboard_translation_take');
      if (!disposed && context) receiveContext(context);
    };
    const remove = listen('clipboard_translation_ready', () => {
      void take().catch(() => {
        if (!disposed && recordIdRef.current) {
          const id = recordIdRef.current;
          const existing = readEntry(id) ?? makeEmptyEntry(id, snapshotRef.current.translationPreferences, snapshotRef.current.translationEngine);
          writeEntry(id, { ...existing, serviceError: readErrorTextRef.current }, { keepTransientIfOversized: true });
        }
      });
    });
    void remove.then(take).catch(() => {});
    return () => {
      disposed = true;
      void remove.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, snapshot.window.clipboardVisible, snapshot.window.recordsSession, receiveContext, readEntry, writeEntry]);

  // When entering translateActive for a record that isn't cached yet, take any waiting context.
  // When returning to a cached record whose syncedPreferences lag behind current global preferences,
  // apply the targeted language diff seamlessly.
  useEffect(() => {
    if (!translateActive || !recordId) return;
    const cached = readEntry(recordId, true);
    if (!cached) {
      if (!native) return;
      let disposed = false;
      void invoke<ClipboardTranslationContext | null>('clipboard_translation_take')
        .then((context) => {
          if (!disposed && context) receiveContext(context);
        })
        .catch(() => {
          if (!disposed) {
            const empty = makeEmptyEntry(recordId, snapshotRef.current.translationPreferences, snapshotRef.current.translationEngine);
            writeEntry(recordId, { ...empty, serviceError: readErrorTextRef.current }, { keepTransientIfOversized: true });
          }
        });
      return () => { disposed = true; };
    }
    const prefs = snapshotRef.current.translationPreferences;
    if (
      cached.syncedPreferences.sourceLanguage !== prefs.sourceLanguage
      || cached.syncedPreferences.primaryLanguage !== prefs.primaryLanguage
      || cached.syncedPreferences.secondaryLanguage !== prefs.secondaryLanguage
    ) {
      applyPreferencesToEntry(recordId, cached.syncedPreferences, prefs);
    }
  }, [translateActive, recordId, native, readEntry, receiveContext, writeEntry, applyPreferencesToEntry]);

  // React to global engine changes: re-translate currently visible translated record and
  // forget background cached records so they don't show stale-engine results.
  useEffect(() => {
    if (previousGlobalEngineRef.current === snapshot.translationEngine) return;
    previousGlobalEngineRef.current = snapshot.translationEngine;
    const activeId = translateActiveRef.current ? recordIdRef.current : null;
    const staleIds = cacheRef.current.keys().filter((id) => id !== activeId);
    if (transientEntryRef.current && transientEntryRef.current.recordId !== activeId) {
      staleIds.push(transientEntryRef.current.recordId);
      transientEntryRef.current = null;
    }
    for (const id of staleIds) {
      bumpEpoch(id);
      cacheRef.current.delete(id);
      variantCacheRef.current.deleteByScope(id);
    }
    if (staleIds.length > 0) {
      void commandRef.current('clipboard_detail_mode_forget', { recordIds: staleIds });
    }
    if (activeId) {
      const current = readEntry(activeId);
      if (current) {
        const cleared: Omit<CachedClipboardTranslation, 'bytes'> = {
          ...current,
          sourceEngine: snapshot.translationEngine,
          sessionBaseEngine: null,
          sourceManualLocked: false,
          serviceError: null,
          detectedSource: null,
        };
        if (current.draft.trim()) {
          const targets: [string, string] = [current.primary, current.secondary];
          void translateEntry(activeId, cleared, current.draft, current.source, targets, {
            engine: snapshot.translationEngine,
            resetLocks: true,
          });
        } else {
          bumpEpoch(activeId);
          cancelBackendIfOwned(activeId);
          writeEntry(activeId, {
            ...cleared,
            slots: [
              createTargetSlot(current.primary, snapshot.translationEngine),
              createTargetSlot(current.secondary, snapshot.translationEngine),
            ],
            retryingSlots: [false, false],
          }, { keepTransientIfOversized: true });
        }
      }
    } else {
      bump();
    }
  }, [snapshot.translationEngine, bumpEpoch, cancelBackendIfOwned, readEntry, translateEntry, writeEntry, bump]);

  // Listen for translation_preferences_changed while clipboard is visible to update
  // the active translated record immediately.
  useEffect(() => {
    lastBroadcastPrefsRef.current = snapshotRef.current.translationPreferences;
    if (!native || !snapshot.window.clipboardVisible) return;
    let disposed = false;
    const remove = listen<TranslationPreferences>('translation_preferences_changed', ({ payload }) => {
      if (disposed) return;
      const previous = lastBroadcastPrefsRef.current;
      lastBroadcastPrefsRef.current = payload;
      const activeId = translateActiveRef.current ? recordIdRef.current : null;
      if (activeId && readEntry(activeId)) {
        applyPreferencesToEntry(activeId, previous, payload);
      }
    });
    return () => {
      disposed = true;
      void remove.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, snapshot.window.clipboardVisible, readEntry, applyPreferencesToEntry]);

  const selectTab = useCallback((targetId: string, tab: TranslationTab) => {
    const existing = readEntry(targetId);
    if (!existing || existing.activeTab === tab) return;
    writeEntry(targetId, { ...existing, activeTab: tab }, { keepTransientIfOversized: targetId === recordIdRef.current });
  }, [readEntry, writeEntry]);

  const changeLanguage = useCallback((targetId: string, side: 'source' | 'primary' | 'secondary', value: string) => {
    const existing = readEntry(targetId);
    if (!existing) return;
    const current = { source: existing.source, primary: existing.primary, secondary: existing.secondary };
    if (current[side] === value) return;
    const swapped = (side === 'primary' && value === current.secondary) || (side === 'secondary' && value === current.primary);
    const next = swapped
      ? { source: current.source, primary: current.secondary, secondary: current.primary }
      : { ...current, [side]: value };
    const snap = snapshotRef.current;
    const persistSide = side === 'source' ? 'source' : 'target';
    const canPersist = value === 'auto' || supportsLanguage(snap.translationEngine, persistSide, value);
    const nextSynced = { ...existing.syncedPreferences };
    if (canPersist) {
      if (side === 'source') nextSynced.sourceLanguage = value;
      else if (swapped) {
        nextSynced.primaryLanguage = next.primary;
        nextSynced.secondaryLanguage = next.secondary;
      } else if (side === 'primary') nextSynced.primaryLanguage = value;
      else nextSynced.secondaryLanguage = value;
    }
    const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...existing,
      source: next.source,
      primary: next.primary,
      secondary: next.secondary,
      detectedSource: side === 'source' ? null : existing.detectedSource,
      syncedPreferences: nextSynced,
    };
    writeEntry(targetId, updated, { keepTransientIfOversized: true });
    if (canPersist) {
      void commandRef.current(
        'translation_preferences_set',
        side === 'source' ? { sourceLanguage: value } : side === 'primary' ? { primaryLanguage: value } : { secondaryLanguage: value },
      );
    }
    const targets: [string, string] = [next.primary, next.secondary];
    if (existing.draft.trim()) {
      if (side === 'source' || swapped) {
        void translateEntry(targetId, updated, existing.draft, next.source, targets);
      } else {
        const slotIndex: 0 | 1 = side === 'primary' ? 0 : 1;
        const slot = existing.slots[slotIndex];
        const targetLang = slotIndex === 0 ? next.primary : next.secondary;
        void translateSingleSlot(targetId, slotIndex, existing.draft, next.source, targetLang, slot.requestedEngine, slot.manualLocked, {
          preserveDetected: true,
        });
      }
    } else {
      bumpEpoch(targetId);
      cancelBackendIfOwned(targetId);
      writeEntry(targetId, {
        ...updated,
        slots: [
          { ...existing.slots[0], targetLanguage: next.primary, text: '', actualEngine: null, error: null, unsupportedReason: null, lastFailedEngine: null },
          { ...existing.slots[1], targetLanguage: next.secondary, text: '', actualEngine: null, error: null, unsupportedReason: null, lastFailedEngine: null },
        ],
        notice: null,
        serviceError: null,
      }, { keepTransientIfOversized: true });
    }
  }, [bumpEpoch, cancelBackendIfOwned, readEntry, translateEntry, translateSingleSlot, writeEntry]);

  const selectEngine = useCallback((targetId: string, nextEngine: Engine) => {
    const existing = readEntry(targetId);
    if (!existing) return;
    if (existing.activeTab === 'source') {
      if (isUniformSlotEngine(existing.sourceEngine, existing.slots, nextEngine)) return;
      const targets: [string, string] = [existing.primary, existing.secondary];
      if (existing.draft.trim()) {
        void translateEntry(targetId, existing, existing.draft, existing.source, targets, {
          engine: nextEngine,
          forceManualLock: true,
        });
      } else {
        writeEntry(targetId, {
          ...existing,
          sourceEngine: nextEngine,
          sessionBaseEngine: nextEngine,
          sourceManualLocked: true,
          slots: [
            { ...existing.slots[0], requestedEngine: nextEngine, actualEngine: null, manualLocked: true, error: null, unsupportedReason: null, lastFailedEngine: null },
            { ...existing.slots[1], requestedEngine: nextEngine, actualEngine: null, manualLocked: true, error: null, unsupportedReason: null, lastFailedEngine: null },
          ],
          serviceError: null,
        }, { keepTransientIfOversized: true });
      }
      return;
    }

    const slotIndex: 0 | 1 = existing.activeTab === 'secondary' ? 1 : 0;
    const slot = existing.slots[slotIndex];
    const displayedSlotEngine = slot.actualEngine ?? slot.requestedEngine;
    if (nextEngine === displayedSlotEngine && !slot.error && !slot.unsupportedReason && slot.text) {
      if (!slot.manualLocked) {
        updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
          slot: { ...prev, requestedEngine: nextEngine, manualLocked: true },
        }), true);
      }
      return;
    }
    const targetLang = slotIndex === 0 ? existing.primary : existing.secondary;
    if (existing.draft.trim()) {
      void translateSingleSlot(targetId, slotIndex, existing.draft, existing.source, targetLang, nextEngine, true, {
        preserveDetected: true,
      });
    } else {
      updateSlotInEntry(targetId, slotIndex, (_, prev) => ({
        entryPatch: { serviceError: null },
        slot: {
          ...prev,
          requestedEngine: nextEngine,
          actualEngine: null,
          manualLocked: true,
          error: null,
          unsupportedReason: null,
          lastFailedEngine: null,
        },
      }), true);
    }
  }, [readEntry, translateEntry, translateSingleSlot, updateSlotInEntry, writeEntry]);

  const retryTranslation = useCallback((targetId: string, engine?: Engine, explicitSlotIndex?: 0 | 1) => {
    const existing = readEntry(targetId);
    const snap = snapshotRef.current;
    if (!existing || snap.storageError || !existing.draft.trim()) return;
    const slotIndex: 0 | 1 = explicitSlotIndex ?? (existing.activeTab === 'secondary' ? 1 : 0);
    if (existing.retryingSlots[slotIndex]) return;
    const slot = existing.slots[slotIndex];
    const targetLang = slotIndex === 0 ? existing.primary : existing.secondary;
    if (engine) {
      void translateSingleSlot(targetId, slotIndex, existing.draft, existing.source, targetLang, engine, true, {
        isRetry: true,
        preserveDetected: true,
      });
      return;
    }
    const retryEngine = slot.lastFailedEngine ?? slot.requestedEngine;
    void translateSingleSlot(targetId, slotIndex, existing.draft, existing.source, targetLang, retryEngine, slot.manualLocked, {
      isRetry: true,
      skipCache: true,
      preserveDetected: true,
    });
  }, [readEntry, translateSingleSlot]);

  const forgetRecord = useCallback((targetId: string) => {
    bumpEpoch(targetId);
    const removed = cacheRef.current.delete(targetId);
    variantCacheRef.current.deleteByScope(targetId);
    const removedTransient = transientEntryRef.current?.recordId === targetId;
    if (removedTransient) transientEntryRef.current = null;
    cancelBackendIfOwned(targetId);
    if (removed || removedTransient) bump();
  }, [bump, bumpEpoch, cancelBackendIfOwned]);

  const invalidateIfTextChanged = useCallback((targetId: string, text: string) => {
    const existing = readEntry(targetId);
    if (existing && existing.draft !== text) {
      forgetRecord(targetId);
    }
  }, [forgetRecord, readEntry]);

  const entry = active && translateActive && recordId ? (readEntry(recordId) ?? null) : null;

  return {
    entry,
    popupResetSeq,
    selectTab,
    changeLanguage,
    selectEngine,
    retryTranslation,
    forgetRecord,
    invalidateIfTextChanged,
  };
}
