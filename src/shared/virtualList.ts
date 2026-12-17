export const VIRTUALIZE_THRESHOLD = 24;
export const DEFAULT_ROW_HEIGHT = 34;
export const VIRTUAL_OVERSCAN_PX = 160;
export const VIRTUAL_OVERSCAN_ROWS = 2;
export const ROW_GAP_PX = 2;

export interface VirtualWindowParams {
  ids: readonly string[];
  heights: ReadonlyMap<string, number>;
  offsets?: Float64Array | null;
  fallbackHeight?: number;
  estimatedHeights?: readonly number[] | ((index: number) => number);
  scrollTop: number;
  viewportHeight: number;
  threshold?: number;
  overscanPx?: number;
  overscanRows?: number;
}

export interface VirtualScrollRange {
  totalCount: number;
  windowStartIndex: number;
  hasMore: boolean;
  hasNewer: boolean;
  onJumpToIndex?: (index: number) => void;
}

export interface GlobalScrollbarParams {
  top: number;
  height: number;
  content: number;
  track: number;
  pinnedOffset: number;
  overflow: boolean;
  offsets?: Float64Array | null;
  virtualRange?: VirtualScrollRange;
}

export interface GlobalScrollbarMetrics {
  useGlobal: boolean;
  thumbSize: number;
  translateY: number;
  max: number;
  now: number;
  maxGlobalRow: number;
  aboveCount: number;
  localMaxTopIndex: number;
  loadedCount: number;
  totalLogicalRows: number;
}

export interface VirtualWindow {
  virtualized: boolean;
  start: number;
  end: number;
  visibleStart: number;
  paddingTop: number;
  paddingBottom: number;
  totalHeight: number;
}

export function averageRowHeight(heights: ReadonlyMap<string, number>, fallback = DEFAULT_ROW_HEIGHT): number {
  if (heights.size === 0) return fallback;
  let sum = 0;
  let count = 0;
  for (const value of heights.values()) {
    if (value > 0 && Number.isFinite(value)) {
      sum += value;
      count += 1;
    }
  }
  if (count === 0) return fallback;
  return Math.min(240, Math.max(28, Math.round(sum / count)));
}

export function buildOffsets(
  ids: readonly string[],
  heights: ReadonlyMap<string, number>,
  fallbackHeight = DEFAULT_ROW_HEIGHT,
  estimatedHeights?: readonly number[] | ((index: number) => number),
): Float64Array {
  const offsets = new Float64Array(ids.length + 1);
  let cursor = 0;
  const isFn = typeof estimatedHeights === 'function';
  for (let i = 0; i < ids.length; i += 1) {
    offsets[i] = cursor;
    const height = heights.get(ids[i]);
    if (height && height > 0) {
      cursor += height;
    } else if (estimatedHeights) {
      const estimated = isFn ? estimatedHeights(i) : estimatedHeights[i];
      cursor += estimated && estimated > 0 && Number.isFinite(estimated) ? estimated : fallbackHeight;
    } else {
      cursor += fallbackHeight;
    }
  }
  offsets[ids.length] = cursor;
  return offsets;
}

export function findIndexAtOffset(offsets: Float64Array, target: number): number {
  const count = offsets.length - 1;
  if (count <= 0) return 0;
  if (target <= 0) return 0;
  if (target >= offsets[count]) return count - 1;
  let low = 0;
  let high = count - 1;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (offsets[mid + 1] <= target) low = mid + 1;
    else high = mid;
  }
  return low;
}

export function offsetToFractionalIndex(offsets: Float64Array, target: number): number {
  const count = offsets.length - 1;
  if (count <= 0 || target <= 0) return 0;
  if (target >= offsets[count]) return count;
  const index = findIndexAtOffset(offsets, target);
  const start = offsets[index];
  const span = Math.max(1, offsets[index + 1] - start);
  return Math.min(count, index + Math.max(0, (target - start) / span));
}

export function fractionalIndexToOffset(offsets: Float64Array, fractionalIndex: number): number {
  const count = offsets.length - 1;
  if (count <= 0 || fractionalIndex <= 0) return 0;
  if (fractionalIndex >= count) return offsets[count];
  const index = Math.min(count - 1, Math.floor(fractionalIndex));
  const fraction = fractionalIndex - index;
  const start = offsets[index];
  const span = Math.max(0, offsets[index + 1] - start);
  return start + fraction * span;
}

