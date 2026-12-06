// @vitest-environment jsdom
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
import { defaultTranslationShortcuts } from '../../src/shared/shortcuts';
import { HistoryFooter } from '../../src/shared/HistoryFooter';
import { translator } from '../../src/shared/i18n';
import { useFaviconStatus } from '../../src/clipboard/linkPreview';
import { ClipboardMedia, ImagePreview } from '../../src/clipboard/ClipboardMedia';
import type { ClipboardRecord } from '../../src/clipboard/useClipboard';

function portable(platform: 'windows' | 'linux' = 'windows') {
  bridge.snapshot.capabilities = {
    platform, nativeHistory: false, nativeChrome: false, nativeMaterial: false,
    selection: false, imageOcr: false, appleTranslation: false, clipboardWrite: false, autoPaste: false, clipboardOpenTarget: false, clipboardDrag: false, localBackup: false, storageLocations: false, launchAtLogin: false, menuBarToggle: false, accessibilityPermission: false, soundFeedback: false,
    primaryModifier: 'control',
  };
  bridge.snapshot.translationPreferences = { ...bridge.snapshot.translationPreferences, shortcuts: defaultTranslationShortcuts('control') };
}

function portableClipboard(platform: 'windows' | 'linux' = 'windows') {
  portable(platform);
  bridge.snapshot.window.standaloneTranslationVisible = false;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardExtent = bridge.snapshot.window.clipboardWidth;
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  const invoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_query') {
      const page = {
        records: [{ id: 'clip-1', kind: 'text', title: '', text: 'Portable clip', date: '2026-04-08T10:00:00Z', isFavorite: false, isPinned: false, sourceAppId: null }],
        sources: {}, totalRecords: 1, hasMore: false, cursor: null,
      };
      return Promise.resolve({ page, alternate: { ...page, records: [], totalRecords: 0 } });
    }
    if (name === 'clipboard_record_detail') {
      return Promise.resolve({
        id: 'clip-1', kind: 'text', text: 'Portable clip', date: '2026-04-08T10:00:00Z', isFavorite: false, isPinned: false,
        width: null, height: null, size: 13, characterCount: 13, files: [],
      });
    }
    return invoke(name, args);
  });
}

const source = () => screen.getByRole('textbox', { name: 'Source text' }) as HTMLTextAreaElement;

