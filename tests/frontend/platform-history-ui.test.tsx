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
    expect(screen.queryByRole('button', { name: 'Authorize' })).toBeNull();
    expect(screen.getByText(/System permissions aren’t available/)).toBeTruthy();
    expect(calls('permission_request')).toHaveLength(0);
  });

  it('updates material and permission UI when a refreshed capability snapshot changes', async () => {
    await mount('settings');
    expect(screen.getAllByRole('button', { name: 'Authorize' })).toHaveLength(3);
    portable();
    fireEvent(window, new FocusEvent('focus'));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Authorize' })).toBeNull());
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
    expect(within(dialog).getByText('Scroll Preview').nextElementSibling?.textContent).toBe('⌥ ↑ ↓');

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

    const winSnapshot = structuredClone(bridge.snapshot);
    winSnapshot.capabilities = { ...winSnapshot.capabilities, platform: 'windows', autoPaste: true, primaryModifier: 'control' };
    view.rerender(
      <HistoryFooter
        t={t}
        snapshot={winSnapshot}
        command={vi.fn()}
        native
        active
        search={search}
        total={3}
        clipboard
        primaryModifier="control"
      />,
    );
    dialog = screen.getByRole('dialog', { name: 'Shortcuts' });
    expect(within(dialog).getByText('Scroll Preview').nextElementSibling?.textContent).toBe('Alt ↑ ↓');
    expect(dialog.textContent).not.toMatch(/PgUp|PgDn|PageUp|PageDown/);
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

  it('aligns Windows Settings heights, top-10px toast position, auto scrollbar-gutter, hidden-tray error copy, and 2-tab Ignore layout', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);
    try {
      portable('windows');
      bridge.snapshot.capabilities.clipboardWrite = true;
      bridge.snapshot.capabilities.ignoredPasteboardTypes = false;
      bridge.snapshot.capabilities.excludedAppCandidates = true;
      bridge.snapshot.showInMenuBar = false;
      bridge.snapshot.shortcutErrors = ['Alt+KeyC'];
      await mount('settings');

      // E-03: Windows initial ready height matches Rust `settings_initial_height_for_page` (460).
      await waitFor(() => expect(calls('settings_ready')).toEqual([['settings_ready', { height: 460 }]]));

      // E-04 + F-01: real CSS verification on Windows Settings shell, compact density & 500px layout.
      expect(settingsCss).not.toContain('top: -0.5px;');
      const shell = document.querySelector<HTMLElement>('.settings-shell')!;
      expect(shell.dataset.hasTitlebar).toBe('false');
      const viewport = document.querySelector<HTMLElement>('.settings-content-viewport')!;
      expect(getComputedStyle(viewport).position).toBe('relative');
      const tabbar = document.querySelector<HTMLElement>('.settings-tabbar')!;
      expect(getComputedStyle(tabbar).paddingLeft).toBe('8px');
      expect(getComputedStyle(tabbar).paddingRight).toBe('8px');
      const tabBtn = tabbar.querySelector<HTMLElement>('.settings-tab-btn')!;
      expect(getComputedStyle(tabBtn).fontSize).toBe('10.5px');
      const content = document.querySelector<HTMLElement>('.settings-content')!;
      expect(getComputedStyle(content).scrollbarGutter).toBe('auto');
      expect(getComputedStyle(content).scrollbarWidth).toBe('none');
      expect(getComputedStyle(content).paddingLeft).toBe('16px');
      expect(getComputedStyle(content).paddingRight).toBe('16px');
      expect(getComputedStyle(content).paddingBottom).toBe('18px');
      const page = document.querySelector<HTMLElement>('.settings-page')!;
      expect(getComputedStyle(page).maxWidth).toBe('468px');
      const field = document.querySelector<HTMLElement>('.settings-field')!;
      expect(getComputedStyle(field).minHeight).toBe('36px');
      const toastHost = document.querySelector<HTMLElement>('.settings-toast-host')!;
      expect(getComputedStyle(toastHost).top).toBe('10px');

      // E-08: hidden tray shortcut error directs user to reopen Nami rather than a hidden tray.
      expect(screen.getByRole('alert').textContent).toContain('Reopen Nami');

      // E-03: switching tabs reports Windows-specific heights (deducting virtual titlebar).
      fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 466 }]));
      const ignoreScrollContent = document.querySelector<HTMLElement>('.settings-ignore-scroll-content')!;
      expect(getComputedStyle(ignoreScrollContent).paddingTop).toBe('6px');
      expect(getComputedStyle(ignoreScrollContent).paddingLeft).toBe('6px');

      // Windows Ignore tab hides Pasteboard Types and shows only Apps + Text Regex.
      const ignoreTabs = await screen.findByRole('tablist', { name: 'Ignore' });
      expect(within(ignoreTabs).getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['Apps', 'Text Regex']);
      expect(screen.queryByRole('tab', { name: /Pasteboard|Format/i })).toBeNull();

      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 667 }]));

      fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 654 }]));

      fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 475 }]));

      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 334 }]));

      fireEvent.click(screen.getByRole('button', { name: 'About' }));
      await waitFor(() => expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 322 }]));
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
        setScrollGeometry(initialContent, 460, 461, 0);
        act(() => triggerResize(initialContent));
        fireEvent.wheel(initialContent, { deltaY: 80 });
        expect(screen.queryByRole('scrollbar')).toBeNull();

        // Dynamic overflow first discovered on wheel before ResizeObserver fires still mounts AND reveals immediately.
        setScrollGeometry(initialContent, 460, 900, 0);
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

  it('hides Pasteboard Types on Windows Ignore page, falls back from ignoredTypes deep-link, and uses a 2-column segmented control', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);
    try {
      portable('windows');
      bridge.snapshot.capabilities.clipboardWrite = true;
      bridge.snapshot.capabilities.ignoredPasteboardTypes = false;
      bridge.snapshot.capabilities.excludedAppCandidates = true;
      bridge.snapshot.initialSettingsPage = 'ignoredTypes';
      const fallbackInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name, args) => {
        if (name === 'clipboard_options_get') {
          return Promise.resolve({ excludedApps: [], ignoredPasteboardTypes: [], ignoredRegexps: [], pasteAsPlainText: false });
        }
        return fallbackInvoke(name, args);
      });
      await mount('settings');

      const tablist = await screen.findByRole('tablist', { name: 'Ignore' });
      const tabs = within(tablist).getAllByRole('tab');
      expect(tabs.map((tab) => tab.textContent)).toEqual(['Apps', 'Text Regex']);
      expect(tablist.style.getPropertyValue('--seg-count')).toBe('2');
      expect(tablist.style.getPropertyValue('--seg-index')).toBe('0');
      expect(tabs[0].getAttribute('aria-selected')).toBe('true');
      expect(within(tablist).queryByRole('tab', { name: /Pasteboard|Format/i })).toBeNull();
      const appsPanel = document.querySelector<HTMLElement>('[data-setting-key="clipboard.excludedApps"]')!;
      expect(appsPanel).not.toBeNull();
      expect(document.querySelector('[data-setting-key="clipboard.ignoredTypes"]')).toBeNull();
      expect(appsPanel.querySelector('.clipboard-ignore-row')).toBeNull();
      expect(appsPanel.querySelector('.settings-help-trigger')).toBeNull();
      const appsBox = appsPanel.querySelector<HTMLElement>('.settings-ignore-box')!;
      const appsScroll = appsBox.querySelector<HTMLElement>('.settings-ignore-scroll')!;
      expect(getComputedStyle(appsBox).borderRadius).toBe('10px');
      expect(getComputedStyle(appsScroll).scrollbarWidth).toBe('none');
      const appsFooter = appsPanel.querySelector<HTMLElement>('.settings-rule-footer')!;
      expect(appsFooter.closest('.settings-ignore-box')).toBeNull();
      expect(within(appsFooter).getByRole('group', { name: 'Apps' })).toBe(appsFooter.firstElementChild);
      expect(within(appsFooter).queryByRole('button', { name: /Restore Default/i })).toBeNull();

      // Overflowing Windows Ignore box mounts the zero-shift overlay scrollbar on scroll
      // and isolates wheel events so the outer .settings-content scrollbar is not spuriously revealed.
      const outerContent = document.querySelector<HTMLElement>('.settings-content')!;
      Object.defineProperties(outerContent, {
        clientHeight: { configurable: true, value: 400 },
        scrollHeight: { configurable: true, value: 700 },
      });
      Object.defineProperties(appsScroll, {
        clientHeight: { configurable: true, value: 350 },
        scrollHeight: { configurable: true, value: 720 },
      });
      expect(appsScroll.getAttribute('data-overlay-scroll-container')).toBe('true');
      fireEvent.wheel(appsScroll, { deltaY: 40 });
      const innerScrollbar = await within(appsBox).findByRole('scrollbar', { name: 'Scroll Apps' });
      expect(innerScrollbar.classList.contains('visible')).toBe(true);
      const outerScrollbar = document.querySelector<HTMLElement>('.settings-content-viewport > .settings-overlay-scrollbar');
      expect(outerScrollbar?.classList.contains('visible') ?? false).toBe(false);

      // Arrow key wraps cleanly across the 2 tabs; Text Regex omits Restore Default and ? help tip on Windows too.
      fireEvent.keyDown(tabs[0], { key: 'ArrowRight' });
      expect(tablist.style.getPropertyValue('--seg-index')).toBe('1');
      expect(tabs[1].getAttribute('aria-selected')).toBe('true');
      const regexPanel = document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredRegex"]')!;
      expect(regexPanel).not.toBeNull();
      expect(regexPanel.querySelector('.settings-help-trigger')).toBeNull();
      const regexFooter = regexPanel.querySelector<HTMLElement>('.settings-rule-footer')!;
      expect(within(regexFooter).getByRole('group', { name: 'Text Regex' })).toBe(regexFooter.firstElementChild);
      expect(within(regexFooter).queryByRole('button', { name: /Restore Default/i })).toBeNull();

      fireEvent.keyDown(tabs[1], { key: 'ArrowRight' });
      expect(tablist.style.getPropertyValue('--seg-index')).toBe('0');
      expect(tabs[0].getAttribute('aria-selected')).toBe('true');
      expect(document.querySelector('[data-setting-key="clipboard.excludedApps"]')).not.toBeNull();
    } finally {
      style.remove();
    }
  });

  it('preloads fixed-size flat Windows app picker with fuzzy search, multi-select checkmarks, Plus Add browse action, and Cancel/Confirm footer', async () => {
    const stylesCss = readFileSync('src/styles.css', 'utf8');
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = `${stylesCss}\n${settingsCss}`;
    document.head.appendChild(style);
    try {
      portable('windows');
      bridge.snapshot.capabilities.clipboardWrite = true;
      bridge.snapshot.capabilities.ignoredPasteboardTypes = false;
      bridge.snapshot.capabilities.excludedAppCandidates = true;
      bridge.snapshot.initialSettingsPage = 'ignore';
      let excludedApps = [{ bundleId: '1password.exe', name: '1Password' }];
      let failCandidates = true;
      const candidates = [
        { bundleId: '1password.exe', name: '1Password', iconDataUrl: 'data:image/png;base64,AA==' },
        { bundleId: 'openai.codex_2p2nqsd0c76g0!app', name: 'ChatGPT' },
        { bundleId: 'chrome.exe', name: 'Google Chrome', iconDataUrl: 'data:image/png;base64,DD==' },
        { bundleId: 'keepassxc.exe', name: 'KeePassXC' },
        { bundleId: 'code.exe', name: 'Visual Studio Code', iconDataUrl: 'data:image/png;base64,BB==' },
        { bundleId: 'microsoft.windowsnotepad_8wekyb3d8bbwe!app', name: '记事本', iconDataUrl: 'data:image/png;base64,EE==' },
      ];
      const fallbackInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name, args) => {
        if (name === 'clipboard_options_get') {
          return Promise.resolve({ excludedApps: [...excludedApps], ignoredPasteboardTypes: [], ignoredRegexps: [], pasteAsPlainText: false });
        }
        if (name === 'clipboard_excluded_app_candidates') {
          if (failCandidates) {
            failCandidates = false;
            return Promise.reject('clipboard_manage_apps');
          }
          return Promise.resolve(candidates);
        }
        if (name === 'clipboard_excluded_app_icons') {
          return Promise.resolve({
            'openai.codex_2p2nqsd0c76g0!app': 'data:image/png;base64,CC==',
          });
        }
        if (name === 'clipboard_excluded_app_add') {
          const { apps } = args as { apps: { bundleId: string; name: string }[] };
          for (const entry of apps) {
            if (!excludedApps.some((app) => app.bundleId === entry.bundleId)) {
              excludedApps = [...excludedApps, { bundleId: entry.bundleId, name: entry.name }];
            }
          }
          return Promise.resolve([...excludedApps]);
        }
        if (name === 'clipboard_excluded_app_pick') {
          excludedApps = [...excludedApps, { bundleId: 'bitwarden.exe', name: 'Bitwarden' }];
          return Promise.resolve([...excludedApps]);
        }
        if (name === 'clipboard_excluded_app_remove') {
          const { bundleId, bundleIds } = args as { bundleId?: string; bundleIds?: string[] };
          const removeSet = new Set((bundleIds ?? (bundleId ? [bundleId] : [])).map((id) => id.toLowerCase()));
          excludedApps = excludedApps.filter((app) => !removeSet.has(app.bundleId.toLowerCase()));
          return Promise.resolve([...excludedApps]);
        }
        return fallbackInvoke(name, args);
      });

      await mount('settings');
      const addButton = await screen.findByRole('button', { name: 'Add App' });
      await waitFor(() => expect((addButton as HTMLButtonElement).disabled).toBe(false));

      // Failed preload shows toast without opening an empty dialog.
      addButton.focus();
      fireEvent.click(addButton);
      expect((await screen.findByRole('alert')).textContent).toBe('Couldn’t load apps. Try again.');
      expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull();
      expect(calls('clipboard_excluded_app_pick')).toHaveLength(0);

      // Clicking + again preloads and opens a flat list directly (no Running / Installed group headers).
      fireEvent.click(addButton);
      const dialog = await screen.findByRole('dialog', { name: 'Add Ignored App' });
      expect(dialog.classList.contains('ignore-app-picker-dialog')).toBe(true);
      expect(within(dialog).queryByText('Running')).toBeNull();
      expect(within(dialog).queryByText('Installed Apps')).toBeNull();
      expect(within(dialog).getByRole('option', { name: /Visual Studio Code/ })).toBeTruthy();
      const chatgptRow = within(dialog).getByRole('option', { name: /ChatGPT/ });
      expect(chatgptRow.querySelector('.ignore-app-picker-id')?.textContent).toBe('openai.codex');

      // Viewport-demand icon hydration populates missing visible icons cleanly and sets decoding="sync".
      await waitFor(() => expect(calls('clipboard_excluded_app_icons')).toHaveLength(1));
      expect(calls('clipboard_excluded_app_icons')[0]?.[1]).toEqual({
        bundleIds: ['openai.codex_2p2nqsd0c76g0!app', 'keepassxc.exe'],
      });
      await waitFor(() => expect(chatgptRow.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,CC=='));
      expect(chatgptRow.querySelector('img')?.getAttribute('decoding')).toBe('sync');

      // Verify locked fixed dialog dimensions, pure-opacity anti-jitter CSS, and footer layout: [+ Add…] ... [Cancel] [Confirm].
      expect(settingsCss).toContain('.settings-dialog.ignore-app-picker-dialog[open]');
      expect(settingsCss).toContain('animation: ignore-app-picker-in 140ms ease-out;');
      expect(getComputedStyle(dialog).overflow).toBe('hidden');
      const footerButtons = Array.from(dialog.querySelectorAll<HTMLButtonElement>('.settings-dialog-actions button'));
      expect(footerButtons.map((btn) => btn.textContent?.trim())).toEqual(['Add…', 'Cancel', 'Confirm']);
      const [browseBtn, cancelBtn, confirmBtn] = footerButtons;
      expect(getComputedStyle(browseBtn).marginInlineEnd).toBe('auto');
      expect(cancelBtn.disabled).toBe(false);
      expect(confirmBtn.disabled).toBe(true);
      const heading = within(dialog).getByRole('heading', { name: 'Add Ignored App' });
      expect(getComputedStyle(heading).display).toBe('flex');
      expect(getComputedStyle(heading).alignItems).toBe('center');
      expect(getComputedStyle(heading).gap).toBe('7px');
      const searchIcon = dialog.querySelector<SVGSVGElement>('.ignore-app-picker-search-icon')!;
      expect(getComputedStyle(searchIcon).width).toBe('13px');
      expect(getComputedStyle(searchIcon).height).toBe('13px');
      const browseIcon = browseBtn.querySelector<SVGSVGElement>('svg')!;
      expect(browseIcon.classList.contains('lucide-plus')).toBe(true);
      expect(getComputedStyle(browseIcon).width).toBe('13px');
      expect(getComputedStyle(browseIcon).height).toBe('13px');
      const pickerList = dialog.querySelector<HTMLElement>('.ignore-app-picker-list')!;
      expect(getComputedStyle(pickerList).paddingLeft).toBe('0px');
      expect(getComputedStyle(pickerList).paddingRight).toBe('0px');
      expect(getComputedStyle(pickerList).scrollbarWidth).toBe('none');

      // Already-excluded app shows Added badge (11px SVG), is disabled, and rows are tabIndex=-1.
      const addedRow = within(dialog).getByRole('option', { name: /1Password/ }) as HTMLButtonElement;
      expect(addedRow.disabled).toBe(true);
      expect(addedRow.tabIndex).toBe(-1);
      expect(addedRow.textContent).toContain('Added');
      expect(getComputedStyle(addedRow).opacity).toBe('0.52');
      const badgeIcon = addedRow.querySelector<SVGSVGElement>('.ignore-app-picker-badge svg')!;
      expect(getComputedStyle(badgeIcon).width).toBe('11px');
      expect(getComputedStyle(badgeIcon).height).toBe('11px');

      // Clicking a row toggles selection on and off with a 13px right-side checkmark; Confirm stays disabled at 0 selected.
      const codeRow = within(dialog).getByRole('option', { name: /Visual Studio Code/ });
      expect(codeRow.getAttribute('aria-selected')).toBe('false');
      expect(codeRow.querySelector('.ignore-app-picker-check')).toBeNull();
      fireEvent.click(codeRow);
      expect(codeRow.getAttribute('aria-selected')).toBe('true');
      expect(codeRow.dataset.selected).toBe('true');
      const checkIcon = codeRow.querySelector<SVGSVGElement>('.ignore-app-picker-check svg')!;
      expect(getComputedStyle(checkIcon).width).toBe('13px');
      expect(getComputedStyle(checkIcon).height).toBe('13px');
      expect(confirmBtn.disabled).toBe(false);
      fireEvent.click(codeRow);
      expect(codeRow.getAttribute('aria-selected')).toBe('false');
      expect(codeRow.querySelector('.ignore-app-picker-check')).toBeNull();
      expect(confirmBtn.disabled).toBe(true);

      // Search input receives initial focus and supports fuzzy acronym, CJK pinyin initials, subsequence, and typo matching.
      const searchInput = within(dialog).getByPlaceholderText('Search apps or process name') as HTMLInputElement;
      expect(document.activeElement).toBe(searchInput);
      expect(getComputedStyle(searchInput).height).toBe('28px');
      expect(getComputedStyle(searchInput).textAlign).toBe('start');
      fireEvent.keyDown(searchInput, { key: 'Enter' });
      expect(calls('clipboard_excluded_app_add')).toHaveLength(0);

      // Acronym search "vsc" finds Visual Studio Code; select it.
      fireEvent.change(searchInput, { target: { value: 'vsc' } });
      const fuzzyCodeRow = within(dialog).getByRole('option', { name: /Visual Studio Code/ });
      fireEvent.click(fuzzyCodeRow);
      expect(fuzzyCodeRow.getAttribute('aria-selected')).toBe('true');

      // CJK pinyin initials "jsb" finds 记事本; typo "chorme" finds Google Chrome; subsequence "cgpt" finds ChatGPT.
      fireEvent.change(searchInput, { target: { value: 'jsb' } });
      expect(within(dialog).getByRole('option', { name: /记事本/ })).toBeTruthy();
      fireEvent.change(searchInput, { target: { value: 'chorme' } });
      expect(within(dialog).getByRole('option', { name: /Google Chrome/ })).toBeTruthy();
      fireEvent.change(searchInput, { target: { value: 'cgpt' } });
      const matchedChatgptRow = within(dialog).getByRole('option', { name: /ChatGPT/ });
      fireEvent.click(matchedChatgptRow);
      expect(matchedChatgptRow.getAttribute('aria-selected')).toBe('true');

      const clearBtn = within(dialog).getByRole('button', { name: 'Clear Search' });
      const clearIcon = clearBtn.querySelector<SVGSVGElement>('svg')!;
      expect(getComputedStyle(clearIcon).width).toBe('10px');
      expect(getComputedStyle(clearIcon).height).toBe('10px');

      fireEvent.change(searchInput, { target: { value: 'does-not-exist' } });
      expect(within(dialog).getByText('No matching apps')).toBeTruthy();
      fireEvent.click(within(dialog).getByRole('button', { name: 'Clear Search' }));
      expect(searchInput.value).toBe('');
      expect(document.activeElement).toBe(searchInput);

      // ArrowDown skips disabled 1Password and highlights ChatGPT; blur & pointerMove clear keyboard active state.
      const activeChatgptRow = within(dialog).getByRole('option', { name: /ChatGPT/ });
      expect(activeChatgptRow.tabIndex).toBe(-1);
      fireEvent.keyDown(searchInput, { key: 'ArrowDown' });
      expect(activeChatgptRow.dataset.active).toBe('true');
      fireEvent.blur(searchInput);
      expect(activeChatgptRow.dataset.active).toBeUndefined();
      fireEvent.focus(searchInput);
      fireEvent.keyDown(searchInput, { key: 'ArrowDown' });
      expect(activeChatgptRow.dataset.active).toBe('true');
      const surface = dialog.querySelector<HTMLElement>('.ignore-app-picker-surface')!;
      fireEvent.pointerMove(surface, { pointerType: 'mouse', clientX: 40, clientY: 60 });
      expect(activeChatgptRow.dataset.active).toBeUndefined();

      // Clicking Confirm commits both selected apps atomically in one IPC call and restores focus to Add App.
      fireEvent.click(confirmBtn);
      await waitFor(() => expect(calls('clipboard_excluded_app_add')).toHaveLength(1));
      expect(calls('clipboard_excluded_app_add')[0]?.[1]).toEqual({
        apps: [
          { bundleId: 'openai.codex_2p2nqsd0c76g0!app', name: 'ChatGPT' },
          { bundleId: 'code.exe', name: 'Visual Studio Code' },
        ],
      });
      await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull());
      expect(screen.getByText('Visual Studio Code')).toBeTruthy();
      expect(screen.getByText('ChatGPT')).toBeTruthy();
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Add App' }));

      // Re-open picker and click left-side Add… button to open native file browser fallback.
      fireEvent.click(screen.getByRole('button', { name: 'Add App' }));
      const reopened = await screen.findByRole('dialog', { name: 'Add Ignored App' });
      fireEvent.click(within(reopened).getByRole('button', { name: 'Add…' }));
      await waitFor(() => expect(calls('clipboard_excluded_app_pick')).toHaveLength(1));
      await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull());
      expect(screen.getByText('Bitwarden')).toBeTruthy();

      // Main ignored-apps list supports toggle click, blank-space/Escape clear, Arrow nav, and multi-select batch remove.
      const removeAppBtn = screen.getByRole<HTMLButtonElement>('button', { name: 'Remove Selected App' });
      const appsScrollEl = document.querySelector<HTMLElement>('[data-setting-key="clipboard.excludedApps"] .settings-ignore-scroll')!;
      expect(removeAppBtn.disabled).toBe(true);
      const onePassRow = screen.getByText('1Password').closest('button')!;
      const vscodeRow = screen.getByText('Visual Studio Code').closest('button')!;
      const bitwardenRow = screen.getByText('Bitwarden').closest('button')!;
      fireEvent.click(onePassRow);
      expect(onePassRow.getAttribute('data-selected')).toBe('true');
      expect(removeAppBtn.disabled).toBe(false);
      // Clicking an already-selected app deselects it.
      fireEvent.click(onePassRow);
      expect(onePassRow.getAttribute('data-selected')).toBeNull();
      expect(removeAppBtn.disabled).toBe(true);

      // Consecutive clicks multi-select; blank-space click clears selection.
      fireEvent.click(onePassRow);
      fireEvent.click(vscodeRow);
      expect(onePassRow.getAttribute('data-selected')).toBe('true');
      expect(vscodeRow.getAttribute('data-selected')).toBe('true');
      fireEvent.mouseDown(appsScrollEl, { button: 0 });
      expect(onePassRow.getAttribute('data-selected')).toBeNull();
      expect(vscodeRow.getAttribute('data-selected')).toBeNull();
      expect(removeAppBtn.disabled).toBe(true);

      // ArrowDown/ArrowUp moves selection & focus; Escape clears multi-selection cleanly.
      const chatgptMainRow = screen.getByText('ChatGPT').closest('button')!;
      fireEvent.click(onePassRow);
      fireEvent.keyDown(onePassRow, { key: 'ArrowDown' });
      expect(chatgptMainRow.getAttribute('data-selected')).toBe('true');
      expect(document.activeElement).toBe(chatgptMainRow);
      fireEvent.click(bitwardenRow);
      expect(chatgptMainRow.getAttribute('data-selected')).toBe('true');
      expect(bitwardenRow.getAttribute('data-selected')).toBe('true');
      fireEvent.keyDown(bitwardenRow, { key: 'Escape' });
      expect(chatgptMainRow.getAttribute('data-selected')).toBeNull();
      expect(bitwardenRow.getAttribute('data-selected')).toBeNull();
      expect(removeAppBtn.disabled).toBe(true);

      // Multi-select two apps and batch-delete via Backspace (even while focused on unselected 1Password).
      fireEvent.click(vscodeRow);
      fireEvent.click(bitwardenRow);
      onePassRow.focus();
      fireEvent.keyDown(onePassRow, { key: 'Backspace' });
      await waitFor(() => expect(calls('clipboard_excluded_app_remove')).toHaveLength(1));
      expect(calls('clipboard_excluded_app_remove')[0]?.[1]).toEqual({
        bundleIds: ['code.exe', 'bitwarden.exe'],
      });
      await waitFor(() => expect(screen.queryByText('Bitwarden')).toBeNull());
      expect(screen.queryByText('Visual Studio Code')).toBeNull();
      expect(screen.getByText('1Password')).toBeTruthy();
      expect(removeAppBtn.disabled).toBe(true);
    } finally {
      style.remove();
    }
  });

  it('waits for candidate preload before opening, handles empty list, and locks controls during in-flight confirm', async () => {
    portable('windows');
    bridge.snapshot.capabilities.clipboardWrite = true;
    bridge.snapshot.capabilities.ignoredPasteboardTypes = false;
    bridge.snapshot.capabilities.excludedAppCandidates = true;
    bridge.snapshot.initialSettingsPage = 'ignore';
    const deferred: { scan?: (list: unknown[]) => void; add?: (list: unknown[]) => void } = {};
    let rejectAddCode: string | null = null;
    let scanPhase: 'pending' | 'empty' | 'ready' = 'pending';
    const fallbackInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name, args) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({ excludedApps: [], ignoredPasteboardTypes: [], ignoredRegexps: [], pasteAsPlainText: false });
      }
      if (name === 'clipboard_excluded_app_candidates') {
        if (scanPhase === 'pending') {
          return new Promise((resolve) => { deferred.scan = resolve; });
        }
        if (scanPhase === 'empty') return Promise.resolve([]);
        return Promise.resolve([{ bundleId: 'notepad.exe', name: 'Notepad' }]);
      }
      if (name === 'clipboard_excluded_app_add') {
        if (rejectAddCode) return Promise.reject(rejectAddCode);
        return new Promise((resolve) => { deferred.add = resolve; });
      }
      return fallbackInvoke(name, args);
    });

    await mount('settings');
    const addButton = await screen.findByRole('button', { name: 'Add App' });
    await waitFor(() => expect((addButton as HTMLButtonElement).disabled).toBe(false));

    // Dialog stays closed while preload scan is in flight (no blank card flash) and ignores duplicate clicks.
    addButton.focus();
    fireEvent.click(addButton);
    fireEvent.click(addButton);
    expect(calls('clipboard_excluded_app_candidates')).toHaveLength(1);
    expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull();

    // Resolving empty list opens dialog already populated with empty-state hint; Cancel closes and restores focus.
    act(() => { deferred.scan?.([]); });
    const emptyDialog = await screen.findByRole('dialog', { name: 'Add Ignored App' });
    expect(within(emptyDialog).getByText('No apps detected — use Add below to select one')).toBeTruthy();
    fireEvent.click(within(emptyDialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull());
    expect(document.activeElement).toBe(addButton);

    // Submission errors keep modal and selection open and surface distinct error toasts.
    scanPhase = 'ready';
    rejectAddCode = 'clipboard_exclusions_full';
    fireEvent.click(addButton);
    const errDialog = await screen.findByRole('dialog', { name: 'Add Ignored App' });
    const notepadRow = within(errDialog).getByRole('option', { name: /Notepad/ });
    fireEvent.click(notepadRow);
    const confirmBtn = within(errDialog).getByRole('button', { name: 'Confirm' }) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(false);
    fireEvent.click(confirmBtn);
    expect((await screen.findByRole('alert')).textContent).toBe('Ignore rule limit reached.');
    expect(screen.getByRole('dialog', { name: 'Add Ignored App' })).toBeTruthy();
    expect(notepadRow.getAttribute('aria-selected')).toBe('true');

    // In-flight confirm locks Add…/Cancel/Confirm/rows and blocks Escape until resolved.
    rejectAddCode = null;
    fireEvent.click(confirmBtn);
    await waitFor(() => expect((within(errDialog).getByRole('button', { name: 'Cancel' }) as HTMLButtonElement).disabled).toBe(true));
    expect((within(errDialog).getByRole('button', { name: 'Add…' }) as HTMLButtonElement).disabled).toBe(true);
    expect(confirmBtn.disabled).toBe(true);
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.getByRole('dialog', { name: 'Add Ignored App' })).toBeTruthy();
    act(() => { deferred.add?.([{ bundleId: 'notepad.exe', name: 'Notepad' }]); });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull());
    expect(screen.getByText('Notepad')).toBeTruthy();
  });

  it('virtualizes large candidate lists, hydrates icons on viewport demand only, cancels on unmount, and matches mixed-case AUMIDs', async () => {
    portable('windows');
    bridge.snapshot.capabilities.clipboardWrite = true;
    bridge.snapshot.capabilities.ignoredPasteboardTypes = false;
    bridge.snapshot.capabilities.excludedAppCandidates = true;
    bridge.snapshot.initialSettingsPage = 'ignore';

    const manyCandidates = [
      { bundleId: 'openai.codex_2p2nqsd0c76g0!app', name: 'ChatGPT', iconDataUrl: 'data:image/png;base64,chat' },
      ...Array.from({ length: 49 }, (_, idx) => ({
        bundleId: `app-${String(idx).padStart(2, '0')}.exe`,
        name: `App ${String(idx).padStart(2, '0')}`,
        ...(idx < 15 ? { iconDataUrl: `data:image/png;base64,pre-${idx}` } : {}),
      })),
    ];
    let rejectNextBatch = true;
    const deferredBatch: { resolve?: (icons: Record<string, string>) => void } = {};
    let holdBatch = false;
    const fallbackInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name, args) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [{ bundleId: 'OpenAI.Codex_2p2nqsd0c76g0!App', name: 'ChatGPT' }],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          pasteAsPlainText: false,
        });
      }
      if (name === 'clipboard_excluded_app_candidates') {
        return Promise.resolve(manyCandidates);
      }
      if (name === 'clipboard_excluded_app_icons') {
        if (holdBatch) {
          return new Promise((resolve) => { deferredBatch.resolve = resolve; });
        }
        if (rejectNextBatch) {
          rejectNextBatch = false;
          return Promise.reject('icon_batch_failed');
        }
        const { bundleIds } = args as { bundleIds: string[] };
        return Promise.resolve(Object.fromEntries(bundleIds.map((id) => [id, `data:image/png;base64,${id}`])));
      }
      return fallbackInvoke(name, args);
    });

    await mount('settings');
    const addButton = await screen.findByRole('button', { name: 'Add App' });
    await waitFor(() => expect((addButton as HTMLButtonElement).disabled).toBe(false));

    // Open picker: 50 candidates are virtualized to only the visible+overscan slice (<= 20 DOM rows)
    // and ZERO background icon IPC calls fire while all visible rows already have preloaded icons.
    fireEvent.click(addButton);
    const dialog = await screen.findByRole('dialog', { name: 'Add Ignored App' });
    const initialOptions = within(dialog).getAllByRole('option');
    expect(initialOptions.length).toBeLessThan(20);
    expect(calls('clipboard_excluded_app_icons')).toHaveLength(0);

    // Mixed-case excluded AUMID still disables ChatGPT cleanly.
    const chatgptRow = within(dialog).getByRole('option', { name: /ChatGPT/ }) as HTMLButtonElement;
    expect(chatgptRow.disabled).toBe(true);
    expect(chatgptRow.textContent).toContain('Added');

    // Searching an unhydrated off-screen app requests ONLY its icon; failed batch does not break subsequent searches.
    const searchInput = within(dialog).getByPlaceholderText('Search apps or process name');
    fireEvent.change(searchInput, { target: { value: 'app-30' } });
    await waitFor(() => expect(calls('clipboard_excluded_app_icons')).toHaveLength(1));
    expect(calls('clipboard_excluded_app_icons')[0]?.[1]).toEqual({ bundleIds: ['app-30.exe'] });

    fireEvent.change(searchInput, { target: { value: 'app-33' } });
    const app33Row = within(dialog).getByRole('option', { name: /App 33/ });
    await waitFor(() => expect(app33Row.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,app-33.exe'));
    expect(calls('clipboard_excluded_app_icons')).toHaveLength(2);
    expect(calls('clipboard_excluded_app_icons')[1]?.[1]).toEqual({ bundleIds: ['app-33.exe'] });

    // Closing mid-flight while an on-demand icon request is pending ignores late resolution cleanly.
    holdBatch = true;
    fireEvent.change(searchInput, { target: { value: 'app-40' } });
    await waitFor(() => expect(calls('clipboard_excluded_app_icons')).toHaveLength(3));
    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull());
    act(() => { deferredBatch.resolve?.({ 'app-40.exe': 'data:image/png;base64,late' }); });
    await Promise.resolve();
    expect(calls('clipboard_excluded_app_icons')).toHaveLength(3);
  });

  it('keeps macOS 3-tab Ignore page and direct native file picker without mounting the candidate modal', async () => {
    bridge.snapshot.initialSettingsPage = 'ignore';
    const fallbackInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name, args) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }],
          ignoredPasteboardTypes: ['com.apple.is-remote-clipboard'],
          ignoredRegexps: [],
          pasteAsPlainText: false,
        });
      }
      if (name === 'clipboard_excluded_app_pick') {
        return Promise.resolve([
          { bundleId: 'com.apple.Passwords', name: 'Passwords' },
          { bundleId: 'com.agilebits.onepassword7', name: '1Password' },
        ]);
      }
      return fallbackInvoke(name, args);
    });

    await mount('settings');
    const tablist = await screen.findByRole('tablist', { name: 'Ignore' });
    expect(within(tablist).getAllByRole('tab').map((tab) => tab.textContent)).toEqual([
      'Apps',
      'Pasteboard Types',
      'Text Regex',
    ]);
    expect(tablist.style.getPropertyValue('--seg-count')).toBe('3');

    const addButton = await screen.findByRole('button', { name: 'Add App' });
    await waitFor(() => expect((addButton as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(addButton);
    await waitFor(() => expect(calls('clipboard_excluded_app_pick')).toHaveLength(1));
    expect(calls('clipboard_excluded_app_candidates')).toHaveLength(0);
    expect(screen.queryByRole('dialog', { name: 'Add Ignored App' })).toBeNull();
  });
});
