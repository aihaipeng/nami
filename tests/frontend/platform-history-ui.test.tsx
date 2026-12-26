// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
import { defaultTranslationShortcuts } from '../../src/shared/shortcuts';
import { HistoryFooter } from '../../src/shared/HistoryFooter';
import { SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS } from '../../src/settings/SettingsOverlayScrollbar';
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
      // Collapsed Windows full-canvas stage stays aligned with `clipboardDetailSide` so
      // `.history-clip` sits at the exact right-anchored x=500 before left-side expand/collapse
      // and never triggers a cross-process flex-direction flip race.
      expect(document.documentElement.dataset.detailSide).toBe('left');
      expect(shell.dataset.viewportLeft).toBe('500');
      expect(shell.dataset.viewportWidth).toBe('380');
      expect(document.documentElement.style.getPropertyValue('--viewport-left')).toBe('500px');
      expect(document.documentElement.style.getPropertyValue('--viewport-width')).toBe('380px');
      expect(document.documentElement.style.getPropertyValue('--list-viewport-left')).toBe('500px');
      expect(document.documentElement.style.getPropertyValue('--list-viewport-width')).toBe('380px');
      await windowState({ clipboardDetailVisible: false, rightExtent: 0, clipboardDetailSide: 'right' });
      expect(document.documentElement.dataset.detailSide).toBe('right');
      expect(shell.dataset.viewportLeft).toBe('0');
      expect(shell.dataset.viewportWidth).toBe('380');
      expect(document.documentElement.style.getPropertyValue('--list-viewport-left')).toBe('0px');
      expect(document.title).toBe('Nami');
    } finally {
      style.remove();
    }
  });

  it('hides macOS-only system permissions and recent-copy menu bar toggle on Windows while exposing a System Tray switch', async () => {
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
    expect(within(traySection).queryByRole('radiogroup', { name: 'Show in System Tray' })).toBeNull();
    const trayToggle = within(traySection).getByRole<HTMLInputElement>('checkbox', { name: 'Show in System Tray' });
    expect(trayToggle.checked).toBe(true);
    expect(within(traySection).queryByRole('checkbox', { name: /Recent Copy/i })).toBeNull();

    fireEvent.click(trayToggle);
    await waitFor(() => expect(calls('menu_bar_icon_set').at(-1)?.[1]).toEqual({ icon: 'hidden' }));
    expect(trayToggle.checked).toBe(false);

    fireEvent.click(trayToggle);
    await waitFor(() => expect(calls('menu_bar_icon_set').at(-1)?.[1]).toEqual({ icon: 'default' }));
    expect(trayToggle.checked).toBe(true);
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

  it('uses macOS menu widths and the ⌫ delete keycap on Windows', async () => {
    portableClipboard('windows');
    await mount('clipboard');
    const row = await screen.findByRole('button', { name: 'Clipboard: Portable clip' });
    fireEvent.contextMenu(row, { clientX: 80, clientY: 80 });
    const menu = await screen.findByRole('menu', { name: 'Actions' });
    expect(menu.style.width).toBe('216px');
    const deleteItem = within(menu).getByRole('menuitem', { name: /Delete/i });
    expect(deleteItem.textContent).toContain('⌫');
    expect(deleteItem.textContent).not.toContain('Backspace');
  });

  it('blocks Ctrl+W from leaking in Windows clipboard without triggering window_hide', async () => {
    portableClipboard('windows');
    await mount('clipboard');
    await screen.findByRole('button', { name: 'Clipboard: Portable clip' });
    const clipboardEvent = new KeyboardEvent('keydown', { key: 'w', code: 'KeyW', ctrlKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(clipboardEvent);
    expect(clipboardEvent.defaultPrevented).toBe(true);
    expect(calls('window_hide')).toHaveLength(0);
  });

  it('blocks Ctrl+W from leaking in Windows translation without triggering window_hide', async () => {
    portable('windows');
    bridge.snapshot.window.standaloneTranslationVisible = true;
    await mount('translation');
    const translationEvent = new KeyboardEvent('keydown', { key: 'w', code: 'KeyW', ctrlKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(translationEvent);
    expect(translationEvent.defaultPrevented).toBe(true);
    expect(calls('window_hide')).toHaveLength(0);
  });

  it('checks Windows Ctrl+1..9 quick-paste conflicts using primaryModifier instead of meta', async () => {
    portableClipboard('windows');
    bridge.snapshot.clipboardBinding = { code: 'Digit1', modifiers: ['control'] };
    await mount('clipboard');
    const row = await screen.findByRole('button', { name: 'Clipboard: Portable clip' });
    expect(row.getAttribute('aria-keyshortcuts')).toBeNull();
  });

  it('aligns Windows Settings heights, top-10px toast position, auto scrollbar-gutter, hidden-tray error copy, and Clipboard Formats labels', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);
    try {
      portable('windows');
      bridge.snapshot.capabilities.clipboardWrite = true;
      bridge.snapshot.showInMenuBar = false;
      bridge.snapshot.shortcutErrors = ['Alt+KeyC'];
      await mount('settings');

      // E-03: Windows initial ready height matches Rust `settings_initial_height_for_page` (478).
      await waitFor(() => expect(calls('settings_ready')).toEqual([['settings_ready', { height: 478 }]]));

      // E-04 + F-01: real CSS verification on Windows Settings shell & content.
      const shell = document.querySelector<HTMLElement>('.settings-shell')!;
      expect(shell.dataset.hasTitlebar).toBe('false');
      const viewport = document.querySelector<HTMLElement>('.settings-content-viewport')!;
      expect(getComputedStyle(viewport).position).toBe('relative');
      const content = document.querySelector<HTMLElement>('.settings-content')!;
      expect(getComputedStyle(content).scrollbarGutter).toBe('auto');
      expect(getComputedStyle(content).scrollbarWidth).toBe('none');
      const toastHost = document.querySelector<HTMLElement>('.settings-toast-host')!;
      expect(getComputedStyle(toastHost).top).toBe('10px');

      // E-08: hidden tray shortcut error directs user to reopen Nami rather than a hidden tray.
      expect(screen.getByRole('alert').textContent).toContain('Reopen Nami');

      // E-03: switching tabs reports Windows-specific heights (deducting virtual titlebar).
      fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 522 }]));

      // E-08: Windows Ignore tab shows "Clipboard Formats" without macOS Pasteboard/Universal Clipboard copy.
      const formatsTab = await screen.findByRole('tab', { name: 'Clipboard Formats' });
      expect(screen.queryByRole('tab', { name: 'Pasteboard Types' })).toBeNull();
      fireEvent.click(formatsTab);
      expect(await screen.findByText('No ignored clipboard formats')).toBeTruthy();

      fireEvent.click(screen.getByRole('button', { name: 'About' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 462 }]));
    } finally {
      style.remove();
    }
  });

  it('constrains Windows ActivityBeam and ActionTooltip to visible viewport and suppresses default context menu on non-editable targets', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${clipboardCss}`;
    document.head.appendChild(style);
    try {
      portableClipboard('windows');
      await mount('clipboard');
      await windowState({ clipboardDetailVisible: false, rightExtent: 0, clipboardDetailSide: 'left' });

      const surface = document.querySelector<HTMLElement>('.app-surface.clipboard')!;
      const probeBeam = document.createElement('div');
      probeBeam.className = 'activity-beam';
      surface.appendChild(probeBeam);
      const beamStyle = getComputedStyle(probeBeam);
      expect(beamStyle.left).toBe('500px');
      expect(beamStyle.width).toBe('380px');
      probeBeam.remove();

      const probeTip = document.createElement('div');
      probeTip.className = 'action-tooltip';
      document.body.appendChild(probeTip);
      expect(getComputedStyle(probeTip).maxWidth).toBe('364px');
      probeTip.remove();

      // E-05: Windows suppresses default browser context menu on non-editable background.
      const bgEvent = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
      document.body.dispatchEvent(bgEvent);
      expect(bgEvent.defaultPrevented).toBe(true);

      // Editable inputs keep their native context menu.
      const search = screen.getByRole('searchbox');
      const inputEvent = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
      search.dispatchEvent(inputEvent);
      expect(inputEvent.defaultPrevented).toBe(false);
    } finally {
      style.remove();
    }
  });

  it('uses a zero-layout-shift macOS-style overlay scrollbar on Windows Settings that stays hidden until scroll and fades out after idle', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);

    const OriginalResizeObserver = globalThis.ResizeObserver;
    const observed = new Set<{ target: Element; callback: ResizeObserverCallback }>();
    const triggerResize = (target?: Element) => {
      for (const entry of [...observed]) {
        if (!target || entry.target === target) {
          entry.callback([], {} as ResizeObserver);
        }
      }
    };
    vi.stubGlobal('ResizeObserver', class {
      private callback: ResizeObserverCallback;
      private entries: Array<{ target: Element; callback: ResizeObserverCallback }> = [];
      constructor(callback: ResizeObserverCallback) { this.callback = callback; }
      observe(target: Element) {
        const record = { target, callback: this.callback };
        this.entries.push(record);
        observed.add(record);
      }
      unobserve(target: Element) {
        this.entries = this.entries.filter((entry) => {
          if (entry.target === target) {
            observed.delete(entry);
            return false;
          }
          return true;
        });
      }
      disconnect() {
        for (const entry of this.entries) observed.delete(entry);
        this.entries = [];
      }
    });

    const setScrollGeometry = (el: HTMLElement, clientHeight: number, scrollHeight: number, scrollTop = 0) => {
      Object.defineProperties(el, {
        clientHeight: { configurable: true, value: clientHeight },
        scrollHeight: { configurable: true, value: scrollHeight },
      });
      el.scrollTop = scrollTop;
    };

    try {
      portable('windows');
      const view = await mount('settings');
      await waitFor(() => expect(calls('settings_ready')).toHaveLength(1));

      vi.useFakeTimers();
      try {
        // Non-overflowing page (including 1px fractional-DPI rounding slack) never mounts or shows scrollbar.
        const initialContent = document.querySelector<HTMLElement>('.settings-content')!;
        setScrollGeometry(initialContent, 478, 479, 0);
        act(() => triggerResize(initialContent));
        fireEvent.wheel(initialContent, { deltaY: 80 });
        expect(screen.queryByRole('scrollbar')).toBeNull();

        // Dynamic overflow first discovered on wheel before ResizeObserver fires still mounts AND reveals immediately.
        setScrollGeometry(initialContent, 478, 900, 0);
        fireEvent.wheel(initialContent, { deltaY: 40 });
        const dynamicBar = screen.getByRole('scrollbar', { name: 'Scroll General' });
        expect(dynamicBar.classList.contains('visible')).toBe(true);

        // Switch to Appearance (tall/overflowing page with wallpapers or expanded smart views).
        fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
        const appearanceContent = document.querySelector<HTMLElement>('.settings-content')!;
        const appearancePage = document.querySelector<HTMLElement>('.settings-page')!;
        expect(appearanceContent.dataset.resizing).toBe('true');
        expect(getComputedStyle(appearanceContent).scrollbarWidth).toBe('none');

        setScrollGeometry(appearanceContent, 600, 1200, 0);
        act(() => triggerResize(appearancePage));

        // Scrollbar exists in DOM for overflowing page with overlay positioning, but stays hidden on open/tab switch.
        const scrollbar = screen.getByRole('scrollbar', { name: 'Scroll Appearance' });
        const thumb = scrollbar.querySelector<HTMLElement>('.settings-overlay-scrollbar-thumb')!;
        const barStyle = getComputedStyle(scrollbar);
        expect(barStyle.position).toBe('absolute');
        expect(barStyle.right).toBe('2px');
        expect(barStyle.width).toBe('12px');
        expect(scrollbar.tabIndex).toBe(-1);
        expect(scrollbar.classList.contains('visible')).toBe(false);
        expect(barStyle.pointerEvents).toBe('none');
        expect(getComputedStyle(thumb).opacity).toBe('0');

        // During the 260ms height-resize lock, wheel must not flash; scroll updates geometry silently.
        fireEvent.wheel(appearanceContent, { deltaY: 60 });
        expect(scrollbar.classList.contains('visible')).toBe(false);
        appearanceContent.scrollTop = 90;
        fireEvent.scroll(appearanceContent);
        expect(scrollbar.classList.contains('visible')).toBe(false);
        act(() => vi.advanceTimersByTime(32));
        expect(scrollbar.getAttribute('aria-valuenow')).toBe('90');

        // Once the resize lock clears, scrollbar still remains hidden (zero flicker / layout shift).
        act(() => vi.advanceTimersByTime(228));
        expect(appearanceContent.getAttribute('data-resizing')).toBeNull();
        expect(getComputedStyle(appearanceContent).scrollbarWidth).toBe('none');
        expect(scrollbar.classList.contains('visible')).toBe(false);

        // Hovering the hidden scrollbar edge must not wake it up without scrolling.
        fireEvent.pointerEnter(scrollbar);
        fireEvent.pointerMove(scrollbar);
        expect(scrollbar.classList.contains('visible')).toBe(false);

        // Real user scroll reveals the overlay scrollbar and updates thumb imperatively via rAF without re-render.
        const firstSection = appearancePage.querySelector('section')!;
        appearanceContent.scrollTop = 180;
        fireEvent.scroll(appearanceContent);
        expect(scrollbar.classList.contains('visible')).toBe(true);
        expect(getComputedStyle(scrollbar).pointerEvents).toBe('auto');
        expect(getComputedStyle(thumb).opacity).toBe('1');
        const rafFlushMs = 32;
        act(() => vi.advanceTimersByTime(rafFlushMs));
        expect(scrollbar.getAttribute('aria-valuemax')).toBe('600');
        expect(scrollbar.getAttribute('aria-valuenow')).toBe('180');
        expect(thumb.style.transform).toMatch(/^translate3d\(0(px)?,\s*88\.2px,\s*0(px)?\)$/);
        expect(thumb.style.height).toBe('294px');
        expect(appearancePage.querySelector('section')).toBe(firstSection);

        // Fades out automatically after fixed idle interval (1000ms from the scroll event).
        act(() => vi.advanceTimersByTime(SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS - rafFlushMs - 1));
        expect(scrollbar.classList.contains('visible')).toBe(true);
        act(() => vi.advanceTimersByTime(1));
        expect(scrollbar.classList.contains('visible')).toBe(false);
        expect(getComputedStyle(scrollbar).pointerEvents).toBe('none');
        expect(getComputedStyle(thumb).opacity).toBe('0');

        // Pinch-to-zoom (ctrl+wheel) and wheel from inside an open modal dialog (even Text node) do not wake scrollbar.
        fireEvent.wheel(appearanceContent, { deltaY: 60, ctrlKey: true });
        expect(scrollbar.classList.contains('visible')).toBe(false);
        const modal = document.createElement('dialog');
        modal.setAttribute('open', '');
        const textNode = document.createTextNode('Modal text');
        modal.appendChild(textNode);
        appearanceContent.appendChild(modal);
        textNode.dispatchEvent(new WheelEvent('wheel', { deltaY: 60, bubbles: true }));
        expect(scrollbar.classList.contains('visible')).toBe(false);
        modal.remove();

        // Boundary wheel at top reveals the scrollbar on overflowing pages; dragging color overrides hover color.
        appearanceContent.scrollTop = 0;
        fireEvent.wheel(appearanceContent, { deltaY: -40 });
        expect(scrollbar.classList.contains('visible')).toBe(true);
        fireEvent.pointerEnter(scrollbar);
        expect(scrollbar.dataset.hovered).toBe('true');
        const hoveredBg = getComputedStyle(thumb).backgroundColor;
        scrollbar.setAttribute('data-dragging', 'true');
        const draggingBg = getComputedStyle(thumb).backgroundColor;
        expect(draggingBg).not.toBe(hoveredBg);
        scrollbar.removeAttribute('data-dragging');

        // Switching tabs immediately hides the scrollbar and leaves no leaked timers on unmount.
        fireEvent.click(screen.getByRole('button', { name: 'About' }));
        expect(screen.queryByRole('scrollbar')).toBeNull();
        view.unmount();
        expect(vi.getTimerCount()).toBe(0);
      } finally {
        vi.useRealTimers();
      }
    } finally {
      vi.stubGlobal('ResizeObserver', OriginalResizeObserver);
      style.remove();
    }
  });

  it('supports track-click jump, thumb drag capture cleanup, keyboard scroll, hover dismissal guards, and content shrink unmount on Windows Settings', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);

    const OriginalResizeObserver = globalThis.ResizeObserver;
    const observed = new Set<{ target: Element; callback: ResizeObserverCallback }>();
    const triggerResize = (target?: Element) => {
      for (const entry of [...observed]) {
        if (!target || entry.target === target) {
          entry.callback([], {} as ResizeObserver);
        }
      }
    };
    vi.stubGlobal('ResizeObserver', class {
      private callback: ResizeObserverCallback;
      private entries: Array<{ target: Element; callback: ResizeObserverCallback }> = [];
      constructor(callback: ResizeObserverCallback) { this.callback = callback; }
      observe(target: Element) {
        const record = { target, callback: this.callback };
        this.entries.push(record);
        observed.add(record);
      }
      unobserve(target: Element) {
        this.entries = this.entries.filter((entry) => {
          if (entry.target === target) {
            observed.delete(entry);
            return false;
          }
          return true;
        });
      }
      disconnect() {
        for (const entry of this.entries) observed.delete(entry);
        this.entries = [];
      }
    });

    try {
      portable('windows');
      const view = await mount('settings');
      await waitFor(() => expect(calls('settings_ready')).toHaveLength(1));

      vi.useFakeTimers();
      try {
        const content = document.querySelector<HTMLElement>('.settings-content')!;
        const page = document.querySelector<HTMLElement>('.settings-page')!;
        Object.defineProperties(content, {
          clientHeight: { configurable: true, value: 400 },
          scrollHeight: { configurable: true, value: 1000 },
        });
        content.scrollTop = 0;
        act(() => triggerResize(page));

        const scrollbar = screen.getByRole('scrollbar', { name: 'Scroll General' });
        const thumb = scrollbar.querySelector<HTMLElement>('.settings-overlay-scrollbar-thumb')!;
        Object.defineProperty(scrollbar, 'clientHeight', { configurable: true, value: 388 });
        scrollbar.getBoundingClientRect = () => ({
          top: 6, bottom: 394, left: 566, right: 578, width: 12, height: 388, x: 566, y: 6, toJSON() { return {}; },
        });

        // Reveal via wheel, then verify track click (outside thumb) jumps scrollTop immediately.
        fireEvent.wheel(content, { deltaY: 40 });
        expect(scrollbar.classList.contains('visible')).toBe(true);
        fireEvent.pointerDown(scrollbar, { pointerId: 3, button: 0, clientX: 572, clientY: 320 });
        expect(content.scrollTop).toBeGreaterThan(200);
        // Unrelated pointerId must not terminate the active drag.
        fireEvent.pointerUp(scrollbar, { pointerId: 99, clientX: 400, clientY: 320 });
        expect(scrollbar.dataset.dragging).toBe('true');
        fireEvent.pointerUp(scrollbar, { pointerId: 3, clientX: 400, clientY: 320 });
        expect(scrollbar.dataset.dragging).toBeUndefined();

        // Thumb drag updates scrollTop smoothly and releases pointer capture when aborted by tab switch.
        const releasedIds: number[] = [];
        let capturedId: number | null = null;
        scrollbar.setPointerCapture = (id: number) => { capturedId = id; };
        scrollbar.hasPointerCapture = (id: number) => capturedId === id;
        scrollbar.releasePointerCapture = (id: number) => {
          releasedIds.push(id);
          if (capturedId === id) capturedId = null;
        };
        const beforeThumbDrag = content.scrollTop;
        fireEvent.pointerDown(thumb, { pointerId: 7, button: 0, clientX: 572, clientY: 220 });
        fireEvent.pointerMove(scrollbar, { pointerId: 7, clientX: 572, clientY: 120 });
        expect(content.scrollTop).toBeLessThan(beforeThumbDrag);
        act(() => vi.advanceTimersByTime(32));
        expect(scrollbar.getAttribute('aria-valuenow')).toBe(String(Math.round(content.scrollTop)));

        // Hover dismissal guards: window blur / non-modifier keydown / window move clear hover and resume auto-hide.
        fireEvent.pointerUp(scrollbar, { pointerId: 7, clientX: 572, clientY: 120 });
        fireEvent.pointerEnter(scrollbar);
        expect(scrollbar.dataset.hovered).toBe('true');
        fireEvent(window, new Event('blur'));
        expect(scrollbar.dataset.hovered).toBeUndefined();
        act(() => vi.advanceTimersByTime(SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS));
        expect(scrollbar.classList.contains('visible')).toBe(false);

        // Hover remains suppressed while hoverInactive is set after blur; touch pointer is also ignored.
        fireEvent.wheel(content, { deltaY: 40 });
        fireEvent.pointerEnter(scrollbar);
        expect(scrollbar.dataset.hovered).toBeUndefined();
        // Moving the mouse inside the viewport lifts hoverInactive; touch hover is still ignored, mouse hover applies, and keydown clears it.
        fireEvent.pointerMove(scrollbar, { pointerType: 'touch', clientX: 572, clientY: 100 });
        expect(scrollbar.dataset.hovered).toBeUndefined();
        fireEvent.pointerMove(scrollbar, { pointerType: 'mouse', clientX: 572, clientY: 100 });
        expect(scrollbar.dataset.hovered).toBe('true');
        fireEvent.keyDown(window, { key: 'ArrowDown' });
        expect(scrollbar.dataset.hovered).toBeUndefined();

        // Keyboard focus pauses auto-hide; ArrowDown/PageDown/ArrowUp/PageUp scroll; Home/End are ignored.
        content.scrollTop = 0;
        fireEvent.focus(scrollbar);
        act(() => vi.advanceTimersByTime(SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS + 500));
        expect(scrollbar.classList.contains('visible')).toBe(true);
        fireEvent.keyDown(scrollbar, { key: 'End' });
        expect(content.scrollTop).toBe(0);
        fireEvent.keyDown(scrollbar, { key: 'ArrowDown' });
        expect(content.scrollTop).toBe(40);
        fireEvent.keyDown(scrollbar, { key: 'PageDown' });
        expect(content.scrollTop).toBe(380);
        fireEvent.keyDown(scrollbar, { key: 'Home' });
        expect(content.scrollTop).toBe(380);
        fireEvent.keyDown(scrollbar, { key: 'ArrowUp' });
        expect(content.scrollTop).toBe(340);
        fireEvent.keyDown(scrollbar, { key: 'PageUp' });
        expect(content.scrollTop).toBe(0);
        fireEvent.blur(scrollbar);
        act(() => vi.advanceTimersByTime(SETTINGS_OVERLAY_SCROLLBAR_IDLE_MS));
        expect(scrollbar.classList.contains('visible')).toBe(false);

        // Content shrink unmounts scrollbar and cleans up active drag + pointer capture.
        fireEvent.wheel(content, { deltaY: 40 });
        fireEvent.pointerDown(thumb, { pointerId: 12, button: 0, clientX: 572, clientY: 20 });
        expect(capturedId).toBe(12);
        Object.defineProperty(content, 'scrollHeight', { configurable: true, value: 400 });
        act(() => triggerResize(page));
        expect(screen.queryByRole('scrollbar')).toBeNull();
        expect(releasedIds).toContain(12);

        view.unmount();
        expect(vi.getTimerCount()).toBe(0);
      } finally {
        vi.useRealTimers();
      }
    } finally {
      vi.stubGlobal('ResizeObserver', OriginalResizeObserver);
      style.remove();
    }
  });

  it('keeps native macOS overlay scrollbar on macOS Settings without mounting the Windows custom overlay scrollbar', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);
    try {
      await mount('settings');
      await waitFor(() => expect(calls('settings_ready')).toHaveLength(1));
      const content = document.querySelector<HTMLElement>('.settings-content')!;
      expect(getComputedStyle(content).scrollbarGutter).toBe('stable');
      Object.defineProperties(content, {
        clientHeight: { configurable: true, value: 400 },
        scrollHeight: { configurable: true, value: 900 },
      });
      fireEvent.scroll(content);
      expect(screen.queryByRole('scrollbar')).toBeNull();
    } finally {
      style.remove();
    }
  });
});