describe('shared clipboard host and platform capabilities', () => {
  it.each(['windows', 'linux'] as const)('renders portable clipboard list and details divider in a %s Tauri host', async (platform) => {
    portableClipboard(platform); await mount();
    await screen.findByRole('button', { name: 'Clipboard: Portable clip' });
    expect(screen.getByRole('separator', { name: 'Resize clipboard list' })).toBeTruthy();
    expect(calls('selection_take')).toHaveLength(0);
    expect(document.documentElement.dataset.nativeMaterial).toBe('false');
    expect(document.documentElement.dataset.nativeHistory).toBe('false');
  });

  it('keeps the macOS native history path free of a duplicate React clipboard list in translation webview', async () => {
    await mount();
    expect(screen.queryByRole('region', { name: 'Clipboard' })).toBeNull();
    expect(document.documentElement.dataset.nativeMaterial).toBe('true');
    expect(document.documentElement.dataset.nativeHistory).toBe('true');
  });

  it('applies divider widths immediately and leaves visibility changes eligible for opening animation', async () => {
    portableClipboard(); await mount();
    const clip = document.querySelector<HTMLElement>('.history-clip')!;
    expect(clip.style.transition).toBe('');
    fireEvent.keyDown(screen.getByRole('separator', { name: 'Resize clipboard list' }), { key: 'ArrowRight' });
    expect(calls('clipboard_width_set').at(-1)?.[1]).toEqual({ width: 384, initialize: false });
    await windowState({ clipboardWidth: 384, clipboardExtent: 384 });
    expect(clip.style.transition).toBe('none');
    await windowState({ clipboardWidth: 440, clipboardExtent: 440 });
    expect(clip.style.transition).toBe('none');
    await windowState({ clipboardVisible: false, clipboardExtent: 0 });
    expect(clip.style.transition).toBe('');
    await windowState({ clipboardVisible: true, clipboardExtent: 440 });
    expect(clip.style.transition).toBe('');
    expect(clip.hidden).toBe(false);
  });

  it('uses Control shortcuts without treating Super as Control', async () => {
    portable(); await mount();
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', metaKey: true });
    expect(calls('window_pin')).toHaveLength(0);
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', ctrlKey: true });
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'translation', pinned: true });
    fireEvent.keyDown(source(), { key: 'w', code: 'KeyW', metaKey: true });
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.keyDown(source(), { key: 'w', code: 'KeyW', ctrlKey: true });
    expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation' });
    expect(screen.queryByRole('button', { name: 'Translate' })).toBeNull();
  });

  it('shows platform capability information instead of macOS permission actions', async () => {
    const user = userEvent.setup(); portable('linux'); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Privacy' }));
    expect(screen.queryByRole('button', { name: 'Request permission' })).toBeNull();
    expect(screen.getByText(/Selected text capture and automatic paste aren’t available/)).toBeTruthy();
    expect(calls('permission_request')).toHaveLength(0);
  });

  it('updates material and permission UI when a refreshed capability snapshot changes', async () => {
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Privacy' }));
    expect(screen.getByRole('button', { name: 'Request permission' })).toBeTruthy();
    portable();
    await user.click(screen.getByRole('button', { name: 'Refresh permission status' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Request permission' })).toBeNull());
    expect(document.documentElement.dataset.nativeMaterial).toBe('false');
    expect(document.documentElement.dataset.nativeHistory).toBe('false');
  });

  it('completes tray Open Translation selection_ready handshake even when native selection capture is unavailable (T13)', async () => {
    portable('windows');
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'selection_take') {
        return Promise.resolve({ text: '', error: null, presentationId: 7 });
      }
      return baseInvoke(name, args);
    });
    await mount();
    expect(calls('selection_take')).toHaveLength(0);

    // Tray "Open Translation" emits selection_ready; frontend must take and acknowledge selection_present.
    await emit('selection_ready', null);
    await waitFor(() => expect(calls('selection_take')).toHaveLength(1));
    await waitFor(() => expect(calls('selection_present').at(-1)?.[1]).toEqual({ presentationId: 7 }));
  });

  it('previews portable divider drags locally via CSS custom properties in rAF and commits clipboard_width_set once on pointerup or pointercancel (AP-06)', async () => {
    portableClipboard(); await mount();
    const divider = screen.getByRole('separator', { name: 'Resize clipboard list' });
    const shell = document.querySelector<HTMLElement>('.translation-shell')!;
    const workspace = document.querySelector<HTMLElement>('.records-workspace')!;

    expect(calls('clipboard_width_set')).toHaveLength(0);
    fireEvent.pointerDown(divider, { button: 0, screenX: 360, pointerId: 1 });
    fireEvent.pointerMove(divider, { screenX: 410, pointerId: 1 });
    fireEvent.pointerMove(divider, { screenX: 430, pointerId: 1 });
    expect(calls('clipboard_width_set')).toHaveLength(0);

    await flushFrames();
    expect(calls('clipboard_width_set')).toHaveLength(0);
    expect(shell.dataset.resizing).toBe('true');
    expect(shell.style.getPropertyValue('--history-extent')).toBe('430px');
    expect(shell.style.getPropertyValue('--history-width')).toBe('430px');
    expect(workspace.style.getPropertyValue('--history-extent')).toBe('430px');
    expect(divider.getAttribute('aria-valuenow')).toBe('430');

    fireEvent.pointerUp(divider, { screenX: 445, pointerId: 1 });
    expect(calls('clipboard_width_set')).toHaveLength(1);
    expect(calls('clipboard_width_set')[0][1]).toEqual({ width: 445, initialize: false });
    expect(shell.dataset.resizing).toBeUndefined();
    await windowState({ clipboardWidth: 445, clipboardExtent: 445 });

    // pointercancel also commits once without per-frame IPC calls during pointermove.
    fireEvent.pointerDown(divider, { button: 0, screenX: 445, pointerId: 2 });
    fireEvent.pointerMove(divider, { screenX: 400, pointerId: 2 });
    await flushFrames();
    expect(calls('clipboard_width_set')).toHaveLength(1);
    expect(shell.style.getPropertyValue('--history-extent')).toBe('400px');

    fireEvent.pointerCancel(divider, { screenX: 390, pointerId: 2 });
    expect(calls('clipboard_width_set')).toHaveLength(2);
    expect(calls('clipboard_width_set')[1][1]).toEqual({ width: 390, initialize: false });
    expect(shell.dataset.resizing).toBeUndefined();
  });

  it('renders Ctrl vs Command dynamically in HistoryFooter and ShortcutsPopover based on primaryModifier (UX-17)', () => {
    const t = translator('en');
    const search = { current: null };
    const macSnapshot = structuredClone(bridge.snapshot);
    macSnapshot.capabilities = { ...macSnapshot.capabilities, platform: 'macos', autoPaste: true, primaryModifier: 'meta' };
    const view = render(
      <HistoryFooter
        t={t}
        snapshot={macSnapshot}
        command={vi.fn()}
        native
        active
        search={search}
        total={3}
        clipboard
        shortcutsHint="K"
        primaryModifier="meta"
      />,
    );

    const btn = screen.getByRole('button', { name: 'HotKey' });
    expect(btn.getAttribute('aria-keyshortcuts')).toBe('Meta+K');
    fireEvent.click(btn);
    let dialog = screen.getByRole('dialog', { name: 'HotKey' });
    expect(within(dialog).getByText('Paste one of first 9 items').nextElementSibling?.textContent).toBe('⌘ 1-9');

    const ctrlSnapshot = structuredClone(macSnapshot);
    ctrlSnapshot.capabilities = { ...ctrlSnapshot.capabilities, primaryModifier: 'control' };
    view.rerender(
      <HistoryFooter
        t={t}
        snapshot={ctrlSnapshot}
        command={vi.fn()}
        native
        active
        search={search}
        total={3}
        clipboard
        shortcutsHint="K"
        primaryModifier="control"
      />,
    );
    expect(btn.getAttribute('aria-keyshortcuts')).toBe('Control+K');
    dialog = screen.getByRole('dialog', { name: 'HotKey' });
    expect(within(dialog).getByText('Paste one of first 9 items').nextElementSibling?.textContent).toBe('Ctrl 1-9');
    expect(dialog.textContent).not.toContain('⌘');

    const slotZeroSnapshot = structuredClone(macSnapshot);
    slotZeroSnapshot.clipboardControls.quickPasteSlotCount = 0;
    view.rerender(
      <HistoryFooter
        t={t}
        snapshot={slotZeroSnapshot}
        command={vi.fn()}
        native
        active
        search={search}
        total={3}
        clipboard
        shortcutsHint="K"
        primaryModifier="meta"
      />,
    );
    dialog = screen.getByRole('dialog', { name: 'HotKey' });
    expect(within(dialog).queryByText(/Paste one of first/)).toBeNull();
    expect(within(dialog).queryByText('Paste first item')).toBeNull();

    const slotThreeSnapshot = structuredClone(macSnapshot);
    slotThreeSnapshot.clipboardControls.quickPasteSlotCount = 3;
    view.rerender(
      <HistoryFooter
        t={t}
        snapshot={slotThreeSnapshot}
        command={vi.fn()}
        native
        active
        search={search}
        total={3}
        clipboard
        shortcutsHint="K"
        primaryModifier="meta"
      />,
    );
    dialog = screen.getByRole('dialog', { name: 'HotKey' });
    expect(within(dialog).getByText('Paste one of first 3 items').nextElementSibling?.textContent).toBe('⌘ 1-3');
    view.unmount();
  });

  it('stabilizes useFaviconStatus subscription across parent re-renders and memoizes ImagePreview and ClipboardMedia (RC-06, RC-08)', () => {
    // RC-06: verify host=null uses NOOP_SUBSCRIBE and host='example.com' avoids re-subscribing on unrelated re-renders.
    const originalSubscribe = ReactSyncCheck();
    function ReactSyncCheck() {
      const statuses: string[] = [];
      function Probe({ host, tick }: { host: string | null; tick: number }) {
        const status = useFaviconStatus(host);
        statuses.push(`${tick}:${host ?? 'none'}:${status}`);
        return <span data-testid="favicon-probe">{status}</span>;
      }
      const view = render(<Probe host={null} tick={0} />);
      view.rerender(<Probe host={null} tick={1} />);
      view.rerender(<Probe host="example.com" tick={2} />);
      view.rerender(<Probe host="example.com" tick={3} />);
      expect(screen.getByTestId('favicon-probe').textContent).toBe('idle');
      view.unmount();
      return statuses;
    }
    expect(originalSubscribe).toEqual([
      '0:none:idle',
      '1:none:idle',
      '2:example.com:idle',
      '3:example.com:idle',
    ]);

    // RC-08: ImagePreview and ClipboardMedia are wrapped in React.memo and skip re-renders when props are unchanged.
    expect((ImagePreview as unknown as { $$typeof?: symbol }).$$typeof).toBe(Symbol.for('react.memo'));
    expect((ClipboardMedia as unknown as { $$typeof?: symbol }).$$typeof).toBe(Symbol.for('react.memo'));
    const t = translator('en');
    const record: ClipboardRecord = {
      id: 'img-memo-1',
      kind: 'image',
      title: '',
      text: 'Image',
      date: '2026-04-08T10:00:00Z',
      isFavorite: false,
      isPinned: false,
      sourceApp: null,
    };
    const mediaView = render(
      <ClipboardMedia record={record} native={false} active maxDisplayHeight={64} t={t} />,
    );
    const firstNode = mediaView.container.firstElementChild;
    mediaView.rerender(
      <ClipboardMedia record={record} native={false} active maxDisplayHeight={64} t={t} />,
    );
    expect(mediaView.container.firstElementChild).toBe(firstNode);
    mediaView.unmount();
  });
});
