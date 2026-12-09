// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount, windowState } from './harness';
import type { TranslationOutput } from '../../src/shared/contracts';

const source = () => screen.getByRole('textbox', { name: 'Source text' }) as HTMLTextAreaElement;
const resultRow = (item: 'primary' | 'secondary' | 'source') => document.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${item}"]`)!;
const detailPanel = () => document.querySelector<HTMLElement>('.translation-detail')!;
const detailRegion = (item: 'primary' | 'secondary' | 'source') => screen.getByRole('region', {
  name: item === 'source' ? 'Source text' : item === 'secondary' ? 'Secondary language' : 'Primary language',
});
function openDetailLanguagePicker() {
  fireEvent.click(document.querySelector<HTMLButtonElement>('.translation-detail-toolbar [data-action="language"] button')!);
}
const summaryPill = (side: 'source' | 'primary' | 'secondary') => document.querySelector<HTMLElement>(`.translation-language-summary-row[data-side="${side}"] .translation-language-summary-pills`)!;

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

const partialResult = (failed: number, id = 'partial-test', error = 'Target unavailable') => ({ partial: {
  id, sourceLanguage: 'ja', translations: failed === 0 ? ['', 'Partial second'] : ['Partial first', ''],
  errors: failed === 0 ? [error, null] : [null, error],
} });

function deferred<T = TranslationOutput>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

