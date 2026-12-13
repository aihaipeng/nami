import { describe, expect, it } from 'vitest';
import { createTargetSlot, TranslationVariantCache } from './translationCache';
import {
  buildTranslationRunPayload,
  computeLanguageChange,
  computePreferenceSync,
  createSerializedQueue,
  evaluateTranslationSlots,
  resolveBatchRunResult,
  resolveSingleSlotRunResult,
  resolveSmartTargetTab,
} from './translationPipeline';
import type { TranslationPreferences } from './contracts';
import { defaultTranslationShortcuts } from './shortcuts';

function makePrefs(overrides: Partial<TranslationPreferences> = {}): TranslationPreferences {
  return {
    engine: 'edge',
    autoFallback: true,
    sourceLanguage: 'auto',
    primaryLanguage: 'en',
    secondaryLanguage: 'zh-CN',
    proxyUrl: '',
    proxyEnabled: false,
    quickTranslateEnabled: true,
    autofillSelectedText: true,
    shortcuts: defaultTranslationShortcuts('meta'),
    disabledShortcuts: [],
    ...overrides,
  };
}

describe('translationPipeline', () => {
  it('builds canonical translation_run payloads omitting default fields', () => {
    expect(buildTranslationRunPayload({
      text: 'Hello',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'standalone',
      lane: 'all',
      engine: 'edge',
      globalEngine: 'edge',
      manualLocked: false,
      allowFallback: true,
    })).toEqual({
      text: 'Hello',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'standalone',
    });

    expect(buildTranslationRunPayload({
      text: 'Hello',
      source: 'en',
      targets: ['ja'],
      scope: 'clipboard',
      lane: 'secondary',
      engine: 'google',
      globalEngine: 'edge',
      manualLocked: true,
      allowFallback: false,
      skipCache: true,
    })).toEqual({
      text: 'Hello',
      source: 'en',
      targets: ['ja'],
      scope: 'clipboard',
      lane: 'secondary',
      retryEngine: 'google',
      allowFallback: false,
      skipCache: true,
    });

    expect(buildTranslationRunPayload({
      text: 'Plan,Price,Limit\nStarter,$9,50 GB',
      source: 'auto',
      targets: ['zh-CN', 'ja'],
      scope: 'clipboard',
      lane: 'all',
      engine: 'edge',
      globalEngine: 'edge',
      manualLocked: false,
      allowFallback: true,
      table: {
        format: 'csv',
        rows: [
          ['Plan', 'Price', 'Limit'],
          ['Starter', '$9', '50 GB'],
        ],
      },
    })).toEqual({
      text: 'Plan,Price,Limit\nStarter,$9,50 GB',
      source: 'auto',
      targets: ['zh-CN', 'ja'],
      scope: 'clipboard',
      table: {
        format: 'csv',
        rows: [
          ['Plan', 'Price', 'Limit'],
          ['Starter', '$9', '50 GB'],
        ],
      },
    });
  });

  it('plans resolved, batch, and split dispatch modes accurately', () => {
    const cache = new TranslationVariantCache();
    cache.set('auto', 'en', 'Hello', {
      translatedText: 'Hello',
      actualEngine: 'edge',
      resolvedSource: 'en',
      detections: [],
    }, 'rec-1');

    const split = evaluateTranslationSlots({
      slotConfigs: [
        { engine: 'edge', manualLocked: false },
        { engine: 'edge', manualLocked: false },
      ],
      sourceLanguage: 'auto',
      targetLanguages: ['en', 'zh-CN'],
      text: 'Hello',
      globalAutoFallback: true,
      appleAvailable: false,
      variantCache: cache,
      scope: 'rec-1',
    });
    expect(split.mode).toBe('split');
    expect(split.evaluations[0].cached?.translatedText).toBe('Hello');
    expect(split.evaluations[1].cached).toBeUndefined();

    const batch = evaluateTranslationSlots({
      slotConfigs: [
        { engine: 'edge', manualLocked: false },
        { engine: 'edge', manualLocked: false },
      ],
      sourceLanguage: 'auto',
      targetLanguages: ['fr', 'de'],
      text: 'Hello',
      globalAutoFallback: true,
      appleAvailable: false,
      variantCache: cache,
      scope: 'rec-1',
    });
    expect(batch.mode).toBe('batch');
    expect(batch.missing).toHaveLength(2);

    cache.set('auto', 'zh-CN', 'Hello', {
      translatedText: '你好',
      actualEngine: 'edge',
      resolvedSource: 'en',
      detections: [],
    }, 'rec-1');
    const resolved = evaluateTranslationSlots({
      slotConfigs: [
        { engine: 'edge', manualLocked: false },
        { engine: 'edge', manualLocked: false },
      ],
      sourceLanguage: 'auto',
      targetLanguages: ['en', 'zh-CN'],
      text: 'Hello',
      globalAutoFallback: true,
      appleAvailable: false,
      variantCache: cache,
      scope: 'rec-1',
    });
    expect(resolved.mode).toBe('resolved');
    expect(resolved.missing).toHaveLength(0);
  });

  it('resolves single-slot and batch outputs with localized fallback error and superseded slot guards', () => {
    const failedSingle = resolveSingleSlotRunResult(
      { partial: { id: 'p-1', translations: [''], sourceLanguage: 'en', errors: [null] } },
      {
        requestedEngine: 'edge',
        sourceLanguage: 'auto',
        currentDetectedSource: null,
        failedFallbackText: '翻译失败',
      },
    );
    expect(failedSingle.ok).toBe(false);
    expect(failedSingle.error).toBe('翻译失败');
    expect(failedSingle.lastFailedEngine).toBe('edge');

    const supersededBatch = resolveBatchRunResult(
      {
        id: 'b-1',
        text: 'Bonjour',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['zh-CN', 'ja'],
        translations: ['你好', 'こんにちは'],
      },
      {
        batchEngine: 'edge',
        matchedSlots: [true, false],
        currentDetectedSource: 'fr',
        failedFallbackText: '翻译失败',
      },
    );
    expect(supersededBatch.shouldUpdateDetection).toBe(false);
    expect(supersededBatch.slotOutcomes[0].matched).toBe(true);
    expect(supersededBatch.slotOutcomes[1].matched).toBe(false);
  });

  it('smart-selects the opposite target tab only when auto-detected and not manually picked', () => {
    expect(resolveSmartTargetTab('en', 'auto', 'en', 'zh-CN', false)).toBe('secondary');
    expect(resolveSmartTargetTab('zh-CN', 'auto', 'en', 'zh-CN', false)).toBe('primary');
    expect(resolveSmartTargetTab('ja', 'auto', 'en', 'zh-CN', false)).toBeNull();
    expect(resolveSmartTargetTab('en', 'auto', 'en', 'en', false)).toBeNull();
    expect(resolveSmartTargetTab('en', 'auto', 'en', 'zh-CN', true)).toBeNull();
    expect(resolveSmartTargetTab('en', 'en', 'en', 'zh-CN', false)).toBeNull();
    expect(resolveSmartTargetTab('und', 'auto', 'en', 'zh-CN', false)).toBeNull();
  });

  it('computes language swaps and preference sync with pendingInFlight anti-bounce', () => {
    const swapped = computeLanguageChange({
      current: { source: 'auto', primary: 'en', secondary: 'zh-CN' },
      side: 'primary',
      value: 'zh-CN',
      globalEngine: 'edge',
    });
    expect(swapped.changed).toBe(true);
    expect(swapped.swapped).toBe(true);
    expect(swapped.next).toEqual({ source: 'auto', primary: 'zh-CN', secondary: 'en' });
    expect(swapped.canPersist).toBe(true);
    expect(swapped.patch).toEqual({ primaryLanguage: 'zh-CN' });

    const slots: [ReturnType<typeof createTargetSlot>, ReturnType<typeof createTargetSlot>] = [
      { ...createTargetSlot('ja', 'edge'), actualEngine: 'google', text: 'Fallback' },
      { ...createTargetSlot('zh-CN', 'edge'), actualEngine: 'edge', text: 'Direct' },
    ];
    const sync = computePreferenceSync({
      current: { source: 'auto', primary: 'ja', secondary: 'zh-CN' },
      previous: { sourceLanguage: 'auto', primaryLanguage: 'en', secondaryLanguage: 'zh-CN', autoFallback: true },
      incoming: makePrefs({ primaryLanguage: 'fr', autoFallback: false }),
      pendingInFlight: { source: 0, primary: 1, secondary: 0 },
      slots,
    });
    // In-flight primary counter blocks stale incoming 'fr', while autoFallback OFF re-evaluates fallback slot 0 only.
    expect(sync.next.primary).toBe('ja');
    expect(sync.primaryChanged).toBe(false);
    expect(sync.autoFallbackChanged).toBe(true);
    expect(sync.primaryNeedsRun).toBe(true);
    expect(sync.secondaryNeedsRun).toBe(false);
  });

  it('serializes async tasks strictly and recovers after rejection', async () => {
    const queue = createSerializedQueue();
    const order: string[] = [];
    let releaseFirst!: () => void;

    const first = queue.enqueue(() => new Promise<string>((resolve) => {
      order.push('start-1');
      releaseFirst = () => {
        order.push('end-1');
        resolve('one');
      };
    }));
    const second = queue.enqueue(async () => {
      order.push('run-2');
      throw new Error('boom');
    });
    const third = queue.enqueue(async () => {
      order.push('run-3');
      return 'three';
    });

    await Promise.resolve();
    expect(order).toEqual(['start-1']);
    releaseFirst();

    await expect(first).resolves.toBe('one');
    await expect(second).rejects.toThrow('boom');
    await expect(third).resolves.toBe('three');
    expect(order).toEqual(['start-1', 'end-1', 'run-2', 'run-3']);
  });
});
