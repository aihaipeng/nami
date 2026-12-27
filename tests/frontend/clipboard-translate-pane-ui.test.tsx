// @vitest-environment jsdom
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount, windowState } from './harness';
import type { ClipboardDetailData } from '../../src/clipboard/ClipboardDetail';
import {
  ClipboardFilesCard,
  ClipboardImagePalette,
  ClipboardImageQrBar,
  ClipboardUrlCard,
} from '../../src/clipboard/ClipboardSmartDetail';
import { translator } from '../../src/shared/i18n';
import { parseSmartTable } from '../../src/clipboard/smartTable';
import { RecordActions } from '../../src/shared/RecordActions';

let records: ClipboardDetailData[];
let pendingContext: { recordId: string; text: string; error: string | null } | null;
let pasteOutcome: { status: 'dispatched' | 'failed'; copyStatus: 'not_written' | 'current' | 'superseded'; code: string | null };

const listRow = (id: string) => document.querySelector<HTMLElement>(`.clipboard-panel [data-record-id="${id}"]`)!;
const arrowDownFrom = (id: string) => {
  const button = listRow(id).querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => button.focus());
  fireEvent.keyDown(button, { key: 'ArrowDown', code: 'ArrowDown' });
};
const clickRowMenu = (id: string, name: string) => {
  fireEvent.contextMenu(listRow(id));
  fireEvent.click(screen.getByRole('menuitem', { name }));
};
const detailPane = () => screen.getByRole('region', { name: 'Clipboard preview' });
const translateView = () => {
  const pane = detailPane();
  if (pane.dataset.translateView !== 'true') throw new Error('Detail card is not in translate view');
  return pane;
};

beforeEach(() => {
  pendingContext = null;
  pasteOutcome = { status: 'dispatched', copyStatus: 'current', code: null };
  records = [
    { id: 'first', kind: 'text', title: '', text: 'Hello world', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false, width: null, height: null, size: null, characterCount: 11, files: [] },
    { id: 'second', kind: 'text', title: '', text: 'Good morning', date: '2026-11-16T08:00:00Z', isFavorite: false, isPinned: false, width: null, height: null, size: null, characterCount: 12, files: [] },
  ];
  bridge.snapshot.capabilities.nativeHistory = false;
  bridge.snapshot.capabilities.nativeChrome = false;
  bridge.snapshot.window.standaloneTranslationVisible = false;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardExtent = bridge.snapshot.window.clipboardWidth;
  bridge.snapshot.window.rightExtent = 0;

  const deliver = (event: string, payload: unknown) => {
    bridge.listeners.get(event)?.forEach((callback) => callback({ payload }));
  };
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    const id = (args as { recordId?: string })?.recordId;
    if (name === 'clipboard_query') {
      const page = { records: records.map(({ text, ...rest }) => ({ ...rest, text, sourceAppId: null })), sources: {}, totalRecords: records.length, hasMore: false, cursor: null };
      return { page, alternate: { ...page, records: [], totalRecords: 0 } };
    }
    if (name === 'clipboard_record_detail') return structuredClone(records.find((r) => r.id === id)!);
    if (name === 'clipboard_record_use') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_record_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_text_copy') return null;
    if (name === 'clipboard_text_paste') return pasteOutcome;
    if (name === 'clipboard_translation_take') {
      const next = pendingContext;
      pendingContext = null;
      return next;
    }
    if (name === 'clipboard_record_process') {
      const { recordId, action } = args as { recordId: string; action: string };
      const state = bridge.snapshot.window;
      if (action === 'translate') {
        const record = records.find((r) => r.id === recordId)!;
        pendingContext = {
          recordId,
          text: record.kind === 'image' ? (record.ocrText ?? '') : record.text,
          error: null,
        };
        bridge.detailModes.delete(recordId);
        bridge.detailModes.set(recordId, 'translate');
        state.clipboardDetailVisible = true;
        state.clipboardDetailId = recordId;
        state.clipboardDetailTranslate = true;
        state.recordsBrowsing = true;
        state.rightExtent = state.clipboardDetailWidth;
        deliver('window_state', structuredClone(state));
        deliver('clipboard_translation_ready', null);
      }
      return;
    }
    if (name === 'translation_run') {
      const request = args as { text: string; source: string; targets: string[]; retryEngine?: string };
      const output = await original(name, args) as { translation: Record<string, unknown>; [key: string]: unknown };
      const engine = request.retryEngine ?? bridge.snapshot.translationEngine;
      return {
        ...output,
        sourceLanguage: request.source === 'auto' ? 'fr' : request.source,
        translation: { ...output.translation, engine },
      };
    }
    return original(name, args);
  });
});

