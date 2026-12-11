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
    await user.click(screen.getByRole('button', { name: 'Open System Settings' }));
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
    expect(screen.queryByRole('button', { name: 'Open System Settings' })).toBeNull();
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
    expect(screen.getByRole('status').textContent).toContain('automatically fall back to another service');
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ engine: 'edge' });
    expect(bridge.snapshot.translationPreferences.primaryLanguage).toBe('eo');
    // Turning off Auto Fallback switches the notice to the blocking unsupported-language warning.
    await user.click(screen.getByRole('checkbox', { name: 'Auto Fallback' }));
    await waitFor(() => expect(screen.getByRole('status').textContent).toContain('Choose supported languages to translate'));
    await user.click(screen.getByRole('checkbox', { name: 'Auto Fallback' }));
    await waitFor(() => expect(screen.getByRole('status').textContent).toContain('automatically fall back to another service'));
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
    await user.click(screen.getByRole('button', { name: 'Open System Settings' }));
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

  it('shows unified Quick Translate shortcut in Global with default F1, supports direct click-to-rerecord and clear focus restoration, and rejects conflicts', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const group = within(screen.getByRole('group', { name: 'Global' }));
    // No checkboxes in Global shortcuts; bound shortcut button starts recording directly.
    expect(group.queryAllByRole('checkbox')).toHaveLength(0);
    const boundTrigger = group.getByRole('button', { name: 'Quick Translate shortcut: F1' });
    expect(boundTrigger.textContent).toBe('F1');

    // Direct click on bound keycaps enters recording mode without deleting first, and rejects conflicts cleanly.
    await user.click(boundTrigger);
    expect(boundTrigger.textContent).toBe('Press shortcut');
    fireEvent.keyDown(window, { key: 't', code: 'KeyT', metaKey: true });
    const conflict = await screen.findByRole('alert');
    expect(conflict.textContent).toContain('already assigned');
    expect(group.getByRole('button', { name: 'Quick Translate shortcut: F1' })).toBeTruthy();

    // Clearing the shortcut moves focus onto the newly shown Add Shortcut recorder button.
    await user.click(group.getByRole('button', { name: 'Clear Quick Translate shortcut' }));
    expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'openTranslation', binding: null });
    const quickKey = await group.findByRole('button', { name: /^Quick Translate shortcut/i });
    expect(quickKey.textContent).toBe('Add Shortcut');
    expect(document.activeElement).toBe(quickKey);
    expect(group.queryByRole('button', { name: 'Clear Quick Translate shortcut' })).toBeNull();
    await user.click(quickKey);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(group.getByRole('button', { name: 'Quick Translate shortcut: ⌘ J' }).textContent).toBe('⌘J'));
    expect(group.getByRole('button', { name: 'Clear Quick Translate shortcut' })).toBeTruthy();
  });

  it('dims inactive global shortcuts without subtitle hints, keeps them editable, and keeps non-global shortcuts read-only', async () => {
    bridge.snapshot.translationPreferences.quickTranslateEnabled = false;
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    for (const groupName of ['Window', 'Clipboard', 'Quick Translate']) {
      expect(screen.queryByRole('group', { name: groupName })).toBeNull();
      await user.click(screen.getByRole('button', { name: new RegExp(`^${groupName}\\d+$`) }));
      const group = within(screen.getByRole('group', { name: groupName }));
      expect(group.queryAllByRole('checkbox')).toHaveLength(0);
      expect(group.queryAllByRole('button')).toHaveLength(0);
    }
    const globalEl = screen.getByRole('group', { name: 'Global' });
    const quickRow = globalEl.querySelector<HTMLElement>('[data-setting-key="shortcuts.openTranslation"] .settings-shortcut-row')!;
    const screenshotRow = globalEl.querySelector<HTMLElement>('[data-setting-key="shortcuts.screenshotTranslation"] .settings-shortcut-row')!;
    const clipboardRow = globalEl.querySelector<HTMLElement>('[data-setting-key="shortcuts.globalClipboard"] .settings-shortcut-row')!;
    expect(quickRow.dataset.dimmed).toBe('true');
    expect(screenshotRow.dataset.dimmed).toBeUndefined();
    expect(clipboardRow.dataset.dimmed).toBeUndefined();
    expect(within(quickRow).getByText('Turned off in Translation settings')).toBeTruthy();

    // Inactive global shortcut is still deletable & re-bindable without changing feature enablement.
    await user.click(within(quickRow).getByRole('button', { name: 'Clear Quick Translate shortcut' }));
    const recorder = await within(quickRow).findByRole('button', { name: 'Quick Translate shortcut' });
    await user.click(recorder);
    expect(recorder.textContent).toBe('Press shortcut');
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(within(quickRow).getByLabelText('Quick Translate shortcut: ⌘ J').textContent).toBe('⌘J'));
    expect(bridge.snapshot.translationPreferences.quickTranslateEnabled).toBe(false);
    expect(quickRow.dataset.dimmed).toBe('true');
  });

  it('ends global shortcut capture cleanly on window blur', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    await user.click(screen.getByRole('button', { name: 'Clear Quick Translate shortcut' }));
    const quick = await screen.findByRole('button', { name: 'Quick Translate shortcut' });
    bridge.invoke.mockClear();
    await user.click(quick);
    expect(quick.getAttribute('aria-pressed')).toBe('true');
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }]);
    fireEvent(window, new FocusEvent('blur'));
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }, { active: false }]);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    expect(calls('translation_shortcut_set')).toHaveLength(0);
  });

  it('keeps proxy server editable without format checks, probes independent Microsoft/Google/Web Page Info scopes, and resets scopes on server edits', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Advanced' }));
    const proxyRegion = screen.getByRole('region', { name: 'Proxy' });
    expect(within(proxyRegion).queryByRole('checkbox', { name: 'Use Custom Proxy' })).toBeNull();
    expect(within(proxyRegion).queryByRole('checkbox', { name: 'Cloud Translation' })).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Proxy Scope' })).toBeNull();
    expect(proxyRegion.querySelectorAll('.settings-group')).toHaveLength(1);

    const hostInput = within(proxyRegion).getByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const portInput = within(proxyRegion).getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    const microsoftScope = within(proxyRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' });
    const googleScope = within(proxyRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Google Translate' });
    const linkPreviewScope = within(proxyRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Web Page Info' });
    expect(hostInput.closest('.settings-subrow')).toBeNull();
    expect(hostInput.disabled).toBe(false);
    expect(portInput.disabled).toBe(false);
    // Scopes default to off and stay disabled until a server host is entered.
    expect(microsoftScope.checked).toBe(false);
    expect(googleScope.checked).toBe(false);
    expect(linkPreviewScope.checked).toBe(false);
    expect(microsoftScope.disabled).toBe(true);
    expect(googleScope.disabled).toBe(true);
    expect(linkPreviewScope.disabled).toBe(true);
    expect(screen.queryByRole('alert')).toBeNull();

    // Credentials are rejected immediately with red border + inline helper note (no role="alert") and keep scopes disabled.
    fireEvent.change(hostInput, { target: { value: 'user:pass@127.0.0.1:7890' } });
    expect(screen.queryByRole('alert')).toBeNull();
    expect(within(proxyRegion).getByText('Proxy URLs with a username or password aren’t supported.')).toBeTruthy();
    expect(hostInput.getAttribute('aria-invalid')).toBe('true');
    expect(hostInput.closest('.settings-proxy-bar')?.getAttribute('data-invalid')).toBe('true');
    expect(microsoftScope.disabled).toBe(true);
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Pressing Escape discards credentials draft cleanly with no IPC call.
    fireEvent.keyDown(hostInput, { key: 'Escape' });
    expect(hostInput.value).toBe('');
    expect(hostInput.getAttribute('aria-invalid')).toBe('false');
    expect(hostInput.closest('.settings-proxy-bar')?.getAttribute('data-invalid')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(calls('translation_preferences_set')).toHaveLength(0);

    // Invalid port marks bar invalid with inline port hint and keeps scopes disabled.
    fireEvent.change(hostInput, { target: { value: '127.0.0.1' } });
    fireEvent.change(portInput, { target: { value: 'abc' } });
    expect(hostInput.closest('.settings-proxy-bar')?.getAttribute('data-invalid')).toBe('true');
    expect(portInput.getAttribute('aria-invalid')).toBe('true');
    expect(within(proxyRegion).getByText('Invalid proxy port. Enter a port between 1 and 65535.')).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(microsoftScope.disabled).toBe(true);
    expect(googleScope.disabled).toBe(true);
    expect(linkPreviewScope.disabled).toBe(true);

    // Valid port enables scopes; unreachable host fails probe cleanly with Unreachable.
    fireEvent.change(hostInput, { target: { value: 'not a host' } });
    fireEvent.change(portInput, { target: { value: '8888' } });
    expect(hostInput.closest('.settings-proxy-bar')?.getAttribute('data-invalid')).toBeNull();
    expect(microsoftScope.disabled).toBe(false);
    await user.click(microsoftScope);
    await waitFor(() => expect(calls('proxy_probe').at(-1)?.[1]).toEqual({
      scope: 'microsoft',
      proxyUrl: 'http://not a host:8888',
    }));
    await waitFor(() => expect(within(proxyRegion).getByText('Unreachable')).toBeTruthy());
    expect(microsoftScope.checked).toBe(false);
    expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: false,
      google: false,
      linkPreview: false,
    });

    // Pasting host:port updates both inputs and clears prior probe error.
    fireEvent.change(hostInput, { target: { value: '127.0.0.1:7890' } });
    expect(hostInput.value).toBe('127.0.0.1');
    expect(portInput.value).toBe('7890');
    expect(within(proxyRegion).queryByText('Unreachable')).toBeNull();

    hostInput.focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('http://127.0.0.1:7890'));
    expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(false);

    // Switch protocol to SOCKS5 via shared SearchableDropdown.
    await user.click(screen.getByRole('button', { name: 'Proxy Protocol: HTTP' }));
    await user.keyboard('{ArrowDown}{ArrowDown}{Enter}');
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('socks5://127.0.0.1:7890'));

    // Probe checks independently per scope: Microsoft & Google succeed in parallel with latencies; Web Page Info fails and reverts.
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let resolveMsProbe!: (value: { ok: boolean; latencyMs?: number }) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'proxy_probe') {
        const { scope } = args as { scope: string; proxyUrl: string };
        if (scope === 'microsoft') {
          return new Promise((resolve) => { resolveMsProbe = resolve; });
        }
        if (scope === 'google') {
          return Promise.resolve({ ok: true, latencyMs: 64 });
        }
        if (scope === 'linkPreview') {
          return Promise.resolve({ ok: false });
        }
      }
      return baseInvoke(name, args);
    });

    await user.click(microsoftScope);
    expect(microsoftScope.disabled).toBe(true);
    expect(microsoftScope.checked).toBe(true);
    expect(within(proxyRegion).getByText('Checking…')).toBeTruthy();

    // Google can be enabled in parallel while Microsoft is still probing.
    await user.click(googleScope);
    await waitFor(() => expect(within(proxyRegion).getByText('64 ms')).toBeTruthy());
    expect(googleScope.checked).toBe(true);
    expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: false,
      google: true,
      linkPreview: false,
    });

    await act(async () => { resolveMsProbe({ ok: true, latencyMs: 128 }); });
    await waitFor(() => expect(within(proxyRegion).getByText('128 ms')).toBeTruthy());
    expect(microsoftScope.disabled).toBe(false);
    expect(microsoftScope.checked).toBe(true);
    expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: true,
      google: true,
      linkPreview: false,
    });
    expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(true);

    // Failed probe on Web Page Info reverts switch and shows Unreachable without disturbing Microsoft/Google.
    await user.click(linkPreviewScope);
    await waitFor(() => expect(within(proxyRegion).getByText('Unreachable')).toBeTruthy());
    expect(linkPreviewScope.checked).toBe(false);
    expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: true,
      google: true,
      linkPreview: false,
    });

    // Unchecking Microsoft clears its latency badge immediately without probing.
    const probesBeforeUncheck = calls('proxy_probe').length;
    await user.click(microsoftScope);
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: false,
      google: true,
      linkPreview: false,
    }));
    expect(calls('proxy_probe')).toHaveLength(probesBeforeUncheck);
    expect(within(proxyRegion).queryByText('128 ms')).toBeNull();
    expect(within(proxyRegion).getByText('64 ms')).toBeTruthy();

    bridge.invoke.mockImplementation(baseInvoke);

    // Editing server address while Google is enabled resets all scopes to off and clears probe indicators.
    fireEvent.change(hostInput, { target: { value: 'https://example.test:8443' } });
    expect(googleScope.checked).toBe(false);
    expect(within(proxyRegion).queryByText('64 ms')).toBeNull();
    expect(within(proxyRegion).queryByText('Unreachable')).toBeNull();
    hostInput.focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('https://example.test:8443'));
    expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: false,
      google: false,
      linkPreview: false,
    });
    expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(false);
    expect(document.activeElement).toBe(hostInput);

    vi.useFakeTimers();
    try {
      const beforeAutoSave = calls('translation_preferences_set').length;
      fireEvent.change(hostInput, { target: { value: 'auto.example.test' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('translation_preferences_set')).toHaveLength(beforeAutoSave);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('https://auto.example.test:8443');

      bridge.invoke.mockRejectedValueOnce('storage_io');
      fireEvent.change(hostInput, { target: { value: 'other.example.test' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      const saveErrToast = screen.getByRole('alert');
      expect(saveErrToast.classList.contains('settings-toast')).toBe(true);
      expect(saveErrToast.textContent).toContain('Couldn’t save proxy settings.');
      const countAfterFailure = calls('translation_preferences_set').length;
      await act(async () => { await vi.advanceTimersByTimeAsync(3200); });
      expect(calls('translation_preferences_set')).toHaveLength(countAfterFailure);
      expect(screen.queryByRole('alert')).toBeNull();
      expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('https://auto.example.test:8443');
      expect(hostInput.value).toBe('other.example.test');
      fireEvent.keyDown(hostInput, { key: 'Escape' });
      expect(hostInput.value).toBe('auto.example.test');

      // Probe success latency and failure status both auto-dismiss after 3s.
      const prevImpl = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'proxy_probe') {
          const { scope } = args as { scope: string };
          return Promise.resolve(scope === 'google' ? { ok: true, latencyMs: 42 } : { ok: false });
        }
        return prevImpl(name, args);
      });
      fireEvent.click(googleScope);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(within(proxyRegion).getByText('42 ms')).toBeTruthy();
      fireEvent.click(linkPreviewScope);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(within(proxyRegion).getByText('Unreachable')).toBeTruthy();
      await act(async () => { await vi.advanceTimersByTimeAsync(2900); });
      expect(within(proxyRegion).getByText('42 ms')).toBeTruthy();
      expect(within(proxyRegion).getByText('Unreachable')).toBeTruthy();
      await act(async () => { await vi.advanceTimersByTimeAsync(150); });
      expect(within(proxyRegion).queryByText('42 ms')).toBeNull();
      expect(within(proxyRegion).queryByText('Unreachable')).toBeNull();
      bridge.invoke.mockImplementation(prevImpl);

      // Clearing server address disables all scopes and saves empty URL.
      fireEvent.change(hostInput, { target: { value: '' } });
      fireEvent.change(portInput, { target: { value: '' } });
      expect(microsoftScope.disabled).toBe(true);
      expect(googleScope.disabled).toBe(true);
      expect(linkPreviewScope.disabled).toBe(true);
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('');
      expect(bridge.snapshot.translationPreferences.proxyEnabled).toBe(false);
      expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
        microsoft: false,
        google: false,
        linkPreview: false,
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('imports static system proxy into server fields without auto-enabling scopes and preserves input when none is found', async () => {
    bridge.snapshot.translationPreferences = {
      ...bridge.snapshot.translationPreferences,
      proxyUrl: 'http://127.0.0.1:7890',
      proxyEnabled: true,
      proxyScopes: { microsoft: false, google: true, linkPreview: false },
    };
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let detectedSystemProxy: string | null = 'socks5://127.0.0.1:10808';
    let detectError: string | null = null;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'proxy_detect_system') {
        return detectError ? Promise.reject(detectError) : Promise.resolve(detectedSystemProxy);
      }
      return baseInvoke(name, args);
    });

    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Advanced' }));
    const proxyRegion = screen.getByRole('region', { name: 'Proxy' });
    const hostInput = within(proxyRegion).getByRole('textbox', { name: 'Proxy Host' }) as HTMLInputElement;
    const portInput = within(proxyRegion).getByRole('textbox', { name: 'Proxy Port' }) as HTMLInputElement;
    const googleScope = within(proxyRegion).getByRole('checkbox', { name: 'Google Translate' }) as HTMLInputElement;
    const importButton = within(proxyRegion).getByRole('button', { name: 'Import from System' });

    expect(googleScope.checked).toBe(true);

    // Import succeeds: fills & saves protocol/host/port, resets enabled scopes, flashes Imported state.
    await user.click(importButton);
    await waitFor(() => expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('socks5://127.0.0.1:10808'));
    expect(hostInput.value).toBe('127.0.0.1');
    expect(portInput.value).toBe('10808');
    expect(within(proxyRegion).getByRole('button', { name: 'Proxy Protocol: SOCKS5' })).toBeTruthy();
    expect(googleScope.checked).toBe(false);
    expect(bridge.snapshot.translationPreferences.proxyScopes).toEqual({
      microsoft: false,
      google: false,
      linkPreview: false,
    });
    expect(importButton.textContent).toContain('Imported');
    expect(within(proxyRegion).queryByText('No system proxy detected')).toBeNull();

    // When a system proxy contains credentials (returned either as backend error or credentialed URL), show the specific error toast.
    detectError = 'proxy_credentials_unsupported';
    await user.click(importButton);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('System proxy uses credentials and can’t be imported'));
    detectError = null;
    detectedSystemProxy = 'http://user:pass@127.0.0.1:7890';
    await user.click(importButton);
    await waitFor(() => expect(screen.getAllByRole('alert').at(-1)?.textContent).toBe('System proxy uses credentials and can’t be imported'));

    // When no system proxy is detected: preserves existing input and displays top floating toast (no inline note).
    detectedSystemProxy = null;
    await user.click(importButton);
    await waitFor(() => expect(screen.getAllByRole('alert').at(-1)?.textContent).toBe('No system proxy detected'));
    expect(screen.getAllByRole('alert').at(-1)?.classList.contains('settings-toast')).toBe(true);
    expect(within(proxyRegion).queryByText('No system proxy detected')).toBeNull();
    expect(hostInput.value).toBe('127.0.0.1');
    expect(portInput.value).toBe('10808');
    expect(bridge.snapshot.translationPreferences.proxyUrl).toBe('socks5://127.0.0.1:10808');

    // Switching sidebar tab clears the active toast immediately.
    await user.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByText('No system proxy detected')).toBeNull();
  });

  it('manages Quick Translate options, Screenshot Translate, and permission prompts in sync with Shortcuts', async () => {
    bridge.snapshot.accessibility = false;
    bridge.snapshot.screenRecording = false;
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    const quickRegion = screen.getByRole('region', { name: 'Triggers & Window' });
    expect(screen.queryByRole('region', { name: 'Shortcuts' })).toBeNull();

    const masterToggle = within(quickRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Quick Translate' });
    const rows = Array.from(quickRegion.querySelectorAll<HTMLElement>('.settings-search-row'));
    expect(rows.map((row) => row.dataset.settingKey)).toEqual([
      'translation.quickTranslateEnabled',
      'translation.autofillSelectedText',
      'translation.accessibility',
      'translation.screenshotTranslateEnabled',
      'translation.screenRecording',
      'translation.windowPosition',
      'translation.resultOrder',
    ]);
    const windowPositionPicker = within(quickRegion).getByRole<HTMLButtonElement>('button', { name: /^Window Position:/i });
    const autofillToggle = within(quickRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Autofill Selected Text' });
    const screenshotToggle = within(quickRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Screenshot Translate' });
    expect(masterToggle.checked).toBe(true);
    expect(windowPositionPicker.textContent).toContain('Screen Center');
    expect(windowPositionPicker.disabled).toBe(false);
    expect(autofillToggle.checked).toBe(true);
    expect(screenshotToggle.checked).toBe(true);
    expect(screenshotToggle.disabled).toBe(false);
    // Inline shortcut controls are rendered directly in Translation settings.
    expect(within(quickRegion).getByLabelText('Quick Translate shortcut: F1')).toBeTruthy();
    expect(within(quickRegion).getByLabelText('Screenshot Translate shortcut: F2')).toBeTruthy();

    // Changing Quick Translate window position persists via translation_preferences_set.
    await user.click(windowPositionPicker);
    await user.click(screen.getByRole('option', { name: 'Follow Mouse' }));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ windowPositionMode: 'mouse' });
    await waitFor(() => expect(within(quickRegion).getByRole('button', { name: /^Window Position:/i }).textContent).toContain('Follow Mouse'));

    // Both Accessibility and Screen Recording prompts show when enabled and ungranted.
    const accessibilityRow = quickRegion.querySelector<HTMLElement>('[data-setting-key="translation.accessibility"]')!;
    const screenRecordingRow = quickRegion.querySelector<HTMLElement>('[data-setting-key="translation.screenRecording"]')!;
    await user.click(within(accessibilityRow).getByRole('button', { name: 'Request Permission' }));
    expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'accessibility' });
    await user.click(within(screenRecordingRow).getByRole('button', { name: 'Request Permission' }));
    expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'screenRecording' });

    // Refocusing Settings while on Translation page refreshes permissions automatically.
    const snapshotsBeforeFocus = calls('app_snapshot').length;
    fireEvent(window, new FocusEvent('focus'));
    await waitFor(() => expect(calls('app_snapshot').length).toBeGreaterThan(snapshotsBeforeFocus));

    // Turning off Autofill hides Accessibility prompt without affecting Screen Recording prompt.
    await user.click(autofillToggle);
    await waitFor(() => expect(autofillToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ autofillSelectedText: false });
    expect(quickRegion.querySelector('[data-setting-key="translation.accessibility"]')).toBeNull();
    expect(quickRegion.querySelector('[data-setting-key="translation.screenRecording"]')).not.toBeNull();

    // Turning off Screenshot Translate hides Screen Recording prompt and persists preference.
    await user.click(screenshotToggle);
    await waitFor(() => expect(screenshotToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ screenshotTranslateEnabled: false });
    expect(quickRegion.querySelector('[data-setting-key="translation.screenRecording"]')).toBeNull();

    // Turning both back on restores both prompts.
    await user.click(autofillToggle);
    await waitFor(() => expect(autofillToggle.checked).toBe(true));
    await user.click(screenshotToggle);
    await waitFor(() => expect(screenshotToggle.checked).toBe(true));
    expect(quickRegion.querySelector('[data-setting-key="translation.accessibility"]')).not.toBeNull();
    expect(quickRegion.querySelector('[data-setting-key="translation.screenRecording"]')).not.toBeNull();

    // Turning off Quick Translate hides Accessibility prompt while keeping decoupled Screenshot Translate active.
    await user.click(masterToggle);
    await waitFor(() => expect(masterToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ quickTranslateEnabled: false });
    expect(quickRegion.querySelector('[data-setting-key="translation.accessibility"]')).toBeNull();
    expect(quickRegion.querySelector('[data-setting-key="translation.screenRecording"]')).not.toBeNull();
    expect(autofillToggle.disabled).toBe(false);
    expect(screenshotToggle.disabled).toBe(false);

    // Child controls remain editable while Quick Translate is off.
    await user.click(autofillToggle);
    await waitFor(() => expect(autofillToggle.checked).toBe(false));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ autofillSelectedText: false });
    await user.click(autofillToggle);
    await waitFor(() => expect(autofillToggle.checked).toBe(true));

    // Disabling Quick Translate dims only Quick Translate in Shortcuts while Screenshot Translate stays active.
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const globalGroup = screen.getByRole('group', { name: 'Global' });
    expect(within(globalGroup).queryAllByRole('checkbox')).toHaveLength(0);
    expect(globalGroup.querySelector<HTMLElement>('[data-setting-key="shortcuts.openTranslation"] .settings-shortcut-row')?.dataset.dimmed).toBe('true');
    expect(globalGroup.querySelector<HTMLElement>('[data-setting-key="shortcuts.screenshotTranslation"] .settings-shortcut-row')?.dataset.dimmed).toBeUndefined();

    // Re-enabling Quick Translate in Translation clears dimmed state; disabling Screenshot Translate dims only Screenshot Translate.
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    await user.click(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Quick Translate' }));
    await waitFor(() => expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Quick Translate' }).checked).toBe(true));
    await user.click(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Screenshot Translate' }));
    await waitFor(() => expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Screenshot Translate' }).checked).toBe(false));

    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const refreshedGlobal = screen.getByRole('group', { name: 'Global' });
    expect(refreshedGlobal.querySelector<HTMLElement>('[data-setting-key="shortcuts.openTranslation"] .settings-shortcut-row')?.dataset.dimmed).toBeUndefined();
    expect(refreshedGlobal.querySelector<HTMLElement>('[data-setting-key="shortcuts.screenshotTranslation"] .settings-shortcut-row')?.dataset.dimmed).toBe('true');
  });

  it('reorders Quick Translate result items via drag, keyboard arrows, and Restore Defaults while dimming Image when Screenshot Translate is off', async () => {
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Translation' }));

    const orderRow = document.querySelector<HTMLElement>('[data-setting-key="translation.resultOrder"]')!;
    const pills = () => Array.from(orderRow.querySelectorAll<HTMLButtonElement>('.translation-order-pill'));
    const orderIds = () => pills().map((pill) => pill.dataset.item);
    const resetBtn = () => within(orderRow).getByRole<HTMLButtonElement>('button', { name: 'Restore default result order' });

    expect(orderIds()).toEqual(['primary', 'secondary', 'source', 'image']);
    expect(pills().map((pill) => pill.textContent)).toEqual(['Primary', 'Secondary', 'Source', 'Image']);
    expect(resetBtn().disabled).toBe(true);

    // Keyboard reorder: move Image left by one slot.
    pills()[3].focus();
    fireEvent.keyDown(pills()[3], { key: 'ArrowLeft' });
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      resultOrder: ['primary', 'secondary', 'image', 'source'],
    }));
    expect(orderIds()).toEqual(['primary', 'secondary', 'image', 'source']);
    expect(resetBtn().disabled).toBe(false);

    // Pointer drag reorder: drag Source from index 3 to index 0 (stepWidth falls back to 80 in jsdom).
    fireEvent.pointerDown(pills()[3], { button: 0, pointerId: 1, clientX: 400 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 40 });
    fireEvent.pointerUp(window, { pointerId: 1, clientX: 40 });
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      resultOrder: ['source', 'primary', 'secondary', 'image'],
    }));
    expect(orderIds()).toEqual(['source', 'primary', 'secondary', 'image']);

    // Failed resultOrder save rolls back optimistic order and shows an error toast.
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_preferences_set' && (args as { resultOrder?: unknown })?.resultOrder) {
        throw 'storage_failed';
      }
      return baseInvoke(name, args);
    });
    pills()[0].focus();
    fireEvent.keyDown(pills()[0], { key: 'ArrowRight' });
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Couldn’t save'));
    expect(orderIds()).toEqual(['source', 'primary', 'secondary', 'image']);
    bridge.invoke.mockImplementation(baseInvoke);

    // Turning off Screenshot Translate dims the Image pill while keeping it editable.
    const quickRegion = screen.getByRole('region', { name: 'Triggers & Window' });
    await user.click(within(quickRegion).getByRole('checkbox', { name: 'Screenshot Translate' }));
    await waitFor(() => expect(orderRow.querySelector<HTMLElement>('button[data-item="image"]')?.dataset.dimmed).toBe('true'));

    // Restore Defaults resets the order back to default and disables the button.
    await user.click(resetBtn());
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      resultOrder: ['primary', 'secondary', 'source', 'image'],
    }));
    expect(orderIds()).toEqual(['primary', 'secondary', 'source', 'image']);
    expect(resetBtn().disabled).toBe(true);
  });

  it('shows platform unavailable badge for Screenshot Translate when unsupported', async () => {
    bridge.snapshot.capabilities.screenshotTranslation = false;
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    const screenshotRow = screen.getByRole('region', { name: 'Triggers & Window' })
      .querySelector<HTMLElement>('[data-setting-key="translation.screenshotTranslateEnabled"]')!;
    expect(within(screenshotRow).queryByRole('checkbox')).toBeNull();
    expect(within(screenshotRow).getByText('Not available on this platform yet')).toBeTruthy();
  });

  it('rebinds Quick Translate without taking the clipboard shortcut and hides retired groups', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: /^Translation$/ }));
    expect(screen.getByRole('heading', { name: 'Translation' })).toBeTruthy();
    for (const name of ['Service & Languages', 'Triggers & Window']) expect(screen.getByRole('region', { name })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Shortcuts' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Connection' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'History & Storage' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Actions shortcut' })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('button', { name: 'Open Translation History shortcut' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Switch Record View shortcut' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Global' })).getByRole('button', { name: 'Restore Default Shortcuts' })).toBeTruthy();
    expect(within(screen.getByRole('region', { name: 'In-App Reference' })).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    for (const groupName of ['Window', 'Clipboard', 'Quick Translate']) {
      await user.click(screen.getByRole('button', { name: new RegExp(`^${groupName}\\d+$`) }));
      expect(within(screen.getByRole('group', { name: groupName })).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    }
    const globalGroup = within(screen.getByRole('group', { name: 'Global' }));
    await user.click(globalGroup.getByRole('button', { name: 'Clear Quick Translate shortcut' }));
    const quickRecorder = await globalGroup.findByRole('button', { name: 'Quick Translate shortcut' });
    fireEvent.click(quickRecorder);
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'openTranslation', binding: { code: 'KeyJ', modifiers: ['meta'] } }));
    await user.click(globalGroup.getByRole('button', { name: 'Clear Quick Translate shortcut' }));
    fireEvent.click(await globalGroup.findByRole('button', { name: 'Quick Translate shortcut' }));
    fireEvent.keyDown(window, { key: '`', code: 'Backquote', ctrlKey: true });
    expect((await screen.findByRole('alert')).textContent).toContain('Already assigned to Open Clipboard History.');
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
    expect(screen.getByRole('button', { name: '打开系统设置' })).toBeTruthy();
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
