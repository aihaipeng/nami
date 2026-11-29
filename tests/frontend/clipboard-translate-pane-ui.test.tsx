// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount, windowState } from './harness';
import type { ClipboardDetailData } from '../../src/clipboard/ClipboardDetail';

let records: ClipboardDetailData[];
let pendingContext: { recordId: string; text: string; error: string | null } | null;
let pasteOutcome: { status: 'dispatched' | 'failed'; copyStatus: 'not_written' | 'current' | 'superseded'; code: string | null };

const listRow = (id: string) => document.querySelector<HTMLElement>(`.clipboard-panel [data-record-id="${id}"]`)!;
const detailPane = () => screen.getByRole('region', { name: 'Clipboard details' });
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
        sourceLanguage: request.source === 'auto' ? 'en' : request.source,
        translation: { ...output.translation, engine },
      };
    }
    return original(name, args);
  });
});

describe('clipboard detail translate view', () => {
  it('shares the single detail card with no third pane or divider, toggles back to preview, and switches cleanly between records', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // List-only + Translate -> opens single Detail card directly in translate mode (no third pane or divider)
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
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

    // List row never holds sustained active/pressed state; detail toolbar shows unified clean Back icon
    const rowTranslate = () => within(listRow('first')).getByRole('button', { name: 'Translate' });
    const detailBack = () => within(detailPane()).getByRole('button', { name: 'Back' });
    expect(listRow('first').dataset.translating).toBeUndefined();
    expect(rowTranslate().getAttribute('aria-pressed')).toBeNull();
    expect(rowTranslate().classList.contains('record-active')).toBe(false);
    expect(detailBack().dataset.tooltip).toBe('Back');
    expect(detailBack().getAttribute('aria-pressed')).toBeNull();
    expect(detailBack().classList.contains('record-active')).toBe(false);
    expect(detailBack().querySelector('.lucide-undo-2')).toBeTruthy();

    // Clicking Back inside detail toolbar returns to normal detail preview while keeping detail open
    fireEvent.click(detailBack());
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Hello world')).toBeTruthy();
    expect(listRow('first').dataset.translating).toBeUndefined();
    expect(within(detailPane()).queryByRole('button', { name: 'Copy' })).toBeNull();
    expect(within(detailPane()).queryByRole('button', { name: 'Paste' })).toBeNull();

    // Re-enter translate from detail toolbar, then click second record's Translate -> switches cleanly
    // and mounts a fresh tab bar for the new record without reusing the previous record's tab buttons.
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    const firstTabs = translateView().querySelector<HTMLElement>('.clipboard-translate-tabs')!;
    const firstPrimaryTab = within(firstTabs).getByRole('button', { name: 'Primary' });
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Good morning', scope: 'clipboard' }));
    expect(bridge.snapshot.window.clipboardDetailId).toBe('second');
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);
    expect(listRow('second').dataset.translating).toBeUndefined();
    const secondTabs = translateView().querySelector<HTMLElement>('.clipboard-translate-tabs')!;
    expect(secondTabs).not.toBe(firstTabs);
    expect(firstPrimaryTab.isConnected).toBe(false);

    // Clicking second record's Translate again re-translates instead of exiting back to preview,
    // resetting to the Primary tab and closing any open translate dropdown.
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Original' }));
    expect(within(translateView()).getByRole('button', { name: 'Original' }).getAttribute('aria-pressed')).toBe('true');
    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-action="engine"] button')!);
    expect(document.querySelector('.language-popover')).toBeTruthy();
    const runsBeforeRetranslate = calls('translation_run').length;
    const exitsBeforeRetranslate = calls('clipboard_detail_mode_exit').length;
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(runsBeforeRetranslate + 1));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Good morning', scope: 'clipboard' });
    expect(detailPane().dataset.translateView).toBe('true');
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(exitsBeforeRetranslate);
    expect(document.querySelector('.language-popover')).toBeNull();
    expect(within(translateView()).getByRole('button', { name: 'Primary' }).getAttribute('aria-pressed')).toBe('true');

    // Exiting translation is handled by Detail's Back button (via clipboard_detail_mode_exit).
    fireEvent.click(detailBack());
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Good morning')).toBeTruthy();
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(false);
    expect(calls('clipboard_detail_mode_exit')).toHaveLength(exitsBeforeRetranslate + 1);
  });

  it('preserves per-record translate state and cached results across hover/arrow switching and detail collapse, and resets on clipboard hide', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    // Switch to Secondary tab on first record to verify tab state is also restored.
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Secondary' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy());
    const runsAfterFirst = calls('translation_run').length;
    const cancelsBefore = calls('translation_cancel').length;

    // Hovering another record shows that record's own normal preview (never auto-translates it)
    // without cancelling or discarding first record's translation.
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    expect(calls('translation_cancel')).toHaveLength(cancelsBefore);
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Hovering back to first record restores its translate view, Secondary tab, and cached text with 0 extra translation_run calls!
    fireEvent.mouseMove(listRow('first'), { clientX: 40, clientY: 40 });
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(within(translateView()).getByRole('button', { name: 'Secondary' }).getAttribute('aria-pressed')).toBe('true');
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Arrow-navigating to second record shows normal preview; navigating back restores cached translate view with 0 extra requests.
    act(() => listRow('first').querySelector<HTMLButtonElement>('.history-row-select')!.focus());
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown', code: 'ArrowDown' });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp', code: 'ArrowUp' });
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(calls('translation_run')).toHaveLength(runsAfterFirst);

    // Collapsing and re-expanding detail pane while main clipboard stays open preserves remembered translate view & cache.
    fireEvent.click(screen.getByRole('button', { name: 'Collapse details' }));
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailVisible).toBe(false));
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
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

    await mount('translation');
    await waitFor(() => expect(listRow('rec-1')).toBeTruthy());

    // Start translating rec-1, hover rec-2 BEFORE translation resolves -> rec-2 shows normal preview without aborting rec-1.
    fireEvent.click(within(listRow('rec-1')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(resolvePending).not.toBeNull());
    fireEvent.mouseMove(listRow('rec-2'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Record body 2')).toBeTruthy());

    // Resolve rec-1 while viewing rec-2, then hover back to rec-1 -> result renders immediately with 0 extra calls!
    const finish = resolvePending!;
    resolvePending = () => {};
    await act(async () => {
      finish({
        id: 'inflight-1',
        text: 'Record body 1',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['en', 'zh-CN'],
        translations: ['Cached inflight result', '缓存结果'],
      });
    });
    const runsAfterInflight = calls('translation_run').length;
    fireEvent.mouseMove(listRow('rec-1'), { clientX: 40, clientY: 40 });
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(within(translateView()).getByText('Cached inflight result')).toBeTruthy();
    expect(calls('translation_run')).toHaveLength(runsAfterInflight);

    // Translate rec-2 through rec-21 (total 21 records) -> rec-1 is evicted from 20-entry LRU and forgotten on backend!
    for (let i = 2; i <= 21; i++) {
      fireEvent.click(within(listRow(`rec-${i}`)).getByRole('button', { name: 'Translate' }));
      await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe(`rec-${i}`));
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    }
    expect(calls('clipboard_detail_mode_forget').some(([, args]) => ((args as { recordIds?: string[] })?.recordIds ?? []).includes('rec-1'))).toBe(true);
    expect(bridge.detailModes.has('rec-1')).toBe(false);

    // Hovering back to evicted rec-1 shows normal preview (no blank translate pane, no surprise re-fetch).
    const runsBeforeEvictedHover = calls('translation_run').length;
    fireEvent.mouseMove(listRow('rec-1'), { clientX: 42, clientY: 42 });
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    await waitFor(() => expect(within(detailPane()).getByText('Record body 1')).toBeTruthy());
    expect(calls('translation_run')).toHaveLength(runsBeforeEvictedHover);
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
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // Enter normal detail: Image tab hides Translate, switching to Text tab reveals Translate.
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    await waitFor(() => expect(detailPane().querySelector('.clipboard-image-preview')).not.toBeNull());
    expect(within(listRow('first')).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(detailPane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.click(detailPane().querySelector<HTMLButtonElement>('.clipboard-detail-mode [data-tab="text"]')!);
    await waitFor(() => expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy());

    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);

    // Image translation keeps the exact 3 standard tabs (Primary / Secondary / Original) with no Image tab.
    const tabs = [...translateView().querySelectorAll<HTMLButtonElement>('.clipboard-translate-tabs button')];
    expect(tabs.map((btn) => btn.textContent)).toEqual(['Primary', 'Secondary', 'Original']);
    expect(tabs[0].getAttribute('aria-pressed')).toBe('true');
    expect(translateView().querySelector('[data-tab="image"]')).toBeNull();

    // Original tab shows the OCR text.
    fireEvent.click(tabs[2]);
    await waitFor(() => expect(within(translateView()).getByText('Recognized banner text')).toBeTruthy());

    // Clicking Back exits translate view and returns to the Text tab we entered from.
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Back' }));
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy();
    expect(detailPane().querySelector('.clipboard-detail-mode [data-tab="text"]')?.getAttribute('aria-pressed')).toBe('true');
  });

  it('shows Primary/Secondary/Original tabs, exact 6-button single-row toolbar, targeted language switching, and read-only source', async () => {
    const user = userEvent.setup();
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    // Metadata shows Target/Source, Characters, then Service with its icon
    const metadata = translateView().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    const metadataLabels = () => Array.from(metadata.children, (row) => row.firstElementChild?.textContent);
    expect(metadataLabels()).toEqual(['Target', 'Characters', 'Service']);
    expect(within(metadata).getByText('Microsoft Edge Translate')).toBeTruthy();
    expect(metadata.querySelector<HTMLImageElement>('img.history-origin')?.getAttribute('src')).toBeTruthy();
    expect(within(metadata).getByText('23')).toBeTruthy();
    expect(within(metadata).getByText('English')).toBeTruthy();

    // Top tabs show Primary/Secondary/Original in order with Primary active by default and no hover tooltip bubble
    const tabs = within(translateView()).getByRole('group', { name: 'Translation view' });
    expect(within(tabs).getAllByRole('button').map((button) => button.dataset.tab)).toEqual(['primary', 'secondary', 'source']);
    expect(within(tabs).getAllByRole('button').map((button) => button.textContent)).toEqual(['Primary', 'Secondary', 'Original']);
    const sourceTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    const primaryTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    const secondaryTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!;
    expect(sourceTab().textContent).toBe('Original');
    expect(sourceTab().dataset.tooltip).toBeUndefined();
    expect(sourceTab().getAttribute('aria-description')).toBe('Auto-Detect · English');
    expect(primaryTab().textContent).toBe('Primary');
    expect(primaryTab().dataset.tooltip).toBeUndefined();
    expect(primaryTab().getAttribute('aria-description')).toBe('English');
    expect(primaryTab().getAttribute('aria-pressed')).toBe('true');
    expect(secondaryTab().textContent).toBe('Secondary');
    expect(secondaryTab().dataset.tooltip).toBeUndefined();
    expect(secondaryTab().getAttribute('aria-description')).toBe('Chinese (Simplified)');

    // Single-row replacement toolbar has 6 icons once translation finishes: Copy, Paste, Speak, Back, Language, Engine (no Note/Favorite/Pin/Delete)
    const actionItems = Array.from(translateView().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])'));
    expect(actionItems.map((el) => el.dataset.action)).toEqual(['copy', 'paste', 'speak', 'translate', 'language', 'engine']);
    expect(within(translateView()).queryByRole('button', { name: 'Note' })).toBeNull();
    expect(within(translateView()).queryByRole('button', { name: 'Favorite' })).toBeNull();

    // Switch Primary language -> retranslates only Primary (reuseTargetIndex: 0)
    await user.click(within(translateView()).getByRole('button', { name: 'Primary language: English' }));
    expect(screen.getByRole('dialog', { name: 'Primary language' })).toBeTruthy();
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(primaryTab().getAttribute('aria-description')).toBe('Japanese');
    expect(within(metadata).getByText('Japanese')).toBeTruthy();
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['ja', 'zh-CN'],
      scope: 'clipboard',
      reuseTargetIndex: 0,
    });

    // Switch to Secondary -> switch Secondary language (reuseTargetIndex: 1)
    await user.click(secondaryTab());
    expect(within(translateView()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(metadataLabels()).toEqual(['Target', 'Characters', 'Service']);
    await user.click(within(translateView()).getByRole('button', { name: 'Secondary language: Chinese (Simplified)' }));
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(secondaryTab().getAttribute('aria-description')).toBe('French');
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['ja', 'fr'],
      scope: 'clipboard',
      reuseTargetIndex: 1,
    });

    // Switch to Source tab -> read-only source display with Auto-Detect · English
    await user.click(sourceTab());
    expect(translateView().querySelector('textarea')).toBeNull();
    expect(within(translateView()).getByText('Hello world')).toBeTruthy();
    expect(metadataLabels()).toEqual(['Source', 'Characters', 'Service']);
    expect(within(metadata).getByText('11')).toBeTruthy();
    expect(within(metadata).getByText('Auto-Detect · English')).toBeTruthy();

    // Cmd+Return does not retranslate
    fireEvent.keyDown(translateView(), { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('translation_run')).toHaveLength(3);

    // Change Source language to German -> manual source label without Auto-Detect prefix, retranslates both targets
    await user.click(within(translateView()).getByRole('button', { name: 'Source language: English' }));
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

    // Secondary language cannot be disabled (no None option), and picking the primary language swaps them.
    await user.click(secondaryTab());
    await user.click(within(translateView()).getByRole('button', { name: 'Secondary language: French' }));
    expect(screen.queryByRole('option', { name: 'None' })).toBeNull();
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(5));
    expect(within(tabs).getAllByRole('button').map((button) => button.dataset.tab)).toEqual(['primary', 'secondary', 'source']);
    expect(primaryTab().getAttribute('aria-description')).toBe('French');
    expect(secondaryTab().getAttribute('aria-description')).toBe('Japanese');
  });

  it('supports Copy and Paste buttons in translate view with disabled loading state, silent failure, tab reset, and keeps Return/⌘C/⌘1–2 behavior', async () => {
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

    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());

    // While translating, Copy, Paste, and Speak stay hidden while Back, Language, and Engine remain anchored and interactive
    const copyBtn = () => translateView().querySelector<HTMLButtonElement>('[data-action="copy"] button')!;
    const pasteBtn = () => translateView().querySelector<HTMLButtonElement>('[data-action="paste"] button')!;
    expect(translateView().querySelector('[data-action="copy"]')).toBeNull();
    expect(translateView().querySelector('[data-action="paste"]')).toBeNull();
    expect(translateView().querySelector('[data-action="speak"]')).toBeNull();
    expect(within(translateView()).getByRole('button', { name: 'Back' })).toBeTruthy();
    expect(Array.from(translateView().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])')).map((el) => el.dataset.action)).toEqual(['translate', 'language', 'engine']);

    // Resolve translation -> Copy, Paste, and Speak pop out together before Back
    await act(async () => {
      resolveTranslation({
        id: 't-1',
        text: 'Hello world',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['en', 'zh-CN'],
        translations: ['Synthetic translation 1', 'Synthetic translation 2'],
      });
    });
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Speak primary translation' })).toBeTruthy());
    expect(Array.from(translateView().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])')).map((el) => el.dataset.action)).toEqual(['copy', 'paste', 'speak', 'translate', 'language', 'engine']);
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

    // Copy & Paste on Original tab passes sourceRecordId and updates labels for Original
    fireEvent.click(translateView().querySelector('[data-tab="source"]')!);
    expect(copyBtn().getAttribute('aria-label')).toBe('Copy original');
    expect(pasteBtn().getAttribute('aria-label')).toBe('Paste original');
    fireEvent.click(copyBtn());
    await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Hello world', sourceRecordId: 'first' }));
    fireEvent.click(pasteBtn());
    await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Hello world', sourceRecordId: 'first' }));

    // ⌘1 / ⌘2 remain no-ops in translate view; native selection ⌘C stays allowed; Return pastes the original record
    fireEvent.click(translateView().querySelector('[data-tab="primary"]')!);
    act(() => detailPane().focus());
    const usesBefore = calls('clipboard_record_use').length;
    fireEvent.keyDown(detailPane(), { key: '1', code: 'Digit1', metaKey: true });
    fireEvent.keyDown(detailPane(), { key: '2', code: 'Digit2', metaKey: true });
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore);
    expect(calls('translation_copy')).toHaveLength(0);

    const selection = document.getSelection()!;
    selection.selectAllChildren(within(detailPane()).getByText('Synthetic translation 1'));
    expect(fireEvent.keyDown(detailPane(), { key: 'c', code: 'KeyC', metaKey: true })).toBe(true);
    selection.removeAllRanges();

    // Return in translate view still pastes the original record from the list (never the translation)
    const textPastesBefore = calls('clipboard_text_paste').length;
    fireEvent.keyDown(detailPane(), { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(usesBefore + 1));
    expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });
    expect(calls('clipboard_text_paste')).toHaveLength(textPastesBefore);
  });

  it('steps back layer by layer on Escape (dropdown -> translate -> hide clipboard) and blocks Command-W', async () => {
    const user = userEvent.setup();
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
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
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    const tab = translateView().querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    act(() => tab.focus());
    fireEvent.keyDown(tab, { key: 'y', code: 'KeyY', metaKey: true });
    const row = listRow('first').querySelector('.history-row-select');
    await waitFor(() => expect(document.activeElement).toBe(row));
    expect(screen.queryByRole('region', { name: 'Clipboard details' })).toBeNull();
  });

  it('opens engine dropdown to temporarily switch translation service and retranslate both targets, and displays Edge when Google falls back', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    const metadata = () => translateView().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    expect(within(metadata()).getByText('Google Translate')).toBeTruthy();

    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    const engineDialog = screen.getByRole('dialog', { name: 'Translation Service' });
    expect(within(engineDialog).getByRole('option', { name: 'Microsoft Edge Translate' }).querySelector('img.language-option-icon')).toBeTruthy();
    expect(within(engineDialog).getByRole('option', { name: 'Google Translate' }).querySelector('img.language-option-icon')).toBeTruthy();

    await user.click(within(engineDialog).getByRole('option', { name: 'Microsoft Edge Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(within(metadata()).getByText('Microsoft Edge Translate')).toBeTruthy();
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
      retryEngine: 'edge',
    });
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Selecting already-active engine is a no-op
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Microsoft Edge Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Edge Translate' }));
    expect(calls('translation_run')).toHaveLength(2);

    // Selecting Google switches back
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Microsoft Edge Translate' }));
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(within(metadata()).getByText('Google Translate')).toBeTruthy();

    // Switch back to Edge temporarily, then translate another record -> resets to default Google Translate (with simulated backend Edge fallback)
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Edge Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(4));

    const prevImpl = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const result = await prevImpl(name, args) as { translation: Record<string, unknown>; [key: string]: unknown };
        return { ...result, translations: ['Edge fallback 1', 'Edge fallback 2'], translation: { ...result.translation, engine: 'edge' } };
      }
      return prevImpl(name, args);
    });
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Edge fallback 1')).toBeTruthy());
    expect(calls('translation_run')[4][1]).toEqual({
      text: 'Good morning',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
    });
    expect(within(translateView()).queryByRole('alert')).toBeNull();
    expect(within(metadata()).getByText('Microsoft Edge Translate')).toBeTruthy();
  });

  it('switches a clipboard session to Apple and leaves an unsupported target isolated', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    bridge.snapshot.translationPreferences.sourceLanguage = 'eo';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'eo';
    const user = userEvent.setup();
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    const appleOptionIcon = screen.getByRole('option', { name: 'Apple Translate' }).querySelector('.language-option-icon');
    expect(appleOptionIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleOptionIcon?.getAttribute('style')).toContain('url(');
    await user.click(screen.getByRole('option', { name: 'Apple Translate' }));
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Hello world', source: 'auto', targets: ['en'], scope: 'clipboard', retryEngine: 'apple',
    }));
    const appleMetadata = translateView().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    await waitFor(() => expect(within(appleMetadata).getByText('Apple Translate')).toBeTruthy());
    const appleServiceIcon = appleMetadata.querySelector('.history-origin');
    expect(appleServiceIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleServiceIcon?.getAttribute('style')).toContain('url(');
    const appleSecondaryTab = within(translateView()).getByRole('button', { name: 'Secondary' });
    expect(appleSecondaryTab.getAttribute('aria-description')).toBe('Esperanto (unavailable)');
    await user.click(appleSecondaryTab);
    expect(within(translateView()).getByText(/not supported/)).toBeTruthy();
    expect(calls('translation_preferences_set')).toHaveLength(0);
  });

  it('keeps supported targets working when switching to Edge with a Google-only language, and retranslates on Settings engine change', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    bridge.snapshot.translationPreferences.sourceLanguage = 'eo';
    bridge.snapshot.translationPreferences.primaryLanguage = 'zh-CN';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'eo';
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

    await user.click(within(translateView()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Edge Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['zh-CN'],
      scope: 'clipboard',
      retryEngine: 'edge',
    });
    expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy();
    expect(within(translateView()).queryByText(/not supported/)).toBeNull();

    const edgeSecondaryTab = within(translateView()).getByRole('button', { name: 'Secondary' });
    expect(edgeSecondaryTab.getAttribute('aria-description')).toBe('Esperanto (unavailable)');
    await user.click(edgeSecondaryTab);
    expect(within(translateView()).getByText(/not supported/)).toBeTruthy();
    await user.click(within(translateView()).getByRole('button', { name: /Secondary language:/ }));
    await user.click(screen.getByRole('option', { name: 'Chinese (Literary)' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['zh-CN', 'lzh'],
      scope: 'clipboard',
      reuseTargetIndex: 1,
      retryEngine: 'edge',
    });
    expect(calls('translation_preferences_set')).toHaveLength(0);

    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences.engine = 'edge';
    await emit('translation_engine_changed', 'edge');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(4));
    expect(calls('translation_run')[3][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['zh-CN', 'lzh'],
      scope: 'clipboard',
    });
  });

  it('cancels pending clipboard translation and resets state when session ends', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') return new Promise(() => {});
      return baseInvoke(name, args);
    });
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    const sourceTab = translateView().querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    expect(sourceTab.textContent).toBe('Original');
    expect(sourceTab.dataset.tooltip).toBeUndefined();
    expect(sourceTab.getAttribute('aria-description')).toBe('Auto-Detect');
    const before = calls('translation_cancel').length;
    await windowState({ clipboardDetailVisible: false, clipboardDetailTranslate: false, recordsSession: 1 });
    expect(calls('translation_cancel').length).toBeGreaterThan(before);
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'clipboard' });
  });

  it('shows hover tooltip bubbles only on toolbar icon buttons (not segmented tabs) in EN and zh-CN and hides them while dropdowns open', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Speak primary translation' })).toBeTruthy());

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
    expect(actionButtons).toHaveLength(6);
    for (const button of actionButtons) {
      expect(button.dataset.tooltip?.trim()).toBeTruthy();
      expect(button.dataset.tooltip).not.toContain('\n');
      expect(button.getAttribute('title')).toBeNull();
    }
    const sourceTab = pane.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    const primaryTab = pane.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    const secondaryTab = pane.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!;

    const backBtn = within(pane).getByRole('button', { name: 'Back' });
    expect(backBtn.dataset.tooltip).toBe('Back');
    expect(backBtn.querySelector('.lucide-undo-2')).toBeTruthy();
    fireEvent.mouseOver(backBtn);
    expect(screen.getByRole('tooltip').textContent).toBe('Back');
    expect(screen.getByRole('tooltip').hasAttribute('data-multiline')).toBe(false);
    expect(screen.getByRole('tooltip').querySelector('.action-tooltip-text')?.textContent).toBe('Back');
    const primaryCopyBtn = within(pane).getByRole('button', { name: 'Copy primary translation' });
    const primaryPasteBtn = within(pane).getByRole('button', { name: 'Paste primary translation' });
    const primarySpeakBtn = within(pane).getByRole('button', { name: 'Speak primary translation' });
    expect(primaryCopyBtn.dataset.tooltip).toBe('Copy primary translation');
    expect(primaryPasteBtn.dataset.tooltip).toBe('Paste primary translation');
    expect(primarySpeakBtn.dataset.tooltip).toBe('Speak primary translation');
    fireEvent.mouseOver(primaryCopyBtn);
    expect(screen.getByRole('tooltip').textContent).toBe('Copy primary translation');
    fireEvent.mouseOver(primaryPasteBtn);
    expect(screen.getByRole('tooltip').textContent).toBe('Paste primary translation');
    fireEvent.mouseOver(primarySpeakBtn);
    expect(screen.getByRole('tooltip').textContent).toBe('Speak primary translation');

    const primaryLangButton = within(pane).getByRole('button', { name: /Primary language:/ });
    expect(primaryLangButton.dataset.tooltip).toBe('Switch primary language');
    fireEvent.mouseOver(primaryLangButton);
    expect(screen.getByRole('tooltip').textContent).toBe('Switch primary language');

    fireEvent.click(sourceTab);
    expect(within(pane).getByRole('button', { name: 'Copy original' }).dataset.tooltip).toBe('Copy original');
    expect(within(pane).getByRole('button', { name: 'Paste original' }).dataset.tooltip).toBe('Paste original');
    expect(within(pane).getByRole('button', { name: 'Speak original' }).dataset.tooltip).toBe('Speak original');
    expect(within(pane).getByRole('button', { name: /Source language:/ }).dataset.tooltip).toBe('Switch source language');
    fireEvent.click(secondaryTab);
    expect(within(pane).getByRole('button', { name: 'Copy secondary translation' }).dataset.tooltip).toBe('Copy secondary translation');
    expect(within(pane).getByRole('button', { name: 'Paste secondary translation' }).dataset.tooltip).toBe('Paste secondary translation');
    expect(within(pane).getByRole('button', { name: 'Speak secondary translation' }).dataset.tooltip).toBe('Speak secondary translation');
    expect(within(pane).getByRole('button', { name: /Secondary language:/ }).dataset.tooltip).toBe('Switch secondary language');

    await emit('locale_changed', 'zh-CN');
    expect(within(pane).getByRole('button', { name: '返回' }).dataset.tooltip).toBe('返回');
    expect(within(pane).getByRole('button', { name: '朗读次选译文' }).dataset.tooltip).toBe('朗读次选译文');
    expect(Array.from(pane.querySelectorAll<HTMLButtonElement>('.clipboard-translate-tabs button'), (button) => button.textContent)).toEqual(['首选译文', '次选译文', '原文']);
    expect(sourceTab.textContent).toBe('原文');
    expect(sourceTab.dataset.tooltip).toBeUndefined();
    expect(sourceTab.getAttribute('aria-description')).toBe('自动检测 · 英语');
    expect(primaryTab.textContent).toBe('首选译文');
    expect(primaryTab.dataset.tooltip).toBeUndefined();
    expect(primaryTab.getAttribute('aria-description')).toBe('英语');
    expect(secondaryTab.textContent).toBe('次选译文');
    expect(secondaryTab.dataset.tooltip).toBeUndefined();
    expect(secondaryTab.getAttribute('aria-description')).toBe('简体中文');
    expect(pane.querySelector('.clipboard-detail-metadata')?.textContent).toContain('简体中文');
    expect(within(pane).getByRole('button', { name: '复制次选译文' }).dataset.tooltip).toBe('复制次选译文');
    expect(within(pane).getByRole('button', { name: '粘贴次选译文' }).dataset.tooltip).toBe('粘贴次选译文');
    expect(within(pane).getByRole('button', { name: /次选语言:/ }).dataset.tooltip).toBe('切换次选语言');
    fireEvent.click(primaryTab);
    expect(within(pane).getByRole('button', { name: '复制首选译文' }).dataset.tooltip).toBe('复制首选译文');
    expect(within(pane).getByRole('button', { name: '粘贴首选译文' }).dataset.tooltip).toBe('粘贴首选译文');
    expect(within(pane).getByRole('button', { name: /首选语言:/ }).dataset.tooltip).toBe('切换首选语言');
    fireEvent.click(sourceTab);
    expect(within(pane).getByRole('button', { name: '复制原文' }).dataset.tooltip).toBe('复制原文');
    expect(within(pane).getByRole('button', { name: '粘贴原文' }).dataset.tooltip).toBe('粘贴原文');
    expect(within(pane).getByRole('button', { name: /源语言:/ }).dataset.tooltip).toBe('切换源语言');
    await emit('locale_changed', 'en');
    fireEvent.click(primaryTab);

    const engineButton = within(pane).getByRole('button', { name: /Translation Service:/ });
    fireEvent.mouseOver(engineButton);
    expect(screen.getAllByRole('tooltip')).toHaveLength(1);
    expect(screen.getByRole('tooltip').textContent).toBe('Switch translation engine');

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
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    await act(async () => {});
    expect(within(translateView()).queryByText('Your translation will appear here')).toBeNull();
    expect(translateView().querySelector('.clipboard-translate-empty')).toBeNull();
  });

  it('routes clipboard navigation and window shortcuts after clicking inside detail translate view without triggering quick-paste ⌘1/⌘2', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    const pane = translateView();
    act(() => pane.focus());

    const usesBefore = calls('clipboard_record_use').length;
    expect(fireEvent.keyDown(pane, { key: '1', code: 'Digit1', metaKey: true })).toBe(true);
    expect(fireEvent.keyDown(pane, { key: '2', code: 'Digit2', metaKey: true })).toBe(true);
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore);

    const pinsBefore = calls('window_pin').length;
    expect(fireEvent.keyDown(pane, { key: 'p', code: 'KeyP', metaKey: true })).toBe(false);
    await waitFor(() => expect(calls('window_pin').length).toBe(pinsBefore + 1));
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'clipboard', pinned: true });

    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'f', code: 'KeyF', metaKey: true })).toBe(false);
    expect(document.activeElement).toBe(screen.getByRole('searchbox'));

    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'k', code: 'KeyK', metaKey: true })).toBe(false);
    expect(await screen.findByRole('dialog', { name: 'HotKey' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull());

    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(listRow('second').querySelector('.history-row-select')));

    act(() => detailPane().focus());
    expect(fireEvent.keyDown(detailPane(), { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Favorite clipboard records' }).getAttribute('aria-pressed')).toBe('true'));
  });

  it('offers current-engine Retry and alternate-engine Retry on total failure and retranslates all supported targets', async () => {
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
    bridge.snapshot.translationPreferences.primaryLanguage = 'en';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'sv';
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Apple language pack missing')).toBeTruthy());
    expect(within(translateView()).getByRole('button', { name: 'Retry' })).toBeTruthy();

    fireEvent.click(within(translateView()).getByRole('button', { name: 'Retry with Edge' }));
    await waitFor(() => expect(within(translateView()).getByText('Edge:en')).toBeTruthy());
    expect(translateView().querySelector('.clipboard-detail-metadata')?.textContent).toContain('Microsoft Edge Translate');
    fireEvent.click(translateView().querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    expect(await within(translateView()).findByText('Edge:sv')).toBeTruthy();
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
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // 1. Image row and context menu omit Translate; expanding detail defaults to Image preview without Translate,
    //    and switching to Text tab reveals Translate whose click turns directly into Back icon while keeping list row stateless.
    expect(within(listRow('first')).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(listRow('first')).queryByRole('button', { name: 'Extract text' })).toBeNull();
    fireEvent.contextMenu(listRow('first'));
    expect(screen.queryByRole('menuitem', { name: 'Translate' })).toBeNull();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape', code: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    await waitFor(() => expect(detailPane().querySelector('.clipboard-image-preview')).toBeTruthy());
    expect(within(detailPane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.click(detailPane().querySelector<HTMLButtonElement>('.clipboard-detail-mode [data-tab="text"]')!);
    await waitFor(() => expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy());
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(listRow('first').dataset.translating).toBeUndefined();
    const detailBackInTranslate = () => within(translateView()).getByRole('button', { name: 'Back' });
    expect(detailBackInTranslate().dataset.tooltip).toBe('Back');
    expect(detailBackInTranslate().classList.contains('record-active')).toBe(false);
    expect(detailBackInTranslate().classList.contains('record-copied')).toBe(false);
    expect(detailBackInTranslate().querySelector('.lucide-undo-2')).toBeTruthy();

    // Pointer leaving row collapses actions cleanly (data-pointer-outside set with no data-translating override).
    fireEvent.pointerLeave(listRow('first'), { relatedTarget: document.body });
    expect(document.querySelector('.clipboard-panel')?.hasAttribute('data-pointer-outside')).toBe(true);

    // Exiting via Detail Back returns directly to the Text tab we entered from.
    fireEvent.click(detailBackInTranslate());
    await waitFor(() => expect(detailPane().dataset.translateView).toBeUndefined());
    expect(within(detailPane()).getByText('Recognized banner text')).toBeTruthy();
    expect(detailPane().querySelector('.clipboard-detail-mode [data-tab="text"]')?.getAttribute('aria-pressed')).toBe('true');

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
    expect(detailPane().querySelector('.clipboard-detail-mode [data-tab="text"]')?.getAttribute('aria-pressed')).toBe('true');
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(false);
    expect(calls('window_hide')).toHaveLength(0);

    // 4. Text record Note editor while in Translate view: 1st Esc closes Note -> 2nd Esc exits Translate -> 3rd Esc hides clipboard.
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    fireEvent.click(within(detailPane()).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());
    expect(bridge.snapshot.window.clipboardDetailTranslate).toBe(true);

    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Note' }));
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

  it('shows speech button only after translation finishes, toggles play/stop, stops on tab/exit, and hides unsupported or mul/und languages', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let resolveRun!: (value: unknown) => void;
    let sourceLangResponse = 'en';
    let deferNextRun = true;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run' && deferNextRun) {
        deferNextRun = false;
        const request = args as { text: string; source: string; targets: string[] };
        return new Promise((resolve) => {
          resolveRun = (override?: unknown) => resolve(override ?? {
            id: 'speech-t1',
            text: request.text,
            sourceLanguage: sourceLangResponse,
            translation: { requestedSource: request.source, engine: 'edge', strategyVersion: 1, detections: [] },
            targetLanguages: request.targets,
            translations: request.targets.map((_, idx) => `Spoken result ${idx + 1}`),
          });
        });
      }
      if (name === 'translation_run') {
        const request = args as { text: string; source: string; targets: string[] };
        return {
          id: 'speech-t2',
          text: request.text,
          sourceLanguage: sourceLangResponse,
          translation: { requestedSource: request.source, engine: 'edge', strategyVersion: 1, detections: [] },
          targetLanguages: request.targets,
          translations: request.targets.map((_, idx) => `Spoken result ${idx + 1}`),
        };
      }
      return baseInvoke(name, args);
    });

    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translateView()).toBeTruthy());

    // While translating, speak button must not appear on Primary or Original tabs.
    expect(translateView().querySelector('[data-action="speak"]')).toBeNull();
    fireEvent.click(translateView().querySelector('[data-tab="source"]')!);
    expect(translateView().querySelector('[data-action="speak"]')).toBeNull();

    // Once translation completes, speak button appears for supported languages.
    fireEvent.click(translateView().querySelector('[data-tab="primary"]')!);
    await act(async () => { resolveRun(undefined); });
    const speakPrimary = await waitFor(() => within(translateView()).getByRole('button', { name: 'Speak primary translation' }));
    expect(speakPrimary.getAttribute('aria-pressed')).toBe('false');

    // Click Speak -> invokes speech_speak, switches to Stop speaking pressed state.
    fireEvent.click(speakPrimary);
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Stop speaking' }).getAttribute('aria-pressed')).toBe('true'));
    expect(calls('speech_speak').at(-1)?.[1]).toEqual({
      text: 'Spoken result 1',
      language: 'en',
      scope: 'clipboard',
      recordId: 'first',
      tab: 'primary',
    });
    expect(document.querySelector('.record-feedback')).toBeNull();

    // Switching tabs immediately stops active speech.
    const stopBeforeTab = calls('speech_stop').length;
    fireEvent.click(translateView().querySelector('[data-tab="source"]')!);
    await waitFor(() => expect(calls('speech_stop').length).toBeGreaterThan(stopBeforeTab));
    const speakSource = await waitFor(() => within(translateView()).getByRole('button', { name: 'Speak original' }));
    fireEvent.click(speakSource);
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Stop speaking' })).toBeTruthy());
    expect(calls('speech_speak').at(-1)?.[1]).toEqual({
      text: 'Hello world',
      language: 'en',
      scope: 'clipboard',
      recordId: 'first',
      tab: 'source',
    });

    // Clicking Stop speaking stops playback cleanly.
    const stopBeforeToggle = calls('speech_stop').length;
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Stop speaking' }));
    await waitFor(() => expect(calls('speech_stop').length).toBeGreaterThan(stopBeforeToggle));
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Speak original' }).getAttribute('aria-pressed')).toBe('false'));

    // Speak again, then backend finishes naturally via speech_state_changed -> resets icon.
    fireEvent.click(within(translateView()).getByRole('button', { name: 'Speak original' }));
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Stop speaking' })).toBeTruthy());
    await emit('speech_state_changed', { speaking: false, scope: null, recordId: null, tab: null });
    await waitFor(() => expect(within(translateView()).getByRole('button', { name: 'Speak original' }).getAttribute('aria-pressed')).toBe('false'));

    // Multi-language detection (mul) hides Original speak button while Primary remains speakable.
    sourceLangResponse = 'mul';
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Spoken result 1')).toBeTruthy());
    expect(await waitFor(() => within(translateView()).getByRole('button', { name: 'Speak primary translation' }))).toBeTruthy();
    fireEvent.click(translateView().querySelector('[data-tab="source"]')!);
    expect(within(translateView()).queryByRole('button', { name: /Speak/ })).toBeNull();
    await waitFor(() => expect(translateView().querySelector('[data-action="speak"]')).toBeNull());

    // Unsupported local voice language (e.g. 'la' via Google) hides speak button cleanly.
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences = { ...bridge.snapshot.translationPreferences, engine: 'google', primaryLanguage: 'la' };
    await emit('translation_preferences_changed', structuredClone(bridge.snapshot.translationPreferences));
    fireEvent.click(translateView().querySelector('[data-tab="primary"]')!);
    await waitFor(() => expect(within(translateView()).getByText('Spoken result 1')).toBeTruthy());
    expect(within(translateView()).queryByRole('button', { name: /Speak/ })).toBeNull();
    await waitFor(() => expect(translateView().querySelector('[data-action="speak"]')).toBeNull());
  });

  it('hides speech controls when capabilities.speech is false', async () => {
    bridge.snapshot.capabilities.speech = false;
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());
    expect(translateView().querySelector('[data-action="speak"]')).toBeNull();
    expect(calls('speech_supported_languages')).toHaveLength(0);
  });

  it('suppresses translate toolbar action tooltips during window drag/move until real pointer motion', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await mount('translation');
      await waitFor(() => expect(listRow('first')).toBeTruthy());
      fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
      await waitFor(() => expect(within(translateView()).getByText('Synthetic translation 1')).toBeTruthy());

      const pane = translateView();
      const toolbar = pane.querySelector<HTMLElement>('.clipboard-detail-toolbar')!;
      const backBtn = within(pane).getByRole('button', { name: 'Back' });
      const copyBtn = within(pane).getByRole('button', { name: 'Copy primary translation' });

      fireEvent.mouseOver(backBtn);
      expect(screen.getByRole('tooltip').textContent).toBe('Back');

      fireEvent.pointerDown(toolbar, { button: 0, detail: 1 });
      fireEvent.mouseDown(toolbar, { button: 0, detail: 1 });
      fireEvent(window, new Event('nami:window-moved'));
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      expect(screen.queryByRole('tooltip')).toBeNull();

      // Synthetic hover immediately after nami:window-moved on action icons must not re-open tooltips.
      fireEvent.pointerOver(backBtn, { buttons: 0 });
      fireEvent.mouseOver(backBtn, { buttons: 0 });
      fireEvent.pointerOver(copyBtn, { buttons: 0 });
      fireEvent.mouseOver(copyBtn, { buttons: 0 });
      expect(screen.queryByRole('tooltip')).toBeNull();

      // After the settle window, CSS data-window-moving stays set until real pointermove while post-settle hover recovers.
      await act(async () => { vi.advanceTimersByTime(100); });
      expect(document.documentElement.dataset.windowMoving).toBe('true');
      fireEvent.mouseOver(backBtn, { buttons: 0 });
      expect(screen.getByRole('tooltip').textContent).toBe('Back');

      // Real unpressed pointermove clears data-window-moving and tracks the hovered button.
      fireEvent.pointerMove(copyBtn, { buttons: 0, clientX: 300, clientY: 20 });
      expect(document.documentElement.dataset.windowMoving).toBeUndefined();
      expect(screen.getByRole('tooltip').textContent).toBe('Copy primary translation');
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

    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    const zhTranslateView = () => {
      const pane = screen.getByRole('region', { name: '剪贴板详情' });
      expect(pane.dataset.translateView).toBe('true');
      return pane;
    };

    // Translate oversized record 'first' -> lands in transientEntryRef (> 1 MiB).
    fireEvent.click(within(listRow('first')).getByRole('button', { name: '翻译' }));
    await waitFor(() => expect(zhTranslateView()).toBeTruthy());
    await waitFor(() => expect(zhTranslateView().querySelector('.clipboard-detail-text')?.textContent?.startsWith('AAAA')).toBe(true));

    // C12: translate pane HistoryList uses localized zh-CN scrollLabel when scrollbar renders.
    const scroller = zhTranslateView().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperties(scroller, { clientHeight: { configurable: true, value: 120 }, scrollHeight: { configurable: true, value: 800 } });
    fireEvent.scroll(scroller);
    expect(within(zhTranslateView()).getByRole('scrollbar', { name: '滚动记录列表' })).toBeTruthy();

    // Translate oversized record 'second' -> replaces transientEntryRef and forgets 'first' on backend (C7).
    fireEvent.click(within(listRow('second')).getByRole('button', { name: '翻译' }));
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
});
