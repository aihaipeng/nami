// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
// @ts-expect-error Vitest runs in Node; the app's TypeScript configuration includes browser types only.
import { readFileSync } from 'node:fs';

const source = () => screen.getByRole('textbox', { name: 'Source text' }) as HTMLTextAreaElement;
const resultRow = (item: 'primary' | 'secondary' | 'source') => document.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${item}"]`)!;
const detailPanel = () => document.querySelector<HTMLElement>('.translation-detail')!;
const footerBar = () => document.querySelector<HTMLElement>('.translation-footer')!;
const detailLangButton = () => footerBar().querySelector<HTMLButtonElement>('[data-action="language"] button')!;
const engineButton = () => footerBar().querySelector<HTMLButtonElement>('.translation-footer-meta[data-action="engine"] button.translation-footer-engine')!;
const shortcutsButton = () => footerBar().querySelector<HTMLButtonElement>('.history-shortcuts')!;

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
      expect(screen.getByRole('button', { name: 'Source language: Auto-Detect' })).toBeTruthy();
      const pinBtn = screen.getByRole('button', { name: 'Pin translation window' });
      expect(pinBtn.getAttribute('aria-pressed')).toBe('false');
      fireEvent.click(pinBtn);
      expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'translation', pinned: true });
      await windowState({ translationPinned: true });
      expect(screen.getByRole('button', { name: 'Unpin translation window' }).getAttribute('aria-pressed')).toBe('true');

      // Blank open shows the header, clean empty canvas, and permanent minimal footer (engine + HotKey).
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
      expect(engineButton()).toBeTruthy();
      expect(shortcutsButton()).toBeTruthy();
      expect(footerBar().querySelector('[data-action="language"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="copy"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="paste"]')).toBeNull();

      // Typing before debounce finishes shows icon + Translating… without flashing blank split columns.
      fireEvent.change(source(), { target: { value: 'Hello' } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
      expect(document.querySelector('.translation-empty-art')).toBeTruthy();
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');
      expect(document.querySelector('.translation-body')).toBeNull();

      // Completing auto-translate reveals the pure-text master-detail layout and keeps the same footer mounted.
      const footerBeforeResults = footerBar();
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(footerBar()).toBe(footerBeforeResults);
      expect(document.querySelector('.translation-empty')).toBeNull();
      expect(detailPanel().querySelector('.translation-detail-toolbar')).toBeNull();
      expect(detailPanel().querySelector('.clipboard-detail-metadata')).toBeNull();
      const rows = Array.from(document.querySelectorAll<HTMLButtonElement>('.translation-result-row'));
      expect(rows.map((row) => row.dataset.item)).toEqual(['primary', 'secondary', 'source']);
      expect(rows[0].dataset.selected).toBe('true');
      expect(rows.map((row) => row.querySelector('.translation-result-lang')?.textContent)).toEqual(['English', 'Chinese (Simplified)', 'Original']);

      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Microsoft Translate');
      expect(engineButton().querySelector('.translation-footer-engine-chevron')).toBeTruthy();
      expect(detailLangButton()).toBeTruthy();
      expect(engineButton()).toBeTruthy();
      expect(footerBar().querySelector('.translation-footer-actions [data-action="engine"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="copy"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="paste"]')).toBeNull();
      expect(shortcutsButton().querySelector('[data-symbol="keyboard"]')).toBeTruthy();

      // Viewing Original keeps the footer showing the fixed translation engine without character count.
      fireEvent.click(resultRow('source'));
      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Microsoft Translate');
      fireEvent.click(resultRow('primary'));

      // Editing non-empty text returns cleanly to icon + Translating… (never empty Characters: 0 skeleton).
      fireEvent.change(source(), { target: { value: 'Hello world' } });
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');

      // Clearing the input back to empty returns cleanly to icon + Type to translate with permanent footer intact.
      fireEvent.change(source(), { target: { value: '' } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('empty');
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Type to translate');
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(footerBar()).toBe(footerBeforeResults);
    } finally {
      vi.useRealTimers();
    }
  });

  it('auto-translates after 450ms pause, ignores Enter and Cmd+Enter while typing, and respects IME composition', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      fireEvent.change(source(), { target: { value: 'Hello' } });
      // During debounce window, neither Enter nor Cmd+Enter triggers translation, copy, or paste.
      expect(fireEvent.keyDown(source(), { key: 'Enter' })).toBe(false);
      expect(fireEvent.keyDown(source(), { key: 'Enter', metaKey: true })).toBe(false);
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

  it('navigates primary/secondary/original with Up/Down while keeping input focus, copies with Enter or Cmd+C (unless text is selected), and pastes with Cmd+Enter', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Hello world');
      expect(resultRow('primary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1');
      expect(document.activeElement).toBe(source());

      // ArrowDown cycles primary -> secondary -> source -> primary while keeping source focused.
      fireEvent.keyDown(source(), { key: 'ArrowDown' });
      expect(resultRow('secondary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Secondary language' }).textContent).toBe('Synthetic translation 2');
      expect(document.activeElement).toBe(source());

      // Unpinned Enter copies the active secondary item via translation_copy and auto-hides with the Copy HUD (without pasting).
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });
      expect(calls('window_hide')).toHaveLength(1);
      expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation', copyHud: true });
      expect(calls('clipboard_text_paste')).toHaveLength(0);

      // Cmd+C without text selection also copies the selected secondary item and keeps the window open.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      source().setSelectionRange(0, 0);
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
      });
      expect(calls('translation_copy')).toHaveLength(2);
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });
      expect(calls('window_hide')).toHaveLength(1);

      // Bottom-bar Copy and Paste buttons are removed; double-clicking a result row copies and auto-hides when unpinned.
      expect(footerBar().querySelector('[data-action="copy"]')).toBeNull();
      expect(footerBar().querySelector('[data-action="paste"]')).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => {
        fireEvent.click(resultRow('secondary'));
        fireEvent.doubleClick(resultRow('secondary'));
      });
      expect(calls('translation_copy')).toHaveLength(3);
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });
      expect(calls('window_hide')).toHaveLength(2);
      expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation', copyHud: true });

      // Double-clicking a result row while pinned copies and keeps the window open.
      await windowState({ translationPinned: true });
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => {
        fireEvent.click(resultRow('secondary'));
        fireEvent.doubleClick(resultRow('secondary'));
      });
      expect(calls('translation_copy')).toHaveLength(4);
      expect(calls('window_hide')).toHaveLength(2);
      await windowState({ translationPinned: false });

      // Failed copy on unpinned Enter does not hide the window.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy'
        ? Promise.reject(new Error('clipboard_write')) : baseInvoke(name, args));
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('window_hide')).toHaveLength(2);
      bridge.invoke.mockImplementation(baseInvoke);

      // Cmd+C WITH an active selection in the input yields to standard partial copy.
      const copyCount = calls('translation_copy').length;
      source().setSelectionRange(0, 5);
      const allowed = fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
      expect(allowed).toBe(true);
      expect(calls('translation_copy')).toHaveLength(copyCount);
      source().setSelectionRange(0, 0);

      // Cmd+Enter pastes the active secondary item directly via clipboard_text_paste.
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter', metaKey: true });
      });
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 2' });

      // Pinned Enter copies Original (source) without hiding the window; Cmd+Enter pastes Original.
      await windowState({ translationPinned: true });
      fireEvent.keyDown(source(), { key: 'ArrowDown' });
      expect(resultRow('source').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Source text' }).textContent).toBe('Hello world');
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'source', sourceText: 'Hello world' });
      expect(calls('window_hide')).toHaveLength(2);
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter', metaKey: true });
      });
      expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Hello world' });
      await windowState({ translationPinned: false });

      // Unpinned Enter on Original (source) also passes copyHud: true to window_hide.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('window_hide')).toHaveLength(3);
      expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation', copyHud: true });

      // Plain Enter on a focused toolbar button (e.g., Pin) is not hijacked by standalone copy.
      const copyBeforeButtonEnter = calls('translation_copy').length;
      const pinBtn = screen.getByRole('button', { name: 'Pin translation window' });
      pinBtn.focus();
      expect(fireEvent.keyDown(pinBtn, { key: 'Enter' })).toBe(true);
      expect(calls('translation_copy')).toHaveLength(copyBeforeButtonEnter);
      source().focus();

      // ArrowUp moves back to secondary.
      fireEvent.keyDown(source(), { key: 'ArrowUp' });
      expect(resultRow('secondary').dataset.selected).toBe('true');

      // Double-clicking an unselected row (primary while secondary is selected) in a single act copies primary, not stale secondary.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      const copiesBeforeUnselected = calls('translation_copy').length;
      const hidesBeforeUnselected = calls('window_hide').length;
      await act(async () => {
        fireEvent.click(resultRow('primary'));
        fireEvent.doubleClick(resultRow('primary'));
      });
      expect(calls('translation_copy')).toHaveLength(copiesBeforeUnselected + 1);
      expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });
      expect(calls('window_hide')).toHaveLength(hidesBeforeUnselected + 1);
      expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation', copyHud: true });

      // Double-clicking a result row right after closing a dropdown or shortcuts popover (< 600ms) is suppressed; >= 600ms succeeds.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => { fireEvent.click(detailLangButton()); });
      const langDialog = screen.getByRole('dialog', { name: 'Primary language' });
      await act(async () => { fireEvent.keyDown(langDialog, { key: 'Escape' }); });
      expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
      const copiesAfterDropdown = calls('translation_copy').length;
      const hidesAfterDropdown = calls('window_hide').length;
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('translation_copy')).toHaveLength(copiesAfterDropdown);
      expect(calls('window_hide')).toHaveLength(hidesAfterDropdown);
      await act(async () => { await vi.advanceTimersByTimeAsync(700); });
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('translation_copy')).toHaveLength(copiesAfterDropdown + 1);
      expect(calls('window_hide')).toHaveLength(hidesAfterDropdown + 1);

      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      await act(async () => { fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true }); });
      const hotkeyDialog = screen.getByRole('dialog', { name: 'HotKey' });
      await act(async () => { fireEvent.keyDown(hotkeyDialog, { key: 'Escape' }); });
      expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
      const copiesAfterShortcuts = calls('translation_copy').length;
      const hidesAfterShortcuts = calls('window_hide').length;
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('translation_copy')).toHaveLength(copiesAfterShortcuts);
      expect(calls('window_hide')).toHaveLength(hidesAfterShortcuts);
      await act(async () => { await vi.advanceTimersByTimeAsync(700); });
      await act(async () => { fireEvent.doubleClick(resultRow('primary')); });
      expect(calls('translation_copy')).toHaveLength(copiesAfterShortcuts + 1);
      expect(calls('window_hide')).toHaveLength(hidesAfterShortcuts + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('auto-selects secondary when Auto-Detect matches primary language unless user manually picked an item', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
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
      expect(resultRow('secondary').dataset.selected).toBe('true');
      expect(screen.getByRole('region', { name: 'Secondary language' }).textContent).toBe('Synthetic translation 2');
    } finally {
      vi.useRealTimers();
    }
  });

  it('supports session-only engine switching and shared keyboard shortcuts popover', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Translate this');
      await act(async () => { await Promise.resolve(); });

      // Clicking the clipboard-style keyboard button opens the shared ShortcutsPopover.
      fireEvent.click(shortcutsButton());
      const shortcutsDialog = screen.getByRole('dialog', { name: 'HotKey' });
      const shortcutRows = Array.from(shortcutsDialog.querySelectorAll<HTMLElement>('.history-shortcuts-row')).map((row) => ({
        label: row.querySelector('.history-shortcut-label')?.textContent,
        keys: Array.from(row.querySelectorAll('kbd')).map((el) => el.textContent),
      }));
      expect(Array.from(shortcutsDialog.querySelectorAll('.history-shortcuts-group'), (node) => node.getAttribute('aria-label'))).toEqual(['Quick Translate', 'Window & Global']);
      expect(shortcutRows).toContainEqual({ label: 'Copy', keys: ['↵'] });
      expect(shortcutRows).toContainEqual({ label: 'Paste', keys: ['⌘', '↵'] });
      expect(shortcutRows).toContainEqual({ label: 'Switch Item', keys: ['↑', '↓'] });
      expect(shortcutRows).toContainEqual({ label: 'Copy', keys: ['⌘', 'C'] });
      expect(shortcutRows).toContainEqual({ label: 'Close Window', keys: ['Esc'] });
      expect(shortcutsDialog.textContent).toContain('Pin / Unpin Window');
      fireEvent.keyDown(source(), { key: 'Escape' });
      expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
      expect(document.activeElement).toBe(source());

      // Temporary engine switch shows icon + Translating… while pending (no empty skeleton), translates with google, and resets on hide.
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      let resolveSwitch!: (value: unknown) => void;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run'
        ? new Promise((resolve) => { resolveSwitch = resolve; }) : baseInvoke(name, args));
      fireEvent.click(engineButton());
      fireEvent.click(screen.getByRole('option', { name: 'Google Translate' }));
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
      expect(document.querySelector('.translation-empty-art')).toBeTruthy();
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');
      await act(async () => { await Promise.resolve(); });
      expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ retryEngine: 'google', scope: 'standalone' });
      expect(calls('translation_preferences_set')).toHaveLength(0);
      await act(async () => {
        resolveSwitch({
          id: 'google-switch',
          text: 'Translate this',
          sourceLanguage: 'en',
          translation: { requestedSource: 'auto', engine: 'google', strategyVersion: 1, detections: [] },
          targetLanguages: ['en', 'zh-CN'],
          translations: ['Google 1', 'Google 2'],
        });
      });
      bridge.invoke.mockImplementation(baseInvoke);
      expect(document.querySelector('.translation-empty')).toBeNull();
      expect(screen.getByRole('region', { name: 'Secondary language' }).textContent).toBe('Google 2');
      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Google Translate');

      // Unpinned Enter after switching to Google still triggers the unified Nami Copy HUD.
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation', copyHud: true });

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
    fireEvent.change(source(), { target: { value: 'Preserved draft' } });
    fireEvent.click(screen.getByRole('button', { name: 'Source language: Auto-Detect' }));
    expect(screen.getByRole('dialog', { name: 'Source language' })).toBeTruthy();
    await windowState({ standaloneTranslationVisible: false, rightExtent: 0 });
    expect(screen.queryByRole('dialog', { name: 'Source language' })).toBeNull();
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
      const headerSourceBtn = () => within(document.querySelector('.source-bar-controls') as HTMLElement);
      const detectedBtn = headerSourceBtn().getByRole('button', { name: 'Source language: Japanese' });
      expect(detectedBtn.getAttribute('title')).toBeNull();
      expect(detectedBtn.getAttribute('aria-description')).toBe('Detected: Japanese');
      expect(detectedBtn.hasAttribute('data-tooltip')).toBe(false);
      fireEvent.mouseOver(detectedBtn);
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.mouseOut(detectedBtn);
      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Microsoft Translate');
      fireEvent.change(source(), { target: { value: 'Bonjour le monde' } });
      const autoBtn = headerSourceBtn().getByRole('button', { name: 'Source language: Auto-Detect' });
      expect(autoBtn.getAttribute('title')).toBeNull();
      expect(autoBtn.dataset.tooltip).toBeUndefined();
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
      expect(screen.getByRole('button', { name: 'Source language: French' })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('starts empty without preset text or placeholder, accepts long single lines, and reports over-limit input automatically', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      expect(source().value).toBe('');
      expect(source().hasAttribute('placeholder')).toBe(false);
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
      fireEvent.click(screen.getByRole('button', { name: 'Source language: Auto-Detect' }));
      fireEvent.keyDown(screen.getByRole('dialog', { name: 'Source language' }), { key: 'Escape' });
      expect(screen.queryByRole('dialog')).toBeNull();
      expect(calls('window_hide')).toHaveLength(0);
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Source language: Auto-Detect' }));

      // Re-summoning while visible refocuses source input.
      await windowState({ standaloneTranslationVisible: true, standaloneFocus: 2 });
      expect(document.activeElement).toBe(source());

      // Cmd+K toggles the shared HotKey popover without clearing draft, and Escape/Cmd+K restores focus to input.
      await triggerAutoTranslate('Keep me');
      expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1');
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      expect(screen.getByRole('dialog', { name: 'HotKey' })).toBeTruthy();
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
      expect(document.activeElement).toBe(source());
      expect(source().value).toBe('Keep me');

      // User shortcut explicitly bound to Cmd+K (e.g. pin) takes precedence.
      await emit('translation_preferences_changed', {
        ...bridge.snapshot.translationPreferences,
        shortcuts: { ...bridge.snapshot.translationPreferences.shortcuts, pin: { code: 'KeyK', modifiers: ['meta'] } },
      });
      const pinsBefore = calls('window_pin').length;
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      expect(calls('window_pin')).toHaveLength(pinsBefore + 1);
      expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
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
    await waitFor(() => expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('Chinese (Simplified)'));
    expect(resultRow('secondary').querySelector('.translation-result-lang')?.textContent).toBe('English');
  });

  it('does not restore the language trigger over an outside button receiving focus', async () => {
    const user = userEvent.setup(); await mount();
    await user.click(screen.getByRole('button', { name: 'Source language: Auto-Detect' }));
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
    const rules = ['.language-options button {', '.language-options button span {', '.language-options button svg {'];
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
    const trigger = screen.getByRole('button', { name: 'Source language: Auto-Detect' });
    await user.click(trigger);
    const search = screen.getByRole('combobox', { name: 'Search languages or codes…' });
    expect(document.activeElement).toBe(search);
    await user.type(search, 'French');
    await user.keyboard('{Escape}');
    expect(document.activeElement).toBe(trigger);
    expect(screen.queryByRole('dialog')).toBeNull();

    await submitSelection('Search target');
    await user.click(detailLangButton());
    const dialog = screen.getByRole('dialog');
    await user.type(within(dialog).getByRole('combobox'), 'Chinese');
    expect(within(dialog).getAllByRole('option').map((option) => option.textContent)).toEqual(['Chinese (Literary)', 'Chinese (Simplified)', 'Chinese (Traditional)']);
    await user.keyboard('{ArrowDown}{ArrowDown}{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('Chinese (Traditional)');
  });

  it('does not select a language while composing or when search has no matches', async () => {
    const user = userEvent.setup(); await mount();
    await user.click(screen.getByRole('button', { name: 'Source language: Auto-Detect' }));
    const search = screen.getByRole('combobox');
    fireEvent.keyDown(search, { key: 'Enter', isComposing: true });
    expect(screen.getByRole('dialog')).toBeTruthy();
    await user.type(search, 'not-a-language'); await user.keyboard('{Enter}');
    expect(screen.getByText('No matching records')).toBeTruthy();
    expect(screen.getByRole('dialog')).toBeTruthy();
  });

  it('guards pointerdown inside the left source edge without pointer movement from hijacking selection', async () => {
    await mount();
    const styles = readFileSync('src/styles.css', 'utf8');
    expect(styles).toMatch(/\.source-input\s*\{[^}]*padding:\s*2px\s+8px/);
    expect(styles).toMatch(/\.translation-result-preview\s*\{[^}]*flex:\s*1\s+1\s+0/);
    expect(styles).toMatch(/\.translation-result-lang\s*\{[^}]*flex:\s*0\s+1\s+auto/);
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
    expect(document.activeElement).toBe(field);
  });

  it('returns focus to source input after selecting language/engine or cycling results so Enter copies instead of reopening dropdowns (H1)', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Focus continuity test');

    // Selecting from bottom Globe language picker returns focus directly to source input.
    await user.click(detailLangButton());
    await user.click(within(screen.getByRole('dialog', { name: 'Primary language' })).getByRole('option', { name: 'German' }));
    await waitFor(() => expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('German'));
    expect(document.activeElement).toBe(source());

    // Pressing ArrowDown then Enter copies secondary translation without reopening language dropdown.
    await user.keyboard('{ArrowDown}{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });

    // Selecting from top source language dropdown and bottom engine picker also returns focus to source input.
    await user.click(screen.getByRole('button', { name: /Source language:/ }));
    await user.click(within(screen.getByRole('dialog', { name: 'Source language' })).getByRole('option', { name: 'French' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Source language: French' })).toBeTruthy());
    expect(document.activeElement).toBe(source());

    const runsBeforeEngine = calls('translation_run').length;
    await user.click(engineButton());
    await user.click(within(screen.getByRole('dialog', { name: 'Translation Service' })).getByRole('option', { name: 'Google Translate' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(runsBeforeEngine + 1));
    expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ retryEngine: 'google' });
    expect(document.activeElement).toBe(source());

    // Even after cancelling a dropdown with Escape (focus on trigger button), ArrowUp moves focus back to input so Enter copies cleanly.
    await user.click(detailLangButton());
    await user.keyboard('{Escape}');
    expect(document.activeElement).toBe(detailLangButton());
    await user.keyboard('{ArrowUp}');
    expect(document.activeElement).toBe(source());
    const copyBefore = calls('translation_copy').length;
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(calls('translation_copy').length).toBe(copyBefore + 1);
  });

  it('guards ShortcutsPopover against Enter mutating source input and swallows outside clicks without triggering underlying buttons (H2)', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Preserve my text');

    // Opening ShortcutsPopover via Cmd+K moves focus out of source input onto the popover.
    source().focus();
    fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
    const dialog = screen.getByRole('dialog', { name: 'HotKey' });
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
    const pinBtn = screen.getByRole('button', { name: 'Pin translation window' });
    const pinsBefore = calls('window_pin').length;
    await user.click(pinBtn);
    expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
    expect(calls('window_pin')).toHaveLength(pinsBefore);
    expect(document.activeElement).toBe(source());

    // Reopening via keyboard icon button and clicking outside over language picker does not open language dropdown.
    await user.click(shortcutsButton());
    expect(screen.getByRole('dialog', { name: 'HotKey' })).toBeTruthy();
    await user.click(detailLangButton());
    expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
    expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull();
  });

  it('keeps footer engine switcher and Cmd+K shortcuts available in blank state so users can pick Apple Translate before typing (H3)', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    await mount();
    vi.useFakeTimers();
    try {
      expect(document.querySelector('.translation-empty')).toBeTruthy();
      expect(footerBar()).toBeTruthy();
      expect(engineButton()).toBeTruthy();

      // Cmd+K works in empty state.
      fireEvent.keyDown(source(), { key: 'k', code: 'KeyK', metaKey: true });
      const hotkeyDialog = screen.getByRole('dialog', { name: 'HotKey' });
      expect(hotkeyDialog.textContent).toContain('Close Window');
      fireEvent.keyDown(hotkeyDialog, { key: 'Escape' });
      expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
      expect(document.activeElement).toBe(source());

      // Switching to Apple Translate in empty state sets session engine without calling network, then sends sensitive text only to Apple.
      fireEvent.click(engineButton());
      fireEvent.click(screen.getByRole('option', { name: 'Apple Translate' }));
      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Apple Translate');
      expect(calls('translation_run')).toHaveLength(0);
      expect(document.activeElement).toBe(source());

      await triggerAutoTranslate('Sensitive on-device text');
      expect(calls('translation_run')).toHaveLength(1);
      expect(calls('translation_run')[0][1]).toMatchObject({
        text: 'Sensitive on-device text',
        retryEngine: 'apple',
        scope: 'standalone',
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('keeps source dropdown below header at 560x380 without covering trigger and protects narrow preview width (M2)', async () => {
    const prevWidth = window.innerWidth;
    const prevHeight = window.innerHeight;
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 560 });
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 380 });
    try {
      await mount();
      const trigger = screen.getByRole('button', { name: 'Source language: Auto-Detect' });
      trigger.getBoundingClientRect = () => ({
        x: 380, y: 10, left: 380, top: 10, right: 516, bottom: 38, width: 136, height: 28, toJSON() { return {}; },
      });
      const offsetHeightSpy = vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(334);
      try {
        fireEvent.click(trigger);
        const panel = screen.getByRole('dialog', { name: 'Source language' });
        expect(panel.dataset.side).toBe('bottom');
        expect(Number.parseFloat(panel.style.top)).toBeGreaterThanOrEqual(44);
        expect(Number.parseFloat(panel.style.maxHeight)).toBeLessThanOrEqual(328);
      } finally {
        offsetHeightSpy.mockRestore();
      }
      const styles = readFileSync('src/styles.css', 'utf8');
      expect(styles).toMatch(/\.translation-result-preview:not\(:empty\)\s*\{[^}]*min-width:\s*72px/);
      expect(styles).toMatch(/\.language-options\s*\{[^}]*flex:\s*1\s+1\s+auto;[^}]*min-height:\s*0/);
    } finally {
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: prevWidth });
      Object.defineProperty(window, 'innerHeight', { configurable: true, value: prevHeight });
    }
  });

  it('aligns error alert styling/actions, focus rings, roving tabindex, live announcements, scrollbar aria-label, tooltips, clear button, and single-column loading skeleton (M4, M5, L1, L2, L3, L4)', async () => {
    const styles = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    // M4: destructive alert color, horizontal wrapping error actions, no clipboard.css padding bleed.
    expect(styles).toMatch(/\.translation-status \[role=alert\]\s*\{[^}]*color:\s*hsl\(var\(--destructive-text\)\)/);
    expect(styles).toMatch(/\.translation-detail \.translation-status\s*\{[^}]*padding:\s*0/);
    expect(styles).toMatch(/\.translation-error-actions\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap/);
    expect(clipboardCss).toMatch(/\.clipboard-detail \.clipboard-translate-result \.translation-status\s*\{/);
    // M5: top-bar neutral focus indicator (no 2px purple ring) & selected row focus border.
    expect(styles).toMatch(/\.source-input:focus-visible\s*\{[^}]*outline:\s*(?:none|0)/);
    expect(styles).toMatch(/\.source-bar \.icon-button:focus-visible\s*\{[^}]*outline:\s*none/);
    expect(styles).toMatch(/\.source-bar \.translation-pin\[aria-pressed=true\]\s*\{[^}]*background:\s*transparent;[^}]*color:\s*hsl\(var\(--foreground\)\)/);
    expect(styles).toMatch(/\.source-clear > svg\s*\{[^}]*width:\s*14px;[^}]*height:\s*14px;[^}]*stroke-width:\s*1\.5/);
    expect(styles).toMatch(/\.translation-result-row\[data-selected=true\]:focus-visible\s*\{[^}]*border-color:/);

    const user = userEvent.setup();
    await mount();

    // M4: empty-state selection permission error provides direct Open Settings button -> Privacy.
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
    expect(screen.getByRole('alert').textContent).toContain('Settings → Privacy');
    const openSettingsBtn = screen.getByRole('button', { name: 'Open Settings' });
    await user.click(openSettingsBtn);
    expect(calls('window_show').at(-1)?.[1]).toEqual({ target: 'settings', page: 'privacy' });

    // L3: top-bar clear button absent when empty, appears as bare X when non-empty, and all three top-bar controls stay tooltip-free while keeping ARIA labels/descriptions.
    expect(document.querySelector('.source-clear')).toBeNull();
    await submitSelection('Clearable source text');
    const clearBtn = screen.getByRole('button', { name: 'Clear source text' });
    expect(clearBtn.querySelector('svg')).toBeTruthy();
    expect(clearBtn.querySelector('.history-symbol')).toBeNull();
    expect(clearBtn.getAttribute('title')).toBeNull();
    expect(clearBtn.hasAttribute('data-tooltip')).toBe(false);
    const topSourcePicker = document.querySelector<HTMLButtonElement>('.source-bar-controls > .language-picker')!;
    expect(topSourcePicker.getAttribute('aria-label')).toContain('Source language:');
    expect(topSourcePicker.hasAttribute('data-tooltip')).toBe(false);
    const pinBtn = document.querySelector<HTMLButtonElement>('.translation-pin')!;
    expect(pinBtn.getAttribute('aria-label')).toBe('Pin translation window');
    expect(pinBtn.hasAttribute('data-tooltip')).toBe(false);
    for (const control of [clearBtn, topSourcePicker, pinBtn]) {
      fireEvent.mouseOver(control);
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.mouseOut(control);
    }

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
    expect(document.activeElement).toBe(resultRow('source'));
    fireEvent.keyDown(resultRow('source'), { key: 'Home' });
    expect(document.activeElement).toBe(resultRow('primary'));

    // M5: right-side scrollbar aria-label uses translation/source copy instead of "Scroll records".
    const scrollArea = detailPanel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperty(scrollArea, 'clientHeight', { configurable: true, value: 120 });
    Object.defineProperty(scrollArea, 'scrollHeight', { configurable: true, value: 400 });
    fireEvent.scroll(scrollArea);
    expect(within(detailPanel()).getByRole('scrollbar', { name: 'Scroll translation' })).toBeTruthy();
    fireEvent.click(resultRow('source'));
    expect(within(detailPanel()).getByRole('scrollbar', { name: 'Scroll source text' })).toBeTruthy();
    fireEvent.click(resultRow('primary'));

    // M5: sr-only polite live region announces Copy (when staying in window) and Paste without visible toast.
    const liveRegion = document.querySelector<HTMLElement>('.translation-panel > .sr-only[aria-live="polite"]')!;
    expect(liveRegion).toBeTruthy();
    await windowState({ translationPinned: true });
    source().focus();
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter' }); });
    expect(liveRegion.textContent).toBe('Copied to Clipboard');
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter', metaKey: true }); });
    expect(liveRegion.textContent).toBe('Pasted');
    await windowState({ translationPinned: false });

    // L2: left-column language label has no native title, uses overflow-only glass tooltip.
    const langTag = resultRow('secondary').querySelector<HTMLElement>('.translation-result-lang')!;
    expect(langTag.getAttribute('title')).toBeNull();
    expect(langTag.dataset.tooltip).toBe('Chinese (Simplified)');
    expect(langTag.dataset.tooltipOverflow).toBe('true');
    Object.defineProperty(langTag, 'clientWidth', { configurable: true, value: 120 });
    Object.defineProperty(langTag, 'scrollWidth', { configurable: true, value: 120 });
    fireEvent.mouseOver(langTag);
    expect(screen.queryByRole('tooltip')).toBeNull();
    Object.defineProperty(langTag, 'clientWidth', { configurable: true, value: 72 });
    Object.defineProperty(langTag, 'scrollWidth', { configurable: true, value: 118 });
    fireEvent.mouseOver(langTag);
    expect(screen.getByRole('tooltip').textContent).toBe('Chinese (Simplified)');
    fireEvent.mouseOut(langTag);

    // L3: single-column target switch renders subtle loading skeleton with aria-busy while pending.
    let resolveSingle!: (value: unknown) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run'
      ? new Promise((resolve) => { resolveSingle = resolve; }) : prevInvoke(name, args));
    fireEvent.click(resultRow('secondary'));
    await user.click(detailLangButton());
    await user.click(screen.getByRole('option', { name: 'French' }));
    const region = screen.getByRole('region', { name: 'Secondary language' });
    expect(region.getAttribute('aria-busy')).toBe('true');
    expect(region.querySelector('.translation-detail-skeleton')).toBeTruthy();
    await act(async () => {
      resolveSingle({
        id: 'single-switch',
        text: 'Clearable source text',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['en', 'fr'],
        translations: ['Synthetic translation 1', 'Texte français'],
      });
    });
    bridge.invoke.mockImplementation(prevInvoke);
    expect(region.getAttribute('aria-busy')).toBeNull();
    expect(region.querySelector('.translation-detail-skeleton')).toBeNull();
    expect(region.textContent).toBe('Texte français');

    // L1: Chinese localization consistency (Pin window, footer actions, empty state).
    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('button', { name: '固定翻译窗口' })).toBeTruthy();
    expect(footerBar().querySelector('[data-action="copy"]')).toBeNull();
    expect(footerBar().querySelector('[data-action="paste"]')).toBeNull();
    await user.click(screen.getByRole('button', { name: '清除原文' }));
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

    // Clicking another row with the mouse moves focus out of the previously focused row (no double highlight / stale tabIndex=-1 focus).
    await user.click(resultRow('secondary'));
    expect(resultRow('secondary').dataset.selected).toBe('true');
    expect(resultRow('secondary').tabIndex).toBe(0);
    expect(resultRow('primary').dataset.selected).toBeUndefined();
    expect(resultRow('primary').tabIndex).toBe(-1);
    expect(document.activeElement).toBe(source());

    // Subsequent Enter copies the newly clicked row and ArrowDown advances while staying in source input.
    const copiesBefore = calls('translation_copy').length;
    await user.keyboard('{Enter}');
    expect(calls('translation_copy')).toHaveLength(copiesBefore + 1);
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });
    await user.keyboard('{ArrowDown}');
    expect(resultRow('source').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(source());

    // Mouse-clicking the SAME keyboard-focused row also returns focus to input so its focus-visible border clears.
    act(() => resultRow('source').focus());
    expect(document.activeElement).toBe(resultRow('source'));
    await user.click(resultRow('source'));
    expect(resultRow('source').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(source());

    // Keyboard Space activation on the currently focused row keeps focus on that row.
    act(() => resultRow('source').focus());
    await user.keyboard(' ');
    expect(document.activeElement).toBe(resultRow('source'));
    expect(resultRow('source').tabIndex).toBe(0);

    // Programmatic click (detail === 0) on a different row while a row is focused also never strands focus on tabIndex=-1.
    fireEvent.click(resultRow('primary'));
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(resultRow('primary').tabIndex).toBe(0);
    expect(resultRow('source').tabIndex).toBe(-1);
    expect(document.activeElement).toBe(source());

    // Background Auto-Detect smart selection while a row holds keyboard focus syncs focus to the new tabIndex=0 row.
    await submitSelection('Auto-detect focus sync');
    act(() => resultRow('primary').focus());
    expect(document.activeElement).toBe(resultRow('primary'));
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const res = await prevInvoke(name, args);
      if (name === 'translation_run' && res && typeof res === 'object') {
        return { ...res, sourceLanguage: 'en' };
      }
      return res;
    });
    try {
      await emit('translation_preferences_changed', {
        ...bridge.snapshot.translationPreferences,
        secondaryLanguage: 'fr',
      });
      await waitFor(() => expect(resultRow('secondary').dataset.selected).toBe('true'));
      expect(resultRow('primary').tabIndex).toBe(-1);
      expect(resultRow('secondary').tabIndex).toBe(0);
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
    expect(document.activeElement).toBe(source());
    const copiesBefore = calls('translation_copy').length;
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(calls('translation_copy')).toHaveLength(copiesBefore + 1);
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'secondary' });

    // Focusing a non-button focusable control (detail pane scrollbar) then clicking a result row returns focus to source input.
    const scrollArea = detailPanel().querySelector<HTMLElement>('.history-list')!;
    Object.defineProperty(scrollArea, 'clientHeight', { configurable: true, value: 120 });
    Object.defineProperty(scrollArea, 'scrollHeight', { configurable: true, value: 400 });
    fireEvent.scroll(scrollArea);
    const scrollbar = within(detailPanel()).getByRole('scrollbar');
    act(() => scrollbar.focus());
    expect(document.activeElement).toBe(scrollbar);
    await user.click(resultRow('primary'));
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(document.activeElement).toBe(source());

    // Opening ShortcutsPopover from a keyboard-focused result row and clicking another result row swallows the click without switching rows or stranding focus.
    act(() => resultRow('primary').focus());
    fireEvent.keyDown(resultRow('primary'), { key: 'k', code: 'KeyK', metaKey: true });
    expect(screen.getByRole('dialog', { name: 'HotKey' })).toBeTruthy();
    await user.click(resultRow('secondary'));
    expect(screen.queryByRole('dialog', { name: 'HotKey' })).toBeNull();
    expect(resultRow('primary').dataset.selected).toBe('true');
    expect(resultRow('secondary').dataset.selected).toBeUndefined();
    expect(document.activeElement).toBe(source());
  });

  it('re-triggers sr-only live announcements on consecutive identical copies within the 1.6s window', async () => {
    await mount();
    await windowState({ translationPinned: true });
    await submitSelection('Consecutive announcement test');
    const liveRegion = document.querySelector<HTMLElement>('.translation-panel > .sr-only[aria-live="polite"]')!;
    expect(liveRegion).toBeTruthy();

    // First copy announces immediately.
    source().focus();
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter' }); });
    expect(liveRegion.textContent).toBe('Copied to Clipboard');

    // Switching to secondary and copying again within 1.6s clears then re-populates the live region on next frame so VoiceOver re-announces.
    fireEvent.keyDown(source(), { key: 'ArrowDown' });
    expect(resultRow('secondary').dataset.selected).toBe('true');
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter' }); });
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

    // Searchable source dropdown: real pointer movement transfers single data-active highlight without stealing combobox focus or ignoring window-moving guard.
    const sourceTrigger = screen.getByRole('button', { name: 'Source language: Auto-Detect' });
    await user.click(sourceTrigger);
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

    const engineTrigger = footerBar().querySelector<HTMLButtonElement>('.translation-footer-engine')!;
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

  it('skips previewSingleLine when results are hidden/loading, memoizes rows across selection changes, and resets action-done via draftRevision for 99k drafts (RC-02)', async () => {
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

      // Typing/loading state (!showResultsBody) must skip previewSingleLine completely.
      fireEvent.change(source(), { target: { value: largeDraft } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
      expect(previewCalls).toHaveLength(0);

      // Rapidly editing the large draft while still loading never runs previewSingleLine.
      fireEvent.change(source(), { target: { value: `${largeDraft}!` } });
      expect(previewCalls).toHaveLength(0);

      // Completing translation computes memoized previews once when results become visible.
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(previewCalls).toHaveLength(3);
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

      fireEvent.change(source(), { target: { value: `${largeDraft}?` } });
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(previewCalls).toHaveLength(0);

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
    const dialog = screen.getByRole('dialog', { name: 'HotKey' });
    const scroller = dialog.querySelector<HTMLElement>('.history-shortcuts-scroll')!;
    Object.defineProperties(scroller, {
      clientHeight: { configurable: true, value: 160 },
      scrollHeight: { configurable: true, value: 460 },
    });
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);

    const scrollbar = within(dialog).getByRole('scrollbar', { name: 'Scroll HotKey' });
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
    const dialog = screen.getByRole('dialog', { name: 'HotKey' });
    const rows = Array.from(dialog.querySelectorAll<HTMLElement>('.history-shortcuts-row')).map((row) => ({
      label: row.querySelector('.history-shortcut-label')?.textContent,
      keys: Array.from(row.querySelectorAll('kbd')).map((el) => el.textContent),
    }));
    expect(rows).toContainEqual({ label: 'Paste', keys: ['Ctrl', '↵'] });
    expect(rows).toContainEqual({ label: 'Copy', keys: ['Ctrl', 'C'] });
    expect(rows).toContainEqual({ label: 'Close Window', keys: ['Esc'] });
    expect(dialog.textContent).not.toContain('⌘');
  });

  it('suppresses swatch hover/active scaling under prefers-reduced-motion: reduce (AP-18, UX-16)', () => {
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsReduced = settingsCss.split('@media (prefers-reduced-motion: reduce)').slice(1).join('\n');
    expect(settingsReduced).toContain('.settings-theme-swatch-dot');
    expect(settingsReduced).toContain('.settings-theme-swatch:active .settings-theme-swatch-dot');
    expect(settingsReduced).toContain('transform: none;');
    const stylesReduced = stylesCss.split('@media (prefers-reduced-motion: reduce)')[1];
    expect(stylesReduced).toContain('.settings-theme-swatch-dot');
    expect(stylesReduced).toContain('transform: none;');
  });
});
