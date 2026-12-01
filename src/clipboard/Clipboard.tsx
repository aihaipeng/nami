import { clipboardOpenTarget, mayHaveTextOpenTarget, normalizeTextOpenTargetKind, type TextOpenTargetKind } from './openTarget';
import { focusRecordList, useRecordPointer, useRecordsOpenFocus } from '../shared/recordFocus';
import { memo, useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type DragEvent as ReactDragEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';
import { listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import type { ClipboardResult } from '../shared/contracts';
import { ActivityBeam } from '../shared/ActivityBeam';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { isWindowHoverSuppressed, subscribeWindowMove } from '../shared/windowMoveGuard';
import { RecordToolbar } from '../shared/RecordToolbar';
import { VIRTUALIZE_THRESHOLD } from '../shared/virtualList';
import { useRecordBrowser } from '../shared/useRecordBrowser';
import { historyPreview } from '../shared/recordPreview';
import { cn } from '../lib/utils';
import { RecordHeading } from '../shared/RecordHeading';
import { RecordActions } from '../shared/RecordActions';
import { useClipboard, type ClipboardKind, type ClipboardRecord } from './useClipboard';
import { HistoryList, type HistoryListHandle } from '../shared/HistoryList';
import { dispatchForwardedClipboardKey, type ForwardedClipboardKey } from '../shared/clipboardRightKeys';
import { useClipboardEscape } from '../shared/clipboardEscape';
import { clipboardCategoryArrowDirection, clipboardGlobalBindings, clipboardKeyAction, clipboardPanelShortcuts, clipboardShortcutAvailable, DEFAULT_CLIPBOARD_IMAGE_HEIGHT, DEFAULT_HOVER_PREVIEW_DELAY_MS, isClipboardTranslateLaunchKey, isNonNamiClipboardBrowserKey, normalizeClipboardImageHeight } from '../shared/clipboardShortcuts';
import { translationShortcutEnabled } from '../shared/contracts';
import { commandKeyLabel, editsText, matchesBinding, sameBinding, shortcutActions, type KeyBinding } from '../shared/shortcuts';
import { HistoryFooter } from '../shared/HistoryFooter';
import { clearMediaSessionCache, ClipboardMedia } from './ClipboardMedia';
import { clearNotePreviewCache, ClipboardNotePreview, invalidateNotePreview } from './ClipboardNotePreview';
import { ClipboardTextPreview } from './ClipboardTextPreview';
import { ClipboardDeleteConfirm, markedDeleteDescription } from './ClipboardDeleteConfirm';
import { ClipboardEditor } from './ClipboardEditor';
import { ClipboardMenu } from './ClipboardMenu';
import './clipboard.css';

const clipboardRecordKey = (record: ClipboardRecord) => record.id;

function isQuickPasteModifier(event: KeyboardEvent) {
  return event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.isComposing && event.keyCode !== 229;
}

interface ClipboardRowHandlers {
  onFocusRow: (id: string) => void;
  onMouseEnterRow: (event: ReactMouseEvent<HTMLElement>, record: ClipboardRecord) => void;
  onPointerEnterRow: (event: ReactPointerEvent<HTMLElement>) => void;
  onMouseDownRow: (id: string) => void;
  onMouseMoveRow: (event: ReactMouseEvent<HTMLElement>, record: ClipboardRecord) => void;
  onPointerLeaveRow: (event: ReactPointerEvent<HTMLElement>, id: string) => void;
  onMouseLeaveRow: (id: string) => void;
  onContextMenuRow: (event: ReactMouseEvent<HTMLElement>, id: string) => void;
  onRowRef: (id: string, element: HTMLButtonElement | null) => void;
  onDragStartRow: (event: ReactDragEvent<HTMLButtonElement>, id: string) => void;
  onClickRow: (id: string) => void;
  onProcessRow: (id: string, action: 'translate') => Promise<boolean>;
  onNoteRow: (id: string) => void;
  onUpdateRow: (record: ClipboardRecord, action: 'favorite' | 'pin' | 'delete') => boolean | Promise<boolean>;
}

const ClipboardRow = memo(function ClipboardRow({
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
  translating,
  canTranslate,
  draggable,
  busy,
  deleteBusy,
  imageHeight,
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
  translating: boolean;
  canTranslate: boolean;
  draggable: boolean;
  busy: boolean;
  deleteBusy: boolean;
  imageHeight: number;
  t: ViewProps['t'];
  handlersRef: RefObject<ClipboardRowHandlers>;
}) {
  const media = record.kind !== 'text' && <ClipboardMedia record={record} native={native} active={active} maxDisplayHeight={imageHeight} t={t} />;
  const kind = record.kind === 'image'
    ? t('clipboardImage')
    : record.kind === 'files'
      ? t('clipboardFiles')
      : t('text');
  const description = [
    record.kind !== 'text' && record.text ? kind : null,
    record.title ? t('rowNoteDescription').replace('{title}', record.title) : null,
    record.isPinned ? t('rowPinnedDescription') : null,
    record.isFavorite ? t('rowFavoriteDescription') : null,
  ].filter(Boolean).join(', ') || undefined;
  return <article
    data-record-target={isTarget || undefined}
    data-keyboard-current={keyboardCurrent || undefined}
    onFocus={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) handlersRef.current.onFocusRow(record.id); }}
    data-note-revealed={record.title ? revealed : undefined}
    onMouseEnter={(event) => handlersRef.current.onMouseEnterRow(event, record)}
    onPointerEnter={(event) => handlersRef.current.onPointerEnterRow(event)}
    onMouseDown={() => handlersRef.current.onMouseDownRow(record.id)}
    onMouseMove={(event) => handlersRef.current.onMouseMoveRow(event, record)}
    onPointerLeave={(event) => handlersRef.current.onPointerLeaveRow(event, record.id)}
    onMouseLeave={() => handlersRef.current.onMouseLeaveRow(record.id)}
    onContextMenu={(event) => handlersRef.current.onContextMenuRow(event, record.id)}
    hidden={!visible}
    data-record-id={record.id}
    className={cn('history-row', isSelected && 'selected', isMenuTarget && 'context-target', record.isPinned && 'pinned')}
    style={{ '--history-actions-width': `${99 + 25 * Number(canTranslate)}px` } as CSSProperties}
  >
    <button
      type="button"
      tabIndex={tabbable ? 0 : -1}
      ref={(element) => handlersRef.current.onRowRef(record.id, element)}
      className="history-row-select"
      draggable={draggable}
      onDragStart={(event) => handlersRef.current.onDragStartRow(event, record.id)}
      aria-label={`${t('clipboard')}: ${record.text || kind}`}
      aria-description={description}
      aria-keyshortcuts={quickKey ? `Meta+${quickKey}` : undefined}
      aria-current={keyboardCurrent || undefined}
      aria-pressed={isSelected}
      aria-haspopup="menu"
      onClick={() => handlersRef.current.onClickRow(record.id)}
    >
      <RecordHeading date={record.date} label={kind} sourceApp={record.sourceApp} quickPasteHint={quickHint} />
      {record.title ? <ClipboardNotePreview record={record} revealed={revealed} native={native} media={media} t={t} /> : media ? media : <ClipboardTextPreview text={historyPreview(record.text)} className="history-preview history-text-preview" />}
    </button>
    <RecordActions
      recordId={record.id}
      tabIndex={-1}
      allowMarkedDelete
      t={t}
      native={native}
      favorite={record.isFavorite}
      pinned={record.isPinned}
      deleteLabel={t('deleteClipboard')}
      busy={busy}
      deleteBusy={deleteBusy}
      translateActive={translating}
      onTranslate={canTranslate ? () => handlersRef.current.onProcessRow(record.id, 'translate') : undefined}
      onNote={() => handlersRef.current.onNoteRow(record.id)}
      onUpdate={(action) => handlersRef.current.onUpdateRow(record, action)}
    />
  </article>;
});

