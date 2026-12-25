// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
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
    selection: false, imageOcr: false, screenshotTranslation: false, appleTranslation: false, clipboardWrite: false, autoPaste: false, clipboardOpenTarget: false, clipboardDrag: false, launchAtLogin: false, menuBarToggle: false, accessibilityPermission: false, screenRecordingPermission: false, fullDiskAccessPermission: false,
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
  it.each(['windows', 'linux'] as const)('renders portable clipboard list and static non-draggable divider in a %s Tauri host', async (platform) => {
    portableClipboard(platform); await mount('clipboard');
    await screen.findByRole('button', { name: 'Clipboard: Portable clip' });
    const divider = document.querySelector<HTMLElement>('.history-divider')!;
    expect(divider).toBeTruthy();
    expect(divider.getAttribute('aria-hidden')).toBe('true');
    expect(divider.getAttribute('role')).toBe('presentation');
    expect(divider.hasAttribute('tabindex')).toBe(false);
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

  it('applies width updates immediately and leaves visibility changes eligible for opening animation', async () => {
    portableClipboard(); await mount('clipboard');
    const clip = document.querySelector<HTMLElement>('.history-clip')!;
    expect(clip.style.transition).toBe('');
    await windowState({ clipboardWidth: 404, clipboardExtent: 404 });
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
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', metaKey: true, altKey: true });
    expect(calls('window_pin')).toHaveLength(0);
    fireEvent.keyDown(source(), { key: 'p', code: 'KeyP', ctrlKey: true, altKey: true });
    expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'translation', pinned: true });
    fireEvent.keyDown(source(), { key: 'w', code: 'KeyW', metaKey: true });
    fireEvent.keyDown(source(), { key: 'w', code: 'KeyW', ctrlKey: true });
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.keyDown(source(), { key: 'Escape', code: 'Escape' });
    expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'translation' });
    expect(screen.queryByRole('button', { name: 'Translate' })).toBeNull();
  });

  it('shows platform capability information instead of macOS permission actions', async () => {
    portable('linux'); await mount('settings');
    expect(screen.queryByRole('button', { name: 'Request Permission' })).toBeNull();
    expect(screen.getByText(/System permissions aren’t available/)).toBeTruthy();
    expect(calls('permission_request')).toHaveLength(0);
  });

  it('updates material and permission UI when a refreshed capability snapshot changes', async () => {
    await mount('settings');
    expect(screen.getAllByRole('button', { name: 'Request Permission' })).toHaveLength(2);
    portable();
    fireEvent(window, new FocusEvent('focus'));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Request Permission' })).toBeNull());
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

  it('keeps the center divider non-interactive on pointer and keyboard events', async () => {
    portableClipboard(); await mount('clipboard');
    const divider = document.querySelector<HTMLElement>('.history-divider')!;
    const shell = document.querySelector<HTMLElement>('.translation-shell')!;
    expect(divider).toBeTruthy();

    fireEvent.pointerDown(divider, { button: 0, screenX: 380, pointerId: 1 });
    fireEvent.pointerMove(divider, { screenX: 450, pointerId: 1 });
    fireEvent.pointerUp(divider, { screenX: 465, pointerId: 1 });
    fireEvent.keyDown(divider, { key: 'ArrowRight' });
    await flushFrames();
    expect(calls('clipboard_width_set')).toHaveLength(0);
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
        primaryModifier="meta"
      />,
    );

    const btn = screen.getByRole('button', { name: 'Shortcuts' });
    expect(btn.getAttribute('aria-keyshortcuts')).toBe('Meta+K');
    fireEvent.click(btn);
    let dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(within(dialog).getByText('Quick Paste Top 9 Records').nextElementSibling?.textContent).toBe('⌘ 1-9');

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
        primaryModifier="control"
      />,
    );
    expect(btn.getAttribute('aria-keyshortcuts')).toBe('Control+K');
    dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(within(dialog).getByText('Quick Paste Top 9 Records').nextElementSibling?.textContent).toBe('Ctrl 1-9');
    expect(dialog.textContent).not.toContain('⌘');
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

  it('keeps Windows detail pane at full target width over unlayered clipboard.css and publishes fixed wallpaper canvas & viewport bounds', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${clipboardCss}`;
    document.head.appendChild(style);
    try {
      portableClipboard('windows');
      await mount('clipboard');
      const shell = document.querySelector<HTMLElement>('.translation-shell')!;
      const panes = document.querySelector<HTMLElement>('.clipboard-right-panes')!;
      const computedPanes = getComputedStyle(panes);
      expect(computedPanes.width).toBe('500px');
      expect(computedPanes.minWidth).toBe('500px');
      expect(computedPanes.flexGrow).toBe('0');
      expect(computedPanes.flexShrink).toBe('0');
      expect(document.documentElement.style.getPropertyValue('--wallpaper-canvas-width')).toBe('880px');
      expect(shell.dataset.viewportLeft).toBe('0');
      expect(shell.dataset.viewportWidth).toBe('880');

      await windowState({ clipboardDetailVisible: false, rightExtent: 0, clipboardDetailSide: 'left' });
      // Collapsed Windows full-canvas stage stays pinned at x=0 (`detailSide="right"`) so
      // dragging across the screen never shifts wallpaper or desyncs child_x.
      expect(document.documentElement.dataset.detailSide).toBe('right');
      expect(shell.dataset.viewportLeft).toBe('0');
      expect(shell.dataset.viewportWidth).toBe('380');
      expect(document.documentElement.style.getPropertyValue('--viewport-left')).toBe('0px');
      expect(document.documentElement.style.getPropertyValue('--viewport-width')).toBe('380px');
      expect(document.title).toBe('Nami');
    } finally {
      style.remove();
    }
  });

  it('hides macOS-only system permissions and recent-copy menu bar toggle on Windows while exposing System Tray icon control', async () => {
    portable('windows');
    bridge.snapshot.capabilities.menuBarToggle = true;
    bridge.snapshot.capabilities.menuBarRecentCopy = false;
    bridge.snapshot.showInMenuBar = true;
    bridge.snapshot.menuBarIcon = 'default';
    await mount('settings');

    expect(document.title).toBe('Nami');
    expect(screen.queryByRole('region', { name: 'System Permissions' })).toBeNull();
    expect(screen.queryByText(/System permissions aren’t available/)).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const traySection = await screen.findByRole('region', { name: 'System Tray' });
    expect(within(traySection).getByRole('radiogroup', { name: 'Show in System Tray' })).toBeTruthy();
    expect(within(traySection).queryByRole('checkbox', { name: /Recent Copy/i })).toBeNull();
  });

  it('allows full 0% window tint transparency on Windows while keeping the 30% floor on Linux', async () => {
    portable('windows');
    await mount('clipboard');
    await emit('window_opacity_changed', 0);
    expect(document.documentElement.style.getPropertyValue('--window-tint-alpha')).toBe('0');
    await emit('window_opacity_changed', 18);
    expect(document.documentElement.style.getPropertyValue('--window-tint-alpha')).toBe('0.18');
  });

  it('keeps the 30% readability floor on Linux without native backdrop', async () => {
    portable('linux');
    await mount('clipboard');
    await emit('window_opacity_changed', 0);
    expect(document.documentElement.style.getPropertyValue('--window-tint-alpha')).toBe('0.3');
  });
});
