import type { TableTranslationInput, TranslationLane, TranslationOutput, TranslationPreferences, TranslationScope } from './contracts';
import { supportsLanguage, type TranslationEngine as Engine } from './languages';
import {
  lookupCachedTranslationVariant,
  slotNeedsAutoFallbackReeval,
  type CachedTranslationVariant,
  type TargetSlotState,
  type TranslationVariantCache,
} from './translationCache';
import { unsupportedLanguageReason } from './translationServices';

export type PartialTranslation = {
  id: string;
  translations: string[];
  sourceLanguage: string;
  errors: (string | null)[];
  targetEngines?: Engine[];
};

export type TranslationRunResult = TranslationOutput | { partial: PartialTranslation };

export type LanguageSideKey = 'source' | 'primary' | 'secondary';

export interface LanguageTriple {
  source: string;
  primary: string;
  secondary: string;
}

export interface SlotRunConfig {
  engine: Engine;
  manualLocked: boolean;
}

export interface TranslationRunPayloadArgs {
  text: string;
  source: string;
  targets: string[];
  scope: TranslationScope;
  lane?: TranslationLane;
  engine: Engine;
  globalEngine: Engine;
  manualLocked: boolean;
  allowFallback: boolean;
  skipCache?: boolean;
  table?: TableTranslationInput;
}

export function buildTranslationRunPayload({
  text,
  source,
  targets,
  scope,
  lane,
  engine,
  globalEngine,
  manualLocked,
  allowFallback,
  skipCache,
  table,
}: TranslationRunPayloadArgs): Record<string, unknown> {
  return {
    text,
    source,
    targets,
    scope,
    ...(lane && lane !== 'all' ? { lane } : {}),
    ...(manualLocked || engine !== globalEngine ? { retryEngine: engine } : {}),
    ...(allowFallback ? {} : { allowFallback: false }),
    ...(skipCache ? { skipCache: true } : {}),
    ...(table ? { table } : {}),
  };
}

export interface SlotEvaluation {
  index: 0 | 1;
  cfg: SlotRunConfig;
  allowFallback: boolean;
  unsupported: 'source' | 'target' | null;
  cached: CachedTranslationVariant | undefined;
}

export type TranslationDispatchMode = 'resolved' | 'batch' | 'split';

export interface SlotDispatchPlan {
  evaluations: [SlotEvaluation, SlotEvaluation];
  missing: SlotEvaluation[];
  mode: TranslationDispatchMode;
}

export function evaluateTranslationSlots({
  slotConfigs,
  sourceLanguage,
  targetLanguages,
  text,
  globalAutoFallback,
  appleAvailable,
  variantCache,
  scope,
}: {
  slotConfigs: readonly [SlotRunConfig, SlotRunConfig];
  sourceLanguage: string;
  targetLanguages: readonly [string, string];
  text: string;
  globalAutoFallback: boolean;
  appleAvailable: boolean;
  variantCache: TranslationVariantCache;
  scope?: string;
}): SlotDispatchPlan {
  const evaluations = ([0, 1] as const).map((index): SlotEvaluation => {
    const cfg = slotConfigs[index];
    const allowFallback = !cfg.manualLocked && globalAutoFallback;
    const unsupported = unsupportedLanguageReason(
      cfg.engine,
      allowFallback,
      appleAvailable,
      sourceLanguage,
      targetLanguages[index],
    );
    const cached = unsupported
      ? undefined
      : lookupCachedTranslationVariant(
        variantCache,
        cfg.engine,
        allowFallback,
        appleAvailable,
        sourceLanguage,
        targetLanguages[index],
        text,
        scope,
      );
    return { index, cfg, allowFallback, unsupported, cached };
  }) as [SlotEvaluation, SlotEvaluation];

  const missing = evaluations.filter((item) => !item.unsupported && !item.cached);
  let mode: TranslationDispatchMode = 'split';
  if (missing.length === 0) {
    mode = 'resolved';
  } else if (
    missing.length === 2
    && missing[0].cfg.engine === missing[1].cfg.engine
    && missing[0].allowFallback === missing[1].allowFallback
  ) {
    mode = 'batch';
  }

  return { evaluations, missing, mode };
}

export interface SingleSlotRunResolution {
  ok: boolean;
  actualEngine: Engine | null;
  translatedText: string;
  error: string | null;
  lastFailedEngine: Engine | null;
  cacheEntry: CachedTranslationVariant | null;
  resolvedSource: string | null;
  shouldUpdateDetected: boolean;
}

function normalizeDetectedSource(sourceLanguage: string): string | null {
  return sourceLanguage === 'auto' ? null : sourceLanguage;
}

const UNMATCHED_BATCH_SLOT: BatchSlotOutcome = {
  matched: false,
  ok: false,
  actualEngine: null,
  translatedText: '',
  error: null,
  lastFailedEngine: null,
  cacheEntry: null,
};

