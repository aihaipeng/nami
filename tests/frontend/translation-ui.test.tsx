// @vitest-environment jsdom
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
// @ts-expect-error Vitest runs in Node; the app's TypeScript configuration includes browser types only.
import { readFileSync } from 'node:fs';

const source = () => screen.getByRole('textbox', { name: 'Source text' }) as HTMLTextAreaElement;
const resultRow = (item: 'primary' | 'secondary' | 'source') => document.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${item}"]`)!;
const detailPanel = () => document.querySelector<HTMLElement>('.translation-detail')!;
const detailToolbar = () => document.querySelector<HTMLElement>('.translation-detail-toolbar')!;
const detailFooter = () => document.querySelector<HTMLElement>('.translation-detail-footer')!;
const footerBar = () => document.querySelector<HTMLElement>('.translation-footer')!;
const detailLangButton = () => detailToolbar().querySelector<HTMLButtonElement>('[data-action="language"] button.translation-detail-select')!;
const engineButton = () => detailToolbar().querySelector<HTMLButtonElement>('[data-action="engine"] button.translation-detail-select')!;
const toolbarCopyButton = () => detailToolbar().querySelector<HTMLButtonElement>('[data-action="copy"]')!;
const toolbarPasteButton = () => detailToolbar().querySelector<HTMLButtonElement>('[data-action="paste"]')!;
const shortcutsButton = () => document.querySelector<HTMLButtonElement>('.translation-panel .history-shortcuts')!;
const summaryPills = (side: 'source' | 'primary' | 'secondary') => document.querySelector<HTMLElement>(`.translation-language-summary-row[data-side="${side}"] .translation-language-summary-pills`)!;

async function triggerAutoTranslate(text: string) {
  fireEvent.change(source(), { target: { value: text } });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(460);
  });
}