export function computeGlobalScrollbarMetrics({
  top,
  height,
  content,
  track,
  pinnedOffset,
  overflow,
  offsets,
  virtualRange,
}: GlobalScrollbarParams): GlobalScrollbarMetrics {
  const loadedCount = offsets ? Math.max(0, offsets.length - 1) : 0;
  const useGlobal = Boolean(
    virtualRange
    && !overflow
    && offsets
    && loadedCount > 0
    && (virtualRange.hasMore || virtualRange.hasNewer || virtualRange.totalCount > loadedCount),
  );
  if (!useGlobal || !virtualRange || !offsets) {
    const max = Math.max(0, content - height);
    const thumbSize = Math.min(track, Math.max(24, track * height / Math.max(1, content)));
    const travelRange = Math.max(0, track - thumbSize);
    const translateY = max ? Math.max(0, Math.min(1, top / max)) * travelRange : 0;
    return {
      useGlobal: false,
      thumbSize,
      translateY,
      max: Math.round(max),
      now: Math.round(top),
      maxGlobalRow: Math.round(max),
      aboveCount: 0,
      localMaxTopIndex: 0,
      loadedCount,
      totalLogicalRows: loadedCount,
    };
  }
  const aboveCount = virtualRange.hasNewer ? Math.max(1, virtualRange.windowStartIndex) : 0;
  const belowCount = virtualRange.hasMore ? Math.max(1, virtualRange.totalCount - aboveCount - loadedCount) : 0;
  const totalLogicalRows = Math.max(loadedCount, aboveCount + loadedCount + belowCount);
  const localMaxTop = Math.max(0, content - height);
  const clampedTop = Math.max(0, Math.min(localMaxTop, top));
  const localTopIndex = offsetToFractionalIndex(offsets, Math.max(0, clampedTop - pinnedOffset));
  const localMaxTopIndex = offsetToFractionalIndex(offsets, Math.max(0, localMaxTop - pinnedOffset));
  const globalTopRow = aboveCount + localTopIndex;
  const maxGlobalRow = Math.max(1, aboveCount + localMaxTopIndex + belowCount);
  const avgLoadedRow = Math.max(DEFAULT_ROW_HEIGHT, offsets[loadedCount] / Math.max(1, loadedCount));
  const estTotalContent = Math.max(content, totalLogicalRows * avgLoadedRow);
  const thumbSize = Math.min(track, Math.max(24, track * height / Math.max(1, estTotalContent)));
  const travelRange = Math.max(0, track - thumbSize);
  const progress = Math.max(0, Math.min(1, globalTopRow / maxGlobalRow));
  return {
    useGlobal: true,
    thumbSize,
    translateY: progress * travelRange,
    max: Math.round(maxGlobalRow),
    now: Math.round(globalTopRow),
    maxGlobalRow,
    aboveCount,
    localMaxTopIndex,
    loadedCount,
    totalLogicalRows,
  };
}

export function computeVirtualWindow({
  ids,
  heights,
  offsets: precomputedOffsets,
  fallbackHeight = DEFAULT_ROW_HEIGHT,
  estimatedHeights,
  scrollTop,
  viewportHeight,
  threshold = VIRTUALIZE_THRESHOLD,
  overscanPx = VIRTUAL_OVERSCAN_PX,
  overscanRows = VIRTUAL_OVERSCAN_ROWS,
}: VirtualWindowParams): VirtualWindow {
  if (ids.length <= threshold) {
    return { virtualized: false, start: 0, end: ids.length, visibleStart: 0, paddingTop: 0, paddingBottom: 0, totalHeight: 0 };
  }
  const offsets = precomputedOffsets && precomputedOffsets.length === ids.length + 1
    ? precomputedOffsets
    : buildOffsets(ids, heights, fallbackHeight, estimatedHeights);
  const clampedTop = Math.max(0, scrollTop);
  const topEdge = Math.max(0, clampedTop - overscanPx);
  const bottomEdge = clampedTop + viewportHeight + overscanPx;
  const visibleStart = findIndexAtOffset(offsets, clampedTop);
  const visibleEnd = findIndexAtOffset(offsets, clampedTop + viewportHeight);
  const start = Math.max(0, Math.min(findIndexAtOffset(offsets, topEdge), visibleStart - overscanRows));
  const end = Math.min(ids.length, Math.max(findIndexAtOffset(offsets, bottomEdge) + 1, visibleEnd + 1 + overscanRows));
  const totalHeight = offsets[ids.length];
  return {
    virtualized: true,
    start,
    end,
    visibleStart,
    paddingTop: offsets[start],
    paddingBottom: Math.max(0, totalHeight - offsets[end]),
    totalHeight,
  };
}

export function computeScrollTargetForIndex(
  offsets: Float64Array,
  index: number,
  scrollTop: number,
  viewportHeight: number,
  listOffsetTop = 0,
  margin = 4,
): number | null {
  const count = offsets.length - 1;
  if (index < 0 || index >= count || viewportHeight <= 0) return null;
  const itemTop = listOffsetTop + offsets[index];
  const itemBottom = listOffsetTop + offsets[index + 1];
  if (itemTop < scrollTop + margin) return Math.max(0, itemTop - margin);
  if (itemBottom > scrollTop + viewportHeight - margin) return Math.max(0, itemBottom - viewportHeight + margin);
  return null;
}