describe('translation reliability', () => {
  it('ignores unrelated preference broadcasts and applies only changed defaults', async () => {
    await mount();
    await submitSelection('Preference broadcast test');
    await waitFor(() => expect(detailRegion('primary').textContent).toBe('Synthetic translation 1'));
    const preferences = bridge.snapshot.translationPreferences;
    const cancellations = calls('translation_cancel').length;
    const next = { ...preferences, disabledShortcuts: ['pin' as const] };
    await emit('translation_preferences_changed', next);
    expect(calls('translation_run')).toHaveLength(1);
    expect(calls('translation_cancel')).toHaveLength(cancellations);

    const changed = { ...next, secondaryLanguage: 'fr' };
    await emit('translation_preferences_changed', changed);
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]).toMatchObject({ text: 'Preference broadcast test', source: 'auto', targets: ['fr'], scope: 'standalone', lane: 'secondary' });
    await emit('translation_preferences_changed', changed);
    expect(calls('translation_run')).toHaveLength(2);
  });

  it('reports one task error for a failed dual-target request and offers retry controls', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? Promise.reject('Service unavailable') : invoke(name, args));
    await mount();
    await submitSelection('Fail both targets');
    await waitFor(() => expect(screen.getAllByRole('alert').map((value) => value.textContent)).toEqual(['Service unavailable']));
    expect(calls('translation_run')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
  });

  it.each([false, true])('explicitly retries with the alternate engine when auto-fallback is off (partial: %s)', async (partial) => {
    bridge.snapshot.translationPreferences.autoFallback = false;
    const invoke = bridge.invoke.getMockImplementation()!;
    const pending = deferred();
    const run = vi.fn().mockImplementationOnce(() => partial ? Promise.resolve(partialResult(1)) : Promise.reject('Engine unavailable'))
      .mockReturnValueOnce(pending.promise);
    bridge.invoke.mockImplementation((name, args) => name === 'translation_run' ? run(args) : invoke(name, args));
    await mount();
    await submitSelection('Keep this input');
    if (partial) fireEvent.click(resultRow('secondary'));
    const button = await screen.findByRole('button', { name: 'Retry with Google' });
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(document.querySelector('.translation-retry-hint')?.textContent).toBe('ClickRetryor pressSpaceto retry');
    expect(run).toHaveBeenCalledTimes(1);
    fireEvent.click(button);
    expect(screen.getByRole('progressbar')).toBeTruthy();
    expect(document.querySelector<HTMLElement>('.translation-detail-loading')?.dataset.state).toBe('loading');
    expect(document.querySelector('.translation-detail-loading .translation-empty-art')).toBeTruthy();
    if (partial) {
      expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Partial first');
      expect(resultRow('secondary').dataset.pending).toBe('true');
    }
    expect(run.mock.calls[1]?.[0]).toEqual({
      text: 'Keep this input',
      source: 'auto',
      targets: [partial ? 'zh-CN' : 'en'],
      scope: 'standalone',
      lane: partial ? 'secondary' : 'primary',
      retryEngine: 'google',
      allowFallback: false,
    });
    await act(async () => pending.resolve({
      ...result('Keep this input'),
      targetLanguages: [partial ? 'zh-CN' : 'en'],
      translations: [partial ? 'Second google' : 'Translated Keep this input'],
    }));
    fireEvent.click(resultRow(partial ? 'secondary' : 'primary'));
    expect(detailRegion(partial ? 'secondary' : 'primary').textContent).toBe(partial ? 'Second google' : 'Translated Keep this input');
    expect(calls('translation_preferences_set')).toHaveLength(0);
  });

  it.each([0, 1])('isolates failed item %i and copies only the successful item', async (failed) => {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? Promise.resolve(partialResult(failed)) : invoke(name, args));
    await mount();
    await submitSelection('Partial input');
    const failedItem = failed === 0 ? 'primary' : 'secondary';
    const okItem = failed === 0 ? 'secondary' : 'primary';

    fireEvent.click(resultRow(failedItem));
    await screen.findByRole('button', { name: 'Retry' });
    expect(screen.getByRole('alert').textContent).toBe('Target unavailable');
    expect(resultRow(failedItem).dataset.errored).toBe('true');
    expect(document.querySelector('.source-bar')?.getAttribute('data-detected-language')).toBe('ja');
    expect(screen.queryByRole('progressbar')).toBeNull();
    // Cmd+C on failed item does nothing.
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy')).toHaveLength(0);

    // Switching to succeeded item shows its result and allows Cmd+C copy.
    fireEvent.click(resultRow(okItem));
    expect(detailRegion(okItem).textContent).toBe(failed ? 'Partial first' : 'Partial second');
    expect(screen.queryByRole('alert')).toBeNull();
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy')).toEqual([['translation_copy', { scope: 'standalone', part: okItem }]]);
  });

  it('retries a failed slot once at a time and handles repeated partial failure before completion', async () => {
    const pending = deferred<ReturnType<typeof partialResult>>();
    const run = vi.fn()
      .mockResolvedValueOnce(partialResult(1))
      .mockReturnValueOnce(pending.promise)
      .mockResolvedValueOnce({ ...result('Captured input'), targetLanguages: ['zh-CN'], translations: ['Second result'] });
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') return run(args);
      if (name === 'selection_take' && calls('selection_take').length === 2) return Promise.resolve({ text: 'Captured input', error: null });
      return invoke(name, args);
    });
    await mount();
    await emit('selection_ready', null);
    fireEvent.click(resultRow('secondary'));
    const retry = await screen.findByRole('button', { name: 'Retry' });
    const cancellations = calls('translation_cancel').length;
    fireEvent.click(retry); fireEvent.click(retry);
    expect(run.mock.calls).toEqual([
      [{ text: 'Captured input', source: 'auto', targets: ['en', 'zh-CN'], scope: 'standalone' }],
      [{ text: 'Captured input', source: 'auto', targets: ['zh-CN'], scope: 'standalone', lane: 'secondary', skipCache: true }],
    ]);
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
    expect(screen.getByRole('progressbar')).toBeTruthy();
    expect(document.querySelector<HTMLElement>('.translation-detail-loading')?.dataset.state).toBe('loading');
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Partial first');
    expect(resultRow('secondary').dataset.pending).toBe('true');
    await act(async () => pending.resolve({
      partial: { id: 'partial-next', translations: [''], sourceLanguage: 'ja', errors: ['Still unavailable'] },
    }));
    expect(screen.getByRole('alert').textContent).toBe('Still unavailable');
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Partial first');

    fireEvent.click(resultRow('primary'));
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });

    fireEvent.click(resultRow('secondary'));
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(detailRegion('secondary').textContent).toBe('Second result'));
    expect(run.mock.calls[2]).toEqual([{ text: 'Captured input', source: 'auto', targets: ['zh-CN'], scope: 'standalone', lane: 'secondary', skipCache: true }]);
    expect(calls('translation_cancel')).toHaveLength(cancellations);
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Second result' });
  });

  it('replaces only current results when changing a cached target, and retries that slot cleanly', async () => {
    await mount();
    await submitSelection('Change cached target');
    fireEvent.click(resultRow('secondary'));
    await waitFor(() => expect(detailRegion('secondary').textContent).toBe('Synthetic translation 2'));
    const pending = deferred<ReturnType<typeof partialResult>>();
    const invoke = bridge.invoke.getMockImplementation()!;
    const run = vi.fn().mockReturnValueOnce(pending.promise).mockRejectedValueOnce('Retry request failed');
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? run(args) : invoke(name, args));
    const user = userEvent.setup();
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'French' }));
    expect(document.querySelector('.translation-body')).toBeTruthy();
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    expect(resultRow('secondary').dataset.pending).toBe('true');
    expect(document.querySelector<HTMLElement>('.translation-detail-loading')?.dataset.state).toBe('loading');
    expect(run.mock.calls[0][0]).toEqual({ text: 'Change cached target', source: 'auto', targets: ['fr'], scope: 'standalone', lane: 'secondary' });
    await act(async () => pending.resolve({ partial: { id: 'partial-test', sourceLanguage: 'ja', translations: [''], errors: ['Target unavailable'] } }));
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    const retry = screen.getByRole('button', { name: 'Retry' });
    await user.click(retry);
    await screen.findByText('Retry request failed');
    expect(run.mock.calls[1]).toEqual([{ text: 'Change cached target', source: 'auto', targets: ['fr'], scope: 'standalone', lane: 'secondary', skipCache: true }]);
    expect((screen.getByRole('button', { name: 'Retry' }) as HTMLButtonElement).disabled).toBe(false);
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    expect(screen.queryByText('Synthetic translation 2')).toBeNull();
  });

  it.each(['edit', 'engine', 'language'] as const)('clears the partial and ignores a late retry after %s', async (change) => {
    const pending = deferred<TranslationOutput | ReturnType<typeof partialResult>>();
    const invoke = bridge.invoke.getMockImplementation()!;
    const run = vi.fn().mockResolvedValueOnce(partialResult(1)).mockReturnValueOnce(pending.promise).mockResolvedValueOnce(result('New language result'));
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? run(args) : invoke(name, args));
    await mount();
    await submitSelection('Expired input');
    fireEvent.click(resultRow('secondary'));
    fireEvent.click(await screen.findByRole('button', { name: 'Retry' }));
    const cancellations = calls('translation_cancel').length;
    if (change === 'edit') fireEvent.change(source(), { target: { value: 'New text' } });
    if (change === 'engine') await emit('translation_engine_changed', 'google');
    if (change === 'language') {
      await emit('translation_preferences_changed', { ...bridge.snapshot.translationPreferences, secondaryLanguage: 'fr' });
      await waitFor(() => expect(run.mock.calls[2]).toEqual([{ text: 'Expired input', source: 'auto', targets: ['fr'], scope: 'standalone', lane: 'secondary' }]));
    }
    await waitFor(() => expect(calls('translation_cancel')).toHaveLength(cancellations + 1));
    await act(async () => pending.resolve(partialResult(0, 'stale-ticket')));
    expect(screen.queryByRole('button', { name: /Retry/ })).toBeNull();
    if (change === 'edit') {
      expect(document.querySelector('.translation-body')).toBeTruthy();
      expect(document.querySelector<HTMLElement>('.translation-detail-loading')?.dataset.state).toBe('loading');
      expect(document.querySelector('.translation-detail-loading .translation-empty-label')?.textContent).toBe('Translating…');
      expect(resultRow('source').querySelector('.translation-result-preview')?.textContent).toBe('New text');
      expect(screen.queryByText('Partial first')).toBeNull();
    } else if (change === 'engine') {
      fireEvent.click(resultRow('primary'));
      expect(detailRegion('primary').textContent).toBe('Translated New language result');
    } else {
      expect(detailRegion('secondary').textContent).toBe('Translated New language result');
      fireEvent.click(resultRow('primary'));
      expect(detailRegion('primary').textContent).toBe('Partial first');
    }
    expect(screen.queryByText('Partial second')).toBeNull();
  });

  it('copies without a success or bottom failure caption and keeps draft intact on failure', async () => {
    await mount();
    await submitSelection('Text for copy');
    await waitFor(() => expect(detailRegion('primary').textContent).toBe('Synthetic translation 1'));
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });
    expect(screen.queryByText(/translation copied/)).toBeNull();
    expect(screen.queryByRole('progressbar')).toBeNull();
    fireEvent.click(resultRow('secondary'));
    bridge.invoke.mockRejectedValueOnce('clipboard_write');
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(screen.queryByText('Content was not copied. Try again.')).toBeNull();
    const invoke = bridge.invoke.getMockImplementation()!;
    let fail!: (reason: string) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy' ? new Promise<void>((_, reject) => { fail = reject; }) : invoke(name, args));
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    fireEvent.change(source(), { target: { value: 'Different draft' } });
    await act(async () => fail('clipboard_write'));
    expect(document.querySelector('.record-feedback')).toBeNull();
  });

  it('uses the latest languages after rapid switches and ignores a late response', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Rapid switches');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    const old = deferred(); const latest = deferred(); const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: { targets: string[] }) => name === 'translation_run' ? (args?.targets[0] === 'de' ? old.promise : latest.promise) : invoke(name, args));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    await act(async () => latest.resolve(result('Newest')));
    await act(async () => old.resolve(result('Outdated')));
    expect(detailRegion('primary').textContent).toBe('Translated Newest');
    expect(calls('translation_run')[2][1]?.targets).toEqual(['fr']);
  });

  it('keeps the unchanged result when the changed target fails', async () => {
    const user = userEvent.setup(); await mount();
    await submitSelection('Failure switch');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? Promise.reject('Service unavailable') : invoke(name, args));
    fireEvent.click(resultRow('secondary'));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Service unavailable'));
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Synthetic translation 1');
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('keeps the app available and blocks translation when storage cannot open or corrupts after startup', async () => {
    bridge.snapshot.storageError = 'storage_version';
    await mount();
    await submitSelection('Do not send when storage is unavailable');
    expect(screen.getByRole('alert').textContent).toContain('Existing files are preserved');
    expect(calls('translation_run')).toHaveLength(0);
  });

  it('blocks new translations when storage corruption is reported after startup', async () => {
    await mount();
    await emit('storage_error', 'storage_corrupt');
    await submitSelection('Do not send after corruption');
    expect(screen.getByRole('alert').textContent).toContain('Existing files are preserved');
    expect(calls('translation_run')).toHaveLength(0);
  });

  it('uses animation while waiting and discards results after the draft changes', async () => {
    const pending = deferred(); const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? pending.promise : invoke(name, args));
    await mount();
    await submitSelection('Old input');
    await waitFor(() => expect(screen.getByRole('progressbar')).toBeTruthy());
    expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
    expect(document.querySelector('.translation-empty-art')).toBeTruthy();
    expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');
    expect(screen.queryByRole('status')).toBeNull();
    fireEvent.change(source(), { target: { value: 'New draft' } });
    await act(async () => pending.resolve(result('Old input')));
    expect(source().value).toBe('New draft');
    expect(document.querySelector<HTMLElement>('.translation-empty')?.dataset.state).toBe('loading');
    expect(document.querySelector('.translation-empty-label')?.textContent).toBe('Translating…');
    expect(screen.queryByText('Translated Old input')).toBeNull();
    expect(screen.queryByRole('progressbar')).toBeNull();
    expect(calls('translation_cancel').length).toBeGreaterThan(0);
  });

  it('keeps the latest result when network responses finish in reverse order', async () => {
    const old = deferred(); const latest = deferred(); const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: { text: string }) => name === 'translation_run' ? (args?.text === 'Old' ? old.promise : latest.promise) : invoke(name, args));
    await mount();
    await submitSelection('Old');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    await submitSelection('Latest');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    await act(async () => latest.resolve(result('Latest')));
    await act(async () => old.resolve(result('Old')));
    expect(detailRegion('primary').textContent).toBe('Translated Latest');
  });

  it('cancels pending output and retranslates when the global engine changes', async () => {
    const first = deferred();
    const second = deferred();
    const invoke = bridge.invoke.getMockImplementation()!;
    let runs = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? (++runs === 1 ? first.promise : second.promise) : invoke(name, args));
    await mount();
    await submitSelection('Old engine');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    await emit('translation_engine_changed', 'google');
    await act(async () => first.resolve(result('Old engine')));
    expect(screen.queryByText('Translated Old engine')).toBeNull();
    await act(async () => second.resolve(result('Google engine')));
    expect(detailRegion('primary').textContent).toBe('Translated Google engine');
  });

  it('preserves unsupported selections on an engine switch when auto-fallback is off and translates remaining supported targets', async () => {
    bridge.snapshot.translationEngine = 'google';
    bridge.snapshot.translationPreferences.engine = 'google';
    bridge.snapshot.translationPreferences.autoFallback = false;
    bridge.snapshot.translationPreferences.primaryLanguage = 'eo';
    await mount();
    await submitSelection('Keep my requested target');
    await waitFor(() => expect(calls('translation_run')).toHaveLength(1));
    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences.engine = 'edge';
    await emit('translation_engine_changed', 'edge');
    expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('Primary');
    expect(summaryPill('primary').textContent).toBe('Esperanto (unavailable)');
    expect(screen.getByRole('status').textContent).toContain('not supported');
    expect(calls('translation_preferences_set')).toHaveLength(0);
    // Secondary target (zh-CN) is supported by Edge and still translates cleanly.
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    expect(calls('translation_run')[1][1]?.targets).toEqual(['zh-CN']);

    const user = userEvent.setup();
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_run')).toHaveLength(3));
    expect(calls('translation_run')[2][1]?.targets).toEqual(['de']);
  });

  it('rejects a stale language summary after editing and after a newer manual source choice', async () => {
    const second = deferred();
    const third = deferred();
    const invoke = bridge.invoke.getMockImplementation()!;
    let runs = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        runs += 1;
        if (runs === 2) return second.promise;
        if (runs === 3) return third.promise;
      }
      return invoke(name, args);
    });
    await mount();
    await submitSelection('Initial text');
    await waitFor(() => expect(resultRow('source')).toBeTruthy());
    fireEvent.click(resultRow('source'));
    vi.useFakeTimers();
    try {
      fireEvent.change(source(), { target: { value: 'Outdated language' } });
      await act(async () => { vi.advanceTimersByTime(450); });
    } finally {
      vi.useRealTimers();
    }
    await waitFor(() => expect(calls('translation_run')).toHaveLength(2));
    const user = userEvent.setup();
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'French' }));
    await act(async () => second.resolve({ ...result('Outdated language'), sourceLanguage: 'ja' }));
    expect(summaryPill('source').textContent).toBe('French');
    expect(document.querySelector('.source-bar')?.getAttribute('data-detected-language')).toBeNull();
  });

  it('shows service errors and removes the loading animation', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? Promise.reject('The translation request timed out. Try again.') : invoke(name, args));
    await mount();
    await submitSelection('Synthetic failure');
    await waitFor(() => expect(screen.getAllByRole('alert')[0].textContent).toContain('timed out'));
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('skips idle translation_cancel on typing, cancels in-flight translation on hide without leaking ActivityBeam, ignores hidden preference broadcasts, and guards rapid target switches', async () => {
    const pending = deferred();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? pending.promise : invoke(name, args));
    await mount();

    const cancelsIdle = calls('translation_cancel').length;
    fireEvent.change(source(), { target: { value: 'Typing idle text' } });
    fireEvent.change(source(), { target: { value: 'Typing idle text 2' } });
    expect(calls('translation_cancel')).toHaveLength(cancelsIdle);

    await submitSelection('Slow standalone request');
    await waitFor(() => expect(screen.getByRole('progressbar')).toBeTruthy());
    const cancelsBeforeHide = calls('translation_cancel').length;
    await windowState({ standaloneTranslationVisible: false, clipboardVisible: true, clipboardDetailVisible: true, clipboardExtent: 360, rightExtent: 480 });
    await waitFor(() => expect(calls('translation_cancel').length).toBeGreaterThan(cancelsBeforeHide));
    expect(screen.queryByRole('progressbar')).toBeNull();

    const runsWhileHidden = calls('translation_run').length;
    await emit('translation_preferences_changed', { ...bridge.snapshot.translationPreferences, primaryLanguage: 'ja', secondaryLanguage: 'fr' });
    expect(calls('translation_run')).toHaveLength(runsWhileHidden);
    await act(async () => pending.resolve(result('Slow standalone request')));

    await windowState({ standaloneTranslationVisible: true, clipboardVisible: false, clipboardDetailVisible: false, clipboardExtent: 0, rightExtent: 760 });
    bridge.invoke.mockImplementation(invoke);
    await submitSelection('Ready for rapid target switch');
    await waitFor(() => expect(detailPanel()).toBeTruthy());
    let finishFirstPref!: () => void;
    let prefCalls = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_preferences_set') {
        prefCalls += 1;
        if (prefCalls === 1) {
          return new Promise<void>((resolve) => {
            finishFirstPref = () => {
              void invoke(name, args);
              resolve();
            };
          });
        }
      }
      return invoke(name, args);
    });
    const user = userEvent.setup();
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'German' }));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'Spanish' }));
    const runsAfterSpanish = calls('translation_run').length;
    await act(async () => { finishFirstPref(); });
    expect(resultRow('primary').querySelector('.translation-result-lang')?.textContent).toBe('Primary');
    expect(summaryPill('primary').textContent).toBe('Spanish');
    expect(calls('translation_run')).toHaveLength(runsAfterSpanish);
  });

  it('avoids duplicate alerts/buttons or cross-column error bleed on partial retry failure and keeps succeeded column actions ready during retry (M1)', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences.engine = 'apple';
    bridge.snapshot.translationPreferences.autoFallback = false;
    let rejectRetry!: (reason: unknown) => void;
    const retryPromise = new Promise<ReturnType<typeof partialResult>>((_, reject) => { rejectRetry = reject; });
    const missingPack = 'Apple Translate language pack is not downloaded.';
    const run = vi.fn()
      .mockResolvedValueOnce(partialResult(1, 'partial-apple', missingPack))
      .mockReturnValueOnce(retryPromise);
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? run(args) : invoke(name, args));
    await mount();
    await submitSelection('Partial Apple failure');
    await waitFor(() => expect(detailRegion('primary').textContent).toBe('Partial first'));

    // Trigger retry on failed secondary column via alternate engine button.
    fireEvent.click(resultRow('secondary'));
    const retryEdgeBtn = await screen.findByRole('button', { name: 'Retry with Microsoft' });
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('Translation failed');
    fireEvent.click(retryEdgeBtn);

    // While retry is in flight, two-column local loading keeps primary visible and shows centered loading on secondary.
    expect(document.querySelector('.translation-body')).toBeTruthy();
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Partial first');
    expect(resultRow('secondary').dataset.pending).toBe('true');
    expect(document.querySelector<HTMLElement>('.translation-detail-loading')?.dataset.state).toBe('loading');
    expect(screen.getByRole('progressbar')).toBeTruthy();

    // Retry fails again with the same Apple language pack error.
    await act(async () => { rejectRetry(missingPack); });

    // Succeeded primary column stays isolated with copy/paste ready and ZERO leaked alerts or settings buttons.
    fireEvent.click(resultRow('primary'));
    expect(detailRegion('primary').textContent).toBe('Partial first');
    expect(document.querySelector('.translation-footer [data-action="copy"]')).toBeNull();
    expect(document.querySelector('.translation-footer [data-action="paste"]')).toBeNull();
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(calls('translation_copy').at(-1)?.[1]).toEqual({ scope: 'standalone', part: 'primary' });
    await act(async () => { fireEvent.keyDown(source(), { key: 'Enter' }); });
    expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Partial first' });
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Open Translation Languages Settings' })).toBeNull();

    // Double-clicking the errored secondary row stays silent and does not paste or hide.
    const pastesBeforeErrorDbl = calls('clipboard_text_paste').length;
    const hidesBeforeErrorDbl = calls('window_hide').length;
    await act(async () => {
      fireEvent.click(resultRow('secondary'));
      fireEvent.doubleClick(resultRow('secondary'));
    });
    expect(calls('clipboard_text_paste')).toHaveLength(pastesBeforeErrorDbl);
    expect(calls('window_hide')).toHaveLength(hidesBeforeErrorDbl);

    // Failed secondary column shows exactly ONE alert and ONE set of recovery buttons inside .translation-error-actions.
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(screen.getByRole('alert').textContent).toBe('Apple Translate language pack not downloaded');
    expect(screen.getAllByRole('button', { name: 'Open Translation Languages Settings' })).toHaveLength(1);
    expect(screen.getAllByRole('button', { name: 'Retry with Apple Translate' })).toHaveLength(1);
    expect(screen.getAllByRole('button', { name: 'Retry with Google' })).toHaveLength(1);
    expect(screen.getAllByRole('button', { name: 'Retry' })).toHaveLength(1);
    expect(document.querySelectorAll('.result-error .translation-error-actions')).toHaveLength(1);
  });

  it('does not bleed a single-target refresh error onto the unaffected cached column (M1)', async () => {
    const user = userEvent.setup();
    await mount();
    await submitSelection('Isolate refresh error');
    await waitFor(() => expect(detailRegion('primary').textContent).toBe('Synthetic translation 1'));
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? Promise.reject('French target failed') : invoke(name, args));

    fireEvent.click(resultRow('secondary'));
    openDetailLanguagePicker();
    await user.click(screen.getByRole('option', { name: 'French' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('French target failed'));
    expect(resultRow('secondary').dataset.errored).toBe('true');
    expect(resultRow('primary').dataset.errored).toBeUndefined();

    // Switching back to primary shows its valid cached translation with no error bleed.
    fireEvent.click(resultRow('primary'));
    expect(detailRegion('primary').textContent).toBe('Synthetic translation 1');
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('keeps unsupported target columns isolated from sibling service errors and restores source focus on engine-switching retry', async () => {
    bridge.snapshot.capabilities.appleTranslation = true;
    bridge.snapshot.translationEngine = 'apple';
    bridge.snapshot.translationPreferences = {
      ...bridge.snapshot.translationPreferences,
      engine: 'apple',
      autoFallback: false,
      primaryLanguage: 'en',
      secondaryLanguage: 'af',
    };
    let resolveEdgeRetry!: (value: unknown) => void;
    const edgeRetryPromise = new Promise((resolve) => { resolveEdgeRetry = resolve; });
    const invoke = bridge.invoke.getMockImplementation()!;
    const run = vi.fn()
      .mockRejectedValueOnce('Apple request failed')
      .mockReturnValueOnce(edgeRetryPromise);
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_run' ? run(args) : invoke(name, args));
    await mount();
    await submitSelection('Unsupported secondary with failed primary');

    // Primary (supported) displays the Apple error with unified retry hint and alternate-engine recovery actions.
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Apple request failed'));
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();
    expect(resultRow('primary').querySelector('.translation-result-preview')?.textContent).toBe('Translation failed');

    // Secondary (af, unsupported by Apple) shows unified failed row label, centered unsupported status WITHOUT retry hint or sibling alert, plus direct switch-service recovery.
    fireEvent.click(resultRow('secondary'));
    expect(resultRow('secondary').querySelector('.translation-result-preview')?.textContent).toBe('Translation failed');
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('status').textContent).toBe('Some selected languages are not supported by this service. Choose supported languages to translate.');
    expect(document.querySelector('.translation-retry-hint')).toBeNull();
    expect(screen.getByRole('button', { name: 'Retry with Microsoft' })).toBeTruthy();

    // Switching back to primary and clicking "Retry with Microsoft" (targetsChanged branch) keeps focus on the active primary row while loading.
    fireEvent.click(resultRow('primary'));
    const edgeRetryBtn = screen.getByRole('button', { name: 'Retry with Microsoft' });
    edgeRetryBtn.focus();
    expect(document.activeElement).toBe(edgeRetryBtn);
    fireEvent.click(edgeRetryBtn);
    expect(document.activeElement).toBe(resultRow('primary'));
    await act(async () => {
      resolveEdgeRetry({
        id: 'edge-fallback',
        text: 'Unsupported secondary with failed primary',
        sourceLanguage: 'en',
        translation: { requestedSource: 'auto', engine: 'edge', strategyVersion: 1, detections: [] },
        targetLanguages: ['en', 'af'],
        translations: ['English ok', 'Afrikaans ok'],
      });
    });
    await waitFor(() => expect(detailRegion('primary').textContent).toBe('English ok'));
    expect(document.activeElement).toBe(resultRow('primary'));
  });

  it('syncs live autoFallback toggles bi-directionally, forwards skipCache on retry, and guards metadata on superseded batches', async () => {
    const user = userEvent.setup();
    bridge.snapshot.translationEngine = 'edge';
    bridge.snapshot.translationPreferences = {
      ...bridge.snapshot.translationPreferences,
      engine: 'edge',
      autoFallback: false,
      sourceLanguage: 'auto',
      primaryLanguage: 'zh-CN',
      secondaryLanguage: 'eo',
    };
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    const runCalls: Record<string, unknown>[] = [];
    let zhAttempts = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_run') {
        const payload = (args ?? {}) as Record<string, unknown>;
        runCalls.push(payload);
        const targets = payload.targets as string[];
        if (targets.includes('eo')) {
          return Promise.resolve({
            id: 'standalone-eo-google',
            text: String(payload.text),
            sourceLanguage: 'en',
            translation: { requestedSource: 'auto', engine: 'google', targetEngines: ['google'], strategyVersion: 1, detections: [] },
            targetLanguages: ['eo'],
            translations: ['Saluton'],
          });
        }
        zhAttempts += 1;
        if (zhAttempts === 1) return Promise.reject('Primary offline');
        return Promise.resolve({
          id: `standalone-zh-${zhAttempts}`,
          text: String(payload.text),
          sourceLanguage: 'en',
          translation: { requestedSource: 'auto', engine: 'edge', targetEngines: ['edge'], strategyVersion: 1, detections: [] },
          targetLanguages: ['zh-CN'],
          translations: [`你好-${zhAttempts}`],
        });
      }
      return baseInvoke(name, args);
    });

    await mount();
    await submitSelection('Hello');
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Primary offline'));

    // Manual Retry forwards skipCache: true.
    await user.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(detailRegion('primary').textContent).toBe('你好-2'));
    expect(runCalls.some((call) => call.skipCache === true)).toBe(true);

    // Secondary (eo) is unsupported while autoFallback is OFF.
    fireEvent.click(resultRow('secondary'));
    expect(screen.getByRole('status').textContent).toContain('not supported');

    // Enabling autoFallback recovers Secondary via Google fallback without re-running Primary.
    const beforeOn = runCalls.length;
    await emit('translation_preferences_changed', {
      ...bridge.snapshot.translationPreferences,
      autoFallback: true,
    });
    await waitFor(() => expect(detailRegion('secondary').textContent).toBe('Saluton'));
    expect(runCalls.slice(beforeOn).every((call) => (call.targets as string[]).join(',') === 'eo')).toBe(true);

    // Disabling autoFallback clears fallback-produced Secondary back to unsupported while keeping Primary intact.
    await emit('translation_preferences_changed', {
      ...bridge.snapshot.translationPreferences,
      autoFallback: false,
    });
    await waitFor(() => expect(screen.getByRole('status').textContent).toContain('not supported'));
    fireEvent.click(resultRow('primary'));
    expect(detailRegion('primary').textContent).toBe('你好-2');
  });
});