describe('standalone translation master-detail layout and keyboard workflow', () => {
  it('opens with pure React header and Raycast-style empty state, then reveals 3-row master-detail after translation and resets on clear', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      expect(calls('translation_chrome_update')).toHaveLength(0);
      expect(document.querySelector('.history-trigger')).toBeNull();
      expect(document.querySelector('.source-bar-controls > .language-picker')).toBeNull();
      const pinBtn = screen.getByRole('button', { name: 'Pin window' });
      expect(pinBtn.getAttribute('aria-pressed')).toBe('false');
      fireEvent.click(pinBtn);
      expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'translation', pinned: true });
      await windowState({ translationPinned: true });
      expect(screen.getByRole('button', { name: 'Unpin window' }).getAttribute('aria-pressed')).toBe('true');

      // Blank open shows the clean header (input + Pin), centered empty canvas, and shortcuts-only footer.
      const empty = document.querySelector<HTMLElement>('.translation-empty');
      expect(empty).toBeTruthy();
      expect(empty?.dataset.state).toBe('empty');
      expect(empty?.getAttribute('data-tauri-drag-region')).toBe('true');
      expect(empty?.querySelector('.translation-empty-art')).toBeTruthy();
      expect(empty?.querySelector('.translation-empty-label')?.textContent).toBe('Type to translate');
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(document.querySelectorAll('.translation-result-row')).toHaveLength(0);
      expect(document.querySelector('.translation-detail')).toBeNull();
      expect(footerBar()).toBeTruthy();
      expect(shortcutsButton()).toBeTruthy();
      expect(footerBar().querySelector('[data-action="engine"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="language"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="copy"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="paste"]')).toBeNull();

      // Before debounce finishes, empty state stays idle rather than falsely reporting Translating…
      fireEvent.change(source(), { target: { value: 'Hello' } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('empty');
      expect(document.querySelector('.translation-empty-art')).toBeTruthy();
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Type to translate');
      expect(document.querySelector('.translation-body')).toBeNull();

      // Completing auto-translate reveals the master-detail layout with fixed role tags, language summary, detail top toolbar, and merged bottom row.
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(document.querySelector('.translation-empty')).toBeNull();
      expect(document.querySelector('.translation-footer')).toBeNull();
      expect(detailToolbar()).toBeTruthy();
      expect(detailFooter()).toBeTruthy();
      expect(detailPanel().querySelector('.clipboard-detail-metadata')).toBeNull();
      const rows = Array.from(document.querySelectorAll<HTMLButtonElement>('.translation-result-row'));
      expect(rows.map((row) => row.dataset.item)).toEqual(['primary', 'secondary', 'source']);
      expect(rows[0].dataset.selected).toBe('true');
      expect(rows.map((row) => row.querySelector('.translation-result-lang')?.textContent)).toEqual(['Primary', 'Secondary', 'Source']);

      // Bottom-left read-only language summary renders Source, Primary, Secondary pills without buttons.
      const summary = document.querySelector<HTMLElement>('.translation-language-summary')!;
      expect(summary).toBeTruthy();
      expect(summary.querySelectorAll('button')).toHaveLength(0);
      expect(Array.from(summary.querySelectorAll('.translation-language-summary-label')).map((el) => el.textContent)).toEqual(['Source', 'Primary language', 'Secondary language']);
      expect(summaryPills('source').textContent).toBe('Auto-Detect');
      expect(summaryPills('primary').textContent).toBe('English');
      expect(summaryPills('secondary').textContent).toBe('Chinese (Simplified)');

      // Right detail top toolbar has Service + Language on left (single downward chevron) and Copy + Paste on right.
      expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Microsoft Translate');
      expect(engineButton().querySelector('.translation-detail-select-chevron')).toBeTruthy();
      expect(detailLangButton().querySelector('.translation-detail-select-icon')).toBeTruthy();
      expect(detailLangButton().querySelector('.translation-detail-select-text')?.textContent).toBe('English');
      expect(detailLangButton().querySelector('.translation-detail-select-chevron')).toBeTruthy();
      expect(toolbarCopyButton().disabled).toBe(false);
      expect(toolbarPasteButton().disabled).toBe(false);

      // Merged right bottom row displays Unicode character count on left and keyboard shortcuts button on right.
      expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('23 characters');
      expect(shortcutsButton().querySelector('[data-symbol="keyboard"]')).toBeTruthy();

      // Viewing Source keeps the fixed translation service, switches language dropdown to Source, and updates character count to source text.
      fireEvent.click(resultRow('source'));
      expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Microsoft Translate');
      expect(detailLangButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Auto-Detect');
      expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('5 characters');
      fireEvent.click(resultRow('primary'));

      // Editing non-empty text keeps the two-column layout with Source live; debounce suppresses immediate spinner flash until request starts.
      const prevRunInvoke = bridge.invoke.getMockImplementation()!;
      const pendingInFlight: Array<() => void> = [];
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'translation_run') {
          return new Promise((resolve) => {
            pendingInFlight.push(() => { void Promise.resolve(prevRunInvoke(name, args)).then(resolve); });
          });
        }
        return prevRunInvoke(name, args);
      });
      fireEvent.change(source(), { target: { value: 'Hello world' } });
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(resultRow('primary').dataset.pending).toBeUndefined();
      expect(document.querySelector('.translation-detail-skeleton')).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(450); });
      expect(resultRow('primary').dataset.pending).toBe('true');
      expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Translating…');
      expect(resultRow('source').querySelector('.translation-result-preview')?.textContent).toBe('Hello world');
      expect(document.querySelector<HTMLElement>('.translation-detail-skeleton')?.dataset.state).toBe('loading');
      expect(document.querySelectorAll('.translation-detail-skeleton > span')).toHaveLength(3);
      expect(toolbarCopyButton().disabled).toBe(true);
      expect(toolbarPasteButton().disabled).toBe(true);
      expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('');
      await act(async () => {
        for (const finish of pendingInFlight) finish();
      });
      bridge.invoke.mockImplementation(prevRunInvoke);

      // Clearing the input back to empty returns cleanly to icon + Type to translate with shortcuts-only footer intact.
      fireEvent.change(source(), { target: { value: '' } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('empty');
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Type to translate');
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(footerBar()).toBeTruthy();
      expect(shortcutsButton()).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('auto-translates after 450ms pause, ignores Enter while typing, and respects IME composition', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      fireEvent.change(source(), { target: { value: 'Hello' } });
      // During debounce window, Enter does not trigger translation, copy, or paste.
      expect(fireEvent.keyDown(source(), { key: 'Enter' })).toBe(false);
      expect(calls('translation_run')).toHaveLength(0);
      expect(calls('translation_copy')).toHaveLength(0);
      expect(calls('clipboard_text_paste')).toHaveLength(0);

      await act(async () => { await vi.advanceTimersByTimeAsync(440); });
      expect(calls('translation_run')).toHaveLength(0);
      await act(async () => { await vi.advanceTimersByTimeAsync(20); });
      expect(calls('translation_run')).toHaveLength(1);
      expect(calls('translation_run')[0][1]).toEqual({ text: 'Hello', source: 'auto', targets: ['en', 'zh-CN'], scope: 'standalone' });

      // IME composition holds auto-translate until compositionEnd + debounce.
      fireEvent.compositionStart(source());
      fireEvent.change(source(), { target: { value: '你好' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(600); });
      expect(calls('translation_run')).toHaveLength(1);
      fireEvent.compositionEnd(source());
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(calls('translation_run')).toHaveLength(2);
      expect(calls('translation_run')[1][1]?.text).toBe('你好');
    } finally {
      vi.useRealTimers();
    }
  });

  it('navigates primary/secondary/original with Up/Down while locking focus to result rows, copies with Cmd+C (unless text is selected), and pastes with Enter or double-click', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Hello world');
      expect(resultRow('primary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1');
      // Manual typing does not steal focus away from the source input when results first appear.
      expect(document.activeElement).toBe(source());

      // ArrowDown cycles primary -> secondary -> source -> primary and moves focus onto the selected result row.
      fireEvent.keyDown(source(), { key: 'ArrowDown' });
      expect(resultRow('secondary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Secondary language' }).textContent).toBe('Synthetic translation 2');
      expect(document.activeElement).toBe(resultRow('secondary'));

      // Plain Enter pastes the active secondary item via clipboard_text_paste without triggering translation_copy or copyHud.
      await act(async () => {
        fireEvent.keyDown(resultRow('secondary'), { key: 'Enter' });
      });
      expect(calls('clipboard_text_paste')).toHaveLength(1);
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });
      expect(calls('translation_copy')).toHaveLength(0);
      expect(calls('window_hide')).toHaveLength(0);

      // Cmd+Enter is retired and no longer triggers paste.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => {
        fireEvent.keyDown(resultRow('secondary'), { key: 'Enter', metaKey: true });
      });
      expect(calls('clipboard_text_paste')).toHaveLength(1);

      // Cmd+C without text selection copies the selected secondary item, shows the top feedback toast, and keeps the window open.
      await act(async () => {
        fireEvent.keyDown(resultRow('secondary'), { key: 'c', code: 'KeyC', metaKey: true });
      });
      expect(calls('translation_copy')).toHaveLength(1);
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });
      expect(calls('window_hide')).toHaveLength(0);
      expect(toolbarCopyButton().classList.contains('record-copied')).toBe(true);
      expect(document.querySelector('.clipboard-feedback-toast')).toBeNull();
      expect(document.activeElement).toBe(resultRow('secondary'));

      // Bottom bar contains only character count and shortcuts (Copy/Paste live in detail top toolbar); double-clicking a result row pastes it.
      expect(detailFooter().querySelector('[data-action="copy"]')).toBeNull();
      expect(detailFooter().querySelector('[data-action="paste"]')).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => {
        fireEvent.click(resultRow('secondary'));
        fireEvent.doubleClick(resultRow('secondary'));
      });
      expect(calls('clipboard_text_paste')).toHaveLength(2);
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });
      expect(calls('window_hide')).toHaveLength(0);

      // Cmd+C WITH an active selection in the input yields to standard partial copy.
      const copyCount = calls('translation_copy').length;
      source().focus();
      source().setSelectionRange(0, 5);
      const allowed = fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
      expect(allowed).toBe(true);
      expect(calls('translation_copy')).toHaveLength(copyCount);
      source().setSelectionRange(0, 0);

      // Moving to Original (source): Cmd+C copies Original without hiding; Enter pastes Original.
      fireEvent.keyDown(source(), { key: 'ArrowDown' });
      expect(resultRow('source').dataset.selected).toBe('true');
      expect(document.activeElement).toBe(resultRow('source'));
      expect(screen.getByRole('region', { name: 'Source text' }).textContent).toBe('Hello world');
      await act(async () => {
        fireEvent.keyDown(resultRow('source'), { key: 'c', code: 'KeyC', metaKey: true });
      });
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'source', sourceText: 'Hello world' });
      expect(calls('window_hide')).toHaveLength(0);
      await act(async () => {
        fireEvent.keyDown(resultRow('source'), { key: 'Enter' });
      });
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Hello world' });

      // Plain Enter on a focused toolbar button (e.g., Pin) is not hijacked by standalone paste.
      const pasteBeforeButtonEnter = calls('clipboard_text_paste').length;
      const pinBtn = screen.getByRole('button', { name: 'Pin window' });
      pinBtn.focus();
      expect(fireEvent.keyDown(pinBtn, { key: 'Enter' })).toBe(true);
      expect(calls('clipboard_text_paste')).toHaveLength(pasteBeforeButtonEnter);
      source().focus();

      // ArrowUp moves back to secondary.
      fireEvent.keyDown(source(), { key: 'ArrowUp' });
      expect(resultRow('secondary').dataset.selected).toBe('true');

      // Double-clicking an unselected row (primary while secondary is selected) in a single act pastes primary, not stale secondary.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      const pastesBeforeUnselected = calls('clipboard_text_paste').length;
      await act(async () => {
        fireEvent.click(resultRow('primary'));
        fireEvent.doubleClick(resultRow('primary'));
      });
      expect(calls('clipboard_text_paste')).toHaveLength(pastesBeforeUnselected + 1);
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 1' });

      // Double-clicking a result row right after closing a dropdown or shortcuts popover (< 600ms) is suppressed; >= 600ms succeeds.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => { fireEvent.click(detailLangButton()); });
      const langDialog = screen.getByRole('dialog', { name: 'Primary language' });
      await act(async () => { fireEvent.keyDown(langDialog, { key: 'Escape' }); });
      expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
      const pastesAfterDropdown = calls('clipboard_text_paste').length;
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('clipboard_text_paste')).toHaveLength(pastesAfterDropdown);
      await act(async () => { await vi.advanceTimersByTimeAsync(700); });
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('clipboard_text_paste')).toHaveLength(pastesAfterDropdown + 1);

      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => { fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true }); });
      const hotkeyDialog = screen.getByRole('dialog', { name: 'Shortcuts' });
      await act(async () => { fireEvent.keyDown(hotkeyDialog, { key: 'Escape' }); });
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      const pastesAfterShortcuts = calls('clipboard_text_paste').length;
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('clipboard_text_paste')).toHaveLength(pastesAfterShortcuts);
      await act(async () => { await vi.advanceTimersByTimeAsync(700); });
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('clipboard_text_paste')).toHaveLength(pastesAfterShortcuts + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('auto-focuses Secondary when Auto-Detect matches primary language, and keeps fixed result tab order', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    let nextSelection: { text: string; error: string | null; presentationId: number; screenshot: { id: string; width: number; height: number; capturedAtMs: number; ocrStatus: 'pending' } | null } | null = null;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'selection_take' && nextSelection) {
        const value = nextSelection;
        nextSelection = null;
        return value;
      }
      const res = await original(name, args);
      if (name === 'translation_run' && res && typeof res === 'object') {
        return { ...res, sourceLanguage: 'en' };
      }
      return res;
    });
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('English text');
      // Auto-detected source matches Primary ('en'), so Secondary is auto-selected.
      expect(resultRow('secondary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Secondary language' }).textContent).toBe('Synthetic translation 2');
    } finally {
      vi.useRealTimers();
    }

    // Legacy custom resultOrder broadcasts are ignored; order stays fixed [primary, secondary, source].
    await act(async () => {
      emit('translation_preferences_changed', {
        ...bridge.snapshot.translationPreferences,
        resultOrder: ['image', 'source', 'secondary', 'primary'],
      });
    });
    nextSelection = { text: 'Hello fixed order', error: null, presentationId: 901, screenshot: null };
    await act(async () => { emit('selection_ready', undefined); });
    await waitFor(() => expect(resultRow('secondary').dataset.selected).toBe('true'));
    expect(Array.from(document.querySelectorAll<HTMLElement>('.translation-result-row'), (el) => el.dataset.item)).toEqual([
      'primary', 'secondary', 'source',
    ]);

    // Screenshot mode keeps fixed order [primary, secondary, source, image] and focuses Primary.
    nextSelection = {
      text: '',
      error: null,
      presentationId: 902,
      screenshot: { id: 'shot-first', width: 640, height: 480, capturedAtMs: new Date(2026, 11, 8, 9, 10, 0).getTime(), ocrStatus: 'pending' },
    };
    await act(async () => { emit('selection_ready', undefined); });
    await act(async () => { emit('translation_screenshot_ocr_ready', { id: 'shot-first', status: 'ready', text: 'Screenshot text' }); });
    await waitFor(() => expect(resultRow('secondary').dataset.selected).toBe('true'));
    expect(Array.from(document.querySelectorAll<HTMLElement>('.translation-result-row'), (el) => el.dataset.item)).toEqual([
      'primary', 'secondary', 'source', 'image',
    ]);
  });

  it('supports session-only engine switching and shared keyboard shortcuts popover', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Translate this');
      await act(async () => { await Promise.resolve(); });

      // Clicking the clipboard-style keyboard button opens the shared ShortcutsPopover.
      fireEvent.click(shortcutsButton());
      const shortcutsDialog = screen.getByRole('dialog', { name: 'Shortcuts' });
      const shortcutRows = Array.from(shortcutsDialog.querySelectorAll<HTMLElement>('.history-shortcuts-row')).map((row) => ({
        label: row.querySelector('.history-shortcut-label')?.textContent,
        keys: Array.from(row.querySelectorAll('kbd')).map((el) => el.textContent),
      }));
      expect(Array.from(shortcutsDialog.querySelectorAll('.history-shortcuts-group'), (node) => node.getAttribute('aria-label'))).toEqual(['Quick Translate', 'Window & Global']);
      expect(shortcutsDialog.querySelectorAll('.history-shortcut-sep')).toHaveLength(0);
      expect(shortcutRows).toContainEqual({ label: 'Switch Record', keys: ['↑', '↓'] });
      expect(shortcutRows).toContainEqual({ label: 'Paste', keys: ['↵'] });
      expect(shortcutRows).toContainEqual({ label: 'Copy', keys: ['⌘', 'C'] });
      expect(shortcutRows).toContainEqual({ label: 'Hide Window', keys: ['Esc'] });
      expect(shortcutRows).toContainEqual({ label: 'Switch Translation Service', keys: ['⇧', 'Tab'] });
      expect(shortcutRows).toContainEqual({ label: 'Switch Language', keys: ['Tab'] });
      expect(shortcutsDialog.textContent).toContain('Pin / Unpin Window');
      fireEvent.keyDown(shortcutsDialog, { key: 'Escape' });
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      expect(document.activeElement).toBe(resultRow('primary'));

      // Switching engine on Primary only re-translates Primary (manualLocked, allowFallback: false), keeping Secondary & Source live.
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      let resolveSwitch!: (value: unknown) => void;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run'
        ? new Promise((resolve) => { resolveSwitch = resolve; }) : baseInvoke(name, args));
      fireEvent.click(engineButton());
      fireEvent.click(screen.getByRole('option', { name: 'Google Translate' }));
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(resultRow('primary').dataset.pending).toBe('true');
      expect(resultRow('secondary').dataset.pending).toBeUndefined();
      expect(resultRow('source').querySelector('.translation-result-preview')?.textContent).toBe('Translate this');
      expect(document.querySelector<HTMLElement>('.translation-detail-skeleton')?.dataset.state).toBe('loading');
      expect(document.querySelectorAll('.translation-detail-skeleton > span')).toHaveLength(3);
      await act(async () => { await Promise.resolve(); });
      expect(calls('translation_run').at(-1)?.[1]).toEqual({
        text: 'Translate this',
        source: 'auto',
        targets: ['en'],
        scope: 'standalone',
        lane: 'primary',
        retryEngine: 'google',
        allowFallback: false,
      });
      expect(calls('translation_preferences_set')).toHaveLength(0);
      await act(async () => {
        resolveSwitch({
          id: 'google-switch',
          text: 'Translate this',
          sourceLanguage: 'en',
          translation: { requestedSource: 'auto', engine: 'google', strategyVersion: 1, detections: [] },
          targetLanguages: ['en'],
          translations: ['Google 1'],
        });
      });
      bridge.invoke.mockImplementation(baseInvoke);
      expect(document.querySelector('.translation-detail-skeleton')).toBeNull();
      expect(resultRow('primary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Google 1');
      expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Google Translate');

      // Enter after switching to Google pastes the active Google translation directly via clipboard_text_paste.
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Google 1' });
      expect(calls('window_hide')).toHaveLength(0);

      await windowState({ standaloneTranslationVisible: false });
      await windowState({ standaloneTranslationVisible: true });
      await triggerAutoTranslate('After reopen');
      expect(calls('translation_run').at(-1)?.[1]).not.toHaveProperty('retryEngine');
    } finally {
      vi.useRealTimers();
    }
  });

  it('uses the shared focus binding without changing the draft', async () => {
    const preferences = bridge.snapshot.translationPreferences;
    preferences.shortcuts.focusSearch = { code: 'F6', modifiers: [] };
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Keep this draft');
      const row = resultRow('primary');
      act(() => row.focus());
      expect(fireEvent.keyDown(row, { key: 'f', code: 'KeyF', metaKey: true })).toBe(true);
      expect(fireEvent.keyDown(row, { key: 'F6', code: 'F6', isComposing: true })).toBe(true);
      expect(fireEvent.keyDown(row, { key: 'F6', code: 'F6' })).toBe(false);
      expect(document.activeElement).toBe(source());
      expect(source().value).toBe('Keep this draft');
      await emit('translation_preferences_changed', { ...preferences, disabledShortcuts: ['focusSearch'] });
      act(() => row.focus());
      expect(fireEvent.keyDown(row, { key: 'F6', code: 'F6' })).toBe(true);
      expect(document.activeElement).toBe(row);
    } finally {
      vi.useRealTimers();
    }
  });

  it('dismisses the language picker on hide and preserves the translation draft', async () => {
    await mount();
    await submitSelection('Preserved draft');
    fireEvent.click(detailLangButton());
    expect(screen.getByRole('dialog', { name: 'Primary language' })).toBeTruthy();
    await windowState({ standaloneTranslationVisible: false, rightExtent: 0 });
    expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
    await windowState({ standaloneTranslationVisible: true, rightExtent: 760 });
    expect(source().value).toBe('Preserved draft');
  });

  it('makes panel whitespace draggable while preserving input and result text selection', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      expect(document.querySelector('.translation-panel')?.getAttribute('data-tauri-drag-region')).toBe('deep');
      expect(source().getAttribute('data-tauri-drag-region')).toBe('false');
      await triggerAutoTranslate('Draggable test');
      const text = detailPanel().querySelector('.clipboard-detail-text')!;
      expect(text.getAttribute('data-tauri-drag-region')).toBe('false');
    } finally {
      vi.useRealTimers();
    }
  });

  it('scrolls hidden source text while dragging a selection past either edge', async () => {
    await mount();
    const text = 'a'.repeat(80);
    fireEvent.change(source(), { target: { value: text, selectionStart: text.length, selectionEnd: text.length } });
    const field = source();
    field.getBoundingClientRect = () => ({ x: 0, y: 0, left: 0, top: 0, right: 120, bottom: 30, width: 120, height: 30, toJSON() { return {}; } });
    Object.defineProperty(field, 'clientWidth', { configurable: true, value: 120 });
    Object.defineProperty(field, 'scrollWidth', { configurable: true, value: text.length * 6 });
    field.setSelectionRange(8, 8);
    fireEvent.pointerDown(field, { button: 0, clientX: 60, pointerId: 1, detail: 1 });
    await flushFrames();
    expect(field.scrollLeft).toBe(0);
    expect([field.selectionStart, field.selectionEnd]).toEqual([8, 8]);
    fireEvent.pointerMove(field, { clientX: 200, pointerId: 1 });
    await flushFrames();
    expect(field.scrollLeft).toBeGreaterThan(0);
    expect(field.selectionEnd).toBeGreaterThan(8);
    const forward = field.scrollLeft;
    fireEvent.pointerMove(field, { clientX: -40, pointerId: 1 });
    await flushFrames();
    expect(field.scrollLeft).toBeLessThan(forward);
    expect(field.selectionStart).toBeLessThan(8);
    fireEvent.pointerUp(field, { pointerId: 1, button: 0 });
    const stopped = field.scrollLeft;
    await flushFrames();
    expect(field.scrollLeft).toBe(stopped);
  });

  it('does not rewind the caret after typing or overwrite a newer selection', async () => {
    const user = userEvent.setup(); await mount();
    await user.type(source(), 'abc');
    source().setSelectionRange(0, 0);
    await flushFrames();
    expect(source().selectionStart).toBe(0);
    await user.keyboard('x');
    expect(source().value).toBe('xabc');
    source().setSelectionRange(1, 3);
    await flushFrames();
    expect([source().selectionStart, source().selectionEnd]).toEqual([1, 3]);
  });

  it('normalizes pasted line breaks synchronously and retains the original multiline text', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      fireEvent.change(source(), { target: { value: 'first\nsecond', selectionStart: 8, selectionEnd: 8 } });
      expect(source().value).toBe('first second');
      expect(source().selectionStart).toBe(8);
      source().setSelectionRange(2, 2);
      await flushFrames();
      expect(source().selectionStart).toBe(2);
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(calls('translation_run')).toHaveLength(1);
      expect(calls('translation_run')[0][1]?.text).toBe('first\nsecond');
      // Original item displays the full unflattened multiline draft.
      fireEvent.click(resultRow('source'));
      expect(screen.getByRole('region', { name: 'Source text' }).textContent).toBe('first\nsecond');
    } finally {
      vi.useRealTimers();
    }
  });

  it('displays the detected language while preserving automatic requests for new input', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const res = await original(name, args);
      if (name !== 'translation_run' || !res || typeof res !== 'object') return res;
      return { ...res, sourceLanguage: 'ja' };
    });
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('こんにちは');
      expect(Array.from(summaryPills('source').querySelectorAll('.translation-language-pill')).map((el) => el.textContent)).toEqual(['Auto-Detect', 'Japanese']);
      fireEvent.click(resultRow('source'));
      const detectedBtn = detailLangButton();
      expect(detectedBtn.getAttribute('aria-label')).toBe('Source language: Auto-Detect · Japanese');
      expect(detectedBtn.getAttribute('title')).toBeNull();
      expect(detectedBtn.getAttribute('aria-description')).toBe('Detected: Japanese');
      expect(detectedBtn.hasAttribute('data-tooltip')).toBe(false);
      fireEvent.mouseOver(detectedBtn);
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.mouseOut(detectedBtn);
      expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Microsoft Translate');
      fireEvent.change(source(), { target: { value: 'Bonjour le monde' } });
      expect(summaryPills('source').textContent).toBe('Auto-Detect');
      expect(detailLangButton().getAttribute('aria-label')).toBe('Source language: Auto-Detect');
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(calls('translation_run')).toHaveLength(2);
      expect(calls('translation_run')[1][1]?.source).toBe('auto');
    } finally {
      vi.useRealTimers();
    }
  });

  it('keeps an explicit source even if the service responds with a different detection', async () => {
    bridge.snapshot.translationPreferences.sourceLanguage = 'fr';
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const res = await original(name, args);
      return name === 'translation_run' ? { ...res, sourceLanguage: 'en' } : res;
    });
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Bonjour');
      expect(calls('translation_run')).toHaveLength(1);
      expect(summaryPills('source').textContent).toBe('French');
      fireEvent.click(resultRow('source'));
      expect(screen.getByRole('button', { name: 'Source language: French' })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('starts empty with dynamic focus-shortcut placeholder, accepts long single lines, and reports over-limit input automatically', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      expect(source().value).toBe('');
      expect(source().getAttribute('placeholder')).toBe('Type to translate');
      fireEvent.blur(source());
      expect(source().getAttribute('placeholder')).toBe('⌘F to focus, ⌘⌫ to clear, type to translate');
      const placeholderOverlay = document.querySelector<HTMLElement>('.source-input-placeholder');
      expect(placeholderOverlay?.textContent).toBe('⌘F to focus, ⌘⌫ to clear, type to translate');
      expect(placeholderOverlay?.getAttribute('aria-hidden')).toBe('true');
      const styles = readFileSync('src/styles.css', 'utf8');
      expect(styles).toMatch(/\.source-input-placeholder\s*\{[^}]*padding:\s*2px\s+8px;[^}]*font-size:\s*16px;[^}]*line-height:\s*26px;/);
      expect(styles).toMatch(/\.source-input:placeholder-shown\s*\+\s*\.source-input-placeholder\s*\{\s*display:\s*block;/);
      await triggerAutoTranslate('x'.repeat(6000));
      expect(calls('translation_run')).toHaveLength(1);
      await triggerAutoTranslate('x'.repeat(100_001));
      expect(screen.getAllByRole('status')[0].textContent).toContain('Input limit:');
      expect(calls('translation_run')).toHaveLength(1);
      expect(source().value).toHaveLength(100_001);
    } finally {
      vi.useRealTimers();
    }
  });

  it('dismisses the language picker before hiding and supports Cmd+W, Cmd+P, Cmd+K clear, and re-summon refocus', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      // Re-summoning while visible in blank state refocuses source input.
      await windowState({ standaloneTranslationVisible: true, standaloneFocus: 2 });
      expect(document.activeElement).toBe(source());

      // Opening the detail language picker and pressing Escape dismisses it without hiding the window.
      await triggerAutoTranslate('Keep me');
      expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1');
      fireEvent.click(detailLangButton());
      fireEvent.keyDown(screen.getByRole('dialog', { name: 'Primary language' }), { key: 'Escape' });
      expect(screen.queryByRole('dialog')).toBeNull();
      expect(calls('window_hide')).toHaveLength(0);
      expect(document.activeElement).toBe(resultRow('primary'));

      // Cmd+K toggles the shared HotKey popover without clearing draft, and closing returns focus to the active result row.
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
      fireEvent.keyDown(screen.getByRole('dialog', { name: 'Shortcuts' }), { key: 'k', code: 'KeyK', metaKey: true });
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      expect(document.activeElement).toBe(resultRow('primary'));
      expect(source().value).toBe('Keep me');

      // User shortcut explicitly bound to Cmd+K (e.g. pin) takes precedence.
      await emit('translation_preferences_changed', {
        ...bridge.snapshot.translationPreferences,
        shortcuts: { ...bridge.snapshot.translationPreferences.shortcuts, pin: { code: 'KeyK', modifiers: ['meta'] } },
      });
      const pinsBefore = calls('window_pin').length;
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      expect(calls('window_pin')).toHaveLength(pinsBefore + 1);
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      expect(source().value).toBe('Keep me');

      // Cmd+W does not close Quick Translate; only Escape closes the window.
      const hidesBefore = calls('window_hide').length;
      fireEvent.keyDown(source(), { key: 'w', code: 'KeyW', metaKey: true });
      expect(calls('window_hide')).toHaveLength(hidesBefore);
      fireEvent.keyDown(source(), { key: 'Escape' });
      expect(calls('window_hide').at(-1)).toEqual(['window_hide', { region: 'translation' }]);
    } finally {
      vi.useRealTimers();
    }
  });
});

