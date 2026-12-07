import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { AppSnapshot, TranslationOutput, TranslationPreferences } from '../shared/contracts';
import { inputWithinLimits } from '../shared/input';
import { supportsLanguage, type TranslationEngine as Engine } from '../shared/languages';
import { supportsLanguageWithFallback } from '../shared/translationServices';

export type TranslationTab = 'source' | 'primary' | 'secondary';
export type TranslationRequest = { text: string; source: string; targets: string[] };
export type PartialTranslation = { id: string; translations: string[]; sourceLanguage: string; errors: (string | null)[] };
export type ClipboardTranslationContext = { recordId: string; text: string; error: string | null };
export type TranslationMapping = { totalTargets: number; targetLanguages: string[]; slotIndices: number[] };

export interface CachedClipboardTranslation {
  recordId: string;
  draft: string;
  activeTab: TranslationTab;
  source: string;
  detectedSource: string | null;
  primary: string;
  secondary: string;
  cachedResults: string[];
  completedOutput: TranslationOutput | null;
  partial: PartialTranslation | null;
  partialEngine: Engine | null;
  partialTicket: { id: string; request: TranslationRequest; pending: boolean; mapping?: TranslationMapping } | null;
  failedRequest: { request: TranslationRequest; engine: Engine; reuseTargetIndex?: number; mapping?: TranslationMapping } | null;
  notice: 'inputLimit' | null;
  serviceError: string | null;
  sessionEngine: Engine | null;
  translating: boolean;
  retrying: boolean;
  syncedPreferences: Pick<TranslationPreferences, 'sourceLanguage' | 'primaryLanguage' | 'secondaryLanguage'>;
  bytes: number;
}

export const CLIPBOARD_TRANSLATION_CACHE_MAX_ENTRIES = 20;
export const CLIPBOARD_TRANSLATION_CACHE_MAX_BYTES = 1024 * 1024;
const TRANSLATION_STRATEGY_VERSION = 1;
const ENTRY_METADATA_BYTES = 256;

function stringBytes(value: string | null | undefined): number {
  return value ? value.length * 2 : 0;
}

