// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount, windowState } from './harness';
import { subscribeWindowMove } from '../../src/shared/windowMoveGuard';

const source = () => screen.getByRole('textbox', { name: 'Source text' }) as HTMLTextAreaElement;
const resultRow = (item: 'primary' | 'secondary' | 'source') => document.querySelector<HTMLButtonElement>(`.translation-result-row[data-item="${item}"]`)!;
const submit = async (text: string) => {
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
  await waitFor(() => expect(screen.getByRole('region', { name: 'Primary language' }).textContent).toBe('Synthetic translation 1'));
  await act(async () => {});
};

describe('native view connection and feedback', () => {
  it('reports a failed native layout command and keeps the editable draft', async () => {
    await mount();
    fireEvent.change(source(), { target: { value: 'Keep my draft after an error' } });
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'window_pin') throw new Error('window_geometry');
      return invoke(name, args);
    });
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', metaKey: true, altKey: true });
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('The operation did not complete'));
    expect((source() as HTMLTextAreaElement).value).toBe('Keep my draft after an error');
    bridge.invoke.mockImplementation(invoke);
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', metaKey: true, altKey: true });
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('receives asynchronous native layout failures without losing the source', async () => {
    await mount(); fireEvent.change(source(), { target: { value: 'A local draft' } });
    await emit('layout_error', 'window_geometry');
    expect(screen.getByRole('alert')).toBeTruthy();
    expect((source() as HTMLTextAreaElement).value).toBe('A local draft');
  });

  it('keeps translation copy silent while pending and ignores repeated shortcuts', async () => {
    await mount(); await submit('Copy silent test');
    const original = bridge.invoke.getMockImplementation()!;
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy' ? pending : original(name, args));
    source().setSelectionRange(0, 0);
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    expect(screen.queryByRole('progressbar')).toBeNull();
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    expect(calls('translation_copy')).toHaveLength(1);
    await act(async () => { finish(); });
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('allows different result parts while suppressing repeats of each pending copy', async () => {
    await mount(); await submit('Copy both parts');
    const original = bridge.invoke.getMockImplementation()!;
    const finish: (() => void)[] = [];
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy'
      ? new Promise<void>((resolve) => finish.push(resolve)) : original(name, args));
    source().setSelectionRange(0, 0);
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    fireEvent.click(resultRow('secondary'));
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    expect(calls('translation_copy').map(([, args]) => args)).toEqual([
      { scope: 'standalone', part: 'primary' },
      { scope: 'standalone', part: 'secondary' },
    ]);
    expect(screen.queryByRole('progressbar')).toBeNull();
    await act(async () => { finish.forEach((resolve) => resolve()); });
    fireEvent.click(resultRow('primary'));
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    expect(calls('translation_copy')).toHaveLength(3);
    await act(async () => finish[2]());
  });

  it('discards pending copy failure when standalone translation hides', async () => {
    await mount(); await submit('Copy context change');
    const original = bridge.invoke.getMockImplementation()!;
    let fail!: (error: Error) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'translation_copy'
      ? new Promise((_resolve, reject) => { fail = reject; }) : original(name, args));
    source().setSelectionRange(0, 0);
    fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true });
    await windowState({ standaloneTranslationVisible: false });
    await act(async () => fail(new Error('clipboard_write')));
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(document.querySelector('.global-error')).toBeNull();
  });

  it('keeps copy failure quiet without moving or clearing the draft', async () => {
    await mount(); await submit('Copy failure local');
    const draft = (source() as HTMLTextAreaElement).value;
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'translation_copy') throw new Error('clipboard_write');
      return original(name, args);
    });
    source().setSelectionRange(0, 0);
    await act(async () => { fireEvent.keyDown(source(), { key: 'c', code: 'KeyC', metaKey: true }); });
    expect(document.querySelector('.record-feedback')).toBeNull();
    expect(document.querySelector('.global-error')).toBeNull();
    expect((source() as HTMLTextAreaElement).value).toBe(draft);
  });

  it('does not display loading UI for an in-flight window pin command', async () => {
    await mount();
    const original = bridge.invoke.getMockImplementation()!;
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'window_pin' ? pending : original(name, args));
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', metaKey: true, altKey: true });
    expect(screen.queryByRole('progressbar')).toBeNull();
    await act(async () => { finish(); });
  });

  it('updates labels immediately on native locale events and closes an open dropdown', async () => {
    const user = userEvent.setup(); await mount();
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('dialog')).toBeTruthy();
    await emit('locale_changed', 'zh-CN');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByRole('textbox', { name: '原文' })).toBeTruthy();
    expect(document.querySelector('.translation-empty-label')?.textContent).toBe('输入要翻译的文本');
    expect(document.documentElement.lang).toBe('zh-CN');
  });

  it.each(['resize', 'blur', 'nami:window-moved'])('closes a dropdown on %s', async (type) => {
    const user = userEvent.setup(); await mount();
    await submit('Dropdown dismiss test');
    await user.click(document.querySelector<HTMLButtonElement>('.translation-detail-toolbar [data-action="language"] button')!);
    expect(screen.getByRole('dialog')).toBeTruthy();
    fireEvent(window, new Event(type));
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('closes dropdowns when the clipboard width changes and keeps the translation source', async () => {
    const user = userEvent.setup(); await mount();
    await submit('Preserve during resize');
    await user.click(document.querySelector<HTMLButtonElement>('.translation-detail-toolbar [data-action="language"] button')!);
    expect(screen.getByRole('dialog')).toBeTruthy();
    await windowState({ clipboardWidth: 430 });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect((source() as HTMLTextAreaElement).value).toBe('Preserve during resize');
  });

  it('updates document appearance and theme immediately on native events', async () => {
    await mount();
    expect(document.documentElement.dataset.appearance).toBe('system');
    expect(document.documentElement.dataset.theme).toBe('lunar');
    await emit('appearance_changed', 'dark');
    expect(document.documentElement.dataset.appearance).toBe('dark');
    await emit('appearance_changed', 'light');
    expect(document.documentElement.dataset.appearance).toBe('light');
    await emit('theme_changed', 'nebula');
    expect(document.documentElement.dataset.theme).toBe('nebula');
    await emit('theme_changed', 'unknown-id');
    expect(document.documentElement.dataset.theme).toBe('lunar');
    await emit('window_opacity_changed', 50);
    expect(document.documentElement.style.getPropertyValue('--window-tint-alpha')).toBe('0.5');
    await emit('window_opacity_changed', 0);
    expect(document.documentElement.style.getPropertyValue('--window-tint-alpha')).toBe('0.3');
  });

  it('unsubscribes all native listeners when a view is removed', async () => {
    const view = await mount();
    expect(bridge.listeners.get('storage_error')?.size).toBe(1);
    expect(bridge.listeners.get('clipboard_capture_changed')?.size).toBe(1);
    expect(bridge.listeners.get('launch_at_login_changed')?.size).toBe(1);
    expect(bridge.listeners.get('menu_bar_icon_changed')?.size).toBe(1);
    expect(bridge.listeners.get('show_recent_copy_in_menu_bar_changed')?.size).toBe(1);
    expect(bridge.listeners.get('shortcuts_disabled_changed')?.size).toBe(1);
    expect(bridge.listeners.get('clipboard_recording_types_changed')?.size).toBe(1);
    expect(bridge.listeners.get('clipboard_binding_changed')?.size).toBe(1);
    expect(bridge.listeners.get('clipboard_controls_changed')?.size).toBe(1);
    expect(bridge.listeners.get('appearance_changed')?.size).toBe(1);
    expect(bridge.listeners.get('theme_changed')?.size).toBe(1);
    expect(bridge.listeners.get('window_opacity_changed')?.size).toBe(1);
    expect(bridge.listeners.get('window_position_mode_changed')?.size).toBe(1);
    expect(bridge.listeners.get('translation_preferences_changed')?.size).toBe(2);
    expect(bridge.listeners.get('bookmark_groups_changed')?.size).toBe(1);
    expect(bridge.listeners.get('translation_screenshot_ocr_ready')?.size).toBe(1);
    expect(bridge.listeners.get('onboarding_completed_changed')?.size).toBe(1);
    expect(bridge.listeners.get('permissions_changed')?.size).toBe(1);
    expect(bridge.moved).toHaveBeenCalledTimes(1);
    expect(bridge.resized).toHaveBeenCalledTimes(1);
    expect([...bridge.listeners.values()].reduce((count, listeners) => count + listeners.size, 0)).toBe(25);
    view.unmount(); await act(async () => {});
    expect([...bridge.listeners.values()].reduce((count, listeners) => count + listeners.size, 0)).toBe(0);
    expect(document.documentElement.dataset.windowMoving).toBeUndefined();
  });

  it('uses a window event received during connection instead of an older snapshot', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    const stale = structuredClone(bridge.snapshot);
    let finish!: (snapshot: typeof stale) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'app_snapshot'
      ? new Promise((resolve) => { finish = resolve; }) : original(name, args));
    await mount('clipboard-detail');
    await windowState({ standaloneTranslationVisible: false, clipboardVisible: true, clipboardDetailVisible: true, clipboardExtent: 360, rightExtent: 480 });
    await act(async () => { finish(stale); });
    await waitFor(() => expect(screen.getByRole('region', { name: 'Clipboard preview' })).toBeTruthy());
  });

  it('auto-refreshes permissions silently on focus without a manual button and skips redundant snapshot on preference changes', async () => {
    bridge.snapshot.accessibility = true;
    bridge.snapshot.screenRecording = true;
    await mount('settings');
    expect(screen.queryByRole('button', { name: 'Refresh permission status' })).toBeNull();
    const snapshotsBefore = calls('app_snapshot').length;
    fireEvent(window, new FocusEvent('focus'));
    await waitFor(() => expect(calls('app_snapshot')).toHaveLength(snapshotsBefore + 1));

    fireEvent.click(screen.getByRole('button', { name: /^Translation$/ }));
    fireEvent.click(await screen.findByRole('button', { name: /^Primary Language:/ }));
    fireEvent.click(await screen.findByRole('option', { name: 'German' }));
    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(1));
    expect(calls('app_snapshot')).toHaveLength(snapshotsBefore + 1);
  });

  it('registers clipboard_recording_types_changed in non-settings windows', async () => {
    const view = await mount('clipboard');
    expect(bridge.listeners.get('clipboard_recording_types_changed')?.size).toBe(1);
    await emit('clipboard_recording_types_changed', {
      text: false,
      image: false,
      files: false,
    });
    expect(bridge.listeners.get('clipboard_recording_types_changed')?.size).toBe(1);
    view.unmount();
    await act(async () => {});
  });

  it('coalesces repeated window motion events without redundant DOM mutations or subscriber notifications', async () => {
    await mount();
    const subscriber = vi.fn();
    const unsubscribe = subscribeWindowMove(subscriber);
    let attributeMutations = 0;
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        if (record.type === 'attributes' && record.attributeName === 'data-window-moving') {
          attributeMutations += 1;
        }
      }
    });
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-window-moving'] });

    try {
      fireEvent(window, new Event('resize'));
      fireEvent(window, new Event('nami:window-resized'));
      fireEvent(window, new Event('nami:window-moved'));
      fireEvent(window, new Event('resize'));
      await act(async () => {});

      expect(document.documentElement.dataset.windowMoving).toBe('true');
      expect(subscriber).toHaveBeenCalledTimes(1);
      expect(subscriber).toHaveBeenLastCalledWith(true, null);
      expect(attributeMutations).toBe(1);

      fireEvent.pointerMove(document.body, { buttons: 0, clientX: 24, clientY: 24 });
      await act(async () => {});

      expect(document.documentElement.dataset.windowMoving).toBeUndefined();
      expect(subscriber).toHaveBeenCalledTimes(2);
      expect(subscriber).toHaveBeenLastCalledWith(false, document.body);
      expect(attributeMutations).toBe(2);

      fireEvent(window, new Event('nami:window-resized'));
      await act(async () => {});
      expect(subscriber).toHaveBeenCalledTimes(3);
      expect(attributeMutations).toBe(3);
    } finally {
      observer.disconnect();
      unsubscribe();
    }
  });

  it('stops the scanning ActivityBeam on initial snapshot failure and reconnects on Retry', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    let shouldFail = true;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'app_snapshot' && shouldFail) throw new Error('snapshot_unavailable');
      return original(name, args);
    });

    await mount();
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('The operation did not complete'));
    expect(screen.queryByRole('progressbar')).toBeNull();

    shouldFail = false;
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.getByRole('textbox', { name: 'Source text' })).toBeTruthy());
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('recovers on Retry after a failed view preload and avoids unhandled rejections when onMoved also rejects', async () => {
    let failSettings = true;
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    const onWindowUnhandled = (event: PromiseRejectionEvent) => {
      unhandled.push(event.reason);
    };
    const nodeProcess = (globalThis as { process?: { on(event: string, listener: (reason: unknown) => void): void; off(event: string, listener: (reason: unknown) => void): void } }).process;
    nodeProcess?.on('unhandledRejection', onUnhandled);
    window.addEventListener('unhandledrejection', onWindowUnhandled);
    vi.resetModules();
    vi.doMock('../../src/settings/Settings', () => ({
      get Settings() {
        if (failSettings) throw new Error('chunk_load_failed');
        return function MockedSettings() {
          return <div role="region" aria-label="Mocked Settings">Settings ready</div>;
        };
      },
    }));

    try {
      const { default: FreshApp } = await import('../../src/App');
      bridge.label = 'settings';

      // (a) View preload fails -> error banner shown, ActivityBeam stops, Retry reloads chunk and recovers.
      render(<FreshApp />);
      await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('The operation did not complete'));
      expect(screen.queryByRole('progressbar')).toBeNull();

      failSettings = false;
      fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
      await waitFor(() => expect(screen.getByRole('region', { name: 'Mocked Settings' })).toBeTruthy());
      expect(screen.queryByRole('alert')).toBeNull();

      // (b) Both onMoved and view preload reject -> early subscription abort leaves no unhandled rejection.
      cleanup();
      vi.resetModules();
      failSettings = true;
      vi.doMock('../../src/settings/Settings', () => ({
        get Settings() {
          if (failSettings) throw new Error('chunk_load_failed');
          return function MockedSettingsAfterMoved() {
            return <div role="region" aria-label="Mocked Settings">Settings recovered</div>;
          };
        },
      }));
      const { default: FreshApp2 } = await import('../../src/App');
      bridge.moved.mockRejectedValueOnce(new Error('on_moved_failed'));

      render(<FreshApp2 />);
      await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('The operation did not complete'));
      expect(screen.queryByRole('progressbar')).toBeNull();
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
      expect(unhandled).toHaveLength(0);

      failSettings = false;
      fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
      await waitFor(() => expect(screen.getByRole('region', { name: 'Mocked Settings' })).toBeTruthy());
    } finally {
      nodeProcess?.off('unhandledRejection', onUnhandled);
      window.removeEventListener('unhandledrejection', onWindowUnhandled);
      vi.doUnmock('../../src/settings/Settings');
      vi.resetModules();
    }
  });

  it('gates drag-region window_start_drag behind pointer movement and shields document bubble from Tauri drag.js', async () => {
    await mount();
    const dragStrip = document.querySelector<HTMLElement>('.drag-strip[data-tauri-drag-region]')!;
    expect(dragStrip).toBeTruthy();

    const documentBubble = vi.fn();
    document.addEventListener('mousedown', documentBubble);
    try {
      // 1) Plain click or < 3px jitter on drag region must NOT start drag and must stop propagation before document bubble.
      fireEvent.mouseDown(dragStrip, { button: 0, detail: 1, clientX: 40, clientY: 8 });
      expect(documentBubble).not.toHaveBeenCalled();
      fireEvent.mouseMove(dragStrip, { buttons: 1, clientX: 42, clientY: 8 });
      expect(calls('window_start_drag')).toHaveLength(0);
      fireEvent.mouseUp(dragStrip, { button: 0, clientX: 42, clientY: 8 });
      expect(calls('window_start_drag')).toHaveLength(0);

      // 2) Pressing and moving >= 3px with primary button held invokes window_start_drag exactly once.
      fireEvent.mouseDown(dragStrip, { button: 0, detail: 1, clientX: 40, clientY: 8 });
      fireEvent.mouseMove(dragStrip, { buttons: 1, clientX: 44, clientY: 8 });
      fireEvent.mouseMove(dragStrip, { buttons: 1, clientX: 52, clientY: 12 });
      expect(calls('window_start_drag')).toHaveLength(1);
      fireEvent.mouseUp(dragStrip, { button: 0, clientX: 52, clientY: 12 });

      // 3) Moving >= 3px after mouse release (buttons=0) or after window blur must NOT start drag.
      fireEvent.mouseDown(dragStrip, { button: 0, detail: 1, clientX: 40, clientY: 8 });
      fireEvent.mouseMove(dragStrip, { buttons: 0, clientX: 60, clientY: 20 });
      expect(calls('window_start_drag')).toHaveLength(1);

      fireEvent.mouseDown(dragStrip, { button: 0, detail: 1, clientX: 40, clientY: 8 });
      fireEvent(window, new Event('blur'));
      fireEvent.mouseMove(dragStrip, { buttons: 1, clientX: 60, clientY: 20 });
      expect(calls('window_start_drag')).toHaveLength(1);

      // 4) Non-drag-region controls and double-clicks (detail=2) still bubble normally without invoking window_start_drag.
      fireEvent.mouseDown(source(), { button: 0, detail: 1, clientX: 20, clientY: 20 });
      expect(documentBubble).toHaveBeenCalledTimes(1);
      fireEvent.mouseMove(source(), { buttons: 1, clientX: 40, clientY: 20 });
      expect(calls('window_start_drag')).toHaveLength(1);
      fireEvent.mouseUp(source(), { button: 0, clientX: 40, clientY: 20 });

      fireEvent.mouseDown(dragStrip, { button: 0, detail: 2, clientX: 40, clientY: 8 });
      expect(documentBubble).toHaveBeenCalledTimes(2);
      fireEvent.mouseMove(dragStrip, { buttons: 1, clientX: 60, clientY: 20 });
      expect(calls('window_start_drag')).toHaveLength(1);
      fireEvent.mouseUp(dragStrip, { button: 0, clientX: 60, clientY: 20 });
    } finally {
      document.removeEventListener('mousedown', documentBubble);
    }
  });
});