async function submitSelection(text: string) {
  const prev = bridge.invoke.getMockImplementation()!;
  let served = false;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'selection_take' && !served) {
      served = true;
      return Promise.resolve({ text, error: null });
    }
    return prev(name, args);
  });
  await emit('selection_ready', null);
  bridge.invoke.mockImplementation(prev);
  await waitFor(() => expect(document.querySelector('.translation-detail')).toBeTruthy());
}

describe('language dropdown keyboard behavior and target swap', () => {
  it('swaps primary and secondary languages when picking the duplicate target and never renders None', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Swap targets');
    await user.click(detailLangButton());
    const dialog = screen.getByRole('dialog', { name: 'Primary language' });
    expect(within(dialog).queryByRole('option', { name: 'None' })).toBeNull();
    await user.click(within(dialog).getByRole('option', { name: 'Chinese (Simplified)' }));
    await waitFor(() => expect(summaryPills('primary').textContent).toBe('Chinese (Simplified)'));
    expect(summaryPills('secondary').textContent).toBe('English');
    expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('Primary');
    expect(resultRow('secondary').querySelector('.translation-result-lang')?.textContent).toBe('Secondary');
  });

  it('does not restore the language trigger over an outside button receiving focus', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Outside focus test');
    await user.click(detailLangButton());
    const outside = document.createElement('button');
    outside.textContent = 'External target'; document.body.append(outside);
    try {
      await user.click(outside); await flushFrames();
      expect(screen.queryByRole('dialog')).toBeNull();
      expect(document.activeElement).toBe(outside);
    } finally { outside.remove(); }
  });

  it('allows long language names to wrap without losing the checkmark or viewport bounds', async () => {
    const dropdownStyles = readFileSync('src/styles.css', 'utf8') as string;
    const rules = ['.language-options button {', '.language-options button > span, .language-option-label > span {', '.language-options button svg {'];
    const style = document.createElement('style');
    style.textContent = rules.map((selector) => selector + dropdownStyles.split(selector)[1].split('}')[0] + '}').join('\n');
    document.head.append(style);
    try {
      const user = userEvent.setup(); await mount();
      await submitSelection('Long names');
      await user.click(detailLangButton());
      const panel = screen.getByRole('dialog');
      const longName = within(panel).getByRole('option', { name: 'Chinese (Traditional)' });
      const row = getComputedStyle(longName), text = getComputedStyle(longName.querySelector('span')!);
      expect(row.minHeight).toBe('29px');
      expect(row.height).not.toBe('29px');
      expect(text.whiteSpace).toBe('normal');
      expect(text.overflowWrap).toBe('anywhere');
      expect(text.textOverflow).not.toBe('ellipsis');
      expect(within(panel).getByRole('option', { name: 'English' }).querySelector('svg')).not.toBeNull();
      expect(Number.parseFloat(panel.style.maxWidth)).toBeLessThanOrEqual(innerWidth - 16);
    } finally { style.remove(); }
  });

  it('searches languages, moves with arrows, chooses with Return, and Escape clears search', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Search target');
    fireEvent.click(resultRow('source'));
    await user.click(detailLangButton());
    const search = screen.getByRole('combobox', { name: 'Search languages or codes…' });
    expect(document.activeElement).toBe(search);
    await user.type(search, 'French');
    await user.keyboard('{Escape}');
    expect(document.activeElement).toBe(resultRow('source'));
    expect(screen.queryByRole('dialog')).toBeNull();

    fireEvent.click(resultRow('primary'));
    await user.click(detailLangButton());
    const dialog = screen.getByRole('dialog');
    await user.type(within(dialog).getByRole('combobox'), 'Chinese');
    expect(within(dialog).getAllByRole('option').map((option) => option.textContent)).toEqual(['Chinese (Literary)', 'Chinese (Simplified)', 'Chinese (Traditional)']);
    await user.keyboard('{ArrowDown}{ArrowDown}{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(summaryPills('primary').textContent).toBe('Chinese (Traditional)');
  });

  it('does not select a language while composing or when search has no matches', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('No match language test');
    await user.click(detailLangButton());
    const search = screen.getByRole('combobox');
    fireEvent.keyDown(search, { key: 'Enter', isComposing: true });
    expect(screen.getByRole('dialog')).toBeTruthy();
    await user.type(search, 'not-a-language'); await user.keyboard('{Enter}');
    expect(screen.getByText('No matches')).toBeTruthy();
    expect(screen.getByRole('dialog')).toBeTruthy();
  });

  it('guards pointerdown inside the left source edge without pointer movement from hijacking selection', async () => {
    await mount();
    const styles = readFileSync('src/styles.css', 'utf8');
    expect(styles).toMatch(/\.source-input\s*\{[^}]*padding:\s*2px\s+8px/);
    expect(styles).toMatch(/\.translation-result-preview\s*\{[^}]*flex:\s*1\s+1\s+0/);
    expect(styles).toMatch(/\.translation-result-lang\s*\{[^}]*flex:\s*0\s+0\s+auto/);
    expect(styles).not.toMatch(/\.translation-result-lang\s*\{[^}]*max-width:\s*50%/);
    const field = source();
    fireEvent.change(field, { target: { value: 'Hello world sample' } });
    field.setSelectionRange(5, 5);
    fireEvent.pointerDown(field, { button: 0, detail: 1, clientX: 4, pointerId: 1 });
    fireEvent.pointerUp(field, { button: 0, detail: 1, clientX: 4, pointerId: 1 });
    expect(field.selectionStart).toBe(5);
    expect(field.selectionEnd).toBe(5);
  });

  it('advances across multiple rapid synchronous ArrowDown/ArrowUp presses without dropping steps', async () => {
    await mount();
    const field = source();
    field.focus();
    // Arrow keys do not cycle hidden items while the empty state is shown.
    expect(fireEvent.keyDown(field, { key: 'ArrowDown' })).toBe(true);
    expect(document.querySelector('.translation-empty')).toBeTruthy();

    await submitSelection('Rapid arrow test');
    field.focus();
    act(() => {
      field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
      field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    });
    expect(resultRow('source').getAttribute('aria-selected')).toBe('true');
    act(() => {
      field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
      field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
    });
    expect(resultRow('primary').getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(resultRow('primary'));
  });

  it('returns focus to active result row after selecting language/engine, cancelling dropdowns, or cycling results so Enter pastes instead of reopening dropdowns (H1)', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Focus continuity test');
    expect(document.activeElement).toBe(resultRow('primary'));

    // Selecting from detail toolbar language picker returns focus directly to active result row.
    await user.click(detailLangButton());
    await user.click(within(screen.getByRole('dialog', { name: 'Primary language' })).getByRole('option', { name: 'German' }));
    await waitFor(() => expect(summaryPills('primary').textContent).toBe('German'));
    expect(document.activeElement).toBe(resultRow('primary'));

    // Pressing ArrowDown then Enter pastes secondary translation without reopening language dropdown.
    await user.keyboard('{ArrowDown}{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(document.activeElement).toBe(resultRow('secondary'));
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });

    // Switching to Source row and selecting source language via detail toolbar also returns focus to active result row.
    fireEvent.click(resultRow('source'));
    await user.click(detailLangButton());
    await user.click(within(screen.getByRole('dialog', { name: 'Source language' })).getByRole('option', { name: 'French' }));
    await waitFor(() => expect(summaryPills('source').textContent).toBe('French'));
    expect(document.activeElement).toBe(resultRow('source'));
    fireEvent.click(resultRow('secondary'));

    const runsBeforeEngine = calls('translation_run').length;
    await user.click(engineButton());
    await user.click(within(screen.getByRole('dialog', { name: 'Translation Service' })).getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(runsBeforeEngine + 1));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ retryEngine: 'google' });
    expect(document.activeElement).toBe(resultRow('secondary'));

    // Cancelling a dropdown with Escape also returns focus to the active result row rather than the trigger button.
    await user.click(detailLangButton());
    await user.keyboard('{Escape}');
    expect(document.activeElement).toBe(resultRow('secondary'));
    await user.keyboard('{ArrowUp}');
    expect(document.activeElement).toBe(resultRow('primary'));
    const pasteBefore = calls('clipboard_text_paste').length;
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(calls('clipboard_text_paste').length).toBe(pasteBefore + 1);
  });

  it('guards ShortcutsPopover against Enter mutating source input and swallows outside clicks without triggering underlying buttons (H2)', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Preserve my text');

    // Opening ShortcutsPopover via Cmd+K moves focus out of source input onto the popover.
    source().focus();
    fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
    const dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(document.activeElement).toBe(dialog);

    // Pressing Enter while popover is open does not mutate source text or wipe results.
    const runsBefore = calls('translation_run').length;
    const copiesBefore = calls('translation_copy').length;
    await user.keyboard('{Enter}');
    expect(fireEvent.keyDown(source(), { key: 'Enter' })).toBe(false);
    expect(source().value).toBe('Preserve my text');
    expect(calls('translation_run')).toHaveLength(runsBefore);
    expect(calls('translation_copy')).toHaveLength(copiesBefore);
    expect(document.querySelector('.translation-body')).toBeTruthy();

    // Clicking outside over the Pin button dismisses the popover WITHOUT triggering window_pin.
    const pinBtn = screen.getByRole('button', { name: 'Pin window' });
    const pinsBefore = calls('window_pin').length;
    await user.click(pinBtn);
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(calls('window_pin')).toHaveLength(pinsBefore);
    expect(document.activeElement).toBe(resultRow('primary'));

    // Reopening via keyboard icon button and clicking outside over language picker does not open language dropdown.
    await user.click(shortcutsButton());
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    await user.click(detailLangButton());
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
  });

  it('keeps Cmd+K shortcuts available in blank state and supports switching to Apple Translate from the detail toolbar (H3)', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    await mount();
    vi.useFakeTimers();
    try {
      expect(document.querySelector('.translation-empty')).toBeTruthy();
      expect(footerBar()).toBeTruthy();
      expect(footerBar().querySelector('[data-action="engine"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="language"]')).toBeNull();

      // Cmd+K works in empty state.
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      const hotkeyDialog = screen.getByRole('dialog', { name: 'Shortcuts' });
      expect(hotkeyDialog.textContent).toContain('Hide Window');
      fireEvent.keyDown(hotkeyDialog, { key: 'Escape' });
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      expect(document.activeElement).toBe(source());

      await triggerAutoTranslate('Sensitive on-device text');
      expect(calls('translation_run')).toHaveLength(1);
      fireEvent.click(engineButton());
      fireEvent.click(screen.getByRole('option', { name: 'Apple Translate' }));
      expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Apple Translate');
      await act(async () => { await Promise.resolve(); });
      expect(calls('translation_run')).toHaveLength(2);
      expect(calls('translation_run')[1][1]).toMatchObject({
        text: 'Sensitive on-device text',
        retryEngine: 'apple',
        scope: 'standalone',
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('keeps detail language dropdown below detail toolbar at 680x220 (including tight banner offset) and protects narrow preview width (M2)', async () => {
    const prevWidth = window.innerWidth;
    const prevHeight = window.innerHeight;
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 680 });
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 220 });
    try {
      await mount();
      await submitSelection('Compact viewport test');
      const trigger = detailLangButton();
      // Match real CSS coordinates: source-bar (48px) + detail-toolbar top padding (10px) + 1px centering = top 59, bottom 85.
      trigger.getBoundingClientRect = () => ({
        x: 420, y: 59, left: 420, top: 59, right: 540, bottom: 85, width: 120, height: 26, toJSON() { return {}; },
      });
      const offsetHeightSpy = vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(320);
      try {
        fireEvent.click(trigger);
        const panel = screen.getByRole('dialog', { name: 'Primary language' });
        expect(panel.dataset.side).toBe('bottom');
        const top = Number.parseFloat(panel.style.top);
        const maxHeight = Number.parseFloat(panel.style.maxHeight);
        expect(top).toBeGreaterThanOrEqual(91);
        expect(maxHeight).toBe(121);
        expect(top + maxHeight).toBeLessThanOrEqual(220 - 8);
        fireEvent.keyDown(panel, { key: 'Escape' });

        // Under tighter remaining space (e.g. .global-error banner pushing trigger down to 96..122 -> spaceBelow=84 < 120),
        // FloatingPanel converges to availableHeight instead of snapping up over the trigger.
        trigger.getBoundingClientRect = () => ({
          x: 420, y: 96, left: 420, top: 96, right: 540, bottom: 122, width: 120, height: 26, toJSON() { return {}; },
        });
        fireEvent.click(trigger);
        const tightPanel = screen.getByRole('dialog', { name: 'Primary language' });
        expect(tightPanel.dataset.side).toBe('bottom');
        const tightTop = Number.parseFloat(tightPanel.style.top);
        const tightMaxHeight = Number.parseFloat(tightPanel.style.maxHeight);
        expect(tightTop).toBeGreaterThanOrEqual(128);
        expect(tightMaxHeight).toBe(84);
        expect(tightTop + tightMaxHeight).toBeLessThanOrEqual(220 - 8);
      } finally {
        offsetHeightSpy.mockRestore();
      }
      const styles = readFileSync('src/styles.css', 'utf8');
      expect(styles).toMatch(/\.translation-sidebar\s*\{[^}]*min-width:\s*288px;[^}]*max-width:\s*520px/);
      expect(styles).toMatch(/\.translation-detail\.history-panel\s*\{[^}]*min-width:\s*392px/);
      expect(styles).toMatch(/data-translation-resize-pane="list"/);
      expect(styles).toMatch(/\.history-divider\s*\{[^}]*pointer-events:\s*none/);
      expect(styles).not.toMatch(/\.history-divider\s*\{[^}]*cursor:\s*col-resize/);
      expect(styles).toMatch(/\.translation-result-preview:not\(:empty\)\s*\{[^}]*min-width:\s*56px/);
      expect(styles).toMatch(/\.language-options\s*\{[^}]*flex:\s*1\s+1\s+auto;[^}]*min-height:\s*0/);

      const shell = document.querySelector<HTMLElement>('.translation-shell')!;
      expect(shell.style.getPropertyValue('--translation-list-width')).toBe('300px');
      expect(shell.style.getPropertyValue('--translation-detail-width')).toBe('520px');
      expect(shell.dataset.resizePane).toBe('detail');
      await windowState({ translationListWidth: 410, translationDetailWidth: 520, translationWidth: 930, translationResizePane: 'list' });
      expect(shell.style.getPropertyValue('--translation-list-width')).toBe('410px');
      expect(shell.style.getPropertyValue('--translation-detail-width')).toBe('520px');
      expect(shell.dataset.resizePane).toBe('list');
    } finally {
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: prevWidth });
      Object.defineProperty(window, 'innerHeight', { configurable: true, value: prevHeight });
    }
  });

  it('enforces real CSS vertical budgets (220px 4-row min, 320px summary threshold) and aspect-locked adaptive screenshot sizing', async () => {
    const prevHeight = window.innerHeight;
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 520 });
    const style = document.createElement('style');
    const styles = readFileSync('src/styles.css', 'utf8');
    style.textContent = styles;
    document.head.appendChild(style);
    try {
      await mount();
      // Empty state scrolls safely if error text overflows at compact heights.
      const emptyStyle = window.getComputedStyle(document.querySelector<HTMLElement>('.translation-empty')!);
      expect(emptyStyle.overflowY).toBe('auto');

      // Enter screenshot translation mode (4 rows: primary, secondary, source, image).
      const original = bridge.invoke.getMockImplementation()!;
      let pendingSelection: Record<string, unknown> | null = {
        text: 'Budget check',
        error: null,
        presentationId: 202,
        screenshot: { id: 'shot-budget', width: 1280, height: 720, sizeBytes: 98_304, capturedAtMs: Date.now(), ocrStatus: 'ready' },
      };
      bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
        if (name === 'selection_take') {
          const next = pendingSelection;
          pendingSelection = null;
          return next;
        }
        return original(name, args);
      });
      await act(async () => {
        emit('selection_ready', undefined);
      });
      await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(4));

      // Verify @media (max-height: 319.98px) hides .translation-language-summary AFTER its base rule inside @layer components.
      const summaryBaseIdx = styles.indexOf('.translation-language-summary {');
      const mediaIdx = styles.indexOf('@media (max-height: 319.98px)');
      expect(summaryBaseIdx).toBeGreaterThan(-1);
      expect(mediaIdx).toBeGreaterThan(summaryBaseIdx);
      expect(styles.slice(mediaIdx, mediaIdx + 90)).toMatch(/@media\s*\(max-height:\s*319\.98px\)\s*\{\s*\.translation-language-summary\s*\{\s*display:\s*none;\s*\}\s*\}/);

      // Verify real CSS vertical budgets at default height (520px):
      // 220px min height fits 4 rows without summary (216px <= 220px);
      // 320px threshold fits 4 rows + sidebar gap + 3-row language summary (318px <= 320px).
      const sourceBarStyle = window.getComputedStyle(document.querySelector<HTMLElement>('.source-bar')!);
      const sidebarStyle = window.getComputedStyle(document.querySelector<HTMLElement>('.translation-sidebar')!);
      const listStyle = window.getComputedStyle(document.querySelector<HTMLElement>('.translation-results-list')!);
      const rowStyle = window.getComputedStyle(resultRow('primary'));
      const summaryStyle = window.getComputedStyle(document.querySelector<HTMLElement>('.translation-language-summary')!);
      const summaryRowStyle = window.getComputedStyle(document.querySelector<HTMLElement>('.translation-language-summary-row')!);
      expect(summaryStyle.display).toBe('flex');
      expect(summaryStyle.flexDirection).toBe('column');
      const fourRowsTotal = Number.parseFloat(sourceBarStyle.height)
        + Number.parseFloat(sidebarStyle.paddingTop)
        + Number.parseFloat(sidebarStyle.paddingBottom)
        + 4 * Number.parseFloat(rowStyle.height)
        + 3 * Number.parseFloat(listStyle.rowGap || listStyle.gap);
      expect(fourRowsTotal).toBeLessThanOrEqual(220);

      const summaryHeight = Number.parseFloat(summaryStyle.paddingTop)
        + 3 * Number.parseFloat(summaryRowStyle.minHeight)
        + 2 * Number.parseFloat(summaryStyle.rowGap || summaryStyle.gap);
      const fourRowsWithSummaryTotal = fourRowsTotal + Number.parseFloat(sidebarStyle.rowGap || sidebarStyle.gap) + summaryHeight;
      expect(fourRowsWithSummaryTotal).toBeLessThanOrEqual(320);

      // Select Image row and verify aspect-locked adaptive screenshot stage CSS + 140px vertical chrome margin.
      fireEvent.click(document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')!);
      const stage = document.querySelector<HTMLElement>('.translation-screenshot-stage')!;
      const trigger = stage.querySelector<HTMLButtonElement>('.translation-screenshot-trigger')!;
      const img = trigger.querySelector<HTMLImageElement>('img')!;
      expect(trigger.dataset.intrinsic).toBe('true');
      expect(trigger.style.aspectRatio).toBe('1280 / 720');
      expect(trigger.style.width).toContain('var(--translation-screenshot-max-height)');
      expect(trigger.style.width).toContain('1280px');

      const detailToolbarStyle = window.getComputedStyle(detailToolbar());
      const detailFooterStyle = window.getComputedStyle(detailFooter());
      const detailListStyle = window.getComputedStyle(detailPanel().querySelector<HTMLElement>('.history-list')!);
      const stageStyle = window.getComputedStyle(stage);
      const triggerStyle = window.getComputedStyle(trigger);
      const imgStyle = window.getComputedStyle(img);
      expect(styles).toMatch(/\.translation-screenshot-stage\s*\{[^}]*--translation-screenshot-max-height:\s*clamp\(64px,\s*calc\(100vh\s*-\s*140px\),\s*320px\)/);
      expect(triggerStyle.maxWidth).toBe('100%');
      expect(imgStyle.width).toBe('100%');
      expect(imgStyle.height).toBe('100%');
      expect(imgStyle.objectFit).toBe('contain');
      expect(imgStyle.minWidth).toBe('0px');
      expect(imgStyle.minHeight).toBe('0px');
      const screenshotVerticalChrome = Number.parseFloat(sourceBarStyle.height)
        + Number.parseFloat(detailToolbarStyle.height)
        + Number.parseFloat(detailFooterStyle.height)
        + Number.parseFloat(detailListStyle.paddingTop)
        + Number.parseFloat(detailListStyle.paddingBottom)
        + Number.parseFloat(stageStyle.paddingTop)
        + Number.parseFloat(stageStyle.paddingBottom);
      expect(screenshotVerticalChrome).toBeLessThanOrEqual(140 - 2);
    } finally {
      style.remove();
      Object.defineProperty(window, 'innerHeight', { configurable: true, value: prevHeight });
    }
  });

  it('aligns error alert styling/actions, focus rings, roving tabindex, live announcements, scrollbar aria-label, tooltip-free controls, clear button, and single-column loading skeleton (M4, M5, L1, L2, L3, L4)', async () => {
    const styles = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    // M4: destructive alert color, centered detail status/errors, horizontal wrapping error actions, preview-only red error row.
    expect(styles).toMatch(/\.translation-status \[role=alert\]\s*\{[^}]*color:\s*hsl\(var\(--destructive-text\)\)/);
    expect(styles).toMatch(/\.translation-result-row\[data-errored=true\] \.translation-result-preview\s*\{[^}]*color:\s*hsl\(var\(--destructive-text\)\)/);
    expect(styles).not.toMatch(/\.translation-result-row\[data-errored=true\] \.translation-result-lang/);
    expect(styles).toMatch(/\.translation-detail \.result-error,\s*\.translation-detail \.translation-status:not\(\.with-results\)\s*\{[^}]*align-items:\s*center;[^}]*justify-content:\s*center;[^}]*text-align:\s*center/);
    expect(styles).toMatch(/\.translation-error-actions\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap/);
    expect(clipboardCss).toMatch(/\.clipboard-detail \.clipboard-translate-result \.translation-status\s*\{/);
    // M5: top-bar neutral focus indicator (no 2px purple ring) & borderless result row focus.
    expect(styles).toMatch(/\.source-input:focus-visible\s*\{[^}]*outline:\s*(?:none|0)/);
    expect(styles).toMatch(/\.source-bar \.icon-button:focus-visible\s*\{[^}]*outline:\s*none/);
    expect(styles).toMatch(/\.source-bar \.translation-pin\[aria-pressed=true\]\s*\{[^}]*background:\s*transparent;[^}]*color:\s*hsl\(var\(--foreground\)\)/);
    expect(styles).toMatch(/\.source-clear > svg\s*\{[^}]*width:\s*14px;[^}]*height:\s*14px;[^}]*stroke-width:\s*1\.5/);
    expect(styles).toMatch(/\.translation-result-row:focus-visible\s*\{\s*outline:\s*none;\s*\}/);
    expect(styles).not.toMatch(/\.translation-result-row\[data-selected=true\]:focus-visible/);

    const user = userEvent.setup();
    await mount();

    // M4: empty-state selection permission error provides direct Open Settings button -> General.
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    let servedPermissionError = false;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take' && !servedPermissionError) {
        servedPermissionError = true;
        return Promise.resolve({ text: '', error: 'permission_required' });
      }
      return prevInvoke(name, args);
    });
    await emit('selection_ready', null);
    bridge.invoke.mockImplementation(prevInvoke);
    expect(screen.getByRole('alert').textContent).toContain('Settings → General');
    const openSettingsBtn = screen.getByRole('button', { name: 'Open Settings' });
    await user.click(openSettingsBtn);
    expect(calls('window_show').at(-1)?.[1]).toEqual({ target: 'settings', page: 'permissions' });

    // Screen Recording permission error also guides user directly to Settings -> General.
    let servedScreenRecordingError = false;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take' && !servedScreenRecordingError) {
        servedScreenRecordingError = true;
        return Promise.resolve({ text: '', error: 'screen_recording_permission_required' });
      }
      return prevInvoke(name, args);
    });
    await emit('selection_ready', null);
    bridge.invoke.mockImplementation(prevInvoke);
    expect(screen.getByRole('alert').textContent).toContain('Screen Recording');
    expect(screen.getByRole('alert').textContent).toContain('Settings → General');
    await user.click(screen.getByRole('button', { name: 'Open Settings' }));
    expect(calls('window_show').at(-1)?.[1]).toEqual({ target: 'settings', page: 'permissions' });

    // L3: top-bar clear button absent when empty, appears as bare X when non-empty, and top-bar controls stay tooltip-free while keeping ARIA labels.
    expect(document.querySelector('.source-clear')).toBeNull();
    await submitSelection('Clearable source text');
    const clearBtn = screen.getByRole('button', { name: 'Clear Input' });
    expect(clearBtn.querySelector('svg')).toBeTruthy();
    expect(clearBtn.querySelector('.history-symbol')).toBeNull();
    expect(clearBtn.getAttribute('title')).toBeNull();
    expect(clearBtn.hasAttribute('data-tooltip')).toBe(false);
    fireEvent.mouseOver(clearBtn);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.mouseOut(clearBtn);
    expect(document.querySelector('.source-bar-controls > .language-picker')).toBeNull();
    const pinBtn = document.querySelector<HTMLButtonElement>('.translation-pin')!;
    expect(pinBtn.getAttribute('aria-label')).toBe('Pin window');
    expect(pinBtn.hasAttribute('data-tooltip')).toBe(false);
    fireEvent.mouseOver(pinBtn);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.mouseOut(pinBtn);

    // M5: roving tabindex on listbox options (1 Tab stop) + Home/End/Arrow focus movement when listbox has focus.
    expect(resultRow('primary').tabIndex).toBe(0);
    expect(resultRow('secondary').tabIndex).toBe(-1);
    expect(resultRow('source').tabIndex).toBe(-1);
    act(() => resultRow('primary').focus());
    fireEvent.keyDown(resultRow('primary'), { key: 'ArrowDown' });
    expect(document.activeElement).toBe(resultRow('secondary'));
    expect(resultRow('secondary').tabIndex).toBe(0);
    expect(resultRow('primary').tabIndex).toBe(-1);
    fireEvent.keyDown(resultRow('secondary'), { key: 'End' });
    expect(document.activeElement).toBe(resultRow('secondary'));
    fireEvent.keyDown(resultRow('secondary'), { key: 'Home' });
    expect(document.activeElement).toBe(resultRow('secondary'));

    // M5: right-side scrollbar aria-label uses translation/source copy instead of "Scroll records".
    const scrollArea = detailPanel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperty(scrollArea, 'clientHeight', { configurable: true, value: 120 });
    Object.defineProperty(scrollArea, 'scrollHeight', { configurable: true, value: 400 });
    fireEvent.scroll(scrollArea);
    expect(within(detailPanel()).getByRole('scrollbar', { name: 'Scroll translation' })).toBeTruthy();
    fireEvent.click(resultRow('source'));
    expect(within(detailPanel()).getByRole('scrollbar', { name: 'Scroll source text' })).toBeTruthy();
    fireEvent.click(resultRow('primary'));

    // M5: sr-only polite live region announces Copy (Cmd+C) and Paste (Enter) without visible toast or HUD.
    const liveRegion = document.querySelector<HTMLElement>('.translation-panel > .sr-only[aria-live="polite"]')!;
    expect(liveRegion).toBeTruthy();
    source().focus();
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(liveRegion.textContent).toBe('Copied to Clipboard');
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter' }); });
    expect(liveRegion.textContent).toBe('Pasted');

    // L2: left-column role tags and language summary pills stay free of native titles and hover tooltips.
    const langTag = resultRow('secondary').querySelector<HTMLElement>('.translation-result-lang')!;
    expect(langTag.getAttribute('title')).toBeNull();
    expect(langTag.hasAttribute('data-tooltip')).toBe(false);
    Object.defineProperty(langTag, 'clientWidth', { configurable: true, value: 40 });
    Object.defineProperty(langTag, 'scrollWidth', { configurable: true, value: 78 });
    fireEvent.mouseOver(langTag);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.mouseOut(langTag);
    const summaryPill = summaryPills('primary').querySelector<HTMLElement>('.translation-language-pill')!;
    expect(summaryPill.hasAttribute('data-tooltip')).toBe(false);
    fireEvent.mouseOver(summaryPill);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.mouseOut(summaryPill);

    // L3: single-column target switch keeps unaffected primary visible, shows local centered loading on secondary, and restores focus to secondary.
    let resolveSingle!: (value: unknown) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run'
      ? new Promise((resolve) => { resolveSingle = resolve; }) : prevInvoke(name, args));
    fireEvent.click(resultRow('secondary'));
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'French' }));
    expect(document.querySelector('.translation-body')).toBeTruthy();
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    expect(resultRow('secondary').dataset.pending).toBe('true');
    expect(document.querySelector<HTMLElement>('.translation-detail-skeleton')?.dataset.state).toBe('loading');
    expect(document.querySelectorAll('.translation-detail-skeleton > span')).toHaveLength(3);
    await act(async () => {
      resolveSingle({
        id: 'single-switch',
        text: 'Clearable source text',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['fr'],
        translations: ['Texte français'],
      });
    });
    bridge.invoke.mockImplementation(prevInvoke);
    const region = screen.getByRole('region', { name: 'Secondary language' });
    expect(region.getAttribute('aria-busy')).toBeNull();
    expect(resultRow('secondary').dataset.selected).toBe('true');
    expect(region.textContent).toBe('Texte français');

    // L1: Chinese localization consistency (Pin window, detail footer actions, empty state).
    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('button', { name: '固定窗口' })).toBeTruthy();
    expect(detailFooter().querySelector('[data-action="copy"]')).toBeNull();
    expect(detailFooter().querySelector('[data-action="paste"]')).toBeNull();
    await user.click(screen.getByRole('button', { name: '清空输入' }));
    const zhSource = screen.getByRole<HTMLTextAreaElement>('textbox', { name: '原文' });
    expect(zhSource.value).toBe('');
    expect(document.activeElement).toBe(zhSource);
    expect(document.querySelector('.translation-empty-label')?.textContent).toBe('输入要翻译的文本');
  });

  it('clears stale focus from a keyboard-focused result row on mouse click and keeps roving tabindex synchronized', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Roving focus click test');

    // Keyboard Tab into the listbox lands on the active (primary) option.
    act(() => resultRow('primary').focus());
    expect(document.activeElement).toBe(resultRow('primary'));
    expect(resultRow('primary').tabIndex).toBe(0);
    expect(resultRow('secondary').tabIndex).toBe(-1);

    // Clicking another row with the mouse moves focus to the newly clicked row (no stale tabIndex=-1 focus).
    await user.click(resultRow('secondary'));
    expect(resultRow('secondary').dataset.selected).toBe('true');
    expect(resultRow('secondary').tabIndex).toBe(0);
    expect(resultRow('primary').dataset.selected).toBeUndefined();
    expect(resultRow('primary').tabIndex).toBe(-1);
    expect(document.activeElement).toBe(resultRow('secondary'));

    // Subsequent Enter pastes the newly clicked row and ArrowDown advances while keeping focus on the active result row.
    const pastesBefore = calls('clipboard_text_paste').length;
    await user.keyboard('{Enter}');
    expect(calls('clipboard_text_paste')).toHaveLength(pastesBefore + 1);
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });
    await user.keyboard('{ArrowDown}');
    expect(resultRow('source').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(resultRow('source'));

    // Mouse-clicking the SAME keyboard-focused row keeps focus on that result row.
    act(() => resultRow('source').focus());
    expect(document.activeElement).toBe(resultRow('source'));
    await user.click(resultRow('source'));
    expect(resultRow('source').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(resultRow('source'));

    // Keyboard Space activation on the currently focused row keeps focus on that row.
    act(() => resultRow('source').focus());
    await user.keyboard(' ');
    expect(document.activeElement).toBe(resultRow('source'));
    expect(resultRow('source').tabIndex).toBe(0);

    // Programmatic click (detail === 0) on a different row while a row is focused moves focus to the newly active row.
    fireEvent.click(resultRow('primary'));
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(resultRow('primary').tabIndex).toBe(0);
    expect(resultRow('source').tabIndex).toBe(-1);
    expect(document.activeElement).toBe(resultRow('primary'));

    // Fresh selection with Auto-Detect keeps focus and roving tabindex pinned to the first visible item.
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const res = await prevInvoke(name, args);
      if (name === 'translation_run' && res && typeof res === 'object') {
        return { ...res, sourceLanguage: 'en' };
      }
      return res;
    });
    try {
      await submitSelection('Auto-detect focus sync');
      await waitFor(() => expect(resultRow('secondary').dataset.selected).toBe('true'));
      expect(resultRow('secondary').tabIndex).toBe(0);
      expect(resultRow('primary').tabIndex).toBe(-1);
      expect(document.activeElement).toBe(resultRow('secondary'));
    } finally {
      bridge.invoke.mockImplementation(prevInvoke);
    }
  });

  it('prevents dropdown outside-focus theft and non-button focus stranding when clicking result rows, and swallows outside clicks while ShortcutsPopover is open', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Dropdown and scrollbar focus continuity');

    // Opening the bottom language dropdown then clicking a result row must land focus in source input,
    // not let FloatingPanel's deferred rAF restore focus onto the Globe trigger button.
    await user.click(detailLangButton());
    expect(screen.getByRole('dialog', { name: 'Primary language' })).toBeTruthy();
    await user.click(resultRow('secondary'));
    await flushFrames();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(resultRow('secondary').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(resultRow('secondary'));
    const pastesBefore = calls('clipboard_text_paste').length;
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(calls('clipboard_text_paste')).toHaveLength(pastesBefore + 1);
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });

    // Focusing a non-button focusable control (detail pane scrollbar) then clicking a result row returns focus to that result row.
    const scrollArea = detailPanel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperty(scrollArea, 'clientHeight', { configurable: true, value: 120 });
    Object.defineProperty(scrollArea, 'scrollHeight', { configurable: true, value: 400 });
    fireEvent.scroll(scrollArea);
    const scrollbar = within(detailPanel()).getByRole('scrollbar');
    act(() => scrollbar.focus());
    expect(document.activeElement).toBe(scrollbar);
    await user.click(resultRow('primary'));
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(resultRow('primary'));

    // Opening ShortcutsPopover from a keyboard-focused result row and clicking another result row swallows the click without switching rows or stranding focus.
    act(() => resultRow('primary').focus());
    fireEvent.keyDown(resultRow('primary'), { key: 'k', code: 'KeyK', metaKey: true });
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
    await user.click(resultRow('secondary'));
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(resultRow('secondary').dataset.selected).toBeUndefined();
    expect(document.activeElement).toBe(resultRow('primary'));
  });

  it('re-triggers sr-only live announcements on consecutive identical copies within the 1.6s window', async () => {
    await mount();
    await windowState({ translationPinned: true });
    await submitSelection('Consecutive announcement test');
    const liveRegion = document.querySelector<HTMLElement>('.translation-panel > .sr-only[aria-live="polite"]')!;
    expect(liveRegion).toBeTruthy();

    // First copy announces immediately.
    source().focus();
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(liveRegion.textContent).toBe('Copied to Clipboard');

    // Switching to secondary and copying again within 1.6s clears then re-populates the live region on next frame so VoiceOver re-announces.
    fireEvent.keyDown(source(), { key: 'ArrowDown' });
    expect(resultRow('secondary').dataset.selected).toBe('true');
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(liveRegion.textContent).toBe('');
    await flushFrames();
    expect(liveRegion.textContent).toBe('Copied to Clipboard');
  });

  it('unifies floating popover glass, compact single-highlight dropdowns, and read-only shortcuts popover styling', async () => {
    const styles = readFileSync('src/styles.css', 'utf8');
    // Shared floating panel uses concentric 10px radius and lighter glass/border tokens.
    expect(styles).toMatch(/\.floating-panel\s*\{[^}]*border-radius:\s*10px;[^}]*backdrop-filter:\s*blur\(28px\)\s+saturate\(160%\)/);
    // Language/engine dropdown aligns with compact 29px / 12px menu density, 1.5 stroke icons, and symmetric spacing when unsearchable.
    expect(styles).toMatch(/\.language-search\s*\{[^}]*height:\s*30px/);
    expect(styles).toMatch(/\.language-search::after\s*\{[^}]*background:\s*var\(--divider-subtle-gradient-x\)/);
    expect(styles).toMatch(/--divider-subtle-gradient-x:\s*linear-gradient\(to right,/);
    expect(styles).toMatch(/\.language-search svg\s*\{[^}]*stroke-width:\s*1\.5/);
    expect(styles).toMatch(/\.language-search \+ \.language-options\s*\{\s*margin-top:\s*4px;\s*\}/);
    expect(styles).not.toMatch(/^\s*\.language-options\s*\{[^}]*margin-top:\s*4px/m);
    expect(styles).toMatch(/\.language-options button\s*\{[^}]*min-height:\s*29px;[^}]*font-size:\s*12px;[^}]*border-radius:\s*6px/);
    expect(styles).toMatch(/\.language-options button svg\s*\{[^}]*stroke-width:\s*1\.5/);
    expect(styles).toMatch(/\.language-options button:not\(\[data-active=true\]\):hover:not\(:disabled\)\s*\{\s*background:\s*transparent;\s*\}/);
    // Shortcuts popover declares its own --history-secondary token, drops misleading row hover background, and uses borderless square monospace keycaps.
    expect(styles).toMatch(/\.history-shortcuts-panel\s*\{[^}]*--history-label:\s*hsl\(var\(--foreground\)\);[^}]*--history-secondary:\s*hsl\(var\(--muted-foreground\)\)/);
    expect(styles).not.toMatch(/\.history-shortcuts-row:hover/);
    expect(styles).toMatch(/\.history-shortcut-keycap\s*\{[^}]*min-width:\s*20px;[^}]*height:\s*20px;[^}]*border:\s*0;[^}]*border-radius:\s*5px;[^}]*background:\s*var\(--keycap-bg\);[^}]*color:\s*var\(--keycap-color\);[^}]*font-family:\s*var\(--keycap-font\)/);
    expect(styles).toMatch(/\.keycaps kbd\s*\{[^}]*min-width:\s*22px;[^}]*height:\s*22px;[^}]*border:\s*0;[^}]*border-radius:\s*5\.5px;[^}]*background:\s*var\(--keycap-bg\);[^}]*color:\s*var\(--keycap-color\);[^}]*font-family:\s*var\(--keycap-font\)/);
    expect(styles).not.toMatch(/\.history-shortcut-keycap\s*\{[^}]*box-shadow:/);

    const user = userEvent.setup();
    await mount();
    await submitSelection('Dropdown pointer test');
    fireEvent.click(resultRow('source'));

    // Searchable source dropdown: real pointer movement transfers single data-active highlight without stealing combobox focus or ignoring window-moving guard.
    await user.click(detailLangButton());
    const sourceDialog = screen.getByRole('dialog', { name: 'Source language' });
    const combobox = within(sourceDialog).getByRole('combobox');
    const autoOption = within(sourceDialog).getByRole('option', { name: 'Auto-Detect' });
    const englishOption = within(sourceDialog).getByRole('option', { name: 'English' });
    const frenchOption = within(sourceDialog).getByRole('option', { name: 'French' });
    expect(autoOption.dataset.active).toBe('true');
    expect(autoOption.getAttribute('aria-selected')).toBe('true');
    expect(sourceDialog.querySelectorAll('[data-active="true"]')).toHaveLength(1);

    // Pointer movement onto English transfers single highlight while Auto-Detect keeps aria-selected="true" (checkmark only).
    fireEvent.pointerMove(englishOption, { clientX: 90, clientY: 140 });
    expect(englishOption.dataset.active).toBe('true');
    expect(autoOption.dataset.active).toBe('false');
    expect(autoOption.getAttribute('aria-selected')).toBe('true');
    expect(sourceDialog.querySelectorAll('[data-active="true"]')).toHaveLength(1);
    expect(document.activeElement).toBe(combobox);

    // Same coordinates or active window move guard do not steal highlight from keyboard navigation.
    fireEvent.keyDown(combobox, { key: 'ArrowDown' });
    const afterArrow = sourceDialog.querySelector<HTMLElement>('[data-active="true"]')!;
    fireEvent.pointerMove(englishOption, { clientX: 90, clientY: 140 });
    expect(sourceDialog.querySelector<HTMLElement>('[data-active="true"]')).toBe(afterArrow);
    document.documentElement.dataset.windowMoving = 'true';
    try {
      fireEvent.pointerMove(frenchOption, { clientX: 120, clientY: 180 });
      expect(sourceDialog.querySelector<HTMLElement>('[data-active="true"]')).toBe(afterArrow);
    } finally {
      delete document.documentElement.dataset.windowMoving;
    }

    // Close source dropdown via Escape and verify unsearchable engine dropdown keeps single highlight + synced focus without scroll mask.
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).toBeNull();

    const engineTrigger = engineButton();
    await user.click(engineTrigger);
    const engineDialog = screen.getByRole('dialog', { name: 'Translation Service' });
    const engineList = within(engineDialog).getByRole('listbox');
    expect(engineDialog.querySelector('.language-search')).toBeNull();
    expect(engineList.dataset.scrollable).toBeUndefined();
    const edgeOption = within(engineDialog).getByRole('option', { name: 'Microsoft Translate' });
    const googleOption = within(engineDialog).getByRole('option', { name: 'Google Translate' });
    expect(edgeOption.dataset.active).toBe('true');
    expect(document.activeElement).toBe(edgeOption);

    fireEvent.pointerMove(googleOption, { clientX: 60, clientY: 220 });
    expect(googleOption.dataset.active).toBe('true');
    expect(edgeOption.dataset.active).toBe('false');
    expect(engineDialog.querySelectorAll('[data-active="true"]')).toHaveLength(1);
    expect(document.activeElement).toBe(googleOption);
  });

  it('caps previewSingleLine work for 99k drafts, memoizes rows across selection changes, and resets action-done via draftRevision (RC-02)', async () => {
    await mount();
    vi.useFakeTimers();
    const originalReplace = String.prototype.replace;
    const previewCalls: number[] = [];
    const replaceSpy = vi.spyOn(String.prototype, 'replace').mockImplementation(function (
      this: string,
      searchValue: Parameters<typeof originalReplace>[0],
      replaceValue: Parameters<typeof originalReplace>[1],
    ) {
      if (searchValue instanceof RegExp && searchValue.source === '\\s{2,}') {
        previewCalls.push(this.length);
      }
      return originalReplace.call(this, searchValue, replaceValue);
    });
    try {
      const largeDraft = `${'word  '.repeat(16_500)}tail`;
      expect(largeDraft.length).toBe(99_004);

      // Typing during debounce (!showResultsBody) stays idle and skips previewSingleLine completely.
      fireEvent.change(source(), { target: { value: largeDraft } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('empty');
      expect(previewCalls).toHaveLength(0);

      // Completing translation computes bounded previews and keeps source preview formatted.
      previewCalls.length = 0;
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(previewCalls.every((len) => len <= 256)).toBe(true);
      expect(resultRow('source').querySelector('.translation-result-preview')?.textContent).toMatch(/^word word /);

      // Switching selected row / action-done state re-renders without recomputing previewSingleLine.
      previewCalls.length = 0;
      fireEvent.keyDown(source(), { key: 'ArrowDown' });
      expect(resultRow('secondary').dataset.selected).toBe('true');
      fireEvent.keyDown(source(), { key: 'ArrowUp' });
      expect(resultRow('primary').dataset.selected).toBe('true');
      expect(previewCalls).toHaveLength(0);

      // Copy locks via useActionDone, and editing the large draft resets the lock via draftRevision without previewSingleLine calls.
      source().setSelectionRange(0, 0);
      await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
      expect(calls('translation_copy')).toHaveLength(1);
      expect(previewCalls).toHaveLength(0);
      await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
      expect(calls('translation_copy')).toHaveLength(1);

      const prevLargeInvoke = bridge.invoke.getMockImplementation()!;
      const pendingLargeResolvers: Array<() => void> = [];
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'translation_run') {
          return new Promise((resolve) => {
            pendingLargeResolvers.push(() => { void Promise.resolve(prevLargeInvoke(name, args)).then(resolve); });
          });
        }
        return prevLargeInvoke(name, args);
      });
      fireEvent.change(source(), { target: { value: `${largeDraft}?` } });
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(resultRow('primary').dataset.pending).toBeUndefined();
      expect(document.querySelector('.translation-detail-skeleton')).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(450); });
      expect(resultRow('primary').dataset.pending).toBe('true');
      expect(document.querySelector<HTMLElement>('.translation-detail-skeleton')?.dataset.state).toBe('loading');
      expect(previewCalls.every((len) => len <= 256)).toBe(true);
      await act(async () => {
        for (const finish of pendingLargeResolvers) finish();
      });
      bridge.invoke.mockImplementation(prevLargeInvoke);

      // Complete again and confirm draftRevision reset the action-done lock cleanly, then hide window and re-render.
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      source().setSelectionRange(0, 0);
      await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
      expect(calls('translation_copy')).toHaveLength(2);

      previewCalls.length = 0;
      await windowState({ standaloneTranslationVisible: false });
      await emit('locale_changed', 'zh-CN');
      expect(previewCalls).toHaveLength(0);
    } finally {
      replaceSpy.mockRestore();
      vi.useRealTimers();
    }
  });

  it('caches font and paddingLeft at source drag start instead of calling getComputedStyle per rAF tick (AP-12)', async () => {
    await mount();
    const text = 'a'.repeat(80);
    fireEvent.change(source(), { target: { value: text, selectionStart: text.length, selectionEnd: text.length } });
    const field = source();
    field.getBoundingClientRect = () => ({ x: 0, y: 0, left: 0, top: 0, right: 120, bottom: 30, width: 120, height: 30, toJSON() { return {}; } });
    Object.defineProperty(field, 'clientWidth', { configurable: true, value: 120 });
    Object.defineProperty(field, 'scrollWidth', { configurable: true, value: text.length * 6 });
    field.setSelectionRange(8, 8);

    const computedSpy = vi.spyOn(window, 'getComputedStyle');
    try {
      fireEvent.pointerDown(field, { button: 0, clientX: 60, pointerId: 1, detail: 1 });
      const callsAfterStart = computedSpy.mock.calls.filter(([el]) => el === field).length;
      expect(callsAfterStart).toBe(1);

      fireEvent.pointerMove(field, { clientX: 200, pointerId: 1 });
      await flushFrames();
      fireEvent.pointerMove(field, { clientX: 210, pointerId: 1 });
      await flushFrames();
      fireEvent.pointerMove(field, { clientX: -20, pointerId: 1 });
      await flushFrames();
      expect(computedSpy.mock.calls.filter(([el]) => el === field)).toHaveLength(1);

      fireEvent.pointerUp(field, { pointerId: 1, button: 0 });
    } finally {
      computedSpy.mockRestore();
    }
  });

  it('updates ShortcutsPopover scrollbar thumb imperatively via rAF without React state re-renders on scroll (AP-10)', async () => {
    await mount();
    fireEvent.click(shortcutsButton());
    const dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    const scroller = dialog.querySelector<HTMLElement>('.history-shortcuts-scroll')!;
    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 160 },
      scrollHeight: { configurable: true, value: 460 },
    });
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);

    const scrollbar = within(dialog).getByRole('scrollbar', { name: 'Scroll Shortcuts' });
    const thumb = scrollbar.querySelector<HTMLElement>('.history-scrollbar-thumb')!;
    const firstRow = dialog.querySelector('.history-shortcuts-row')!;

    scroller.scrollTop = 120;
    fireEvent.scroll(scroller);
    scroller.scrollTop = 180;
    fireEvent.scroll(scroller);
    await flushFrames();

    expect(scrollbar.getAttribute('aria-valuenow')).toBe('180');
    expect(thumb.style.transform).toContain('translateY(');
    expect(thumb.style.height).not.toBe('');
    expect(dialog.querySelector('.history-shortcuts-row')).toBe(firstRow);
  });

  it('renders Ctrl instead of Command in Translation ShortcutsPopover when primaryModifier is control (UX-17)', async () => {
    bridge.snapshot.capabilities = {
      ...bridge.snapshot.capabilities,
      platform: 'windows',
      primaryModifier: 'control',
      autoPaste: true,
      clipboardWrite: true,
    };
    await mount();
    fireEvent.click(shortcutsButton());
    const dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    const rows = Array.from(dialog.querySelectorAll<HTMLElement>('.history-shortcuts-row')).map((row) => ({
      label: row.querySelector('.history-shortcut-label')?.textContent,
      keys: Array.from(row.querySelectorAll('kbd')).map((el) => el.textContent),
    }));
    expect(rows).toContainEqual({ label: 'Paste', keys: ['↵'] });
    expect(rows).toContainEqual({ label: 'Copy', keys: ['Ctrl', 'C'] });
    expect(rows).toContainEqual({ label: 'Hide Window', keys: ['Esc'] });
    expect(rows).toContainEqual({ label: 'Switch Translation Service', keys: ['Shift', 'Tab'] });
    expect(rows).toContainEqual({ label: 'Switch Language', keys: ['Tab'] });
    expect(dialog.textContent).not.toContain('⌘');
  });

  it('opens a context menu with Paste, Copy, Switch Translation Service (⇧Tab), and Switch Language (Tab) on result rows only', async () => {
    await mount();
    await submitSelection('Right-click menu test');

    // Right-clicking source input or detail preview does not open the custom RecordMenu.
    fireEvent.contextMenu(source(), { clientX: 40, clientY: 20 });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    fireEvent.contextMenu(detailPanel().querySelector('.clipboard-detail-text')!, { clientX: 300, clientY: 120 });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();

    // Right-clicking an unselected result row selects it and shows Secondary-specific labels.
    fireEvent.contextMenu(resultRow('secondary'), { clientX: 80, clientY: 120 });
    expect(resultRow('secondary').dataset.selected).toBe('true');
    let menu = screen.getByRole('menu', { name: 'Actions' });
    expect(menu.style.width).toBe('280px');
    let items = within(menu).getAllByRole<HTMLButtonElement>('menuitem');
    expect(items.map((el) => el.querySelector('.record-menu-label')?.textContent)).toEqual([
      'Paste Secondary',
      'Copy Secondary',
      'Switch Translation Service',
      'Switch Secondary Language',
    ]);
    expect(within(menu).getAllByRole('separator')).toHaveLength(1);
    expect(items[0].disabled).toBe(false);
    expect(items[1].disabled).toBe(false);
    expect(items[2].disabled).toBe(false);
    expect(items[3].disabled).toBe(false);
    expect(items[2].querySelector('.record-shortcut-hint')?.textContent).toBe('⇧Tab');
    expect(items[3].querySelector('.record-shortcut-hint')?.textContent).toBe('Tab');

    // Clicking Paste invokes clipboard_text_paste for the right-clicked row and restores focus to that row.
    await act(async () => { fireEvent.click(items[0]); });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });
    expect(document.activeElement).toBe(resultRow('secondary'));

    // Reopening on Source shows Source-specific labels; Cmd+C inside the menu copies source, shows toast, and restores row focus.
    fireEvent.contextMenu(resultRow('source'), { clientX: 80, clientY: 160 });
    expect(resultRow('source').dataset.selected).toBe('true');
    menu = screen.getByRole('menu', { name: 'Actions' });
    expect(within(menu).getAllByRole<HTMLButtonElement>('menuitem').map((el) => el.querySelector('.record-menu-label')?.textContent)).toEqual([
      'Paste Source',
      'Copy Source',
      'Switch Translation Service',
      'Switch Source Language',
    ]);
    await act(async () => { fireEvent.keyDown(within(menu).getByRole('menuitem', { name: /Copy Source/ }), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'source', sourceText: 'Right-click menu test' });
    expect(toolbarCopyButton().classList.contains('record-copied')).toBe(true);
    expect(document.querySelector('.clipboard-feedback-toast')).toBeNull();
    expect(document.activeElement).toBe(resultRow('source'));
    expect(calls('window_hide')).toHaveLength(0);

    // Clicking Switch Translation Service in the menu opens the engine dropdown; Escape restores focus to the active result row.
    fireEvent.contextMenu(resultRow('secondary'), { clientX: 80, clientY: 120 });
    menu = screen.getByRole('menu', { name: 'Actions' });
    fireEvent.click(within(menu).getByRole('menuitem', { name: /Switch Translation Service/ }));
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    const engineDialog = screen.getByRole('dialog', { name: 'Translation Service' });
    fireEvent.keyDown(engineDialog, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(document.activeElement).toBe(resultRow('secondary'));

    // Pressing Shift+Tab while context menu is open triggers Switch Translation Service directly, and Shift+Tab closes it back to the row.
    fireEvent.contextMenu(resultRow('secondary'), { clientX: 80, clientY: 120 });
    menu = screen.getByRole('menu', { name: 'Actions' });
    fireEvent.keyDown(within(menu).getAllByRole('menuitem')[0], { key: 'Tab', code: 'Tab', shiftKey: true });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Translation Service' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('dialog', { name: 'Translation Service' }), { key: 'Tab', code: 'Tab', shiftKey: true });
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(document.activeElement).toBe(resultRow('secondary'));

    // Clicking Switch Language or pressing Tab inside the menu opens the language picker for the right-clicked item.
    fireEvent.contextMenu(resultRow('secondary'), { clientX: 80, clientY: 120 });
    menu = screen.getByRole('menu', { name: 'Actions' });
    fireEvent.click(within(menu).getByRole('menuitem', { name: /Switch Secondary Language/ }));
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Secondary language' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('dialog', { name: 'Secondary language' }), { key: 'Escape' });
    expect(document.activeElement).toBe(resultRow('secondary'));

    fireEvent.contextMenu(resultRow('source'), { clientX: 80, clientY: 160 });
    menu = screen.getByRole('menu', { name: 'Actions' });
    fireEvent.keyDown(within(menu).getAllByRole('menuitem')[0], { key: 'Tab', code: 'Tab' });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Source language' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('dialog', { name: 'Source language' }), { key: 'Escape' });
    expect(document.activeElement).toBe(resultRow('source'));

    // Pressing Escape inside the menu on Primary shows Primary-specific labels and restores focus without hiding the window.
    fireEvent.contextMenu(resultRow('primary'), { clientX: 80, clientY: 90 });
    menu = screen.getByRole('menu', { name: 'Actions' });
    expect(within(menu).getAllByRole<HTMLButtonElement>('menuitem').map((el) => el.querySelector('.record-menu-label')?.textContent)).toEqual([
      'Paste Primary',
      'Copy Primary',
      'Switch Translation Service',
      'Switch Primary Language',
    ]);
    fireEvent.keyDown(menu, { key: 'Escape' });
    expect(screen.queryByRole('menu', { name: 'Actions' })).toBeNull();
    expect(document.activeElement).toBe(resultRow('primary'));
    expect(calls('window_hide')).toHaveLength(0);

    // Simplified Chinese locale renders per-item labels for Primary, Secondary, and Original.
    await emit('locale_changed', 'zh-CN');
    for (const [item, expectedLabels] of [
      ['primary', ['粘贴首选译文', '复制首选译文', '切换翻译服务', '切换首选语言']],
      ['secondary', ['粘贴次选译文', '复制次选译文', '切换翻译服务', '切换次选语言']],
      ['source', ['粘贴原文', '复制原文', '切换翻译服务', '切换源语言']],
    ] as const) {
      fireEvent.contextMenu(resultRow(item), { clientX: 80, clientY: 100 });
      menu = screen.getByRole('menu', { name: '操作' });
      expect(within(menu).getAllByRole<HTMLButtonElement>('menuitem').map((el) => el.querySelector('.record-menu-label')?.textContent)).toEqual([...expectedLabels]);
      fireEvent.keyDown(menu, { key: 'Escape' });
    }
    await emit('locale_changed', 'en');

    // When autoPaste is unavailable, Paste is disabled while Copy, Switch Translation Service, and Switch Language remain enabled.
    cleanup();
    bridge.snapshot.capabilities = { ...bridge.snapshot.capabilities, autoPaste: false };
    await mount();
    await submitSelection('No auto paste menu test');
    fireEvent.contextMenu(resultRow('primary'), { clientX: 80, clientY: 90 });
    menu = screen.getByRole('menu', { name: 'Actions' });
    items = within(menu).getAllByRole<HTMLButtonElement>('menuitem');
    expect(items[0].disabled).toBe(true);
    expect(items[1].disabled).toBe(false);
    expect(items[2].disabled).toBe(false);
    expect(items[3].disabled).toBe(false);
    fireEvent.keyDown(menu, { key: 'Escape' });
  });

  it('locks Tab/Shift+Tab popups to translation result rows, ignores Tab/Shift+Tab in blank state, and shows copy feedback toast on success and failure', async () => {
    await mount();

    // Blank state: Tab and Shift+Tab stay no-op with focus preserved in source input (no dropdown triggers in empty state).
    expect(document.activeElement).toBe(source());
    const tabAllowed = fireEvent.keyDown(source(), { key: 'Tab', code: 'Tab' });
    expect(tabAllowed).toBe(false);
    expect(screen.queryByRole('dialog', { name: 'Source language' })).toBeNull();
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(document.activeElement).toBe(source());

    const shiftTabAllowed = fireEvent.keyDown(source(), { key: 'Tab', code: 'Tab', shiftKey: true });
    expect(shiftTabAllowed).toBe(false);
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(document.activeElement).toBe(source());

    // With selection results, focus lands on primary result row and stays on the active row across Tab, Shift+Tab, Cmd+P, and Cmd+K.
    await submitSelection('Keyboard lock test');
    expect(document.activeElement).toBe(resultRow('primary'));

    // Header/footer controls are excluded from Tab order.
    expect(screen.getByRole('button', { name: 'Clear Input' }).tabIndex).toBe(-1);
    expect(screen.getByRole('button', { name: 'Pin window' }).tabIndex).toBe(-1);
    expect(engineButton().tabIndex).toBe(-1);
    expect(detailLangButton().tabIndex).toBe(-1);
    expect(shortcutsButton().tabIndex).toBe(-1);

    // Legacy Cmd+O no longer opens the language picker.
    fireEvent.keyDown(resultRow('primary'), { key: 'o', code: 'KeyO', metaKey: true });
    expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
    expect(document.activeElement).toBe(resultRow('primary'));

    // Shift+Tab opens engine dropdown, choosing Google Translate returns focus to primary row once results render.
    fireEvent.keyDown(resultRow('primary'), { key: 'Tab', code: 'Tab', shiftKey: true });
    const engineDialog = screen.getByRole('dialog', { name: 'Translation Service' });
    fireEvent.click(within(engineDialog).getByRole('option', { name: 'Google Translate' }));
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(resultRow('primary')));

    // Move to secondary row: Tab opens Secondary language dropdown, Shift+Tab switches directly to engine dropdown,
    // Tab switches back to language dropdown, and Tab closes it back to secondary row.
    fireEvent.keyDown(resultRow('primary'), { key: 'ArrowDown' });
    expect(document.activeElement).toBe(resultRow('secondary'));
    fireEvent.keyDown(resultRow('secondary'), { key: 'Tab', code: 'Tab' });
    expect(screen.getByRole('dialog', { name: 'Secondary language' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Tab', code: 'Tab', shiftKey: true });
    expect(screen.queryByRole('dialog', { name: 'Secondary language' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Translation Service' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Tab', code: 'Tab' });
    expect(screen.queryByRole('dialog', { name: 'Translation Service' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'Secondary language' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Tab', code: 'Tab' });
    expect(screen.queryByRole('dialog', { name: 'Secondary language' })).toBeNull();
    expect(document.activeElement).toBe(resultRow('secondary'));

    // Cmd+P keeps focus on secondary row; Cmd+F explicitly focuses source input.
    fireEvent.keyDown(resultRow('secondary'), { key: 'p', code: 'KeyP', metaKey: true });
    expect(document.activeElement).toBe(resultRow('secondary'));
    fireEvent.keyDown(resultRow('secondary'), { key: 'f', code: 'KeyF', metaKey: true });
    expect(document.activeElement).toBe(source());

    // Return to secondary row; copy failure displays error feedback toast, and hiding standalone window clears any active feedback toast.
    fireEvent.click(resultRow('secondary'));
    expect(document.activeElement).toBe(resultRow('secondary'));
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy' ? Promise.reject('copy_error') : prevInvoke(name, args));
    try {
      await act(async () => {
        fireEvent.keyDown(resultRow('secondary'), { key: 'c', code: 'KeyC', metaKey: true });
      });
      expect(document.querySelector('.clipboard-feedback-toast[data-feedback-kind="copyFailed"]')?.textContent).toBe('Copy failed');
      expect(document.activeElement).toBe(resultRow('secondary'));
    } finally {
      bridge.invoke.mockImplementation(prevInvoke);
    }
    await windowState({ standaloneTranslationVisible: false });
    expect(document.querySelector('.clipboard-feedback-toast')).toBeNull();
  });

  it('handles native WKWebView copy events when Cmd+C bypasses keydown, deduplicates keydown+copy, and preserves partial text selection copy', async () => {
    await mount();
    await submitSelection('Native copy event test');
    expect(document.activeElement).toBe(resultRow('primary'));

    // Native copy event directly on a focused result row (macOS WKWebView Edit -> Copy path) copies and shows toast.
    await act(async () => {
      const copyEvent = new Event('copy', { bubbles: true, cancelable: true });
      resultRow('primary').dispatchEvent(copyEvent);
    });
    expect(calls('translation_copy')).toHaveLength(1);
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });
    expect(toolbarCopyButton().classList.contains('record-copied')).toBe(true);
    expect(document.querySelector('.clipboard-feedback-toast')).toBeNull();
    expect(document.activeElement).toBe(resultRow('primary'));

    // Keydown Cmd+C followed synchronously by a copy event only invokes translation_copy once.
    fireEvent.keyDown(resultRow('primary'), { key: 'ArrowDown' });
    expect(document.activeElement).toBe(resultRow('secondary'));
    const countBeforeDedup = calls('translation_copy').length;
    await act(async () => {
      fireEvent.keyDown(resultRow('secondary'), { key: 'c', code: 'KeyC', metaKey: true });
      resultRow('secondary').dispatchEvent(new Event('copy', { bubbles: true, cancelable: true }));
    });
    expect(calls('translation_copy')).toHaveLength(countBeforeDedup + 1);
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });

    // Native copy event while source input has an active text selection is not intercepted.
    const countBeforeSelection = calls('translation_copy').length;
    source().focus();
    source().setSelectionRange(0, 6);
    const selectionCopy = new Event('copy', { bubbles: true, cancelable: true });
    source().dispatchEvent(selectionCopy);
    expect(selectionCopy.defaultPrevented).toBe(false);
    expect(calls('translation_copy')).toHaveLength(countBeforeSelection);
  });

  it('suppresses swatch hover/active scaling under prefers-reduced-motion: reduce (AP-18, UX-16)', () => {
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsReduced = settingsCss.split('@media (prefers-reduced-motion: reduce)').slice(1).join('\n');
    expect(settingsReduced).toContain('.theme-gallery-card');
    expect(settingsReduced).toContain('transform: none;');
    const stylesReduced = stylesCss.split('@media (prefers-reduced-motion: reduce)')[1];
    expect(stylesReduced).toContain('animation: none !important;');
    expect(stylesReduced).toContain('.copy-success { transform: none; }');
  });

  it('supports screenshot translation mode: editable input, HH:mm:ss Image row, Space zoom, copy/paste, last-write-wins OCR, and clear exit', async () => {
    await mount();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const capturedAt = new Date(2026, 11, 8, 15, 42, 8).getTime();
      const original = bridge.invoke.getMockImplementation()!;
      let pendingSelection: Record<string, unknown> | null = {
        text: '',
        error: null,
        presentationId: 101,
        screenshot: { id: 'shot-1', width: 1280, height: 720, sizeBytes: 151_552, capturedAtMs: capturedAt, ocrStatus: 'pending' },
      };
      bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
        if (name === 'selection_take') {
          const next = pendingSelection;
          pendingSelection = null;
          return next;
        }
        return original(name, args);
      });

      await act(async () => {
        emit('selection_ready', undefined);
      });
      // While OCR is pending, unified centered loading animation is shown and top input remains focusable/editable.
      await waitFor(() => expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading'));
      expect(document.querySelector('.translation-empty-art')).toBeTruthy();
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Recognizing image text…');

      const inputEl = source();
      expect(inputEl.disabled).toBe(false);
      expect(inputEl.value).toBe('');
      expect(inputEl.getAttribute('placeholder')).toBe('Type to translate');
      fireEvent.keyDown(document.body, { key: 'f', code: 'KeyF', metaKey: true });
      expect(document.activeElement).toBe(inputEl);

      // When OCR returns while input is untouched, it populates the input and translates automatically.
      await act(async () => {
        emit('translation_screenshot_ocr_ready', { id: 'shot-1', status: 'ready', text: 'Recognized OCR text' });
      });
      await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(4));
      expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Recognized OCR text' });
      expect(inputEl.value).toBe('Recognized OCR text');

      // 4th row below Source shows image dimensions and Image tag.
      const imageRow = document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')!;
      expect(imageRow).toBeTruthy();
      const imagePreview = imageRow.querySelector<HTMLElement>('.translation-result-preview')!;
      expect(imagePreview.textContent).toBe('1280 × 720');
      expect(imagePreview.hasAttribute('data-tooltip')).toBe(false);
      fireEvent.mouseOver(imagePreview);
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.mouseOut(imagePreview);
      expect(imageRow.querySelector('.translation-result-lang')?.textContent).toBe('Image');

      // User editing OCR text afterwards overwrites OCR, keeps two-column layout with Image row live and local loading once debounce ends.
      const prevOcrInvoke = bridge.invoke.getMockImplementation()!;
      const pendingOcrResolvers: Array<() => void> = [];
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'translation_run') {
          return new Promise((resolve) => {
            pendingOcrResolvers.push(() => { void Promise.resolve(prevOcrInvoke(name, args)).then(resolve); });
          });
        }
        return prevOcrInvoke(name, args);
      });
      fireEvent.change(inputEl, { target: { value: 'Edited OCR text' } });
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(resultRow('primary').dataset.pending).toBeUndefined();
      await act(async () => { await vi.advanceTimersByTimeAsync(450); });
      expect(resultRow('primary').dataset.pending).toBe('true');
      expect(document.querySelector<HTMLElement>('.translation-detail-skeleton')?.dataset.state).toBe('loading');
      expect(document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')).toBeTruthy();
      await act(async () => {
        for (const finish of pendingOcrResolvers) finish();
      });
      bridge.invoke.mockImplementation(prevOcrInvoke);
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(4));
      expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ text: 'Edited OCR text' });
      const imageRowAfterEdit = document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')!;
      expect(imageRowAfterEdit).toBeTruthy();

      // Original row displays the edited text in detail pane and does not render the image Zoom toolbar button.
      fireEvent.click(resultRow('source'));
      expect(document.querySelector('.clipboard-detail-text')?.textContent).toBe('Edited OCR text');
      expect(detailToolbar().querySelector('[data-action="zoom"]')).toBeNull();

      // Selecting Image row renders the screenshot preview, hides service & language dropdowns, places Zoom immediately left of Paste/Copy, shows dimensions · size at bottom-left, and supports Paste/Copy + Space/click zoom.
      fireEvent.click(imageRowAfterEdit);
      expect(document.activeElement).toBe(imageRowAfterEdit);
      expect(detailToolbar().querySelector('[data-action="engine"]')).toBeNull();
      expect(detailToolbar().querySelector('[data-action="language"]')).toBeNull();
      const rightActions = Array.from(detailToolbar().querySelectorAll<HTMLButtonElement>('.translation-detail-toolbar-right > button'));
      expect(rightActions.map((btn) => btn.dataset.action)).toEqual(['zoom', 'paste', 'copy']);
      const toolbarZoomBtn = rightActions[0];
      expect(toolbarZoomBtn.disabled).toBe(false);
      expect(toolbarCopyButton().disabled).toBe(false);
      expect(toolbarPasteButton().disabled).toBe(false);
      expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('1280×720 · 148 KB');
      const previewZoomBtn = document.querySelector<HTMLButtonElement>('.translation-screenshot-trigger')!;
      expect(previewZoomBtn.querySelector('img')?.getAttribute('src')).toBe('nami-media://localhost/translation-screenshot/shot-1');

      // Pressing Space on the focused Image row triggers zoom.
      await act(async () => {
        fireEvent.keyDown(imageRowAfterEdit, { key: ' ', code: 'Space' });
      });
      await waitFor(() => expect(calls('translation_screenshot_enlarge')).toHaveLength(1));
      expect(calls('translation_screenshot_enlarge')[0]?.[1]).toEqual({ screenshotId: 'shot-1' });

      // Pressing Space inside the text input must NOT trigger screenshot zoom.
      inputEl.focus();
      fireEvent.keyDown(inputEl, { key: ' ', code: 'Space' });
      expect(calls('translation_screenshot_enlarge')).toHaveLength(1);

      // Clicking the preview image and the toolbar Zoom button both trigger zoom.
      fireEvent.click(previewZoomBtn);
      await waitFor(() => expect(calls('translation_screenshot_enlarge')).toHaveLength(2));
      fireEvent.click(toolbarZoomBtn);
      await waitFor(() => expect(calls('translation_screenshot_enlarge')).toHaveLength(3));

      // Cmd+C copies image, Enter pastes image.
      await act(async () => {
        fireEvent.keyDown(imageRowAfterEdit, { key: 'c', code: 'KeyC', metaKey: true });
      });
      expect(calls('translation_screenshot_copy')).toHaveLength(1);
      expect(calls('translation_screenshot_copy')[0]?.[1]).toEqual({ screenshotId: 'shot-1' });
      expect(document.querySelector('.clipboard-feedback-toast[data-feedback-kind="copied"]')).toBeNull();
      expect(toolbarCopyButton().classList.contains('record-copied')).toBe(true);

      await act(async () => {
        fireEvent.keyDown(imageRowAfterEdit, { key: 'Enter', code: 'Enter' });
      });
      expect(calls('translation_screenshot_paste')).toHaveLength(1);
      expect(calls('translation_screenshot_paste')[0]?.[1]).toEqual({ screenshotId: 'shot-1' });

      // Right-click menu on Image row offers Paste Image, Copy Image, and Zoom with Space shortcut hint.
      fireEvent.contextMenu(imageRowAfterEdit, { clientX: 40, clientY: 60 });
      expect(screen.getByRole('menuitem', { name: /Paste Image/ })).toBeTruthy();
      expect(screen.getByRole('menuitem', { name: /Copy Image/ })).toBeTruthy();
      const zoomMenuItem = screen.getByRole('menuitem', { name: /Enlarge/ });
      expect(zoomMenuItem).toBeTruthy();
      expect(zoomMenuItem.textContent).toContain('Space');

      // Clicking clear (×) exits screenshot mode, invokes translation_screenshot_clear, and focuses empty input.
      fireEvent.click(screen.getByRole('button', { name: 'Clear Input' }));
      await waitFor(() => expect(calls('translation_screenshot_clear')).toHaveLength(1));
      expect(source().disabled).toBe(false);
      expect(source().value).toBe('');
      expect(document.querySelector('.translation-result-row[data-item="image"]')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('displays concise centered No text status on OCR empty and follows focus retention vs cross-mode reset rules', async () => {
    await mount();
    const original = bridge.invoke.getMockImplementation()!;
    let pendingSelection: Record<string, unknown> | null = {
      text: '',
      error: null,
      presentationId: 202,
      screenshot: { id: 'shot-empty', width: 640, height: 480, capturedAtMs: new Date(2026, 11, 8, 9, 5, 3).getTime(), ocrStatus: 'pending' },
    };
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'selection_take') {
        const next = pendingSelection;
        pendingSelection = null;
        return next;
      }
      return original(name, args);
    });

    await act(async () => {
      emit('selection_ready', undefined);
    });
    await waitFor(() => expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading'));

    await act(async () => {
      emit('translation_screenshot_ocr_ready', { id: 'shot-empty', status: 'empty' });
    });
    await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(4));
    // Fresh screenshot stays on primary translation (does not jump to Image), renders '-' in rows and full centered sentence in detail pane.
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(calls('translation_run')).toHaveLength(0);
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('—');
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('—');
    expect(resultRow('source').querySelector('.translation-result-preview')?.textContent).toBe('—');
    expect(resultRow('primary').dataset.muted).toBe('true');
    const centeredStatus = document.querySelector('.translation-detail .translation-status');
    expect(centeredStatus).toBeTruthy();
    expect(centeredStatus?.textContent).toBe('No text recognized in the image');

    // Selecting source then re-triggering screenshot while window stays visible resets focus to the first visible item.
    fireEvent.click(resultRow('source'));
    expect(resultRow('source').dataset.selected).toBe('true');
    pendingSelection = {
      text: '',
      error: null,
      presentationId: 203,
      screenshot: { id: 'shot-second', width: 800, height: 600, capturedAtMs: new Date(2026, 11, 8, 9, 6, 4).getTime(), ocrStatus: 'pending' },
    };
    await act(async () => {
      emit('selection_ready', undefined);
    });
    expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
    await act(async () => {
      emit('translation_screenshot_ocr_ready', { id: 'shot-second', status: 'empty' });
    });
    await waitFor(() => expect(resultRow('primary').dataset.selected).toBe('true'));

    // Unpinned hide followed by a new screenshot resets focus back to primary.
    await windowState({ standaloneTranslationVisible: false });
    await windowState({ standaloneTranslationVisible: true });
    pendingSelection = {
      text: '',
      error: null,
      presentationId: 204,
      screenshot: { id: 'shot-unpinned', width: 800, height: 600, capturedAtMs: new Date(2026, 11, 8, 9, 7, 5).getTime(), ocrStatus: 'pending' },
    };
    await act(async () => {
      emit('selection_ready', undefined);
    });
    await act(async () => {
      emit('translation_screenshot_ocr_ready', { id: 'shot-unpinned', status: 'empty' });
    });
    await waitFor(() => expect(resultRow('primary').dataset.selected).toBe('true'));

    // Cross-mode transition: screenshot (focused on image) -> text selection resets focus to primary.
    fireEvent.click(document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')!);
    expect(document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')!.dataset.selected).toBe('true');
    pendingSelection = {
      text: 'Selected text after screenshot',
      error: null,
      presentationId: 205,
      screenshot: null,
    };
    await act(async () => {
      emit('selection_ready', undefined);
    });
    await waitFor(() => expect(resultRow('primary').dataset.selected).toBe('true'));
    expect(document.querySelector('.translation-result-row[data-item="image"]')).toBeNull();

    // Cross-mode transition: text selection (focused on secondary) -> screenshot resets focus to primary.
    fireEvent.click(resultRow('secondary'));
    expect(resultRow('secondary').dataset.selected).toBe('true');
    pendingSelection = {
      text: '',
      error: null,
      presentationId: 206,
      screenshot: { id: 'shot-after-text', width: 640, height: 480, capturedAtMs: new Date(2026, 11, 8, 9, 8, 6).getTime(), ocrStatus: 'pending' },
    };
    await act(async () => {
      emit('selection_ready', undefined);
    });
    await act(async () => {
      emit('translation_screenshot_ocr_ready', { id: 'shot-after-text', status: 'empty' });
    });
    await waitFor(() => expect(resultRow('primary').dataset.selected).toBe('true'));
  });

  it('reuses cached translations across language/engine switches and swaps without re-OCR or redundant requests, and clears cache on reset/hide', async () => {
    const user = userEvent.setup();
    await mount();
    const original = bridge.invoke.getMockImplementation()!;
    let pendingSelection: unknown = {
      text: '',
      error: null,
      presentationId: 301,
      screenshot: {
        id: 'shot-reuse',
        width: 1920,
        height: 1080,
        sizeBytes: 2_306_867,
        capturedAtMs: new Date(2026, 11, 8, 10, 5, 9).getTime(),
        ocrStatus: 'pending',
      },
    };
    let resolveNextRun: ((resolve: (value: unknown) => void) => void) | null = null;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take') {
        const next = pendingSelection;
        pendingSelection = null;
        return Promise.resolve(next);
      }
      if (name === 'translation_run') {
        const req = args as { text: string; source: string; targets: string[]; retryEngine?: string };
        const engine = req.retryEngine ?? 'edge';
        if (resolveNextRun) {
          const resolver = resolveNextRun;
          resolveNextRun = null;
          return new Promise((resolve) => { resolver(resolve); });
        }
        return Promise.resolve({
          id: `${engine}:${req.targets.join(',')}`,
          text: req.text,
          sourceLanguage: 'en',
          translation: { requestedSource: req.source, engine, strategyVersion: 1, detections: [] },
          targetLanguages: req.targets,
          translations: req.targets.map((target) => `${engine}:${target}:${req.text}`),
        });
      }
      return original(name, args);
    });

    await act(async () => { emit('selection_ready', undefined); });
    await act(async () => {
      emit('translation_screenshot_ocr_ready', { id: 'shot-reuse', status: 'ready', text: 'Reuse me' });
    });
    await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(4));
    expect(calls('translation_run')).toHaveLength(1);
    const imageRow = document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')!;
    expect(imageRow.querySelector('.translation-result-preview')?.textContent).toBe('1920 × 1080');
    fireEvent.click(imageRow);
    expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('1920×1080 · 2.2 MB');
    fireEvent.click(resultRow('primary'));

    // Switch secondary language (zh-CN -> ja) while holding the request: primary, source, and image stay live and copyable; only secondary shows loading.
    let finishJa!: (value: unknown) => void;
    resolveNextRun = (resolve) => { finishJa = resolve; };
    fireEvent.click(resultRow('secondary'));
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'Japanese' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1]?.[1]).toMatchObject({ targets: ['ja'], lane: 'secondary' });
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('edge:en:Reuse me');
    expect(resultRow('secondary').dataset.pending).toBe('true');
    expect(document.querySelector<HTMLElement>('.translation-detail-skeleton')?.dataset.state).toBe('loading');
    expect(document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')).toBeTruthy();

    // Copying the unaffected primary row while secondary is loading succeeds without waiting for secondary.
    fireEvent.click(resultRow('primary'));
    expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('edge:en:Reuse me');
    await act(async () => { fireEvent.keyDown(resultRow('primary'), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });

    await act(async () => {
      finishJa({
        id: 'edge:ja',
        text: 'Reuse me',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['ja'],
        translations: ['edge:ja:Reuse me'],
      });
    });
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('edge:ja:Reuse me');

    // Switching secondary back to zh-CN hits the session cache with ZERO translation_run calls.
    fireEvent.click(resultRow('secondary'));
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'Chinese (Simplified)' }));
    expect(calls('translation_run')).toHaveLength(2);
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('edge:zh-CN:Reuse me');

    // Swapping primary & secondary hits session cache with ZERO translation_run calls and copies the swapped text accurately.
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'English' }));
    expect(calls('translation_run')).toHaveLength(2);
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('edge:zh-CN:Reuse me');
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('edge:en:Reuse me');
    fireEvent.click(resultRow('primary'));
    await act(async () => { fireEvent.keyDown(resultRow('primary'), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'edge:zh-CN:Reuse me' });

    // Switching engine to Google keeps Image row intact without re-OCR; switching back to Microsoft hits cache with ZERO calls.
    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('google:zh-CN:Reuse me');
    expect(document.querySelector<HTMLButtonElement>('.translation-result-row[data-item="image"]')).toBeTruthy();

    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    expect(calls('translation_run')).toHaveLength(3);
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('edge:zh-CN:Reuse me');

    // Clearing draft clears both frontend and backend session cache.
    await user.click(screen.getByRole('button', { name: 'Clear Input' }));
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'standalone', clearSession: true });
    expect(document.querySelector('.translation-result-row[data-item="image"]')).toBeNull();
  });

  it('supports Space retry on failed translations, unified failure row label, and Cmd+Delete clear input shortcut', async () => {
    const user = userEvent.setup();
    await mount();
    const original = bridge.invoke.getMockImplementation()!;
    let attempts = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        attempts += 1;
        if (attempts === 1) return Promise.reject('Upstream timeout');
        return Promise.resolve({
          id: 'retry-ok',
          text: 'Retry via space',
          sourceLanguage: 'en',
          translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
          targetLanguages: ['en', 'zh-CN'],
          translations: ['Retry via space', '空格重试成功'],
        });
      }
      return original(name, args);
    });

    await submitSelection('Retry via space');
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Upstream timeout'));
    expect(resultRow('primary').dataset.errored).toBe('true');
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Translation failed');
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('Translation failed');
    const retryHint = document.querySelector('.translation-retry-hint')!;
    expect(retryHint.textContent).toBe('ClickRetryor pressSpaceto retry');
    const spaceKeycap = retryHint.querySelector('kbd.translation-retry-keycap')!;
    expect(spaceKeycap.textContent).toBe('Space');

    // Pressing Space while focused in the text input must NOT trigger retry.
    source().focus();
    fireEvent.keyDown(source(), { key: ' ', code: 'Space' });
    expect(attempts).toBe(1);

    // Pressing Space while focused on the failed primary row retries primary cleanly.
    resultRow('primary').focus();
    fireEvent.keyDown(resultRow('primary'), { key: ' ', code: 'Space' });
    await waitFor(() => expect(attempts).toBe(2));
    await waitFor(() => expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Retry via space'));

    // Shortcuts popover lists Cmd+Backspace Clear input.
    await user.click(shortcutsButton());
    const popover = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(popover.textContent).toContain('Clear Input');
    expect(popover.textContent).toContain('⌫');
    fireEvent.keyDown(popover, { key: 'Escape' });

    // Cmd+Backspace clears input from result row focus and returns focus to the input.
    resultRow('primary').focus();
    fireEvent.keyDown(resultRow('primary'), { key: 'Backspace', code: 'Backspace', metaKey: true });
    expect(source().value).toBe('');
    expect(document.activeElement).toBe(source());
    expect(document.querySelector('.translation-empty')?.getAttribute('data-state')).toBe('empty');

    // Cmd+Delete also clears input when focused inside the input itself.
    fireEvent.change(source(), { target: { value: 'Clear from input' } });
    expect(source().value).toBe('Clear from input');
    fireEvent.keyDown(source(), { key: 'Delete', code: 'Delete', metaKey: true });
    expect(source().value).toBe('');
  });

  it('supports right detail toolbar Copy/Paste completion feedback, singular/Chinese character counts, and borderless layout styles', async () => {
    const styles = readFileSync('src/styles.css', 'utf8');
    expect(styles).not.toMatch(/\.translation-language-summary::before/);
    expect(styles).not.toMatch(/\.translation-detail-toolbar::after/);
    expect(styles).not.toMatch(/\.translation-detail-toolbar-sep/);

    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        return Promise.resolve({
          id: 'single-char',
          text: '🚀',
          sourceLanguage: 'fr',
          translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
          targetLanguages: ['en', 'zh-CN'],
          translations: ['A', '你好'],
        });
      }
      return original(name, args);
    });

    await mount();
    await submitSelection('🚀');

    // Singular Unicode scalar count in English (1 character for 'A' and 1 character for surrogate-pair emoji '🚀').
    expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('1 character');
    fireEvent.click(resultRow('source'));
    expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('1 character');
    fireEvent.click(resultRow('primary'));

    // Translation window buttons and labels omit hover tooltip bubbles and native titles while keeping localized aria-labels.
    const panel = document.querySelector<HTMLElement>('.translation-panel')!;
    expect(panel.querySelectorAll('[data-tooltip]')).toHaveLength(0);
    const panelButtons = Array.from(panel.querySelectorAll<HTMLButtonElement>('button:not([hidden]):not(:disabled)'));
    expect(panelButtons.length).toBeGreaterThanOrEqual(4);
    for (const button of panelButtons) {
      expect(button.getAttribute('title')).toBeNull();
      fireEvent.mouseOver(button);
      expect(screen.queryByRole('tooltip')).toBeNull();
    }
    expect(toolbarCopyButton().getAttribute('aria-label')).toBe('Copy primary translation');
    expect(toolbarPasteButton().getAttribute('aria-label')).toBe('Paste primary translation');

    // Clicking toolbar Copy button shows green checkmark completion state without duplicating toast.
    await act(async () => { fireEvent.click(toolbarCopyButton()); });
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });
    expect(toolbarCopyButton().classList.contains('record-copied')).toBe(true);
    expect(document.querySelector('.clipboard-feedback-toast')).toBeNull();

    // Clicking toolbar Paste button dispatches clipboard_text_paste and reflects completion state.
    await act(async () => { fireEvent.click(toolbarPasteButton()); });
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'A' });
    expect(toolbarPasteButton().classList.contains('record-copied')).toBe(true);

    // Simplified Chinese locale renders localized character count and labels.
    await emit('locale_changed', 'zh-CN');
    expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('1 字符');
    fireEvent.click(resultRow('secondary'));
    expect(detailFooter().querySelector('.translation-detail-meta')?.textContent).toBe('2 字符');
  });

  it('supports independent per-slot engine switching (3 distinct engines), Source global switch, manual no-fallback recovery, and unsupported-source preservation', async () => {
    const user = userEvent.setup();
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.appleLanguages = [
      { code: 'en', name: 'English', source: true, target: true },
      { code: 'zh-CN', name: 'Chinese (Simplified)', source: true, target: true },
      { code: 'ja', name: 'Japanese', source: true, target: true },
    ];
    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences.engine = 'edge';
    bridge.snapshot.translationPreferences.autoFallback = true;
    bridge.snapshot.translationPreferences.primaryLanguage = 'zh-CN';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'ja';

    let failPrimaryGoogle = false;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const req = args as { text: string; source: string; targets: string[]; retryEngine?: string; allowFallback?: boolean; lane?: string };
        const engine = req.retryEngine ?? bridge.snapshot.translationEngine;
        if (failPrimaryGoogle && engine === 'google' && req.lane === 'primary') {
          return Promise.reject('Google rate limited');
        }
        return Promise.resolve({
          id: `${engine}:${req.targets.join(',')}`,
          text: req.text,
          sourceLanguage: req.source === 'auto' ? 'en' : req.source,
          translation: { requestedSource: req.source, engine, strategyVersion: 1, detections: [] },
          targetLanguages: req.targets,
          translations: req.targets.map((target) => `${engine}:${target}:${req.text}`),
        });
      }
      return original(name, args);
    });

    await mount();
    await submitSelection('Independent engines');
    await waitFor(() => expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('edge:zh-CN:Independent engines'));
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('edge:ja:Independent engines');

    // 1. Switch Primary -> Google: only Primary runs with lane='primary', allowFallback=false.
    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('google:zh-CN:Independent engines'));
    expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Independent engines',
      source: 'auto',
      targets: ['zh-CN'],
      scope: 'standalone',
      lane: 'primary',
      retryEngine: 'google',
      allowFallback: false,
    });

    // 2. Switch Secondary -> Apple: only Secondary runs with lane='secondary', allowFallback=false.
    fireEvent.click(resultRow('secondary'));
    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Apple Translate' }));
    await waitFor(() => expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('apple:ja:Independent engines'));
    expect(calls('translation_run').at(-1)?.[1]).toEqual({
      text: 'Independent engines',
      source: 'auto',
      targets: ['ja'],
      scope: 'standalone',
      lane: 'secondary',
      retryEngine: 'apple',
      allowFallback: false,
    });

    // Verify all 3 roles display 3 distinct engines: Primary=Google, Secondary=Apple, Source=Microsoft.
    expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Apple Translate');
    fireEvent.click(resultRow('primary'));
    expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Google Translate');
    fireEvent.click(resultRow('source'));
    expect(engineButton().querySelector('.translation-detail-select-text')?.textContent).toBe('Microsoft Translate');

    // 3. Unlocked Source lists fallback union (includes Esperanto), whereas locked Apple Secondary lists only Apple languages.
    await user.click(detailLangButton());
    expect(screen.getByRole('option', { name: 'Esperanto' })).toBeTruthy();
    await user.keyboard('{Escape}');
    fireEvent.click(resultRow('secondary'));
    await user.click(detailLangButton());
    expect(screen.queryByRole('option', { name: 'Esperanto' })).toBeNull();
    await user.keyboard('{Escape}');

    // 4. Switch engine on Source -> Google switches all 3; Primary hits cache while Secondary fetches google:ja.
    fireEvent.click(resultRow('source'));
    const runsBeforeSourceSwitch = calls('translation_run').length;
    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(runsBeforeSourceSwitch + 1));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({
      targets: ['ja'],
      lane: 'secondary',
      retryEngine: 'google',
      allowFallback: false,
    });
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('google:zh-CN:Independent engines');
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('google:ja:Independent engines');

    // 5. Manual switch failure when autoFallback=true does NOT fall back and offers Retry + Retry with other services.
    failPrimaryGoogle = true;
    fireEvent.click(resultRow('primary'));
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Google rate limited'));
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();

    // 6. Switching engine to Apple with unsupported source language ('lzh') preserves source and offers Auto-Detect + switch service.
    failPrimaryGoogle = false;
    fireEvent.click(resultRow('source'));
    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    await waitFor(() => expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('edge:fr:Independent engines'));
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'Chinese (Literary)' }));
    await waitFor(() => expect(summaryPills('source').textContent).toBe('Chinese (Literary)'));

    fireEvent.click(resultRow('primary'));
    await user.click(engineButton());
    await user.click(screen.getByRole('option', { name: 'Apple Translate' }));
    expect(summaryPills('source').textContent).toBe('Chinese (Literary)');
    expect(screen.getByRole('status').textContent).toContain('does not support this source language');
    expect(screen.getByRole('button', { name: 'Switch to Auto-Detect' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();

    // Hiding standalone window releases cache and clears backend session.
    await windowState({ standaloneTranslationVisible: false });
    expect(calls('translation_cancel').at(-1)?.[1]).toEqual({ scope: 'standalone', clearSession: true });
  });

  it('keeps shared .clipboard-detail-text base styles in styles.css, auto-focuses Secondary when source matches Primary, and closes ShortcutsPopover on Tab / input click', async () => {
    const stylesOnly = document.createElement('style');
    stylesOnly.textContent = readFileSync('src/styles.css', 'utf8');
    document.head.appendChild(stylesOnly);
    const probe = document.createElement('div');
    probe.className = 'clipboard-detail-text';
    document.body.appendChild(probe);
    try {
      const computed = getComputedStyle(probe);
      expect(computed.whiteSpace).toBe('pre-wrap');
      expect(computed.userSelect).toBe('text');
    } finally {
      probe.remove();
      stylesOnly.remove();
    }

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const res = await baseInvoke(name, args);
      if (name === 'translation_run' && res && typeof res === 'object') {
        const record = res as { translation?: Record<string, unknown> };
        return {
          ...record,
          sourceLanguage: 'en',
          translation: {
            ...(record.translation ?? {}),
            detections: [{ language: 'en', confidence: 0.99 }],
          },
        };
      }
      return res;
    });

    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Hello');
      expect(resultRow('secondary').dataset.selected).toBe('true');

      // Tab closes ShortcutsPopover and restores focus to the trigger button.
      const trigger = shortcutsButton();
      act(() => trigger.focus());
      fireEvent.click(trigger);
      expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
      fireEvent.keyDown(screen.getByRole('dialog', { name: 'Shortcuts' }), { key: 'Tab', code: 'Tab' });
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
      expect(document.activeElement).toBe(resultRow('secondary'));

      // Clicking .source-input while ShortcutsPopover is open dismisses popover and focuses input directly.
      fireEvent.click(trigger);
      expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
      fireEvent.pointerDown(source(), { button: 0 });
      fireEvent.click(source());
      expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('does not let late screenshot OCR events overwrite or clear text typed manually while OCR is pending', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      const original = bridge.invoke.getMockImplementation()!;
      let shotId = 'shot-manual-1';
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'selection_take') {
          return Promise.resolve({
            text: '',
            error: null,
            screenshot: {
              id: shotId,
              mediaUrl: `nami-media://localhost/translation-screenshot/${shotId}`,
              width: 800,
              height: 600,
              byteSize: 42_000,
              ocrStatus: 'pending',
              ocrError: null,
            },
          });
        }
        return original(name, args);
      });

      await act(async () => { emit('selection_ready', undefined); });
      const inputEl = source();
      fireEvent.change(inputEl, { target: { value: 'User manual draft' } });
      expect(inputEl.value).toBe('User manual draft');

      // Late OCR ready event for the same screenshot must not overwrite manual input.
      await act(async () => {
        emit('translation_screenshot_ocr_ready', { id: 'shot-manual-1', status: 'ready', text: 'Late OCR text' });
      });
      expect(inputEl.value).toBe('User manual draft');

      // Start a second pending screenshot and ensure late empty OCR also preserves manual typing.
      shotId = 'shot-manual-2';
      await act(async () => { emit('selection_ready', undefined); });
      fireEvent.change(inputEl, { target: { value: 'Keep my draft' } });
      await act(async () => {
        emit('translation_screenshot_ocr_ready', { id: 'shot-manual-2', status: 'empty' });
      });
      expect(inputEl.value).toBe('Keep my draft');
    } finally {
      vi.useRealTimers();
    }
  });
});
