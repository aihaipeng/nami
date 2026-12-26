// @vitest-environment jsdom
import { renderHook, act } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { DEFAULT_SMART_VIEWS, resolveSmartViews, smartViewsSignature } from '../shared/smartViews';
import { analyzeDetailText } from './smartDetail';
import {
  MAX_DETAIL_ANALYSIS_CACHE_BYTES,
  MAX_DETAIL_ANALYSIS_CACHE_ENTRIES,
  useDetailRecordCaches,
} from './useDetailRecordCaches';

describe('useDetailRecordCaches detail analysis cache', () => {
  it('reuses cached analysis across record switches and invalidates on text/config change or clear', () => {
    const { result } = renderHook(() => useDetailRecordCaches());
    const markdown = '# Release Notes\n\n## Changes\n\n- Added cache tiering\n- Improved detail lookup\n\n```ts\nconst ok = true;\n```';
    const computeA = vi.fn(() => analyzeDetailText('{"alpha":1}'));
    const computeB = vi.fn(() => analyzeDetailText(markdown));

    const firstA = result.current.getOrComputeDetailAnalysis('rec-a', 'macos:111', '{"alpha":1}', computeA);
    const firstB = result.current.getOrComputeDetailAnalysis('rec-b', 'macos:111', markdown, computeB);
    const secondA = result.current.getOrComputeDetailAnalysis('rec-a', 'macos:111', '{"alpha":1}', computeA);

    expect(computeA).toHaveBeenCalledTimes(1);
    expect(computeB).toHaveBeenCalledTimes(1);
    expect(secondA).toBe(firstA);
    expect(firstB.smart?.kind).toBe('markdown');

    // Different smartViews/platform signature replaces in place without leaking stale slots.
    const toggledA = result.current.getOrComputeDetailAnalysis('rec-a', 'macos:000', '{"alpha":1}', computeA);
    expect(computeA).toHaveBeenCalledTimes(2);
    expect(toggledA).toEqual(firstA);

    // Edited record text invalidates stale entry even with same recordId and configKey.
    const editedCompute = vi.fn(() => analyzeDetailText('{"alpha":2}'));
    result.current.getOrComputeDetailAnalysis('rec-a', 'macos:000', '{"alpha":2}', editedCompute);
    expect(editedCompute).toHaveBeenCalledTimes(1);

    // Record invalidation and transient clear drop cached analysis.
    act(() => {
      result.current.invalidateRecordCaches('rec-b');
    });
    result.current.getOrComputeDetailAnalysis('rec-b', 'macos:111', markdown, computeB);
    expect(computeB).toHaveBeenCalledTimes(2);

    act(() => {
      result.current.clearTransientDetailCaches();
    });
    result.current.getOrComputeDetailAnalysis('rec-b', 'macos:111', markdown, computeB);
    expect(computeB).toHaveBeenCalledTimes(3);
  });

  it('enforces LRU promotion, entry count, cumulative byte budget, and in-place config replacement', () => {
    const { result } = renderHook(() => useDetailRecordCaches());

    // Fill exactly MAX_DETAIL_ANALYSIS_CACHE_ENTRIES items (rec-0..rec-15).
    for (let i = 0; i < MAX_DETAIL_ANALYSIS_CACHE_ENTRIES; i += 1) {
      const text = `{"index":${i}}`;
      result.current.getOrComputeDetailAnalysis(`rec-${i}`, 'macos:1', text, () => analyzeDetailText(text));
    }

    // Touch rec-0 to promote it to MRU, then insert rec-16 -> rec-1 (LRU) is evicted while rec-0 survives.
    const hitZero = vi.fn(() => analyzeDetailText('{"index":0}'));
    result.current.getOrComputeDetailAnalysis('rec-0', 'macos:1', '{"index":0}', hitZero);
    expect(hitZero).not.toHaveBeenCalled();

    result.current.getOrComputeDetailAnalysis('rec-16', 'macos:1', '{"index":16}', () => analyzeDetailText('{"index":16}'));

    const checkZero = vi.fn(() => analyzeDetailText('{"index":0}'));
    result.current.getOrComputeDetailAnalysis('rec-0', 'macos:1', '{"index":0}', checkZero);
    expect(checkZero).not.toHaveBeenCalled();

    const checkOne = vi.fn(() => analyzeDetailText('{"index":1}'));
    result.current.getOrComputeDetailAnalysis('rec-1', 'macos:1', '{"index":1}', checkOne);
    expect(checkOne).toHaveBeenCalledTimes(1);

    // Toggling configKey on rec-0 replaces in place and never evicts other records.
    for (let toggle = 0; toggle < MAX_DETAIL_ANALYSIS_CACHE_ENTRIES; toggle += 1) {
      result.current.getOrComputeDetailAnalysis('rec-0', `macos:cfg-${toggle}`, '{"index":0}', () => analyzeDetailText('{"index":0}'));
    }
    const checkSixteen = vi.fn(() => analyzeDetailText('{"index":16}'));
    result.current.getOrComputeDetailAnalysis('rec-16', 'macos:1', '{"index":16}', checkSixteen);
    expect(checkSixteen).not.toHaveBeenCalled();

    // Oversized text exceeding byte budget is computed on demand without evicting existing bounded entries.
    const huge = 'x'.repeat(Math.ceil(MAX_DETAIL_ANALYSIS_CACHE_BYTES / 2) + 64);
    const computeHuge = vi.fn(() => analyzeDetailText(huge));
    result.current.getOrComputeDetailAnalysis('rec-huge', 'macos:1', huge, computeHuge);
    result.current.getOrComputeDetailAnalysis('rec-huge', 'macos:1', huge, computeHuge);
    expect(computeHuge).toHaveBeenCalledTimes(2);
    const checkSixteenAfterHuge = vi.fn(() => analyzeDetailText('{"index":16}'));
    result.current.getOrComputeDetailAnalysis('rec-16', 'macos:1', '{"index":16}', checkSixteenAfterHuge);
    expect(checkSixteenAfterHuge).not.toHaveBeenCalled();

    // Cumulative byte budget (< MAX_DETAIL_ANALYSIS_CACHE_ENTRIES entries) evicts oldest large entries.
    act(() => {
      result.current.clearTransientDetailCaches();
    });
    const chunkA = 'a'.repeat(120_000); // ~240 KB UTF-16
    const chunkB = 'b'.repeat(120_000); // ~240 KB UTF-16 (total ~480 KB <= 512 KB)
    const chunkC = 'c'.repeat(120_000); // ~240 KB UTF-16 (forces eviction of chunkA)
    result.current.getOrComputeDetailAnalysis('big-a', 'macos:1', chunkA, () => analyzeDetailText(chunkA));
    result.current.getOrComputeDetailAnalysis('big-b', 'macos:1', chunkB, () => analyzeDetailText(chunkB));
    result.current.getOrComputeDetailAnalysis('big-c', 'macos:1', chunkC, () => analyzeDetailText(chunkC));

    const recomputeBigA = vi.fn(() => analyzeDetailText(chunkA));
    const checkBigB = vi.fn(() => analyzeDetailText(chunkB));
    result.current.getOrComputeDetailAnalysis('big-b', 'macos:1', chunkB, checkBigB);
    expect(checkBigB).not.toHaveBeenCalled();
    result.current.getOrComputeDetailAnalysis('big-a', 'macos:1', chunkA, recomputeBigA);
    expect(recomputeBigA).toHaveBeenCalledTimes(1);
  });

  it('produces deterministic smartViewsSignature sensitive to any flag toggle', () => {
    const base = resolveSmartViews(DEFAULT_SMART_VIEWS);
    const sigBase = smartViewsSignature(base);
    expect(sigBase).toBe(smartViewsSignature(resolveSmartViews({ ...DEFAULT_SMART_VIEWS })));
    const toggledJson = smartViewsSignature(resolveSmartViews({ ...DEFAULT_SMART_VIEWS, json: false }));
    const toggledGroup = smartViewsSignature(resolveSmartViews({ ...DEFAULT_SMART_VIEWS, devDebugging: false }));
    expect(toggledJson).not.toBe(sigBase);
    expect(toggledGroup).not.toBe(sigBase);
    expect(toggledJson).not.toBe(toggledGroup);
  });
});
