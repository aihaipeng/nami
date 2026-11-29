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
      const pinBtn = screen.getByRole('button', { name: 'Pin translation region' });
      expect(pinBtn.getAttribute('aria-pressed')).toBe('false');
      fireEvent.click(pinBtn);
      expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'translation', pinned: true });
      await windowState({ translationPinned: true });
      expect(screen.getByRole('button', { name: 'Unpin translation window' }).getAttribute('aria-pressed')).toBe('true');

      // Blank open shows only the header and clean Raycast-style empty canvas below.
      const empty = document.querySelector<HTMLElement>('.translation-empty');
      expect(empty).toBeTruthy();
      expect(empty?.dataset.state).toBe('empty');
      expect(empty?.getAttribute('data-tauri-drag-region')).toBe('true');
      expect(empty?.querySelector('.translation-empty-art')).toBeTruthy();
      expect(empty?.querySelector('.translation-empty-label')?.textContent).toBe('No Results');
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(document.querySelectorAll('.translation-result-row')).toHaveLength(0);
      expect(document.querySelector('.translation-detail')).toBeNull();

      // Typing before debounce finishes shows icon + Translating… without flashing blank split columns or No Results.
      fireEvent.change(source(), { target: { value: 'Hello' } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
      expect(document.querySelector('.translation-empty-art')).toBeTruthy();
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');
      expect(document.querySelector('.translation-body')).toBeNull();

      // Completing auto-translate reveals the pure-text master-detail layout and divider-free 28pt footer.
      await act(async () => { await vi.advanceTimersByTimeAsync(460); });
      expect(document.querySelector('.translation-empty')).toBeNull();
      expect(detailPanel().querySelector('.translation-detail-toolbar')).toBeNull();
      expect(detailPanel().querySelector('.clipboard-detail-metadata')).toBeNull();
      const rows = Array.from(document.querySelectorAll<HTMLButtonElement>('.translation-result-row'));
      expect(rows.map((row) => row.dataset.item)).toEqual(['primary', 'secondary', 'source']);
      expect(rows[0].dataset.selected).toBe('true');
      expect(rows.map((row) => row.querySelector('.translation-result-lang')?.textContent)).toEqual(['English', 'Chinese (Simplified)', 'Original']);

      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Microsoft Edge Translate');
      expect(detailLangButton()).toBeTruthy();
      expect(engineButton()).toBeTruthy();
      expect(footerBar().querySelector('.translation-footer-actions [data-action="engine"]')).toBeNull();
      expect(shortcutsButton().querySelector('[data-symbol="keyboard"]')).toBeTruthy();

      // Viewing Original keeps the footer showing the fixed translation engine without character count.
      fireEvent.click(resultRow('source'));
      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Microsoft Edge Translate');
      fireEvent.click(resultRow('primary'));

      // Editing non-empty text returns cleanly to icon + Translating… (never empty Characters: 0 skeleton or No Results).
      fireEvent.change(source(), { target: { value: 'Hello world' } });
      expect(document.querySelector('.translation-body')).toBeNull();
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');

      // Clearing the input back to empty returns cleanly to icon + No Results.
      fireEvent.change(source(), { target: { value: '' } });
      expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('empty');
      expect(document.querySelector('.translation-empty-label')?.textContent).toBe('No Results');
      expect(document.querySelector('.translation-body')).toBeNull();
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

      // Clicking the bottom-bar Copy button copies and keeps the window open.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      const copyBtn = footerBar().querySelector<HTMLButtonElement>('[data-action="copy"] button')!;
      await act(async () => { fireEvent.click(copyBtn); });
      expect(calls('translation_copy')).toHaveLength(3);
      expect(calls('window_hide')).toHaveLength(1);

      // Failed copy on unpinned Enter does not hide the window.
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy'
        ? Promise.reject(new Error('clipboard_write')) : baseInvoke(name, args));
      await act(async () => {
        fireEvent.keyDown(source(), { key: 'Enter' });
      });
      expect(calls('window_hide')).toHaveLength(1);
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
      expect(calls('window_hide')).toHaveLength(1);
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
      expect(calls('window_hide')).toHaveLength(2);
      expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation', copyHud: true });

      // Plain Enter on a focused toolbar button (e.g., Pin) is not hijacked by standalone copy.
      const copyBeforeButtonEnter = calls('translation_copy').length;
      const pinBtn = screen.getByRole('button', { name: 'Pin translation region' });
      pinBtn.focus();
      expect(fireEvent.keyDown(pinBtn, { key: 'Enter' })).toBe(true);
      expect(calls('translation_copy')).toHaveLength(copyBeforeButtonEnter);
      source().focus();

      // ArrowUp moves back to secondary.
      fireEvent.keyDown(source(), { key: 'ArrowUp' });
      expect(resultRow('secondary').dataset.selected).toBe('true');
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

  it('supports flat bottom-bar speech playback, session-only engine switching, and shared keyboard shortcuts popover', async () => {
    await mount();
    vi.useFakeTimers();
    try {
      await triggerAutoTranslate('Speak this');
      await act(async () => { await Promise.resolve(); });
      const speakBtn = footerBar().querySelector<HTMLButtonElement>('[data-action="speak"] button')!;
      expect(speakBtn).toBeTruthy();
      await act(async () => { fireEvent.click(speakBtn); });
      expect(calls('speech_speak').at(-1)?.[1]).toEqual({
        text: 'Synthetic translation 1',
        language: 'en',
        scope: 'standalone',
        recordId: null,
        tab: 'primary',
      });
      // Active speech switches the flat Speak button to 1-click Stop in place.
      await emit('speech_state_changed', { speaking: true, scope: 'standalone', recordId: null, tab: 'primary' });
      const stopBtn = within(footerBar()).getByRole('button', { name: 'Stop speaking' });
      fireEvent.click(stopBtn);
      expect(calls('speech_stop')).toHaveLength(1);
      // Switching item while speaking also stops playback.
      await emit('speech_state_changed', { speaking: true, scope: 'standalone', recordId: null, tab: 'primary' });
      fireEvent.keyDown(source(), { key: 'ArrowDown' });
      expect(calls('speech_stop')).toHaveLength(2);
      await emit('speech_state_changed', { speaking: false, scope: null, recordId: null, tab: null });

      // Clicking the clipboard-style keyboard button opens the shared ShortcutsPopover.
      fireEvent.click(shortcutsButton());
      const shortcutsDialog = screen.getByRole('dialog', { name: 'HotKey' });
      const shortcutRows = Array.from(shortcutsDialog.querySelectorAll<HTMLElement>('.history-shortcuts-row')).map((row) => ({
        label: row.querySelector('.history-shortcut-label')?.textContent,
        keys: Array.from(row.querySelectorAll('kbd')).map((el) => el.textContent),
      }));
      expect(shortcutRows).toContainEqual({ label: 'Copy', keys: ['↵'] });
      expect(shortcutRows).toContainEqual({ label: 'Paste', keys: ['⌘', '↵'] });
      expect(shortcutRows).toContainEqual({ label: 'Switch Result', keys: ['↑', '↓'] });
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
          text: 'Speak this',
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
      expect(headerSourceBtn().getByRole('button', { name: 'Source language: Japanese' }).getAttribute('title')).toBe('Detected: Japanese');
      expect(footerBar().querySelector('.translation-footer-meta-text')?.textContent).toBe('Microsoft Edge Translate');
      fireEvent.change(source(), { target: { value: 'Bonjour le monde' } });
      expect(headerSourceBtn().getByRole('button', { name: 'Source language: Auto-Detect' }).getAttribute('title')).toBeNull();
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

      fireEvent.keyDown(source(), { key: 'w', code: 'KeyW', metaKey: true });
      expect(calls('window_hide').at(-1)).toEqual(['window_hide', { region: 'translation' }]);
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
      expect(row.minHeight).toBe('40px');
      expect(row.height).not.toBe('40px');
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
});
