// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount } from './harness';
import type { TranslationOutput } from '../../src/shared/contracts';

const source = () => screen.getByRole('textbox', { name: 'Source text' }) as HTMLTextAreaElement;
const resultRow = (item: 'primary' | 'secondary' | 'source') => document.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${item}"]`)!;
function openDetailLanguagePicker() {
  fireEvent.click(document.querySelector<HTMLButtonElement>('.translation-detail-toolbar [data-action="language"] button')!);
}
const summaryPills = (side: 'source' | 'primary' | 'secondary') => document.querySelector<HTMLElement>(`.translation-language-summary-row[data-side="${side}"] .translation-language-summary-pills`)!;

const result = (text: string, id = 'translation-runtime'): TranslationOutput => ({
  id,
  text,
  sourceLanguage: 'auto',
  translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
  targetLanguages: ['en', 'zh-CN'],
  translations: [`Translated ${text}`, 'Second result'],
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
}

function deferred() {
  let resolve!: (value: TranslationOutput) => void;
  const promise = new Promise<TranslationOutput>((done) => { resolve = done; });
  return { promise, resolve };
}

describe('live translation bridge', () => {
  it('keeps a failed Apple request on-device with alternate-engine buttons when auto-fallback is off, and shows single Retry when auto-fallback is on', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences.engine = 'apple';
    bridge.snapshot.translationPreferences.autoFallback = false;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'translation_run' && (args as { retryEngine?: string }).retryEngine !== 'edge') {
        throw 'Apple Translate language pack is not downloaded.';
      }
      return original(name, args);
    });
    const user = userEvent.setup();
    const firstView = await mount();
    await submitSelection('Synthetic input');
    expect((await screen.findByRole('alert')).textContent).toBe('Apple Translate language pack not downloaded');
    expect(calls('translation_run')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(document.querySelector('.translation-retry-keycap')?.textContent).toBe('Space');
    expect(screen.getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Retry with Google' })).toBeTruthy();
    await user.click(screen.getByRole('button', { name: 'Open Translation Languages Settings' }));
    expect(calls('translation_language_settings_open')).toHaveLength(1);
    expect(calls('translation_run')).toHaveLength(1);
    await user.click(screen.getByRole('button', { name: 'Retry with Microsoft' }));
    await waitFor(() => expect(calls('translation_run').at(-1)?.[1]).toMatchObject({ retryEngine: 'edge' }));
    firstView.unmount();

    // When auto-fallback is enabled and all engines fail, show concise failure and a single Retry button (no engine switches).
    bridge.snapshot.translationPreferences.autoFallback = true;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'translation_run') {
        throw 'All translation services failed.';
      }
      return original(name, args);
    });
    await mount();
    await submitSelection('All engines failed');
    expect((await screen.findByRole('alert')).textContent).toBe('All translation services failed');
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Retry with Microsoft' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Retry with Google' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Open Translation Languages Settings' })).toBeNull();
  });

  it('renders translated output and copies or pastes it via standalone workflow', async () => {
    await mount();
    await submitSelection('Synthetic input');
    await waitFor(() => expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1'));
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });
    expect(calls('window_hide')).toHaveLength(0);
    expect(calls('translation_run').at(-1)?.[1]).toEqual({ text: 'Synthetic input', source: 'auto', targets: ['en', 'zh-CN'], scope: 'standalone' });
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter' }); });
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Synthetic translation 1' });
  });

  it('immediately retranslates only the changed target on its own lane', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Switch language');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]).toEqual({ text: 'Switch language', source: 'auto', targets: ['de'], scope: 'standalone', lane: 'primary' });
  });

  it('keeps unaffected items visible with local centered loading while a target switch is pending and restores focus to the active target', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Keep other column');
    await waitFor(() => expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1'));
    const pending = deferred(); const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? pending.promise : invoke(name, args));
    fireEvent.click(resultRow('secondary'));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(document.querySelector('.translation-body')).toBeTruthy();
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    expect(resultRow('secondary').dataset.pending).toBe('true');
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('Translating…');
    expect(document.querySelector<HTMLElement>('.translation-detail-loading')?.dataset.state).toBe('loading');
    expect(document.querySelector('.translation-detail-loading .translation-empty-art')).toBeTruthy();
    expect(screen.getByRole('progressbar')).toBeTruthy();
    await act(async () => pending.resolve({ ...result('Keep other column'), targetLanguages: ['fr'], translations: ['French result'] }));
    expect(resultRow('secondary').dataset.selected).toBe('true');
    expect(screen.getByRole('region', { name: 'Secondary language' }).textContent).toBe('French result');
  });

  it('retranslates both targets when the source language changes', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Source switch');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    fireEvent.click(resultRow('source'));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]?.source).toBe('de');
    expect(calls('translation_run')[1][1]).not.toHaveProperty('reuseTargetIndex');
  });

  it('does not request for an empty input or the same chosen language', async () => {
    const user = userEvent.setup(); await mount();
    expect(calls('translation_run')).toHaveLength(0);
    await submitSelection('Same language');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'English' }));
    expect(calls('translation_run')).toHaveLength(1);
  });

  it('swaps primary and secondary languages immediately from session cache without re-translating', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Swap targets');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    fireEvent.click(resultRow('secondary'));
    openDetailLanguagePicker();
    expect(screen.queryByRole('option', { name: 'None' })).toBeNull();
    await user.click(screen.getByRole('option', { name: 'English' }));
    expect(calls('translation_run')).toHaveLength(1);
    expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('Primary');
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 2');
    expect(resultRow('secondary').querySelector('.translation-result-lang')?.textContent).toBe('Secondary');
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    expect(summaryPills('primary').textContent).toBe('Chinese (Simplified)');
    expect(summaryPills('secondary').textContent).toBe('English');
  });

  it('consumes selected text on first connection and translates automatically', async () => {
    let context: unknown = { text: 'Synthetic selection', error: null };
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take') { const next = context; context = null; return Promise.resolve(next); }
      return invoke(name, args);
    });
    await mount();
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    expect(source().value).toBe('Synthetic selection');
    expect(calls('translation_run')[0][1]).toEqual({ text: 'Synthetic selection', source: 'auto', targets: ['en', 'zh-CN'], scope: 'standalone' });
    await emit('selection_ready', null);
    expect(calls('translation_run')).toHaveLength(1);
  });

  it('opens a blank draft without a network request when there is no selection', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    await mount(); fireEvent.change(source(), { target: { value: 'Prior draft' } });
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'selection_take' ? Promise.resolve({ text: '', error: null }) : invoke(name, args));
    await emit('selection_ready', null);
    expect(source().value).toBe(''); expect(calls('translation_run')).toHaveLength(0);
  });

  it('commits a blank input and cleared results before presenting a new selection summon', async () => {
    await mount();
    await submitSelection('Previous selected text');
    await waitFor(() => expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1'));
    const invoke = bridge.invoke.getMockImplementation()!;
    let presentedClean = false;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take') return Promise.resolve({ text: '', error: null, presentationId: 7 });
      if (name === 'selection_present') {
        presentedClean = source().value === ''
          && Boolean(document.querySelector('.translation-empty'))
          && document.querySelectorAll('.translation-result-row').length === 0;
      }
      return invoke(name, args);
    });
    await emit('selection_ready', null);
    expect(presentedClean).toBe(true);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(calls('selection_present').at(-1)?.[1]).toEqual({ presentationId: 7 });
    expect(calls('translation_run')).toHaveLength(1);
  });

  it('ignores an older selection reply that arrives after the newer summon', async () => {
    await mount();
    let resolveOld!: (value: unknown) => void;
    const old = new Promise((resolve) => { resolveOld = resolve; });
    const invoke = bridge.invoke.getMockImplementation()!;
    let takes = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take') return ++takes === 1 ? old : Promise.resolve({ text: 'New selection', error: null, presentationId: 9 });
      return invoke(name, args);
    });
    await emit('selection_ready', null);
    await emit('selection_ready', null);
    await waitFor(() => expect(calls('selection_present')).toHaveLength(1));
    await act(async () => resolveOld({ text: 'Old selection', error: null, presentationId: 8 }));
    expect(source().value).toBe('New selection');
    expect(calls('selection_present')[0][1]).toEqual({ presentationId: 9 });
    expect(calls('translation_run')).toHaveLength(1);
  });
});

