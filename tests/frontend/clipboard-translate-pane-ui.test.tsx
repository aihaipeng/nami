// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { bridge, calls, emit, mount, windowState } from './harness';
import type { ClipboardDetailData } from '../../src/clipboard/ClipboardDetail';

let records: ClipboardDetailData[];
let pendingContext: { recordId: string; text: string; error: string | null } | null;

const listRow = (id: string) => document.querySelector<HTMLElement>(`.clipboard-panel [data-record-id="${id}"]`)!;
const detailPane = () => screen.getByRole('region', { name: 'Clipboard details' });
const translatePane = () => screen.getByRole('region', { name: 'Translation pane' });

beforeEach(() => {
  pendingContext = null;
  records = [
    { id: 'first', kind: 'text', title: '', text: 'Hello world', date: '2026-11-16T09:00:00Z', isFavorite: false, isPinned: false, width: null, height: null, size: null, characterCount: 11, files: [] },
    { id: 'second', kind: 'text', title: '', text: 'Good morning', date: '2026-11-16T08:00:00Z', isFavorite: false, isPinned: false, width: null, height: null, size: null, characterCount: 12, files: [] },
  ];
  bridge.snapshot.capabilities.nativeHistory = false;
  bridge.snapshot.capabilities.nativeChrome = false;
  bridge.snapshot.window.standaloneTranslationVisible = false;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardTranslationVisible = false;
  bridge.snapshot.window.clipboardTranslationRecordId = null;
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
    if (name === 'clipboard_translation_take') {
      const next = pendingContext;
      pendingContext = null;
      return next;
    }
    if (name === 'clipboard_record_process') {
      const { recordId, action } = args as { recordId: string; action: string };
      if (action === 'translate') {
        const state = bridge.snapshot.window;
        if (state.clipboardTranslationVisible && state.clipboardTranslationRecordId === recordId) {
          state.clipboardTranslationVisible = false;
          state.clipboardTranslationRecordId = null;
          state.rightExtent = state.clipboardDetailVisible ? state.clipboardDetailWidth : 0;
          deliver('window_state', structuredClone(state));
        } else {
          const record = records.find((r) => r.id === recordId)!;
          pendingContext = { recordId, text: record.text, error: null };
          state.clipboardTranslationVisible = true;
          state.clipboardTranslationRecordId = recordId;
          state.rightExtent = (state.clipboardDetailVisible ? state.clipboardDetailWidth : 0) + state.clipboardTranslationWidth;
          deliver('window_state', structuredClone(state));
          deliver('clipboard_translation_ready', null);
        }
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

describe('clipboard attached translate pane', () => {
  it('supports independent 3-pane toggling ([List | Translate], [List | Detail | Translate], collapse Detail)', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    // List-only + Translate -> [List | Translate]
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translatePane()).toBeTruthy());
    expect(screen.queryByRole('region', { name: 'Clipboard details' })).toBeNull();
    await waitFor(() => expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy());
    expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
    });

    // Expand details -> [List | Detail | Translate] with split divider
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    await waitFor(() => expect(detailPane()).toBeTruthy());
    expect(translatePane()).toBeTruthy();
    const divider = screen.getByRole('separator', { name: 'Resize details pane' });
    fireEvent.keyDown(divider, { key: 'ArrowRight' });
    expect(calls('clipboard_detail_width_set').at(-1)?.[1]).toEqual({ width: 504 });

    // Collapse details -> [List | Translate], translate pane stays open with its result
    fireEvent.click(screen.getByRole('button', { name: 'Collapse details' }));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Clipboard details' })).toBeNull());
    expect(translatePane()).toBeTruthy();
    expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy();
  });

  it('keeps Translate button pressed in list and detail, toggles off on same record, and switches on another record', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    await waitFor(() => expect(detailPane()).toBeTruthy());

    const rowTranslate = () => within(listRow('first')).getByRole('button', { name: 'Translate' });
    const detailTranslate = () => within(detailPane()).getByRole('button', { name: 'Translate' });
    expect(rowTranslate().getAttribute('aria-pressed')).toBe('false');
    await waitFor(() => expect(detailTranslate().getAttribute('aria-pressed')).toBe('false'));

    // Open translate for first record
    fireEvent.click(rowTranslate());
    await waitFor(() => expect(translatePane()).toBeTruthy());
    expect(listRow('first').dataset.translating).toBe('true');
    expect(rowTranslate().getAttribute('aria-pressed')).toBe('true');
    expect(rowTranslate().classList.contains('record-active')).toBe(true);
    expect(detailTranslate().getAttribute('aria-pressed')).toBe('true');
    expect(detailTranslate().classList.contains('record-active')).toBe(true);

    // Click second record's Translate -> switches target and pressed indicator
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]).toMatchObject({ text: 'Good morning', scope: 'clipboard' });
    expect(listRow('first').dataset.translating).toBeUndefined();
    expect(listRow('second').dataset.translating).toBe('true');
    expect(within(listRow('second')).getByRole('button', { name: 'Translate' }).getAttribute('aria-pressed')).toBe('true');

    // Clicking second record's Translate again closes translate pane
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Translation pane' })).toBeNull());
    expect(listRow('second').dataset.translating).toBeUndefined();
  });

  it('does not retranslate when hovering or navigating clipboard records while translate pane is open', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    await waitFor(() => expect(detailPane()).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));

    // Hover and arrow-navigate to second record: Detail updates, Translate stays on first
    fireEvent.mouseMove(listRow('second'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(within(detailPane()).getByText('Good morning')).toBeTruthy());
    expect(calls('translation_run')).toHaveLength(1);
    expect(bridge.snapshot.window.clipboardTranslationRecordId).toBe('first');
    expect(within(detailPane()).getByRole('button', { name: 'Translate' }).getAttribute('aria-pressed')).toBe('false');
  });

  it('shows Original/Primary/Secondary in top tabs with language in tooltip, switches languages with targeted retranslation, and keeps source read-only', async () => {
    const user = userEvent.setup();
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy());

    // Legacy language picker footer and arrow separator between tabs are removed
    expect(translatePane().querySelector('.clipboard-translate-footer')).toBeNull();
    expect(translatePane().querySelector('.clipboard-translate-tab-arrow')).toBeNull();

    // Metadata shows Characters, active tab language, then Service with its icon
    const metadata = translatePane().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    const metadataLabels = () => Array.from(metadata.children, (row) => row.firstElementChild?.textContent);
    expect(metadataLabels()).toEqual(['Characters', 'Primary', 'Service']);
    expect(within(metadata).getByText('Microsoft Edge Translate')).toBeTruthy();
    expect(metadata.querySelector<HTMLImageElement>('img.history-origin')?.getAttribute('src')).toBeTruthy();
    expect(within(metadata).getByText('Characters')).toBeTruthy();
    expect(within(metadata).getByText('23')).toBeTruthy();
    expect(within(metadata).getByText('Primary')).toBeTruthy();
    expect(within(metadata).getByText('English')).toBeTruthy();
    expect(within(metadata).queryByText('Retranslate')).toBeNull();

    // Top tabs show Original/Primary/Secondary with language in tooltip
    const tabs = within(translatePane()).getByRole('group', { name: 'Translation view' });
    const sourceTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    const primaryTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    const secondaryTab = () => tabs.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!;
    expect(sourceTab().textContent).toBe('Original');
    expect(sourceTab().dataset.tooltip).toBe('Original · Auto-Detect · English');
    expect(primaryTab().textContent).toBe('Primary');
    expect(primaryTab().dataset.tooltip).toBe('Primary · English');
    expect(primaryTab().getAttribute('aria-pressed')).toBe('true');
    expect(secondaryTab().textContent).toBe('Secondary');
    expect(secondaryTab().dataset.tooltip).toBe('Secondary · Chinese (Simplified)');

    const actionItems = Array.from(translatePane().querySelectorAll<HTMLElement>('.clipboard-detail-toolbar .history-action'));
    expect(actionItems.map((el) => el.dataset.action)).toEqual(['language', 'engine']);

    // Switch Primary language -> updates Primary tab tooltip & metadata row immediately, retranslates only Primary (reuseTargetIndex: 0)
    await user.click(within(translatePane()).getByRole('button', { name: 'Primary language: English' }));
    expect(screen.getByRole('dialog', { name: 'Primary language' })).toBeTruthy();
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(primaryTab().textContent).toBe('Primary');
    expect(primaryTab().dataset.tooltip).toBe('Primary · Japanese');
    expect(within(metadata).getByText('Primary')).toBeTruthy();
    expect(within(metadata).getByText('Japanese')).toBeTruthy();
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['ja', 'zh-CN'],
      scope: 'clipboard',
      reuseTargetIndex: 0,
    });

    // Switch to Secondary -> language row follows Secondary, then switch Secondary language (reuseTargetIndex: 1)
    await user.click(secondaryTab());
    expect(within(translatePane()).getByText('Synthetic translation 2')).toBeTruthy();
    expect(metadataLabels()).toEqual(['Characters', 'Secondary', 'Service']);
    expect(within(metadata).getByText('Chinese (Simplified)')).toBeTruthy();

    await user.click(within(translatePane()).getByRole('button', { name: 'Secondary language: Chinese (Simplified)' }));
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(secondaryTab().textContent).toBe('Secondary');
    expect(secondaryTab().dataset.tooltip).toBe('Secondary · French');
    expect(within(metadata).getByText('Secondary')).toBeTruthy();
    expect(within(metadata).getByText('French')).toBeTruthy();
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['ja', 'fr'],
      scope: 'clipboard',
      reuseTargetIndex: 1,
    });

    // Switch to Source tab -> read-only source display (no textarea/retranslate), 3rd row shows Original + Auto-Detect · English
    await user.click(sourceTab());
    expect(translatePane().querySelector('textarea')).toBeNull();
    expect(within(translatePane()).getByText('Hello world')).toBeTruthy();
    expect(within(metadata).getByText('11')).toBeTruthy();
    expect(within(metadata).getByText('Original')).toBeTruthy();
    expect(within(metadata).getByText('Auto-Detect · English')).toBeTruthy();
    expect(within(metadata).queryByText('Retranslate')).toBeNull();

    // Pressing Cmd+Return does not retranslate
    fireEvent.keyDown(translatePane(), { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('translation_run')).toHaveLength(3);

    // Change Source language to German -> keeps Source tab labeled Original, updates tooltip & metadata row (manual, no Auto-Detect prefix), and retranslates BOTH targets
    await user.click(within(translatePane()).getByRole('button', { name: 'Source language: English' }));
    await user.click(screen.getByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(4));
    expect(sourceTab().textContent).toBe('Original');
    expect(sourceTab().dataset.tooltip).toBe('Original · German');
    expect(within(metadata).getByText('Original')).toBeTruthy();
    expect(within(metadata).getByText('German')).toBeTruthy();
    expect(calls('translation_run')[3][1]).toEqual({
      text: 'Hello world',
      source: 'de',
      targets: ['ja', 'fr'],
      scope: 'clipboard',
    });

    // Disable secondary language from Secondary tab -> Secondary tab disappears and falls back to Primary
    await user.click(secondaryTab());
    await user.click(within(translatePane()).getByRole('button', { name: 'Secondary language: French' }));
    await user.click(screen.getByRole('option', { name: 'None' }));
    await waitFor(() => expect(tabs.querySelector('[data-tab="secondary"]')).toBeNull());
    expect(primaryTab().getAttribute('aria-pressed')).toBe('true');
    expect(primaryTab().textContent).toBe('Primary');
    expect(primaryTab().dataset.tooltip).toBe('Primary · Japanese');
    expect(within(metadata).getByText('Primary')).toBeTruthy();
    expect(within(metadata).getByText('Japanese')).toBeTruthy();
  });

  it('has no Copy buttons or translation copy shortcuts and leaves selection copying to the system', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Synthetic translation 1');
    act(() => pane.focus());

    const invocations = bridge.invoke.mock.calls.length;
    for (const key of ['1', '2']) {
      await act(async () => { fireEvent.keyDown(pane, { key, code: `Digit${key}`, metaKey: true }); });
    }
    expect(bridge.invoke.mock.calls).toHaveLength(invocations);

    const selection = document.getSelection()!;
    for (const [tab, text] of [['source', 'Hello world'], ['primary', 'Synthetic translation 1'], ['secondary', 'Synthetic translation 2']]) {
      fireEvent.click(pane.querySelector(`[data-tab="${tab}"]`)!);
      expect(within(pane).queryByRole('button', { name: /copy/i })).toBeNull();
      selection.selectAllChildren(within(pane).getByText(text));
      expect(selection.toString()).toBe(text);
      const nativeCopyAllowed = fireEvent.keyDown(pane, { key: 'c', code: 'KeyC', metaKey: true });
      selection.removeAllRanges();
      expect(nativeCopyAllowed).toBe(true);
    }
    expect(calls('translation_copy')).toHaveLength(0);
    expect(calls('clipboard_record_process')).toHaveLength(1);
  });

  it('closes dropdown first on Escape, then closes only attached translate pane before hiding clipboard window', async () => {
    const user = userEvent.setup();
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(translatePane()).toBeTruthy());

    // Open top toolbar language picker -> Escape closes only picker
    await user.click(within(translatePane()).getByRole('button', { name: 'Primary language: English' }));
    expect(screen.getByRole('dialog', { name: 'Primary language' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('dialog', { name: 'Primary language' }), { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
    expect(calls('clipboard_translation_close')).toHaveLength(0);
    expect(calls('window_hide')).toHaveLength(0);

    fireEvent.keyDown(translatePane(), { key: 'Escape', shiftKey: true });
    fireEvent.keyDown(translatePane(), { key: 'Escape', repeat: true });
    expect(calls('clipboard_translation_close')).toHaveLength(0);
    // Next Escape closes only attached translate pane
    fireEvent.keyDown(translatePane(), { key: 'Escape' });
    await waitFor(() => expect(calls('clipboard_translation_close')).toHaveLength(1));
    expect(calls('window_hide')).toHaveLength(0);
    expect(screen.queryByRole('region', { name: 'Translation pane' })).toBeNull();

    // Escape again hides clipboard window
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' });
  });

  it('blocks Command-W without dismissing an open service menu or its translation pane', async () => {
    const user = userEvent.setup();
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const trigger = within(await screen.findByRole('region', { name: 'Translation pane' })).getByRole('button', { name: /translation service/i });
    await user.click(trigger);
    const menu = screen.getByRole('dialog', { name: 'Translation Service' });
    const focused = document.activeElement ?? menu;
    expect(fireEvent.keyDown(focused, { key: 'w', code: 'KeyW', metaKey: true })).toBe(false);
    expect(screen.getByRole('dialog', { name: 'Translation Service' })).toBe(menu);
    expect(document.activeElement).toBe(focused);
    expect(translatePane()).toBeTruthy();
    expect(calls('clipboard_translation_close')).toHaveLength(0);
    expect(calls('window_hide')).toHaveLength(0);
  });

  it('uses the preview key from the attached translation without moving focus or starting another translation', async () => {
    bridge.snapshot.clipboardControls.shortcuts.preview = { enabled: true, binding: { code: 'KeyY', modifiers: ['meta'] } };
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Synthetic translation 1');
    const tab = pane.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    act(() => tab.focus());
    const preview = () => fireEvent.keyDown(tab, { key: 'y', code: 'KeyY', metaKey: true });
    preview();
    await waitFor(() => expect(within(detailPane()).getByText('Hello world')).toBeTruthy());
    preview();
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Clipboard details' })).toBeNull());
    expect(document.activeElement).toBe(tab);
    expect(calls('translation_run')).toHaveLength(1);
  });

  it('returns to the list when a focused right-hand panel closes', async () => {
    bridge.snapshot.clipboardControls.shortcuts.preview = { enabled: true, binding: { code: 'KeyY', modifiers: ['meta'] } };
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    const detail = await screen.findByRole('region', { name: 'Clipboard details' });
    const note = await within(detail).findByRole('button', { name: 'Note' });
    await waitFor(() => expect((note as HTMLButtonElement).disabled).toBe(false));
    act(() => note.focus());
    fireEvent.keyDown(note, { key: 'y', code: 'KeyY', metaKey: true });
    const row = listRow('first').querySelector('.history-row-select');
    await waitFor(() => expect(document.activeElement).toBe(row));
    expect(screen.queryByRole('region', { name: 'Clipboard details' })).toBeNull();

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    const tab = pane.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    act(() => tab.focus());
    fireEvent.keyDown(tab, { key: 'Escape' });
    await waitFor(() => expect(document.activeElement).toBe(row));
    expect(screen.queryByRole('region', { name: 'Translation pane' })).toBeNull();
    fireEvent.keyDown(row!, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(listRow('second').querySelector('.history-row-select'));
  });

  it('opens engine dropdown to temporarily switch translation service and retranslate both targets, and displays Edge when Google falls back', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy());

    const metadata = () => translatePane().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    expect(within(metadata()).getByText('Google Translate')).toBeTruthy();

    // Engine switch opens the dropdown with official service options and icons
    await user.click(within(translatePane()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    const engineDialog = screen.getByRole('dialog', { name: 'Translation Service' });
    expect(within(engineDialog).getByRole('option', { name: 'Microsoft Edge Translate' }).querySelector('img.language-option-icon')).toBeTruthy();
    expect(within(engineDialog).getByRole('option', { name: 'Google Translate' }).querySelector('img.language-option-icon')).toBeTruthy();

    // Selecting Microsoft Edge Translate temporarily switches and retranslates both targets without changing global default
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
    await user.click(within(translatePane()).getByRole('button', { name: 'Translation Service: Microsoft Edge Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Edge Translate' }));
    expect(calls('translation_run')).toHaveLength(2);

    // Selecting Google Translate switches back and retranslates both targets
    await user.click(within(translatePane()).getByRole('button', { name: 'Translation Service: Microsoft Edge Translate' }));
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(within(metadata()).getByText('Google Translate')).toBeTruthy();
    expect(calls('translation_run')[2][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
    });

    // Switch back to Edge temporarily, then translate another record -> resets to default Google Translate
    await user.click(within(translatePane()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Edge Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(4));
    expect(within(metadata()).getByText('Microsoft Edge Translate')).toBeTruthy();

    // Simulate backend Google -> Edge silent fallback on second record
    const prevImpl = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const result = await prevImpl(name, args) as { translation: Record<string, unknown>; [key: string]: unknown };
        return { ...result, translations: ['Edge fallback 1', 'Edge fallback 2'], translation: { ...result.translation, engine: 'edge' } };
      }
      return prevImpl(name, args);
    });
    fireEvent.click(within(listRow('second')).getByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(within(translatePane()).getByText('Edge fallback 1')).toBeTruthy());
    expect(calls('translation_run')[4][1]).toEqual({
      text: 'Good morning',
      source: 'auto',
      targets: ['en', 'zh-CN'],
      scope: 'clipboard',
    });
    expect(within(translatePane()).queryByRole('alert')).toBeNull();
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
    await waitFor(() => expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy());
    await user.click(within(translatePane()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    const appleOptionIcon = screen.getByRole('option', { name: 'Apple Translate' }).querySelector('.language-option-icon');
    expect(appleOptionIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleOptionIcon?.getAttribute('style')).toContain('url(');
    await user.click(screen.getByRole('option', { name: 'Apple Translate' }));
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Hello world', source: 'auto', targets: ['en'], scope: 'clipboard', retryEngine: 'apple',
    }));
    const appleMetadata = translatePane().querySelector<HTMLElement>('.clipboard-detail-metadata')!;
    await waitFor(() => expect(within(appleMetadata).getByText('Apple Translate')).toBeTruthy());
    const appleServiceIcon = appleMetadata.querySelector('.history-origin');
    expect(appleServiceIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleServiceIcon?.getAttribute('style')).toContain('url(');
    const appleSecondaryTab = within(translatePane()).getByRole('button', { name: 'Secondary' });
    expect(appleSecondaryTab.dataset.tooltip).toBe('Secondary · Esperanto (unavailable)');
    await user.click(appleSecondaryTab);
    expect(within(translatePane()).getByText(/not supported/)).toBeTruthy();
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
    await waitFor(() => expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy());

    // Switching temporarily to Edge falls back unsupported manual source to auto and still translates supported primary (zh-CN)
    await user.click(within(translatePane()).getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Edge Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]).toEqual({
      text: 'Hello world',
      source: 'auto',
      targets: ['zh-CN'],
      scope: 'clipboard',
      retryEngine: 'edge',
    });
    expect(within(translatePane()).getByText('Synthetic translation 1')).toBeTruthy();
    expect(within(translatePane()).queryByText(/not supported/)).toBeNull();

    // Unsupported secondary tab shows languageNotSupported; switching it to an Edge-only language works locally without persisting invalid global preference
    const edgeSecondaryTab = within(translatePane()).getByRole('button', { name: 'Secondary' });
    expect(edgeSecondaryTab.dataset.tooltip).toBe('Secondary · Esperanto (unavailable)');
    await user.click(edgeSecondaryTab);
    expect(within(translatePane()).getByText(/not supported/)).toBeTruthy();
    await user.click(within(translatePane()).getByRole('button', { name: /Secondary language:/ }));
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

    // Changing global default engine from Settings while pane is open automatically retranslates instead of blanking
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
    await waitFor(() => expect(translatePane()).toBeTruthy());
    const sourceTab = translatePane().querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    expect(sourceTab.textContent).toBe('Original');
    expect(sourceTab.dataset.tooltip).toBe('Original · Auto-Detect');
    const before = calls('translation_cancel').length;
    await windowState({ clipboardTranslationVisible: false, clipboardTranslationRecordId: null, recordsSession: 1 });
    expect(calls('translation_cancel').length).toBeGreaterThan(before);
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'clipboard' });
  });

  it('shows hover tooltip bubbles on translate pane tabs and toolbar icon buttons and hides them while dropdowns open', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Synthetic translation 1');

    const buttons = Array.from(pane.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
    expect(buttons.length).toBeGreaterThanOrEqual(4);
    for (const button of buttons) {
      expect(button.dataset.tooltip?.trim()).toBeTruthy();
      expect(button.dataset.tooltip).not.toContain('\n');
      expect(button.getAttribute('title')).toBeNull();
    }
    const sourceTab = pane.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    const primaryTab = pane.querySelector<HTMLButtonElement>('[data-tab="primary"]')!;
    const secondaryTab = pane.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!;
    expect(sourceTab.textContent).toBe('Original');
    expect(primaryTab.textContent).toBe('Primary');
    expect(secondaryTab.textContent).toBe('Secondary');
    fireEvent.mouseOver(sourceTab);
    expect(screen.getByRole('tooltip').textContent).toBe('Original · Auto-Detect · English');
    fireEvent.mouseOver(primaryTab);
    expect(screen.getByRole('tooltip').textContent).toBe('Primary · English');
    fireEvent.mouseOver(secondaryTab);
    expect(screen.getByRole('tooltip').textContent).toBe('Secondary · Chinese (Simplified)');

    const primaryLangButton = within(pane).getByRole('button', { name: /Primary language:/ });
    expect(primaryLangButton.dataset.tooltip).toBe('Switch primary language');
    fireEvent.mouseOver(primaryLangButton);
    expect(screen.getByRole('tooltip').textContent).toBe('Switch primary language');

    fireEvent.click(sourceTab);
    const sourceLangButton = within(pane).getByRole('button', { name: /Source language:/ });
    expect(sourceLangButton.dataset.tooltip).toBe('Switch source language');
    fireEvent.mouseOver(sourceLangButton);
    expect(screen.getByRole('tooltip').textContent).toBe('Switch source language');

    fireEvent.click(secondaryTab);
    const secondaryLangButton = within(pane).getByRole('button', { name: /Secondary language:/ });
    expect(secondaryLangButton.dataset.tooltip).toBe('Switch secondary language');
    fireEvent.mouseOver(secondaryLangButton);
    expect(screen.getByRole('tooltip').textContent).toBe('Switch secondary language');

    await emit('locale_changed', 'zh-CN');
    expect(sourceTab.textContent).toBe('原文');
    expect(sourceTab.dataset.tooltip).toBe('原文 · 自动检测 · English');
    expect(primaryTab.textContent).toBe('首选译文');
    expect(primaryTab.dataset.tooltip).toBe('首选译文 · English');
    expect(secondaryTab.textContent).toBe('次选译文');
    expect(secondaryTab.dataset.tooltip).toBe('次选译文 · Chinese (Simplified)');
    expect(within(pane).getByRole('button', { name: /次选语言:/ }).dataset.tooltip).toBe('切换次选语言');
    fireEvent.click(primaryTab);
    expect(within(pane).getByRole('button', { name: /首选语言:/ }).dataset.tooltip).toBe('切换首选语言');
    fireEvent.click(sourceTab);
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
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await act(async () => {});
    expect(within(pane).queryByText('Your translation will appear here')).toBeNull();
    expect(pane.querySelector('.clipboard-translate-empty')).toBeNull();
  });

  it('routes clipboard navigation and window shortcuts after clicking inside attached translate pane without triggering quick-paste ⌘1/⌘2', async () => {
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Synthetic translation 1');
    act(() => pane.focus());

    // ⌘1 / ⌘2 remain no-ops inside attached translate pane.
    const usesBefore = calls('clipboard_record_use').length;
    expect(fireEvent.keyDown(pane, { key: '1', code: 'Digit1', metaKey: true })).toBe(true);
    expect(fireEvent.keyDown(pane, { key: '2', code: 'Digit2', metaKey: true })).toBe(true);
    expect(calls('clipboard_record_use')).toHaveLength(usesBefore);

    // ⌘P toggles clipboard pin from inside translate pane.
    const pinsBefore = calls('window_pin').length;
    expect(fireEvent.keyDown(pane, { key: 'p', code: 'KeyP', metaKey: true })).toBe(false);
    await waitFor(() => expect(calls('window_pin').length).toBe(pinsBefore + 1));
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'clipboard', pinned: true });

    // ⌘F focuses the clipboard search input.
    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'f', code: 'KeyF', metaKey: true })).toBe(false);
    expect(document.activeElement).toBe(screen.getByRole('searchbox'));

    // ⌘K opens the shortcuts popover.
    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'k', code: 'KeyK', metaKey: true })).toBe(false);
    expect(await screen.findByRole('dialog', { name: 'HotKey' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull());

    // ArrowDown returns focus to the clipboard list and advances selection.
    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(false);
    await waitFor(() => expect(document.activeElement).toBe(listRow('second').querySelector('.history-row-select')));

    // ArrowRight switches category from inside translate pane.
    act(() => pane.focus());
    expect(fireEvent.keyDown(pane, { key: 'ArrowRight', code: 'ArrowRight' })).toBe(false);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Favorite clipboard records' }).getAttribute('aria-pressed')).toBe('true'));
  });

  it('closes on Escape when focus stays on document.body after clicking tabs and offers current-engine Retry on total failure', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let failNext = true;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run' && failNext) {
        failNext = false;
        throw 'Network timeout';
      }
      return baseInvoke(name, args);
    });
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Network timeout');

    // Total failure renders a current-engine Retry button that succeeds on retry.
    const retryBtn = within(pane).getByRole('button', { name: 'Retry' });
    fireEvent.click(retryBtn);
    await within(pane).findByText('Synthetic translation 1');

    // Clicking a tab with mousedown preventDefault moves focus cleanly to the pane; Escape still closes the pane.
    const sourceTab = pane.querySelector<HTMLButtonElement>('[data-tab="source"]')!;
    fireEvent.mouseDown(sourceTab);
    expect(document.activeElement).toBe(pane);
    fireEvent.click(sourceTab);
    (document.activeElement as HTMLElement | null)?.blur();
    expect(document.activeElement).toBe(document.body);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Translation pane' })).toBeNull());
  });

  it('syncs Service metadata on Retry with another engine and bounds ClipboardPaneDivider cleanly without deadzone', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let failCount = 2;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_run' && failCount > 0) {
        failCount -= 1;
        throw 'Engine timeout';
      }
      return baseInvoke(name, args);
    });
    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences.engine = 'edge';
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Engine timeout');
    expect(pane.querySelector('.clipboard-detail-metadata')?.textContent).toContain('Microsoft Edge Translate');

    // Clicking "Retry with Google" updates Service metadata to Google Translate even when that retry also fails.
    fireEvent.click(within(pane).getByRole('button', { name: 'Retry with Google' }));
    await waitFor(() => expect(pane.querySelector('.clipboard-detail-metadata')?.textContent).toContain('Google Translate'));

    // ClipboardPaneDivider matches backend [360, detail + translate - 360] bounds and goes inert during recordsEditorOpen.
    const divider = screen.getByRole('separator', { name: 'Resize details pane' });
    expect(divider.getAttribute('aria-valuemin')).toBe('360');
    const maxVal = Number(divider.getAttribute('aria-valuemax'));
    expect(maxVal).toBe(Math.max(360, bridge.snapshot.window.clipboardDetailWidth + bridge.snapshot.window.clipboardTranslationWidth - 360));
    fireEvent.keyDown(divider, { key: 'Home' });
    expect(calls('clipboard_detail_width_set').at(-1)?.[1]).toEqual({ width: 360 });
    fireEvent.keyDown(divider, { key: 'End' });
    expect(calls('clipboard_detail_width_set').at(-1)?.[1]).toEqual({ width: maxVal });
    await emit('window_state', { ...bridge.snapshot.window, recordsEditorOpen: true });
    expect(divider.getAttribute('tabindex')).toBe('-1');
  });

  it('retranslates all targets supported by the new engine when switching away from a restricted failed engine, and keeps divider drag anchor immune to stale window_state', async () => {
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
    bridge.snapshot.translationPreferences.secondaryLanguage = 'sv'; // Unsupported by Apple, supported by Edge
    await mount('translation');
    await waitFor(() => expect(listRow('first')).toBeTruthy());

    fireEvent.click(screen.getByRole('button', { name: 'Expand details' }));
    fireEvent.click(within(listRow('first')).getByRole('button', { name: 'Translate' }));
    const pane = await screen.findByRole('region', { name: 'Translation pane' });
    await within(pane).findByText('Apple language pack missing');

    // Retry with Edge must request BOTH 'en' and 'sv' instead of reusing Apple's trimmed ['en'] mapping.
    fireEvent.click(within(pane).getByRole('button', { name: 'Retry with Edge' }));
    await waitFor(() => expect(within(pane).getByText('Edge:en')).toBeTruthy());
    fireEvent.click(pane.querySelector<HTMLButtonElement>('[data-tab="secondary"]')!);
    expect(await within(pane).findByText('Edge:sv')).toBeTruthy();

    // Dragging ClipboardPaneDivider uses pointer-down anchor so stale window_state mid-drag never loses delta.
    const divider = screen.getByRole('separator', { name: 'Resize details pane' });
    const startW = bridge.snapshot.window.clipboardDetailWidth;
    Object.defineProperty(divider, 'setPointerCapture', { configurable: true, value: () => {} });
    Object.defineProperty(divider, 'releasePointerCapture', { configurable: true, value: () => {} });
    fireEvent.pointerDown(divider, { button: 0, pointerId: 1, screenX: 400 });
    fireEvent.pointerMove(divider, { pointerId: 1, screenX: 440 });
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailWidth: startW });
    fireEvent.pointerUp(divider, { pointerId: 1, screenX: 480 });
    expect(calls('clipboard_detail_width_set').at(-1)?.[1]).toEqual({ width: Math.min(Number(divider.getAttribute('aria-valuemax')), startW + 80) });
  });
});