export function resolveSingleSlotRunResult(
  result: TranslationRunResult,
  {
    requestedEngine,
    sourceLanguage,
    preserveDetected,
    currentDetectedSource,
    failedFallbackText,
  }: {
    requestedEngine: Engine;
    sourceLanguage: string;
    preserveDetected?: boolean;
    currentDetectedSource: string | null;
    failedFallbackText: string;
  },
): SingleSlotRunResolution {
  const isPartial = 'partial' in result;
  const translatedText = (isPartial ? result.partial.translations[0] : result.translations[0]) ?? '';
  const slotError = isPartial ? (result.partial.errors[0] ?? null) : null;
  const actualEngine = isPartial
    ? (result.partial.targetEngines?.[0] ?? requestedEngine)
    : (result.translation.targetEngines?.[0] ?? result.translation.engine ?? requestedEngine);

  if (isPartial && (slotError || !translatedText)) {
    return {
      ok: false,
      actualEngine: null,
      translatedText: '',
      error: slotError ?? failedFallbackText,
      lastFailedEngine: requestedEngine,
      cacheEntry: null,
      resolvedSource: null,
      shouldUpdateDetected: false,
    };
  }

  const rawSource = isPartial ? result.partial.sourceLanguage : result.sourceLanguage;
  const resolvedSource = normalizeDetectedSource(rawSource);
  return {
    ok: true,
    actualEngine,
    translatedText,
    error: null,
    lastFailedEngine: null,
    cacheEntry: translatedText
      ? {
        translatedText,
        actualEngine,
        resolvedSource: rawSource,
        detections: isPartial ? [] : result.translation.detections,
      }
      : null,
    resolvedSource,
    shouldUpdateDetected: sourceLanguage === 'auto' && Boolean(resolvedSource) && (!preserveDetected || !currentDetectedSource),
  };
}

export interface BatchSlotOutcome {
  matched: boolean;
  ok: boolean;
  actualEngine: Engine | null;
  translatedText: string;
  error: string | null;
  lastFailedEngine: Engine | null;
  cacheEntry: CachedTranslationVariant | null;
}

export interface BatchRunResolution {
  slotOutcomes: [BatchSlotOutcome, BatchSlotOutcome];
  firstSuccessEngine: Engine | null;
  resolvedSource: string | null;
  shouldUpdateDetection: boolean;
}

export function resolveBatchRunResult(
  result: TranslationRunResult,
  {
    batchEngine,
    matchedSlots,
    currentDetectedSource,
    failedFallbackText,
  }: {
    batchEngine: Engine;
    matchedSlots: readonly [boolean, boolean];
    currentDetectedSource: string | null;
    failedFallbackText: string;
  },
): BatchRunResolution {
  const anyMatched = matchedSlots[0] || matchedSlots[1];
  const anySuperseded = !matchedSlots[0] || !matchedSlots[1];
  const shouldUpdateDetection = anyMatched && (!anySuperseded || !currentDetectedSource);
  const isPartial = 'partial' in result;
  const rawSource = isPartial ? result.partial.sourceLanguage : result.sourceLanguage;
  const detections = isPartial ? [] : result.translation.detections;
  let firstSuccessEngine: Engine | null = null;

  const slotOutcomes = ([0, 1] as const).map((index): BatchSlotOutcome => {
    if (!matchedSlots[index]) return UNMATCHED_BATCH_SLOT;
    const translatedText = (isPartial ? result.partial.translations[index] : result.translations[index]) ?? '';
    const slotError = isPartial ? (result.partial.errors[index] ?? null) : null;
    const actualEngine = isPartial
      ? (result.partial.targetEngines?.[index] ?? batchEngine)
      : (result.translation.targetEngines?.[index] ?? result.translation.engine ?? batchEngine);

    if (isPartial && (slotError || !translatedText)) {
      return {
        matched: true,
        ok: false,
        actualEngine: null,
        translatedText: '',
        error: slotError ?? failedFallbackText,
        lastFailedEngine: batchEngine,
        cacheEntry: null,
      };
    }

    if (translatedText && !firstSuccessEngine) {
      firstSuccessEngine = actualEngine;
    }
    return {
      matched: true,
      ok: true,
      actualEngine,
      translatedText,
      error: null,
      lastFailedEngine: null,
      cacheEntry: translatedText
        ? {
          translatedText,
          actualEngine,
          resolvedSource: rawSource,
          detections,
        }
        : null,
    };
  }) as [BatchSlotOutcome, BatchSlotOutcome];

  return {
    slotOutcomes,
    firstSuccessEngine,
    resolvedSource: normalizeDetectedSource(rawSource),
    shouldUpdateDetection,
  };
}

export function resolveSmartTargetTab(
  detected: string | null,
  sourceLanguage: string,
  primaryLanguage: string,
  secondaryLanguage: string,
  userPicked: boolean,
): 'primary' | 'secondary' | null {
  if (userPicked || sourceLanguage !== 'auto' || !detected) return null;
  if (detected === 'auto' || detected === 'und' || detected === 'mul') return null;
  if (detected === primaryLanguage && detected !== secondaryLanguage) return 'secondary';
  if (detected === secondaryLanguage && detected !== primaryLanguage) return 'primary';
  return null;
}