export function estimateClipboardTranslationBytes(
  entry: Omit<CachedClipboardTranslation, 'bytes'>,
): number {
  let total = ENTRY_METADATA_BYTES + stringBytes(entry.recordId) + stringBytes(entry.draft) + stringBytes(entry.serviceError);
  for (const text of entry.cachedResults) total += stringBytes(text);
  if (entry.completedOutput) {
    total += stringBytes(entry.completedOutput.text);
    for (const text of entry.completedOutput.translations) total += stringBytes(text);
  }
  if (entry.partial) {
    for (const text of entry.partial.translations) total += stringBytes(text);
    for (const err of entry.partial.errors) total += stringBytes(err);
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
  retryTranslation: (recordId: string, engine?: Engine) => void;
  forgetRecord: (recordId: string) => void;
  invalidateIfTextChanged: (recordId: string, text: string) => void;
}

function makeEmptyEntry(recordId: string, preferences: TranslationPreferences): Omit<CachedClipboardTranslation, 'bytes'> {
  return {
    recordId,
    draft: '',
    activeTab: 'primary',
    source: preferences.sourceLanguage,
    detectedSource: null,
    primary: preferences.primaryLanguage,
    secondary: preferences.secondaryLanguage,
    cachedResults: [],
    completedOutput: null,
    partial: null,
    partialEngine: null,
    partialTicket: null,
    failedRequest: null,
    notice: null,
    serviceError: null,
    sessionEngine: null,
    translating: false,
    retrying: false,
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
  const sessionGenRef = useRef(0);
  const entryRevisionsRef = useRef(new Map<string, number>());
  const activeBackendRecordRef = useRef<string | null>(null);
  const cancellationRef = useRef<Promise<unknown>>(Promise.resolve());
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

  const notifyEvicted = useCallback((evicted: string[], keepActiveId?: string) => {
    const toForget = keepActiveId ? evicted.filter((id) => id !== keepActiveId) : evicted;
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
    bump();
  }, [bump, notifyEvicted]);

  const readEntry = useCallback((targetId: string, touch = false): CachedClipboardTranslation | undefined => {
    if (transientEntryRef.current?.recordId === targetId) return transientEntryRef.current;
    return touch ? cacheRef.current.get(targetId) : cacheRef.current.peek(targetId);
  }, []);

  const bumpRevision = useCallback((targetId: string): number => {
    const next = (entryRevisionsRef.current.get(targetId) ?? 0) + 1;
    entryRevisionsRef.current.set(targetId, next);
    return next;
  }, []);

  const cancelBackendIfOwned = useCallback((targetId?: string) => {
    if (!nativeRef.current) return;
    if (targetId !== undefined && activeBackendRecordRef.current !== targetId) return;
    activeBackendRecordRef.current = null;
    cancellationRef.current = cancellationRef.current
      .then(() => invoke('translation_cancel', { scope: 'clipboard' }))
      .catch(() => {});
  }, []);

  const runTranslation = useCallback(async (
    targetId: string,
    request: TranslationRequest,
    sessionGen: number,
    revision: number,
    options: { retryId?: string; retryEngine?: Engine; reuseTargetIndex?: number },
    mapping?: TranslationMapping,
  ) => {
    const current = readEntry(targetId);
    if (!current) return;
    const engine = options.retryEngine
      ?? (options.retryId ? current.partialEngine : null)
      ?? current.sessionEngine
      ?? snapshotRef.current.translationEngine;
    activeBackendRecordRef.current = targetId;
    writeEntry(targetId, { ...current, translating: true }, { keepTransientIfOversized: true });
    try {
      const result = await invoke<TranslationOutput | { partial: PartialTranslation }>('translation_run', {
        ...request,
        scope: 'clipboard',
        ...options,
      });
      if (sessionGenRef.current !== sessionGen || entryRevisionsRef.current.get(targetId) !== revision) return;
      const latest = readEntry(targetId);
      if (!latest) return;
      const output = 'partial' in result ? result.partial : result;
      const expand = <T,>(values: T[], fallback: T) => {
        if (!mapping) return values;
        const expanded = Array.from({ length: mapping.totalTargets }, () => fallback);
        mapping.slotIndices.forEach((slot, index) => {
          if (index < values.length) expanded[slot] = values[index];
        });
        return expanded;
      };
      const translations = expand(output.translations, '');
      const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
        ...latest,
        cachedResults: translations,
        detectedSource: output.sourceLanguage === 'auto' ? null : output.sourceLanguage,
        translating: false,
        retrying: false,
        ...(
          'partial' in result
            ? {
              completedOutput: null,
              partialTicket: { id: result.partial.id, request, pending: false, mapping },
              partial: mapping ? { ...result.partial, translations, errors: expand(result.partial.errors, null) } : result.partial,
              partialEngine: engine,
            }
            : {
              completedOutput: mapping
                ? {
                  ...result,
                  targetLanguages: mapping.targetLanguages,
                  translations,
                  translation: {
                    ...result.translation,
                    targetEngines: expand(
                      result.translation.targetEngines ?? Array.from({ length: result.translations.length }, () => result.translation.engine),
                      result.translation.engine,
                    ),
                  },
                }
                : result,
              partialTicket: null,
              partial: null,
            }
        ),
      };
      writeEntry(targetId, updated, { keepTransientIfOversized: targetId === recordIdRef.current });
    } catch (error) {
      if (sessionGenRef.current !== sessionGen || entryRevisionsRef.current.get(targetId) !== revision) return;
      const latest = readEntry(targetId);
      if (!latest) return;
      if (String(error) === 'cancelled') {
        const hasAnyContent = latest.completedOutput !== null
          || latest.partial !== null
          || latest.cachedResults.some((item) => item.length > 0)
          || latest.serviceError !== null;
        if (!hasAnyContent) {
          cacheRef.current.delete(targetId);
          if (transientEntryRef.current?.recordId === targetId) transientEntryRef.current = null;
          void commandRef.current('clipboard_detail_mode_forget', { recordIds: [targetId] });
          bump();
        } else {
          writeEntry(targetId, {
            ...latest,
            translating: false,
            retrying: false,
            partialTicket: latest.partialTicket ? { ...latest.partialTicket, pending: false } : null,
          }, { keepTransientIfOversized: targetId === recordIdRef.current });
        }
      } else if (options.retryId && latest.partial && latest.partial.id === options.retryId) {
        const message = String(error);
        writeEntry(targetId, {
          ...latest,
          partial: {
            ...latest.partial,
            errors: latest.partial.errors.map((slotError) => (slotError ? message : null)),
          },
          translating: false,
          retrying: false,
          partialTicket: latest.partialTicket ? { ...latest.partialTicket, pending: false } : null,
        }, { keepTransientIfOversized: targetId === recordIdRef.current });
      } else {
        writeEntry(targetId, {
          ...latest,
          serviceError: String(error),
          failedRequest: options.retryId
            ? latest.failedRequest
            : { request, engine, reuseTargetIndex: options.reuseTargetIndex, mapping },
          translating: false,
          retrying: false,
          partialTicket: latest.partialTicket ? { ...latest.partialTicket, pending: false } : null,
        }, { keepTransientIfOversized: targetId === recordIdRef.current });
      }
    } finally {
      if (activeBackendRecordRef.current === targetId && entryRevisionsRef.current.get(targetId) === revision) {
        activeBackendRecordRef.current = null;
      }
    }
  }, [bump, readEntry, writeEntry]);

  const translateEntry = useCallback(async (
    targetId: string,
    base: Omit<CachedClipboardTranslation, 'bytes'>,
    text: string,
    sourceLanguage: string,
    targetLanguages: string[],
    reuse?: TranslationOutput,
    refreshTarget?: number,
    engineOverride?: Engine,
  ) => {
    const revision = bumpRevision(targetId);
    const sessionGen = sessionGenRef.current;
    cancelBackendIfOwned(targetId);
    const snap = snapshotRef.current;
    const targetEngine = engineOverride ?? base.sessionEngine ?? snap.translationEngine;
    const preservesDetection = refreshTarget !== undefined && reuse?.text === text && reuse.translation.requestedSource === sourceLanguage;
    const retained = targetLanguages.map((target, index) => index !== refreshTarget
      && reuse?.text === text
      && reuse.translation.requestedSource === sourceLanguage
      && (reuse.translation.targetEngines?.[index] ?? reuse.translation.engine) === targetEngine
      && reuse.translation.strategyVersion === TRANSLATION_STRATEGY_VERSION
      && reuse.targetLanguages[index] === target
      ? reuse.translations[index] ?? ''
      : '');
    const prepared: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...base,
      cachedResults: retained,
      partial: null,
      partialEngine: null,
      partialTicket: null,
      failedRequest: null,
      retrying: false,
      translating: false,
      serviceError: null,
      notice: null,
      detectedSource: preservesDetection ? base.detectedSource : null,
    };
    const fallbackEnabled = snap.translationPreferences.autoFallback ?? true;
    const supportedIndices = supportsLanguageWithFallback(targetEngine, 'source', sourceLanguage, fallbackEnabled, snap.capabilities.appleTranslation)
      ? targetLanguages
        .map((target, index) => (supportsLanguageWithFallback(targetEngine, 'target', target, fallbackEnabled, snap.capabilities.appleTranslation) ? index : -1))
        .filter((index) => index >= 0)
      : [];
    if (snap.storageError || supportedIndices.length === 0) {
      writeEntry(targetId, prepared, { keepTransientIfOversized: true });
      return;
    }
    if (!inputWithinLimits(text)) {
      writeEntry(targetId, { ...prepared, notice: 'inputLimit' }, { keepTransientIfOversized: true });
      return;
    }
    if (!nativeRef.current) {
      writeEntry(targetId, { ...prepared, serviceError: openNamiTextRef.current }, { keepTransientIfOversized: true });
      return;
    }
    writeEntry(targetId, { ...prepared, translating: true }, { keepTransientIfOversized: true });
    await cancellationRef.current;
    if (sessionGenRef.current !== sessionGen || entryRevisionsRef.current.get(targetId) !== revision) return;
    const requestTargets = supportedIndices.map((index) => targetLanguages[index]);
    const fullTargets = supportedIndices.length === targetLanguages.length;
    await runTranslation(
      targetId,
      { text, source: sourceLanguage, targets: requestTargets },
      sessionGen,
      revision,
      {
        ...(fullTargets && refreshTarget !== undefined && reuse?.text === text ? { reuseTargetIndex: refreshTarget } : {}),
        ...(targetEngine !== snap.translationEngine ? { retryEngine: targetEngine } : {}),
      },
      fullTargets ? undefined : { totalTargets: targetLanguages.length, targetLanguages, slotIndices: supportedIndices },
    );
  }, [bumpRevision, cancelBackendIfOwned, runTranslation, writeEntry]);

  const receiveContext = useCallback((context: ClipboardTranslationContext) => {
    setPopupResetSeq((seq) => seq + 1);
    const snap = snapshotRef.current;
    const preferred = snap.translationPreferences;
    const fresh: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...makeEmptyEntry(context.recordId, preferred),
      draft: context.text,
      serviceError: context.error ? context.error : null,
    };
    const targets = [preferred.primaryLanguage, preferred.secondaryLanguage];
    if (context.text.trim()) {
      void translateEntry(context.recordId, fresh, context.text, preferred.sourceLanguage, targets, undefined, undefined, snap.translationEngine);
    } else {
      bumpRevision(context.recordId);
      cancelBackendIfOwned(context.recordId);
      writeEntry(context.recordId, fresh, { keepTransientIfOversized: true });
    }
  }, [bumpRevision, cancelBackendIfOwned, translateEntry, writeEntry]);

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
    const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...existing,
      source: nextSource,
      primary: nextPrimary,
      secondary: nextSecondary,
      syncedPreferences,
    };
    if (!existing.draft.trim()) {
      writeEntry(targetId, updated, { keepTransientIfOversized: targetId === recordIdRef.current });
      return;
    }
    const targets = [nextPrimary, nextSecondary];
    const sourceChanged = nextSource !== existing.source;
    const primaryChanged = nextPrimary !== existing.primary;
    const secondaryChanged = nextSecondary !== existing.secondary;
    if (sourceChanged || (primaryChanged && secondaryChanged)) {
      void translateEntry(targetId, updated, existing.draft, nextSource, targets);
    } else if (primaryChanged) {
      void translateEntry(targetId, updated, existing.draft, nextSource, targets, existing.completedOutput ?? undefined, 0);
    } else {
      void translateEntry(targetId, updated, existing.draft, nextSource, targets, existing.completedOutput ?? undefined, 1);
    }
  }, [readEntry, translateEntry, writeEntry]);

  // Clear entire session cache when clipboard window hides or recordsSession advances.
  useEffect(() => {
    if (!snapshot.window.clipboardVisible) {
      ++sessionGenRef.current;
      cacheRef.current.clear();
      transientEntryRef.current = null;
      entryRevisionsRef.current.clear();
      cancelBackendIfOwned();
      bump();
    }
  }, [snapshot.window.clipboardVisible, snapshot.window.recordsSession, cancelBackendIfOwned, bump]);

  const lastSessionRef = useRef(snapshot.window.recordsSession);
  useEffect(() => {
    if (lastSessionRef.current !== snapshot.window.recordsSession) {
      lastSessionRef.current = snapshot.window.recordsSession;
      ++sessionGenRef.current;
      cacheRef.current.clear();
      transientEntryRef.current = null;
      entryRevisionsRef.current.clear();
      cancelBackendIfOwned();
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
      bumpRevision(prev.id);
      cacheRef.current.delete(prev.id);
      if (transientEntryRef.current?.recordId === prev.id) transientEntryRef.current = null;
      cancelBackendIfOwned(prev.id);
      bump();
    }
  }, [
    snapshot.window.clipboardDetailVisible,
    snapshot.window.clipboardDetailId,
    snapshot.window.clipboardDetailTranslate,
    bumpRevision,
    cancelBackendIfOwned,
    bump,
  ]);

  // Cleanup on unmount.
  useEffect(() => () => {
    ++sessionGenRef.current;
    cacheRef.current.clear();
    transientEntryRef.current = null;
    entryRevisionsRef.current.clear();
    if (nativeRef.current && activeBackendRecordRef.current !== null) {
      activeBackendRecordRef.current = null;
      void invoke('translation_cancel', { scope: 'clipboard' }).catch(() => {});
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
          const existing = readEntry(id) ?? makeEmptyEntry(id, snapshotRef.current.translationPreferences);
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
            const empty = makeEmptyEntry(recordId, snapshotRef.current.translationPreferences);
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
      bumpRevision(id);
      cacheRef.current.delete(id);
    }
    if (staleIds.length > 0) {
      void commandRef.current('clipboard_detail_mode_forget', { recordIds: staleIds });
    }
    if (activeId) {
      const current = readEntry(activeId);
      if (current) {
        const cleared: Omit<CachedClipboardTranslation, 'bytes'> = {
          ...current,
          completedOutput: null,
          sessionEngine: null,
          serviceError: null,
          detectedSource: null,
        };
        if (current.draft.trim()) {
          const targets = [current.primary, current.secondary];
          void translateEntry(activeId, cleared, current.draft, current.source, targets, undefined, undefined, snapshot.translationEngine);
        } else {
          bumpRevision(activeId);
          cancelBackendIfOwned(activeId);
          writeEntry(activeId, { ...cleared, cachedResults: [] }, { keepTransientIfOversized: true });
        }
      }
    } else {
      bump();
    }
  }, [snapshot.translationEngine, bumpRevision, cancelBackendIfOwned, readEntry, translateEntry, writeEntry, bump]);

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
    const nextSynced = { ...existing.syncedPreferences };
    if (value === 'auto' || supportsLanguage(snap.translationEngine, persistSide, value)) {
      if (side === 'source') nextSynced.sourceLanguage = value;
      else if (swapped) {
        nextSynced.primaryLanguage = next.primary;
        nextSynced.secondaryLanguage = next.secondary;
      } else if (side === 'primary') nextSynced.primaryLanguage = value;
      else nextSynced.secondaryLanguage = value;
      void commandRef.current(
        'translation_preferences_set',
        side === 'source' ? { sourceLanguage: value } : side === 'primary' ? { primaryLanguage: value } : { secondaryLanguage: value },
      );
    }
    const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...existing,
      source: next.source,
      primary: next.primary,
      secondary: next.secondary,
      detectedSource: side === 'source' ? null : existing.detectedSource,
      syncedPreferences: nextSynced,
    };
    const targets = [next.primary, next.secondary];
    if (existing.draft.trim()) {
      void translateEntry(
        targetId,
        updated,
        existing.draft,
        next.source,
        targets,
        side === 'source' || swapped ? undefined : existing.completedOutput ?? undefined,
        swapped ? undefined : side === 'primary' ? 0 : side === 'secondary' ? 1 : undefined,
      );
    } else {
      bumpRevision(targetId);
      cancelBackendIfOwned(targetId);
      writeEntry(targetId, {
        ...updated,
        cachedResults: [],
        notice: null,
        serviceError: null,
      }, { keepTransientIfOversized: true });
    }
  }, [bumpRevision, cancelBackendIfOwned, readEntry, translateEntry, writeEntry]);

  const selectEngine = useCallback((targetId: string, nextEngine: Engine) => {
    const existing = readEntry(targetId);
    if (!existing) return;
    const effective = existing.sessionEngine ?? snapshotRef.current.translationEngine;
    const currentTab: TranslationTab = existing.activeTab;
    const activeIndex = currentTab === 'secondary' ? 1 : 0;
    const currentActiveEngine: Engine = (currentTab !== 'source'
      ? (existing.completedOutput?.translation.targetEngines?.[activeIndex]
        ?? existing.completedOutput?.translation.engine
        ?? existing.partialEngine
        ?? existing.failedRequest?.engine)
      : (existing.completedOutput?.translation.engine
        ?? existing.partialEngine
        ?? existing.failedRequest?.engine)) ?? effective;
    if (nextEngine === currentActiveEngine && !existing.serviceError && !existing.partial) return;
    const nextSource = supportsLanguage(nextEngine, 'source', existing.source) ? existing.source : 'auto';
    const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
      ...existing,
      completedOutput: null,
      sessionEngine: nextEngine,
      source: nextSource,
    };
    const targets = [existing.primary, existing.secondary];
    if (existing.draft.trim()) {
      void translateEntry(targetId, updated, existing.draft, nextSource, targets, undefined, undefined, nextEngine);
    } else {
      writeEntry(targetId, { ...updated, serviceError: null }, { keepTransientIfOversized: true });
    }
  }, [readEntry, translateEntry, writeEntry]);

  const retryTranslation = useCallback((targetId: string, engine?: Engine) => {
    const existing = readEntry(targetId);
    const snap = snapshotRef.current;
    if (!existing || existing.retrying || snap.storageError) return;
    const ticket = existing.partialTicket;
    if (ticket && ticket.id === existing.partial?.id && !ticket.pending) {
      const revision = bumpRevision(targetId);
      const sessionGen = sessionGenRef.current;
      writeEntry(targetId, {
        ...existing,
        partialTicket: { ...ticket, pending: true },
        retrying: true,
        serviceError: null,
      }, { keepTransientIfOversized: true });
      void runTranslation(targetId, ticket.request, sessionGen, revision, {
        retryId: ticket.id,
        ...(engine ? { retryEngine: engine } : {}),
      }, ticket.mapping);
    } else if (existing.failedRequest) {
      const failed = existing.failedRequest;
      const targetEngine = engine ?? failed.engine;
      const savedMapping = failed.mapping;
      const updatedSessionEngine = engine && engine !== existing.sessionEngine ? engine : existing.sessionEngine;
      if (engine && engine !== failed.engine && existing.draft.trim()) {
        const fullTargets = [existing.primary, existing.secondary];
        const nextSource = supportsLanguage(targetEngine, 'source', existing.source) ? existing.source : 'auto';
        const nextSupportedTargets = fullTargets.filter((target) => supportsLanguage(targetEngine, 'target', target));
        const targetsChanged = savedMapping !== undefined
          || nextSource !== failed.request.source
          || nextSupportedTargets.length !== failed.request.targets.length
          || nextSupportedTargets.some((target, index) => target !== failed.request.targets[index]);
        if (targetsChanged) {
          const updated: Omit<CachedClipboardTranslation, 'bytes'> = {
            ...existing,
            sessionEngine: updatedSessionEngine,
            source: nextSource,
          };
          void translateEntry(targetId, updated, existing.draft, nextSource, fullTargets, undefined, undefined, targetEngine);
          return;
        }
      }
      const revision = bumpRevision(targetId);
      const sessionGen = sessionGenRef.current;
      writeEntry(targetId, {
        ...existing,
        sessionEngine: updatedSessionEngine,
        retrying: true,
        serviceError: null,
        failedRequest: null,
      }, { keepTransientIfOversized: true });
      void runTranslation(
        targetId,
        failed.request,
        sessionGen,
        revision,
        {
          retryEngine: targetEngine,
          ...(failed.reuseTargetIndex !== undefined ? { reuseTargetIndex: failed.reuseTargetIndex } : {}),
        },
        savedMapping,
      );
    }
  }, [bumpRevision, readEntry, runTranslation, translateEntry, writeEntry]);

  const forgetRecord = useCallback((targetId: string) => {
    bumpRevision(targetId);
    const removed = cacheRef.current.delete(targetId);
    const removedTransient = transientEntryRef.current?.recordId === targetId;
    if (removedTransient) transientEntryRef.current = null;
    cancelBackendIfOwned(targetId);
    if (removed || removedTransient) bump();
  }, [bump, bumpRevision, cancelBackendIfOwned]);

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
