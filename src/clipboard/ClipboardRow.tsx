import { memo, useCallback, type CSSProperties, type DragEvent as ReactDragEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';
import type { ViewProps } from '../App';
import type { MessageKey } from '../shared/i18n';
import { bookmarkColorVar, type BookmarkColorId } from '../shared/bookmarks';
import { cn } from '../lib/utils';
import { HistoryIcon } from '../translation/HistoryIcon';
import { ClipboardMedia } from './ClipboardMedia';
import { ClipboardNotePreview } from './ClipboardNotePreview';
import { ClipboardTextPreview } from './ClipboardTextPreview';
import type { ClipboardRecord, useClipboard } from './useClipboard';

export type QuickHintPlacement = 'replace' | 'overlay';

export function resolveQuickHintPlacement(record: ClipboardRecord): QuickHintPlacement {
  if (record.kind === 'image' && !record.title) return 'overlay';
  return 'replace';
}

export function estimateClipboardRowHeight(record: ClipboardRecord, imageHeight: number): number {
  if (record.title || record.kind === 'files') return 34;
  if (record.kind === 'image') return Math.max(34, imageHeight + 12);
  const text = record.text;
  if (!text) return 34;
  let lines = 1;
  const firstNl = text.indexOf('\n');
  if (firstNl >= 0) {
    lines = text.indexOf('\n', firstNl + 1) >= 0 ? 3 : 2;
  }
  if (lines < 3) {
    if (text.length > 105) lines = 3;
    else if (lines < 2 && text.length > 48) lines = 2;
  }
  return lines === 1 ? 34 : lines === 2 ? 52 : 70;
}

export function resolveClipboardErrorKey(clipboard: ReturnType<typeof useClipboard>): MessageKey {
  if (clipboard.searchError === 'invalidRegex') return 'clipboardSearchInvalidRegex';
  if (clipboard.searchError === 'tooBroad') return 'clipboardSearchTooBroad';
  if (clipboard.searchError === 'timeout') return 'clipboardSearchTimeout';
  if (clipboard.queryError === 'load') return 'clipboardLoadError';
  if (clipboard.captureError) return 'clipboardCaptureError';
  return 'nativeError';
}

export interface ClipboardRowHandlers {
  onFocusRow: (record: ClipboardRecord) => void;
  onBlurRow: (id: string) => void;
  onMouseEnterRow: (event: ReactMouseEvent<HTMLElement>, record: ClipboardRecord) => void;
  onMouseDownRow: (event: ReactMouseEvent<HTMLElement>, id: string) => void;
  onMouseUpRow: (event: ReactMouseEvent<HTMLButtonElement>, id: string) => void;
  onAuxClickRow: (event: ReactMouseEvent<HTMLButtonElement>) => void;
  onMouseMoveRow: (event: ReactMouseEvent<HTMLElement>, record: ClipboardRecord) => void;
  onPointerLeaveRow: (event: ReactPointerEvent<HTMLElement>, id: string) => void;
  onMouseLeaveRow: (id: string) => void;
  onContextMenuRow: (event: ReactMouseEvent<HTMLElement>, id: string) => void;
  onRowRef: (id: string, element: HTMLButtonElement | null) => void;
  onDragStartRow: (event: ReactDragEvent<HTMLButtonElement>, id: string) => void;
  onPointerDownRow: (event: ReactPointerEvent<HTMLButtonElement>, record: ClipboardRecord) => void;
  onClickRow: (id: string) => void;
  onDoubleClickRow: (event: ReactMouseEvent<HTMLButtonElement>, id: string) => void;
}

export const ClipboardRow = memo(function ClipboardRow({
  record,
  tabbable,
  active,
  native,
  visible,
  isTarget,
  isSelected,
  isMenuTarget,
  keyboardCurrent,
  quickKey,
  quickHint,
  revealed,
  draggable,
  reorderable,
  detachedTop,
  bookmarked,
  bookmarkColors,
  imageHeight,
  linkPreviewEnabled,
  imageFilePreviewEnabled,
  primaryModifier,
  platform,
  t,
  handlersRef,
}: {
  record: ClipboardRecord;
  tabbable: boolean;
  active: boolean;
  native: boolean;
  visible: boolean;
  isTarget: boolean;
  isSelected: boolean;
  isMenuTarget: boolean;
  keyboardCurrent: boolean;
  quickKey: string | undefined;
  quickHint: string | undefined;
  revealed: boolean;
  draggable: boolean;
  reorderable: boolean;
  detachedTop?: number;
  bookmarked: boolean;
  bookmarkColors: readonly BookmarkColorId[];
  imageHeight: number;
  linkPreviewEnabled: boolean;
  imageFilePreviewEnabled: boolean;
  primaryModifier: 'meta' | 'control';
  platform: ViewProps['snapshot']['capabilities']['platform'];
  t: ViewProps['t'];
  handlersRef: RefObject<ClipboardRowHandlers>;
}) {
  const kind = record.kind === 'image'
    ? t('clipboardImage')
    : record.kind === 'files'
      ? t('clipboardFiles')
      : t('text');
  const description = [
    record.kind !== 'text' && record.text ? kind : null,
    record.title ? t('rowNoteDescription').replace('{title}', record.title) : null,
    record.isPinned ? t('rowPinnedDescription') : null,
    bookmarked ? t('rowFavoriteDescription') : null,
  ].filter(Boolean).join(', ') || undefined;
  const quickHintPlacement = quickHint === undefined ? undefined : resolveQuickHintPlacement(record);
  const keyShortcutModifier = primaryModifier === 'control' ? 'Control' : 'Meta';
  const handleRowRef = useCallback(
    (element: HTMLButtonElement | null) => handlersRef.current.onRowRef(record.id, element),
    [record.id, handlersRef],
  );
  return <article
    data-record-target={isTarget || undefined}
    data-keyboard-current={keyboardCurrent || undefined}
    onFocus={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) handlersRef.current.onFocusRow(record); }}
    onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) handlersRef.current.onBlurRow(record.id); }}
    data-note-revealed={record.title ? (record.kind !== 'image' && revealed) : undefined}
    onMouseEnter={(event) => handlersRef.current.onMouseEnterRow(event, record)}
    onMouseDown={(event) => handlersRef.current.onMouseDownRow(event, record.id)}
    onMouseMove={(event) => handlersRef.current.onMouseMoveRow(event, record)}
    onPointerLeave={(event) => handlersRef.current.onPointerLeaveRow(event, record.id)}
    onMouseLeave={() => handlersRef.current.onMouseLeaveRow(record.id)}
    onContextMenu={(event) => handlersRef.current.onContextMenuRow(event, record.id)}
    hidden={!visible}
    data-record-id={record.id}
    data-bookmarked={bookmarked || undefined}
    data-quick-hint={quickHintPlacement}
    data-drag-detached={detachedTop !== undefined || undefined}
    style={detachedTop !== undefined
      ? ({ top: detachedTop } as CSSProperties)
      : undefined}
    className={cn('history-row', isSelected && 'selected', isMenuTarget && 'context-target', record.isPinned && 'pinned')}
  >
    <button
      type="button"
      tabIndex={tabbable ? 0 : -1}
      ref={handleRowRef}
      className="history-row-select"
      draggable={draggable && !reorderable}
      onDragStart={(event) => handlersRef.current.onDragStartRow(event, record.id)}
      onPointerDown={reorderable ? (event) => handlersRef.current.onPointerDownRow(event, record) : undefined}
      aria-label={`${t('clipboard')}: ${record.text || kind}`}
      aria-description={description}
      aria-keyshortcuts={quickKey ? `${keyShortcutModifier}+${quickKey}` : undefined}
      aria-current={keyboardCurrent || undefined}
      aria-pressed={isSelected}
      onClick={() => handlersRef.current.onClickRow(record.id)}
      onDoubleClick={(event) => handlersRef.current.onDoubleClickRow(event, record.id)}
      onMouseUp={(event) => handlersRef.current.onMouseUpRow(event, record.id)}
      onAuxClick={(event) => handlersRef.current.onAuxClickRow(event)}
    >
      {record.title
        ? <ClipboardNotePreview record={record} revealed={revealed} native={native} active={active && visible} mediaActive={active} linkPreviewEnabled={linkPreviewEnabled} imageFilePreviewEnabled={imageFilePreviewEnabled} platform={platform} t={t} />
        : record.kind !== 'text'
          ? <ClipboardMedia record={record} native={native} active={active} maxDisplayHeight={imageHeight} imageFilePreviewEnabled={imageFilePreviewEnabled} t={t} />
          : <ClipboardTextPreview layout="list" text={record.text} textSubtype={record.textSubtype} native={native} active={active && visible} linkPreviewEnabled={linkPreviewEnabled} platform={platform} className="history-preview history-text-preview" />}
      {bookmarkColors.length > 0 && <span className="clipboard-row-bookmarks" aria-hidden="true">
        {bookmarkColors.map((color, index) => (
          <span
            key={`${color}-${index}`}
            className="clipboard-row-bookmark"
            style={{ '--row-bookmark-color': bookmarkColorVar(color) } as CSSProperties}
          >
            <HistoryIcon name="bookmark.fill" />
          </span>
        ))}
      </span>}
    </button>
    {quickHint !== undefined && <span className="clipboard-quick-paste-hint" aria-hidden="true">{quickHint}</span>}
  </article>;
});