export interface LanguageChangePlan {
  changed: boolean;
  swapped: boolean;
  next: LanguageTriple;
  canPersist: boolean;
  patch: Record<string, string>;
}

const LANGUAGE_PATCH_KEYS: Readonly<Record<LanguageSideKey, string>> = {
  source: 'sourceLanguage',
  primary: 'primaryLanguage',
  secondary: 'secondaryLanguage',
};

export function computeLanguageChange({
  current,
  side,
  value,
  globalEngine,
}: {
  current: LanguageTriple;
  side: LanguageSideKey;
  value: string;
  globalEngine: Engine;
}): LanguageChangePlan {
  if (current[side] === value) {
    return { changed: false, swapped: false, next: current, canPersist: false, patch: {} };
  }
  const swapped = (side === 'primary' && value === current.secondary)
    || (side === 'secondary' && value === current.primary);
  const next: LanguageTriple = swapped
    ? { source: current.source, primary: current.secondary, secondary: current.primary }
    : { ...current, [side]: value };
  const persistSide = side === 'source' ? 'source' : 'target';
  const canPersist = value === 'auto' || supportsLanguage(globalEngine, persistSide, value);
  const patch: Record<string, string> = { [LANGUAGE_PATCH_KEYS[side]]: value };
  return { changed: true, swapped, next, canPersist, patch };
}

export function adjustPendingLanguageCounters(
  counters: PendingLanguageCounters,
  side: LanguageSideKey,
  swapped: boolean,
  delta: 1 | -1,
): void {
  if (swapped) {
    counters.primary = Math.max(0, counters.primary + delta);
    counters.secondary = Math.max(0, counters.secondary + delta);
  } else {
    counters[side] = Math.max(0, counters[side] + delta);
  }
}

export type SyncedPreferenceSlice = Pick<TranslationPreferences, 'sourceLanguage' | 'primaryLanguage' | 'secondaryLanguage'> & {
  autoFallback?: boolean;
};

export interface PendingLanguageCounters {
  source: number;
  primary: number;
  secondary: number;
}

export interface PreferenceSyncPlan {
  hasChanges: boolean;
  languagesChanged: boolean;
  sourceChanged: boolean;
  primaryChanged: boolean;
  secondaryChanged: boolean;
  autoFallbackChanged: boolean;
  next: LanguageTriple;
  nextAutoFallback: boolean;
  primaryNeedsRun: boolean;
  secondaryNeedsRun: boolean;
}

export function computePreferenceSync({
  current,
  previous,
  incoming,
  pendingInFlight,
  slots,
}: {
  current: LanguageTriple;
  previous: SyncedPreferenceSlice;
  incoming: TranslationPreferences;
  pendingInFlight?: PendingLanguageCounters;
  slots: readonly [TargetSlotState, TargetSlotState];
}): PreferenceSyncPlan {
  const prevAutoFallback = previous.autoFallback ?? true;
  const nextAutoFallback = incoming.autoFallback ?? true;
  const autoFallbackChanged = prevAutoFallback !== nextAutoFallback;
  const resolveSide = (side: LanguageSideKey, nextVal: string, prevVal: string) => {
    if (nextVal === prevVal) return current[side];
    if (pendingInFlight && pendingInFlight[side] > 0 && nextVal !== current[side]) return current[side];
    return nextVal;
  };
  const next: LanguageTriple = {
    source: resolveSide('source', incoming.sourceLanguage, previous.sourceLanguage),
    primary: resolveSide('primary', incoming.primaryLanguage, previous.primaryLanguage),
    secondary: resolveSide('secondary', incoming.secondaryLanguage, previous.secondaryLanguage),
  };
  const sourceChanged = next.source !== current.source;
  const primaryChanged = next.primary !== current.primary;
  const secondaryChanged = next.secondary !== current.secondary;
  const languagesChanged = sourceChanged || primaryChanged || secondaryChanged;
  const hasChanges = languagesChanged || autoFallbackChanged;
  const primaryNeedsRun = primaryChanged || (autoFallbackChanged && slotNeedsAutoFallbackReeval(slots[0], nextAutoFallback));
  const secondaryNeedsRun = secondaryChanged || (autoFallbackChanged && slotNeedsAutoFallbackReeval(slots[1], nextAutoFallback));
  return {
    hasChanges,
    languagesChanged,
    sourceChanged,
    primaryChanged,
    secondaryChanged,
    autoFallbackChanged,
    next,
    nextAutoFallback,
    primaryNeedsRun,
    secondaryNeedsRun,
  };
}

export interface SerializedQueue {
  enqueue: <T>(task: () => Promise<T>) => Promise<T>;
}

/**
 * Runs async tasks strictly one after another without letting a rejected task poison later work.
 */
export function createSerializedQueue(): SerializedQueue {
  let tail: Promise<unknown> | null = null;
  return {
    enqueue<T>(task: () => Promise<T>): Promise<T> {
      const prev = tail ?? Promise.resolve();
      const run = prev.then(() => task(), () => task());
      const marker = run.then(() => undefined, () => undefined);
      tail = marker;
      void marker.finally(() => {
        if (tail === marker) tail = null;
      });
      return run;
    },
  };
}