describe('clipboard detail translate view', () => {
  it('shares the single detail card with no third pane or divider, toggles back to preview, and switches cleanly between records', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // List-only + Translate (via context menu) -> opens single Detail card directly in translate mode (no third pane or divider)
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(document.querySelector('.clipboard-pane-divider')).toBeNull();
    expect(document.querySelector('.clipboard-translate-slot')).toBeNull();
    expect(document.querySelectorAll('.clipboard-detail')).toHaveLength(1);
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
    });

    // List row renders no inline action buttons or sustained translating state; detail toolbar shows unified clean Back icon
    const detailBack = () => within(detailPane()).getByRole('button', { name: 'Back' });
    expect(listRow('first').dataset.translating).toBeUndefined();
    expect(listRow('first').querySelector('.history-row-actions')).toBeNull();
    expect(detailBack().hasAttribute('data-tooltip')).toBe(false);
    expect(detailBack().getAttribute('aria-pressed')).toBeNull();
    expect(detailBack().classList.contains('record-active')).toBe(false);
    expect(detailBack().querySelector('.lucide-undo-2')).toBeTruthy();

    // Clicking Back inside detail toolbar returns to normal detail preview while keeping detail open
    fireEvent.click(detailBack());
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Hello world')).toBeTruthy();
    expect(listRow('first').dataset.translating).toBeUndefined();
    expect(within(detailPane()).getByRole('button', { name: 'Copy' })).toBeTruthy();
    expect(within(detailPane()).getByRole('button', { name: 'Paste' })).toBeTruthy();

    // Re-enter translate from detail toolbar, then trigger second record's Translate -> switches cleanly
    // and mounts a fresh tab bar for the new record without reusing the previous record's tab buttons.
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    const firstTabs = translateView().querySelector<HTMLElement>('.clipboard-translate-tabs')!;
    const firstPrimaryTab = within(firstTabs).getByRole('tab', { name: 'Primary' });
    clickRowMenu('second', 'Translate');
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Good morning', scope: 'clipboard' }));
    expect(bridge.snapshot.window.clipboardDetailId).toBe('second');
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);
    expect(listRow('second').dataset.translating).toBeUndefined();
    const secondTabs = translateView().querySelector<HTMLElement>('.clipboard-translate-tabs')!;
    expect(secondTabs).not.toBe(firstTabs);
    expect(firstPrimaryTab.isConnected).toBe(false);

    // Triggering second record's Translate again re-translates instead of exiting back to preview,
    // resetting to the Primary tab and closing any open translate dropdown.
    fireEvent.click(within(translateView()).getByRole('tab', { name: 'Source' }));
    expect(within(translateView()).getByRole('tab', { name: 'Source' }).getAttribute('aria-selected')).toBe('true');
    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-action="engine"] button')!);
    expect(document.querySelector('.language-popover')).toBeTruthy();
    const runsBeforeRetranslate = calls('translation_run').length;
    const exitsBeforeRetranslate = calls('clipboard_detail_mode_exit').length;
    clickRowMenu('second', 'Translate');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(runsBeforeRetranslate + 1));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Good morning', scope: 'clipboard' });
    expect(detailPane().dataset.translateView).toBe('true');
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(exitsBeforeRetranslate);
    expect(document.querySelector('.language-popover')).toBeNull();
    expect(within(translateView()).getByRole('tab', { name: 'Primary' }).getAttribute('aria-selected')).toBe('true');

    // Exiting translation is handled by Detail's Back button (via clipboard_detail_mode_exit).
    fireEvent.click(detailBack());
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Good morning')).toBeTruthy();
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(false);
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(exitsBeforeRetranslate + 1);
  });

  it('resets view to default raw preview on hover/arrow switch and detail collapse while keeping translation cached when re-opening Translate, and resets on clipboard hide', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    // Pure hover before any click stays locked on first's translate view.
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(detailPane().dataset.translateView).toBe('true');

    // Switch to Secondary tab on first record (explicit click unlocks hover) to verify tab state is preserved in cache.
    fireEvent.click(within(translateView()).getByRole('tab', { name: 'Secondary' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy());
    const runsAfterFirst = calls('translation_run').length;
    const cancelsBefore = calls('translation_cancel').length;

    // Hovering another record after clicking inside the window resumes hover and switches without discarding first record's cache.
    fireEvent.mouseMove(listRow('second'), { clientX: 45, clientY: 85 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    expect(calls('translation_cancel')).toHaveLength(cancelsBefore);
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Hovering back to first record starts in its default raw preview (never silently resurrects translate view);
    // re-entering Translate restores Secondary tab and cached text with 0 extra translation_run calls.
    fireEvent.mouseMove(listRow('first'), { clientX: 40, clientY: 40 });
    await waitFor(() => expect(within(detailPane()).getByText('Hello world')).toBeTruthy());
    expect(detailPane().dataset.translateView).toBeUndefined();
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(within(translateView()).getByRole('tab', { name: 'Secondary' }).getAttribute('aria-selected')).toBe('true');
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Arrow-navigating to second record and back starts in raw preview; re-opening Translate reuses cache.
    act(() => listRow('first').querySelector<HTMLButtonElement>('.history-row-select')!.focus());
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown', code: 'ArrowDown' });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
    await waitFor(() => expect(within(detailPane()).getByText('Hello world')).toBeTruthy());
    expect(detailPane().dataset.translateView).toBeUndefined();
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Collapsing and re-expanding detail pane resets to default raw preview, while Translate reuses cache.
    fireEvent.click(screen.getByRole('button', { name: 'Collapse preview' }));
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailVisible).toBe(false));
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    await waitFor(() => expect(within(detailPane()).getByText('Hello world')).toBeTruthy());
    expect(detailPane().dataset.translateView).toBeUndefined();
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Hiding clipboard and reopening (advancing recordsSession) resets remembered sub-views and clears cache.
    await windowState({ clipboardVisible: false, clipboardDetailVisible: false, clipboardDetailTranslate: false, clipboardDetailId: null, recordsSession: 1 });
    await windowState({ clipboardVisible: true, clipboardDetailVisible: true, clipboardDetailTranslate: false, clipboardDetailId: 'first', recordsSession: 1 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Hello world')).toBeTruthy();
  });

  it('keeps in-flight translation running across accidental hover and evicts oldest record past the 20-entry LRU cap', async () => {
    // Prepare 21 text records to test both in-flight hover resilience and 20-entry LRU eviction.
    records = Array.from({ length: 21 }, (_, idx) => ({
      id: `rec-${idx + 1}`,
      kind: 'text' as const,
      text: `Record body ${idx + 1}`,
      date: `2026-11-16T00:${String(idx).padStart(2, '0')}:00Z`,
      isFavorite: false,
      isPinned: false,
      sourceApp: null,
      width: null,
      height: null,
      size: null,
      characterCount: 14,
      files: [],
    }));
    let resolvePending: ((output: unknown) => void) | null = null;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run' && (args as { text?: string })?.text === 'Record body 1' && resolvePending === null) {
        return new Promise((resolve) => {
          resolvePending = resolve;
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('rec-1')).toBeTruthy());

    // Start translating rec-1; accidental hover over rec-2 does not hijack rec-1, and explicit click switches to rec-2 without aborting rec-1.
    clickRowMenu('rec-1', 'Translate');
    await waitFor(() => expect(resolvePending).not.toBeNull());
    fireEvent.mouseMove(listRow('rec-2'), { clientX: 40, clientY: 80 });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(detailPane().dataset.translateView).toBe('true');
    expect(bridge.snapshot.window.clipboardDetailId).toBe('rec-1');

    arrowDownFrom('rec-1');
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Record body 2')).toBeTruthy());

    // Resolve rec-1 while viewing rec-2, then hover back to rec-1 -> result renders immediately with 0 extra calls!
    const finish = resolvePending!;
    resolvePending = () => {};
    await act(async () => {
      finish({
        id: 'inflight-1',
        text: 'Record body 1',
        sourceLanguage: 'fr',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['en', 'zh-CN'],
        translations: ['Cached inflight result', '缓存结果'],
      });
    });
    const runsAfterInflight = calls('translation_run').length;
    fireEvent.mouseMove(listRow('rec-1'), { clientX: 40, clientY: 40 });
    await waitFor(() => expect(within(detailPane()).getByText('Record body 1')).toBeTruthy());
    expect(detailPane().dataset.translateView).toBeUndefined();
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Cached inflight result')).toBeTruthy();
    expect(calls('translation_run')).toHaveLength(runsAfterInflight);

    // Translate rec-2 through rec-21 (total 21 records) -> rec-1 is evicted from 20-entry LRU and forgotten on backend!
    for (let i = 2; i <= 21; i++) {
      clickRowMenu(`rec-${i}`, 'Translate');
      await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe(`rec-${i}`));
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    }
    expect(calls('clipboard_detail_mode_forget').some(([, args]) => ((args as { recordIds?: string[] })?.recordIds ?? []).includes('rec-1'))).toBe(true);
    expect(bridge.detailModes.has('rec-1')).toBe(false);

    // Exiting rec-21 translate view unlocks hover; hovering back to evicted rec-1 shows normal preview (no blank translate pane, no surprise re-fetch).
    const runsBeforeEvictedSwitch = calls('translation_run').length;
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Back' }));
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    fireEvent.mouseMove(listRow('rec-1'), { clientX: 42, clientY: 42 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Record body 1')).toBeTruthy());
    expect(calls('translation_run')).toHaveLength(runsBeforeEvictedSwitch);
  });

  it('keeps image translation aligned with the standard 3 tabs (no extra Image tab) and returns to the default Image preview on Back', async () => {
    records[0] = {
      ...records[0],
      kind: 'image',
      text: 'Image',
      width: 640,
      height: 480,
      size: 2048,
      characterCount: null,
      imageIndexStatus: 'indexed',
      ocrText: 'Recognized banner text',
      sourceApp: { name: 'Preview', iconDataUrl: null },
    };
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // Enter normal detail: Image tab hides Translate, switching to Text tab reveals Translate.
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    await waitFor(() => expect(detailPane().querySelector('.clipboard-image-preview')).not.toBeNull());
    expect(within(listRow('first')).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(detailPane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.click(detailPane().querySelector<HTMLButtonElement>('.clipboard-detail-mode [data-tab="text"]')!);
    await waitFor(() => expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy());

    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);

    // Image translation keeps the exact 3 standard tabs (Primary / Secondary / Source) with no Image tab.
    const tabs = [...translateView().querySelectorAll<HTMLButtonElement>('.clipboard-translate-tabs button')];
    expect(tabs.map((btn) => btn.textContent)).toEqual(['Primary', 'Secondary', 'Source']);
    expect(tabs[0].getAttribute('aria-selected')).toBe('true');
    expect(translateView().querySelector('[data-tab="image"]')).toBeNull();

    // Source tab shows the OCR text.
    fireEvent.click(tabs[2]);
    await waitFor(() => expect(within(translateView()).getByText('Recognized banner text')).toBeTruthy());

    // Clicking Back exits translate view and returns to the Text tab we entered from.
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Back' }));
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy();
    expect(detailPane().querySelector('.clipboard-detail-mode [data-tab="text"]')?.getAttribute('aria-selected')).toBe('true');
  });

  it('shows Primary/Secondary/Source tabs, exact 6-button single-row toolbar, targeted language switching, and read-only source', async () => {
    const user = userEvent.setup();
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    // Metadata shows Language, Characters, then Service with its icon
    const metadata = translateView().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    const metadataLabels = () => Array.from(metadata.children, (row) => row.firstElementChild?.textContent);
    expect(metadataLabels()).toEqual(['Language', 'Characters', 'Service']);
    expect(within(metadata).getByText('Microsoft Translate')).toBeTruthy();
    expect(metadata.querySelector<HTMLImageElement>('img.history-origin')?.getAttribute('src')).toBeTruthy();
    expect(within(metadata).getByText('23')).toBeTruthy();
    expect(within(metadata).getByText('English')).toBeTruthy();

    // Top tabs show Primary/Secondary/Source in order with Primary active by default and no hover tooltip bubble
    const tabs = within(translateView()).getByRole('tablist', { name: 'Translation view' });
    expect(within(tabs).getAllByRole('tab').map((button) => button.dataset.tab)).toEqual(['primary', 'secondary', 'source']);
    expect(within(tabs).getAllByRole('tab').map((button) => button.textContent)).toEqual(['Primary', 'Secondary', 'Source']);
    const sourceTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    const primaryTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    const secondaryTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!;
    expect(sourceTab().textContent).toBe('Source');
    expect(sourceTab().dataset.tooltip).toBeUndefined();
    expect(sourceTab().getAttribute('aria-description')).toBe('Auto-Detect · French');
    expect(primaryTab().textContent).toBe('Primary');
    expect(primaryTab().dataset.tooltip).toBeUndefined();
    expect(primaryTab().getAttribute('aria-description')).toBe('English');
    expect(primaryTab().getAttribute('aria-selected')).toBe('true');
    expect(primaryTab().tabIndex).toBe(0);
    expect(secondaryTab().tabIndex).toBe(-1);
    expect(sourceTab().tabIndex).toBe(-1);
    expect(secondaryTab().textContent).toBe('Secondary');
    expect(secondaryTab().dataset.tooltip).toBeUndefined();
    expect(secondaryTab().getAttribute('aria-description')).toBe('Chinese (Simplified)');

    // Single-row replacement toolbar has 5 fixed icons: Paste, Copy, Back, Language, Engine (no Note/Favorite/Pin/Delete)
    const actionItems = Array.from(translateView().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])'));
    expect(actionItems.map((el) => el.dataset.action)).toEqual(['translate', 'paste', 'copy', 'language', 'engine']);
    expect(within(translateView()).queryByRole('button', { name: 'Note' })).toBeNull();
    expect(within(translateView()).queryByRole('button', { name: 'Bookmark' })).toBeNull();

    // Switch Primary language -> retranslates only Primary on lane='primary'
    await user.click(within(translateView()).getByRole('button', { name: 'Primary language: English' }));
    expect(screen.getByRole('dialog', { name: 'Primary language' })).toBeTruthy();
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(primaryTab().getAttribute('aria-description')).toBe('Japanese');
    expect(within(metadata).getByText('Japanese')).toBeTruthy();
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['ja'],
      scope: 'clipboard',
      lane: 'primary',
    });

    // Switch to Secondary -> switch Secondary language on lane='secondary'
    await user.click(secondaryTab());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(metadataLabels()).toEqual(['Language', 'Characters', 'Service']);
    await user.click(within(translateView()).getByRole('button', { name: 'Secondary language: Chinese (Simplified)' }));
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(secondaryTab().getAttribute('aria-description')).toBe('French');
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['fr'],
      scope: 'clipboard',
      lane: 'secondary',
    });

    // Switch to Source tab -> read-only source display with Auto-Detect · French
    await user.click(sourceTab());
    expect(translateView().querySelector('textarea')).toBeNull();
    expect(within(translateView()).getByText('Hello world')).toBeTruthy();
    expect(metadataLabels()).toEqual(['Language', 'Characters', 'Service']);
    expect(within(metadata).getByText('11')).toBeTruthy();
    expect(within(metadata).getByText('Auto-Detect · French')).toBeTruthy();

    // Cmd+Return does not retranslate
    fireEvent.keyDown(translateView(), { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('translation_run')).toHaveLength(3);

    // Change Source language to German -> manual source label without Auto-Detect prefix, retranslates both targets
    await user.click(within(translateView()).getByRole('button', { name: 'Source language: French' }));
    await user.click(screen.getByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(4));
    expect(sourceTab().getAttribute('aria-description')).toBe('German');
    expect(within(metadata).getByText('German')).toBeTruthy();
    expect(calls('translation_run')[3][1]).toEqual({
      text: 'Hello world',
      source: 'de',
      targets: ['ja', 'fr'],
      scope: 'clipboard',
    });

    // Secondary language cannot be disabled (no None option), and picking the primary language swaps them from cache with ZERO extra calls!
    await user.click(secondaryTab());
    await user.click(within(translateView()).getByRole('button', { name: 'Secondary language: French' }));
    expect(screen.queryByRole('option', { name: 'None' })).toBeNull();
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    expect(calls('translation_run')).toHaveLength(4);
    expect(within(tabs).getAllByRole('tab').map((button) => button.dataset.tab)).toEqual(['primary', 'secondary', 'source']);
    expect(primaryTab().getAttribute('aria-description')).toBe('French');
    expect(secondaryTab().getAttribute('aria-description')).toBe('Japanese');
  });

  it('supports Copy and Paste buttons and Enter/⌘C shortcuts for the active translate tab while keeping native selection ⌘C and blocking ⌘1–2', async () => {
    let resolveTranslation!: (output: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let holdFirst = true;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run' && holdFirst) {
        holdFirst = false;
        return new Promise((resolve) => { resolveTranslation = resolve; });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());

    // While translating, Paste and Copy remain anchored before Back/Language/Engine in disabled state
    const copyBtn = () => translateView().querySelector<HTMLButtonElement>('[data-action="copy"] button')!;
    const pasteBtn = () => translateView().querySelector<HTMLButtonElement>('[data-action="paste"] button')!;
    expect(Array.from(translateView().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])')).map((el) => el.dataset.action)).toEqual(['translate', 'paste', 'copy', 'language', 'engine']);
    expect(translateView().querySelector('[data-action="engine"] .clipboard-translate-service-icon')).toBeTruthy();
    expect(pasteBtn().disabled).toBe(true);
    expect(copyBtn().disabled).toBe(true);
    expect(within(translateView()).getByRole('button', { name: 'Back' })).toBeTruthy();

    // Resolve translation -> Paste and Copy enable in place without shifting layout
    await act(async () => {
      resolveTranslation({
        id: 't-1',
        text: 'Hello world',
        sourceLanguage: 'fr',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['en', 'zh-CN'],
        translations: ['Synthetic translation 1', 'Synthetic translation 2'],
      });
    });
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    expect(Array.from(translateView().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])')).map((el) => el.dataset.action)).toEqual(['translate', 'paste', 'copy', 'language', 'engine']);
    expect(translateView().querySelector('[data-action="engine"] .clipboard-translate-service-icon')).toBeTruthy();
    expect(copyBtn().getAttribute('aria-label')).toBe('Copy primary translation');
    expect(pasteBtn().getAttribute('aria-label')).toBe('Paste primary translation');
    expect(copyBtn().disabled).toBe(false);
    expect(pasteBtn().disabled).toBe(false);

    // Copy Primary -> calls clipboard_text_copy without sourceRecordId (Nami source) and shows green checkmark
    fireEvent.click(copyBtn());
    await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 1' }));
    await waitFor(() => expect(copyBtn().classList.contains('record-copied')).toBe(true));
    expect(copyBtn().querySelector('.copy-success')).toBeTruthy();

    // Switching tabs clears green checkmark immediately and updates Copy/Paste labels for Secondary
    fireEvent.click(translateView().querySelector('[data-tab="secondary"]')!);
    expect(copyBtn().classList.contains('record-copied')).toBe(false);
    expect(copyBtn().getAttribute('aria-label')).toBe('Copy secondary translation');
    expect(pasteBtn().getAttribute('aria-label')).toBe('Paste secondary translation');

    // Paste Secondary -> silent on failed auto-paste (no checkmark, no feedback), green checkmark when dispatched
    pasteOutcome = { status: 'failed', copyStatus: 'not_written', code: 'permission_required' };
    fireEvent.click(pasteBtn());
    await waitFor(() => expect(calls('clipboard_text_paste')).toHaveLength(1));
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2', sourceRecordId: 'first' });
    expect(pasteBtn().classList.contains('record-copied')).toBe(false);
    expect(translateView().querySelector('.record-feedback')).toBeNull();

    pasteOutcome = { status: 'dispatched', copyStatus: 'current', code: null };
    fireEvent.click(pasteBtn());
    await waitFor(() => expect(calls('clipboard_text_paste')).toHaveLength(2));
    await waitFor(() => expect(pasteBtn().classList.contains('record-copied')).toBe(true));

    // Copy & Paste on Source tab passes sourceRecordId and updates labels for Source
    fireEvent.click(translateView().querySelector('[data-tab="source"]')!);
    expect(copyBtn().getAttribute('aria-label')).toBe('Copy source');
    expect(pasteBtn().getAttribute('aria-label')).toBe('Paste source');
    fireEvent.click(copyBtn());
    await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Hello world', sourceRecordId: 'first' }));
    fireEvent.click(pasteBtn());
    await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Hello world', sourceRecordId: 'first' }));

    // ⌘1 / ⌘2 remain no-ops in translate view; native selection ⌘C stays allowed;
    // unselected ⌘C copies the active translation tab, and Return pastes the active translation tab (never the original record).
    fireEvent.click(translateView().querySelector('[data-tab="primary"]')!);
    act(() => detailPane().focus());
    const usesBefore = calls('clipboard_record_use').length;
    fireEvent.keyDown(detailPane(), { key: '1', code: 'Digit1', metaKey: true });
    fireEvent.keyDown(detailPane(), { key: '2', code: 'Digit2', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore);
    expect(calls('translation_copy')).toHaveLength(0);

    const copiesBeforeSelection = calls('clipboard_text_copy').length;
    const selection = document.getSelection()!;
    selection.selectAllChildren(within(detailPane()).getByText('Synthetic translation 1'));
    expect(fireEvent.keyDown(detailPane(), { key: 'c', code: 'KeyC', metaKey: true })).toBe(true);
    expect(calls('clipboard_text_copy')).toHaveLength(copiesBeforeSelection);
    selection.removeAllRanges();

    // Unselected ⌘C copies the active Primary translation tab via clipboard_text_copy.
    expect(fireEvent.keyDown(detailPane(), { key: 'c', code: 'KeyC', metaKey: true })).toBe(false);
    await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(copiesBeforeSelection + 1));
    expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 1' });
    expect(calls('clipboard_record_copy')).toHaveLength(0);

    // Return in translate view pastes the active Primary translation tab (never the original list record).
    const textPastesBefore = calls('clipboard_text_paste').length;
    expect(fireEvent.keyDown(detailPane(), { key: 'Enter', code: 'Enter' })).toBe(false);
    await waitFor(() => expect(calls('clipboard_text_paste')).toHaveLength(textPastesBefore + 1));
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 1', sourceRecordId: 'first' });
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore);
  });

  it('steps back layer by layer on Escape (dropdown -> translate -> hide clipboard) and blocks Command-W', async () => {
    const user = userEvent.setup();
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());

    // Open service dropdown -> Cmd+W blocked without closing menu or hiding window
    const engineTrigger = within(translateView()).getByRole('button', { name: /translation service/i });
    await user.click(engineTrigger);
    const menu = screen.getByRole('dialog', { name: 'Translation Service' });
    const focused = document.activeElement ?? menu;
    expect(fireEvent.keyDown(focused, { key: 'w', code: 'KeyW', metaKey: true })).toBe(false);
    expect(screen.getByRole('dialog', { name: 'Translation Service' })).toBe(menu);
    expect(calls('window_hide')).toHaveLength(0);

    // 1st Escape closes only the dropdown and restores focus to trigger
    fireEvent.keyDown(menu, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(document.activeElement).toBe(engineTrigger);
    expect(calls('window_hide')).toHaveLength(0);
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(0);

    // Modified / repeated Escape ignored
    fireEvent.keyDown(translateView(), { key: 'Escape', shiftKey: true });
    fireEvent.keyDown(translateView(), { key: 'Escape', repeat: true });
    expect(calls('window_hide')).toHaveLength(0);
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(0);

    // 2nd Escape exits translate view back to normal detail preview without hiding clipboard
    fireEvent.keyDown(translateView(), { key: 'Escape' });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Hello world')).toBeTruthy();
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(1);
    expect(calls('window_hide')).toHaveLength(0);

    // 3rd Escape hides clipboard window
    fireEvent.keyDown(detailPane(), { key: 'Escape' });
    await waitFor(() => expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' }));
  });

  it('collapses detail card and restores list focus when pressing the preview key inside translate view', async () => {
    bridge.snapshot.clipboardControls.shortcuts.preview = { enabled: true, binding: { code: 'KeyY', modifiers: ['meta'] } };
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    const tab = translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    act(() => tab.focus());
    fireEvent.keyDown(tab, { key: 'y', code: 'KeyY', metaKey: true });
    const row = listRow('first').querySelector('.history-row-select');
    await waitFor(() => expect(document.activeElement).toBe(row));
    expect(screen.queryByRole('region', { name: 'Clipboard preview' })).toBeNull();
  });

  it('opens engine dropdown to temporarily switch translation service and retranslate both targets, and displays Edge when Google falls back', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    const metadata = () => translateView().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    expect(within(metadata()).getByText('Google Translate')).toBeTruthy();

    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    const engineDialog = screen.getByRole('dialog', { name: 'Translation Service' });
    expect(within(engineDialog).getByRole('option', { name: 'Microsoft Translate' }).querySelector('img.language-option-icon')).toBeTruthy();
    expect(within(engineDialog).getByRole('option', { name: 'Google Translate' }).querySelector('img.language-option-icon')).toBeTruthy();

    // Switching engine on Primary switches ONLY Primary with allowFallback: false; Secondary stays on Google.
    await user.click(within(engineDialog).getByRole('option', { name: 'Microsoft Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(within(metadata()).getByText('Microsoft Translate')).toBeTruthy();
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['en'],
      scope: 'clipboard',
      lane: 'primary',
      retryEngine: 'edge',
      allowFallback: false,
    });
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Selecting already-active engine is a no-op
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Microsoft Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    expect(calls('translation_run')).toHaveLength(2);

    // Selecting Google switches back from variant cache with ZERO extra translation_run calls!
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Microsoft Translate' }));
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    expect(calls('translation_run')).toHaveLength(2);
    expect(within(metadata()).getByText('Google Translate')).toBeTruthy();

    // Switching back to Edge also hits variant cache with ZERO extra calls!
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    expect(calls('translation_run')).toHaveLength(2);

    // Switching on Source tab switches ALL (Primary hits Edge cache, Secondary fetches Edge).
    await user.click(within(translateView()).getByRole('tab', { name: 'Source' }));
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['zh-CN'],
      scope: 'clipboard',
      lane: 'secondary',
      retryEngine: 'edge',
      allowFallback: false,
    });

    const prevImpl = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const result = await prevImpl(name, args) as { translation: Record<string, unknown>; [key: string]: unknown };
        return { ...result, translations: ['Edge fallback 1', 'Edge fallback 2'], translation: { ...result.translation, engine: 'edge' } };
      }
      return prevImpl(name, args);
    });
    clickRowMenu('second', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Edge fallback 1')).toBeTruthy());
    expect(calls('translation_run')[3][1]).toEqual({
      text: 'Good morning',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
    });
    expect(within(translateView()).queryByRole('alert')).toBeNull();
    expect(within(metadata()).getByText('Microsoft Translate')).toBeTruthy();
  });

  it('switches a clipboard session to Apple, preserves unsupported source without silently mutating to auto, and isolates unsupported targets', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.sourceLanguage = 'eo';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'eo';
    const user = userEvent.setup();
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    // Switch on Source tab -> switches all slots to Apple; source 'eo' is preserved and reported unsupported.
    await user.click(within(translateView()).getByRole('tab', { name: 'Source' }));
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    const appleOptionIcon = screen.getByRole('option', { name: 'Apple Translate' }).querySelector('.language-option-icon');
    expect(appleOptionIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleOptionIcon?.getAttribute('style')).toContain('url(');
    await user.click(screen.getByRole('option', { name: 'Apple Translate' }));
    const appleMetadata = translateView().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    await waitFor(() => expect(within(appleMetadata).getByText('Apple Translate')).toBeTruthy());
    const appleServiceIcon = appleMetadata.querySelector('.history-origin');
    expect(appleServiceIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleServiceIcon?.getAttribute('style')).toContain('url(');

    // Primary shows unsupported source with Switch to Auto-Detect recovery; clicking it switches source to auto and translates Primary on Apple while Secondary stays unsupported!
    await user.click(within(translateView()).getByRole('tab', { name: 'Primary' }));
    expect(within(translateView()).getByText(/does not support this source language/i)).toBeTruthy();
    await user.click(within(translateView()).getByRole('button', { name: 'Switch to Auto-Detect' }));
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Hello world', source: 'auto', targets: ['en'], scope: 'clipboard', lane: 'primary', retryEngine: 'apple', allowFallback: false,
    }));
    const appleSecondaryTab = within(translateView()).getByRole('tab', { name: 'Secondary' });
    expect(appleSecondaryTab.getAttribute('aria-description')).toBe('Esperanto (unavailable)');
    await user.click(appleSecondaryTab);
    expect(within(translateView()).getByText(/This language isn’t supported/i)).toBeTruthy();
  });

  it('keeps supported targets working when switching to Edge with a Google-only language when auto-fallback is off, and retranslates on Settings engine change', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.sourceLanguage = 'auto';
    bridge.snapshot.translationPreferences.primaryLanguage = 'zh-CN';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'eo';
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    // Switch on Source tab -> switches all slots to Microsoft Translate; Primary translates zh-CN while Secondary (eo) shows unsupported.
    await user.click(within(translateView()).getByRole('tab', { name: 'Source' }));
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['zh-CN'],
      scope: 'clipboard',
      lane: 'primary',
      retryEngine: 'edge',
      allowFallback: false,
    });
    await user.click(within(translateView()).getByRole('tab', { name: 'Primary' }));
    expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy();
    expect(within(translateView()).queryByText(/not supported/)).toBeNull();

    const edgeSecondaryTab = within(translateView()).getByRole('tab', { name: 'Secondary' });
    expect(edgeSecondaryTab.getAttribute('aria-description')).toBe('Esperanto (unavailable)');
    await user.click(edgeSecondaryTab);
    expect(within(translateView()).getByText(/This language isn’t supported/i)).toBeTruthy();
    await user.click(within(translateView()).getByRole('button', { name: /Secondary language:/ }));
    await user.click(screen.getByRole('option', { name: 'Chinese (Literary)' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['lzh'],
      scope: 'clipboard',
      lane: 'secondary',
      retryEngine: 'edge',
      allowFallback: false,
    });
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Changing global engine in Settings unlocks locks; both zh-CN and lzh are already cached on Edge!
    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences.engine = 'edge';
    await emit('translation_engine_changed', 'edge');
    expect(calls('translation_run')).toHaveLength(3);
  });

  it('cancels pending clipboard translation and resets state when session ends', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') return new Promise(() => {});
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());
    const sourceTab = translateView().querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    expect(sourceTab.textContent).toBe('Source');
    expect(sourceTab.dataset.tooltip).toBeUndefined();
    expect(sourceTab.getAttribute('aria-description')).toBe('Auto-Detect');
    const before = calls('translation_cancel').length;
    await windowState({ clipboardDetailVisible: false, clipboardDetailTranslate: false, recordsSession: 1 });
    expect(calls('translation_cancel').length).toBeGreaterThan(before);
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'clipboard', clearSession: true });
  });

  it('shows hover tooltip bubbles only on toolbar icon buttons (not segmented tabs) in EN and zh-CN and hides them while dropdowns open', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    const pane = translateView();
    const tabButtons = Array.from(pane.querySelectorAll<HTMLButtonElement>('.clipboard-translate-tabs button'));
    expect(tabButtons).toHaveLength(3);
    for (const tabButton of tabButtons) {
      expect(tabButton.dataset.tooltip).toBeUndefined();
      expect(tabButton.getAttribute('title')).toBeNull();
      fireEvent.mouseOver(tabButton);
      expect(screen.queryByRole('tooltip')).toBeNull();
    }
    const actionButtons = Array.from(pane.querySelectorAll<HTMLButtonElement>('.history-row-actions button:not(:disabled)'));
    expect(actionButtons).toHaveLength(5);
    expect(actionButtons.every((button) => button.getAttribute('title') === null)).toBe(true);
    expect(pane.querySelectorAll('[title]')).toHaveLength(0);
    const sourceTab = pane.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    const primaryTab = pane.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    const secondaryTab = pane.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!;

    const backBtn = within(pane).getByRole('button', { name: 'Back' });
    expect(backBtn.hasAttribute('data-tooltip')).toBe(false);
    expect(backBtn.querySelector('.lucide-undo-2')).toBeTruthy();
    fireEvent.mouseOver(backBtn);
    expect(screen.queryByRole('tooltip')).toBeNull();
    const primaryCopyBtn = within(pane).getByRole('button', { name: 'Copy primary translation' });
    const primaryPasteBtn = within(pane).getByRole('button', { name: 'Paste primary translation' });
    expect(primaryCopyBtn.hasAttribute('data-tooltip')).toBe(false);
    expect(primaryPasteBtn.hasAttribute('data-tooltip')).toBe(false);

    const primaryLangButton = within(pane).getByRole('button', { name: /Primary language:/ });
    expect(primaryLangButton.hasAttribute('data-tooltip')).toBe(true);
    fireEvent.mouseOver(primaryLangButton);
    fireEvent.mouseOut(primaryLangButton);

    fireEvent.click(sourceTab);
    expect(within(pane).getByRole('button', { name: 'Copy source' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: 'Paste source' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: /Source language:/ }).hasAttribute('data-tooltip')).toBe(true);
    fireEvent.click(secondaryTab);
    expect(within(pane).getByRole('button', { name: 'Copy secondary translation' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: 'Paste secondary translation' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: /Secondary language:/ }).hasAttribute('data-tooltip')).toBe(true);

    await emit('locale_changed', 'zh-CN');
    expect(within(pane).getByRole('button', { name: '返回' }).hasAttribute('data-tooltip')).toBe(false);
    expect(Array.from(pane.querySelectorAll<HTMLButtonElement>('.clipboard-translate-tabs button'), (button) => button.textContent)).toEqual(['首选译文', '次选译文', '原文']);
    expect(sourceTab.textContent).toBe('原文');
    expect(sourceTab.dataset.tooltip).toBeUndefined();
    expect(sourceTab.getAttribute('aria-description')).toBe('自动检测 · 法语');
    expect(primaryTab.textContent).toBe('首选译文');
    expect(primaryTab.dataset.tooltip).toBeUndefined();
    expect(primaryTab.getAttribute('aria-description')).toBe('英语');
    expect(secondaryTab.textContent).toBe('次选译文');
    expect(secondaryTab.dataset.tooltip).toBeUndefined();
    expect(secondaryTab.getAttribute('aria-description')).toBe('简体中文');
    expect(Array.from(pane.querySelector('.clipboard-detail-metadata')!.children, (row) => row.firstElementChild?.textContent)).toEqual(['语言', '字符数', '翻译服务']);
    expect(pane.querySelector('.clipboard-detail-metadata')?.textContent).toContain('简体中文');
    expect(within(pane).getByRole('button', { name: '复制次选译文' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: '粘贴次选译文' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: /次选语言:/ }).hasAttribute('data-tooltip')).toBe(true);
    fireEvent.click(primaryTab);
    expect(within(pane).getByRole('button', { name: '复制首选译文' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: '粘贴首选译文' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: /首选语言:/ }).hasAttribute('data-tooltip')).toBe(true);
    fireEvent.click(sourceTab);
    expect(within(pane).getByRole('button', { name: '复制原文' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: '粘贴原文' }).hasAttribute('data-tooltip')).toBe(false);
    expect(within(pane).getByRole('button', { name: /源语言:/ }).hasAttribute('data-tooltip')).toBe(true);
    await emit('locale_changed', 'en');
    fireEvent.click(primaryTab);

    const engineButton = within(pane).getByRole('button', { name: /Translation Service:/ });
    fireEvent.mouseOver(engineButton);
    expect(screen.queryByRole('tooltip')).toBeNull();

    fireEvent.click(engineButton);
    expect(screen.getByRole('dialog', { name: 'Translation Service' })).toBeTruthy();
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('does not render empty result placeholder copy when idle without translation output', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_translation_take') {
        pendingContext = null;
        return Promise.resolve({ recordId: 'first', text: '', error: null });
      }
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());
    await act(async () => {});
    expect(within(translateView()).queryByText('Your translation will appear here')).toBeNull();
    expect(translateView().querySelector('.clipboard-translate-empty')).toBeNull();
  });

  it('routes clipboard navigation and window shortcuts after clicking inside detail translate view without triggering quick-paste ⌘1/⌘2', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    const pane = translateView();
    act(() => pane.focus());

    const usesBefore = calls('clipboard_record_use').length;
    expect(fireEvent.keyDown(pane, { key: '1', code: 'Digit1', metaKey: true })).toBe(true);
    expect(fireEvent.keyDown(pane, { key: '2', code: 'Digit2', metaKey: true })).toBe(true);
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore);

    const pinsBefore = calls('window_pin').length;
    expect(fireEvent.keyDown(pane, { key: 'p', code: 'KeyP', metaKey: true, altKey: true })).toBe(false);
    await waitFor(() => expect(calls('window_pin').length).toBe(pinsBefore + 1));
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'clipboard', pinned: true });

    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'f', code: 'KeyF', metaKey: true })).toBe(false);
    expect(document.activeElement).toBe(screen.getByRole('searchbox'));

    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'k', code: 'KeyK', metaKey: true })).toBe(false);
    expect(await screen.findByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull());

    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(listRow('second').querySelector('.history-row-select')));

    act(() => detailPane().focus());
    expect(fireEvent.keyDown(detailPane(), { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(document.querySelector('.history-filter-trigger')?.getAttribute('data-filter')).toBe('text'));
  });

  it('offers alternate-engine Retry when auto-fallback is off and single Retry when auto-fallback is on', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let failApple = true;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const req = args as { targets: string[]; retryEngine?: string };
        if (failApple && !req.retryEngine) {
          failApple = false;
          throw 'Apple language pack missing';
        }
        return {
          id: 't-edge',
          text: 'Hello world',
          sourceLanguage: 'en',
          targetLanguages: req.targets,
          translations: req.targets.map((code) => `Edge:${code}`),
          translation: { requestedSource: 'auto', engine: req.retryEngine ?? 'edge', strategyVersion: 1, detections: [] },
        };
      }
      return baseInvoke(name, args);
    });
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences.engine = 'apple';
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.primaryLanguage = 'en';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'sv';
    const firstView = await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Apple language pack missing')).toBeTruthy());
    expect(within(translateView()).getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(within(translateView()).getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();
    expect(within(translateView()).getByRole('button', { name: 'Retry with Google' })).toBeTruthy();

    fireEvent.click(within(translateView()).getByRole('button', { name: 'Retry with Microsoft' }));
    await waitFor(() => expect(within(translateView()).getByText('Edge:en')).toBeTruthy());
    expect(translateView().querySelector('.clipboard-detail-metadata')?.textContent).toContain('Microsoft Translate');
    // Secondary (Swedish, unsupported by Apple) stays independent with unsupported status and direct switch-service recovery.
    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    expect(within(translateView()).getByText(/isn’t supported/i)).toBeTruthy();
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Retry with Microsoft' }));
    expect(await within(translateView()).findByText('Edge:sv')).toBeTruthy();
    firstView.unmount();

    // Auto-fallback ON: all-engines failure shows concise prompt and only a single Retry button.
    let failAll = true;
    bridge.snapshot.translationPreferences.autoFallback = true;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const req = args as { targets: string[]; retryEngine?: string };
        if (failAll) {
          failAll = false;
          throw 'All translation services failed.';
        }
        return {
          id: 't-recovered',
          text: 'Hello world',
          sourceLanguage: 'en',
          targetLanguages: req.targets,
          translations: req.targets.map((code) => `Recovered:${code}`),
          translation: { requestedSource: 'auto', engine: 'google', strategyVersion: 1, detections: [] },
        };
      }
      return baseInvoke(name, args);
    });
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByRole('alert').textContent).toBe('All translation services failed'));
    expect(within(translateView()).getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(within(translateView()).queryByRole('button', { name: 'Retry with Microsoft' })).toBeNull();
    expect(within(translateView()).queryByRole('button', { name: 'Retry with Google' })).toBeNull();
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(within(translateView()).getByText('Recovered:en')).toBeTruthy());
  });

  it('converges list stateless buttons, detail Back icon, and unified multi-layer Escape across Translate and overlays', async () => {
    records[0] = {
      ...records[0],
      kind: 'image',
      text: 'Image',
      width: 640,
      height: 480,
      size: 2048,
      characterCount: null,
      imageIndexStatus: 'indexed',
      ocrText: 'Recognized banner text',
    };
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // 1. Image row and context menu omit Translate; expanding detail defaults to Image preview without Translate,
    //    and switching to Text tab reveals Translate whose click turns directly into Back icon while keeping list row stateless.
    expect(within(listRow('first')).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(listRow('first')).queryByRole('button', { name: 'Extract text' })).toBeNull();
    fireEvent.contextMenu(listRow('first'));
    expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape', code: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    await waitFor(() => expect(detailPane().querySelector('.clipboard-image-preview')).toBeTruthy());
    expect(within(detailPane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.click(detailPane().querySelector<HTMLButtonElement>('.clipboard-detail-mode [data-tab="text"]')!);
    await waitFor(() => expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy());
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(listRow('first').dataset.translating).toBeUndefined();
    const detailBackInTranslate = () => within(translateView()).getByRole('button', { name: 'Back' });
    expect(detailBackInTranslate().hasAttribute('data-tooltip')).toBe(false);
    expect(detailBackInTranslate().classList.contains('record-active')).toBe(false);
    expect(detailBackInTranslate().classList.contains('record-copied')).toBe(false);
    expect(detailBackInTranslate().querySelector('.lucide-undo-2')).toBeTruthy();

    // List row renders no inline action buttons.
    expect(listRow('first').querySelector('.history-row-actions')).toBeNull();

    // Exiting via Detail Back returns directly to the Text tab we entered from.
    fireEvent.click(detailBackInTranslate());
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy();
    expect(detailPane().querySelector('.clipboard-detail-mode [data-tab="text"]')?.getAttribute('aria-selected')).toBe('true');

    // 2. Re-entering Translate from the Text tab turns directly into Back icon with no green checkmark.
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(detailBackInTranslate().classList.contains('record-copied')).toBe(false);
    expect(detailBackInTranslate().classList.contains('record-active')).toBe(false);

    // 3. Opening Context Menu while Detail is in Image Translate: 1st Esc closes menu -> 2nd Esc exits Translate (back to Text tab) -> 3rd Esc hides clipboard.
    fireEvent.contextMenu(listRow('first'));
    expect(await screen.findByRole('menu')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);
    expect(calls('window_hide')).toHaveLength(0);

    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy();
    expect(detailPane().querySelector('.clipboard-detail-mode [data-tab="text"]')?.getAttribute('aria-selected')).toBe('true');
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(false);
    expect(calls('window_hide')).toHaveLength(0);

    // 4. Text record Note editor while in Translate view: 1st Esc closes Note -> 2nd Esc exits Translate -> 3rd Esc hides clipboard.
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);

    clickRowMenu('second', 'Note');
    expect(await screen.findByRole('dialog', { name: 'Note' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());
    expect(detailPane().dataset.translateView).toBe('true');
    expect(calls('window_hide')).toHaveLength(0);

    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(false);
    expect(calls('window_hide')).toHaveLength(0);

    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' }));
  });

  it('suppresses translate toolbar action tooltips during window drag/move until real pointer motion', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await mount('clipboard');
      await waitFor(() => expect(listRow('first')).toBeTruthy());
      clickRowMenu('first', 'Translate');
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

      const pane = translateView();
      const toolbar = pane.querySelector<HTMLElement>('.clipboard-detail-toolbar')!;
      const backBtn = within(pane).getByRole('button', { name: 'Back' });
      const copyBtn = within(pane).getByRole('button', { name: 'Copy primary translation' });

      fireEvent.mouseOver(backBtn);
      expect(screen.queryByRole('tooltip')).toBeNull();

      fireEvent.pointerDown(toolbar, { button: 0, detail: 1 });
      fireEvent.mouseDown(toolbar, { button: 0, detail: 1 });
      fireEvent(window, new Event('nami:window-moved'));
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      expect(screen.queryByRole('tooltip')).toBeNull();

      // Synthetic hover immediately after nami:window-moved keeps windowMoving active and opens no bubbles.
      fireEvent.pointerOver(backBtn, { buttons: 0 });
      fireEvent.mouseOver(backBtn, { buttons: 0 });
      fireEvent.pointerOver(copyBtn, { buttons: 0 });
      fireEvent.mouseOver(copyBtn, { buttons: 0 });
      expect(screen.queryByRole('tooltip')).toBeNull();

      // After the settle window, CSS data-window-moving stays set until real pointermove.
      await act(async () => { vi.advanceTimersByTime(100); });
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      fireEvent.mouseOver(backBtn, { buttons: 0 });
      expect(screen.queryByRole('tooltip')).toBeNull();

      // Real unpressed pointermove clears data-window-moving while icons stay free of tooltips.
      fireEvent.pointerMove(copyBtn, { buttons: 0, clientX: 300, clientY: 20 });
      expect(document.documentElement.dataset.windowMoving).toBeUndefined();
      expect(screen.queryByRole('tooltip')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('forgets displaced oversized transient translations and localizes translate scrollbar aria-label (C7, C12)', async () => {
    bridge.snapshot.locale = 'zh-CN';
    // Valid under inputWithinLimits (<= 100k chars, <= 5k/line) yet > 1 MiB across draft + dual-target output.
    const hugeA = `${'A'.repeat(2000)}\n`.repeat(46);
    const hugeB = `${'B'.repeat(2000)}\n`.repeat(46);
    records[0].text = hugeA;
    records[1].text = hugeB;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const req = args as { text: string; targets: string[] };
        return Promise.resolve({
          id: 'out-huge',
          text: req.text,
          sourceLanguage: 'en',
          translation: { requestedSource: 'auto', engine: bridge.snapshot.translationEngine, strategyVersion: 1, detections: [] },
          targetLanguages: req.targets,
          translations: req.targets.map(() => req.text),
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    const zhTranslateView = () => {
      const pane = screen.getByRole('region', { name: '剪贴板预览' });
      expect(pane.dataset.translateView).toBe('true');
      return pane;
    };

    // Translate oversized record 'first' -> lands in transientEntryRef (> 1 MiB).
    clickRowMenu('first', '翻译');
    await waitFor(() => expect(zhTranslateView()).toBeTruthy());
    await waitFor(() => expect(zhTranslateView().querySelector('.clipboard-detail-text')?.textContent?.startsWith('AAAA')).toBe(true));

    // C12: translate pane HistoryList uses localized zh-CN translation/source scrollLabel when scrollbar renders.
    const scroller = zhTranslateView().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(scroller, { clientHeight: { configurable: true, value: 120 }, scrollHeight: { configurable: true, value: 800 } });
    fireEvent.scroll(scroller);
    expect(within(zhTranslateView()).getByRole('scrollbar', { name: '滚动译文' })).toBeTruthy();
    fireEvent.click(zhTranslateView().querySelector('[data-tab="source"]')!);
    fireEvent.scroll(scroller);
    expect(within(zhTranslateView()).getByRole('scrollbar', { name: '滚动原文' })).toBeTruthy();
    fireEvent.click(zhTranslateView().querySelector('[data-tab="primary"]')!);

    // Translate oversized record 'second' -> replaces transientEntryRef and forgets 'first' on backend (C7).
    clickRowMenu('second', '翻译');
    await waitFor(() => expect(
      calls('clipboard_detail_mode_forget').some(([, a]) => ((a as { recordIds?: string[] })?.recordIds ?? []).includes('first')),
    ).toBe(true));

    // Switch back to preview on 'first', then change global engine -> forgets background transient 'second' (C7).
    await windowState({ clipboardDetailTranslate: false, clipboardDetailId: 'first' });
    await emit('translation_engine_changed', 'google');
    await waitFor(() => expect(
      calls('clipboard_detail_mode_forget').some(([, a]) => ((a as { recordIds?: string[] })?.recordIds ?? []).includes('second')),
    ).toBe(true));
  });

  it('swallows outside clicks on translate dropdowns and aligns them to the trigger right edge', async () => {
    const user = userEvent.setup();
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    const langTrigger = within(translateView()).getByRole('button', { name: /primary language/i });
    const rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this === langTrigger) {
        return { x: 416, y: 10, left: 416, top: 10, right: 440, bottom: 34, width: 24, height: 24, toJSON: () => ({}) } as DOMRect;
      }
      if (this.classList.contains('language-popover')) {
        return { x: 0, y: 0, left: 0, top: 0, right: 200, bottom: 260, width: 200, height: 260, toJSON: () => ({}) } as DOMRect;
      }
      return { x: 0, y: 0, left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) } as DOMRect;
    });
    const origWidth = window.innerWidth;
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 480 });
    try {
      await user.click(langTrigger);
      const popover = screen.getByRole('dialog', { name: 'Primary language' });
      // Right edge aligns with trigger.right (440): left = 440 - 200 = 240px.
      expect(popover.style.left).toBe('240px');

      // Clicking outside onto the Back button closes only the dropdown and does not exit translate view.
      const backBtn = within(translateView()).getByRole('button', { name: 'Back' });
      await user.click(backBtn);
      expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
      expect(calls('clipboard_detail_mode_exit')).toHaveLength(0);
      expect(translateView()).toBeTruthy();
    } finally {
      rectSpy.mockRestore();
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: origWidth });
    }
  });

  it('isolates service errors from unsupported target tabs and updates failed partial slots in-place without polluting succeeded tabs', async () => {
    const user = userEvent.setup();
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.appleLanguages = [
      { code: 'en', name: 'English', source: true, target: true },
      { code: 'zh-CN', name: 'Chinese (Simplified)', source: true, target: true },
    ];
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences.engine = 'apple';
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.primaryLanguage = 'zh-CN';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'th';

    let attempt = 0;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        attempt += 1;
        if (attempt === 1) return Promise.reject('Apple engine failed');
        if (attempt === 2) {
          return Promise.resolve({
            partial: {
              id: 'partial-1',
              sourceLanguage: 'en',
              translations: ['Primary succeeded', ''],
              errors: [null, 'First secondary failure'],
            },
          });
        }
        return Promise.reject('Second secondary failure');
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Apple engine failed')).toBeTruthy());
    expect(translateView().querySelector('.translation-error-actions button')).toBeTruthy();

    // Switching to unsupported Secondary (Thai) shows unsupported status without leaking Primary's error, plus direct switch-service recovery.
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    expect(within(translateView()).queryByText('Apple engine failed')).toBeNull();
    expect(within(translateView()).getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();
    expect(within(translateView()).getByText(/isn’t supported/i)).toBeTruthy();

    // Switch on Original tab to Edge (both supported), trigger partial failure, then fail retry again.
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="source"]')!);
    await user.click(within(translateView()).getByRole('button', { name: /translation service/i }));
    await user.click(within(screen.getByRole('dialog', { name: 'Translation Service' })).getByRole('option', { name: 'Microsoft Translate' }));
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    await waitFor(() => expect(within(translateView()).getByText('First secondary failure')).toBeTruthy());
    expect(translateView().querySelector('.result-error .translation-error-actions')).toBeTruthy();

    // Retry with Google fails again -> updates the failed Secondary tab in place and keeps Primary clean.
    await user.click(within(translateView()).getByRole('button', { name: 'Retry with Google' }));
    await waitFor(() => expect(within(translateView()).getByText('Second secondary failure')).toBeTruthy());
    expect(within(translateView()).queryByText('First secondary failure')).toBeNull();

    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!);
    expect(within(translateView()).getByText('Primary succeeded')).toBeTruthy();
    expect(within(translateView()).queryByText('Second secondary failure')).toBeNull();
  });

  it('keeps Copy/Paste usable on the succeeded tab during partial retry and isolates single-column refresh errors', async () => {
    const user = userEvent.setup();
    let callNum = 0;
    let resolveRetry!: (value: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        callNum += 1;
        if (callNum === 1) {
          return Promise.resolve({
            partial: {
              id: 'partial-keep',
              sourceLanguage: 'fr',
              translations: ['Primary ready', ''],
              errors: [null, 'Secondary timed out'],
            },
          });
        }
        if (callNum === 2) {
          return new Promise((resolve) => { resolveRetry = resolve; });
        }
        return Promise.reject('Single-column Japanese error');
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Primary ready')).toBeTruthy());

    // Start retrying failed Secondary tab; while retry is in flight, switching to succeeded Primary keeps Copy/Paste!
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    await waitFor(() => expect(within(translateView()).getByText('Secondary timed out')).toBeTruthy());
    await user.click(within(translateView()).getByRole('button', { name: 'Retry' }));
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!);
    expect(within(translateView()).getByRole('button', { name: 'Copy primary translation' })).toBeTruthy();
    expect(within(translateView()).getByRole('button', { name: 'Paste primary translation' })).toBeTruthy();

    // Finish retry so both columns succeed, then change Secondary language -> single-column refresh fails.
    await act(async () => {
      resolveRetry({
        id: 't-ok',
        text: 'Hello world',
        sourceLanguage: 'fr',
        targetLanguages: ['zh-CN'],
        translations: ['Secondary ready'],
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
      });
    });
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    await waitFor(() => expect(within(translateView()).getByText('Secondary ready')).toBeTruthy());

    await user.click(within(translateView()).getByRole('button', { name: /secondary language/i }));
    await user.click(within(screen.getByRole('dialog', { name: 'Secondary language' })).getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(within(translateView()).getByText('Single-column Japanese error')).toBeTruthy());

    // Switching back to Primary must NOT show Secondary's single-column refresh error!
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!);
    expect(within(translateView()).getByText('Primary ready')).toBeTruthy();
    expect(within(translateView()).queryByText('Single-column Japanese error')).toBeNull();
  });

  it('supports Primary/Secondary/Source tablist keyboard navigation with roving tabindex and focus retention', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    const tablist = within(translateView()).getByRole('tablist', { name: 'Translation view' });
    const primary = within(tablist).getByRole('tab', { name: 'Primary' });
    const secondary = within(tablist).getByRole('tab', { name: 'Secondary' });
    const source = within(tablist).getByRole('tab', { name: 'Source' });

    expect(primary.tabIndex).toBe(0);
    expect(secondary.tabIndex).toBe(-1);
    expect(source.tabIndex).toBe(-1);

    // Mousedown on a translate tab or toolbar Back button does not steal focus to detail container.
    const tabDown = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
    secondary.dispatchEvent(tabDown);
    expect(tabDown.defaultPrevented).toBe(false);
    expect(document.activeElement).not.toBe(detailPane());

    act(() => primary.focus());
    expect(document.activeElement).toBe(primary);

    // ArrowRight wraps Primary -> Secondary -> Original -> Primary, moving selection and DOM focus.
    fireEvent.keyDown(primary, { key: 'ArrowRight', code: 'ArrowRight' });
    expect(document.activeElement).toBe(secondary);
    expect(secondary.getAttribute('aria-selected')).toBe('true');
    expect(secondary.tabIndex).toBe(0);
    expect(primary.tabIndex).toBe(-1);
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(document.querySelector<HTMLElement>('.history-filter-trigger')?.dataset.filter).toBe('all');

    fireEvent.keyDown(secondary, { key: 'ArrowRight', code: 'ArrowRight' });
    expect(document.activeElement).toBe(source);
    expect(source.getAttribute('aria-selected')).toBe('true');
    expect(within(translateView()).getByText('Hello world')).toBeTruthy();

    fireEvent.keyDown(source, { key: 'ArrowRight', code: 'ArrowRight' });
    expect(document.activeElement).toBe(primary);
    expect(primary.getAttribute('aria-selected')).toBe('true');

    // ArrowLeft wraps Primary -> Original; Home/End are blocked and do not switch tabs.
    fireEvent.keyDown(primary, { key: 'ArrowLeft', code: 'ArrowLeft' });
    expect(document.activeElement).toBe(source);
    expect(source.getAttribute('aria-selected')).toBe('true');

    fireEvent.keyDown(source, { key: 'Home', code: 'Home' });
    expect(document.activeElement).toBe(source);
    expect(source.getAttribute('aria-selected')).toBe('true');

    fireEvent.keyDown(source, { key: 'End', code: 'End' });
    expect(document.activeElement).toBe(source);
    expect(source.getAttribute('aria-selected')).toBe('true');
  });

  it('announces copy, paste, favorite, and pin completion via sr-only aria-live regions without .record-feedback (UX-09)', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await mount('clipboard');
      await waitFor(() => expect(listRow('first')).toBeTruthy());

      clickRowMenu('first', 'Translate');
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

      const pane = translateView();
      const liveRegion = () => pane.querySelector<HTMLElement>('.sr-only[aria-live="polite"][aria-atomic="true"]')!;
      expect(liveRegion()).toBeTruthy();
      expect(liveRegion().textContent).toBe('');
      expect(document.querySelector('.record-feedback')).toBeNull();

      // Copy primary translation announces Copied to Clipboard and clears after 1600ms.
      const copyBtn = pane.querySelector<HTMLButtonElement>('[data-action="copy"] button')!;
      fireEvent.click(copyBtn);
      await waitFor(() => expect(liveRegion().textContent).toBe('Copied to Clipboard'));
      expect(document.querySelector('.record-feedback')).toBeNull();

      act(() => { vi.advanceTimersByTime(1600); });
      expect(liveRegion().textContent).toBe('');

      // Dispatched paste announces Pasted; failed paste remains silent.
      const pasteBtn = pane.querySelector<HTMLButtonElement>('[data-action="paste"] button')!;
      pasteOutcome = { status: 'failed', copyStatus: 'not_written', code: 'permission_required' };
      fireEvent.click(pasteBtn);
      await waitFor(() => expect(calls('clipboard_text_paste')).toHaveLength(1));
      expect(liveRegion().textContent).toBe('');
      expect(document.querySelector('.record-feedback')).toBeNull();

      pasteOutcome = { status: 'dispatched', copyStatus: 'current', code: null };
      fireEvent.click(pasteBtn);
      await waitFor(() => expect(liveRegion().textContent).toBe('Pasted'));

      // RecordActions announces copy, favorite/unfavorite, and pin/unpin without .record-feedback.
      const en = translator('en');
      const onCopy = vi.fn().mockResolvedValue(true);
      const onUpdate = vi.fn().mockResolvedValue(true);
      const actionsView = render(
        <RecordActions t={en} native favorite={false} pinned={false} deleteLabel="Delete" onCopy={onCopy} onUpdate={onUpdate} />,
      );
      const actionsLive = () => actionsView.container.querySelector<HTMLElement>('.sr-only[aria-live="polite"][aria-atomic="true"]')!;
      expect(actionsLive()).toBeTruthy();

      fireEvent.click(within(actionsView.container).getByRole('button', { name: 'Copy' }));
      await waitFor(() => expect(actionsLive().textContent).toBe('Copied to Clipboard'));
      expect(actionsView.container.querySelector('.record-feedback')).toBeNull();

      fireEvent.click(within(actionsView.container).getByRole('button', { name: 'Tag' }));
      await waitFor(() => expect(actionsLive().textContent).toBe('Tagged'));
      actionsView.rerender(<RecordActions t={en} native favorite pinned={false} deleteLabel="Delete" onCopy={onCopy} onUpdate={onUpdate} />);
      fireEvent.click(within(actionsView.container).getByRole('button', { name: 'Tag', pressed: true }));
      await waitFor(() => expect(actionsLive().textContent).toBe('Tag removed'));

      fireEvent.click(within(actionsView.container).getByRole('button', { name: 'Pin' }));
      await waitFor(() => expect(actionsLive().textContent).toBe('Pinned'));
      actionsView.rerender(<RecordActions t={en} native favorite pinned deleteLabel="Delete" onCopy={onCopy} onUpdate={onUpdate} />);
      fireEvent.click(within(actionsView.container).getByRole('button', { name: 'Unpin' }));
      await waitFor(() => expect(actionsLive().textContent).toBe('Unpinned'));
      expect(actionsView.container.querySelector('.record-feedback')).toBeNull();
      actionsView.unmount();

      // Smart detail copy cards announce Copied to Clipboard via sr-only aria-live without .record-feedback.
      const smartCopy = vi.fn().mockResolvedValue(true);
      const urlView = render(
        <ClipboardUrlCard
          source="https://short.test/x"
          sourceText="https://short.test/x"
          finalUrl="https://example.test/target"
          title="Example Target"
          canCopy
          onCopy={smartCopy}
          t={en}
        />,
      );
      fireEvent.click(within(urlView.container).getByRole('button', { name: 'Copy Target' }));
      await waitFor(() => expect(urlView.container.querySelector('.sr-only[aria-live="polite"][aria-atomic="true"]')?.textContent).toBe('Copied to Clipboard'));
      expect(urlView.container.querySelector('.record-feedback')).toBeNull();
      urlView.unmount();

      const filesView = render(
        <ClipboardFilesCard
          entries={[{ path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }]}
          canCopy
          onCopy={smartCopy}
          t={en}
        />,
      );
      fireEvent.click(within(filesView.container).getByRole('button', { name: 'Copy path: a.txt' }));
      await waitFor(() => expect(filesView.container.querySelector('.sr-only[aria-live="polite"][aria-atomic="true"]')?.textContent).toBe('Copied to Clipboard'));
      expect(filesView.container.querySelector('.record-feedback')).toBeNull();
      filesView.unmount();

      const paletteView = render(
        <ClipboardImagePalette colors={['#38BDF8']} canCopy onCopy={smartCopy} t={en} />,
      );
      fireEvent.click(within(paletteView.container).getByRole('button', { name: 'Copy #38BDF8' }));
      await waitFor(() => expect(paletteView.container.querySelector('.sr-only[aria-live="polite"][aria-atomic="true"]')?.textContent).toBe('Copied to Clipboard'));
      expect(paletteView.container.querySelector('.record-feedback')).toBeNull();
      paletteView.unmount();

      const qrView = render(
        <ClipboardImageQrBar codes={['https://example.test']} canCopy canOpen={false} onCopy={smartCopy} onOpenUrl={vi.fn()} t={en} />,
      );
      fireEvent.click(within(qrView.container).getByRole('button', { name: 'Copy QR Code' }));
      await waitFor(() => expect(qrView.container.querySelector('.sr-only[aria-live="polite"][aria-atomic="true"]')?.textContent).toBe('Copied to Clipboard'));
      expect(qrView.container.querySelector('.record-feedback')).toBeNull();
      qrView.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it('preserves popped clipboard_translation_take context across rapid record switches and supports retry on read error', async () => {
    const user = userEvent.setup();
    let resolveDelayedTake!: (value: unknown) => void;
    let delayedTakeStarted = false;
    let failTakes = false;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_translation_take') {
        if (!delayedTakeStarted) {
          delayedTakeStarted = true;
          return new Promise((resolve) => { resolveDelayedTake = resolve; });
        }
        if (failTakes) {
          return Promise.reject('ACL denied');
        }
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // Trigger translate on 'first'; accidental hover does not hijack while take() is in flight, then click 'second' to switch away.
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(delayedTakeStarted).toBe(true));
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(detailPane().dataset.translateView).toBe('true');

    arrowDownFrom('first');
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());

    // Now the in-flight take() resolves with 'first's context; it must NOT be dropped.
    await act(async () => {
      resolveDelayedTake({ recordId: 'first', text: 'Hello world', error: null });
    });

    // Returning to 'first' shows raw preview; re-opening Translate renders the cached translated text immediately.
    fireEvent.mouseMove(listRow('first'), { clientX: 40, clientY: 40 });
    await waitFor(() => expect(within(detailPane()).getByText('Hello world')).toBeTruthy());
    expect(detailPane().dataset.translateView).toBeUndefined();
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    // Now switch to 'second' and trigger translate while take() rejects -> shows clipboardReadError with a working Retry button.
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    failTakes = true;
    clickRowMenu('second', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Unable to read clipboard text.')).toBeTruthy());
    failTakes = false;
    const retryBtn = within(translateView()).getByRole('button', { name: 'Retry' });
    await user.click(retryBtn);
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
  });

  it('syncs live autoFallback toggles bi-directionally and forwards skipCache on manual retry', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences = {
      ...bridge.snapshot.translationPreferences,
      engine: 'edge',
      autoFallback: false,
      sourceLanguage: 'auto',
      primaryLanguage: 'zh-CN',
      secondaryLanguage: 'eo', // Esperanto: unsupported by Edge, supported by Google
    };

    let zhAttempts = 0;
    const runCalls: Record<string, unknown>[] = [];
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const payload = (args ?? {}) as Record<string, unknown>;
        runCalls.push(payload);
        const targets = payload.targets as string[];
        if (targets.includes('eo')) {
          return Promise.resolve({
            id: 'eo-google',
            text: String(payload.text),
            sourceLanguage: 'en',
            translation: { requestedSource: 'auto', engine: 'google', targetEngines: ['google'], strategyVersion: 1, detections: [] },
            targetLanguages: ['eo'],
            translations: ['Unua teksto'],
          });
        }
        zhAttempts += 1;
        if (zhAttempts === 1) return Promise.reject('Transient edge error');
        return Promise.resolve({
          id: `zh-${zhAttempts}`,
          text: String(payload.text),
          sourceLanguage: 'en',
          translation: { requestedSource: 'auto', engine: 'edge', targetEngines: ['edge'], strategyVersion: 1, detections: [] },
          targetLanguages: ['zh-CN'],
          translations: [`Edge-zh-${zhAttempts}`],
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');

    // Primary fails on first attempt; manual Retry must forward skipCache: true to backend.
    await waitFor(() => expect(within(translateView()).getByText('Transient edge error')).toBeTruthy());
    await user.click(within(translateView()).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(within(translateView()).getByText('Edge-zh-2')).toBeTruthy());
    expect(runCalls.some((call) => call.skipCache === true)).toBe(true);

    // Secondary (Esperanto) is unsupported when autoFallback is OFF.
    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    expect(within(translateView()).getByText(/isn’t supported/i)).toBeTruthy();

    // Turning autoFallback ON automatically recovers Secondary via Google fallback while leaving Primary untouched.
    const countBeforeOn = runCalls.length;
    await emit('translation_preferences_changed', {
      ...bridge.snapshot.translationPreferences,
      autoFallback: true,
    });
    await waitFor(() => expect(within(translateView()).getByText('Unua teksto')).toBeTruthy());
    expect(runCalls.slice(countBeforeOn).every((call) => (call.targets as string[]).join(',') === 'eo')).toBe(true);

    // Turning autoFallback OFF re-evaluates fallback-produced Secondary back to unsupported, while Primary stays intact.
    const countBeforeOff = runCalls.length;
    await emit('translation_preferences_changed', {
      ...bridge.snapshot.translationPreferences,
      autoFallback: false,
    });
    await waitFor(() => expect(within(translateView()).getByText(/isn’t supported/i)).toBeTruthy());
    expect(within(translateView()).queryByText('Unua teksto')).toBeNull();
    expect(runCalls).toHaveLength(countBeforeOff);

    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!);
    expect(within(translateView()).getByText('Edge-zh-2')).toBeTruthy();
  });

  it('preserves newer single-slot detectedSource and sourceEngine when a superseded batch finishes later', async () => {
    const user = userEvent.setup();
    let resolveInitialBatch!: (value: unknown) => void;
    let callCount = 0;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        callCount += 1;
        const payload = (args ?? {}) as Record<string, unknown>;
        if (callCount === 1) {
          return new Promise((resolve) => { resolveInitialBatch = resolve; });
        }
        return Promise.resolve({
          id: 'single-google',
          text: String(payload.text),
          sourceLanguage: 'fr',
          translation: { requestedSource: 'auto', engine: 'google', targetEngines: ['google'], strategyVersion: 1, detections: [] },
          targetLanguages: payload.targets as string[],
          translations: ['Google primary'],
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(callCount).toBe(1));

    // Switch Primary to Google while initial Edge batch is still pending.
    await user.click(within(translateView()).getByRole('button', { name: /translation service/i }));
    await user.click(within(screen.getByRole('dialog', { name: 'Translation Service' })).getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Google primary')).toBeTruthy());

    // Now the older Edge batch resolves with stale sourceLanguage 'en' — must NOT overwrite 'fr' or 'google' sourceEngine.
    await act(async () => {
      resolveInitialBatch({
        id: 'old-batch',
        text: 'First body text',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', targetEngines: ['edge', 'edge'], strategyVersion: 1, detections: [] },
        targetLanguages: ['zh-CN', 'en'],
        translations: ['Stale edge primary', 'Edge secondary'],
      });
    });

    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    await waitFor(() => expect(within(translateView()).getByText('Edge secondary')).toBeTruthy());

    await user.click(translateView().querySelector<HTMLButtonElement>('[data-tab="source"]')!);
    const metaText = translateView().querySelector('.clipboard-detail-metadata')?.textContent ?? '';
    expect(metaText).toContain('French');
    expect(metaText).toContain('Google Translate');
  });

  it('smart-selects Secondary tab when auto-detected source matches Primary and preserves explicit user tab picks', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const payload = args as { text: string; source: string; targets: string[] };
        return Promise.resolve({
          id: 'smart-1',
          text: payload.text,
          sourceLanguage: 'en',
          translation: { requestedSource: payload.source, engine: 'edge', strategyVersion: 1, detections: [] },
          targetLanguages: payload.targets,
          translations: payload.targets.map((lang) => `Result:${lang}`),
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // Default primary='en', secondary='zh-CN', source='auto', detected='en' -> smart-selects Secondary.
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Result:zh-CN')).toBeTruthy());
    expect(translateView().querySelector('[data-tab="secondary"]')?.getAttribute('aria-selected')).toBe('true');

    // Pure hover before any click stays locked; clicking Primary tab immediately unlocks hover so moving to another record resets to raw preview.
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(detailPane().dataset.translateView).toBe('true');

    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!);
    expect(within(translateView()).getByText('Result:en')).toBeTruthy();
    fireEvent.mouseMove(listRow('second'), { clientX: 45, clientY: 85 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    fireEvent.mouseMove(listRow('first'), { clientX: 40, clientY: 40 });
    await waitFor(() => expect(within(detailPane()).getByText('Hello world')).toBeTruthy());
    expect(detailPane().dataset.translateView).toBeUndefined();
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(translateView().querySelector('[data-tab="primary"]')?.getAttribute('aria-selected')).toBe('true');
    expect(within(translateView()).getByText('Result:en')).toBeTruthy();
  });

  it('shows cold-start skeleton, inputLimit on oversized clipboard text, Source read error, dash character count, localized fallback error, and storageError gates', async () => {
    let releaseColdTake!: (value: unknown) => void;
    let holdColdTake = false;
    let failTakes = false;
    let mode: 'normal' | 'partial-fallback-zh' = 'normal';
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_translation_take') {
        if (holdColdTake) {
          holdColdTake = false;
          return new Promise((resolve, reject) => {
            releaseColdTake = (v) => (v instanceof Error ? reject(v) : resolve(v));
          });
        }
        if (failTakes) return Promise.reject(new Error('read_failed'));
      }
      if (name === 'translation_run' && mode === 'partial-fallback-zh') {
        return Promise.resolve({
          partial: {
            id: 'zh-fail',
            sourceLanguage: 'fr',
            translations: ['', '次选成功'],
            errors: [null, null],
          },
        });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // 1) Cold start before clipboard_translation_take resolves renders skeleton and '—' character count.
    holdColdTake = true;
    failTakes = true;
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(translateView().querySelector('.translation-detail-skeleton')).toBeTruthy();
    expect(translateView().querySelector('[data-meta="characters"] > span:last-child')?.textContent).toBe('—');

    // 2) Rejecting take shows error on Primary AND when switching to Source tab (never blank), with '—' character count.
    await act(async () => { releaseColdTake(new Error('read_failed')); });
    await waitFor(() => expect(within(translateView()).getByText('Unable to read clipboard text.')).toBeTruthy());
    expect(translateView().querySelector('[data-meta="characters"] > span:last-child')?.textContent).toBe('—');
    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-tab="source"]')!);
    expect(within(translateView()).getByText('Unable to read clipboard text.')).toBeTruthy();
    expect(within(translateView()).getByRole('button', { name: 'Retry' })).toBeTruthy();

    // 3) Oversized record (> 2,000 lines) enters translate pane, shows inputLimit notice, '—' characters, and readable Source.
    failTakes = false;
    const oversizedText = Array.from({ length: 2005 }, (_, i) => `line-${i}`).join('\n');
    records[1] = { ...records[1], text: oversizedText };
    clickRowMenu('second', 'Translate');
    await waitFor(() => expect(within(translateView()).getByRole('status')).toBeTruthy());
    expect(translateView().querySelector('[data-meta="characters"] > span:last-child')?.textContent).toBe('—');
    expect(calls('translation_run')).toHaveLength(0);
    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-tab="source"]')!);
    expect(translateView().querySelector('.clipboard-detail-text')?.textContent).toContain('line-2004');

    // 4) zh-CN localized fallback error when partial response returns empty slot without error string, plus storageError disables copy/paste.
    mode = 'partial-fallback-zh';
    await emit('locale_changed', 'zh-CN');
    clickRowMenu('first', '翻译');
    const zhPane = () => document.querySelector<HTMLElement>('.clipboard-detail[data-translate-view="true"]')!;
    await waitFor(() => expect(within(zhPane()).getByText('翻译失败')).toBeTruthy());
    expect(zhPane().querySelector('[data-meta="characters"] > span:last-child')?.textContent).toBe('—');

    fireEvent.click(zhPane().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    await waitFor(() => expect(within(zhPane()).getByText('次选成功')).toBeTruthy());
    expect(zhPane().querySelector('[data-meta="characters"] > span:last-child')?.textContent).toBe('4');
    expect(zhPane().querySelector('[data-action="copy"] button')).toBeTruthy();

    await emit('storage_error', 'disk_full');
    await waitFor(() => expect(zhPane().querySelector<HTMLButtonElement>('[data-action="copy"] button')?.disabled).toBe(true));
    expect(zhPane().querySelector<HTMLButtonElement>('[data-action="paste"] button')?.disabled).toBe(true);
  });

  it('prevents stale translation_preferences_changed broadcasts from reverting in-flight language changes', async () => {
    const user = userEvent.setup();
    let releasePrefSave!: () => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_preferences_set') {
        return new Promise<void>((resolve) => { releasePrefSave = resolve; });
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    // Change Primary language to Japanese; translation_preferences_set stays in flight.
    await user.click(within(translateView()).getByRole('button', { name: 'Primary language: English' }));
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(translateView().querySelector('[data-tab="primary"]')?.getAttribute('aria-description')).toBe('Japanese'));

    // A stale broadcast arrives for Primary='de' while 'ja' save is still in flight -> must NOT revert 'ja' to 'de'.
    await act(async () => {
      emit('translation_preferences_changed', {
        ...bridge.snapshot.translationPreferences,
        primaryLanguage: 'de',
      });
    });
    expect(translateView().querySelector('[data-tab="primary"]')?.getAttribute('aria-description')).toBe('Japanese');

    await act(async () => { releasePrefSave(); });
  });

  it('copies and pastes the active translation tab when pressing ⌘C or Enter while focus stays on the left list', async () => {
    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    const rowBtn = listRow('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => rowBtn.focus());
    fireEvent.keyDown(rowBtn, { key: 'Tab', code: 'Tab' });
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy());

    const recordCopiesBefore = calls('clipboard_record_copy').length;
    const recordUsesBefore = calls('clipboard_record_use').length;
    fireEvent.keyDown(rowBtn, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' }));
    expect(calls('clipboard_record_copy')).toHaveLength(recordCopiesBefore);
    await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedTranslation'));

    fireEvent.keyDown(rowBtn, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2', sourceRecordId: 'first' }));
    expect(calls('clipboard_record_use')).toHaveLength(recordUsesBefore);
  });

  it('cancels in-flight translation when switching records or collapsing detail, disables dropdowns while cold/error, and preserves focus on Retry', async () => {
    const user = userEvent.setup();
    let rejectRun: ((err: Error) => void) | null = null;
    let resolveNextRun: ((res: unknown) => void) | null = null;
    let resolveCollapseRun: ((res: unknown) => void) | null = null;
    let runCall = 0;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        runCall += 1;
        if (runCall === 1) {
          return new Promise((_, reject) => { rejectRun = (err) => reject(err); });
        }
        if (runCall === 2) {
          return new Promise((resolve) => { resolveNextRun = resolve; });
        }
        if (runCall === 3) {
          return new Promise((resolve) => { resolveCollapseRun = resolve; });
        }
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    clickRowMenu('first', 'Translate');
    await waitFor(() => expect(translateView()).toBeTruthy());

    await waitFor(() => expect(rejectRun).not.toBeNull());
    await act(async () => { rejectRun!(new Error('network_timeout')); });
    const retryBtn = await within(translateView()).findByRole('button', { name: 'Retry' });
    retryBtn.focus();
    await user.click(retryBtn);

    // Focus moves safely to active tab instead of falling to document.body when .result-error unmounts.
    const primaryTab = within(translateView()).getByRole('tab', { name: 'Primary' });
    expect(document.activeElement).toBe(primaryTab);

    // Switching to translate another record while run #2 is still in flight cancels the previous translation.
    const cancelsBeforeSwitch = calls('translation_cancel').length;
    await windowState({ clipboardDetailId: 'second', clipboardDetailTranslate: true });
    await waitFor(() => expect(calls('translation_cancel').length).toBeGreaterThan(cancelsBeforeSwitch));
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'clipboard' });
    await act(async () => { resolveNextRun?.({ translations: ['Late'], errors: [null], sourceLanguage: 'fr', detections: [] }); });

    // Start translating 'second' (run #3 stays pending), then collapse detail -> cancels in-flight translation.
    clickRowMenu('second', 'Translate');
    await waitFor(() => expect(resolveCollapseRun).not.toBeNull());
    const cancelsBeforeCollapse = calls('translation_cancel').length;
    await windowState({ clipboardDetailVisible: false, clipboardDetailTranslate: false });
    await waitFor(() => expect(calls('translation_cancel').length).toBeGreaterThan(cancelsBeforeCollapse));
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'clipboard' });
    await act(async () => { resolveCollapseRun?.({ translations: ['Late collapse'], errors: [null], sourceLanguage: 'fr', detections: [] }); });
  });

  it('attaches structured table metadata only for TSV table clipboard records across batch and single-slot runs and preserves round-trip table recognition', async () => {
    const tsvText = 'Plan\tPrice\tNotes\nStarter, Basic\t$9\tEmail, chat\nPro\t$29\t24/7 support';
    const trailingEmptyTsvText = 'Name\tPhone\tCity\tNote\nAlice\t13800138000\tTokyo\tVIP\n\t13900139000\tOsaka\t';
    const markdownText = '## Release Notes\n\n- **Faster startup** — [Docs](https://example.com).';
    const translatedFirstTsvZh = '方案\t价格\t备注\n入门版, 基础\t$9\t邮件, 在线客服\n专业版\t$29\t全天候支持';
    const translatedFirstTsvJa = 'プラン\t価格\t備考\nスターター, ベーシック\t$9\tメール, チャット\nプロ\t$29\t24時間サポート';
    const translatedTsvZh = '姓名\t电话\t城市\t备注\n爱丽丝\t13800138000\t东京\tVIP\n\t13900139000\t大阪\t';
    const translatedTsvJa = '名前\t電話\t都市\t備考\nアリス\t13800138000\t東京\tVIP\n\t13900139000\t大阪\t';

    records = [
      { id: 'tsv1', kind: 'text', title: '', text: tsvText, date: '2026-11-12T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: tsvText.length, files: [] },
      { id: 'tsv2', kind: 'text', title: '', text: trailingEmptyTsvText, date: '2026-11-12T09:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: trailingEmptyTsvText.length, files: [] },
      { id: 'md', kind: 'text', title: '', text: markdownText, date: '2026-11-12T08:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: markdownText.length, files: [] },
      { id: 'plain', kind: 'text', title: '', text: 'Plain sentence', date: '2026-11-12T07:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: 14, files: [] },
    ];

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const req = args as { text: string; source: string; targets: string[]; retryEngine?: string };
        const byTarget: Record<string, Record<string, string>> = {
          [tsvText]: { 'zh-CN': translatedFirstTsvZh, ja: translatedFirstTsvJa },
          [trailingEmptyTsvText]: { 'zh-CN': translatedTsvZh, ja: translatedTsvJa },
        };
        const map = byTarget[req.text];
        if (map) {
          return {
            id: 'table-run',
            text: req.text,
            sourceLanguage: 'en',
            translation: {
              requestedSource: req.source,
              engine: req.retryEngine ?? bridge.snapshot.translationEngine,
              strategyVersion: 1,
              detections: [],
            },
            targetLanguages: req.targets,
            translations: req.targets.map((lang) => map[lang] ?? 'translated'),
          };
        }
      }
      return baseInvoke(name, args);
    });

    await mount('clipboard');
    await waitFor(() => expect(listRow('tsv1')).toBeTruthy());

    // 1. TSV record attaches parsed TSV table rows and displays serialized TSV output.
    const translatedTextNode = () => translateView().querySelector('.clipboard-detail-text')?.textContent;
    clickRowMenu('tsv1', 'Translate');
    await waitFor(() => expect(translatedTextNode()).toBe(translatedFirstTsvZh));
    const tsvBatchArgs = calls('translation_run').at(-1)?.[1] as Record<string, unknown>;
    expect(tsvBatchArgs).toEqual({
      text: tsvText,
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
      table: {
        format: 'tsv',
        rows: [
          ['Plan', 'Price', 'Notes'],
          ['Starter, Basic', '$9', 'Email, chat'],
          ['Pro', '$29', '24/7 support'],
        ],
      },
    });
    expect(parseSmartTable(translatedFirstTsvZh)).toEqual({ kind: 'table', format: 'tsv', rowCount: 3, colCount: 3 });

    // Single-slot target language switch keeps attaching table metadata.
    const user = userEvent.setup();
    await user.click(within(translateView()).getByRole('button', { name: 'Secondary language: Chinese (Simplified)' }));
    await user.click(within(await screen.findByRole('listbox')).getByRole('option', { name: /Japanese/i }));
    await waitFor(() => expect(translatedTextNode()).toBe(translatedFirstTsvJa));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({
      text: tsvText,
      scope: 'clipboard',
      lane: 'secondary',
      targets: ['ja'],
      table: {
        format: 'tsv',
        rows: [
          ['Plan', 'Price', 'Notes'],
          ['Starter, Basic', '$9', 'Email, chat'],
          ['Pro', '$29', '24/7 support'],
        ],
      },
    });

    // 2. Trailing-empty-cell Excel TSV is recognized via analyzeDetailText and preserves empty trailing columns.
    clickRowMenu('tsv2', 'Translate');
    await waitFor(() => expect(translatedTextNode()).toBe(translatedTsvJa));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({
      text: trailingEmptyTsvText,
      scope: 'clipboard',
      table: {
        format: 'tsv',
        rows: [
          ['Name', 'Phone', 'City', 'Note'],
          ['Alice', '13800138000', 'Tokyo', 'VIP'],
          ['', '13900139000', 'Osaka', ''],
        ],
      },
    });
    expect(parseSmartTable(translatedTsvJa)).toEqual({ kind: 'table', format: 'tsv', rowCount: 3, colCount: 4 });

    // 3. Markdown and plain prose omit the `table` key completely.
    clickRowMenu('md', 'Translate');
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: markdownText, scope: 'clipboard' }));
    expect('table' in (calls('translation_run').at(-1)?.[1] as Record<string, unknown>)).toBe(false);

    clickRowMenu('plain', 'Translate');
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Plain sentence', scope: 'clipboard' }));
    expect('table' in (calls('translation_run').at(-1)?.[1] as Record<string, unknown>)).toBe(false);
  });

  it('preserves permission_required paste feedback on Windows and avoids overriding native failure feedback on macOS', async () => {
    // 1. Portable / Windows: permission_required (UIPI) dispatches local pastePermissionRequired feedback.
    bridge.snapshot.capabilities = {
      ...bridge.snapshot.capabilities,
      platform: 'windows',
      nativeHistory: false,
      nativeChrome: false,
      nativeMaterial: false,
    };
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_text_paste') {
        return Promise.resolve({ status: 'failed', copyStatus: 'not_written', code: 'permission_required' });
      }
      return baseInvoke(name, args);
    });
    const receivedKinds: string[] = [];
    const onFeedback = (event: Event) => {
      receivedKinds.push((event as CustomEvent<string>).detail);
    };
    window.addEventListener('nami:clipboard-feedback', onFeedback);
    try {
      const winView = await mount('clipboard');
      await waitFor(() => expect(listRow('first')).toBeTruthy());
      clickRowMenu('first', 'Translate');
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
      const pasteBtn = translateView().querySelector<HTMLButtonElement>('[data-action="paste"] button')!;
      fireEvent.click(pasteBtn);
      await waitFor(() => expect(receivedKinds).toContain('pastePermissionRequired'));
      expect(receivedKinds).not.toContain('pasteFailed');
      winView.unmount();

      // 2. macOS nativeHistory: backend emits native failure feedback, so frontend must not overwrite it with pasteFailed.
      bridge.snapshot.capabilities = {
        ...bridge.snapshot.capabilities,
        platform: 'macos',
        nativeHistory: true,
        nativeChrome: true,
        nativeMaterial: true,
      };
      pendingContext = { recordId: 'first', text: records[0].text, error: null };
      bridge.snapshot.window.clipboardDetailVisible = true;
      bridge.snapshot.window.clipboardDetailId = 'first';
      bridge.snapshot.window.clipboardDetailTranslate = true;
      const macView = await mount('clipboard-detail');
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
      const feedbackBefore = calls('clipboard_feedback_emit').length;
      const macPasteBtn = translateView().querySelector<HTMLButtonElement>('[data-action="paste"] button')!;
      fireEvent.click(macPasteBtn);
      await waitFor(() => expect(calls('clipboard_text_paste').length).toBeGreaterThanOrEqual(2));
      await act(async () => {});
      expect(calls('clipboard_feedback_emit').slice(feedbackBefore)).toHaveLength(0);
      macView.unmount();
    } finally {
      window.removeEventListener('nami:clipboard-feedback', onFeedback);
    }
  });
});