export function Clipboard({ t, snapshot, command, native, active = true }: ViewProps & { active?: boolean }) {
  const composing = useRef(false);
  const [session, setSession] = useState(0);
  const [commandHeld, setCommandHeld] = useState(false);
  const [kindFilter, setKindFilter] = useState<ClipboardKind | null>(null);
  const [processing, setProcessing] = useState<string | null>(null);
  const [pastingOcr, setPastingOcr] = useState(false);
  const [revealed, setRevealed] = useState<string | null>(null);
  const [pointerOutside, setPointerOutside] = useState(false);
  const [editing, setEditing] = useState<{ id: string } | null>(null);
  const [resumingCapture, setResumingCapture] = useState(false);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number; seq: number; openTargetKind: TextOpenTargetKind | null } | null>(null);
  const menuSeq = useRef(0);
  const closeMenu = useCallback(() => {
    ++menuSeq.current;
    setMenu(null);
  }, []);
  const [selected, setSelected] = useState<string | null>(null);
  const [pendingDelete, setPendingDelete] = useState<{ record: ClipboardRecord; source: HTMLElement | null; returnToSearch: boolean } | null>(null);
  const [textless, setTextless] = useState<ReadonlySet<string>>(() => new Set());
  const operation = useRef(0);
  const processingRevision = useRef(0);
  const mounted = useRef(true);
  const refocus = useRef<{ id: string; previous: HTMLElement; neighbor?: string } | null>(null);
  const editorReturn = useRef<{ kind: 'row'; id: string } | { kind: 'search' } | null>(null);
  const rowRefs = useRef(new Map<string, HTMLButtonElement>());
  const search = useRef<HTMLInputElement>(null);
  const panel = useRef<HTMLElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const pinnedList = useRef<HTMLDivElement>(null);
  const listHandle = useRef<HistoryListHandle>(null);
  const pendingFocus = useRef<string | null>(null);
  const pendingCategoryFocus = useRef<{ revealActions: boolean; origin: Element | null; scrollToFirst: boolean; syncDetail: boolean } | null>(null);
  const hoverPreviewTimer = useRef<number | null>(null);
  const hoverPreviewTarget = useRef<string | null>(null);
  const hoverPreviewOpening = useRef(false);
  const hoveredRow = useRef<string | null>(null);
  const suppressedHoverRow = useRef<string | null>(null);
  const pendingDetailSelect = useRef<string | null>(null);
  const wasDetailVisible = useRef(snapshot.window.clipboardDetailVisible);
  const hoverPreviewEnabled = Boolean(snapshot.clipboardControls.hoverPreviewEnabled);
  const hoverPreviewDelayMs = snapshot.clipboardControls.hoverPreviewDelayMs ?? DEFAULT_HOVER_PREVIEW_DELAY_MS;
  const cancelHoverPreview = useCallback(() => {
    if (hoverPreviewTimer.current !== null) {
      window.clearTimeout(hoverPreviewTimer.current);
      hoverPreviewTimer.current = null;
    }
    hoverPreviewTarget.current = null;
  }, []);
  const browser = useRecordBrowser(snapshot.window.recordsSession, active, list, () => clipboard.displayReady, () => clipboard.page.records, kindFilter, () => listHandle.current?.syncScroll());
  const { query, setQuery, favoritesOnly, setFavoritesOnly, remember, restoreScroll, clearPosition } = browser;
  const searchOptions = snapshot.clipboardControls.search;
  const searchKey = searchOptions && (searchOptions.mode !== 'exact' || !searchOptions.body || !searchOptions.note || !searchOptions.imageText)
    ? `${searchOptions.mode}:${+searchOptions.body}${+searchOptions.note}${+searchOptions.imageText}` : '';
  const clipboard = useClipboard(native, query, favoritesOnly, () => (list.current?.scrollTop ?? 0) > 0, kindFilter, searchKey, active);
  const records = clipboard.page.records;
  const menuRecord = menu ? records.find((record) => record.id === menu.id) : null;
  const menuOpen = Boolean(menu && menuRecord);
  useEffect(() => {
    if (menu && !menuRecord) closeMenu();
  }, [menu, menuRecord, closeMenu]);
  const textlessImage = (record: ClipboardRecord) => record.kind === 'image' && (record.imageTextEmpty || textless.has(record.id));
  const canTranslateRecord = (record: ClipboardRecord) => record.kind === 'text' ? !!record.text.trim() : record.kind === 'image' && snapshot.capabilities.imageOcr && !textlessImage(record);
  const canShowRowTranslate = (record: ClipboardRecord) => record.kind === 'text' && Boolean(record.text.trim());
  const selection = snapshot.window.clipboardDetailVisible ? snapshot.window.clipboardDetailId : selected;
  const visibleIds = useMemo(() => new Set(records.map(({ id }) => id)), [records]);
  const ordinary = useMemo(() => records.filter((record) => !record.isPinned), [records]);
  const allUnpinned = useMemo(() => clipboard.retainedRecords.filter((record) => !record.isPinned), [clipboard.retainedRecords]);
  const pinned = useMemo(() => records.filter((record) => record.isPinned), [records]);
  const retainedPins = useMemo(() => clipboard.retainedRecords.filter((record) => record.isPinned), [clipboard.retainedRecords]);
  const ordered = useMemo(() => [...pinned, ...ordinary], [pinned, ordinary]);
  const quickPasteCandidates = useMemo(() => ordinary.slice(0, 5), [ordinary]);
  const quickPaste = native && snapshot.capabilities.platform === 'macos' && snapshot.capabilities.autoPaste && !snapshot.storageError;
  const editorBlocked = editing !== null || Boolean(snapshot.window.recordsEditorOpen);
  const menuGate = useRef({ active, blocked: false });
  menuGate.current = { active, blocked: editorBlocked || pendingDelete !== null };
  const showQuickPasteHints = commandHeld && quickPaste;
  const commandHints = commandHeld && !menuOpen && !editorBlocked && !pendingDelete;
  const shortcuts = useMemo(() => clipboardPanelShortcuts(snapshot), [snapshot]);
  const commandLetter = (binding: KeyBinding | null) => {
    if (!binding) return;
    const letter = commandKeyLabel(binding, snapshot.capabilities.platform === 'macos', t);
    if (!letter) return;
    const blocked = shortcuts.some((local) => local.enabled && !local.globalConflict && local.binding && clipboardShortcutAvailable(snapshot, native, local.action) && sameBinding(local.binding, binding));
    return blocked ? undefined : letter;
  };
  const windowShortcut = (action: 'pin' | 'focusSearch' | 'showShortcuts') => {
    const binding = snapshot.translationPreferences.shortcuts[action];
    return commandHints && translationShortcutEnabled(snapshot.translationPreferences, action) ? commandLetter(binding) : undefined;
  };
  const first = useMemo(() => records.find((record) => !record.isPinned) ?? records[0], [records]);
  const targetOnMouseMove = useRecordPointer();
  const detailLocked = snapshot.window.clipboardDetailVisible && snapshot.window.recordsBrowsing === false;
  const activeRecordId = detailLocked
    ? (snapshot.window.clipboardDetailId ?? selected)
    : (selected ?? (snapshot.window.clipboardDetailVisible ? snapshot.window.clipboardDetailId : null));
  const keyboardId = clipboard.displayReady ? (activeRecordId && visibleIds.has(activeRecordId) ? activeRecordId : first?.id) : undefined;
  const hoverPreviewContext = useRef({
    active,
    clipboardVisible: snapshot.window.clipboardVisible,
    detailVisible: snapshot.window.clipboardDetailVisible,
    enabled: hoverPreviewEnabled,
    delayMs: hoverPreviewDelayMs,
    blocked: Boolean(editing || menuOpen || pendingDelete),
    displayReady: clipboard.displayReady,
    visibleIds,
  });
  hoverPreviewContext.current = {
    active,
    clipboardVisible: snapshot.window.clipboardVisible,
    detailVisible: snapshot.window.clipboardDetailVisible,
    enabled: hoverPreviewEnabled,
    delayMs: hoverPreviewDelayMs,
    blocked: Boolean(editing || menuOpen || pendingDelete),
    displayReady: clipboard.displayReady,
    visibleIds,
  };
  const openHoveredDetail = useEffectEvent((recordId: string) => {
    hoverPreviewTimer.current = null;
    hoverPreviewTarget.current = null;
    const ctx = hoverPreviewContext.current;
    if (!ctx.active || !ctx.clipboardVisible || !ctx.enabled || ctx.detailVisible || hoverPreviewOpening.current || ctx.blocked || !ctx.displayReady || !ctx.visibleIds.has(recordId) || hoveredRow.current !== recordId || suppressedHoverRow.current === recordId) return;
    hoverPreviewOpening.current = true;
    void command('records_details_toggle', { recordId }).finally(() => { hoverPreviewOpening.current = false; });
  });
  function scheduleHoverPreview(recordId: string) {
    const ctx = hoverPreviewContext.current;
    if (!ctx.active || !ctx.clipboardVisible || !ctx.enabled || ctx.detailVisible || hoverPreviewOpening.current || ctx.blocked || !ctx.displayReady || !ctx.visibleIds.has(recordId) || suppressedHoverRow.current === recordId) {
      cancelHoverPreview();
      return;
    }
    if (hoverPreviewTarget.current === recordId && hoverPreviewTimer.current !== null) return;
    cancelHoverPreview();
    hoverPreviewTarget.current = recordId;
    if (ctx.delayMs <= 0) {
      openHoveredDetail(recordId);
      return;
    }
    hoverPreviewTimer.current = window.setTimeout(() => openHoveredDetail(recordId), ctx.delayMs);
  }
  const clipboardShown = useRef(false);
  useEffect(() => cancelHoverPreview, [cancelHoverPreview]);
  useEffect(() => {
    const visible = snapshot.window.clipboardDetailVisible;
    if (visible) {
      hoverPreviewOpening.current = false;
      cancelHoverPreview();
    } else if (wasDetailVisible.current && active && snapshot.window.clipboardVisible) {
      suppressedHoverRow.current = hoveredRow.current;
      cancelHoverPreview();
    }
    wasDetailVisible.current = visible;
  }, [snapshot.window.clipboardDetailVisible, active, snapshot.window.clipboardVisible, cancelHoverPreview]);
  useEffect(() => {
    const visible = active && snapshot.window.clipboardVisible;
    if (visible && !clipboardShown.current) setPointerOutside(false);
    if (!visible) {
      cancelHoverPreview();
      hoveredRow.current = null;
      suppressedHoverRow.current = null;
      hoverPreviewOpening.current = false;
    }
    clipboardShown.current = visible;
  }, [active, snapshot.window.clipboardVisible, cancelHoverPreview]);
  useEffect(() => {
    if (!active) return;
    const markOutside = () => {
      cancelHoverPreview();
      hoveredRow.current = null;
      suppressedHoverRow.current = null;
      setPointerOutside(true);
    };
    const unsubscribeMove = subscribeWindowMove((moving) => {
      if (moving) markOutside();
    });
    window.addEventListener('blur', markOutside);
    window.addEventListener('nami:window-moving', markOutside);
    window.addEventListener('nami:window-moved', markOutside);
    window.addEventListener('nami:window-resized', markOutside);
    return () => {
      unsubscribeMove();
      window.removeEventListener('blur', markOutside);
      window.removeEventListener('nami:window-moving', markOutside);
      window.removeEventListener('nami:window-moved', markOutside);
      window.removeEventListener('nami:window-resized', markOutside);
    };
  }, [active, cancelHoverPreview]);
  useEffect(() => { cancelHoverPreview(); }, [hoverPreviewEnabled, hoverPreviewDelayMs, snapshot.window.recordsSession, cancelHoverPreview]);
  useEffect(() => {
    if (editorBlocked || menuOpen || pendingDelete) cancelHoverPreview();
  }, [editorBlocked, menuOpen, pendingDelete, cancelHoverPreview]);
  useEffect(() => {
    if (editorBlocked || pendingDelete) setCommandHeld(false);
  }, [editorBlocked, pendingDelete]);
  useEffect(() => {
    if (!active) { setCommandHeld(false); return; }
    const down = (event: KeyboardEvent) => {
      if (event.key === 'Meta' && isQuickPasteModifier(event)) setCommandHeld(true);
      else if (!isQuickPasteModifier(event)) setCommandHeld(false);
    };
    const up = (event: KeyboardEvent) => setCommandHeld(isQuickPasteModifier(event));
    const reset = () => setCommandHeld(false);
    window.addEventListener('keydown', down, true);
    window.addEventListener('keyup', up, true);
    window.addEventListener('blur', reset);
    return () => {
      window.removeEventListener('keydown', down, true);
      window.removeEventListener('keyup', up, true);
      window.removeEventListener('blur', reset);
    };
  }, [active]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    void listen<{ label: string; visible: boolean }>('window://visibility', ({ payload }) => {
      if (disposed || payload.label !== 'clipboard' || snapshot.window.recordsSession !== undefined) return;
      ++operation.current;
      ++processingRevision.current;
      setEditing(null); closeMenu(); setPendingDelete(null); setRevealed(null); setSelected(null);
      setQuery(''); setFavoritesOnly(false); setKindFilter(null); setProcessing(null); setPastingOcr(false); setSession((value) => value + 1);
      list.current?.scrollTo(0, 0); pinnedList.current?.scrollTo(0, 0);
      if (!payload.visible) (document.activeElement as HTMLElement | null)?.blur();
    }).then((unlisten) => { if (disposed) unlisten(); else remove = unlisten; }).catch(() => {});
    return () => { disposed = true; remove?.(); };
  }, [native, snapshot.window.recordsSession, closeMenu]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; ++operation.current; }; }, []);
  useEffect(() => { cancelHoverPreview(); closeMenu(); setRevealed(null); }, [query, favoritesOnly, kindFilter, cancelHoverPreview, closeMenu]);
  useEffect(() => {
    const dismiss = (event: Event) => {
      if (!(event.target instanceof Element && event.target.closest('.record-context-menu-keys'))) closeMenu();
    };
    window.addEventListener('scroll', dismiss, true);
    return () => window.removeEventListener('scroll', dismiss, true);
  }, [closeMenu]);
  useEffect(() => {
    clearMediaSessionCache();
    clearNotePreviewCache();
    ++operation.current;
    ++processingRevision.current;
    pendingCategoryFocus.current = null;
    setKindFilter(null); setProcessing(null); setPastingOcr(false);
    setEditing(null); closeMenu(); setPendingDelete(null); setRevealed(null); setSession((value) => value + 1);
    return () => { clearMediaSessionCache(); clearNotePreviewCache(); };
  }, [snapshot.window.recordsSession, closeMenu]);
  useEffect(() => { if (!active) { ++operation.current; ++processingRevision.current; pendingCategoryFocus.current = null; setEditing(null); closeMenu(); setPendingDelete(null); setRevealed(null); setProcessing(null); setPastingOcr(false); setSession((value) => value + 1); } }, [active, closeMenu]);
  useRecordsOpenFocus(search, active, snapshot.window.clipboardVisible, snapshot.window.recordsFocus, snapshot.clipboardControls.recordsOpenFocus === 'list',
    clipboard.displayReady, !clipboard.loading, setSelected, keyboardId);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const remove = listen<string>('clipboard_note_requested', ({ payload }) => {
      if (!disposed) { closeMenu(); setPendingDelete(null); setEditing({ id: payload }); }
    });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()).catch(() => {}); };
  }, [native, closeMenu]);

  function previewRecord(id: string, explicit = false) {
    if (!explicit && snapshot.window.recordsBrowsing === false) return;
    if (!snapshot.window.clipboardDetailVisible || !explicit && snapshot.window.clipboardDetailId === id || editorBlocked) return;
    pendingDetailSelect.current = id;
    void command('clipboard_details_select', { recordId: id, ...(explicit ? { browsing: true } : {}) });
  }
  useEffect(() => {
    if (!snapshot.window.clipboardDetailVisible) {
      pendingDetailSelect.current = null;
      return;
    }
    const detailId = snapshot.window.clipboardDetailId;
    if (pendingDetailSelect.current !== null) {
      if (detailId === pendingDetailSelect.current) pendingDetailSelect.current = null;
      return;
    }
    if (detailId) setSelected(detailId);
  }, [snapshot.window.clipboardDetailVisible, snapshot.window.clipboardDetailId]);
  useEffect(() => {
    if (!active || !snapshot.window.clipboardDetailVisible || clipboard.loading || !clipboard.displayReady) return;
    if (snapshot.window.clipboardDetailId && records.some(({ id }) => id === snapshot.window.clipboardDetailId)) return;
    if ((first?.id ?? null) !== (snapshot.window.clipboardDetailId ?? null)) void command('clipboard_details_select', { recordId: first?.id ?? null });
  }, [active, snapshot.window.clipboardDetailVisible, snapshot.window.clipboardDetailId, records, clipboard.loading, clipboard.displayReady, first, command]);
  async function toggleDetails() {
    if (!snapshot.window.clipboardDetailVisible) {
      const targetId = keyboardId ?? null;
      if (targetId) setSelected(targetId);
      await command('records_details_toggle', targetId ? { recordId: targetId } : undefined);
      return;
    }
    await command('records_details_toggle');
  }

  async function useRecord(recordId: string, action: 'paste' | 'pastePlain' | 'pastePaths' | 'pasteOcr' | 'activate') {
    if (!native || !snapshot.capabilities.autoPaste) return;
    const current = ++operation.current;
    setSelected(recordId);
    setPastingOcr(action === 'pasteOcr');
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_use', { recordId, action });
      if (!mounted.current) return;
      if (result.copyStatus === 'current') clipboard.noteCopied(recordId);
    } catch {
      // Paste failures stay silent without floating bottom feedback captions.
    } finally {
      if (mounted.current && operation.current === current) setPastingOcr(false);
    }
  }

  async function dragRecord(recordId: string) {
    if (!native || !snapshot.capabilities.clipboardDrag) return;
    ++operation.current;
    setPastingOcr(false);
    try {
      await invoke('clipboard_record_drag', { recordId });
    } catch {
      // Drag failures stay silent without floating bottom feedback captions.
    }
  }

  async function processRecord(recordId: string, action: 'translate'): Promise<boolean> {
    if (!native || processing !== null) return false;
    const current = ++operation.current;
    const revision = ++processingRevision.current;
    setPastingOcr(false);
    setProcessing(recordId);
    try {
      await invoke('clipboard_record_process', { recordId, action });
      return mounted.current && operation.current === current;
    } catch (error) {
      const code = error instanceof Error ? error.message : String(error);
      if (mounted.current && operation.current === current && code === 'ocr_no_text') {
        setTextless((currentSet) => {
          const record = records.find(({ id }) => id === recordId);
          if (record?.kind !== 'image' || currentSet.has(recordId)) return currentSet;
          const next = new Set(currentSet);
          next.add(recordId);
          return next;
        });
      }
      return false;
    } finally {
      if (mounted.current && processingRevision.current === revision) setProcessing(null);
    }
  }

  useClipboardEscape({
    active,
    windowState: snapshot.window,
    command,
    composing: () => composing.current,
    localModalOpen: editing !== null || pendingDelete !== null,
    onLocalOverlayEscape: () => {
      if (menuOpen && menuRecord) {
        closeMenu();
        focusRow(menuRecord.id);
        return true;
      }
      return false;
    },
    onBeforeHide: () => {
      ++operation.current;
      ++processingRevision.current;
      closeMenu();
      setProcessing(null);
      setPastingOcr(false);
    },
  });
  function focusRow(id: string) {
    setSelected(id);
    const button = rowRefs.current.get(id);
    if (button) {
      pendingFocus.current = null;
      button.focus();
      return;
    }
    if (listHandle.current?.scrollToId(id, 'instant')) pendingFocus.current = id;
  }
  const returnFocus = useEffectEvent((id: string | null) => {
    if (!active || editorBlocked || pendingDelete) return;
    if (clipboard.displayReady && id && visibleIds.has(id)) focusRow(id);
    else search.current?.focus({ preventScroll: true });
  });
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const subscription = listen<string | null>('clipboard_focus_requested', ({ payload }) => { if (!disposed) returnFocus(payload); });
    return () => { disposed = true; void subscription.then((remove) => remove()).catch(() => {}); };
  }, [native]);
  const forwardKey = useEffectEvent((payload: ForwardedClipboardKey) => {
    if (!active) return;
    dispatchForwardedClipboardKey(payload, search.current);
  });
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const subscription = listen<ForwardedClipboardKey>('clipboard_key_forwarded', ({ payload }) => {
      if (!disposed && payload) forwardKey(payload);
    });
    return () => { disposed = true; void subscription.then((remove) => remove()).catch(() => {}); };
  }, [native]);
  useLayoutEffect(() => {
    const id = pendingFocus.current;
    if (!id) return;
    if (!active || !visibleIds.has(id)) { pendingFocus.current = null; return; }
    const button = rowRefs.current.get(id);
    if (button) { pendingFocus.current = null; button.focus({ preventScroll: true }); }
  });
  useLayoutEffect(() => {
    const pending = pendingCategoryFocus.current;
    if (!pending) return;
    if (!active || editorBlocked || menuOpen || pendingDelete || (document.activeElement !== pending.origin && document.activeElement !== document.body)) {
      pendingCategoryFocus.current = null; return;
    }
    if (!clipboard.displayReady || clipboard.loading) return;
    pendingCategoryFocus.current = null;
    if (!first) {
      pendingFocus.current = null;
      setSelected(null);
      if (document.activeElement instanceof HTMLElement && document.activeElement.closest('.clipboard-panel .history-row')) {
        document.activeElement.blur();
      }
      if (pending.syncDetail && snapshot.window.clipboardDetailVisible && snapshot.window.clipboardDetailId !== null) {
        void command('clipboard_details_select', { recordId: null });
      }
      return;
    }
    if (pending.revealActions) setPointerOutside(false);
    let targetRecord = first;
    if (pending.scrollToFirst && list.current) {
      list.current.scrollTo({ top: 0 });
    } else if (!pending.scrollToFirst && list.current && list.current.scrollTop > 0) {
      const visibleId = listHandle.current?.visibleStartId() ?? null;
      const visibleMatch = visibleId ? records.find((record) => record.id === visibleId) : undefined;
      if (visibleMatch) targetRecord = visibleMatch;
    }
    setSelected(targetRecord.id);
    const container = targetRecord.isPinned ? pinnedList.current : list.current;
    const button = rowRefs.current.get(targetRecord.id)
      ?? [...(container?.querySelectorAll<HTMLElement>('.history-row:not([hidden])') ?? [])]
        .find((row) => row.dataset.recordId === targetRecord.id)
        ?.querySelector<HTMLButtonElement>('.history-row-select');
    if (button) {
      const alreadyFocused = document.activeElement === button;
      pendingFocus.current = null;
      button.focus({ preventScroll: !pending.scrollToFirst });
      if (pending.syncDetail && snapshot.window.clipboardDetailVisible && snapshot.window.clipboardDetailId !== targetRecord.id
        && (alreadyFocused || snapshot.window.recordsBrowsing === false)) {
        previewRecord(targetRecord.id, true);
      }
      return;
    }
    if (pending.syncDetail && snapshot.window.clipboardDetailVisible && snapshot.window.clipboardDetailId !== targetRecord.id) {
      previewRecord(targetRecord.id, true);
    }
    if (pending.scrollToFirst && listHandle.current?.scrollToId(targetRecord.id, 'instant')) {
      pendingFocus.current = targetRecord.id;
      return;
    }
    pendingFocus.current = targetRecord.id;
  });
  useLayoutEffect(() => {
    const pending = refocus.current;
    if (!pending) return;
    if (editorBlocked) return;
    if (!active || document.activeElement !== pending.previous && document.activeElement !== document.body) { refocus.current = null; return; }
    if (pending.previous.isConnected) return;
    refocus.current = null;
    const next = visibleIds.has(pending.id) ? pending.id : pending.neighbor;
    if (next && visibleIds.has(next)) focusRow(next);
    else search.current?.focus();
  });
  useLayoutEffect(() => {
    if (editorBlocked || !editorReturn.current) return;
    const target = editorReturn.current;
    editorReturn.current = null;
    if (!active) return;
    if (target.kind === 'search') {
      search.current?.focus({ preventScroll: true });
    } else if (visibleIds.has(target.id)) {
      focusRow(target.id);
    } else {
      search.current?.focus({ preventScroll: true });
    }
  });
  const usableShortcut = (action: typeof shortcuts[number]['action']) => clipboardShortcutAvailable(snapshot, native, action);

  function applyCategoryFilter(
    nextFavorites: boolean,
    nextKind: ClipboardKind | null,
    options: { revealActions: boolean; focusFirst?: boolean; scrollToFirst?: boolean } = { revealActions: false },
  ) {
    if (nextFavorites === favoritesOnly && nextKind === kindFilter) return;
    remember();
    if (options.scrollToFirst) clearPosition(nextFavorites, nextKind);
    setSelected(null);
    setFavoritesOnly(nextFavorites);
    setKindFilter(nextKind);
    const shouldFocus = options.focusFirst ?? (document.activeElement !== search.current);
    pendingCategoryFocus.current = shouldFocus
      ? {
        revealActions: options.revealActions,
        origin: document.activeElement,
        scrollToFirst: Boolean(options.scrollToFirst),
        syncDetail: Boolean(options.scrollToFirst),
      }
      : null;
  }

  function openContextMenu(record: ClipboardRecord, x: number, y: number) {
    const seq = ++menuSeq.current;
    if (record.kind !== 'text' || !usableShortcut('openTarget') || !mayHaveTextOpenTarget(record.text)) {
      setMenu({ id: record.id, x, y, seq, openTargetKind: null });
      return;
    }
    const openRevision = operation.current;
    void clipboardOpenTarget(record.id, false)
      .then((kind) => normalizeTextOpenTargetKind(kind))
      .catch(() => null)
      .then((openTargetKind) => {
        if (!mounted.current || !menuGate.current.active || menuGate.current.blocked || menuSeq.current !== seq || operation.current !== openRevision) return;
        setMenu({ id: record.id, x, y, seq, openTargetKind });
      });
  }

  async function openRecordTarget(recordId: string) {
    const revision = operation.current;
    try {
      const result = await clipboardOpenTarget(recordId, true);
      if (result !== 'files' || !mounted.current || operation.current !== revision) return;
      if (snapshot.window.clipboardDetailVisible) {
        await command('clipboard_details_select', { recordId, browsing: true });
      } else {
        await command('records_details_toggle', { recordId });
      }
    } catch {
      // Target lookup failures stay silent without floating bottom feedback captions.
    }
  }

  function commitDelete(record: ClipboardRecord, origin: HTMLElement | null) {
    if (processing === record.id) return;
    const index = ordered.findIndex(({ id }) => id === record.id);
    if (origin?.closest('article')) {
      refocus.current = { id: record.id, previous: origin, neighbor: (ordered[index + 1] ?? ordered[index - 1])?.id };
    }
    void clipboard.update(record.id, 'delete');
  }
  function updateRecord(record: ClipboardRecord, action: 'favorite' | 'pin' | 'delete', source?: HTMLElement | null): Promise<boolean> | boolean {
    if (action === 'delete') {
      if (processing === record.id) return false;
      const returnToSearch = document.activeElement === search.current;
      const origin = source === undefined
        ? (document.activeElement instanceof HTMLElement ? document.activeElement : null)
        : source;
      if (record.isFavorite || record.isPinned) {
        setPendingDelete({ record, source: origin, returnToSearch });
        return false;
      }
      commitDelete(record, origin);
      return true;
    }
    if (action === 'pin') {
      const origin = source ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
      if (origin?.closest('article')) refocus.current = { id: record.id, previous: origin };
    }
    setSelected(record.id);
    return clipboard.update(record.id, action);
  }

  const handleClipboardKeyDown = useEffectEvent((key: KeyboardEvent) => {
    if (!active || menuOpen || editorBlocked || pendingDelete || key.defaultPrevented || composing.current || key.isComposing || key.keyCode === 229 || key.key === 'Dead') return;
    if (document.querySelector('.clipboard-editor-layer, .clipboard-context-menu, .history-shortcuts-panel:not([data-closing=true]), .clipboard-navigation-confirm, .clipboard-delete-confirm')) return;
    const target = key.target;
    const fromPage = target === document.body || target === document.documentElement || target === document || target === window;
    if (!fromPage && !(target instanceof Node && panel.current?.contains(target))) return;
    const input = search.current;
    const fromSearch = target === input;
    if (!fromSearch && target instanceof HTMLElement && target.closest('input, textarea, [contenteditable=true]')) return;
    const fromRecord = target instanceof HTMLButtonElement && target.classList.contains('history-row-select');
    const inRow = target instanceof Element ? target.closest<HTMLElement>('[data-record-id]') : null;
    const plain = !key.altKey && !key.ctrlKey && !key.metaKey && !key.shiftKey;
    const enter = key.key === 'Enter';
    const space = key.key === ' ' || key.code === 'Space';
    if (!fromRecord && target instanceof HTMLButtonElement && plain && (enter || space && !inRow)) {
      if (key.repeat) key.preventDefault();
      return;
    }
    const action = clipboardKeyAction(shortcuts, key);
    const globalBinding = clipboardGlobalBindings(snapshot).some((binding) => matchesBinding(binding, key));
    if (!action && globalBinding) return;

    const slot = /^Digit([1-5])$/.exec(key.code);
    if (quickPaste && slot && isQuickPasteModifier(key)) {
      key.preventDefault();
      const record = quickPasteCandidates[Number(slot[1]) - 1];
      if (!key.repeat && clipboard.displayReady && !clipboard.error && record) void useRecord(record.id, 'paste');
      return;
    }
    const letter = /^Key([BEGHIJLMQRUY])$/.exec(key.code)?.[1];
    const pinPaste = letter && (clipboard.page.pinPasteKeys ?? []).find((item) => item.key === letter);
    const letterTaken = editsText(key)
      || Boolean(action)
      || globalBinding
      || shortcutActions.some((action) => translationShortcutEnabled(snapshot.translationPreferences, action) && matchesBinding(snapshot.translationPreferences.shortcuts[action], key));
    if (quickPaste && pinPaste && isQuickPasteModifier(key) && !letterTaken) {
      key.preventDefault();
      if (!key.repeat && clipboard.displayReady && !clipboard.error) void useRecord(pinPaste.id, 'paste');
      return;
    }

    const categoryDirection = clipboardCategoryArrowDirection(shortcuts, snapshot, key, input);
    if (categoryDirection) {
      key.preventDefault();
      if (key.repeat) return;
      const categories = [null, 'favorites', 'text', 'image', 'files'] as const;
      const categoryIndex = categories.indexOf(favoritesOnly ? 'favorites' : kindFilter);
      const next = categories[(categoryIndex + (categoryDirection > 0 ? 1 : categories.length - 1)) % categories.length];
      applyCategoryFilter(next === 'favorites', next === 'favorites' ? null : next, { revealActions: true, focusFirst: true, scrollToFirst: true });
      return;
    }

    const id = inRow?.dataset.recordId ?? keyboardId;
    const rowButton = id ? rowRefs.current.get(id) : undefined;
    const index = ordered.findIndex((record) => record.id === id);
    const record = clipboard.displayReady ? ordered[index] : undefined;

    if (!action && fromRecord && record && plain && key.key === 'ContextMenu') {
      key.preventDefault();
      if (!key.repeat) {
        const bounds = target.getBoundingClientRect();
        openContextMenu(record, bounds.left, bounds.bottom);
      }
      return;
    }

    if (plain && !action && (key.key === 'ArrowDown' || key.key === 'ArrowUp')) {
      key.preventDefault();
      if (!record) return;
      cancelHoverPreview();
      if (fromSearch) {
        if (key.key === 'ArrowDown') {
          setPointerOutside(false);
          focusRecordList(input?.closest('.history-panel'));
        }
        return;
      }
      const next = ordered[index + (key.key === 'ArrowDown' ? 1 : -1)];
      if (next) {
        const previousActive = document.activeElement;
        setPointerOutside(false);
        focusRow(next.id);
        if (snapshot.window.recordsBrowsing === false || (previousActive === rowRefs.current.get(next.id) && snapshot.window.clipboardDetailId !== next.id)) {
          previewRecord(next.id, snapshot.window.recordsBrowsing === false);
        }
      } else if (key.key === 'ArrowUp') {
        input?.focus();
      } else if (!fromRecord) {
        setPointerOutside(false);
        focusRow(record.id);
      }
      return;
    }

    if (action === 'preview' && (record || snapshot.window.clipboardDetailVisible)) {
      key.preventDefault();
      if (!key.repeat) {
        if (!snapshot.window.clipboardDetailVisible && record) setSelected(record.id);
        void command('records_details_toggle', record ? { recordId: record.id } : undefined);
      }
      return;
    }

    if (!action && enter) {
      if (plain || target instanceof HTMLButtonElement) key.preventDefault();
      if (record && !key.repeat && plain) {
        previewRecord(record.id, true);
        void useRecord(record.id, 'activate');
      }
      return;
    }

    if (action && action !== 'preview'
      && !(fromSearch && key.key === 'Backspace' && input?.value && action !== 'delete')) {
      if (!record) {
        if (!fromSearch) key.preventDefault();
        return;
      }
      key.preventDefault();
      if (key.repeat || !usableShortcut(action)) return;
      if (action === 'openTarget') { if (record.kind !== 'image' || record.hasFilePaths) void openRecordTarget(record.id); }
      else if (action === 'pastePlain') {
        if (record.kind === 'text') { previewRecord(record.id, true); void useRecord(record.id, 'pastePlain'); }
        else if (record.kind === 'files') { previewRecord(record.id, true); void useRecord(record.id, 'pastePaths'); }
        else if (record.kind === 'image' && snapshot.capabilities.imageOcr) { previewRecord(record.id, true); void useRecord(record.id, 'pasteOcr'); }
      }
      else if (action === 'note') setEditing({ id: record.id });
      else if (action === 'translate') {
        if (canTranslateRecord(record)) void processRecord(record.id, 'translate');
      } else if (action === 'delete') {
        updateRecord(record, 'delete', !fromSearch ? (target instanceof HTMLButtonElement ? target : rowButton ?? null) : null);
      } else {
        updateRecord(record, action, !fromSearch ? rowButton : null);
      }
      return;
    }

    if ((space && target instanceof HTMLButtonElement) || isNonNamiClipboardBrowserKey(key, snapshot.capabilities.primaryModifier, fromSearch)) {
      key.preventDefault();
    }
  });
  useEffect(() => {
    if (!active) return;
    const keydown = (event: KeyboardEvent) => handleClipboardKeyDown(event);
    window.addEventListener('keydown', keydown);
    return () => window.removeEventListener('keydown', keydown);
  }, [active]);
  const translateFromLaunchKey = useEffectEvent(() => {
    if (!active || !document.hasFocus() || editorBlocked || pendingDelete || composing.current || !clipboard.displayReady || clipboard.error) return;
    const shortcut = shortcuts.find(({ action }) => action === 'translate');
    if (!shortcut?.enabled || shortcut.globalConflict || !shortcut.binding || !isClipboardTranslateLaunchKey(shortcut.binding) || !usableShortcut('translate')) return;
    const record = menu ? menuRecord : ordered.find(({ id }) => id === keyboardId);
    if (!record || !canTranslateRecord(record) || processing !== null) return;
    closeMenu();
    void processRecord(record.id, 'translate');
  });
  useEffect(() => {
    if (!native || !active) return;
    let disposed = false;
    const subscription = listen('clipboard_translate_requested', () => { if (!disposed) translateFromLaunchKey(); });
    const resetComposition = () => { composing.current = false; closeMenu(); };
    window.addEventListener('blur', resetComposition);
    return () => {
      disposed = true;
      resetComposition();
      window.removeEventListener('blur', resetComposition);
      void subscription.then((remove) => remove());
    };
  }, [native, active, closeMenu]);

  function pointerEnteredRow(event: ReactPointerEvent<HTMLElement>) {
    if (isWindowHoverSuppressed(event.nativeEvent) || event.buttons !== 0) return;
    const focused = document.activeElement?.closest('.clipboard-panel .history-row');
    if (!focused || focused === event.currentTarget) setPointerOutside(false);
  }
  function pointerLeftRow(event: ReactPointerEvent<HTMLElement>, recordId: string) {
    const next = event.relatedTarget;
    if (next instanceof Node && event.currentTarget.contains(next)) return;
    if (hoverPreviewTarget.current === recordId) cancelHoverPreview();
    if (hoveredRow.current === recordId) hoveredRow.current = null;
    if (next instanceof Element && next.closest('.clipboard-panel .history-row')) return;
    suppressedHoverRow.current = null;
    setPointerOutside(true);
  }
  function loadNearEnd(element: HTMLDivElement) {
    if (element.clientHeight > 0 && element.scrollHeight - element.scrollTop - element.clientHeight < 180) void clipboard.loadMore();
  }
  const rowHandlersRef = useRef<ClipboardRowHandlers>(null!);
  rowHandlersRef.current = {
    onFocusRow: (id) => { setSelected(id); previewRecord(id); },
    onMouseEnterRow: (event, record) => {
      if (!isWindowHoverSuppressed(event.nativeEvent) && event.buttons === 0 && record.title && active && !editorBlocked && !menuOpen && !pendingDelete && clipboard.displayReady && visibleIds.has(record.id)) {
        setRevealed(record.id);
      }
    },
    onPointerEnterRow: pointerEnteredRow,
    onMouseDownRow: (id) => { cancelHoverPreview(); suppressedHoverRow.current = id; },
    onMouseMoveRow: (event, record) => {
      if (isWindowHoverSuppressed(event.nativeEvent) || !active || editorBlocked || menuOpen || !clipboard.displayReady || !visibleIds.has(record.id)) return;
      const overActions = event.target instanceof Element && Boolean(event.target.closest('.history-row-actions'));
      if (targetOnMouseMove(event, () => {
        if (detailLocked) return;
        setSelected(record.id);
        previewRecord(record.id);
      })) {
        setPointerOutside(false);
        hoveredRow.current = record.id;
        if (suppressedHoverRow.current && suppressedHoverRow.current !== record.id) suppressedHoverRow.current = null;
        if (overActions) cancelHoverPreview();
        else scheduleHoverPreview(record.id);
      } else if (overActions && hoverPreviewTarget.current === record.id) {
        cancelHoverPreview();
      }
    },
    onPointerLeaveRow: pointerLeftRow,
    onMouseLeaveRow: (id) => setRevealed((current) => current === id ? null : current),
    onContextMenuRow: (event, id) => {
      event.preventDefault();
      const record = records.find((item) => item.id === id);
      if (record) openContextMenu(record, event.clientX, event.clientY);
    },
    onRowRef: (id, element) => {
      if (element) {
        rowRefs.current.set(id, element);
        if (pendingFocus.current === id && active && visibleIds.has(id)) {
          pendingFocus.current = null;
          element.focus({ preventScroll: true });
        }
      } else {
        rowRefs.current.delete(id);
      }
    },
    onDragStartRow: (event, id) => {
      if (!native || !snapshot.capabilities.clipboardDrag || editorBlocked || menuOpen) return;
      cancelHoverPreview();
      event.preventDefault();
      void dragRecord(id);
    },
    onClickRow: (id) => {
      if (snapshot.window.clipboardPinned) previewRecord(id, true);
      void useRecord(id, 'activate');
    },
    onProcessRow: (id, action) => processRecord(id, action),
    onNoteRow: (id) => setEditing({ id }),
    onUpdateRow: (record, action) => updateRecord(record, action),
  };

  const quickSlotById = useMemo(() => {
    const map = new Map<string, string>();
    if (quickPaste && clipboard.displayReady && !clipboard.error) {
      for (let i = 0; i < quickPasteCandidates.length; i += 1) {
        map.set(quickPasteCandidates[i].id, String(i + 1));
      }
    }
    return map;
  }, [quickPaste, clipboard.displayReady, clipboard.error, quickPasteCandidates]);
  const targetId = (menuOpen ? menu?.id : undefined) ?? (snapshot.window.clipboardDetailVisible
    ? (detailLocked ? (snapshot.window.clipboardDetailId ?? selected) : (selected && visibleIds.has(selected) ? selected : snapshot.window.clipboardDetailId))
    : (selected ?? (query.trim() ? keyboardId : null)));
  const draggableRows = native && snapshot.capabilities.clipboardDrag && !editorBlocked && !menuOpen;
  const showHintsNow = active && showQuickPasteHints && !menuOpen && !editorBlocked && !pendingDelete;
  const previewLines = snapshot.clipboardControls.previewLines?.clipboard;
  const imageHeight = normalizeClipboardImageHeight(snapshot.clipboardControls.imageHeight);

  function row(record: ClipboardRecord, tabbable: boolean) {
    const canTranslate = canShowRowTranslate(record);
    const visible = visibleIds.has(record.id);
    const quickKey = quickPaste && clipboard.displayReady && !clipboard.error
      ? (record.isPinned ? record.pinPasteKey : quickSlotById.get(record.id))
      : undefined;
    const quickHint = showHintsNow ? quickKey : undefined;
    const translating = Boolean(snapshot.window.clipboardDetailVisible && snapshot.window.clipboardDetailTranslate && snapshot.window.clipboardDetailId === record.id);
    return <ClipboardRow
      key={record.id}
      record={record}
      tabbable={tabbable}
      active={active}
      native={native}
      visible={visible}
      isTarget={active && clipboard.displayReady && visible && targetId === record.id}
      isSelected={selection === record.id}
      isMenuTarget={menu?.id === record.id}
      keyboardCurrent={keyboardId === record.id}
      quickKey={quickKey}
      quickHint={quickHint}
      revealed={revealed === record.id}
      translating={translating}
      canTranslate={canTranslate}
      draggable={draggableRows}
      busy={processing !== null}
      deleteBusy={processing === record.id}
      imageHeight={record.kind === 'text' ? DEFAULT_CLIPBOARD_IMAGE_HEIGHT : imageHeight}
      t={t}
      handlersRef={rowHandlersRef}
    />;
  }
  return <section ref={panel} data-focus-ready={clipboard.displayReady || undefined} data-pointer-outside={pointerOutside || undefined} inert={editorBlocked} onCompositionStartCapture={() => { composing.current = true; }} onCompositionEndCapture={() => { composing.current = false; }} className="history-panel clipboard-panel" style={{ '--history-preview-lines': previewLines, '--clipboard-image-height': `${imageHeight}px` } as CSSProperties} aria-label={t('clipboard')}>
    <ActivityBeam label={t('working')} active={active && (clipboard.showActivity || pastingOcr || processing !== null)} />
    <div className="drag-strip" data-tauri-drag-region />
    <RecordToolbar t={t} snapshot={snapshot} command={command} query={query} onQuery={setQuery} search={search} onDetailsToggle={() => { void toggleDetails(); }} searchHint={windowShortcut('focusSearch')} pinHint={windowShortcut('pin')} />
    {clipboard.error && <p role="alert" className="history-error">{t(clipboard.searchError === 'invalidRegex' ? 'clipboardSearchInvalidRegex' : clipboard.searchError === 'tooBroad' ? 'clipboardSearchTooBroad' : 'nativeError')}
      {!clipboard.searchError && <> <button type="button" onClick={() => void clipboard.refresh()}>{t('retry')}</button></>}
    </p>}
    <HistoryList
      onScrollOwnerChange={restoreScroll}
      active={active}
      scrollLabel={t('scrollRecordsAria')}
      pinnedLabel={t('pinnedRecordsAria')}
      onScroll={() => { cancelHoverPreview(); remember(); clipboard.refreshDeferred(); }}
      list={list}
      pinnedList={pinnedList}
      handleRef={listHandle}
      pinnedCount={pinned.length}
      pinned={(retainedPins.length <= VIRTUALIZE_THRESHOLD ? retainedPins : pinned).map((record) => row(record, keyboardId === record.id))}
      virtualItems={{
        items: ordinary,
        allItems: allUnpinned,
        itemKey: clipboardRecordKey,
        renderItem: row,
        tabStopId: pinned.some(({ id }) => id === keyboardId) ? undefined : keyboardId,
        resetKey: `${previewLines ?? 3}:${imageHeight}`,
      }}
      onNearEnd={loadNearEnd}
    >
      {!clipboard.loading && !clipboard.error && !records.length && <div className="history-empty clipboard-empty" role="status">
        <p>{query ? t('clipboardNoMatches') : favoritesOnly ? t('clipboardFavoritesEmpty') : kindFilter ? t(kindFilter === 'text' ? 'clipboardTextEmpty' : kindFilter === 'image' ? 'clipboardImagesEmpty' : 'clipboardFilesEmpty') : !snapshot.capabilities.clipboardWrite ? t('platformUnavailable') : snapshot.clipboardCaptureEnabled ? t('clipboardEmpty') : t('clipboardRecordingPaused')}</p>
        {!query && !favoritesOnly && !kindFilter && native && !snapshot.storageError && snapshot.capabilities.clipboardWrite && !snapshot.clipboardCaptureEnabled && <button type="button" disabled={resumingCapture} onClick={() => {
          if (resumingCapture) return;
          setResumingCapture(true);
          void invoke('clipboard_capture_set', { enabled: true }).catch(() => {}).finally(() => { if (mounted.current) setResumingCapture(false); });
        }}>{t('clipboardResumeRecording')}</button>}
      </div>}
    </HistoryList>
    <HistoryFooter key={session} t={t} snapshot={snapshot} command={command} native={native} active={active && !menuOpen && !editorBlocked && !pendingDelete} search={search} favoritesOnly={favoritesOnly} onFavorites={() => { applyCategoryFilter(kindFilter !== null || !favoritesOnly, null, { revealActions: false }); }} kind={kindFilter} onKindChange={(next) => { applyCategoryFilter(false, next, { revealActions: false }); }} total={clipboard.page.totalRecords} clipboard shortcutsHint={windowShortcut('showShortcuts')} />
    {menu && menuRecord && <ClipboardMenu key={`${menuRecord.id}:${menu.seq}`} record={menuRecord} snapshot={snapshot} x={menu.x} y={menu.y} openTargetKind={menu.openTargetKind} canPaste={native && snapshot.capabilities.autoPaste} canTranslate={canTranslateRecord(menuRecord)} canOpenTarget={usableShortcut('openTarget')} t={t} busy={processing !== null} deleteBusy={processing === menuRecord.id} onClose={closeMenu} onReturnFocus={() => focusRow(menuRecord.id)} onAction={(action) => {
      closeMenu();
      if (action === 'paste' || action === 'pastePlain' || action === 'pastePaths' || action === 'pasteOcr') void useRecord(menuRecord.id, action);
      else if (action === 'translate') void processRecord(menuRecord.id, 'translate');
      else if (action === 'openTarget') void openRecordTarget(menuRecord.id);
      else if (action === 'note') setEditing({ id: menuRecord.id });
      else updateRecord(menuRecord, action, rowRefs.current.get(menuRecord.id));
    }} />}
    {editing && <ClipboardEditor recordId={editing.id} t={t} saveRecord={(payload) => clipboard.saveEdit(editing.id, payload)} onClose={() => setEditing(null)} onSaved={(detail) => { invalidateNotePreview(editing.id); clipboard.applyEdit(editing.id, detail); }} onReturnFocus={() => { editorReturn.current = { kind: 'row', id: editing.id }; }} />}
    {pendingDelete && <ClipboardDeleteConfirm t={t} native={native} description={markedDeleteDescription(t, pendingDelete.record)} onCancel={() => { const pending = pendingDelete; setPendingDelete(null); editorReturn.current = pending.returnToSearch ? { kind: 'search' } : { kind: 'row', id: pending.record.id }; }} onConfirm={() => { const pending = pendingDelete; setPendingDelete(null); if (pending.returnToSearch) editorReturn.current = { kind: 'search' }; commitDelete(pending.record, pending.source); }} />}
    <ActionTooltipHost />
  </section>;
}