describe('translation engine settings', () => {
  it('lists languages supported by the selected engine without silently replacing an unsupported target and omits None in secondary picker', async () => {
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    bridge.snapshot.translationPreferences.primaryLanguage = 'eo';
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    expect(screen.getByRole('button', { name: 'Primary Language: Esperanto' })).toBeTruthy();
    await user.click(screen.getByRole('button', { name: 'Secondary Language: Chinese (Simplified)' }));
    expect(screen.queryByRole('option', { name: 'None' })).toBeNull();
    await user.keyboard('{Escape}');
    await user.click(screen.getByRole('button', { name: 'Translation Service: Google Translate' }));
    await user.click(screen.getByRole('option', { name: 'Microsoft Translate' }));
    expect(screen.getByRole('button', { name: 'Primary Language: Esperanto (unavailable)' })).toBeTruthy();
    expect(screen.getByRole('status').textContent).toContain('not supported');
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ engine: 'edge' });
    expect(bridge.snapshot.translationPreferences.primaryLanguage).toBe('eo');
    await user.click(screen.getByRole('button', { name: 'Primary Language: Esperanto (unavailable)' }));
    expect(screen.queryByRole('option', { name: 'Esperanto' })).toBeNull();
    expect(screen.getByRole('option', { name: 'English' })).toBeTruthy();
  });

  it('offers Apple Translate and its local language settings on supported Macs', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    const serviceBtn = screen.getByRole('button', { name: 'Translation Service: Microsoft Translate' });
    expect(serviceBtn.querySelector('img.language-option-icon')).toBeTruthy();
    await user.click(serviceBtn);
    const appleOptionIcon = screen.getByRole('option', { name: 'Apple Translate' }).querySelector('.language-option-icon');
    expect(appleOptionIcon?.classList.contains('history-symbol')).toBe(true);
    expect(appleOptionIcon?.getAttribute('style')).toContain('url(');
    expect(screen.getByRole('option', { name: 'Microsoft Translate' }).querySelector('img.language-option-icon')).toBeTruthy();
    expect(screen.getByRole('option', { name: 'Google Translate' }).querySelector('img.language-option-icon')).toBeTruthy();
    await user.click(screen.getByRole('option', { name: 'Apple Translate' }));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ engine: 'apple' });
    expect(screen.getByRole('button', { name: 'Translation Service: Apple Translate' }).querySelector('.language-option-icon.history-symbol')).toBeTruthy();
    const autoFallbackToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Auto Fallback' });
    expect(autoFallbackToggle.checked).toBe(true);
    expect(document.querySelector('[data-setting-key="translation.engine"] .settings-field-subtitle')).toBeNull();
    await user.click(autoFallbackToggle);
    await waitFor(() => expect(autoFallbackToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ autoFallback: false });
    expect(document.querySelector('[data-setting-key="translation.engine"] .settings-field-subtitle')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Translation Service info' })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Open Translation Languages Settings' }));
    expect(calls('translation_language_settings_open')).toHaveLength(1);
  });

  it('offers only Edge and Google and sends the chosen engine to the backend', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    await user.click(screen.getByRole('button', { name: 'Translation Service: Microsoft Translate' }));
    expect(screen.getAllByRole('option').map((item) => item.textContent)).toEqual(['Microsoft Translate', 'Google Translate']);
    await user.click(screen.getByRole('option', { name: 'Google Translate' }));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ engine: 'google' });
  });

  it('shows unified Quick Translate shortcut in Global with default ⌥T and supports toggle, conflict rejection, and rebind', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const group = within(screen.getByRole('group', { name: 'Global' }));
    const quick = group.getByRole<HTMLInputElement>('checkbox', { name: 'Quick Translate' });
    const quickKey = group.getByRole('button', { name: /^Quick Translate Shortcut/i });
    expect(quickKey.textContent).toBe('⌥T');
    expect(group.queryByRole('checkbox', { name: 'Autofill Input' })).toBeNull();
    await user.click(quickKey);
    fireEvent.keyDown(window, { key: 't', code: 'KeyT', metaKey: true });
    const conflict = await screen.findByRole('alertdialog');
    expect(conflict.textContent).toContain('already assigned');
    await user.click(within(conflict).getByRole('button', { name: 'OK' }));
    expect(quickKey.textContent).toBe('⌥T');
    await user.click(quick);
    await waitFor(() => expect(quick.checked).toBe(false));
    expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'openTranslation', enabled: false });
    await user.click(quickKey);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(quickKey.textContent).toBe('⌘J'));
  });

  it('records a customizable shortcut without turning it on and keeps window shortcuts read-only', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const windowGroup = within(screen.getByRole('group', { name: 'Window' }));
    expect(windowGroup.queryAllByRole('checkbox')).toHaveLength(0);
    expect(windowGroup.queryAllByRole('button')).toHaveLength(0);
    const globalGroup = within(screen.getByRole('group', { name: 'Global' }));
    const toggle = globalGroup.getByRole<HTMLInputElement>('checkbox', { name: 'Quick Translate' });
    const recorder = globalGroup.getByRole<HTMLButtonElement>('button', { name: 'Quick Translate shortcut' });
    await user.click(toggle);
    expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'openTranslation', enabled: false });
    expect(recorder.disabled).toBe(false);
    expect(recorder.textContent).toBe('⌥T');
    await user.click(recorder);
    expect(recorder.textContent).toBe('Press shortcut');
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(recorder.textContent).toBe('⌘J'));
    expect(toggle.checked).toBe(false);
    await user.click(toggle);
    expect(toggle.checked).toBe(true);
    expect(recorder.textContent).toBe('⌘J');
  });

  it('rejects reserved Tab in customizable record recorder and ends capture on window blur', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const del = within(screen.getByRole('group', { name: 'Clipboard' })).getByRole('button', { name: 'Delete shortcut' });
    await user.click(del);
    await user.tab();
    expect((await screen.findByRole('alertdialog')).textContent).toContain('reserved for a built-in shortcut');
    await user.click(screen.getByRole('button', { name: 'OK' }));
    expect(del.textContent).toBe('⌘⌫');
    bridge.invoke.mockClear();
    const quick = screen.getByRole('button', { name: 'Quick Translate shortcut' });
    await user.click(quick);
    expect(quick.getAttribute('aria-pressed')).toBe('true');
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }]);
    fireEvent(window, new FocusEvent('blur'));
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }, { active: false }]);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    expect(calls('translation_shortcut_set')).toHaveLength(0);
  });

  it('places proxy toggle in the Proxy heading, dims dual cards while off, validates cleanly, and supports HTTP/HTTPS/SOCKS5 and scope toggles without races', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Network$/ }));
    const proxyRegion = screen.getByRole('region', { name: 'Proxy' });
    const toggle = within(proxyRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Use Custom Proxy' });
    expect(toggle.closest('.settings-section-heading')).toBeTruthy();
    expect(within(proxyRegion).queryByText('Use Custom Proxy')).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Proxy Scope' })).toBeNull();
    expect(toggle.checked).toBe(false);
    // Dual cards stay visible and dimmed/disabled when proxy is off (matching Capture and Quick Translate).
    const cards = proxyRegion.querySelector<HTMLElement>('.clipboard-capture-cards')!;
    expect(cards.dataset.dimmed).toBe('true');
    const hostInput = within(proxyRegion).getByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const portInput = within(proxyRegion).getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    const scopeGroup = within(proxyRegion).getByRole('group', { name: 'Proxy Scope' });
    expect(hostInput.closest('.settings-subrow')).toBeNull();
    expect(hostInput.disabled).toBe(true);
    expect(portInput.disabled).toBe(true);
    expect(within(scopeGroup).getByRole<HTMLInputElement>('checkbox', { name: 'Cloud Translation' }).disabled).toBe(true);

    // Toggling on with no saved URL enables controls, focuses host, and shows a calm status hint instead of bouncing back.
    await user.click(toggle);
    expect(toggle.checked).toBe(true);
    expect(cards.dataset.dimmed).toBeUndefined();
    expect(hostInput.disabled).toBe(false);
    expect(calls('translation_preferences_set')).toHaveLength(0);
    await waitFor(() => expect(hostInput).toBe(document.activeElement));
    expect(screen.getByRole('status').textContent).toContain('using the system proxy for now');
    expect(screen.queryByRole('alert')).toBeNull();

    // Credentials are flagged immediately and never persisted.
    fireEvent.change(hostInput, { target: { value: 'user:pass@127.0.0.1:7890' } });
    expect((await screen.findByRole('alert')).textContent).toContain('Proxy URLs cannot include a username or password.');
    expect(hostInput.getAttribute('aria-invalid')).toBe('true');
    expect(portInput.getAttribute('aria-invalid')).toBe('false');
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Turning off while still pending discards invalid draft cleanly with no IPC call and dims controls.
    await user.click(toggle);
    expect(toggle.checked).toBe(false);
    expect(hostInput.disabled).toBe(true);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Re-open, enter host & port, verify error handling on rejected save, then succeed on Enter.
    await user.click(toggle);
    const reopenedHost = screen.getByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const reopenedPort = screen.getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    fireEvent.change(reopenedHost, { target: { value: '127.0.0.1' } });
    fireEvent.change(reopenedPort, { target: { value: '1082' } });
    expect(calls('translation_preferences_set')).toHaveLength(0);
    // Pasting host:port replaces existing port too.
    fireEvent.change(reopenedHost, { target: { value: '127.0.0.1:7890' } });
    expect(reopenedHost.value).toBe('127.0.0.1');
    expect(reopenedPort.value).toBe('7890');

    bridge.invoke.mockRejectedValueOnce('proxy_url');
    reopenedHost.focus();
    await user.keyboard('{Enter}');
    expect((await screen.findByRole('alert')).textContent).toBe('Enter a valid proxy host and port.');
    expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(false);
    expect(reopenedHost.value).toBe('127.0.0.1');
    expect(reopenedPort.value).toBe('7890');

    await user.keyboard('{Enter}');
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(true));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyUrl: 'http://127.0.0.1:7890', proxyEnabled: true });

    // Switch protocol to SOCKS5 via shared SearchableDropdown (with keyboard navigation & saved update).
    await user.click(screen.getByRole('button', { name: 'Proxy Protocol: HTTP' }));
    await user.keyboard('{ArrowDown}{ArrowDown}{Enter}');
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('socks5://127.0.0.1:7890'));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyUrl: 'socks5://127.0.0.1:7890' });

    // Proxy Scope switches live in the second card under Proxy and serialize rapid consecutive clicks.
    const translationScope = within(scopeGroup).getByRole<HTMLInputElement>('checkbox', { name: 'Cloud Translation' });
    const linkPreviewScope = within(scopeGroup).getByRole<HTMLInputElement>('checkbox', { name: 'Web Page Info' });
    expect(translationScope.checked).toBe(true);
    expect(linkPreviewScope.checked).toBe(true);
    await user.click(linkPreviewScope);
    await user.click(translationScope);
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      translation: false,
      linkPreview: false,
    }));
    expect(within(scopeGroup).getByRole('status').textContent).toContain('all traffic follows the system proxy');

    // Full URL paste updates protocol, host, and port together.
    fireEvent.change(reopenedHost, { target: { value: 'https://example.test:8443' } });
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    reopenedHost.focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('https://example.test:8443'));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyUrl: 'https://example.test:8443' });
    expect(document.activeElement).toBe(reopenedHost);

    vi.useFakeTimers();
    try {
      // Clearing while enabled does not fire an invalid empty-URL auto-save; blurring surfaces host validation.
      const beforeClear = calls('translation_preferences_set').length;
      fireEvent.change(reopenedHost, { target: { value: '' } });
      fireEvent.change(reopenedPort, { target: { value: '' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('translation_preferences_set')).toHaveLength(beforeClear);
      expect(screen.queryByRole('alert')).toBeNull();
      fireEvent.blur(reopenedHost);
      expect(screen.getByRole('alert').textContent).toBe('Enter a valid proxy host and port.');
      expect(reopenedHost.getAttribute('aria-invalid')).toBe('true');
      expect(reopenedPort.getAttribute('aria-invalid')).toBe('false');
      fireEvent.keyDown(reopenedHost, { key: 'Escape' });
      expect(reopenedHost.value).toBe('example.test');
      expect(reopenedPort.value).toBe('8443');
      expect(screen.queryByRole('alert')).toBeNull();

      const beforeAutoSave = calls('translation_preferences_set').length;
      fireEvent.change(reopenedHost, { target: { value: 'auto.example.test' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('translation_preferences_set')).toHaveLength(beforeAutoSave);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('https://auto.example.test:8443');
      expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyUrl: 'https://auto.example.test:8443' });

      bridge.invoke.mockRejectedValueOnce('storage_io');
      fireEvent.change(reopenedHost, { target: { value: 'other.example.test' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(screen.getByRole('alert').textContent).toContain('Could not save proxy settings.');
      const countAfterFailure = calls('translation_preferences_set').length;
      await act(async () => { await vi.advanceTimersByTimeAsync(4000); });
      expect(calls('translation_preferences_set')).toHaveLength(countAfterFailure);
      expect(toggle.checked).toBe(true);
      expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('https://auto.example.test:8443');
      expect(reopenedHost.value).toBe('other.example.test');
      fireEvent.keyDown(reopenedHost, { key: 'Escape' });
      expect(reopenedHost.value).toBe('auto.example.test');
      expect(screen.queryByRole('alert')).toBeNull();
    } finally {
      vi.useRealTimers();
    }

    // Disabling dims and disables the proxy cards; re-enabling immediately restores and persists the saved URL.
    await user.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyEnabled: false });
    expect(cards.dataset.dimmed).toBe('true');
    expect(reopenedHost.disabled).toBe(true);

    await user.click(toggle);
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(true));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyEnabled: true, proxyUrl: 'https://auto.example.test:8443' });
    expect(reopenedHost.disabled).toBe(false);
    expect(reopenedHost.value).toBe('auto.example.test');
  });

  it('manages Quick Translate options and Accessibility prompt in sync with Shortcuts', async () => {
    bridge.snapshot.accessibility = false;
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    const quickRegion = screen.getByRole('region', { name: 'Quick Translate' });
    expect(screen.queryByRole('region', { name: 'Shortcuts' })).toBeNull();

    const masterToggle = within(quickRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Enable Quick Translate' });
    const rows = Array.from(quickRegion.querySelectorAll<HTMLElement>('.settings-search-row'));
    expect(rows[0]?.dataset.settingKey).toBe('translation.windowPosition');
    expect(rows[1]?.dataset.settingKey).toBe('translation.autofillSelectedText');
    const windowPositionPicker = within(quickRegion).getByRole<HTMLButtonElement>('button', { name: /^Window Position:/i });
    const autofillToggle = within(quickRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Autofill Selected Text' });
    expect(masterToggle.checked).toBe(true);
    expect(windowPositionPicker.textContent).toContain('Screen Center');
    expect(windowPositionPicker.disabled).toBe(false);
    expect(autofillToggle.checked).toBe(true);

    // Changing Quick Translate window position persists via translation_preferences_set.
    await user.click(windowPositionPicker);
    await user.click(screen.getByRole('option', { name: 'Follow Mouse' }));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ windowPositionMode: 'mouse' });
    await waitFor(() => expect(within(quickRegion).getByRole('button', { name: /^Window Position:/i }).textContent).toContain('Follow Mouse'));

    // Accessibility prompt shows when autofill is enabled and permission is missing.
    const requestBtn = within(quickRegion).getByRole('button', { name: 'Request permission' });
    await user.click(requestBtn);
    expect(calls('permission_request')).toHaveLength(1);

    // Turning off Autofill hides Accessibility prompt.
    await user.click(autofillToggle);
    await waitFor(() => expect(autofillToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ autofillSelectedText: false });
    expect(within(quickRegion).queryByRole('button', { name: 'Request permission' })).toBeNull();

    // Turning Autofill back on re-shows Accessibility prompt.
    await user.click(autofillToggle);
    await waitFor(() => expect(autofillToggle.checked).toBe(true));
    expect(within(quickRegion).getByRole('button', { name: 'Request permission' })).toBeTruthy();

    // Turning off Quick Translate dims and disables child controls and hides Accessibility prompt.
    await user.click(masterToggle);
    await waitFor(() => expect(masterToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ quickTranslateEnabled: false });
    expect(within(quickRegion).getByRole<HTMLButtonElement>('button', { name: /^Window Position:/i }).disabled).toBe(true);
    expect(autofillToggle.disabled).toBe(true);
    expect(within(quickRegion).queryByRole('button', { name: 'Request permission' })).toBeNull();

    // Syncs bidirectionally with Shortcuts -> Global -> Quick Translate while keeping Clipboard -> Translate enabled.
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const globalQuickToggle = within(screen.getByRole('group', { name: 'Global' })).getByRole<HTMLInputElement>('checkbox', { name: 'Quick Translate' });
    const recordTranslateToggle = within(screen.getByRole('group', { name: 'Clipboard' })).getByRole<HTMLInputElement>('checkbox', { name: 'Translate' });
    expect(globalQuickToggle.checked).toBe(false);
    expect(recordTranslateToggle.checked).toBe(true);
    await user.click(globalQuickToggle);
    await waitFor(() => expect(globalQuickToggle.checked).toBe(true));

    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Enable Quick Translate' }).checked).toBe(true);
  });

  it('rebinds Quick Translate without taking the clipboard shortcut and hides retired groups', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    expect(screen.getByRole('heading', { name: 'Translation' })).toBeTruthy();
    for (const name of ['Service & Languages', 'Quick Translate']) expect(screen.getByRole('region', { name })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Shortcuts' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Connection' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'History & Storage' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Actions shortcut' })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('button', { name: 'Open Translation History shortcut' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Switch Record View shortcut' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Quick Translate' })).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Window' })).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    const quickRecorder = within(screen.getByRole('group', { name: 'Global' })).getByRole('button', { name: 'Quick Translate shortcut' });
    fireEvent.click(quickRecorder);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'openTranslation', binding: { code: 'KeyJ', modifiers: ['meta'] } }));
    fireEvent.click(quickRecorder);
    fireEvent.keyDown(window, { key: '`', code: 'Backquote', ctrlKey: true });
    expect((await screen.findByRole('alertdialog')).textContent).toContain('Already assigned to Open Clipboard.');
    expect(document.activeElement?.textContent).toBe('OK');
    fireEvent.click(screen.getByRole('button', { name: 'OK' }));
    fireEvent.click(within(screen.getByRole('region', { name: 'Global' })).getByRole('button', { name: 'Restore Default Shortcuts' }));
    await waitFor(() => expect(calls('translation_shortcuts_restore')).toHaveLength(1));
  });

  it('keeps standalone translation focus and shortcuts alive after retry or body focus', async () => {
    bridge.snapshot.window.standaloneTranslationVisible = true;
    bridge.snapshot.window.clipboardVisible = false;
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.primaryLanguage = 'zh-CN';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'ja';
    let attempt = 0;
    const origInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        attempt += 1;
        if (attempt === 1) return Promise.reject('network_timeout');
        return Promise.resolve({
          id: 'retry-ok',
          text: 'hello',
          sourceLanguage: 'en',
          targetLanguages: ['zh-CN', 'ja'],
          translations: ['你好', 'こんにちは'],
          translation: { engine: 'google', requestedSource: 'auto', strategyVersion: 1, detections: [] },
        });
      }
      return origInvoke(name, args);
    });
    await mount('translation');
    await submitSelection('hello');
    const retryGoogle = await screen.findByRole('button', { name: 'Retry with Google' });
    act(() => retryGoogle.focus());
    fireEvent.click(retryGoogle);
    expect(document.activeElement).toBe(resultRow('primary'));
    await waitFor(() => expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('你好'));
    expect(document.activeElement).toBe(resultRow('primary'));

    // Opening a FloatingPanel language picker from detail toolbar and clicking outside restores focus to the active result row.
    const focusedSpy = vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    try {
      const primaryPicker = document.querySelector<HTMLButtonElement>('.translation-detail-toolbar [data-action="language"] button')!;
      fireEvent.click(primaryPicker);
      expect(await screen.findByRole('dialog', { name: 'Primary language' })).toBeTruthy();
      act(() => { (document.activeElement as HTMLElement | null)?.blur(); });
      fireEvent.pointerDown(document.body);
      await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Primary language' })).toBeNull());
      await flushFrames();
      expect(document.activeElement).toBe(resultRow('primary'));
    } finally {
      focusedSpy.mockRestore();
    }

    // Even if focus slips to document.body, standalone window-level shortcuts (⌘C copy / Esc hide) still fire.
    act(() => { (document.activeElement as HTMLElement | null)?.blur(); });
    expect(document.activeElement).toBe(document.body);
    fireEvent.keyDown(window, { key: 'c', code: 'KeyC', metaKey: true });
    await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(1));
    expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '你好' });
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation' }));
  });

  it('hydrates Apple Translate language pickers from runtime app_snapshot appleLanguages', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences.engine = 'apple';
    bridge.snapshot.appleLanguages = [
      { code: 'en', name: 'English', source: true, target: true },
      { code: 'zh-CN', name: 'Chinese (Simplified)', source: true, target: true },
      { code: 'da', name: 'Danish', source: true, target: true },
      { code: 'zh-HK', name: 'Chinese (Hong Kong)', source: true, target: true },
    ];
    await mount();
    await submitSelection('Hello Apple');
    await waitFor(() => expect(resultRow('source')).toBeTruthy());
    fireEvent.click(resultRow('source'));
    openDetailLanguagePicker();
    const dialog = await screen.findByRole('dialog', { name: 'Source language' });
    expect(within(dialog).getByRole('option', { name: 'Danish' })).toBeTruthy();
    expect(within(dialog).getByRole('option', { name: 'Chinese (Hong Kong)' })).toBeTruthy();
  });

  it('localizes language pickers, bilingual search, result tags, and backend errors in Simplified Chinese', async () => {
    const user = userEvent.setup();
    bridge.snapshot.locale = 'zh-CN';
    bridge.snapshot.translationPreferences.primaryLanguage = 'pt';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'en';
    const settingsView = await mount('settings');
    await user.click(screen.getByRole('button', { name: '翻译' }));

    expect(screen.getByRole('button', { name: '源语言: 自动检测' })).toBeTruthy();
    const primaryPicker = screen.getByRole('button', { name: '首选语言: 葡萄牙语（巴西）' });
    expect(primaryPicker).toBeTruthy();
    expect(screen.getByRole('button', { name: '次选语言: 英语' })).toBeTruthy();

    // Searching by English name or Chinese alias finds localized options.
    await user.click(primaryPicker);
    const search = screen.getByRole('combobox', { name: '搜索语言或代码…' });
    await user.type(search, 'japanese');
    expect(screen.getByRole('option', { name: '日语' })).toBeTruthy();
    await user.clear(search);
    await user.type(search, '中文');
    await user.click(screen.getByRole('option', { name: '简体中文' }));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ primaryLanguage: 'zh-CN' });
    settingsView.unmount();

    // Standalone window shows localized result language tags, detected source, and localized backend error.
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences.engine = 'apple';
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.primaryLanguage = 'pt';
    bridge.snapshot.translationPreferences.secondaryLanguage = 'en';
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name, args) => {
      if (name === 'translation_run') {
        return Promise.resolve({
          partial: {
            id: 'zh-err-1',
            translations: ['', 'Hello world'],
            sourceLanguage: 'zh-CN',
            errors: ['Apple Translate language pack is not downloaded.', null],
          },
        });
      }
      return baseInvoke(name, args);
    });

    await mount('translation');
    fireEvent.change(screen.getByRole('textbox', { name: '原文' }), { target: { value: '你好世界' } });
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('尚未下载 Apple Translate 语言包'), { timeout: 2000 });
    expect(screen.getByRole('button', { name: '打开翻译语言设置' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '用 Microsoft 重试' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '用 Google 重试' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '重试' })).toBeTruthy();
    expect(document.querySelector('.translation-retry-hint')?.textContent).toBe('点击重试或键入Space重试');
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('翻译失败');
    expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('首选译文');
    expect(resultRow('secondary').querySelector('.translation-result-lang')?.textContent).toBe('次选译文');
    expect(resultRow('source').querySelector('.translation-result-lang')?.textContent).toBe('原文');
    expect(Array.from(summaryPills('source').querySelectorAll('.translation-language-pill')).map((el) => el.textContent)).toEqual(['自动检测', '简体中文']);
    expect(summaryPills('primary').textContent).toBe('葡萄牙语（巴西）');
    expect(summaryPills('secondary').textContent).toBe('英语');
    fireEvent.click(resultRow('source'));
    expect(screen.getByRole('button', { name: '源语言: 自动检测 · 简体中文' }).getAttribute('aria-description')).toBe('已检测: 简体中文');
  });

  it('syncs runtime provider languages split from the heavy static catalog', async () => {
    const { setRuntimeProviderLanguages, resetRuntimeProviderLanguages } = await import('../../src/shared/runtimeLanguages');
    const { providerLanguages, supportsLanguage } = await import('../../src/shared/languages');
    try {
      setRuntimeProviderLanguages('apple', [
        { code: 'en', name: 'English', source: true, target: true },
        { code: 'ja', name: 'Japanese', source: true, target: true },
      ]);
      expect(supportsLanguage('apple', 'target', 'ja')).toBe(true);
      expect(supportsLanguage('apple', 'target', 'fr')).toBe(false);
      expect(providerLanguages('apple', 'target', 'en').map((item) => item.code)).toEqual(['en', 'ja']);
    } finally {
      resetRuntimeProviderLanguages();
    }
  });
});
