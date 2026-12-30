import { clipboardOpenTarget, mayHaveTextOpenTarget, normalizeTextOpenTargetKind, resolveClipboardFileErrorFeedback, TEXT_SUMMARY_MAX_CHARS, type TextOpenTargetKind } from './openTarget';
import { shouldConsumeRearmedPointer, useRecordPointer, useRecordsOpenFocus } from '../shared/recordFocus';
import { lazy, Suspense, useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type DragEvent as ReactDragEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from 'react';
import { listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import type { ClipboardResult } from '../shared/contracts';
import { isEffectiveLinkPreviewEnabled, isSmartViewEnabled } from '../shared/smartViews';
import { ActivityBeam } from '../shared/ActivityBeam';
import { getLastPointerPosition, isWindowHoverSuppressed, subscribeWindowMove } from '../shared/windowMoveGuard';
import { RecordToolbar } from '../shared/RecordToolbar';
import { VIRTUALIZE_THRESHOLD } from '../shared/virtualList';
import { useRecordBrowser } from '../shared/useRecordBrowser';
import { cn } from '../lib/utils';
import {
  MAX_PENDING_DELETES,
  useClipboard,
  type ClipboardKind,
  type ClipboardRecord,
  type ClipboardUpdateOutcome,
} from './useClipboard';
import { useClipboardReorder } from './useClipboardReorder';
import { HistoryList, type HistoryListHandle, type RowAnchor } from '../shared/HistoryList';
import { CLIPBOARD_BLOCKING_OVERLAY_SELECTOR, CLIPBOARD_CLEAR_COMMAND_HINTS_EVENT, dispatchClipboardDetailAction, dispatchForwardedClipboardKey, type ForwardedClipboardKey } from '../shared/clipboardRightKeys';
import { useClipboardEscape } from '../shared/clipboardEscape';
import { clipboardCategoryArrowDirection, clipboardGlobalBindings, clipboardKeyAction, clipboardPanelShortcuts, clipboardShortcutAvailable, DEFAULT_CLIPBOARD_IMAGE_HEIGHT, DEFAULT_HOVER_PREVIEW_DELAY_MS, detailPageScrollDirection, eventTargetElement, hasActiveTextSelection, isClipboardClearHistoryKey, isClipboardCopyBindingTaken, isClipboardCopyKey, isNonNamiClipboardBrowserKey, isQuickPasteDigitTaken, isQuickPasteModifier, normalizeClipboardImageHeight, normalizeClipboardLeftClickAction, normalizeClipboardMiddleClickAction, QUICK_PASTE_DIGITS, quickPasteDigitSlot, shouldConfirmRecordDelete, type ClipboardMiddleClickAction } from '../shared/clipboardShortcuts';
import { createBlurRepeatGuard, matchesBinding } from '../shared/shortcuts';
import { HistoryFooter } from '../shared/HistoryFooter';
import { HistoryIcon } from '../translation/HistoryIcon';
import { ClipboardRow, estimateClipboardRowHeight, resolveClipboardErrorKey, type ClipboardRowHandlers } from './ClipboardRow';
import { clearMediaSessionCache, invalidateAllFilesPreviews, invalidateFilesPreview, notifyClipboardListScroll } from './ClipboardMedia';
import { resolveListTextDisplay } from './ClipboardTextPreview';
import { isTranslatableTextKind } from './contentRecognition';
import { hasAtLeastUnicodeScalars } from './previewText';
import { applyFaviconUpdate, clearDetailLinkPreviewCache, resetFaviconSessionCache } from './linkPreview';
import { clearDetailPaletteCache } from './useDetailRecordCaches';
import { ClipboardDeleteConfirm, markedDeleteDescription } from './ClipboardDeleteConfirm';
import { ClipboardClearDialog, type ClipboardClearPreview } from './ClipboardClearDialog';
import { BookmarkGroupDialog } from './BookmarkGroupDialog';
import { BookmarkDeleteDialog } from './BookmarkDeleteDialog';
import { BookmarkPickerDialog } from './BookmarkPickerDialog';
import { ClipboardFeedbackToast, type ClipboardFeedbackNotice } from './ClipboardFeedbackToast';
import { CLIPBOARD_FEEDBACK_EVENT, CLIPBOARD_FILE_STATUS_EVENT, dispatchLocalClipboardFileStatus, isClipboardFeedbackKind, resolveCopyFeedbackKind, resolvePasteFeedbackKind, type ClipboardFeedbackKind, type ClipboardFileStatusDetail } from './clipboardFeedback';
import { ClipboardMenu } from './ClipboardMenu';
import { MAX_RECORD_BOOKMARKS, resolveRecordBookmarkIds, type BookmarkColorId, type BookmarkGroup } from '../shared/bookmarks';
import './clipboard.css';

const LazyClipboardEditor = lazy(() => import('./ClipboardEditor').then((module) => ({ default: module.ClipboardEditor })));
const clipboardRecordKey = (record: ClipboardRecord) => record.id;
const EMPTY_BOOKMARK_COLORS: readonly BookmarkColorId[] = Object.freeze([]);
const EMPTY_QUICK_SLOT_MAP = new Map<string, string>();
const MAX_BOOKMARK_COLOR_TUPLE_CACHE = 64;
const bookmarkColorTupleCache = new Map<string, readonly BookmarkColorId[]>();
function internBookmarkColors(colors: BookmarkColorId[]): readonly BookmarkColorId[] {
  if (colors.length === 0) return EMPTY_BOOKMARK_COLORS;
  const key = colors.join(',');
  const existing = bookmarkColorTupleCache.get(key);
  if (existing) return existing;
  const frozen = Object.freeze(colors);
  if (bookmarkColorTupleCache.size >= MAX_BOOKMARK_COLOR_TUPLE_CACHE) {
    const oldest = bookmarkColorTupleCache.keys().next().value;
    if (oldest !== undefined) bookmarkColorTupleCache.delete(oldest);
  }
  bookmarkColorTupleCache.set(key, frozen);
  return frozen;
}
// 3-stage hold-delete acceleration curve:
// - Items 2–4:  80ms/item (~12.5/s) — crisp controllable start
// - Items 5–12: smooth linear ramp 80ms -> 25ms (~12.5/s -> 40/s)
// - Items 13+:  25ms/item (~40/s, 100 items in ~2.5s)
const DELETE_REPEAT_START_INTERVAL_MS = 80;
const DELETE_REPEAT_MIN_INTERVAL_MS = 25;
const DELETE_REPEAT_RAMP_START_COUNT = 4;
const DELETE_REPEAT_RAMP_END_COUNT = 12;
const DELETE_REPEAT_DEFAULT_OS_CADENCE_MS = 90;
const DELETE_REPEAT_MIN_OS_CADENCE_MS = 30;
const DELETE_REPEAT_MAX_OS_CADENCE_MS = 220;
const DELETE_REPEAT_MAX_HEARTBEAT_BUDGET = 4;
const DELETE_REPEAT_LOAD_WAIT_MS = 30;
const DELETE_REPEAT_MAX_LOAD_WAIT_ATTEMPTS = 1;
const DELETE_REPEAT_SETTLE_MS = 300;
const DELETE_REPEAT_SINGLE_REFILL_MS = 550;
const DELETE_REPEAT_TOAST_REFRESH_MS = 600;
const DELETE_REPEAT_LOW_WATER_RECORDS = 35;

export function deleteRepeatStepIntervalMs(deletedCount: number): number {
  if (deletedCount <= DELETE_REPEAT_RAMP_START_COUNT) {
    return DELETE_REPEAT_START_INTERVAL_MS;
  }
  if (deletedCount >= DELETE_REPEAT_RAMP_END_COUNT) {
    return DELETE_REPEAT_MIN_INTERVAL_MS;
  }
  const progress =
    (deletedCount - DELETE_REPEAT_RAMP_START_COUNT)
    / (DELETE_REPEAT_RAMP_END_COUNT - DELETE_REPEAT_RAMP_START_COUNT);
  return Math.round(
    DELETE_REPEAT_START_INTERVAL_MS
    - progress * (DELETE_REPEAT_START_INTERVAL_MS - DELETE_REPEAT_MIN_INTERVAL_MS),
  );
}

type NoteRevealState = { mode: 'pointer' | 'keyboard'; id: string } | null;

interface DeleteRepeatSession {
  code: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  fromSearch: boolean;
  startedPinned: boolean;
  lastStepAt: number;
  lastToastAt: number;
  lastHeartbeatAt: number | null;
  osCadenceMs: number;
  budgetRemaining: number;
  deletedCount: number;
  deletedIds: Set<string>;
  repeatActive: boolean;
  stopped: boolean;
  settled: boolean;
  nextTargetId: string | null;
  survivingId: string | null;
  loadWaitAttempts: number;
  lastLoadWaitCount: number;
  stepTimer: number | null;
  settleTimer: number | null;
  epoch: number;
}

function matchesDeleteRepeatEvent(session: DeleteRepeatSession, event: KeyboardEvent): boolean {
  const code = event.code || event.key;
  return session.code === code
    && session.metaKey === event.metaKey
    && session.ctrlKey === event.ctrlKey
    && session.altKey === event.altKey
    && session.shiftKey === event.shiftKey;
}

function isDeleteRepeatReleaseEvent(session: DeleteRepeatSession, event: KeyboardEvent): boolean {
  const code = event.code || event.key;
  if (code === session.code) return true;
  if (session.metaKey && (!event.metaKey || event.key === 'Meta')) return true;
  if (session.ctrlKey && (!event.ctrlKey || event.key === 'Control')) return true;
  if (session.altKey && (!event.altKey || event.key === 'Alt')) return true;
  if (session.shiftKey && (!event.shiftKey || event.key === 'Shift')) return true;
  return false;
}

export function Clipboard({ t, snapshot, command, native, active = true }: ViewProps & { active?: boolean }) {
  const composing = useRef(false);
  const [session, setSession] = useState(0);
  const [commandHeld, setCommandHeld] = useState(false);
  const commandHeldRef = useRef(false);
  commandHeldRef.current = commandHeld;
  const [deleteBurstVisualActive, setDeleteBurstVisualActive] = useState(false);
  const filterOpenRef = useRef(false);
  const shortcutsOpenRef = useRef(false);
  const [kindFilter, setKindFilter] = useState<ClipboardKind | null>(null);
  const [processing, setProcessing] = useState<string | null>(null);
  const [noteReveal, setNoteReveal] = useState<NoteRevealState>(null);
  const [editing, setEditing] = useState<{ id: string } | null>(null);
  const [resumingCapture, setResumingCapture] = useState(false);
  const [filterDismiss, setFilterDismiss] = useState(0);
  const [filterToggle, setFilterToggle] = useState(0);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number; seq: number; openTargetKind: TextOpenTargetKind | null } | null>(null);
  const menuSeq = useRef(0);
  const menuOpenRef = useRef(false);
  const rearmPointerHoverRef = useRef<(pointerPos?: { x: number; y: number } | null, lockNoteReveal?: boolean) => void>(() => {});
  const closeMenu = useCallback((pointerPos?: { x: number; y: number } | null) => {
    ++menuSeq.current;
    if (menuOpenRef.current || pointerPos) {
      rearmPointerHoverRef.current(pointerPos);
    }
    menuOpenRef.current = false;
    setMenu(null);
  }, []);
  const [selected, setSelected] = useState<string | null>(null);
  const [pendingDelete, setPendingDelete] = useState<{ record: ClipboardRecord; source: HTMLElement | null; returnToSearch: boolean } | null>(null);
  const [groupDialog, setGroupDialog] = useState<{ mode: 'create'; assignRecordId?: string; baseBookmarkIds?: string[]; returnToSearch?: boolean } | { mode: 'edit'; group: BookmarkGroup } | null>(null);
  const [deleteGroupDialog, setDeleteGroupDialog] = useState<{ group: BookmarkGroup; count: number; busy?: boolean; error?: string | null } | null>(null);
  const [clearDialog, setClearDialog] = useState<{ preview: ClipboardClearPreview; busy: boolean; returnToSearch: boolean } | null>(null);
  const [pickerTarget, setPickerTarget] = useState<{ record: ClipboardRecord; returnToSearch: boolean } | null>(null);
  const [feedback, setFeedback] = useState<ClipboardFeedbackNotice | null>(null);
  const deletingGroupRef = useRef<string | null>(null);
  const clearDialogSeqRef = useRef(0);
  const clearRequestBusyRef = useRef(false);
  const operation = useRef(0);
  const feedbackSeq = useRef(0);
  const feedbackEpoch = useRef(0);
  const processingRef = useRef<string | null>(null);
  processingRef.current = processing;
  const translateHoverLockRef = useRef<{
    recordId: string;
    sawTranslateOpen: boolean;
  } | null>(null);
  const copyKeydownHandled = useRef(false);
  const lastDetailCycleAtRef = useRef(0);
  const processingRevision = useRef(0);
  const mounted = useRef(true);
  const activeRef = useRef(active);
  activeRef.current = active;
  const showFeedback = useCallback((kind: ClipboardFeedbackKind, expectedEpoch?: number, options?: { coalesce?: boolean }) => {
    if (!mounted.current || !activeRef.current) return;
    if (expectedEpoch !== undefined && feedbackEpoch.current !== expectedEpoch) return;
    setFeedback((current) => {
      if (options?.coalesce && current && current.kind === kind) {
        return { ...current, refreshSeq: ++feedbackSeq.current };
      }
      const nextSeq = ++feedbackSeq.current;
      return { kind, seq: nextSeq, refreshSeq: nextSeq };
    });
  }, []);
  const handleFeedbackExpired = useCallback((seq: number) => {
    setFeedback((current) => (current?.seq === seq ? null : current));
  }, []);
  const refocus = useRef<{ id: string; previous: HTMLElement; neighbor?: string } | null>(null);
  const deleteRepeatSession = useRef<DeleteRepeatSession | null>(null);
  const deleteFailureBatch = useRef<{
    primaryId: string;
    neighborIds: Set<string | null>;
    tailNeighborId: string | null;
    fromSearch: boolean;
    epoch: number;
    repeatSession?: DeleteRepeatSession;
  } | null>(null);
  const pendingRollbackFocus = useRef<{
    id: string;
    allowedNeighbors: ReadonlySet<string | null>;
    allowSearchReturn: boolean;
  } | null>(null);
  const editorReturn = useRef<{ kind: 'row'; id: string } | { kind: 'search' } | null>(null);
  const editorDeletedNeighbor = useRef<string | null>(null);
  const rowRefs = useRef(new Map<string, HTMLButtonElement>());
  const search = useRef<HTMLInputElement>(null);
  const panel = useRef<HTMLElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const pinnedList = useRef<HTMLDivElement>(null);
  const listHandle = useRef<HistoryListHandle>(null);
  const pendingFocus = useRef<string | null>(null);
  const pendingCategoryFocus = useRef<{ origin: Element | null; scrollToFirst: boolean; syncDetail: boolean } | null>(null);
  const hoverPreviewTimer = useRef<number | null>(null);
  const hoverPreviewTarget = useRef<string | null>(null);
  const hoverPreviewOpening = useRef(false);
  const hoveredRow = useRef<string | null>(null);
  const suppressedHoverRow = useRef<string | null>(null);
  const pointerHoverLocked = useRef(false);
  const pointerHoverPos = useRef<{ x: number; y: number } | null>(null);
  const pendingDetailSelect = useRef<string | null>(null);
  const pendingHoverSelectFrame = useRef<number | null>(null);
  const pendingHoverSelectId = useRef<string | null>(null);
  const pendingRepeatSelectFrame = useRef<number | null>(null);
  const pendingRepeatSelectTarget = useRef<{ id: string; explicit: boolean } | null>(null);
  const middlePressId = useRef<string | null>(null);
  const suppressFocusPreview = useRef<string | null>(null);
  const suppressFocusNoteReveal = useRef<string | null>(null);
  const wasDetailVisible = useRef(snapshot.window.clipboardDetailVisible);
  const leftClickAction = normalizeClipboardLeftClickAction(snapshot.clipboardControls.leftClickAction);
  const middleClickAction = normalizeClipboardMiddleClickAction(snapshot.clipboardControls.middleClickAction);
  const hoverPreviewEnabled = snapshot.clipboardControls.hoverPreviewEnabled !== false;
  const hoverPreviewDelayMs = snapshot.clipboardControls.hoverPreviewDelayMs ?? DEFAULT_HOVER_PREVIEW_DELAY_MS;
  const linkPreviewEnabled = isEffectiveLinkPreviewEnabled(snapshot.clipboardControls);
  const imageFilePreviewEnabled = isSmartViewEnabled(snapshot.clipboardControls.smartViews, 'imageFilePreview');
  const prevLinkPreviewEnabled = useRef(linkPreviewEnabled);
  const prevImageFilePreviewEnabled = useRef(imageFilePreviewEnabled);
  useEffect(() => {
    if (prevLinkPreviewEnabled.current !== linkPreviewEnabled) {
      prevLinkPreviewEnabled.current = linkPreviewEnabled;
      resetFaviconSessionCache(true);
      clearDetailLinkPreviewCache();
    }
  }, [linkPreviewEnabled]);
  useEffect(() => {
    if (prevImageFilePreviewEnabled.current !== imageFilePreviewEnabled) {
      prevImageFilePreviewEnabled.current = imageFilePreviewEnabled;
      invalidateAllFilesPreviews();
      if (!imageFilePreviewEnabled) clearDetailPaletteCache();
    }
  }, [imageFilePreviewEnabled]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let removeFavicon: (() => void) | undefined;
    let removeCacheCleared: (() => void) | undefined;
    void listen<{ host: string; ready: boolean; updated?: boolean }>('clipboard_favicon_updated', ({ payload }) => {
      if (!disposed && prevLinkPreviewEnabled.current && payload?.host) {
        applyFaviconUpdate(payload.host, Boolean(payload.ready), Boolean(payload.updated));
      }
    }).then((unlisten) => {
      if (disposed) unlisten();
      else removeFavicon = unlisten;
    }).catch(() => {});
    void listen('clipboard_cache_cleared', () => {
      if (disposed) return;
      resetFaviconSessionCache(true);
      clearDetailLinkPreviewCache();
      clearDetailPaletteCache();
      clearMediaSessionCache();
    }).then((unlisten) => {
      if (disposed) unlisten();
      else removeCacheCleared = unlisten;
    }).catch(() => {});
    return () => {
      disposed = true;
      removeFavicon?.();
      removeCacheCleared?.();
    };
  }, [native]);
  const cancelHoverSelect = useCallback(() => {
    if (pendingHoverSelectFrame.current !== null) {
      window.cancelAnimationFrame(pendingHoverSelectFrame.current);
      pendingHoverSelectFrame.current = null;
    }
    pendingHoverSelectId.current = null;
  }, []);
  const cancelRepeatSelect = useCallback(() => {
    if (pendingRepeatSelectFrame.current !== null) {
      window.cancelAnimationFrame(pendingRepeatSelectFrame.current);
      pendingRepeatSelectFrame.current = null;
    }
    pendingRepeatSelectTarget.current = null;
  }, []);
  const cancelHoverPreview = useCallback(() => {
    if (hoverPreviewTimer.current !== null) {
      window.clearTimeout(hoverPreviewTimer.current);
      hoverPreviewTimer.current = null;
    }
    hoverPreviewTarget.current = null;
  }, []);
  const clearPointerNoteReveal = useCallback(() => {
    setNoteReveal((current) => (current?.mode === 'pointer' ? null : current));
  }, []);
  const clearNoteReveal = useCallback(() => {
    setNoteReveal(null);
  }, []);
  const keepSearchOnHide = snapshot.clipboardControls.keepSearchOnHide !== false;
  const keepFilterOnHide = snapshot.clipboardControls.keepFilterOnHide !== false;
  const keepSearchOnHideRef = useRef(keepSearchOnHide);
  keepSearchOnHideRef.current = keepSearchOnHide;
  const keepFilterOnHideRef = useRef(keepFilterOnHide);
  keepFilterOnHideRef.current = keepFilterOnHide;
  const blurRepeatGuard = useMemo(() => createBlurRepeatGuard(), []);
  const browser = useRecordBrowser(
    snapshot.window.recordsSession,
    active,
    list,
    () => clipboard.displayReady,
    () => clipboard.page.bands ? true : clipboard.page.records,
    kindFilter,
    () => listHandle.current?.syncScroll(),
    keepSearchOnHide,
    () => !clipboard.page.bands,
  );
  const { query, setQuery, resetQuery, bookmarkId, setBookmarkId, resetBookmark, remember, restoreScroll, clearPosition, clearPositions } = browser;
  const searchOptions = snapshot.clipboardControls.search;
  const searchKey = searchOptions && (searchOptions.mode !== 'exact' || !searchOptions.body || !searchOptions.note || !searchOptions.imageText)
    ? `${searchOptions.mode}:${+searchOptions.body}${+searchOptions.note}${+searchOptions.imageText}` : '';
  const categoryAnchors = useRef(new Map<string, RowAnchor>());
  const windowAnchor = useRef<{ key: string; anchor: RowAnchor } | null>(null);
  const windowKey = JSON.stringify([query, searchKey, kindFilter, bookmarkId]);
  const nativeDrag = useRef(false);
  const dragSession = useRef<() => boolean>(() => false);
  const clipboard = useClipboard(native, query, bookmarkId, () => (list.current?.scrollTop ?? 0) > 0, kindFilter, searchKey, active, {
    scrollTop: () => list.current?.scrollTop ?? 0,
    capture: () => {
      const anchor = listHandle.current?.captureAnchor();
      return anchor ? { id: anchor.id, preserve: () => { windowAnchor.current = { key: windowKey, anchor }; } } : null;
    },
    frozen: () => nativeDrag.current || dragSession.current(),
    deleteBurstActive: () => Boolean(deleteRepeatSession.current?.repeatActive),
  });
  useLayoutEffect(() => {
    const pending = windowAnchor.current;
    if (!pending || !clipboard.displayReady || clipboard.loading) return;
    windowAnchor.current = null;
    if (pending.key === windowKey && listHandle.current?.restoreAnchor(pending.anchor)) remember();
  }, [windowKey, clipboard.page, clipboard.displayReady, clipboard.loading]);
  useEffect(() => { categoryAnchors.current.clear(); }, [query, searchKey, snapshot.window.recordsSession]);
  const bookmarkColorById = useMemo(
    () => new Map(snapshot.bookmarkGroups.map((group) => [group.id, group.color])),
    [snapshot.bookmarkGroups],
  );
  const activeBookmarkGroup = useMemo(
    () => (bookmarkId ? snapshot.bookmarkGroups.find((group) => group.id === bookmarkId) ?? null : null),
    [bookmarkId, snapshot.bookmarkGroups],
  );
  useEffect(() => {
    if (bookmarkId && !snapshot.bookmarkGroups.some((group) => group.id === bookmarkId)) {
      setBookmarkId(null);
      setKindFilter(null);
    }
  }, [bookmarkId, snapshot.bookmarkGroups, setBookmarkId]);
  const records = clipboard.page.records;
  const menuRecord = menu ? records.find((record) => record.id === menu.id) : null;
  const menuOpen = Boolean(menu && menuRecord);
  menuOpenRef.current = menuOpen;
  useEffect(() => {
    if (menu && !menuRecord) closeMenu();
  }, [menu, menuRecord, closeMenu]);
  const canTranslateRecord = (record: ClipboardRecord) => {
    if (record.kind !== 'text' || !record.text.trim()) return false;
    if (record.textSubtype === 'link' || record.textSubtype === 'email' || record.textSubtype === 'color') return false;
    const summaryTruncated = hasAtLeastUnicodeScalars(record.text, TEXT_SUMMARY_MAX_CHARS);
    const { match } = resolveListTextDisplay(record.text, record.textSubtype, summaryTruncated, snapshot.capabilities.platform);
    return isTranslatableTextKind(match.kind);
  };
  const selection = snapshot.window.clipboardDetailVisible ? snapshot.window.clipboardDetailId : selected;
  const visibleIds = useMemo(() => new Set(records.map(({ id }) => id)), [records]);
  const ordinary = useMemo(() => records.filter((record) => !record.isPinned), [records]);
  const allUnpinned = useMemo(() => clipboard.retainedRecords.filter((record) => !record.isPinned), [clipboard.retainedRecords]);
  const pinned = useMemo(() => records.filter((record) => record.isPinned), [records]);
  const retainedPins = useMemo(() => clipboard.retainedRecords.filter((record) => record.isPinned), [clipboard.retainedRecords]);
  const ordered = useMemo(() => [...pinned, ...ordinary], [pinned, ordinary]);
  const bookmarkColorsByRecordId = useMemo(() => {
    const map = new Map<string, readonly BookmarkColorId[]>();
    if (snapshot.bookmarkGroups.length === 0) return map;
    const add = (record: ClipboardRecord) => {
      if (map.has(record.id)) return;
      const colors = resolveRecordBookmarkIds(record, snapshot.bookmarkGroups)
        .map((id) => bookmarkColorById.get(id))
        .filter((color): color is BookmarkColorId => color !== undefined);
      if (colors.length > 0) map.set(record.id, internBookmarkColors(colors));
    };
    for (const record of records) add(record);
    for (const record of clipboard.retainedRecords) add(record);
    return map;
  }, [records, clipboard.retainedRecords, snapshot.bookmarkGroups, bookmarkColorById]);
  const editingRecord = editing
    ? (ordered.find(({ id }) => id === editing.id) ?? clipboard.retainedRecords.find(({ id }) => id === editing.id) ?? null)
    : null;
  const editingBookmarkMarked = editingRecord
    ? resolveRecordBookmarkIds(editingRecord, snapshot.bookmarkGroups).length > 0
    : false;
  const editingConfirmDelete = editingRecord
    ? shouldConfirmRecordDelete(
      snapshot.clipboardControls.deleteConfirmPolicy,
      editingRecord.isPinned,
      editingBookmarkMarked,
    )
    : false;
  const editingDeleteDescription = editingRecord
    ? markedDeleteDescription(t, {
      isPinned: editingRecord.isPinned,
      isFavorite: editingBookmarkMarked,
    })
    : undefined;
  const quickPasteCandidates = useMemo(() => {
    const seen = new Set<string>();
    const ids: string[] = [];
    for (const row of pinned) {
      if (seen.has(row.id)) continue;
      seen.add(row.id);
      ids.push(row.id);
      if (ids.length === QUICK_PASTE_DIGITS.length) return ids;
    }
    const ordinaryTop = clipboard.page.homeSlotIds ?? ordinary.map((row) => row.id);
    for (const id of ordinaryTop) {
      if (seen.has(id)) continue;
      seen.add(id);
      ids.push(id);
      if (ids.length === QUICK_PASTE_DIGITS.length) break;
    }
    return ids;
  }, [pinned, ordinary, clipboard.page.homeSlotIds]);
  const quickPaste = native && snapshot.capabilities.autoPaste && !snapshot.storageError;
  const bookmarkModalOpen = groupDialog !== null || deleteGroupDialog !== null || pickerTarget !== null;
  const editorBlocked = editing !== null || bookmarkModalOpen || clearDialog !== null || pendingDelete !== null || Boolean(snapshot.window.recordsEditorOpen);
  const menuGate = useRef({ active: false, blocked: false });
  menuGate.current.active = active;
  menuGate.current.blocked = editorBlocked || pendingDelete !== null;
  const showQuickPasteHints = commandHeld && quickPaste;
  const shortcuts = useMemo(() => clipboardPanelShortcuts(snapshot), [snapshot]);
  const first = useMemo(() => records.find((record) => !record.isPinned) ?? records[0], [records]);
  const targetOnMouseMove = useRecordPointer();
  const lockPointerHover = useCallback(() => {
    pointerHoverLocked.current = true;
    targetOnMouseMove.lock(pointerHoverPos.current);
  }, [targetOnMouseMove]);
  const rearmPointerHover = useCallback((pointerPos?: { x: number; y: number } | null, lockNoteReveal = true) => {
    const pos = pointerPos ?? getLastPointerPosition();
    targetOnMouseMove.rearm(pos);
    if (lockNoteReveal && pos && (pos.x !== 0 || pos.y !== 0)) {
      pointerHoverLocked.current = true;
      pointerHoverPos.current = { x: pos.x, y: pos.y };
    }
  }, [targetOnMouseMove]);
  rearmPointerHoverRef.current = rearmPointerHover;
  const clearTranslateHoverLock = useCallback((rearm = false) => {
    const hadLock = translateHoverLockRef.current !== null;
    translateHoverLockRef.current = null;
    if (rearm && hadLock) {
      rearmPointerHoverRef.current(getLastPointerPosition(), false);
    }
  }, []);
  const beginTranslateHoverLock = useCallback((recordId: string, alreadyOpen: boolean) => {
    translateHoverLockRef.current = {
      recordId,
      sawTranslateOpen: alreadyOpen,
    };
  }, []);
  const isTranslateHoverLocked = useCallback(
    () => processingRef.current !== null || translateHoverLockRef.current !== null,
    [],
  );
  const detailLocked = snapshot.window.clipboardDetailVisible && snapshot.window.recordsBrowsing === false;
  const activeRecordId = detailLocked
    ? (snapshot.window.clipboardDetailId ?? selected)
    : (selected ?? (snapshot.window.clipboardDetailVisible ? snapshot.window.clipboardDetailId : null));
  const keyboardId = clipboard.displayReady ? (activeRecordId && visibleIds.has(activeRecordId) ? activeRecordId : first?.id) : undefined;
  const implicitActionId = (detailLocked ? snapshot.window.clipboardDetailId : null) ?? keyboardId;
  const hoverPreviewContext = useRef<{
    active: boolean;
    clipboardVisible: boolean;
    detailVisible: boolean;
    enabled: boolean;
    delayMs: number;
    blocked: boolean;
    displayReady: boolean;
    visibleIds: Set<string>;
  }>(null!);
  hoverPreviewContext.current = {
    active,
    clipboardVisible: snapshot.window.clipboardVisible,
    detailVisible: snapshot.window.clipboardDetailVisible,
    enabled: hoverPreviewEnabled,
    delayMs: hoverPreviewDelayMs,
    blocked: Boolean(editing || menuOpen || pendingDelete || bookmarkModalOpen || clearDialog),
    displayReady: clipboard.displayReady,
    visibleIds,
  };
  const openHoveredDetail = useEffectEvent((recordId: string) => {
    hoverPreviewTimer.current = null;
    hoverPreviewTarget.current = null;
    const ctx = hoverPreviewContext.current;
    if (!ctx.active || !ctx.clipboardVisible || !ctx.enabled || ctx.detailVisible || hoverPreviewOpening.current || ctx.blocked || !ctx.displayReady || !ctx.visibleIds.has(recordId) || hoveredRow.current !== recordId || suppressedHoverRow.current === recordId) return;
    if (typeof document !== 'undefined' && document.documentElement.dataset.hoverInactive === 'true') return;
    hoverPreviewOpening.current = true;
    void command('records_details_toggle', { recordId, fromHover: true }).finally(() => { hoverPreviewOpening.current = false; });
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
  useEffect(() => () => {
    clearTranslateHoverLock(false);
    cancelHoverPreview();
    cancelHoverSelect();
    cancelRepeatSelect();
  }, [clearTranslateHoverLock, cancelHoverPreview, cancelHoverSelect, cancelRepeatSelect]);
  useEffect(() => {
    const lock = translateHoverLockRef.current;
    if (!lock) return;
    const isOpenForLock = Boolean(
      snapshot.window.clipboardDetailVisible
        && snapshot.window.clipboardDetailTranslate
        && snapshot.window.clipboardDetailId === lock.recordId,
    );
    if (isOpenForLock) {
      lock.sawTranslateOpen = true;
      return;
    }
    if (lock.sawTranslateOpen) {
      clearTranslateHoverLock(true);
    }
  }, [
    snapshot.window.clipboardDetailVisible,
    snapshot.window.clipboardDetailTranslate,
    snapshot.window.clipboardDetailId,
    clearTranslateHoverLock,
  ]);
  useEffect(() => {
    if (!active) return;
    const unlockOnInteraction = () => {
      if (translateHoverLockRef.current !== null) {
        clearTranslateHoverLock(false);
      }
    };
    window.addEventListener('mousedown', unlockOnInteraction, true);
    window.addEventListener('click', unlockOnInteraction, true);
    window.addEventListener('blur', unlockOnInteraction);
    return () => {
      window.removeEventListener('mousedown', unlockOnInteraction, true);
      window.removeEventListener('click', unlockOnInteraction, true);
      window.removeEventListener('blur', unlockOnInteraction);
    };
  }, [active, clearTranslateHoverLock]);
  useEffect(() => {
    const visible = snapshot.window.clipboardDetailVisible;
    cancelHoverSelect();
    if (visible) {
      hoverPreviewOpening.current = false;
      cancelHoverPreview();
    } else if (wasDetailVisible.current && active && snapshot.window.clipboardVisible) {
      cancelRepeatSelect();
      lockPointerHover();
      suppressedHoverRow.current = hoveredRow.current;
      cancelHoverPreview();
    } else {
      cancelRepeatSelect();
    }
    wasDetailVisible.current = visible;
  }, [snapshot.window.clipboardDetailVisible, active, snapshot.window.clipboardVisible, cancelHoverPreview, cancelHoverSelect, cancelRepeatSelect]);
  useEffect(() => {
    const visible = active && snapshot.window.clipboardVisible;
    if (!visible) {
      cancelHoverPreview();
      cancelHoverSelect();
      cancelRepeatSelect();
      clearNoteReveal();
      pointerHoverLocked.current = false;
      pointerHoverPos.current = null;
      hoveredRow.current = null;
      suppressedHoverRow.current = null;
      hoverPreviewOpening.current = false;
    }
  }, [active, snapshot.window.clipboardVisible, cancelHoverPreview, cancelHoverSelect, cancelRepeatSelect, clearNoteReveal]);
  useEffect(() => {
    if (!active) return;
    const clearHoverState = () => {
      cancelHoverPreview();
      cancelHoverSelect();
      clearNoteReveal();
      pointerHoverLocked.current = false;
      pointerHoverPos.current = null;
      middlePressId.current = null;
      hoveredRow.current = null;
      suppressedHoverRow.current = null;
    };
    const unsubscribeMove = subscribeWindowMove((moving) => {
      if (moving) clearHoverState();
    });
    window.addEventListener('blur', clearHoverState);
    window.addEventListener('nami:hover-reset', clearHoverState);
    window.addEventListener('nami:window-moving', clearHoverState);
    window.addEventListener('nami:window-moved', clearHoverState);
    window.addEventListener('nami:window-resized', clearHoverState);
    document.addEventListener('mouseleave', clearHoverState);
    return () => {
      unsubscribeMove();
      window.removeEventListener('blur', clearHoverState);
      window.removeEventListener('nami:hover-reset', clearHoverState);
      window.removeEventListener('nami:window-moving', clearHoverState);
      window.removeEventListener('nami:window-moved', clearHoverState);
      window.removeEventListener('nami:window-resized', clearHoverState);
      document.removeEventListener('mouseleave', clearHoverState);
    };
  }, [active, cancelHoverPreview, cancelHoverSelect, clearNoteReveal]);
  useEffect(() => { cancelHoverPreview(); }, [hoverPreviewEnabled, hoverPreviewDelayMs, snapshot.window.recordsSession, cancelHoverPreview]);
  useEffect(() => {
    if (editorBlocked || menuOpen || pendingDelete) {
      cancelHoverPreview();
      cancelHoverSelect();
      cancelRepeatSelect();
      clearNoteReveal();
      middlePressId.current = null;
    }
  }, [editorBlocked, menuOpen, pendingDelete, cancelHoverPreview, cancelHoverSelect, cancelRepeatSelect, clearNoteReveal]);
  const wasModalBlocked = useRef(false);
  useEffect(() => {
    const modalBlocked = editorBlocked || pendingDelete !== null;
    if (wasModalBlocked.current && !modalBlocked) {
      rearmPointerHover(undefined, false);
    }
    wasModalBlocked.current = modalBlocked;
  }, [editorBlocked, pendingDelete, rearmPointerHover]);
  const detailTranslateActive = Boolean(snapshot.window.clipboardDetailVisible && snapshot.window.clipboardDetailTranslate);
  const overlayBlocked = editorBlocked
    || pendingDelete !== null
    || menuOpen
    || detailTranslateActive
    || Boolean(snapshot.shortcutsDisabled);
  const overlayBlockedRef = useRef(overlayBlocked);
  overlayBlockedRef.current = overlayBlocked;
  useLayoutEffect(() => {
    if (overlayBlocked) setCommandHeld(false);
  }, [overlayBlocked]);
  useEffect(() => {
    if (!active) { setCommandHeld(false); return; }
    const primaryModKey = snapshot.capabilities.primaryModifier === 'meta' ? 'Meta' : 'Control';
    // Cross-platform: DOM overlay check synchronously catches single-webview Windows detail modals
    // before records_editor_set echoes snapshot.window.recordsEditorOpen back.
    const hasBlockingOverlay = () => overlayBlockedRef.current
      || filterOpenRef.current
      || shortcutsOpenRef.current
      || Boolean(document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR));
    const down = (event: KeyboardEvent) => {
      const quickMod = isQuickPasteModifier(event, snapshot.capabilities.primaryModifier);
      // Cross-platform: Windows WebView2 auto-repeats Control keydown while held; require a fresh
      // non-repeat press so closing an overlay while Control is still down cannot flash badges.
      const wantsActivate = !event.repeat && quickMod && event.key === primaryModKey;
      if (!wantsActivate && !commandHeldRef.current) return;
      if (hasBlockingOverlay()) {
        if (commandHeldRef.current) setCommandHeld(false);
        return;
      }
      if (wantsActivate) setCommandHeld(true);
      else if (!quickMod) setCommandHeld(false);
    };
    const up = (event: KeyboardEvent) => {
      if (!commandHeldRef.current) return;
      if (!isQuickPasteModifier(event, snapshot.capabilities.primaryModifier) || hasBlockingOverlay()) {
        setCommandHeld(false);
      }
    };
    const reset = () => {
      if (commandHeldRef.current) setCommandHeld(false);
    };
    window.addEventListener('keydown', down, true);
    window.addEventListener('keyup', up, true);
    window.addEventListener('blur', reset);
    window.addEventListener(CLIPBOARD_CLEAR_COMMAND_HINTS_EVENT, reset);
    return () => {
      window.removeEventListener('keydown', down, true);
      window.removeEventListener('keyup', up, true);
      window.removeEventListener('blur', reset);
      window.removeEventListener(CLIPBOARD_CLEAR_COMMAND_HINTS_EVENT, reset);
    };
  }, [active, snapshot.capabilities.primaryModifier]);
  const settleDeleteBurstRef = useRef(clipboard.settleDeleteBurst);
  settleDeleteBurstRef.current = clipboard.settleDeleteBurst;
  const flushPendingDeletesRef = useRef(clipboard.flushPendingDeletes);
  flushPendingDeletesRef.current = clipboard.flushPendingDeletes;
  const resetTransientState = useCallback(() => {
    ++operation.current;
    ++feedbackEpoch.current;
    ++processingRevision.current;
    pendingCategoryFocus.current = null;
    pendingRollbackFocus.current = null;
    deleteFailureBatch.current = null;
    middlePressId.current = null;
    discardDeleteRepeatSession();
    setDeleteBurstVisualActive(false);
    filterOpenRef.current = false;
    shortcutsOpenRef.current = false;
    blurRepeatGuard.reset();
    setCommandHeld(false);
    setEditing(null);
    setGroupDialog(null);
    setDeleteGroupDialog(null);
    setClearDialog(null);
    ++clearDialogSeqRef.current;
    clearRequestBusyRef.current = false;
    setPickerTarget(null);
    closeMenu();
    setPendingDelete(null);
    clearNoteReveal();
    clearTranslateHoverLock(false);
    setProcessing(null);
    setFeedback(null);
    setSession((value) => value + 1);
  }, [clearTranslateHoverLock, closeMenu, clearNoteReveal]);
  const resetOnHide = useCallback((includeQuery: boolean) => {
    setSelected(null);
    if (includeQuery && !keepSearchOnHideRef.current) resetQuery();
    if (!keepFilterOnHideRef.current) {
      setKindFilter(null);
      resetBookmark();
    }
    if (!keepSearchOnHideRef.current || !keepFilterOnHideRef.current) clearPositions();
  }, [resetQuery, resetBookmark, clearPositions]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    void listen<{ label: string; visible: boolean }>('window://visibility', ({ payload }) => {
      if (disposed || payload.label !== 'clipboard' || snapshot.window.recordsSession !== undefined) return;
      resetTransientState();
      resetOnHide(true);
      setFilterDismiss((value) => value + 1);
      list.current?.scrollTo(0, 0); pinnedList.current?.scrollTo(0, 0);
      if (!payload.visible) (document.activeElement as HTMLElement | null)?.blur();
    }).then((unlisten) => { if (disposed) unlisten(); else remove = unlisten; }).catch(() => {});
    return () => { disposed = true; remove?.(); };
  }, [native, snapshot.window.recordsSession, resetTransientState, resetOnHide]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; ++operation.current; }; }, []);
  useEffect(() => { clearTranslateHoverLock(false); cancelHoverPreview(); cancelHoverSelect(); cancelRepeatSelect(); closeMenu(); clearNoteReveal(); middlePressId.current = null; }, [query, bookmarkId, kindFilter, clearTranslateHoverLock, cancelHoverPreview, cancelHoverSelect, cancelRepeatSelect, closeMenu, clearNoteReveal]);
  useEffect(() => {
    if (!menuOpen) return;
    const dismiss = (event: Event) => {
      if (!(event.target instanceof Element && event.target.closest('.record-context-menu-keys'))) closeMenu();
    };
    window.addEventListener('scroll', dismiss, true);
    return () => window.removeEventListener('scroll', dismiss, true);
  }, [menuOpen, closeMenu]);
  const prevRecordsSession = useRef(snapshot.window.recordsSession);
  useLayoutEffect(() => {
    const sessionChanged = prevRecordsSession.current !== snapshot.window.recordsSession;
    prevRecordsSession.current = snapshot.window.recordsSession;
    if (!sessionChanged) return;
    resetOnHide(false);
  }, [snapshot.window.recordsSession, resetOnHide]);
  useEffect(() => {
    clearMediaSessionCache();
    resetTransientState();
    setFilterDismiss((value) => value + 1);
    return () => { clearMediaSessionCache(); };
  }, [snapshot.window.recordsSession, resetTransientState]);
  useEffect(() => { if (!active) { clearTranslateHoverLock(false); resetTransientState(); } }, [active, clearTranslateHoverLock, resetTransientState]);
  useRecordsOpenFocus(search, active, snapshot.window.clipboardVisible, snapshot.window.recordsFocus, snapshot.clipboardControls.recordsOpenFocus === 'list',
    clipboard.displayReady, !clipboard.loading, setSelected, keyboardId);
  const clipboardReadySent = useRef(false);
  const canSignalClipboardReady = native && active && ((clipboard.displayReady && !clipboard.loading) || clipboard.error);
  useLayoutEffect(() => {
    if (!canSignalClipboardReady || clipboardReadySent.current) return;
    void document.documentElement.offsetHeight;
    let cancelled = false;
    let raf1 = 0;
    let raf2 = 0;
    const notifyReady = () => {
      if (cancelled || clipboardReadySent.current) return;
      clipboardReadySent.current = true;
      void invoke('clipboard_ready').catch(() => {});
    };
    raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(notifyReady);
    });
    const timer = window.setTimeout(notifyReady, 32);
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(raf1);
      window.cancelAnimationFrame(raf2);
      window.clearTimeout(timer);
    };
  }, [canSignalClipboardReady]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const remove = listen<string>('clipboard_note_requested', ({ payload }) => {
      if (!disposed) { closeMenu(); setPendingDelete(null); setClearDialog(null); ++clearDialogSeqRef.current; setEditing({ id: payload }); }
    });
    return () => { disposed = true; void remove.then((unlisten) => unlisten()).catch(() => {}); };
  }, [native, closeMenu]);

  function previewRecord(id: string, explicit = false) {
    if (explicit) {
      cancelHoverSelect();
      cancelRepeatSelect();
    }
    if (!explicit && snapshot.window.recordsBrowsing === false) return;
    if (!snapshot.window.clipboardDetailVisible || (!explicit && (snapshot.window.clipboardDetailId === id || pendingDetailSelect.current === id)) || editorBlocked) return;
    pendingDetailSelect.current = id;
    void command('clipboard_details_select', { recordId: id, ...(explicit ? { browsing: true } : {}) });
  }
  const previewRecordRef = useRef(previewRecord);
  previewRecordRef.current = previewRecord;
  const scheduleHoverSelect = useCallback((id: string) => {
    pendingHoverSelectId.current = id;
    if (pendingHoverSelectFrame.current === null) {
      pendingHoverSelectFrame.current = window.requestAnimationFrame(() => {
        pendingHoverSelectFrame.current = null;
        const nextId = pendingHoverSelectId.current;
        pendingHoverSelectId.current = null;
        if (nextId) previewRecordRef.current(nextId);
      });
    }
  }, []);
  const flushRepeatSelect = useCallback(() => {
    if (pendingRepeatSelectFrame.current !== null) {
      window.cancelAnimationFrame(pendingRepeatSelectFrame.current);
      pendingRepeatSelectFrame.current = null;
    }
    const target = pendingRepeatSelectTarget.current;
    pendingRepeatSelectTarget.current = null;
    if (target && activeRef.current) {
      previewRecordRef.current(target.id, target.explicit);
    }
  }, []);
  const scheduleRepeatSelect = useCallback((id: string, explicit = false) => {
    pendingRepeatSelectTarget.current = { id, explicit };
    if (pendingRepeatSelectFrame.current === null) {
      pendingRepeatSelectFrame.current = window.requestAnimationFrame(() => {
        pendingRepeatSelectFrame.current = null;
        const target = pendingRepeatSelectTarget.current;
        pendingRepeatSelectTarget.current = null;
        if (target && activeRef.current) {
          previewRecordRef.current(target.id, target.explicit);
        }
      });
    }
  }, []);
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
    if (deleteRepeatSession.current?.repeatActive) return;
    if (pendingDetailSelect.current && records.some(({ id }) => id === pendingDetailSelect.current)) return;
    if (snapshot.window.clipboardDetailId && records.some(({ id }) => id === snapshot.window.clipboardDetailId)) return;
    if ((first?.id ?? null) !== (snapshot.window.clipboardDetailId ?? null)) void command('clipboard_details_select', { recordId: first?.id ?? null });
  }, [active, snapshot.window.clipboardDetailVisible, snapshot.window.clipboardDetailId, records, clipboard.loading, clipboard.displayReady, first, command]);
  async function toggleDetails() {
    if (!snapshot.window.clipboardDetailVisible) {
      if (ordered.length === 0) return;
      const targetId = keyboardId ?? null;
      if (targetId) setSelected(targetId);
      await command('records_details_toggle', targetId ? { recordId: targetId } : undefined);
      return;
    }
    await command('records_details_toggle');
  }

  function notifyFileMissing(recordId: string) {
    invalidateFilesPreview(recordId);
    dispatchLocalClipboardFileStatus(recordId, 'list');
  }

  async function useRecord(recordId: string, action: 'paste' | 'pastePlain' | 'pastePaths' | 'activate') {
    if (!native || !snapshot.capabilities.autoPaste) return;
    ++operation.current;
    const epoch = feedbackEpoch.current;
    setSelected(recordId);
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_use', { recordId, action });
      if (!mounted.current) return;
      if (result.code === 'clipboard_file_missing' || result.code === 'clipboard_file_denied') {
        notifyFileMissing(recordId);
      } else if (result.copyStatus === 'current' && snapshot.clipboardControls.promoteOnPaste !== false) {
        clipboard.noteCopied(recordId);
      }
      const feedbackKind = resolvePasteFeedbackKind(result, Boolean(snapshot.window.clipboardPinned));
      if (feedbackKind) showFeedback(feedbackKind, epoch);
    } catch {
      showFeedback('pasteFailed', epoch);
    }
  }

  const executeMouseAction = useEffectEvent((recordId: string, action: Exclude<ClipboardMiddleClickAction, 'none'>) => {
    if (action === 'paste') {
      if (snapshot.window.clipboardPinned) previewRecord(recordId, true);
      void useRecord(recordId, 'activate');
      return;
    }
    if (action === 'copy') {
      void copyRecord(recordId);
      return;
    }
    setSelected(recordId);
    void command('records_details_toggle', { recordId });
  });

  async function copyRecord(recordId: string) {
    if (!native || snapshot.storageError || !snapshot.capabilities.clipboardWrite) return;
    ++operation.current;
    const epoch = feedbackEpoch.current;
    setSelected(recordId);
    try {
      const result = await invoke<ClipboardResult>('clipboard_record_copy', { recordId });
      const kind = resolveCopyFeedbackKind(result);
      if (kind === 'copyFileMissing' || kind === 'copyFileDenied') notifyFileMissing(recordId);
      if (kind) showFeedback(kind, epoch);
    } catch {
      showFeedback('copyFailed', epoch);
    }
  }

  async function dragRecord(recordId: string) {
    if (!native || !snapshot.capabilities.clipboardDrag) return;
    ++operation.current;
    const epoch = feedbackEpoch.current;
    try {
      nativeDrag.current = true;
      await invoke('clipboard_record_drag', { recordId });
    } catch (error) {
      const fileFeedback = resolveClipboardFileErrorFeedback(error);
      if (fileFeedback) {
        notifyFileMissing(recordId);
        showFeedback(fileFeedback, epoch);
      }
    } finally { nativeDrag.current = false; clipboard.thaw(); }
  }

  async function processRecord(recordId: string, action: 'translate'): Promise<boolean> {
    if (!native || processing !== null) return false;
    const current = ++operation.current;
    const revision = ++processingRevision.current;
    const epoch = feedbackEpoch.current;
    const alreadyOpen = Boolean(
      snapshot.window.clipboardDetailVisible
        && snapshot.window.clipboardDetailTranslate
        && snapshot.window.clipboardDetailId === recordId,
    );
    cancelHoverPreview();
    cancelHoverSelect();
    setSelected(recordId);
    beginTranslateHoverLock(recordId, alreadyOpen);
    setProcessing(recordId);
    try {
      await invoke('clipboard_record_process', { recordId, action });
      return mounted.current && operation.current === current;
    } catch {
      clearTranslateHoverLock(false);
      showFeedback('actionFailed', epoch);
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
    localModalOpen: editing !== null || pendingDelete !== null || bookmarkModalOpen || clearDialog !== null,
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
      clearTranslateHoverLock(false);
      setProcessing(null);
    },
  });
  function focusRow(id: string, preview = true, revealOnFocus = false) {
    setSelected(id);
    const button = rowRefs.current.get(id);
    if (button) {
      pendingFocus.current = null;
      if (!preview) suppressFocusPreview.current = id;
      if (!revealOnFocus) suppressFocusNoteReveal.current = id;
      try {
        button.focus();
      } finally {
        if (suppressFocusPreview.current === id) suppressFocusPreview.current = null;
        if (suppressFocusNoteReveal.current === id) suppressFocusNoteReveal.current = null;
      }
      return;
    }
    if (listHandle.current?.scrollToId(id, 'instant')) pendingFocus.current = id;
  }
  function focusKeyboardRow(id: string, coalesceRepeat = false) {
    clearTranslateHoverLock(false);
    if (coalesceRepeat) {
      focusRow(id, false, true);
      scheduleRepeatSelect(id, snapshot.window.recordsBrowsing === false);
      return;
    }
    cancelRepeatSelect();
    const previousActive = document.activeElement;
    focusRow(id, true, true);
    if (snapshot.window.recordsBrowsing === false || (previousActive === rowRefs.current.get(id) && snapshot.window.clipboardDetailId !== id)) {
      previewRecord(id, snapshot.window.recordsBrowsing === false);
    }
  }
  const edgeFocus = useRef<{ id: string; step: number; key: string; origin: Element | null } | null>(null);
  useLayoutEffect(() => {
    const edge = edgeFocus.current;
    if (!edge || clipboard.loading) return;
    edgeFocus.current = null;
    if (!active || edge.key !== windowKey || (document.activeElement !== edge.origin && document.activeElement !== document.body)) return;
    const index = ordered.findIndex(row => row.id === edge.id);
    const next = index >= 0 ? ordered[index + edge.step] : null;
    if (next && (edge.step > 0 || !next.isPinned)) focusKeyboardRow(next.id);
  }, [clipboard.loading, ordered, windowKey, active]);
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
    if (next && visibleIds.has(next)) focusRow(next, true);
    else search.current?.focus();
  });
  useLayoutEffect(() => {
    const pending = pendingRollbackFocus.current;
    if (!pending) return;
    if (!active || editorBlocked) {
      pendingRollbackFocus.current = null;
      return;
    }
    if (!visibleIds.has(pending.id)) return;
    pendingRollbackFocus.current = null;
    const activeEl = document.activeElement;
    const activeRowId = activeEl instanceof Element
      ? activeEl.closest<HTMLElement>('[data-record-id]')?.dataset.recordId ?? null
      : null;
    if (
      activeEl === document.body
      || activeEl === null
      || (pending.allowSearchReturn && activeEl === search.current)
      || (activeRowId !== null && (activeRowId === pending.id || pending.allowedNeighbors.has(activeRowId)))
    ) {
      const button = rowRefs.current.get(pending.id);
      if (button) button.focus({ preventScroll: true });
    }
  });
  useLayoutEffect(() => {
    if (editorBlocked || !editorReturn.current) return;
    const target = editorReturn.current;
    editorReturn.current = null;
    if (!active) return;
    if (document.activeElement instanceof Element && document.activeElement.closest('.history-filter-popover')) return;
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
    nextBookmarkId: string | null,
    nextKind: ClipboardKind | null,
    options: { focusFirst?: boolean; scrollToFirst?: boolean } = {},
  ) {
    if (nextBookmarkId === bookmarkId && nextKind === kindFilter) return;
    clearTranslateHoverLock(false);
    remember();
    const nextKey = JSON.stringify([query, searchKey, nextKind, nextBookmarkId]);
    categoryAnchors.current.delete(windowKey);
    if (clipboard.page.bands && clipboard.displayReady && (clipboard.page.hasNewer || (list.current?.scrollTop ?? 0) > 0)) {
      const anchor = listHandle.current?.captureAnchor();
      if (anchor) categoryAnchors.current.set(windowKey, anchor);
      if (categoryAnchors.current.size > 16) categoryAnchors.current.delete(categoryAnchors.current.keys().next().value!);
    }
    if (options.scrollToFirst) {
      clearPosition(nextBookmarkId, nextKind);
      clipboard.forgetWindow(nextKind, nextBookmarkId);
      categoryAnchors.current.delete(nextKey);
    }
    const saved = categoryAnchors.current.get(nextKey);
    windowAnchor.current = saved ? { key: nextKey, anchor: saved } : null;
    setSelected(null);
    setBookmarkId(nextBookmarkId);
    setKindFilter(nextKind);
    const shouldFocus = options.focusFirst ?? (document.activeElement !== search.current);
    pendingCategoryFocus.current = shouldFocus
      ? {
        origin: document.activeElement,
        scrollToFirst: Boolean(options.scrollToFirst),
        syncDetail: true,
      }
      : null;
  }

  async function requestDeleteBookmarkGroup(group: BookmarkGroup) {
    if (!native || deletingGroupRef.current !== null) return;
    deletingGroupRef.current = group.id;
    const op = operation.current;
    const epoch = feedbackEpoch.current;
    try {
      const count = await invoke<number>('bookmark_group_record_count', { id: group.id });
      if (!mounted.current || operation.current !== op) return;
      setDeleteGroupDialog({ group, count: Math.max(0, count), busy: false, error: null });
    } catch {
      showFeedback('actionFailed', epoch);
    } finally {
      if (deletingGroupRef.current === group.id) deletingGroupRef.current = null;
    }
  }

  async function confirmDeleteBookmarkGroup(group: BookmarkGroup) {
    if (deletingGroupRef.current !== null) return;
    if (!native) {
      setDeleteGroupDialog(null);
      return;
    }
    deletingGroupRef.current = group.id;
    const op = operation.current;
    setDeleteGroupDialog((current) => (current && current.group.id === group.id ? { ...current, busy: true, error: null } : current));
    try {
      await invoke('bookmark_group_delete', { id: group.id, deleteRecords: false });
      if (!mounted.current || operation.current !== op) return;
      editorReturn.current = keyboardId ? { kind: 'row', id: keyboardId } : { kind: 'search' };
      setDeleteGroupDialog(null);
      showFeedback('deleted', feedbackEpoch.current);
      if (bookmarkId === group.id) applyCategoryFilter(null, null, { focusFirst: false, scrollToFirst: true });
    } catch {
      if (mounted.current && operation.current === op) {
        setDeleteGroupDialog((current) => (
          current && current.group.id === group.id
            ? { ...current, busy: false, error: t('clipboardFeedbackActionFailed') }
            : current
        ));
      }
    } finally {
      if (deletingGroupRef.current === group.id) deletingGroupRef.current = null;
    }
  }

  async function openClearHistoryDialog(returnToSearch: boolean) {
    if (!canClearHistory || clearRequestBusyRef.current) return;
    closeMenu();
    setFilterDismiss((value) => value + 1);
    clearRequestBusyRef.current = true;
    const seq = ++clearDialogSeqRef.current;
    const op = operation.current;
    const epoch = feedbackEpoch.current;
    try {
      const result = await invoke<{ count: number; token: string; categories?: [number, number, number] }>('clipboard_clear_preview');
      if (!mounted.current || operation.current !== op || clearDialogSeqRef.current !== seq) return;
      const ordinaryCount = result.categories?.[0] ?? result.count;
      if (result.count <= 0 || ordinaryCount <= 0) {
        showFeedback('clearEmpty', epoch);
        return;
      }
      setClearDialog({
        preview: {
          total: result.count,
          ordinary: ordinaryCount,
          protectedCount: Math.max(0, result.count - ordinaryCount),
          token: result.token,
        },
        busy: false,
        returnToSearch,
      });
    } catch {
      if (!mounted.current || operation.current !== op || clearDialogSeqRef.current !== seq) return;
      showFeedback('clearFailed', epoch);
    } finally {
      clearRequestBusyRef.current = false;
    }
  }

  function clearDialogReturnTarget(returnToSearch: boolean) {
    if (returnToSearch) return { kind: 'search' as const };
    return keyboardId ? { kind: 'row' as const, id: keyboardId } : { kind: 'search' as const };
  }

  async function confirmClearHistory() {
    if (!clearDialog || clearRequestBusyRef.current || clearDialog.preview.ordinary <= 0) return;
    clearRequestBusyRef.current = true;
    const seq = clearDialogSeqRef.current;
    const op = operation.current;
    const epoch = feedbackEpoch.current;
    const token = clearDialog.preview.token;
    const returnTarget = clearDialogReturnTarget(clearDialog.returnToSearch);
    setClearDialog((current) => (current ? { ...current, busy: true } : current));
    try {
      const result = await invoke<{ removed: number; mediaCleanupFailed?: boolean }>('clipboard_clear_apply', { scope: 'ordinary', token });
      if (!mounted.current || operation.current !== op || clearDialogSeqRef.current !== seq) return;
      setClearDialog(null);
      editorReturn.current = returnTarget;
      if (result.removed > 0) {
        showFeedback('clearedOrdinary', epoch);
      }
    } catch (error) {
      if (!mounted.current || operation.current !== op || clearDialogSeqRef.current !== seq) return;
      const code = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
      setClearDialog(null);
      editorReturn.current = returnTarget;
      showFeedback(code.includes('clipboard_cleanup_changed') ? 'clearChanged' : 'clearFailed', epoch);
    } finally {
      clearRequestBusyRef.current = false;
    }
  }

  function openContextMenu(record: ClipboardRecord, x: number, y: number) {
    const seq = ++menuSeq.current;
    if (record.kind !== 'text' || !usableShortcut('openTarget') || !mayHaveTextOpenTarget(record.text, snapshot.capabilities.platform)) {
      menuOpenRef.current = true;
      setMenu({ id: record.id, x, y, seq, openTargetKind: null });
      return;
    }
    const openRevision = operation.current;
    void clipboardOpenTarget(record.id, false)
      .then((kind) => normalizeTextOpenTargetKind(kind))
      .catch(() => null)
      .then((openTargetKind) => {
        if (!mounted.current || !menuGate.current.active || menuGate.current.blocked || menuSeq.current !== seq || operation.current !== openRevision) return;
        menuOpenRef.current = true;
        setMenu({ id: record.id, x, y, seq, openTargetKind });
      });
  }

  async function openRecordTarget(recordId: string) {
    const epoch = feedbackEpoch.current;
    try {
      const openedKind = await clipboardOpenTarget(recordId, true);
      if (openedKind) showFeedback('opened', epoch);
    } catch (error) {
      const fileFeedback = resolveClipboardFileErrorFeedback(error);
      if (fileFeedback) {
        notifyFileMissing(recordId);
        showFeedback(fileFeedback, epoch);
      } else {
        showFeedback('actionFailed', epoch);
      }
    }
  }

  async function applyRecordBookmarks(
    recordId: string,
    targetBookmarkIds: string[] | ((current: ClipboardRecord | undefined) => string[]),
  ): Promise<boolean> {
    const epoch = feedbackEpoch.current;
    let resolvedIds: string[] = [];
    const ok = await clipboard.setBookmarks(recordId, (current) => {
      resolvedIds = typeof targetBookmarkIds === 'function' ? targetBookmarkIds(current) : targetBookmarkIds;
      return resolvedIds;
    });
    if (!ok) {
      showFeedback('actionFailed', epoch);
      return false;
    }
    showFeedback(resolvedIds.length > 0 ? 'bookmarked' : 'unbookmarked', epoch);
    return true;
  }

  function clearDeleteRepeatTimers(current: DeleteRepeatSession | null) {
    if (!current) return;
    if (current.stepTimer !== null) {
      window.clearTimeout(current.stepTimer);
      current.stepTimer = null;
    }
    if (current.settleTimer !== null) {
      window.clearTimeout(current.settleTimer);
      current.settleTimer = null;
    }
  }
  const settleDeleteRepeatEffects = useEffectEvent((current: DeleteRepeatSession, preferredTargetId?: string | null) => {
    clearDeleteRepeatTimers(current);
    const wasRepeatActive = current.repeatActive;
    current.repeatActive = false;
    current.budgetRemaining = 0;
    setDeleteBurstVisualActive(false);
    if (current.settled) return;
    current.settled = true;
    clipboard.flushPendingDeletes();
    if (wasRepeatActive && activeRef.current) {
      const deletedIds = current.deletedIds;
      const isSurviving = (id: string | null | undefined): id is string =>
        Boolean(id && !deletedIds.has(id) && visibleIds.has(id));
      const candidate = preferredTargetId !== undefined
        ? preferredTargetId
        : (current.survivingId ?? selected ?? keyboardId ?? first?.id ?? null);
      const fallback = (first && !deletedIds.has(first.id) ? first.id : null)
        ?? ordered.find(({ id }) => !deletedIds.has(id))?.id
        ?? null;
      const targetId = isSurviving(candidate) ? candidate : fallback;
      if (!current.fromSearch) {
        if (targetId) {
          focusRow(targetId, false);
        } else {
          setSelected(null);
          search.current?.focus();
        }
      } else {
        setSelected(targetId);
      }
      if (clipboard.displayReady && snapshot.window.clipboardDetailVisible) {
        if (targetId) {
          previewRecord(targetId, snapshot.window.recordsBrowsing === false);
        } else if (snapshot.window.clipboardDetailId !== null) {
          void command('clipboard_details_select', { recordId: null });
        }
      }
      showFeedback('deleted', current.epoch, { coalesce: true });
    }
    clipboard.settleDeleteBurst();
  });
  const endDeleteRepeatSession = useEffectEvent((preferredTargetId?: string | null) => {
    const current = deleteRepeatSession.current;
    if (!current) return;
    clearDeleteRepeatTimers(current);
    current.stopped = true;
    deleteRepeatSession.current = null;
    settleDeleteRepeatEffects(current, preferredTargetId);
  });
  const endDeleteRepeatSessionRef = useRef(endDeleteRepeatSession);
  endDeleteRepeatSessionRef.current = endDeleteRepeatSession;
  function discardDeleteRepeatSession() {
    const current = deleteRepeatSession.current;
    if (!current) return;
    clearDeleteRepeatTimers(current);
    current.stopped = true;
    current.settled = true;
    current.repeatActive = false;
    current.budgetRemaining = 0;
    deleteRepeatSession.current = null;
    setDeleteBurstVisualActive(false);
    flushPendingDeletesRef.current();
    settleDeleteBurstRef.current();
  }
  function scheduleDeleteRepeatPreRefill(current: DeleteRepeatSession) {
    if (current.settleTimer !== null) {
      window.clearTimeout(current.settleTimer);
      current.settleTimer = null;
    }
    current.settleTimer = window.setTimeout(() => {
      current.settleTimer = null;
      if (deleteRepeatSession.current === current && !current.repeatActive) {
        // Cross-platform: macOS swallows Backspace keyup under Meta; replenish single-tap deletes
        // without disarming hold-delete for users whose OS initial repeat delay exceeds 550ms.
        clipboard.settleDeleteBurst();
      }
    }, DELETE_REPEAT_SINGLE_REFILL_MS);
  }
  function scheduleDeleteRepeatSettle(current: DeleteRepeatSession, delayMs: number) {
    if (current.settleTimer !== null) {
      window.clearTimeout(current.settleTimer);
      current.settleTimer = null;
    }
    current.settleTimer = window.setTimeout(() => {
      current.settleTimer = null;
      if (deleteRepeatSession.current === current) {
        endDeleteRepeatSession();
      }
    }, delayMs);
  }
  useEffect(() => {
    if (overlayBlocked) endDeleteRepeatSession();
  }, [overlayBlocked]);
  useEffect(() => {
    pendingRollbackFocus.current = null;
    discardDeleteRepeatSession();
  }, [query, bookmarkId, kindFilter]);
  useEffect(() => () => {
    discardDeleteRepeatSession();
  }, []);

  const handleDeleteFailure = useEffectEvent((
    recordId: string,
    neighborId: string | null,
    fromSearch: boolean,
    epoch: number,
    repeatSession: DeleteRepeatSession | undefined,
    outcome: ClipboardUpdateOutcome,
  ) => {
    if (refocus.current?.id === recordId) {
      refocus.current = null;
    }
    if (repeatSession) {
      repeatSession.deletedIds.delete(recordId);
    }
    const failureIndex = outcome.failureIndex ?? 0;
    const failureCount = outcome.failureCount ?? 1;
    if (failureIndex === 0 || !deleteFailureBatch.current) {
      deleteFailureBatch.current = {
        primaryId: recordId,
        neighborIds: new Set([neighborId]),
        tailNeighborId: neighborId,
        fromSearch,
        epoch,
        repeatSession,
      };
    } else {
      deleteFailureBatch.current.neighborIds.add(neighborId);
      deleteFailureBatch.current.tailNeighborId = neighborId;
      if (repeatSession && !deleteFailureBatch.current.repeatSession) {
        deleteFailureBatch.current.repeatSession = repeatSession;
      }
    }
    if (failureIndex < failureCount - 1) return;

    const failed = deleteFailureBatch.current;
    deleteFailureBatch.current = null;
    const failedIds = new Set(outcome.failedIds ?? [failed.primaryId]);
    const activeRepeat = Boolean(failed.repeatSession && deleteRepeatSession.current === failed.repeatSession);
    if (activeRepeat && failed.repeatSession) {
      clearDeleteRepeatTimers(failed.repeatSession);
      failed.repeatSession.stopped = true;
      failed.repeatSession.settled = true;
      failed.repeatSession.repeatActive = false;
      failed.repeatSession.budgetRemaining = 0;
      for (const id of failedIds) {
        failed.repeatSession.deletedIds.delete(id);
      }
      deleteRepeatSession.current = null;
      setDeleteBurstVisualActive(false);
    }

    const matchesTarget = (id: string | null) =>
      id === failed.tailNeighborId
      || failed.neighborIds.has(id)
      || (id !== null && failedIds.has(id));

    setSelected((curr) => (activeRepeat || matchesTarget(curr) ? failed.primaryId : curr));
    if (snapshot.window.clipboardDetailVisible) {
      const currentDetail = pendingDetailSelect.current ?? snapshot.window.clipboardDetailId ?? null;
      if (activeRepeat || matchesTarget(currentDetail)) {
        previewRecordRef.current(failed.primaryId, snapshot.window.recordsBrowsing === false);
      }
    }
    if (!failed.fromSearch) {
      pendingRollbackFocus.current = {
        id: failed.primaryId,
        allowedNeighbors: failed.neighborIds,
        allowSearchReturn: failed.tailNeighborId === null,
      };
    }
    if (activeRepeat) {
      clipboard.settleDeleteBurst();
    }
    showFeedback('actionFailed', failed.epoch, { coalesce: true });
  });

  function commitDelete(
    record: ClipboardRecord,
    origin: HTMLElement | null,
    options?: {
      batch?: boolean;
      deferRefill?: boolean;
      suppressPreview?: boolean;
      suppressDomFocus?: boolean;
      suppressToast?: boolean;
      repeatSession?: DeleteRepeatSession;
      survivingOverride?: string | null;
      remainingOrdinaryAfterOverride?: number;
    },
  ) {
    if (processing === record.id) return;
    const epoch = feedbackEpoch.current;
    const repeatSession = options?.repeatSession;
    const shouldPrefetch = Boolean(repeatSession && !record.isPinned && clipboard.page.hasMore && !clipboard.loading);
    const needsIndex = options?.survivingOverride === undefined
      || (shouldPrefetch && options?.remainingOrdinaryAfterOverride === undefined);
    const index = needsIndex ? ordered.findIndex(({ id }) => id === record.id) : -1;
    const neighborId = options?.survivingOverride !== undefined
      ? options.survivingOverride
      : (index >= 0 ? (ordered[index + 1] ?? ordered[index - 1])?.id ?? null : null);
    const fromRow = Boolean(origin?.closest('article'));
    const startedFromSearch = Boolean(
      repeatSession ? repeatSession.fromSearch : (origin === search.current || document.activeElement === search.current),
    );
    if (repeatSession) {
      repeatSession.survivingId = neighborId;
    }
    if (shouldPrefetch) {
      // `ordered` is `[...pinned, ...ordinary]`, so every item after an unpinned record is unpinned.
      const remainingOrdinaryAfter = options?.remainingOrdinaryAfterOverride !== undefined
        ? options.remainingOrdinaryAfterOverride
        : (index >= 0 ? Math.max(0, ordered.length - 1 - index) : 0);
      if (remainingOrdinaryAfter < DELETE_REPEAT_LOW_WATER_RECORDS) {
        void clipboard.loadMore('older');
      }
    }
    if (fromRow && origin && !options?.suppressDomFocus) {
      refocus.current = {
        id: record.id,
        previous: origin,
        neighbor: neighborId ?? undefined,
      };
    } else {
      const activeSearchSession = Boolean(
        repeatSession
        && repeatSession.fromSearch
        && deleteRepeatSession.current === repeatSession,
      );
      if (activeSearchSession || options?.suppressDomFocus) {
        setSelected(neighborId);
      } else {
        setSelected((curr) => (curr === record.id ? neighborId : curr));
      }
      if (!options?.suppressPreview && snapshot.window.clipboardDetailVisible) {
        if (neighborId) {
          previewRecordRef.current(neighborId, snapshot.window.recordsBrowsing === false);
        } else if (snapshot.window.clipboardDetailId !== null) {
          void command('clipboard_details_select', { recordId: null });
        }
      }
    }
    if (!options?.suppressToast) {
      showFeedback('deleted', epoch);
    }
    void clipboard.update(record.id, 'delete', (outcome) => {
      if (outcome.ok) return;
      handleDeleteFailure(record.id, neighborId, startedFromSearch, epoch, repeatSession, outcome);
    }, {
      batch: Boolean(options?.batch),
      deferRefill: Boolean(options?.deferRefill || options?.batch || repeatSession),
    });
  }

  const pumpDeleteRepeatStepRef = useRef<(session: DeleteRepeatSession, now: number) => void>(() => {});
  function scheduleDeleteRepeatStep(session: DeleteRepeatSession, delayMs: number) {
    if (session.stepTimer !== null) {
      window.clearTimeout(session.stepTimer);
    }
    session.stepTimer = window.setTimeout(() => {
      session.stepTimer = null;
      pumpDeleteRepeatStepRef.current(session, performance.now());
    }, delayMs);
  }
  const pumpDeleteRepeatStep = useEffectEvent((session: DeleteRepeatSession, now: number) => {
    if (session.stepTimer !== null) {
      window.clearTimeout(session.stepTimer);
      session.stepTimer = null;
    }
    if (deleteRepeatSession.current !== session || session.stopped || session.settled || session.budgetRemaining <= 0) {
      return;
    }
    const targetInterval = deleteRepeatStepIntervalMs(session.deletedCount + 1);
    const waitMs = session.deletedCount === 1
      ? 0
      : Math.max(0, (session.lastStepAt + targetInterval) - now);
    if (waitMs > 0) {
      scheduleDeleteRepeatStep(session, waitMs);
      return;
    }
    if (clipboard.pendingDeleteCount() >= MAX_PENDING_DELETES) {
      scheduleDeleteRepeatStep(session, DELETE_REPEAT_LOAD_WAIT_MS);
      return;
    }

    const remainingOrdered = ordered.filter(({ id }) => !session.deletedIds.has(id));
    if (remainingOrdered.length !== session.lastLoadWaitCount) {
      session.loadWaitAttempts = 0;
      session.lastLoadWaitCount = remainingOrdered.length;
    }
    const waitForOlderPageOrStop = (): boolean => {
      if (session.startedPinned || clipboard.queryError !== null || (!clipboard.loading && !clipboard.page.hasMore)) {
        return false;
      }
      if (!clipboard.loading) {
        if (session.loadWaitAttempts >= DELETE_REPEAT_MAX_LOAD_WAIT_ATTEMPTS) {
          return false;
        }
        session.loadWaitAttempts += 1;
        session.lastLoadWaitCount = remainingOrdered.length;
        void clipboard.loadMore('older');
      }
      scheduleDeleteRepeatStep(session, DELETE_REPEAT_LOAD_WAIT_MS);
      return true;
    };

    let nextTargetId = session.nextTargetId;
    if (nextTargetId && session.deletedIds.has(nextTargetId)) {
      nextTargetId = null;
    }
    if (!nextTargetId && !session.startedPinned) {
      if (clipboard.queryError !== null) {
        session.stopped = true;
        settleDeleteRepeatEffects(session, session.survivingId);
        return;
      }
      if (clipboard.loading) {
        scheduleDeleteRepeatStep(session, DELETE_REPEAT_LOAD_WAIT_MS);
        return;
      }
      if (session.survivingId) {
        const survivingIndex = remainingOrdered.findIndex(({ id }) => id === session.survivingId);
        const loadedNext = survivingIndex >= 0 ? remainingOrdered[survivingIndex + 1] : undefined;
        if (loadedNext && !loadedNext.isPinned) {
          nextTargetId = loadedNext.id;
        }
      }
      if (!nextTargetId) {
        const firstUnpinned = remainingOrdered.find((record) => !record.isPinned);
        if (firstUnpinned) {
          nextTargetId = firstUnpinned.id;
        }
      }
    }
    if (!nextTargetId) {
      if (waitForOlderPageOrStop()) return;
      session.stopped = true;
      settleDeleteRepeatEffects(session, session.survivingId);
      return;
    }

    const nextIndex = remainingOrdered.findIndex(({ id }) => id === nextTargetId);
    const nextRecord = nextIndex >= 0 ? remainingOrdered[nextIndex] : undefined;
    if (!nextRecord) {
      if (waitForOlderPageOrStop()) return;
      session.stopped = true;
      settleDeleteRepeatEffects(session, session.survivingId);
      return;
    }

    const nextBookmarkMarked = resolveRecordBookmarkIds(nextRecord, snapshot.bookmarkGroups).length > 0;
    const hitsBoundary = nextRecord.isPinned !== session.startedPinned
      || processing === nextRecord.id
      || shouldConfirmRecordDelete(snapshot.clipboardControls.deleteConfirmPolicy, nextRecord.isPinned, nextBookmarkMarked);
    if (hitsBoundary) {
      // Stop cleanly on protected/section boundary without popping a confirmation dialog mid-hold.
      session.stopped = true;
      if (!session.fromSearch) {
        focusRow(nextRecord.id, false);
      } else {
        setSelected(nextRecord.id);
      }
      settleDeleteRepeatEffects(session, nextRecord.id);
      return;
    }

    cancelHoverPreview();
    cancelHoverSelect();
    lockPointerHover();
    clearPointerNoteReveal();

    const afterNext = remainingOrdered[nextIndex + 1];
    const nextDownwardId = afterNext && afterNext.isPinned === session.startedPinned ? afterNext.id : null;
    const nextSurvivingId = (remainingOrdered[nextIndex + 1] ?? remainingOrdered[nextIndex - 1])?.id ?? null;
    const remainingOrdinaryAfter = Math.max(0, remainingOrdered.length - 1 - nextIndex);

    if (!session.repeatActive) {
      session.repeatActive = true;
      setDeleteBurstVisualActive(true);
    }
    scheduleDeleteRepeatSettle(session, DELETE_REPEAT_SETTLE_MS);
    session.budgetRemaining = Math.max(0, session.budgetRemaining - 1);
    session.lastStepAt = now;
    session.deletedCount += 1;
    session.loadWaitAttempts = 0;
    session.deletedIds.add(nextRecord.id);
    session.nextTargetId = nextDownwardId;
    if (now - session.lastToastAt >= DELETE_REPEAT_TOAST_REFRESH_MS) {
      session.lastToastAt = now;
      showFeedback('deleted', session.epoch, { coalesce: true });
    }

    commitDelete(nextRecord, null, {
      batch: true,
      deferRefill: true,
      suppressPreview: true,
      suppressDomFocus: true,
      suppressToast: true,
      repeatSession: session,
      survivingOverride: nextSurvivingId,
      remainingOrdinaryAfterOverride: remainingOrdinaryAfter,
    });

    if (nextDownwardId === null && (session.startedPinned || !clipboard.page.hasMore)) {
      // Reached the final record in this section: settle cleanly without reversing upward.
      session.stopped = true;
      settleDeleteRepeatEffects(session, nextSurvivingId);
      return;
    }

    if (session.budgetRemaining > 0 && !session.stopped) {
      const nextDelay = deleteRepeatStepIntervalMs(session.deletedCount + 1);
      scheduleDeleteRepeatStep(session, nextDelay);
    }
  });
  pumpDeleteRepeatStepRef.current = pumpDeleteRepeatStep;
  function updateRecord(record: ClipboardRecord, action: 'favorite' | 'pin' | 'delete', source?: HTMLElement | null): Promise<boolean> | boolean {
    if (action === 'delete') {
      if (processing === record.id) return false;
      const returnToSearch = document.activeElement === search.current;
      const origin = source === undefined
        ? (document.activeElement instanceof HTMLElement ? document.activeElement : null)
        : source;
      const bookmarkMarked = resolveRecordBookmarkIds(record, snapshot.bookmarkGroups).length > 0;
      if (shouldConfirmRecordDelete(snapshot.clipboardControls.deleteConfirmPolicy, record.isPinned, bookmarkMarked)) {
        setPendingDelete({ record, source: origin, returnToSearch });
        return false;
      }
      commitDelete(record, origin);
      return true;
    }
    if (action === 'favorite') {
      const groups = snapshot.bookmarkGroups;
      setSelected(record.id);
      if (groups.length === 0) {
        const returnToSearch = document.activeElement === search.current;
        setGroupDialog({ mode: 'create', assignRecordId: record.id, baseBookmarkIds: [], returnToSearch });
        return false;
      }
      if (groups.length === 1) {
        const only = groups[0];
        return applyRecordBookmarks(
          record.id,
          (current) => (resolveRecordBookmarkIds(current ?? record, groups).includes(only.id) ? [] : [only.id]),
        );
      }
      const returnToSearch = document.activeElement === search.current;
      setPickerTarget({ record, returnToSearch });
      return false;
    }
    if (action === 'pin') {
      const origin = source ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
      if (origin?.closest('article')) refocus.current = { id: record.id, previous: origin };
    }
    setSelected(record.id);
    const epoch = feedbackEpoch.current;
    return clipboard.update(record.id, action, ({ ok, isPinned }) => {
      if (!ok) {
        showFeedback('actionFailed', epoch);
        return;
      }
      if (action === 'pin') {
        const nextPinned = isPinned ?? !record.isPinned;
        showFeedback(nextPinned ? 'pinned' : 'unpinned', epoch);
      }
    });
  }

  function delegateDetailCopyOrPaste(targetRecordId: string, actionType: 'copy' | 'paste'): boolean {
    if (!snapshot.window.clipboardVisible
      || !snapshot.window.clipboardDetailVisible
      || snapshot.window.clipboardDetailId !== targetRecordId) {
      return false;
    }
    if (native && snapshot.capabilities.nativeHistory) {
      const recentCycle = Date.now() - lastDetailCycleAtRef.current < 250;
      if (snapshot.window.clipboardDetailTranslate || snapshot.window.clipboardDetailDerived || recentCycle) {
        void invoke('clipboard_detail_action_trigger', { action: actionType }).catch(() => {});
        return true;
      }
      return false;
    }
    return dispatchClipboardDetailAction(actionType === 'copy' ? 'derivedCopy' : 'derivedPaste');
  }
  const handleClipboardKeyDown = useEffectEvent((key: KeyboardEvent) => {
    if (!active || menuOpen || editorBlocked || pendingDelete || key.defaultPrevented || composing.current || key.isComposing || key.keyCode === 229 || key.key === 'Dead') return;
    if (document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) return;
    const target = key.target;
    const fromPage = target === document.body || target === document.documentElement || target === document || target === window;
    if (!fromPage && !(target instanceof Node && panel.current?.contains(target))) return;
    const input = search.current;
    const fromSearch = target === input;
    if (!fromSearch && target instanceof HTMLElement && target.closest('input, textarea, [contenteditable=true]')) return;
    const fromRecord = target instanceof HTMLButtonElement && target.classList.contains('history-row-select');
    const inRow = target instanceof Element ? target.closest<HTMLElement>('[data-record-id]') : null;
    const plain = !key.altKey && !key.ctrlKey && !key.metaKey && !key.shiftKey;
    const shiftOnly = key.shiftKey && !key.altKey && !key.ctrlKey && !key.metaKey;
    const enter = key.key === 'Enter';
    const space = key.key === ' ' || key.code === 'Space';
    if (!fromRecord && target instanceof HTMLButtonElement && plain && (enter || space && !inRow)) {
      if (key.repeat) key.preventDefault();
      return;
    }
    const action = clipboardKeyAction(shortcuts, key);
    if (key.repeat
      && deleteRepeatSession.current
      && matchesDeleteRepeatEvent(deleteRepeatSession.current, key)
      && action !== 'delete') {
      // Cross-platform: after deleting the last row focuses search, suppress trailing custom-key repeats
      // so held delete keys never type into or edit the search box.
      key.preventDefault();
      return;
    }
    if (deleteRepeatSession.current
      && action !== 'delete'
      && key.key !== 'Meta'
      && key.key !== 'Control'
      && key.key !== 'Alt'
      && key.key !== 'Shift') {
      endDeleteRepeatSession();
    }
    const keyRepeat = blurRepeatGuard.isRepeat(key);
    const globalBinding = clipboardGlobalBindings(snapshot).some((binding) => matchesBinding(binding, key));
    if (!action && globalBinding) return;

    if (key.key === 'Home' || key.key === 'End') {
      key.preventDefault();
      return;
    }

    const detailPageDir = !action ? detailPageScrollDirection(key) : null;
    const isPageKey = key.key === 'PageDown' || key.key === 'PageUp' || key.code === 'PageDown' || key.code === 'PageUp';
    if (!action && (isPageKey || detailPageDir !== null)) {
      if (isPageKey || snapshot.window.clipboardDetailVisible) {
        key.preventDefault();
      }
      if (detailPageDir && snapshot.window.clipboardDetailVisible) {
        if (native && snapshot.capabilities.nativeHistory) {
          void invoke('clipboard_detail_action_trigger', { action: detailPageDir }).catch(() => {});
        } else {
          dispatchClipboardDetailAction(detailPageDir);
        }
      }
      if (isPageKey || snapshot.window.clipboardDetailVisible) {
        return;
      }
    }

    if (!snapshot.shortcutsDisabled && !action && isClipboardClearHistoryKey(key, snapshot.capabilities.primaryModifier)) {
      key.preventDefault();
      if (!key.repeat && canClearHistory) void openClearHistoryDialog(fromSearch);
      return;
    }

    if (!snapshot.shortcutsDisabled && shiftOnly && !action && key.key === 'Tab') {
      key.preventDefault();
      if (!key.repeat) setFilterToggle((value) => value + 1);
      return;
    }

    if (!snapshot.shortcutsDisabled && plain && !action && key.key === 'Tab') {
      key.preventDefault();
      if (!key.repeat && snapshot.window.clipboardDetailVisible) {
        lastDetailCycleAtRef.current = Date.now();
        if (native && snapshot.capabilities.nativeHistory) {
          void invoke('clipboard_detail_view_cycle').catch(() => {});
        } else {
          dispatchClipboardDetailAction('cycleView');
        }
      }
      return;
    }

    const quickSlot = !snapshot.shortcutsDisabled && quickPaste && isQuickPasteModifier(key, snapshot.capabilities.primaryModifier) ? quickPasteDigitSlot(key.code, shortcuts, snapshot) : null;
    if (quickSlot !== null) {
      key.preventDefault();
      const id = quickPasteCandidates[quickSlot - 1];
      if (!keyRepeat && clipboard.displayReady && !clipboard.writeError && !clipboard.queryError && !snapshot.storageError && id) {
        blurRepeatGuard.arm(key.code || key.key);
        void useRecord(id, 'paste');
      }
      return;
    }

    const categoryDirection = clipboardCategoryArrowDirection(shortcuts, snapshot, key, input);
    if (categoryDirection) {
      key.preventDefault();
      if (key.repeat) return;
      const categories: (null | ClipboardKind | `bookmark:${string}`)[] = [
        null,
        'text',
        'image',
        'files',
        'link',
        'email',
        'color',
        ...snapshot.bookmarkGroups.map((group) => `bookmark:${group.id}` as const),
      ];
      const currentCategory = bookmarkId ? (`bookmark:${bookmarkId}` as const) : kindFilter;
      const categoryIndex = Math.max(0, categories.indexOf(currentCategory));
      const next = categories[(categoryIndex + (categoryDirection > 0 ? 1 : categories.length - 1)) % categories.length];
      const nextBookmarkId = next && next.startsWith('bookmark:') ? next.slice('bookmark:'.length) : null;
      const nextKind = next && !next.startsWith('bookmark:') ? (next as ClipboardKind) : null;
      applyCategoryFilter(nextBookmarkId, nextKind, { focusFirst: true, scrollToFirst: true });
      return;
    }

    const navigating = plain && !action && (key.key === 'ArrowDown' || key.key === 'ArrowUp');
    const id = inRow?.dataset.recordId ?? (navigating ? keyboardId : implicitActionId);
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

    if (navigating) {
      key.preventDefault();
      if (!record) return;
      cancelHoverPreview();
      cancelHoverSelect();
      lockPointerHover();
      clearPointerNoteReveal();
      const step = key.key === 'ArrowDown' ? 1 : -1;
      const next = ordered[index + step];
      const seekNewer = step < 0 && record.id === ordinary[0]?.id && clipboard.page.hasNewer;
      if (seekNewer || (step > 0 && !next && clipboard.page.hasMore)) {
        edgeFocus.current = { id: record.id, step, key: windowKey, origin: document.activeElement };
        void clipboard.loadMore(seekNewer ? 'newer' : 'older');
        return;
      }
      if (next) {
        focusKeyboardRow(next.id, key.repeat);
      } else if (!fromRecord) {
        focusRow(record.id, !key.repeat, true);
      } else {
        setNoteReveal(record.title && record.kind !== 'image' ? { mode: 'keyboard', id: record.id } : null);
      }
      return;
    }

    if (action === 'preview') {
      if (record || snapshot.window.clipboardDetailVisible) {
        key.preventDefault();
        if (!key.repeat) {
          if (!snapshot.window.clipboardDetailVisible && record) setSelected(record.id);
          void command('records_details_toggle', record ? { recordId: record.id } : undefined);
        }
        return;
      }
      if (fromSearch && space && plain && !input?.value) {
        key.preventDefault();
        return;
      }
    }

    if (fromSearch && !input?.value && space && !key.metaKey && !key.ctrlKey && !key.altKey) {
      key.preventDefault();
      return;
    }

    if (!action && enter) {
      if (plain || target instanceof HTMLButtonElement) key.preventDefault();
      if (record && !keyRepeat && plain) {
        blurRepeatGuard.arm(key.code || key.key);
        if (delegateDetailCopyOrPaste(record.id, 'paste')) return;
        previewRecord(record.id, true);
        void useRecord(record.id, 'activate');
      }
      return;
    }

    if (!snapshot.shortcutsDisabled && !action && isClipboardCopyKey(key, snapshot.capabilities.primaryModifier)) {
      if (hasActiveTextSelection(target)) return;
      if (record && native && !snapshot.storageError && snapshot.capabilities.clipboardWrite) {
        key.preventDefault();
        copyKeydownHandled.current = true;
        queueMicrotask(() => { copyKeydownHandled.current = false; });
        if (!key.repeat) {
          if (delegateDetailCopyOrPaste(record.id, 'copy')) return;
          void copyRecord(record.id);
        }
      }
      return;
    }

    if (action && action !== 'preview'
      && !(fromSearch && key.key === 'Backspace' && input?.value && action !== 'delete')) {
      if (action === 'delete') {
        if (key.repeat) {
          const repeatSession = deleteRepeatSession.current;
          if (!repeatSession || !matchesDeleteRepeatEvent(repeatSession, key)) {
            if (!fromSearch) key.preventDefault();
            return;
          }
          // Cross-platform: handle matching hold-delete heartbeats before checking `record`, so
          // locked detail state or empty pagination windows never truncate an active burst, and
          // trailing repeats after deleting the final search match never wipe the search query.
          key.preventDefault();
          if (!usableShortcut('delete')) return;
          if (repeatSession.stopped || repeatSession.settled) return;
          // Cross-platform: reset idle settle timer on every matching repeat event (macOS swallows Backspace keyup under Meta).
          if (repeatSession.repeatActive) {
            scheduleDeleteRepeatSettle(repeatSession, DELETE_REPEAT_SETTLE_MS);
          }
          const now = performance.now();
          if (repeatSession.lastHeartbeatAt !== null) {
            const delta = now - repeatSession.lastHeartbeatAt;
            if (delta >= 15 && delta <= 400) {
              repeatSession.osCadenceMs = Math.max(
                DELETE_REPEAT_MIN_OS_CADENCE_MS,
                Math.min(DELETE_REPEAT_MAX_OS_CADENCE_MS, delta),
              );
            }
          }
          repeatSession.lastHeartbeatAt = now;
          const targetInterval = deleteRepeatStepIntervalMs(repeatSession.deletedCount + 1);
          const grantedSteps = repeatSession.deletedCount < DELETE_REPEAT_RAMP_START_COUNT
            ? 1
            : Math.max(
              1,
              Math.min(
                DELETE_REPEAT_MAX_HEARTBEAT_BUDGET,
                Math.ceil(repeatSession.osCadenceMs / targetInterval),
              ),
            );
          // Refresh bounded per-heartbeat budget without accumulating backlog so swallowed macOS
          // Backspace keyup stops automatically within at most one OS repeat cadence.
          repeatSession.budgetRemaining = grantedSteps;
          pumpDeleteRepeatStep(repeatSession, now);
          return;
        }
        if (!record) {
          if (!fromSearch) key.preventDefault();
          return;
        }
        key.preventDefault();
        if (!usableShortcut('delete')) return;
        const now = performance.now();
        endDeleteRepeatSession();
        if (processing === record.id) return;
        const bookmarkMarked = resolveRecordBookmarkIds(record, snapshot.bookmarkGroups).length > 0;
        const origin = !fromSearch ? (target instanceof HTMLButtonElement ? target : rowButton ?? null) : null;
        if (shouldConfirmRecordDelete(snapshot.clipboardControls.deleteConfirmPolicy, record.isPinned, bookmarkMarked)) {
          setPendingDelete({ record, source: origin, returnToSearch: fromSearch });
          return;
        }
        cancelHoverPreview();
        cancelHoverSelect();
        lockPointerHover();
        clearPointerNoteReveal();
        const nextInOrder = ordered[index + 1];
        const sameSectionNext = nextInOrder && nextInOrder.isPinned === record.isPinned ? nextInOrder.id : null;
        const nextSession: DeleteRepeatSession = {
          code: key.code || key.key,
          metaKey: key.metaKey,
          ctrlKey: key.ctrlKey,
          altKey: key.altKey,
          shiftKey: key.shiftKey,
          fromSearch,
          startedPinned: record.isPinned,
          lastStepAt: now,
          lastToastAt: now,
          lastHeartbeatAt: null,
          osCadenceMs: DELETE_REPEAT_DEFAULT_OS_CADENCE_MS,
          budgetRemaining: 0,
          deletedCount: 1,
          deletedIds: new Set([record.id]),
          repeatActive: false,
          stopped: sameSectionNext === null && (record.isPinned || !clipboard.page.hasMore),
          settled: false,
          nextTargetId: sameSectionNext,
          survivingId: (ordered[index + 1] ?? ordered[index - 1])?.id ?? null,
          loadWaitAttempts: 0,
          lastLoadWaitCount: Math.max(0, ordered.length - 1),
          stepTimer: null,
          settleTimer: null,
          epoch: feedbackEpoch.current,
        };
        deleteRepeatSession.current = nextSession;
        scheduleDeleteRepeatPreRefill(nextSession);
        commitDelete(record, origin, { deferRefill: true, repeatSession: nextSession });
        return;
      }
      endDeleteRepeatSession();
      if (!record) {
        if (!fromSearch) key.preventDefault();
        return;
      }
      key.preventDefault();
      if ((action === 'pastePlain' ? keyRepeat : key.repeat) || !usableShortcut(action)) return;
      if (action === 'openTarget') { if (record.kind !== 'image' || record.hasFilePaths) void openRecordTarget(record.id); }
      else if (action === 'pastePlain') {
        if (record.kind === 'text') { blurRepeatGuard.arm(key.code || key.key); previewRecord(record.id, true); void useRecord(record.id, 'pastePlain'); }
        else if (record.kind === 'files' || (record.kind === 'image' && record.hasFilePaths)) { blurRepeatGuard.arm(key.code || key.key); previewRecord(record.id, true); void useRecord(record.id, 'pastePaths'); }
      }
      else if (action === 'note') setEditing({ id: record.id });
      else if (action === 'translate') {
        if (canTranslateRecord(record)) void processRecord(record.id, 'translate');
      } else {
        updateRecord(record, action, !fromSearch ? rowButton : null);
      }
      return;
    }

    if ((space && target instanceof HTMLButtonElement) || isNonNamiClipboardBrowserKey(key, snapshot.capabilities.primaryModifier, fromSearch)) {
      key.preventDefault();
    }
  });
  const handleClipboardCopy = useEffectEvent((event: ClipboardEvent) => {
    if (!active || menuOpen || editorBlocked || pendingDelete || event.defaultPrevented || composing.current) return;
    if (copyKeydownHandled.current) return;
    if (document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) return;
    const rawTarget = event.target;
    const targetElement = eventTargetElement(rawTarget);
    const fromPage = rawTarget === document.body || rawTarget === document.documentElement || rawTarget === document || rawTarget === window;
    if (!fromPage && !(rawTarget instanceof Node && panel.current?.contains(rawTarget))) return;
    const input = search.current;
    const fromSearch = rawTarget === input;
    if (!fromSearch && targetElement?.closest('input, textarea, [contenteditable=true]')) return;
    if (hasActiveTextSelection(rawTarget)) return;
    if (isClipboardCopyBindingTaken(shortcuts, snapshot)) return;
    const inRow = targetElement?.closest<HTMLElement>('[data-record-id]') ?? null;
    const id = inRow?.dataset.recordId ?? implicitActionId;
    const index = ordered.findIndex((record) => record.id === id);
    const record = clipboard.displayReady ? ordered[index] : undefined;
    if (record && native && !snapshot.storageError && snapshot.capabilities.clipboardWrite) {
      event.preventDefault();
      if (delegateDetailCopyOrPaste(record.id, 'copy')) return;
      void copyRecord(record.id);
    }
  });
  useEffect(() => {
    if (!active) {
      blurRepeatGuard.reset();
      return;
    }
    const keydown = (event: KeyboardEvent) => handleClipboardKeyDown(event);
    const keyup = (event: KeyboardEvent) => {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        flushRepeatSelect();
      }
      if (deleteRepeatSession.current && isDeleteRepeatReleaseEvent(deleteRepeatSession.current, event)) {
        endDeleteRepeatSession();
      }
      blurRepeatGuard.onKeyUp(event.code || event.key);
    };
    const copy = (event: ClipboardEvent) => handleClipboardCopy(event);
    const blur = () => {
      flushRepeatSelect();
      endDeleteRepeatSession();
      blurRepeatGuard.onBlur();
    };
    const pointerDown = () => {
      if (deleteRepeatSession.current) endDeleteRepeatSession();
    };
    window.addEventListener('keydown', keydown);
    window.addEventListener('keyup', keyup);
    window.addEventListener('copy', copy);
    window.addEventListener('blur', blur);
    window.addEventListener('pointerdown', pointerDown, true);
    return () => {
      window.removeEventListener('keydown', keydown);
      window.removeEventListener('keyup', keyup);
      window.removeEventListener('copy', copy);
      window.removeEventListener('blur', blur);
      window.removeEventListener('pointerdown', pointerDown, true);
    };
  }, [active, blurRepeatGuard, flushRepeatSelect]);
  useEffect(() => {
    if (!active) return;
    const onLocalFeedback = (event: Event) => {
      const detail = (event as CustomEvent<unknown>).detail;
      if (isClipboardFeedbackKind(detail)) showFeedback(detail);
    };
    const onLocalFileStatus = (event: Event) => {
      const detail = (event as CustomEvent<ClipboardFileStatusDetail | undefined>).detail;
      if (detail && detail.source !== 'list' && typeof detail.recordId === 'string') {
        invalidateFilesPreview(detail.recordId);
      }
    };
    window.addEventListener(CLIPBOARD_FEEDBACK_EVENT, onLocalFeedback);
    window.addEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
    if (!native) {
      return () => {
        window.removeEventListener(CLIPBOARD_FEEDBACK_EVENT, onLocalFeedback);
        window.removeEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
      };
    }
    let disposed = false;
    const subscription = listen<unknown>('clipboard_feedback', ({ payload }) => {
      if (!disposed && isClipboardFeedbackKind(payload)) showFeedback(payload);
    });
    const fileStatusSubscription = listen<unknown>('clipboard_file_status_changed', ({ payload }) => {
      if (!disposed && typeof payload === 'string' && payload) invalidateFilesPreview(payload);
    });
    return () => {
      disposed = true;
      window.removeEventListener(CLIPBOARD_FEEDBACK_EVENT, onLocalFeedback);
      window.removeEventListener(CLIPBOARD_FILE_STATUS_EVENT, onLocalFileStatus);
      void subscription.then((remove) => remove()).catch(() => {});
      void fileStatusSubscription.then((remove) => remove()).catch(() => {});
    };
  }, [active, native, showFeedback]);
  useEffect(() => {
    if (!active) return;
    const resetComposition = () => { composing.current = false; closeMenu(); };
    window.addEventListener('blur', resetComposition);
    return () => {
      resetComposition();
      window.removeEventListener('blur', resetComposition);
    };
  }, [active, closeMenu]);

  function pointerLeftRow(event: ReactPointerEvent<HTMLElement>, recordId: string) {
    const next = event.relatedTarget;
    if (next instanceof Node && event.currentTarget.contains(next)) return;
    if (hoverPreviewTarget.current === recordId) cancelHoverPreview();
    if (hoveredRow.current === recordId) hoveredRow.current = null;
    if (next instanceof Element && next.closest('.clipboard-panel .history-row')) return;
    suppressedHoverRow.current = null;
  }
  function loadNearEnd(element: HTMLDivElement, itemsOffsetTop = 0) {
    if (!element.clientHeight) return;
    const prefetchMargin = Math.max(
      180,
      Math.round(Math.min(element.clientHeight * 1.25, element.scrollHeight * 0.45)),
    );
    if (clipboard.page.hasNewer && element.scrollTop - itemsOffsetTop < prefetchMargin) void clipboard.loadMore('newer');
    else if (element.scrollHeight - element.scrollTop - element.clientHeight < prefetchMargin) void clipboard.loadMore();
  }
  const draggableRows = native && snapshot.capabilities.clipboardDrag && !editorBlocked && !menuOpen;
  const canReorderBase = native && !query.trim() && !editorBlocked && !menuOpen && !pendingDelete && clipboard.displayReady && !clipboard.writeError && !clipboard.queryError && !snapshot.storageError && processing === null;
  const canReorderPinned = canReorderBase && pinned.length >= 2;
  const canReorderFavorites = canReorderBase && Boolean(bookmarkId) && !kindFilter && ordinary.length >= 2;
  const reorder = useClipboardReorder({
    enabledPinned: canReorderPinned,
    enabledFavorites: canReorderFavorites,
    canExternalDrag: draggableRows,
    listRef: list,
    pinnedListRef: pinnedList,
    listHandleRef: listHandle,
    pinnedRecords: pinned,
    ordinaryRecords: ordinary,
    onCommit: async (scope, recordId, beforeId, afterId) => {
      const epoch = feedbackEpoch.current;
      const ok = await clipboard.reorder(scope, recordId, beforeId, afterId);
      if (!ok) showFeedback('actionFailed', epoch);
      return ok;
    },
    onExternalDrag: (id) => {
      cancelHoverPreview();
      cancelHoverSelect();
      clearNoteReveal();
      void dragRecord(id);
    },
    onDragActivate: () => {
      cancelHoverPreview();
      cancelHoverSelect();
      clearNoteReveal();
    },
    onNearEnd: loadNearEnd,
  });

  dragSession.current = reorder.isReordering;
  useEffect(() => { if (!reorder.activeDragId) clipboard.thaw(); }, [reorder.activeDragId]);

  function revealHoveredNote(event: ReactMouseEvent<HTMLElement>, record: ClipboardRecord) {
    if (reorder.isReordering()) return;
    if (!record.title || record.kind === 'image') {
      setNoteReveal(null);
      return;
    }
    if (isWindowHoverSuppressed(event.nativeEvent) || event.buttons !== 0 || !active || editorBlocked || menuOpen || pendingDelete || !clipboard.displayReady || !visibleIds.has(record.id)) {
      return;
    }
    setNoteReveal({ mode: 'pointer', id: record.id });
  }

  function canRevealFromPointerEnter(event: ReactMouseEvent<HTMLElement>): boolean {
    const x = event.clientX;
    const y = event.clientY;
    const hasCoords = Number.isFinite(x) && Number.isFinite(y);
    if (!pointerHoverLocked.current) {
      if (hasCoords) pointerHoverPos.current = { x, y };
      return true;
    }
    if (!hasCoords) return false;
    const last = pointerHoverPos.current;
    if (last === null) {
      if (shouldConsumeRearmedPointer(event.nativeEvent)) {
        pointerHoverPos.current = { x, y };
        return false;
      }
      pointerHoverLocked.current = false;
      pointerHoverPos.current = { x, y };
      return true;
    }
    if (last.x === x && last.y === y) return false;
    pointerHoverLocked.current = false;
    pointerHoverPos.current = { x, y };
    return true;
  }

  const rowHandlersRef = useRef<ClipboardRowHandlers>(null!);
  rowHandlersRef.current = {
    onFocusRow: (record) => {
      cancelHoverSelect();
      setSelected(record.id);
      const pointerFocus = typeof document !== 'undefined' && document.documentElement.dataset.focusModality === 'pointer';
      const suppressed = suppressFocusNoteReveal.current === record.id;
      if (!suppressed) {
        if (!pointerFocus && record.title && record.kind !== 'image') {
          setNoteReveal({ mode: 'keyboard', id: record.id });
        } else {
          setNoteReveal((current) => (current?.mode === 'pointer' && current.id === record.id ? current : null));
        }
      }
      if (suppressFocusPreview.current === record.id) return;
      cancelRepeatSelect();
      previewRecord(record.id);
    },
    onBlurRow: (id) => {
      setNoteReveal((current) => (current?.mode === 'keyboard' && current.id === id ? null : current));
    },
    onMouseEnterRow: (event, record) => {
      if (deleteRepeatSession.current?.repeatActive || isTranslateHoverLocked()) return;
      if (!canRevealFromPointerEnter(event)) return;
      revealHoveredNote(event, record);
    },
    onMouseDownRow: (event, id) => {
      cancelHoverPreview();
      cancelHoverSelect();
      cancelRepeatSelect();
      suppressedHoverRow.current = id;
      if (event.button === 1) {
        event.preventDefault();
        middlePressId.current = id;
      } else {
        middlePressId.current = null;
      }
    },
    onMouseUpRow: (event, id) => {
      if (event.button !== 1) return;
      const pressedId = middlePressId.current;
      middlePressId.current = null;
      if (pressedId !== id || middleClickAction === 'none' || editorBlocked || menuOpen || pendingDelete) return;
      event.preventDefault();
      executeMouseAction(id, middleClickAction);
    },
    onAuxClickRow: (event) => {
      if (event.button === 1) event.preventDefault();
    },
    onMouseMoveRow: (event, record) => {
      if (deleteRepeatSession.current?.repeatActive || reorder.isReordering()) return;
      if (isWindowHoverSuppressed(event.nativeEvent) || !active || editorBlocked || menuOpen || isTranslateHoverLocked() || !clipboard.displayReady || !visibleIds.has(record.id)) return;
      let moved = false;
      suppressFocusNoteReveal.current = record.id;
      try {
        moved = targetOnMouseMove(event, () => {
          if (detailLocked) return;
          setSelected(record.id);
          if (snapshot.window.clipboardDetailVisible) scheduleHoverSelect(record.id);
        });
      } finally {
        if (suppressFocusNoteReveal.current === record.id) suppressFocusNoteReveal.current = null;
      }
      if (moved) {
        pointerHoverLocked.current = false;
        if (Number.isFinite(event.clientX) && Number.isFinite(event.clientY)) {
          pointerHoverPos.current = { x: event.clientX, y: event.clientY };
        }
        hoveredRow.current = record.id;
        if (suppressedHoverRow.current && suppressedHoverRow.current !== record.id) suppressedHoverRow.current = null;
        scheduleHoverPreview(record.id);
        revealHoveredNote(event, record);
      }
    },
    onPointerLeaveRow: pointerLeftRow,
    onMouseLeaveRow: (id) => {
      if (middlePressId.current === id) middlePressId.current = null;
      if (hoverPreviewTarget.current === id) cancelHoverPreview();
      if (hoveredRow.current === id) hoveredRow.current = null;
      setNoteReveal((current) => (current?.mode === 'pointer' && current.id === id ? null : current));
    },
    onContextMenuRow: (event, id) => {
      event.preventDefault();
      middlePressId.current = null;
      const record = records.find((item) => item.id === id);
      if (record) openContextMenu(record, event.clientX, event.clientY);
    },
    onRowRef: (id, element) => {
      if (element) {
        rowRefs.current.set(id, element);
        if (pendingFocus.current === id && active && visibleIds.has(id)) {
          pendingFocus.current = null;
          if (pendingRepeatSelectTarget.current?.id === id) {
            suppressFocusPreview.current = id;
            try {
              element.focus({ preventScroll: true });
            } finally {
              if (suppressFocusPreview.current === id) suppressFocusPreview.current = null;
            }
          } else {
            element.focus({ preventScroll: true });
          }
        }
      } else {
        rowRefs.current.delete(id);
      }
    },
    onDragStartRow: (event, id) => {
      if (!native || !snapshot.capabilities.clipboardDrag || editorBlocked || menuOpen) return;
      cancelHoverPreview();
      cancelHoverSelect();
      cancelRepeatSelect();
      clearNoteReveal();
      event.preventDefault();
      void dragRecord(id);
    },
    onPointerDownRow: (event, record) => {
      reorder.handlePointerDown(event, record);
    },
    onClickRow: (id) => {
      if (reorder.consumeSuppressedClick()) return;
      clearTranslateHoverLock(false);
      if (leftClickAction === 'clickPaste') {
        executeMouseAction(id, 'paste');
      } else if (leftClickAction === 'clickCopy') {
        executeMouseAction(id, 'copy');
      } else {
        setSelected(id);
        previewRecord(id, true);
      }
    },
    onDoubleClickRow: (event, id) => {
      if (leftClickAction !== 'doubleClickPaste' && leftClickAction !== 'doubleClickCopy') return;
      event.preventDefault();
      if (reorder.consumeSuppressedClick() || editorBlocked || menuOpen || pendingDelete) return;
      clearTranslateHoverLock(false);
      executeMouseAction(id, leftClickAction === 'doubleClickPaste' ? 'paste' : 'copy');
    },
  };

  const quickSlotById = useMemo(() => {
    if (deleteBurstVisualActive) return EMPTY_QUICK_SLOT_MAP;
    const map = new Map<string, string>();
    if (!snapshot.shortcutsDisabled && quickPaste && clipboard.displayReady && !clipboard.writeError && !clipboard.queryError && !snapshot.storageError) {
      for (let i = 0; i < quickPasteCandidates.length; i += 1) {
        const digit = QUICK_PASTE_DIGITS[i];
        if (!isQuickPasteDigitTaken(digit, shortcuts, snapshot)) {
          map.set(quickPasteCandidates[i], String(digit));
        }
      }
    }
    return map;
  }, [deleteBurstVisualActive, snapshot.shortcutsDisabled, quickPaste, clipboard.displayReady, clipboard.writeError, clipboard.queryError, snapshot.storageError, quickPasteCandidates, shortcuts, snapshot]);
  const targetId = (menuOpen ? menu?.id : undefined) ?? (snapshot.window.clipboardDetailVisible
    ? (detailLocked ? (snapshot.window.clipboardDetailId ?? selected) : (selected && visibleIds.has(selected) ? selected : snapshot.window.clipboardDetailId))
    : (selected ?? keyboardId ?? null));
  const showHintsNow = active && showQuickPasteHints && !overlayBlocked && !deleteBurstVisualActive;
  const imageHeight = normalizeClipboardImageHeight(snapshot.clipboardControls.imageHeight);
  const primaryModifier = snapshot.capabilities.primaryModifier;
  const platform = snapshot.capabilities.platform;
  const menuId = menu?.id;

  const canRevealNotes = active && !editorBlocked && !menuOpen && !pendingDelete && clipboard.displayReady;
  const revealedId = canRevealNotes ? (noteReveal?.id ?? null) : null;

  const renderRow = useCallback((record: ClipboardRecord, tabbable: boolean, detachedTop?: number) => {
    const visible = visibleIds.has(record.id);
    const quickKey = quickPaste && clipboard.displayReady && !clipboard.writeError && !clipboard.queryError && !snapshot.storageError
      ? quickSlotById.get(record.id)
      : undefined;
    const quickHint = showHintsNow ? quickKey : undefined;
    const reorderable = record.isPinned ? canReorderPinned : (canReorderFavorites && record.isFavorite);
    const bookmarkColors = bookmarkColorsByRecordId.get(record.id) ?? EMPTY_BOOKMARK_COLORS;
    const bookmarked = bookmarkColors.length > 0;
    return <ClipboardRow
      key={record.id}
      record={record}
      tabbable={tabbable}
      active={active}
      native={native}
      visible={visible}
      isTarget={active && clipboard.displayReady && visible && targetId === record.id}
      isSelected={selection === record.id}
      isMenuTarget={menuId === record.id}
      keyboardCurrent={keyboardId === record.id}
      quickKey={quickKey}
      quickHint={quickHint}
      revealed={revealedId === record.id}
      draggable={draggableRows}
      reorderable={reorderable}
      detachedTop={detachedTop}
      bookmarked={bookmarked}
      bookmarkColors={bookmarkColors}
      imageHeight={record.kind === 'text' ? DEFAULT_CLIPBOARD_IMAGE_HEIGHT : imageHeight}
      linkPreviewEnabled={linkPreviewEnabled}
      imageFilePreviewEnabled={imageFilePreviewEnabled}
      primaryModifier={primaryModifier}
      platform={platform}
      t={t}
      handlersRef={rowHandlersRef}
    />;
  }, [
    visibleIds,
    quickPaste,
    clipboard.displayReady,
    clipboard.writeError,
    clipboard.queryError,
    snapshot.storageError,
    quickSlotById,
    showHintsNow,
    active,
    native,
    targetId,
    selection,
    menuId,
    keyboardId,
    revealedId,
    draggableRows,
    canReorderPinned,
    canReorderFavorites,
    bookmarkColorsByRecordId,
    imageHeight,
    linkPreviewEnabled,
    imageFilePreviewEnabled,
    primaryModifier,
    platform,
    t,
  ]);
  const estimateClipboardItemHeight = useCallback(
    (record: ClipboardRecord) => estimateClipboardRowHeight(record, imageHeight),
    [imageHeight],
  );
  const virtualRange = useMemo(() => ({
    totalCount: Math.max(ordinary.length, clipboard.page.totalRecords - pinned.length),
    windowStartIndex: clipboard.page.windowStartIndex ?? 0,
    hasMore: clipboard.page.hasMore,
    hasNewer: Boolean(clipboard.page.hasNewer),
    onJumpToIndex: clipboard.jumpToOffset,
  }), [ordinary.length, clipboard.page.totalRecords, pinned.length, clipboard.page.windowStartIndex, clipboard.page.hasMore, clipboard.page.hasNewer, clipboard.jumpToOffset]);
  const pinnedSource = useMemo(
    () => (retainedPins.length <= VIRTUALIZE_THRESHOLD ? retainedPins : pinned),
    [retainedPins, pinned],
  );
  const pinnedRows = useMemo(
    () => pinnedSource.map((record) => renderRow(record, keyboardId === record.id)),
    [pinnedSource, renderRow, keyboardId],
  );
  const clipboardErrorMessageKey = resolveClipboardErrorKey(clipboard);
  const isUnfilteredEmpty = !query.trim() && !bookmarkId && !kindFilter && clipboard.displayReady && clipboard.page.totalRecords === 0;
  const canClearHistory = native && !snapshot.storageError && !clipboard.writeError && !isUnfilteredEmpty;
  const showErrorRetry = !clipboard.searchError || clipboard.searchError === 'timeout';
  const panelStyle = useMemo(() => ({ '--clipboard-image-height': `${imageHeight}px` } as CSSProperties), [imageHeight]);
  const ordinaryTabStopId = pinned.some(({ id }) => id === keyboardId) ? undefined : keyboardId;
  const virtualItems = useMemo(() => ({
    items: ordinary,
    allItems: allUnpinned,
    itemKey: clipboardRecordKey,
    renderItem: renderRow,
    estimateItemHeight: estimateClipboardItemHeight,
    tabStopId: ordinaryTabStopId,
    resetKey: String(imageHeight),
  }), [ordinary, allUnpinned, renderRow, ordinaryTabStopId, imageHeight]);

  const chromeCallbacksRef = useRef({
    setQuery,
    toggleDetails,
    applyCategoryFilter,
    requestDeleteBookmarkGroup,
    openClearHistoryDialog,
  });
  chromeCallbacksRef.current = {
    setQuery,
    toggleDetails,
    applyCategoryFilter,
    requestDeleteBookmarkGroup,
    openClearHistoryDialog,
  };
  const handleQueryChange = useCallback((value: string) => {
    chromeCallbacksRef.current.setQuery(value);
  }, []);
  const handleDetailsToggle = useCallback(() => {
    void chromeCallbacksRef.current.toggleDetails();
  }, []);
  const handleFilterChange = useCallback((nextBookmarkId: string | null, nextKind: ClipboardKind | null) => {
    chromeCallbacksRef.current.applyCategoryFilter(nextBookmarkId, nextKind);
  }, []);
  const handleCreateBookmark = useCallback(() => {
    setGroupDialog({ mode: 'create' });
  }, []);
  const handleEditBookmark = useCallback((group: BookmarkGroup) => {
    setGroupDialog({ mode: 'edit', group });
  }, []);
  const handleDeleteBookmark = useCallback((group: BookmarkGroup) => {
    void chromeCallbacksRef.current.requestDeleteBookmarkGroup(group);
  }, []);
  const handleClearHistory = useCallback(() => {
    void chromeCallbacksRef.current.openClearHistoryDialog(document.activeElement === search.current);
  }, []);
  const handleShortcutsOpen = useCallback(() => {
    setFilterDismiss((value) => value + 1);
  }, []);
  const handleFilterOpenChange = useCallback((open: boolean) => {
    filterOpenRef.current = open;
    if (open) {
      if (commandHeldRef.current) setCommandHeld(false);
      endDeleteRepeatSessionRef.current();
    }
  }, []);
  const handleShortcutsOpenChange = useCallback((open: boolean) => {
    shortcutsOpenRef.current = open;
    if (open) {
      if (commandHeldRef.current) setCommandHeld(false);
      endDeleteRepeatSessionRef.current();
    }
  }, []);

  const showPausedBanner = !clipboard.loading
    && !clipboard.error
    && records.length > 0
    && native
    && !snapshot.storageError
    && snapshot.capabilities.clipboardWrite
    && !snapshot.clipboardCaptureEnabled;

  function handleResumeCapture() {
    if (resumingCapture) return;
    const epoch = feedbackEpoch.current;
    setResumingCapture(true);
    void invoke('clipboard_capture_set', { enabled: true })
      .catch(() => { showFeedback('actionFailed', epoch); })
      .finally(() => { if (mounted.current) setResumingCapture(false); });
  }

  return <div className="clipboard-panel-host">
    <ClipboardFeedbackToast
      notice={feedback}
      t={t}
      accessibilityPermission={snapshot.capabilities.accessibilityPermission}
      onExpired={handleFeedbackExpired}
    />
    <section ref={panel} data-focus-ready={clipboard.displayReady || undefined} data-capture-paused={showPausedBanner ? 'true' : undefined} inert={editorBlocked} onCompositionStartCapture={() => { composing.current = true; }} onCompositionEndCapture={() => { composing.current = false; }} className="history-panel clipboard-panel" style={panelStyle} aria-label={t('clipboard')}>
    <ActivityBeam label={t('working')} active={active && (clipboard.showActivity || processing !== null)} />
    <div className="drag-strip" data-tauri-drag-region />
    <RecordToolbar
      t={t}
      snapshot={snapshot}
      command={command}
      query={query}
      onQuery={handleQueryChange}
      search={search}
      onDetailsToggle={handleDetailsToggle}
      active={active && !menuOpen && editing === null && pickerTarget === null && !pendingDelete && clearDialog === null}
      bookmarkId={bookmarkId}
      kind={kindFilter}
      onFilterChange={handleFilterChange}
      onCreateBookmark={handleCreateBookmark}
      onEditBookmark={handleEditBookmark}
      onDeleteBookmark={handleDeleteBookmark}
      dismissSignal={filterDismiss}
      filterToggleSignal={filterToggle}
      filterSuspended={groupDialog !== null || deleteGroupDialog !== null}
      onFilterOpenChange={handleFilterOpenChange}
    />
    {clipboard.error && <p role="alert" className="history-error">{t(clipboardErrorMessageKey)}
      {showErrorRetry && <> <button type="button" onClick={() => void clipboard.refresh()}>{t('retry')}</button></>}
    </p>}
    {showPausedBanner && <div className="history-paused-banner">
      <span role="status">{t('clipboardRecordingPausedBanner')}</span>
      <button type="button" disabled={resumingCapture} onClick={handleResumeCapture}>
        {t('clipboardResumeRecording')}
      </button>
    </div>}
    <HistoryList
      onScrollOwnerChange={restoreScroll}
      active={active}
      scrollLabel={t('scrollRecordsAria')}
      pinnedLabel={t('pinnedRecordsAria')}
      onScroll={() => { notifyClipboardListScroll(); cancelHoverPreview(); cancelHoverSelect(); lockPointerHover(); clearPointerNoteReveal(); remember(); clipboard.refreshDeferred(); }}
      list={list}
      pinnedList={pinnedList}
      handleRef={listHandle}
      pinnedCount={pinned.length}
      pinned={pinnedRows}
      activeDragId={reorder.activeDragId}
      onVirtualWindowSync={reorder.syncVirtualWindow}
      virtualRange={virtualRange}
      virtualItems={virtualItems}
      onNearEnd={loadNearEnd}
    >
      {!clipboard.loading && !clipboard.error && !records.length && <div className="history-empty clipboard-empty">
        <p role="status">{query ? t('clipboardNoMatches') : bookmarkId ? t('bookmarkGroupEmpty') : kindFilter ? t(kindFilter === 'text' ? 'clipboardTextEmpty' : kindFilter === 'image' ? 'clipboardImagesEmpty' : kindFilter === 'files' ? 'clipboardFilesEmpty' : kindFilter === 'link' ? 'clipboardLinksEmpty' : kindFilter === 'email' ? 'clipboardEmailsEmpty' : 'clipboardColorsEmpty') : !snapshot.capabilities.clipboardWrite ? t('platformUnavailable') : snapshot.clipboardCaptureEnabled ? (Object.values(snapshot.clipboardRecordingTypes).some(Boolean) ? t('clipboardEmpty') : t('clipboardNoTypes')) : t(snapshot.capabilities.platform === 'macos' ? 'clipboardRecordingPaused' : 'clipboardRecordingPausedTray')}</p>
        {!query && !bookmarkId && !kindFilter && native && !snapshot.storageError && snapshot.capabilities.clipboardWrite && !snapshot.clipboardCaptureEnabled && <button type="button" disabled={resumingCapture} onClick={handleResumeCapture}>{t('clipboardResumeRecording')}</button>}
      </div>}
    </HistoryList>
    <HistoryFooter resetSignal={session} t={t} snapshot={snapshot} command={command} native={native} active={active && !menuOpen && !editorBlocked && !pendingDelete} search={search} favoritesOnly={Boolean(bookmarkId)} bookmarkGroup={activeBookmarkGroup} kind={kindFilter} total={clipboard.page.totalRecords} totalPending={clipboard.loading || !clipboard.displayReady} clipboard primaryModifier={primaryModifier} onClearHistory={handleClearHistory} clearHistoryDisabled={!canClearHistory} onShortcutsOpen={handleShortcutsOpen} onShortcutsOpenChange={handleShortcutsOpenChange} />
    {menu && menuRecord && <ClipboardMenu key={`${menuRecord.id}:${menu.seq}`} record={menuRecord} snapshot={snapshot} x={menu.x} y={menu.y} openTargetKind={menu.openTargetKind} canPaste={native && snapshot.capabilities.autoPaste} canCopy={native && !snapshot.storageError && snapshot.capabilities.clipboardWrite} canTranslate={canTranslateRecord(menuRecord)} translateDisabled={processing !== null || !usableShortcut('translate')} canOpenTarget={usableShortcut('openTarget')} t={t} deleteBusy={processing === menuRecord.id} onClose={() => closeMenu()} onReturnFocus={(action) => focusRow(menuRecord.id, action !== 'translate')} onAction={(action, pointer) => {
      closeMenu(pointer);
      if (action === 'paste' || action === 'pastePlain' || action === 'pastePaths') void useRecord(menuRecord.id, action);
      else if (action === 'copy') void copyRecord(menuRecord.id);
      else if (action === 'translate') void processRecord(menuRecord.id, 'translate');
      else if (action === 'openTarget') void openRecordTarget(menuRecord.id);
      else if (action === 'note') setEditing({ id: menuRecord.id });
      else updateRecord(menuRecord, action, rowRefs.current.get(menuRecord.id));
    }} />}
    {editing && <Suspense fallback={null}><LazyClipboardEditor
      recordId={editing.id}
      t={t}
      saveRecord={(payload) => clipboard.saveEdit(editing.id, payload)}
      confirmDelete={editingConfirmDelete}
      deleteDescription={editingDeleteDescription}
      deleteRecord={async () => {
        if (processing === editing.id) return false;
        const epoch = feedbackEpoch.current;
        const index = ordered.findIndex(({ id }) => id === editing.id);
        const neighborId = index >= 0 ? (ordered[index + 1] ?? ordered[index - 1])?.id ?? null : null;
        const ok = await clipboard.update(editing.id, 'delete');
        if (ok) {
          editorDeletedNeighbor.current = neighborId;
          showFeedback('deleted', epoch);
        }
        return ok;
      }}
      onClose={() => setEditing(null)}
      onSaved={(detail) => { clipboard.applyEdit(editing.id, detail); showFeedback('saved'); }}
      onReturnFocus={(deleted) => {
        if (deleted) {
          const neighbor = editorDeletedNeighbor.current;
          editorDeletedNeighbor.current = null;
          editorReturn.current = neighbor ? { kind: 'row', id: neighbor } : { kind: 'search' };
        } else {
          editorDeletedNeighbor.current = null;
          editorReturn.current = { kind: 'row', id: editing.id };
        }
      }}
    /></Suspense>}
    {pendingDelete && <ClipboardDeleteConfirm t={t} native={native} description={markedDeleteDescription(t, { isPinned: pendingDelete.record.isPinned, isFavorite: resolveRecordBookmarkIds(pendingDelete.record, snapshot.bookmarkGroups).length > 0 })} onCancel={() => { const pending = pendingDelete; setPendingDelete(null); editorReturn.current = pending.returnToSearch ? { kind: 'search' } : { kind: 'row', id: pending.record.id }; }} onConfirm={() => { const pending = pendingDelete; setPendingDelete(null); if (pending.returnToSearch) editorReturn.current = { kind: 'search' }; commitDelete(pending.record, pending.source); }} />}
    {groupDialog && <BookmarkGroupDialog
      mode={groupDialog.mode}
      initialGroup={groupDialog.mode === 'edit' ? groupDialog.group : undefined}
      groups={snapshot.bookmarkGroups}
      native={native}
      t={t}
      onCancel={() => {
        const pending = groupDialog;
        setGroupDialog(null);
        if (pending.mode === 'create' && pending.assignRecordId) {
          editorReturn.current = pending.returnToSearch
            ? { kind: 'search' }
            : { kind: 'row', id: pending.assignRecordId };
        } else {
          editorReturn.current = keyboardId ? { kind: 'row', id: keyboardId } : { kind: 'search' };
        }
      }}
      onSaved={(saved) => {
        const pending = groupDialog;
        setGroupDialog(null);
        if (pending.mode === 'create') {
          if (pending.assignRecordId) {
            editorReturn.current = pending.returnToSearch
              ? { kind: 'search' }
              : { kind: 'row', id: pending.assignRecordId };
            const baseIds = pending.baseBookmarkIds ?? [];
            const nextIds = baseIds.length < MAX_RECORD_BOOKMARKS && !baseIds.includes(saved.id)
              ? [...baseIds, saved.id]
              : baseIds;
            void applyRecordBookmarks(pending.assignRecordId, nextIds);
          } else {
            editorReturn.current = keyboardId ? { kind: 'row', id: keyboardId } : { kind: 'search' };
          }
        } else {
          editorReturn.current = keyboardId ? { kind: 'row', id: keyboardId } : { kind: 'search' };
        }
      }}
    />}
    {deleteGroupDialog && <BookmarkDeleteDialog
      group={deleteGroupDialog.group}
      count={deleteGroupDialog.count}
      busy={Boolean(deleteGroupDialog.busy)}
      error={deleteGroupDialog.error ?? null}
      native={native}
      t={t}
      onCancel={() => {
        editorReturn.current = keyboardId ? { kind: 'row', id: keyboardId } : { kind: 'search' };
        setDeleteGroupDialog(null);
      }}
      onConfirm={() => { void confirmDeleteBookmarkGroup(deleteGroupDialog.group); }}
    />}
    {clearDialog && <ClipboardClearDialog
      preview={clearDialog.preview}
      busy={clearDialog.busy}
      native={native}
      t={t}
      onCancel={() => {
        editorReturn.current = clearDialogReturnTarget(clearDialog.returnToSearch);
        ++clearDialogSeqRef.current;
        setClearDialog(null);
      }}
      onConfirm={() => { void confirmClearHistory(); }}
    />}
    {pickerTarget && <BookmarkPickerDialog
      groups={snapshot.bookmarkGroups}
      currentBookmarkIds={resolveRecordBookmarkIds(pickerTarget.record, snapshot.bookmarkGroups)}
      native={native}
      t={t}
      onCancel={() => {
        const pending = pickerTarget;
        setPickerTarget(null);
        editorReturn.current = pending.returnToSearch ? { kind: 'search' } : { kind: 'row', id: pending.record.id };
      }}
      onConfirm={(nextBookmarkIds) => {
        const pending = pickerTarget;
        setPickerTarget(null);
        editorReturn.current = pending.returnToSearch ? { kind: 'search' } : { kind: 'row', id: pending.record.id };
        void applyRecordBookmarks(pending.record.id, nextBookmarkIds);
      }}
      onCreateGroup={(draftBookmarkIds) => {
        const pending = pickerTarget;
        setPickerTarget(null);
        setGroupDialog({ mode: 'create', assignRecordId: pending.record.id, baseBookmarkIds: draftBookmarkIds, returnToSearch: pending.returnToSearch });
      }}
    />}
  </section>
  </div>;
}
