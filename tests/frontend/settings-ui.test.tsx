// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount } from './harness';

// Cross-platform: normalize CRLF checkouts on Windows so multi-line CSS string assertions match reliably.
const STYLES_CSS = readFileSync('src/styles.css', 'utf8').replaceAll('\r\n', '\n');
const SETTINGS_CSS = readFileSync('src/settings/settings.css', 'utf8').replaceAll('\r\n', '\n');

describe('Settings', () => {
  it('renders the 7-tab top icon bar, macOS draggable titlebar, keyboard tab cycling, and section structure across all pages', async () => {
    await mount('settings');
    expect(document.querySelector('.settings-sidebar')).toBeNull();
    expect(document.querySelector('.settings-brand')).toBeNull();
    expect(screen.queryByRole('combobox', { name: /Search settings/i })).toBeNull();
    expect(document.querySelector('.settings-titlebar[data-tauri-drag-region]')).not.toBeNull();
    expect(document.querySelector('.settings-titlebar-label')).toBeNull();
    expect(screen.queryByRole('region', { name: 'Proxy' })).toBeNull();

    const nav = screen.getByRole('navigation', { name: 'Settings' });
    const tabButtons = within(nav).getAllByRole('button');
    expect(tabButtons.map((btn) => btn.textContent?.trim())).toEqual([
      'General',
      'Appearance',
      'Clipboard',
      'Ignore',
      'Translation',
      'Storage',
      'About',
    ]);
    expect(tabButtons[0].getAttribute('aria-current')).toBe('page');

    expect(screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)).toEqual([
      'Startup & Language',
      'Shortcuts',
      'System Permissions',
    ]);

    // ArrowRight / ArrowLeft cycles tabs cleanly.
    tabButtons[0].focus();
    fireEvent.keyDown(tabButtons[0], { key: 'ArrowRight' });
    expect(document.activeElement).toBe(tabButtons[1]);
    expect(tabButtons[1].getAttribute('aria-current')).toBe('page');
    expect(screen.getByRole('heading', { level: 1, name: 'Appearance' })).toBeTruthy();

    fireEvent.keyDown(tabButtons[1], { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(tabButtons[0]);
    expect(tabButtons[0].getAttribute('aria-current')).toBe('page');

    for (const page of ['General', 'Appearance', 'Clipboard', 'Ignore', 'Translation', 'Storage', 'About']) {
      fireEvent.click(within(nav).getByRole('button', { name: page }));
      const region = document.querySelector<HTMLElement>('.settings-content')!;
      const title = within(region).getByRole('heading', { level: 1 });
      expect(title.textContent).toBe(page);
      expect(title.classList.contains('sr-only')).toBe(true);
      if (page === 'About') {
        expect(region.querySelector('.settings-about-canvas')).not.toBeNull();
        expect(region.querySelector('.settings-about-logo')?.tagName.toLowerCase()).toBe('svg');
      } else {
        expect(region.querySelector('.settings-group')).not.toBeNull();
      }
    }

    // Storage tab groups Disk Usage (first) and Retention Rules (without Backup & Data Folder).
    fireEvent.click(within(nav).getByRole('button', { name: 'Storage' }));
    const storageHeadings = Array.from(document.querySelectorAll<HTMLElement>('.settings-content section[aria-labelledby]')).map((sec) => sec.getAttribute('aria-labelledby'));
    expect(storageHeadings).toEqual([
      'clipboard-storage-usage-heading',
      'clipboard-storage-heading',
    ]);
    expect(screen.getByRole('region', { name: 'Disk Usage' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Retention Rules' })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Backup & Data Folder' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Logs' })).toBeNull();

    // About tab renders clean mermaid wordmark logo (no version badge/tagline) and 3-row info card.
    fireEvent.click(within(nav).getByRole('button', { name: 'About' }));
    expect(document.querySelector('.settings-about-hero')).not.toBeNull();
    const aboutLogo = document.querySelector<SVGElement>('.settings-about-logo');
    expect(aboutLogo?.tagName.toLowerCase()).toBe('svg');
    expect(aboutLogo!.getAttribute('viewBox')).toBe('0 0 2280 1040');
    expect(document.querySelector('.settings-about-mark')).toBeNull();
    expect(document.querySelector('.settings-about-hero h2.sr-only')?.textContent).toBe('Nami');
    expect(document.querySelector('.settings-about-version')).toBeNull();
    expect(document.querySelector('.settings-about-tagline')).toBeNull();
    expect(screen.getByRole('region', { name: 'About Nami' })).toBeTruthy();
  });

  it('categorizes Accessibility, Screen Recording, and Full Disk Access permissions under General, requests each independently, auto-refreshes until granted, and maps legacy routes', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      bridge.snapshot.accessibility = true;
      bridge.snapshot.screenRecording = false;
      bridge.snapshot.fullDiskAccess = false;
      await mount('settings');

      const permissions = screen.getByRole('region', { name: 'System Permissions' });
      expect(within(permissions).queryByRole('button', { name: 'Refresh permission status' })).toBeNull();
      const rows = permissions.querySelectorAll<HTMLElement>('[data-setting-key]');
      expect(Array.from(rows, (row) => row.dataset.settingKey)).toEqual([
        'system.accessibility',
        'system.screenRecording',
        'system.fullDiskAccess',
      ]);

      expect(within(rows[0]).getByText('Accessibility')).toBeTruthy();
      expect(within(rows[0]).getByRole('button', { name: 'Allow Nami to paste automatically, read selected text, and locate the text cursor' })).toBeTruthy();
      const accessibilityBadge = within(rows[0]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')!;
      expect(accessibilityBadge.dataset.state).toBe('granted');
      expect(within(rows[0]).queryByRole('button', { name: 'Authorize' })).toBeNull();

      expect(within(rows[1]).getByText('Screen Recording')).toBeTruthy();
      expect(within(rows[1]).getByRole('button', { name: 'Allow Nami to capture screen regions for Screenshot Translate' })).toBeTruthy();
      expect(within(rows[1]).queryByText('Not Granted')).toBeNull();

      expect(within(rows[2]).getByText('Full Disk Access')).toBeTruthy();
      expect(within(rows[2]).getByRole('button', { name: 'Allow Nami to access files and folders protected by macOS' })).toBeTruthy();

      // Authorize buttons share the pill geometry with the Granted badge, styled in red with a leading access icon.
      const screenAuthorizeBtn = within(rows[1]).getByRole('button', { name: 'Authorize' });
      const fdaAuthorizeBtn = within(rows[2]).getByRole('button', { name: 'Authorize' });
      expect(screenAuthorizeBtn.className).toContain('settings-perm-pill');
      expect(screenAuthorizeBtn.className).toContain('settings-perm-action');
      expect(screenAuthorizeBtn.querySelector('svg')).toBeTruthy();
      expect(fdaAuthorizeBtn.querySelector('svg')).toBeTruthy();
      expect(screenAuthorizeBtn.getAttribute('aria-describedby')).toBe('settings-perm-label-screenRecording');
      expect(fdaAuthorizeBtn.getAttribute('aria-describedby')).toBe('settings-perm-label-fullDiskAccess');

      const style = document.createElement('style');
      style.textContent = SETTINGS_CSS;
      document.head.appendChild(style);
      try {
        const grantedStyle = window.getComputedStyle(accessibilityBadge);
        const actionStyle = window.getComputedStyle(screenAuthorizeBtn);
        const grantedIconStyle = window.getComputedStyle(accessibilityBadge.querySelector('svg')!);
        const actionIconStyle = window.getComputedStyle(screenAuthorizeBtn.querySelector('svg')!);
        expect(actionStyle.borderRadius).toBe(grantedStyle.borderRadius);
        expect(actionStyle.height).toBe(grantedStyle.height);
        expect(actionStyle.color).toBe('rgb(220, 38, 38)');
        expect(Number.parseFloat(actionIconStyle.width)).toBeGreaterThan(Number.parseFloat(grantedIconStyle.width));
        expect(actionIconStyle.width).toBe('17px');
        expect(actionIconStyle.height).toBe('17px');
        expect(SETTINGS_CSS).toContain('.settings-perm-action {\n  background: var(--s-red-bg);\n  color: var(--s-red);');
        // Keyboard focus on red Authorize pills must stay in the red palette instead of falling back to neutral grey.
        expect(SETTINGS_CSS).not.toMatch(/:is\([^)]*\.settings-perm-action[^)]*\)[^{]*:focus-visible/);
        expect(SETTINGS_CSS).toContain('.settings-shell .settings-perm-action:not(:disabled):not([aria-disabled=true]):focus-visible {\n  background: var(--s-red-bg-hover);');
      } finally {
        style.remove();
      }

      fireEvent.click(screenAuthorizeBtn);
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'screenRecording' }));
      fireEvent.click(fdaAuthorizeBtn);
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'fullDiskAccess' }));

      // Polls silently every 2s while an ungranted permission exists, then stops polling once all are granted.
      bridge.snapshot.screenRecording = true;
      bridge.snapshot.fullDiskAccess = true;
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      await waitFor(() => {
        expect(within(rows[1]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
        expect(within(rows[1]).queryByRole('button', { name: 'Authorize' })).toBeNull();
        expect(within(rows[2]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
        expect(within(rows[2]).queryByRole('button', { name: 'Authorize' })).toBeNull();
      });

      const snapshotsAfterAllGranted = calls('app_snapshot').length;
      await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
      expect(calls('app_snapshot')).toHaveLength(snapshotsAfterAllGranted);

      // Window focus still triggers an immediate silent refresh.
      fireEvent(window, new FocusEvent('focus'));
      await waitFor(() => expect(calls('app_snapshot')).toHaveLength(snapshotsAfterAllGranted + 1));

      // Backend TCC push updates permission badges immediately even while Settings is unfocused.
      fireEvent(window, new FocusEvent('blur'));
      await emit('permissions_changed', {
        accessibility: false,
        screenRecording: false,
        fullDiskAccess: false,
      });
      await waitFor(() => {
        expect(within(rows[0]).getByRole('button', { name: 'Authorize' })).toBeTruthy();
        expect(within(rows[1]).getByRole('button', { name: 'Authorize' })).toBeTruthy();
        expect(within(rows[2]).getByRole('button', { name: 'Authorize' })).toBeTruthy();
      });
      await emit('permissions_changed', {
        accessibility: true,
        screenRecording: true,
        fullDiskAccess: true,
      });
      await waitFor(() => {
        expect(within(rows[0]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
        expect(within(rows[1]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
        expect(within(rows[2]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
      });

      // An in-flight silent permission poll must neither overwrite a newer permissions_changed push
      // nor clobber concurrent non-permission settings such as launchAtLogin.
      let resolveStaleSnapshot: ((snap: typeof bridge.snapshot) => void) | null = null;
      const baseImpl = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((cmd: string, args?: unknown) => {
        if (cmd === 'app_snapshot' && !resolveStaleSnapshot) {
          return new Promise((resolve) => { resolveStaleSnapshot = resolve; });
        }
        return baseImpl(cmd, args);
      });
      fireEvent(window, new FocusEvent('focus'));
      await waitFor(() => expect(resolveStaleSnapshot).not.toBeNull());
      await emit('permissions_changed', {
        accessibility: false,
        screenRecording: true,
        fullDiskAccess: true,
      });
      await emit('launch_at_login_changed', true);
      await waitFor(() => expect(within(rows[0]).getByRole('button', { name: 'Authorize' })).toBeTruthy());
      const launchCheckbox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
      expect(launchCheckbox.checked).toBe(true);
      const staleSnap = structuredClone(bridge.snapshot);
      staleSnap.accessibility = true;
      staleSnap.launchAtLogin = false;
      await act(async () => {
        resolveStaleSnapshot!(staleSnap);
        await Promise.resolve();
      });
      bridge.invoke.mockImplementation(baseImpl);
      expect(within(rows[0]).getByRole('button', { name: 'Authorize' })).toBeTruthy();
      expect(launchCheckbox.checked).toBe(true);

      // Out-of-order app_snapshot: an older poll resolving after a newer permission_request snapshot
      // must not revert the newer permissions.
      let resolveSlowPoll: ((snap: typeof bridge.snapshot) => void) | null = null;
      let pollCount = 0;
      bridge.invoke.mockImplementation((cmd: string, args?: unknown) => {
        if (cmd === 'app_snapshot' && pollCount === 0) {
          pollCount += 1;
          return new Promise((resolve) => { resolveSlowPoll = resolve; });
        }
        if (cmd === 'permission_request') {
          bridge.snapshot.accessibility = true;
          return Promise.resolve(undefined);
        }
        return baseImpl(cmd, args);
      });
      fireEvent(window, new FocusEvent('focus'));
      await waitFor(() => expect(resolveSlowPoll).not.toBeNull());
      fireEvent.click(within(rows[0]).getByRole('button', { name: 'Authorize' }));
      await waitFor(() => expect(within(rows[0]).getByText('Granted')).toBeTruthy());
      const lateOldPoll = structuredClone(bridge.snapshot);
      lateOldPoll.accessibility = false;
      await act(async () => {
        resolveSlowPoll!(lateOldPoll);
        await Promise.resolve();
      });
      bridge.invoke.mockImplementation(baseImpl);
      expect(within(rows[0]).getByText('Granted')).toBeTruthy();

      // Legacy routes map seamlessly to the new 7-tab structure.
      await emit('settings_page_requested', 'privacy');
      expect(await screen.findByRole('heading', { level: 1, name: 'Ignore' })).toBeTruthy();
      expect(await screen.findByRole('tablist', { name: 'Ignore' })).toBeTruthy();

      await emit('settings_page_requested', 'ignore');
      expect(await screen.findByRole('heading', { level: 1, name: 'Ignore' })).toBeTruthy();

      await emit('settings_page_requested', 'capture');
      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();

      await emit('settings_page_requested', 'interaction');
      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();

      await emit('settings_page_requested', 'storage');
      expect(await screen.findByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();

      await emit('settings_page_requested', 'smartViews');
      expect(await screen.findByRole('heading', { level: 1, name: 'Appearance' })).toBeTruthy();
      expect(screen.getByRole('region', { name: 'Smart Views' })).toBeTruthy();

      await emit('settings_page_requested', 'about');
      expect(await screen.findByRole('heading', { level: 1, name: 'About' })).toBeTruthy();

      await emit('settings_page_requested', 'permissions');
      expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();

      await emit('settings_page_requested', 'shortcuts');
      expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    ['Quick Translate', 'translation_shortcut_set'],
    ['Open Clipboard History', 'clipboard_shortcut_set'],
  ])('explains why Command-W cannot replace the %s shortcut (%s) under General', async (label, command) => {
    await mount('settings');
    const deleteBtn = screen.getByRole('button', { name: `Clear ${label} shortcut` });
    fireEvent.click(deleteBtn);
    const recorder = await screen.findByRole('button', { name: `${label} shortcut` });
    expect(recorder.textContent).toBe('Add Shortcut');
    expect(document.activeElement).toBe(recorder);
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockClear();
    bridge.invoke.mockImplementation((name, args) => name === command
      ? Promise.reject('shortcut_reserved_close_window') : invoke(name, args));

    fireEvent.click(recorder);
    expect(screen.queryByRole('button', { name: 'Choose Keys' })).toBeNull();
    fireEvent.keyDown(recorder, { key: 'w', code: 'KeyW', metaKey: true });

    expect(await screen.findByText('⌘W is reserved for closing windows.')).toBeTruthy();
    expect(calls(command)).toHaveLength(1);
    expect(calls(command)[0][1]).toMatchObject({ binding: { code: 'KeyW', modifiers: ['meta'] } });
    expect(recorder.textContent).toBe('Add Shortcut');
  });

  it('dismisses a settings picker when its anchor scrolls and returns focus without closing on menu scroll', async () => {
    await mount('settings');
    const button = screen.getByRole('button', { name: /^Language:/i });
    fireEvent.click(button);
    const options = screen.getByRole('listbox', { name: 'Language' });
    fireEvent.scroll(options);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    fireEvent.scroll(screen.getByRole('region', { name: 'General' }));
    expect(screen.queryByRole('listbox', { name: 'Language' })).toBeNull();
    expect(button.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(button);
  });

  it('restores persisted locale from snapshot, sends locale_set, and guards on storageError', async () => {
    bridge.snapshot.locale = 'zh-CN';
    const view = await mount('settings');
    const picker = screen.getByRole('button', { name: /^语言:/i });
    expect(picker.textContent).toContain('简体中文');
    fireEvent.click(picker);
    fireEvent.click(screen.getByRole('option', { name: 'English' }));
    expect(calls('locale_set').at(-1)?.[1]).toEqual({ locale: 'en' });
    await emit('locale_changed', 'en');
    expect(screen.getByRole('button', { name: /^Language:/i }).textContent).toContain('English');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    expect(screen.queryByRole('button', { name: /^Language:/i })).toBeNull();
  });

  it('places window position in Clipboard Window & Search as first item, persists via window_position_mode_set, and syncs events', async () => {
    bridge.snapshot.windowPositionMode = 'mouse';
    const view = await mount('settings');
    expect(screen.queryByRole('button', { name: /^Window Position:/i })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const windowSearch = await screen.findByRole('region', { name: 'Window & Search' });
    const rows = Array.from(windowSearch.querySelectorAll<HTMLElement>('.settings-search-row'));
    expect(rows[0]?.dataset.settingKey).toBe('clipboard.windowPosition');

    const picker = within(windowSearch).getByRole('button', { name: /^Window Position:/i });
    expect(picker.textContent).toContain('Follow Mouse');
    fireEvent.click(picker);
    fireEvent.click(screen.getByRole('option', { name: 'Follow Text Cursor' }));
    expect(calls('window_position_mode_set').at(-1)?.[1]).toEqual({ mode: 'cursor' });
    await emit('window_position_mode_changed', 'center');
    expect(within(windowSearch).getByRole('button', { name: /^Window Position:/i }).textContent).toContain('Screen Center');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const unavailableSection = screen.getByRole('region', { name: 'Window & Search' });
    expect(within(unavailableSection).queryByRole('button', { name: /^Window Position:/i })).toBeNull();
  });

  it('persists theme palette, appearance mode, and inline Smart Views sub-card under Appearance, and guards on storageError', async () => {
    bridge.snapshot.appearance = 'dark';
    bridge.snapshot.theme = 'nebula';
    const view = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));

    const initialAppearanceGroup = screen.getByRole('radiogroup', { name: 'Appearance' });
    expect(within(initialAppearanceGroup).getByRole('radio', { name: 'Dark' }).getAttribute('aria-checked')).toBe('true');
    expect(document.documentElement.dataset.appearance).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('nebula');

    const swatches = screen.getByRole('radiogroup', { name: 'Theme' });
    const nebulaSwatch = within(swatches).getByRole('radio', { name: 'Nebula' });
    const lunarSwatch = within(swatches).getByRole('radio', { name: 'Lunar' });
    const swatchRadios = within(swatches).getAllByRole('radio');
    expect(swatchRadios).toHaveLength(4);
    expect(swatchRadios.map((el) => el.getAttribute('aria-label'))).toEqual(['Lunar', 'Nebula', 'Sakura', 'Dune']);
    for (const radio of swatchRadios) {
      expect(radio.hasAttribute('data-tooltip')).toBe(false);
      expect(radio.hasAttribute('data-tooltip-side')).toBe(false);
      expect(radio.hasAttribute('title')).toBe(false);
      expect(radio.querySelector('.theme-card-check')).toBeNull();
    }
    fireEvent.mouseOver(lunarSwatch);
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(nebulaSwatch.getAttribute('aria-checked')).toBe('true');
    expect(lunarSwatch.getAttribute('aria-checked')).toBe('false');

    // Clicking the already-active swatch must not issue a redundant theme_set call.
    fireEvent.click(nebulaSwatch);
    expect(calls('theme_set')).toHaveLength(0);

    fireEvent.click(lunarSwatch);
    expect(calls('theme_set').at(-1)?.[1]).toEqual({ theme: 'lunar' });
    expect(document.documentElement.dataset.theme).toBe('lunar');
    expect(lunarSwatch.getAttribute('aria-checked')).toBe('true');

    // Arrow key navigation within radiogroup selects and focuses the next theme.
    fireEvent.keyDown(lunarSwatch, { key: 'ArrowRight' });
    expect(calls('theme_set').at(-1)?.[1]).toEqual({ theme: 'nebula' });
    expect(document.documentElement.dataset.theme).toBe('nebula');
    expect(document.activeElement).toBe(nebulaSwatch);

    await emit('theme_changed', 'sakura');
    expect(document.documentElement.dataset.theme).toBe('sakura');
    expect(within(swatches).getByRole('radio', { name: 'Sakura' }).getAttribute('aria-checked')).toBe('true');

    // Smart Views inline accordion card lives inside Appearance with 4 groups, inline descriptions, icons, left counts, and right-aligned checkboxes.
    const svSection = screen.getByRole('region', { name: 'Smart Views' });
    expect(svSection.querySelectorAll('.settings-sv-group')).toHaveLength(4);
    expect(within(svSection).getByRole('button', { name: 'Automatically identifies content types to provide structured previews and actions' })).toBeTruthy();
    expect(within(svSection).queryByText(/enabled/i)).toBeNull();

    // Expand all 4 groups and verify 18 items each have icon, description, checkbox, and NO help button.
    const toggles = Array.from(svSection.querySelectorAll<HTMLButtonElement>('.settings-sv-group-toggle'));
    expect(toggles).toHaveLength(4);
    for (const toggle of toggles) {
      expect(toggle.getAttribute('aria-expanded')).toBe('false');
      fireEvent.click(toggle);
      expect(toggle.getAttribute('aria-expanded')).toBe('true');
    }
    const subRows = Array.from(svSection.querySelectorAll<HTMLElement>('.settings-sv-subrow'));
    expect(subRows).toHaveLength(18);
    for (const row of subRows) {
      expect(row.querySelector<HTMLElement>('.settings-sv-subrow-icon > svg')).not.toBeNull();
      expect(row.querySelector<HTMLElement>('.settings-sv-subrow-desc')?.textContent?.trim()).toBeTruthy();
      expect(row.querySelector<HTMLInputElement>('input.settings-sv-check[type="checkbox"]')).not.toBeNull();
      expect(row.querySelector<HTMLButtonElement>('.settings-help-trigger')).toBeNull();
    }
    expect(within(svSection).getByText('Online')).toBeTruthy();

    // Toggling a Smart View item calls clipboard_smart_views_set.
    const markdownCheck = within(svSection).getByRole<HTMLInputElement>('checkbox', { name: 'Markdown Preview' });
    expect(markdownCheck.checked).toBe(true);
    fireEvent.click(markdownCheck);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { markdown: false } }));

    await emit('locale_changed', 'zh-CN');
    const zhAppearanceGroup = screen.getByRole('radiogroup', { name: '外观' });
    expect(within(zhAppearanceGroup).getAllByRole('radio').map((btn) => btn.textContent)).toEqual(['浅色', '深色', '跟随系统']);
    expect(screen.getByRole('radiogroup', { name: '主题' })).toBeTruthy();
    expect(screen.getByRole('radio', { name: '星云' })).toBeTruthy();
    expect(screen.getByRole('radio', { name: '月影' })).toBeTruthy();
    expect(screen.getByRole('region', { name: '智能视图' })).toBeTruthy();
    await emit('locale_changed', 'en');

    const appearanceGroup = screen.getByRole('radiogroup', { name: 'Appearance' });
    const lightRadio = within(appearanceGroup).getByRole('radio', { name: 'Light' });
    const darkRadio = within(appearanceGroup).getByRole('radio', { name: 'Dark' });
    const systemRadio = within(appearanceGroup).getByRole('radio', { name: 'System' });
    expect(darkRadio.getAttribute('aria-checked')).toBe('true');
    expect(appearanceGroup.style.getPropertyValue('--seg-index')).toBe('1');
    fireEvent.click(lightRadio);
    expect(calls('appearance_set').at(-1)?.[1]).toEqual({ mode: 'light' });
    await waitFor(() => expect(lightRadio.getAttribute('aria-checked')).toBe('true'));
    expect(appearanceGroup.style.getPropertyValue('--seg-index')).toBe('0');
    fireEvent.keyDown(lightRadio, { key: 'ArrowRight' });
    expect(calls('appearance_set').at(-1)?.[1]).toEqual({ mode: 'dark' });
    await waitFor(() => expect(darkRadio.getAttribute('aria-checked')).toBe('true'));
    expect(appearanceGroup.style.getPropertyValue('--seg-index')).toBe('1');
    fireEvent.keyDown(darkRadio, { key: 'ArrowRight' });
    expect(calls('appearance_set').at(-1)?.[1]).toEqual({ mode: 'system' });
    await waitFor(() => expect(systemRadio.getAttribute('aria-checked')).toBe('true'));
    expect(appearanceGroup.style.getPropertyValue('--seg-index')).toBe('2');
    expect(document.documentElement.dataset.appearance).toBe('system');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    expect(screen.queryByRole('radiogroup', { name: 'Appearance' })).toBeNull();
    expect(screen.queryByRole('radiogroup', { name: 'Theme' })).toBeNull();
  });

  it('selects clipboard thumbnail height via PopUp menu (32–200 px) with Default hint in menu only', async () => {
    const view = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const trigger = await screen.findByRole('button', { name: /^Thumbnail Height: 50 px$/ });
    expect(trigger.textContent).toBe('50 px');

    fireEvent.click(trigger);
    const listbox = await screen.findByRole('listbox', { name: 'Thumbnail Height' });
    const options = within(listbox).getAllByRole('option');
    expect(options).toHaveLength(9);
    expect(options[0].textContent).toBe('32 px');
    expect(options.at(-1)?.textContent).toBe('200 px');
    const defaultOpt = options.find((opt) => opt.textContent?.includes('50 px'));
    expect(defaultOpt?.querySelector('.language-option-hint')?.textContent).toBe('Default');

    fireEvent.click(options.find((opt) => opt.textContent === '120 px')!);
    await waitFor(() => expect(calls('records_image_height_set').at(-1)?.[1]).toEqual({ height: 120 }));
    expect(screen.getByRole('button', { name: /^Thumbnail Height: 120 px$/ }).textContent).toBe('120 px');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    expect(screen.queryByRole('button', { name: /^Thumbnail Height:/ })).toBeNull();
  });

  it('shows Thumbnail Height Default hint in Simplified Chinese cleanly', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    await emit('locale_changed', 'zh-CN');
    const trigger = await screen.findByRole('button', { name: /^缩略图高度: 50 px$/ });
    expect(trigger.textContent).toBe('50 px');
    fireEvent.click(trigger);
    const listbox = await screen.findByRole('listbox', { name: '缩略图高度' });
    const defaultOpt = within(listbox).getAllByRole('option').find((opt) => opt.textContent?.includes('50 px'));
    expect(defaultOpt?.querySelector('.language-option-hint')?.textContent).toBe('默认');
  });

  it('uses alertdialog for destructive storage cleanup confirmations (UX-14)', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 4000,
          limit: 500,
          breakdown: {
            text: { bytes: 4000, count: 2 },
            image: { bytes: 0, count: 0 },
            files: { bytes: 0, count: 0 },
          },
        };
      }
      if (name === 'records_storage_cleanup_preview') {
        return { token: 'a'.repeat(64), count: 2, bytes: 4000, protectedCount: 0, protectedBytes: 0 };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const cleanTextBtn = await screen.findByRole<HTMLButtonElement>('button', { name: 'Clean Up Text' });
    await waitFor(() => expect(cleanTextBtn.disabled).toBe(false));
    fireEvent.click(cleanTextBtn);
    const cleanupAlert = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    expect(cleanupAlert.getAttribute('role')).toBe('alertdialog');
    fireEvent.click(within(cleanupAlert).getByRole('button', { name: /Cancel/ }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('renders cleanup alert SettingsDialog without keycaps, disables Enter submit, and keeps Escape dismiss under Data', async () => {
    const user = userEvent.setup();
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 4000,
          limit: 500,
          breakdown: {
            text: { bytes: 4000, count: 2 },
            image: { bytes: 0, count: 0 },
            files: { bytes: 0, count: 0 },
            status: {
              ordinary: { bytes: 0, count: 0 },
              bookmarked: { bytes: 4000, count: 2 },
              pinned: { bytes: 0, count: 0 },
            },
          },
        };
      }
      if (name === 'records_storage_cleanup_preview') {
        return {
          token: 'b'.repeat(64),
          count: 2,
          bytes: 4000,
          protectedCount: 0,
          protectedBytes: 0,
          bookmarks: [
            { id: 'bm-work', name: 'Work', color: 'azure', count: 2, bytes: 4000, pinnedCount: 0, pinnedBytes: 0 },
          ],
        };
      }
      if (name === 'records_storage_cleanup_apply') {
        return { removed: 2, reclaimedBytes: 2048, mediaCleanupFailed: false };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));

    // Cleanup alertdialog renders zero keycaps, focuses Cancel so Enter won't trigger destructive delete, closes on Escape, and submits on click.
    fireEvent.click(await screen.findByRole('button', { name: 'Clean Up Text' }));
    const textDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    expect(textDialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    const cancelBtn = within(textDialog).getByRole('button', { name: 'Cancel' });
    const cleanupSubmit = within(textDialog).getByRole('button', { name: 'Clean Up' });
    expect(cancelBtn.getAttribute('aria-keyshortcuts')).toBeNull();
    expect(cleanupSubmit.getAttribute('aria-keyshortcuts')).toBeNull();
    expect(document.activeElement).toBe(cancelBtn);
    textDialog.focus();
    fireEvent.keyDown(window, { key: 'Enter' });
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);
    expect(screen.queryByRole('alertdialog')).toBe(textDialog);
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);

    fireEvent.click(await screen.findByRole('button', { name: 'Clean Up Text' }));
    const confirmDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    fireEvent.click(within(confirmDialog).getByRole('button', { name: 'Clean Up' }));
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('simplifies Storage Retention Rules to Count & Period presets without Clear on Quit, removes Updates, and renders About without button tooltips', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 0, limit: 0 };
      if (name === 'records_cleanup_preview') return { count: 0, token: 't'.repeat(64) };
      return baseInvoke(name, args);
    });
    const view = await mount('settings');
    const startupSection = screen.getByRole('region', { name: 'Startup & Language' });
    expect(within(startupSection).queryByRole('checkbox', { name: 'Clear History on Quit' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Updates' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    expect(document.querySelector('.settings-about-version')).toBeNull();
    expect(document.querySelector('.settings-about-tagline')).toBeNull();
    const aboutSection = screen.getByRole('region', { name: 'About Nami' });
    expect(within(aboutSection).getByText('Version')).toBeTruthy();
    expect(within(aboutSection).getByText('1.0.0')).toBeTruthy();
    expect(within(aboutSection).getByRole('button', { name: 'Check for Updates' })).toBeTruthy();
    expect(within(aboutSection).queryByRole('checkbox', { name: 'Automatic Updates' })).toBeNull();
    expect(within(aboutSection).queryByRole('button', { name: 'Open Log Folder' })).toBeNull();
    expect(within(aboutSection).queryByRole('button', { name: 'Privacy Policy' })).toBeNull();
    expect(within(aboutSection).queryByRole('button', { name: 'Open Source Licenses' })).toBeNull();
    expect(within(aboutSection).getByText('Copyright © 2026 aihaipeng')).toBeTruthy();

    const defaultInvoke = bridge.invoke.getMockImplementation();
    vi.useFakeTimers();
    try {
      fireEvent.click(within(aboutSection).getByRole('button', { name: 'Check for Updates' }));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(calls('app_update_check')).toHaveLength(1);
      expect(within(aboutSection).getByText('Up to Date')).toBeTruthy();
      // Transient "Up to Date" feedback resets back to the initial button state.
      await act(async () => { vi.advanceTimersByTime(2400); });
      expect(within(aboutSection).getByRole('button', { name: 'Check for Updates' })).toBeTruthy();

      // Failed update check shows transient failure state and resets back to idle.
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'app_update_check') return Promise.reject(new Error('update_check_failed'));
        return defaultInvoke ? defaultInvoke(name, args) : Promise.resolve(undefined);
      });
      fireEvent.click(within(aboutSection).getByRole('button', { name: 'Check for Updates' }));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(within(aboutSection).getByRole('button', { name: 'Check Failed' }).dataset.state).toBe('error');
      await act(async () => { vi.advanceTimersByTime(2400); });
      expect(within(aboutSection).getByRole('button', { name: 'Check for Updates' })).toBeTruthy();
    } finally {
      vi.useRealTimers();
      if (defaultInvoke) bridge.invoke.mockImplementation(defaultInvoke);
    }

    const websiteBtn = within(aboutSection).getByRole<HTMLButtonElement>('button', { name: 'Website' });
    const githubBtn = within(aboutSection).getByRole<HTMLButtonElement>('button', { name: 'GitHub' });
    const supportBtn = within(aboutSection).getByRole<HTMLButtonElement>('button', { name: 'Support' });
    for (const btn of [websiteBtn, githubBtn, supportBtn]) {
      expect(btn.disabled).toBe(false);
      expect(btn.getAttribute('title')).toBeNull();
    }
    fireEvent.click(websiteBtn);
    await waitFor(() => expect(calls('settings_open_website')).toHaveLength(1));
    fireEvent.click(githubBtn);
    await waitFor(() => expect(calls('settings_open_github')).toHaveLength(1));
    fireEvent.click(supportBtn);
    await waitFor(() => expect(calls('settings_open_support_email')).toHaveLength(1));

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.queryByRole('region', { name: 'Logs' })).toBeNull();

    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    expect(within(retention).queryByRole('checkbox', { name: 'Clear History on Quit' })).toBeNull();
    expect(within(retention).queryByRole('textbox')).toBeNull();
    expect(await within(retention).findByRole('button', { name: /^Count: Unlimited$/ })).toBeTruthy();
    expect(within(retention).getByRole('button', { name: /^Period: Forever$/ })).toBeTruthy();
    expect(within(retention).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    await emit('locale_changed', 'zh-CN');
    const zhRetention = screen.getByRole('region', { name: '保留规则' });
    expect(within(zhRetention).getByRole('button', { name: /^数量: 不限$/ })).toBeTruthy();
    expect(within(zhRetention).getByRole('button', { name: /^周期: 永久$/ })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '关于' }));
    const zhAbout = screen.getByRole('region', { name: '关于 Nami' });
    expect(within(zhAbout).getByRole('button', { name: '官网' })).toBeTruthy();
    expect(within(zhAbout).getByRole('button', { name: 'GitHub' })).toBeTruthy();
    expect(within(zhAbout).getByRole('button', { name: '支持' })).toBeTruthy();
    expect(within(zhAbout).queryByRole('button', { name: '隐私政策' })).toBeNull();
    expect(within(zhAbout).queryByRole('button', { name: '开源许可' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '通用' }));
    const zhPerms = screen.getByRole('region', { name: '系统权限' });
    expect(within(zhPerms).getByRole('button', { name: '允许 Nami 执行自动粘贴、读取选中文本及定位输入光标' })).toBeTruthy();
    expect(within(zhPerms).getByRole('button', { name: '允许 Nami 捕获屏幕区域以进行截图翻译' })).toBeTruthy();
    expect(within(zhPerms).getByRole('button', { name: '允许 Nami 读取受 macOS 保护的文件和文件夹' })).toBeTruthy();
    await emit('locale_changed', 'en');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionErr = screen.getByRole('region', { name: 'Retention Rules' });
    expect(within(retentionErr).getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
  });

  it('omits Restore Defaults buttons across all settings pages except Opacity and Ignore Apps / Pasteboard Types', async () => {
    await mount('settings');

    const content = () => document.querySelector<HTMLElement>('.settings-content')!;
    expect(within(content()).queryByRole('button', { name: /Restore Default/i })).toBeNull();

    // Appearance keeps only the Opacity Restore Default button (disabled at default 72%).
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const opacityReset = within(content()).getAllByRole<HTMLButtonElement>('button', { name: /Restore Default/i });
    expect(opacityReset).toHaveLength(1);
    expect(opacityReset[0].textContent).toBe('Restore Default');
    expect(opacityReset[0].disabled).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(within(content()).queryByRole('button', { name: /Restore Default/i })).toBeNull();

    // Ignore -> Apps and Pasteboard Types keep the bottom-right Restore Default text button (without title tooltip or icon); Text Regex omits it.
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const resetApps = await screen.findByRole('button', { name: 'Restore Default' });
    expect(resetApps.getAttribute('title')).toBeNull();
    expect(resetApps.classList.contains('settings-rule-reset')).toBe(true);
    expect(resetApps.classList.contains('settings-icon-only')).toBe(false);
    expect(resetApps.querySelector('svg')).toBeNull();
    expect(resetApps.closest('.settings-rule-footer')).not.toBeNull();

    fireEvent.click(screen.getByRole('tab', { name: 'Pasteboard Types' }));
    const resetTypes = await screen.findByRole('button', { name: 'Restore Default' });
    expect(resetTypes.getAttribute('title')).toBeNull();
    expect(resetTypes.classList.contains('settings-rule-reset')).toBe(true);
    expect(resetTypes.classList.contains('settings-icon-only')).toBe(false);
    expect(resetTypes.querySelector('svg')).toBeNull();
    expect(resetTypes.closest('.settings-rule-footer')).not.toBeNull();

    fireEvent.click(screen.getByRole('tab', { name: 'Text Regex' }));
    await waitFor(() => expect(within(content()).queryByRole('button', { name: /Restore Default/i })).toBeNull());

    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(within(content()).queryByRole('button', { name: /Restore Default|Reset order/i })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(within(content()).queryByRole('button', { name: /Restore Default/i })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    expect(within(content()).queryByRole('button', { name: /Restore Default/i })).toBeNull();
  });

  it('defaults interface language to English without Follow system and toggles Show in Menu Bar under Appearance', async () => {
    const view = await mount('settings');
    const startupSection = screen.getByRole('region', { name: 'Startup & Language' });

    expect(Array.from(startupSection.querySelectorAll<HTMLElement>('.settings-search-row')).map((row) => row.dataset.settingKey)).toEqual([
      'general.locale',
      'general.launchAtLogin',
    ]);
    const languageTrigger = within(startupSection).getByRole('button', { name: /^Language:/ });
    expect(languageTrigger.textContent).toContain('English');
    expect(within(startupSection).queryByRole('checkbox', { name: 'Show in Menu Bar' })).toBeNull();
    expect(within(startupSection).queryByRole('checkbox', { name: 'Show Recent Copy in Menu Bar' })).toBeNull();
    fireEvent.click(languageTrigger);
    const languageOptions = screen.getAllByRole('option').map((option) => option.textContent);
    expect(languageOptions).toEqual(['English', '简体中文']);
    expect(languageOptions.some((text) => /Follow system|跟随系统/.test(text ?? ''))).toBe(false);
    fireEvent.click(screen.getByRole('option', { name: '简体中文' }));
    await waitFor(() => expect(calls('locale_set').at(-1)?.[1]).toEqual({ locale: 'zh-CN' }));

    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const menuBarSection = screen.getByRole('region', { name: 'Menu Bar' });
    expect(within(menuBarSection).queryByRole('radiogroup', { name: 'Show in Menu Bar' })).toBeNull();
    const menuBarToggle = within(menuBarSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show in Menu Bar' });
    expect(menuBarToggle.checked).toBe(false);
    const recentCopyToggle = within(menuBarSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show Recent Copy in Menu Bar' });
    expect(menuBarSection.querySelector('.settings-help-trigger')).toBeNull();
    expect(recentCopyToggle.checked).toBe(false);
    expect(recentCopyToggle.disabled).toBe(true);

    fireEvent.click(menuBarToggle);
    await waitFor(() => expect(calls('menu_bar_icon_set').at(-1)?.[1]).toEqual({ icon: 'default' }));
    expect(menuBarToggle.checked).toBe(true);
    expect(recentCopyToggle.disabled).toBe(false);

    fireEvent.click(recentCopyToggle);
    await waitFor(() => expect(recentCopyToggle.checked).toBe(true));
    expect(calls('show_recent_copy_in_menu_bar_set').at(-1)?.[1]).toEqual({ enabled: true });

    fireEvent.click(menuBarToggle);
    await waitFor(() => expect(calls('menu_bar_icon_set').at(-1)?.[1]).toEqual({ icon: 'hidden' }));
    expect(menuBarToggle.checked).toBe(false);
    expect(recentCopyToggle.disabled).toBe(true);
    expect(recentCopyToggle.checked).toBe(true);
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(within(menuBarSection).queryByRole('alert')).toBeNull();

    await emit('locale_changed', 'zh-CN');
    const zhMenuBarSection = screen.getByRole('region', { name: '菜单栏' });
    const zhMenuBarToggle = within(zhMenuBarSection).getByRole<HTMLInputElement>('checkbox', { name: '在菜单栏显示' });
    const zhRecentToggle = within(zhMenuBarSection).getByRole<HTMLInputElement>('checkbox', { name: '在菜单栏显示最近拷贝' });
    expect(zhMenuBarSection.querySelector('.settings-help-trigger')).toBeNull();
    expect(zhRecentToggle.disabled).toBe(true);
    fireEvent.click(zhMenuBarToggle);
    await waitFor(() => expect(calls('menu_bar_icon_set').at(-1)?.[1]).toEqual({ icon: 'default' }));
    expect(zhRecentToggle.disabled).toBe(false);
    await emit('locale_changed', 'en');

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'menu_bar_icon_set' ? Promise.reject(new Error('tray_icon_failed')) : baseInvoke(name, args)
    ));
    fireEvent.click(within(menuBarSection).getByRole('checkbox', { name: 'Show in Menu Bar' }));
    const menuBarAlert = await screen.findByRole('alert');
    expect(menuBarAlert.classList.contains('settings-toast')).toBe(true);
    expect(within(menuBarSection).queryByRole('alert')).toBeNull();
    bridge.invoke.mockImplementation(baseInvoke);

    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'show_recent_copy_in_menu_bar_set' ? Promise.reject(new Error('tray_title_failed')) : baseInvoke(name, args)
    ));
    fireEvent.click(within(menuBarSection).getByRole('checkbox', { name: 'Show Recent Copy in Menu Bar' }));
    await waitFor(() => expect(screen.getAllByRole('alert').some((el) => el.textContent?.includes('Couldn’t update Show Recent Copy in Menu Bar'))).toBe(true));
    bridge.invoke.mockImplementation(baseInvoke);
    view.unmount();

    bridge.snapshot.capabilities.menuBarToggle = false;
    const viewUnsupported = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const unsupportedMenuBar = screen.getByRole('region', { name: 'Menu Bar' });
    expect(within(unsupportedMenuBar).queryByRole('checkbox', { name: 'Show in Menu Bar' })).toBeNull();
    expect(within(unsupportedMenuBar).queryByRole('checkbox', { name: 'Show Recent Copy in Menu Bar' })).toBeNull();
    expect(within(unsupportedMenuBar).getAllByText('Not available on this platform yet')).toHaveLength(2);
    viewUnsupported.unmount();

    bridge.snapshot.capabilities.menuBarToggle = true;
    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const storageErrMenuBar = screen.getByRole('region', { name: 'Menu Bar' });
    expect(within(storageErrMenuBar).queryByRole('checkbox', { name: 'Show in Menu Bar' })).toBeNull();
    expect(within(storageErrMenuBar).queryByRole('checkbox', { name: 'Show Recent Copy in Menu Bar' })).toBeNull();
    expect(within(storageErrMenuBar).getAllByText('Storage unavailable')).toHaveLength(2);
  });

  it('isolates settings window theme scope, shows shortcut warning on General tab, tracks window focus, and handles Escape close vs dirty input', async () => {
    bridge.snapshot.shortcutErrors = ['global_register_failed'];
    await mount('settings');

    expect(document.documentElement.dataset.window).toBe('settings');

    // General tab button displays decorative warning icon + accessible aria-describedby when shortcutErrors is non-empty.
    const nav = screen.getByRole('navigation', { name: 'Settings' });
    const generalTab = within(nav).getByRole('button', { name: 'General' });
    const warningIcon = generalTab.querySelector('.settings-tab-warning');
    expect(warningIcon).not.toBeNull();
    expect(warningIcon?.getAttribute('aria-hidden')).toBe('true');
    const descId = generalTab.getAttribute('aria-describedby');
    expect(descId).toBeTruthy();
    expect(document.getElementById(descId!)?.textContent).toContain('Shortcut registration failed');
    expect(document.querySelector('.settings-warning-banner[role="alert"]')).not.toBeNull();

    // Window blur/focus toggles unfocused state attribute.
    const shell = document.querySelector<HTMLElement>('.settings-shell')!;
    fireEvent(window, new FocusEvent('blur'));
    expect(shell.dataset.windowFocused).toBe('false');
    fireEvent(window, new FocusEvent('focus'));
    expect(shell.dataset.windowFocused).toBe('true');

    // Bare Escape outside inputs/dialogs closes the settings window.
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(bridge.close).toHaveBeenCalledTimes(1);
  });

  it('stacks multiple settings toasts downward, auto-dismisses after 3s, caps queue length, and clears on tab switch', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'launch_at_login_set') return Promise.reject(new Error('launch_failed'));
      if (name === 'menu_bar_icon_set') return Promise.reject(new Error('menu_failed'));
      return baseInvoke(name, args);
    });

    await mount('settings');
    vi.useFakeTimers();
    try {
      const launchToggle = screen.getByRole('checkbox', { name: 'Launch at Login' });

      fireEvent.click(launchToggle);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      fireEvent.click(launchToggle);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      fireEvent.click(launchToggle);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });

      const stacked = Array.from(document.querySelectorAll<HTMLElement>('.settings-toast'));
      expect(stacked).toHaveLength(3);
      expect(stacked[0].dataset.tone).toBe('error');

      for (let i = 0; i < 4; i += 1) {
        fireEvent.click(launchToggle);
        await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      }
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(5);

      fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(0);

      fireEvent.click(screen.getByRole('button', { name: 'General' }));
      fireEvent.click(screen.getByRole('checkbox', { name: 'Launch at Login' }));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(1);
      expect(document.querySelector<HTMLElement>('.settings-toast')?.dataset.tone).toBe('error');
      await act(async () => { await vi.advanceTimersByTimeAsync(2900); });
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(1);
      await act(async () => { await vi.advanceTimersByTimeAsync(100); });
      expect(document.querySelector<HTMLElement>('.settings-toast')?.dataset.exiting).toBe('true');
      await act(async () => { await vi.advanceTimersByTimeAsync(160); });
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('signals settings_ready once after initial layout with window and appearance attributes applied', async () => {
    await mount('settings');
    expect(document.documentElement.dataset.window).toBe('settings');
    expect(document.documentElement.dataset.appearance).toBe('system');
    await waitFor(() => expect(calls('settings_ready')).toHaveLength(1));
  });

  it('uses fixed per-tab settings heights, deduplicates equal heights, ignores sub-tab changes, and centers About cleanly', async () => {
    const style = document.createElement('style');
    style.textContent = SETTINGS_CSS;
    document.head.appendChild(style);
    try {
      await mount('settings');
      // Initial mount (General -> 510) skips fade-in animation so opening is instant,
      // and real CSS applies the tightened 36px field / 12px section cadence.
      expect(document.querySelector('.settings-page')?.getAttribute('data-entering')).toBeNull();
      const firstField = document.querySelector<HTMLElement>('.settings-field')!;
      const sectionsEl = document.querySelector<HTMLElement>('.settings-sections')!;
      const sectionHeading = document.querySelector<HTMLElement>('.settings-section-heading')!;
      expect(getComputedStyle(firstField).minHeight).toBe('36px');
      expect(getComputedStyle(firstField).paddingTop).toBe('5px');
      expect(getComputedStyle(firstField).paddingBottom).toBe('5px');
      expect(getComputedStyle(sectionsEl).gap).toBe('12px');
      expect(getComputedStyle(sectionHeading).minHeight).toBe('18px');
      expect(getComputedStyle(sectionHeading).marginBottom).toBe('5px');
      await waitFor(() => expect(calls('settings_ready')).toEqual([['settings_ready', { height: 510 }]]));
      expect(calls('settings_resize_height')).toHaveLength(0);

      // Switching to About uses its compact fixed height (360), fades in, hides scrollbar during resize, and anchors hero high.
      fireEvent.click(screen.getByRole('button', { name: 'About' }));
      await waitFor(() => expect(calls('settings_resize_height')).toEqual([['settings_resize_height', { height: 360 }]]));
      const aboutPage = document.querySelector<HTMLElement>('.settings-page')!;
      expect(aboutPage.dataset.page).toBe('about');
      expect(aboutPage.dataset.entering).toBe('true');
      expect(getComputedStyle(aboutPage).display).toBe('flex');
      const aboutMain = document.querySelector<HTMLElement>('.settings-about-main')!;
      expect(getComputedStyle(aboutMain).justifyContent).toBe('flex-start');
      expect(getComputedStyle(aboutMain).paddingTop).toBe('8px');
      expect(getComputedStyle(aboutPage).animationName).toBe('settings-page-enter');
      const aboutContent = document.querySelector<HTMLElement>('.settings-content')!;
      expect(aboutContent.dataset.resizing).toBe('true');
      expect(getComputedStyle(aboutContent).overflow).toBe('hidden');
      await waitFor(() => expect(aboutContent.getAttribute('data-resizing')).toBeNull(), { timeout: 600 });

      // Switching to Ignore sets fixed 504px; changing Ignore sub-tabs never resizes the window.
      fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
      await waitFor(() => expect(calls('settings_resize_height')).toEqual([
        ['settings_resize_height', { height: 360 }],
        ['settings_resize_height', { height: 504 }],
      ]));
      const ignoreTabs = await screen.findByRole('tablist', { name: 'Ignore' });
      fireEvent.click(within(ignoreTabs).getByRole('tab', { name: 'Pasteboard Types' }));
      fireEvent.click(within(ignoreTabs).getByRole('tab', { name: 'Text Regex' }));
      await act(async () => { await flushFrames(); await flushFrames(); });
      expect(calls('settings_resize_height')).toHaveLength(2);

      // Remaining tabs report exact fixed heights with uniform bottom padding, and re-clicking the active tab deduplicates IPC.
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
      await waitFor(() => expect(calls('settings_resize_height')).toHaveLength(3));
      expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 741 }]);

      fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
      await waitFor(() => expect(calls('settings_resize_height')).toHaveLength(4));
      expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 729 }]);

      fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
      await waitFor(() => expect(calls('settings_resize_height')).toHaveLength(5));
      expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 513 }]);

      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      await waitFor(() => expect(calls('settings_resize_height')).toHaveLength(6));
      expect(calls('settings_resize_height').at(-1)).toEqual(['settings_resize_height', { height: 460 }]);

      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      await act(async () => { await flushFrames(); await flushFrames(); });
      expect(calls('settings_resize_height')).toHaveLength(6);
    } finally {
      style.remove();
    }
  });

  it('formats shortcut registration error tokens and adapts fallback hint when menu bar icon is hidden', async () => {
    bridge.snapshot.shortcutErrors = ['control+Backquote'];
    bridge.snapshot.showInMenuBar = true;
    bridge.snapshot.menuBarIcon = 'default';
    const view = await mount('settings');
    expect(screen.getByRole('alert').textContent).toBe('Shortcut registration failed (⌃`). Open the window from the menu bar.');
    view.unmount();

    bridge.snapshot.showInMenuBar = false;
    bridge.snapshot.menuBarIcon = 'hidden';
    await mount('settings');
    expect(screen.getByRole('alert').textContent).toBe('Shortcut registration failed (⌃`). Reopen Nami to access Settings.');
  });

  it('omits In-App Reference from Clipboard settings', async () => {
    const user = userEvent.setup();
    await mount('settings');

    await user.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByRole('button', { name: /In-App Reference/ })).toBeNull();
  });

  it('routes Settings command errors to toast, supports dropdown Arrow navigation, and surfaces SettingsHelpTip tooltips', async () => {
    bridge.snapshot.translationPreferences.shortcuts.openTranslation = { code: 'KeyT', modifiers: ['meta', 'shift'] };
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'locale_set') return Promise.reject('save_failed');
      if (name === 'translation_shortcuts_restore') return Promise.resolve(undefined);
      return baseInvoke(name, args);
    });
    const view = await mount('settings');

    // SearchableDropdown non-searchable listbox supports ArrowDown / ArrowUp and ignores Home / End keys.
    const langBtn = screen.getByRole('button', { name: 'Language: English' });
    fireEvent.click(langBtn);
    const listbox = await screen.findByRole('listbox', { name: 'Language' });
    fireEvent.keyDown(listbox, { key: 'End' });
    expect(document.activeElement?.textContent).toBe('English');
    fireEvent.keyDown(listbox, { key: 'ArrowDown' });
    expect(document.activeElement?.textContent).toBe('简体中文');
    fireEvent.keyDown(listbox, { key: 'ArrowDown' });
    expect(document.activeElement?.textContent).toBe('English');
    fireEvent.keyDown(listbox, { key: 'ArrowUp' });
    expect(document.activeElement?.textContent).toBe('简体中文');
    fireEvent.keyDown(listbox, { key: 'Home' });
    expect(document.activeElement?.textContent).toBe('简体中文');
    fireEvent.keyDown(listbox, { key: 'ArrowUp' });
    expect(document.activeElement?.textContent).toBe('English');

    // Settings command failure surfaces a settings toast instead of mounting .global-error.
    fireEvent.click(screen.getByRole('option', { name: '简体中文' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Couldn’t save the setting. Your previous setting was kept.'));
    expect(document.querySelector('.global-error')).toBeNull();

    // Help tip opens on hover and closes on Escape.
    const accessibilityTipBtn = screen.getByRole('button', { name: 'Allow Nami to paste automatically, read selected text, and locate the text cursor' });
    fireEvent.mouseEnter(accessibilityTipBtn);
    const tip = await screen.findByRole('tooltip');
    expect(tip.textContent).toContain('paste automatically');
    const escEvent = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    act(() => { document.dispatchEvent(escEvent); });
    expect(escEvent.defaultPrevented).toBe(true);
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Quick Translate and Auto Fallback help tips are available on Translation tab.
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(screen.getByRole('button', { name: /Switches service when the current one fails/ })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Configure the shortcut in General → Shortcuts' })).toBeTruthy();

    view.unmount();
  });

  it('enforces real-CSS cascade and layout invariants across top tabbar, flat switches, borderless buttons, Smart Views checkboxes, and dialogs', async () => {
    expect(SETTINGS_CSS).not.toMatch(/:hover\b/);
    const style = document.createElement('style');
    style.textContent = `${STYLES_CSS}\n${SETTINGS_CSS}`;
    document.head.appendChild(style);
    try {
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'clipboard_options_get') {
          return Promise.resolve({
            excludedApps: [{ bundleId: 'com.apple.Stickies', name: 'Stickies' }],
            ignoredPasteboardTypes: ['com.agilebits.onepassword'],
            ignoredRegexps: [],
            pasteAsPlainText: false,
          });
        }
        return baseInvoke(name, args);
      });
      bridge.snapshot.appearance = 'dark';
      bridge.snapshot.accessibility = true;
      bridge.snapshot.screenRecording = false;
      const view = await mount('settings');

      const rootStyle = getComputedStyle(document.documentElement);
      expect(rootStyle.getPropertyValue('--s-page-bg').trim()).toBe('#161617');
      expect(rootStyle.getPropertyValue('--s-titlebar-bg').trim()).toBe('#161617');
      expect(rootStyle.getPropertyValue('--s-card-bg').trim()).toBe('#212123');
      expect(rootStyle.getPropertyValue('--s-dialog-bg').trim()).toBe('#1c1c1e');
      expect(rootStyle.getPropertyValue('--s-popover-bg').trim()).toBe('#1e1e21');

      const titlebar = document.querySelector<HTMLElement>('.settings-titlebar')!;
      expect(getComputedStyle(titlebar).height).toBe('38px');
      expect(getComputedStyle(titlebar).borderBottomWidth).toBe('0px');

      const tabbar = document.querySelector<HTMLElement>('.settings-tabbar')!;
      expect(getComputedStyle(tabbar).display).toBe('grid');
      expect(getComputedStyle(tabbar).paddingTop).toBe('4px');
      expect(getComputedStyle(tabbar).paddingLeft).toBe('8px');
      expect(getComputedStyle(tabbar).paddingRight).toBe('8px');
      const settingsContent = document.querySelector<HTMLElement>('.settings-content')!;
      expect(getComputedStyle(settingsContent).paddingLeft).toBe('16px');
      expect(getComputedStyle(settingsContent).paddingRight).toBe('16px');
      const settingsPage = document.querySelector<HTMLElement>('.settings-page')!;
      expect(getComputedStyle(settingsPage).maxWidth).toBe('468px');
      expect(tabbar.getAttribute('data-sliding')).toBe('true');
      expect(tabbar.style.getPropertyValue('--seg-count')).toBe('7');
      const tabThumb = tabbar.querySelector<HTMLElement>('.settings-tabbar-thumb')!;
      expect(tabThumb).not.toBeNull();
      expect(getComputedStyle(tabThumb).transition).toContain('left');
      expect(getComputedStyle(tabThumb).transition).toContain('0.2s');
      expect(getComputedStyle(tabThumb).transition).not.toContain('transform');
      expect(getComputedStyle(tabThumb).backgroundColor).toBe('rgb(50, 50, 54)');
      const tabBtn = tabbar.querySelector<HTMLElement>('.settings-tab-btn')!;
      expect(getComputedStyle(tabBtn).paddingLeft).toBe('2px');
      expect(getComputedStyle(tabBtn).paddingRight).toBe('2px');
      expect(getComputedStyle(tabBtn).fontSize).toBe('10.5px');
      const activeTabBtn = tabbar.querySelector<HTMLElement>('.settings-tab-btn[aria-current="page"]')!;
      expect(getComputedStyle(activeTabBtn).backgroundColor).toBe('rgba(0, 0, 0, 0)');
      expect(getComputedStyle(activeTabBtn).transitionProperty).not.toMatch(/background/);
      const totalProbe = document.createElement('span');
      totalProbe.className = 'storage-usage-total';
      document.querySelector('.settings-shell')!.appendChild(totalProbe);
      expect(getComputedStyle(totalProbe).whiteSpace).toBe('nowrap');
      totalProbe.remove();

      const checkbox = document.querySelector<HTMLInputElement>('.settings-checkbox')!;
      expect(getComputedStyle(checkbox).width).toBe('34px');
      expect(getComputedStyle(checkbox).height).toBe('16px');

      const groupCard = document.querySelector<HTMLElement>('.settings-group')!;
      expect(getComputedStyle(groupCard).borderTopWidth).toBe('0px');
      const grantedPill = document.querySelector<HTMLElement>('.settings-perm-pill[data-state="granted"]')!;
      expect(getComputedStyle(grantedPill).borderTopWidth).toBe('0px');
      const requestPill = document.querySelector<HTMLElement>('.settings-perm-pill.settings-perm-action')!;
      expect(getComputedStyle(requestPill).borderTopWidth).toBe('0px');
      expect(getComputedStyle(requestPill).transitionProperty).not.toMatch(/background/);

      // Borderless transparent-at-rest buttons highlight only via [data-hovered="true"] without background transition.
      const langTrigger = screen.getByRole('button', { name: /^Language:/ });
      expect(getComputedStyle(langTrigger).minHeight).toBe('25px');
      expect(getComputedStyle(langTrigger).marginInlineEnd).toBe('-8px');
      expect(getComputedStyle(langTrigger).backgroundColor).toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      expect(getComputedStyle(langTrigger).transitionProperty).not.toMatch(/background/);
      langTrigger.dataset.hovered = 'true';
      const hoveredBg = getComputedStyle(langTrigger).backgroundColor || getComputedStyle(langTrigger).background;
      expect(hoveredBg).toBeTruthy();
      expect(hoveredBg).not.toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      delete langTrigger.dataset.hovered;

      // Label/button hitboxes must not stretch across empty middle whitespace or PopUp dropdowns.
      const launchFieldMain = screen.getByText('Launch at Login').closest<HTMLElement>('.settings-field-main')!;
      expect(getComputedStyle(launchFieldMain).alignItems).toBe('flex-start');
      fireEvent.click(screen.getByText('Language'));
      expect(screen.queryByRole('listbox')).toBeNull();
      const launchBox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
      expect(launchBox.checked).toBe(true);
      fireEvent.click(screen.getByText('Launch at Login'));
      await waitFor(() => expect(launchBox.checked).toBe(false));

      // 4-column Theme gallery, paired +/- buttons, and Opacity row under Appearance.
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
      expect(tabbar.style.getPropertyValue('--seg-index')).toBe('1');
      expect(tabbar.querySelector('.settings-tabbar-thumb')).toBe(tabThumb);
      const themeRow = document.querySelector<HTMLElement>('[data-setting-key="general.theme"]')!;
      const galleryGrid = themeRow.querySelector<HTMLElement>('.theme-gallery-grid')!;
      expect(getComputedStyle(galleryGrid).display).toBe('grid');
      expect(getComputedStyle(galleryGrid).gridTemplateColumns).toBe('repeat(4, minmax(0px, 1fr))');
      const galleryActions = themeRow.querySelector<HTMLElement>('.theme-gallery-actions')!;
      expect(getComputedStyle(galleryActions).display).toBe('flex');
      const addWallpaperBtn = within(themeRow).getByRole<HTMLButtonElement>('button', { name: 'Add Background Image' });
      const removeWallpaperBtn = within(themeRow).getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Background' });
      expect(addWallpaperBtn.disabled).toBe(false);
      expect(removeWallpaperBtn.disabled).toBe(true);
      const lunarTitle = galleryGrid.querySelector<HTMLElement>('[data-theme-id="lunar"] .theme-card-art-title')!;
      expect(lunarTitle.textContent).toBe('Lunar');
      expect(getComputedStyle(lunarTitle).fontSize).toBe('18px');
      expect(getComputedStyle(lunarTitle).textAlign).toBe('center');
      const appearanceSegmented = document.getElementById('interface-appearance') as HTMLDivElement;
      expect(appearanceSegmented.closest('[data-setting-key="general.appearance"]')).not.toBeNull();
      expect(getComputedStyle(appearanceSegmented).display).toBe('grid');
      expect(getComputedStyle(appearanceSegmented).gridTemplateColumns).toBe('repeat(3, minmax(0px, 1fr))');
      expect(getComputedStyle(appearanceSegmented).backgroundColor).toBe('rgb(24, 24, 26)');
      const appearanceThumb = appearanceSegmented.querySelector<HTMLElement>('.settings-segmented-thumb')!;
      expect(appearanceThumb).not.toBeNull();
      expect(getComputedStyle(appearanceThumb).transition).toContain('left');
      expect(getComputedStyle(appearanceThumb).transition).toContain('0.2s');
      expect(getComputedStyle(appearanceThumb).transition).not.toContain('transform');
      expect(getComputedStyle(appearanceThumb).boxShadow).toBe('none');
      const checkedAppearanceBtn = appearanceSegmented.querySelector<HTMLButtonElement>('[aria-checked="true"]')!;
      expect(getComputedStyle(checkedAppearanceBtn).boxShadow).toBe('none');
      expect(getComputedStyle(checkedAppearanceBtn).backgroundColor).toBe('rgba(0, 0, 0, 0)');
      const menuBarCheckbox = document.getElementById('show-in-menu-bar') as HTMLInputElement;
      expect(menuBarCheckbox.type).toBe('checkbox');
      expect(getComputedStyle(menuBarCheckbox).width).toBe('34px');
      expect(getComputedStyle(menuBarCheckbox).height).toBe('16px');
      expect(getComputedStyle(document.documentElement).getPropertyValue('--s-swatch-border').trim()).toBe('rgb(255 255 255 / 18%)');
      document.documentElement.dataset.appearance = 'light';
      expect(getComputedStyle(document.documentElement).getPropertyValue('--s-swatch-border').trim()).toBe('rgb(0 0 0 / 12%)');
      expect(getComputedStyle(appearanceSegmented).backgroundColor).toBe('rgb(240, 241, 244)');
      expect(getComputedStyle(appearanceThumb).boxShadow).toBe('none');
      expect(getComputedStyle(tabThumb).backgroundColor).toBe('rgb(255, 255, 255)');
      expect(getComputedStyle(appearanceThumb).backgroundColor).toBe('rgb(255, 255, 255)');
      document.documentElement.dataset.appearance = 'dark';
      expect(getComputedStyle(tabThumb).backgroundColor).toBe(getComputedStyle(appearanceThumb).backgroundColor);

      // Flat segmented active button has no 3D shadow in light mode either.
      document.documentElement.dataset.appearance = 'system';
      const segProbe = document.createElement('button');
      segProbe.className = 'settings-segmented-btn';
      segProbe.setAttribute('aria-selected', 'true');
      document.body.appendChild(segProbe);
      try {
        expect(getComputedStyle(segProbe).boxShadow).toBe('none');
      } finally {
        segProbe.remove();
        document.documentElement.dataset.appearance = 'dark';
      }

      const firstSvToggle = document.querySelector<HTMLButtonElement>('.settings-sv-group-toggle')!;
      expect(getComputedStyle(firstSvToggle).flexGrow).toBe('0');
      fireEvent.click(firstSvToggle);
      const svSublist = document.querySelector<HTMLElement>('.settings-sv-sublist')!;
      const svSublistStyle = getComputedStyle(svSublist);
      expect(svSublistStyle.paddingLeft).toBe('12px');
      expect(svSublistStyle.paddingRight).toBe('12px');
      const svSublistInner = document.querySelector<HTMLElement>('.settings-sv-sublist-inner')!;
      expect(getComputedStyle(svSublistInner).borderTopWidth).toBe('0px');
      const svSubrowText = document.querySelector<HTMLElement>('.settings-sv-subrow-text')!;
      expect(getComputedStyle(svSubrowText).alignItems).toBe('flex-start');
      const svCheck = document.querySelector<HTMLInputElement>('.settings-sv-check')!;
      expect(getComputedStyle(svCheck).display).toBe('block');
      expect(getComputedStyle(svCheck).width).toBe('16px');
      expect(getComputedStyle(svCheck).height).toBe('16px');

      fireEvent.click(screen.getByRole('button', { name: /^Thumbnail Height: 50 px$/ }));
      const popover = document.querySelector<HTMLElement>('.settings-popover.floating-panel')!;
      expect(getComputedStyle(popover).borderTopWidth).toBe('0px');
      expect(getComputedStyle(popover).backdropFilter).toBe('none');
      const translucentPanel = document.createElement('div');
      translucentPanel.className = 'floating-panel';
      document.body.appendChild(translucentPanel);
      try {
        expect(getComputedStyle(translucentPanel).backdropFilter).toContain('blur(28px)');
      } finally {
        translucentPanel.remove();
      }
      const hintEl = document.querySelector<HTMLElement>('.settings-popover .language-option-hint')!;
      expect(hintEl).not.toBeNull();
      expect(getComputedStyle(hintEl).fontSize).toBe('11px');
      fireEvent.keyDown(document, { key: 'Escape' });

      // Dropdown triggers never truncate or clamp inside .clipboard-picker under real CSS, and label click does not open dropdown.
      fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
      const pasteFormatBtn = await screen.findByRole('button', { name: /^Paste Format:/ });
      fireEvent.click(screen.getByText('Paste Format'));
      expect(screen.queryByRole('listbox')).toBeNull();
      const pickerWrap = pasteFormatBtn.closest<HTMLElement>('.clipboard-picker')!;
      const pickerStyle = getComputedStyle(pickerWrap);
      const triggerStyle = getComputedStyle(pasteFormatBtn);
      const triggerSpanStyle = getComputedStyle(pasteFormatBtn.querySelector('span')!);
      expect(pickerStyle.maxWidth).toBe('none');
      expect(pickerStyle.flexShrink).toBe('0');
      expect(pickerStyle.marginInlineEnd).toBe('-8px');
      expect(triggerStyle.maxWidth).toBe('none');
      expect(triggerStyle.marginInlineEnd).toBe('0px');
      expect(triggerSpanStyle.overflow).toBe('visible');
      expect(triggerSpanStyle.textOverflow).toBe('clip');

      // Ignore segmented control, fixed scrollable list frame, bottom-left +/− toolbar, bottom-right Restore Default (macOS), and full-row highlight selection.
      fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
      const ignorePage = document.querySelector<HTMLElement>('.settings-page[data-page="ignore"]')!;
      expect(getComputedStyle(ignorePage).display).toBe('flex');
      expect(getComputedStyle(ignorePage).flexDirection).toBe('column');
      expect(getComputedStyle(ignorePage).flexGrow).toBe('1');
      const ignoreTabs = await screen.findByRole('tablist', { name: 'Ignore' });
      expect(getComputedStyle(ignoreTabs).borderTopWidth).toBe('0px');
      expect(ignoreTabs.getAttribute('data-sliding')).toBe('true');
      expect(ignoreTabs.style.getPropertyValue('--seg-count')).toBe('3');
      const ignoreThumb = ignoreTabs.querySelector<HTMLElement>('.settings-segmented-thumb');
      expect(ignoreThumb).not.toBeNull();
      const appsList = await waitFor(() => {
        const el = document.querySelector<HTMLElement>('.settings-rule-list-apps');
        expect(el).not.toBeNull();
        return el!;
      });
      const appRowBtn = appsList.querySelector<HTMLElement>('.settings-rule-row-btn')!;
      expect(getComputedStyle(appRowBtn).minHeight).toBe('30px');
      expect(getComputedStyle(appRowBtn).borderRadius).toBe('6px');
      const appIcon = appRowBtn.querySelector<HTMLElement>('.clipboard-excluded-icon')!;
      expect(getComputedStyle(appIcon).width).toBe('20px');
      expect(getComputedStyle(appIcon).height).toBe('20px');
      const typesTabBtn = within(ignoreTabs).getByRole('tab', { name: 'Pasteboard Types' });
      fireEvent.click(typesTabBtn);
      expect(typesTabBtn.getAttribute('aria-selected')).toBe('true');
      expect(ignoreTabs.style.getPropertyValue('--seg-index')).toBe('1');
      expect(ignoreTabs.querySelector('.settings-segmented-thumb')).toBe(ignoreThumb);

      const typesCard = document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredTypes"]')!;
      expect(typesCard.querySelector('.clipboard-ignore-row')).toBeNull();
      expect(typesCard.querySelector('.settings-help-trigger')).toBeNull();

      const ignoreBox = typesCard.querySelector<HTMLElement>('.settings-ignore-box')!;
      expect(ignoreBox.classList.contains('settings-group')).toBe(true);
      expect(getComputedStyle(ignoreBox).display).toBe('flex');
      expect(getComputedStyle(ignoreBox).flexDirection).toBe('column');
      expect(getComputedStyle(ignoreBox).flexGrow).toBe('1');
      expect(getComputedStyle(ignoreBox).isolation).toBe('isolate');
      expect(getComputedStyle(ignoreBox).minHeight).toBe('220px');
      expect(getComputedStyle(ignoreBox).paddingLeft).toBe('0px');
      expect(getComputedStyle(ignoreBox).paddingRight).toBe('0px');
      expect(getComputedStyle(ignoreBox).borderRadius).toBe('10px');
      expect(getComputedStyle(ignoreBox).overflow).toBe('hidden');
      const ignoreScroll = ignoreBox.querySelector<HTMLElement>('.settings-ignore-scroll')!;
      expect(getComputedStyle(ignoreScroll).overflowY).toBe('auto');
      expect(getComputedStyle(ignoreScroll).borderRadius).toBe('10px');
      const ignoreScrollContent = ignoreBox.querySelector<HTMLElement>('.settings-ignore-scroll-content')!;
      expect(getComputedStyle(ignoreScrollContent).paddingTop).toBe('6px');
      expect(getComputedStyle(ignoreScrollContent).paddingLeft).toBe('6px');
      const ignoreContent = document.querySelector<HTMLElement>('.settings-content')!;
      expect(getComputedStyle(ignoreContent).paddingBottom).toBe('18px');

      const resetFooter = typesCard.querySelector<HTMLElement>('.settings-rule-footer')!;
      expect(resetFooter.closest('.settings-ignore-box')).toBeNull();
      expect(getComputedStyle(resetFooter).display).toBe('flex');
      expect(getComputedStyle(resetFooter).justifyContent).toBe('space-between');
      expect(getComputedStyle(resetFooter).minHeight).toBe('26px');

      const ignoreToolbar = within(resetFooter).getByRole('group', { name: 'Pasteboard Types' });
      expect(ignoreToolbar.classList.contains('settings-toolbar-actions')).toBe(true);
      expect(resetFooter.firstElementChild).toBe(ignoreToolbar);
      expect(getComputedStyle(ignoreToolbar).display).toBe('flex');
      expect(getComputedStyle(ignoreToolbar).height).toBe('26px');
      expect(getComputedStyle(ignoreToolbar).borderRadius).toBe('7px');
      const toolbarButtons = within(ignoreToolbar).getAllByRole<HTMLButtonElement>('button');
      expect(toolbarButtons.map((btn) => btn.getAttribute('aria-label'))).toEqual([
        'Add Pasteboard Type',
        'Remove Selected Pasteboard Type',
      ]);
      expect(getComputedStyle(toolbarButtons[0]).width).toBe('28px');
      expect(getComputedStyle(toolbarButtons[1]).width).toBe('28px');
      expect(getComputedStyle(toolbarButtons[1]).borderLeftWidth).toBe('1px');
      expect(getComputedStyle(toolbarButtons[0].querySelector('svg')!).width).toBe('13px');
      expect(getComputedStyle(toolbarButtons[0].querySelector('svg')!).height).toBe('13px');
      expect(getComputedStyle(toolbarButtons[1].querySelector('svg')!).width).toBe('13px');
      expect(getComputedStyle(toolbarButtons[1].querySelector('svg')!).height).toBe('13px');
      expect(toolbarButtons[1].disabled).toBe(true);
      expect(getComputedStyle(toolbarButtons[1]).opacity).toBe('0.35');

      const resetFooterBtn = within(resetFooter).getByRole<HTMLButtonElement>('button', { name: 'Restore Default' });
      expect(resetFooter.lastElementChild).toBe(resetFooterBtn);
      expect(getComputedStyle(resetFooterBtn).height).toBe('26px');
      expect(getComputedStyle(resetFooterBtn).borderRadius).toBe('7px');
      expect(getComputedStyle(resetFooterBtn).borderTopWidth).toBe('1px');
      expect(getComputedStyle(resetFooterBtn).marginInlineEnd).toBe('0px');
      expect(resetFooterBtn.disabled).toBe(false);
      const resetRestBg = getComputedStyle(resetFooterBtn).backgroundColor;
      resetFooterBtn.dataset.hovered = 'true';
      expect(getComputedStyle(resetFooterBtn).backgroundColor).not.toBe(resetRestBg);
      delete resetFooterBtn.dataset.hovered;
      resetFooterBtn.disabled = true;
      expect(getComputedStyle(resetFooterBtn).opacity).toBe('0.35');
      resetFooterBtn.disabled = false;
      expect(resetFooterBtn.querySelector('svg')).toBeNull();

      expect(typesCard.querySelectorAll('.settings-rule-remove')).toHaveLength(0);
      const ruleRowBtn = typesCard.querySelector<HTMLButtonElement>('.settings-rule-row-btn[data-rule-value="com.agilebits.onepassword"]')!;
      expect(getComputedStyle(ruleRowBtn).flexGrow).toBe('1');
      expect(getComputedStyle(ruleRowBtn).width).toBe('100%');
      expect(getComputedStyle(ruleRowBtn).minHeight).toBe('28px');
      expect(getComputedStyle(ruleRowBtn).borderRadius).toBe('6px');
      const ruleCode = ruleRowBtn.querySelector<HTMLElement>('.settings-rule-code')!;
      expect(getComputedStyle(ruleCode).fontSize).toBe('12.5px');
      const unselectedRuleWeight = getComputedStyle(ruleCode).fontWeight;
      expect(unselectedRuleWeight).toBe('400');

      // 1st click selects and highlights the entire row (accent blue, resilient to hover cascade, neutral when unfocused) without shifting font weight.
      fireEvent.click(ruleRowBtn);
      expect(ruleRowBtn.getAttribute('data-selected')).toBe('true');
      expect(ruleRowBtn.getAttribute('aria-pressed')).toBe('true');
      expect(toolbarButtons[1].disabled).toBe(false);
      expect(getComputedStyle(ruleRowBtn).backgroundColor).toBe('rgb(41, 136, 245)');
      expect(getComputedStyle(ruleCode).fontWeight).toBe(unselectedRuleWeight);
      ruleRowBtn.dataset.hovered = 'true';
      expect(getComputedStyle(ruleRowBtn).backgroundColor).toBe('rgb(41, 136, 245)');
      delete ruleRowBtn.dataset.hovered;
      document.documentElement.dataset.appearance = 'light';
      expect(getComputedStyle(ruleRowBtn).backgroundColor).toBe('rgb(0, 122, 255)');
      document.documentElement.dataset.appearance = 'dark';
      const settingsShell = document.querySelector<HTMLElement>('.settings-shell')!;
      const prevFocused = settingsShell.dataset.windowFocused;
      settingsShell.dataset.windowFocused = 'false';
      expect(getComputedStyle(ruleRowBtn).backgroundColor).not.toBe('rgb(41, 136, 245)');
      expect(getComputedStyle(ruleCode).fontWeight).toBe(unselectedRuleWeight);
      if (prevFocused === undefined) delete settingsShell.dataset.windowFocused;
      else settingsShell.dataset.windowFocused = prevFocused;

      // Clicking blank space inside the fixed list box clears selection and disables −.
      fireEvent.mouseDown(ignoreScroll, { button: 0 });
      expect(ruleRowBtn.getAttribute('data-selected')).toBeNull();
      expect(toolbarButtons[1].disabled).toBe(true);

      // Clicking a row again deselects it; double-click and F2 never enter inline edit; clicking + scrolls to top.
      fireEvent.click(ruleRowBtn);
      expect(ruleRowBtn.getAttribute('data-selected')).toBe('true');
      expect(toolbarButtons[1].disabled).toBe(false);
      fireEvent.click(ruleRowBtn);
      expect(ruleRowBtn.getAttribute('data-selected')).toBeNull();
      expect(ruleRowBtn.getAttribute('aria-pressed')).toBe('false');
      expect(toolbarButtons[1].disabled).toBe(true);

      // Rapid clicks toggle selection normally and double-click / F2 do not spawn an inline editor.
      fireEvent.click(ruleRowBtn, { detail: 1 });
      expect(ruleRowBtn.getAttribute('data-selected')).toBe('true');
      fireEvent.click(ruleRowBtn, { detail: 2 });
      expect(ruleRowBtn.getAttribute('data-selected')).toBeNull();
      fireEvent.doubleClick(ruleRowBtn);
      fireEvent.keyDown(ruleRowBtn, { key: 'F2' });
      expect(within(typesCard).queryByRole('textbox')).toBeNull();

      // Opening the top composer via + resets scrollTop to 0 so the input is always visible.
      ignoreScroll.scrollTop = 120;
      fireEvent.click(toolbarButtons[0]);
      expect(ignoreScroll.scrollTop).toBe(0);
      fireEvent.keyDown(within(typesCard).getByRole('textbox', { name: 'Pasteboard Types' }), { key: 'Escape' });

      // Storage Disk Usage bar height (12px), pre-line help tooltip, and 3-column location rows.
      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      expect(getComputedStyle(document.querySelector<HTMLElement>('.settings-content')!).paddingBottom).toBe('18px');
      const usageBar = document.querySelector<HTMLElement>('.storage-usage-bar')!;
      expect(getComputedStyle(usageBar).height).toBe('12px');
      const usageTipBtn = within(screen.getByRole('region', { name: 'Disk Usage' })).getByRole('button', { name: /Text: plain\/rich text/ });
      fireEvent.mouseEnter(usageTipBtn);
      const usageTooltip = await screen.findByRole('tooltip');
      expect(getComputedStyle(usageTooltip).whiteSpace).toBe('pre-line');
      fireEvent.keyDown(document, { key: 'Escape' });

      // About mermaid wordmark logo, bright version text, borderless pill button, no-highlight links, and bottom copyright under real CSS.
      fireEvent.click(screen.getByRole('button', { name: 'About' }));
      const aboutLogo = document.querySelector<SVGElement>('.settings-about-logo')!;
      expect(getComputedStyle(aboutLogo).display).toBe('block');
      expect(getComputedStyle(aboutLogo).width).toBe('178px');
      expect(getComputedStyle(aboutLogo).color).toBe('rgb(240, 240, 242)');
      document.documentElement.dataset.appearance = 'light';
      expect(getComputedStyle(aboutLogo).color).toBe('rgb(22, 23, 26)');
      document.documentElement.dataset.appearance = 'dark';
      const aboutVersion = document.querySelector<HTMLElement>('.settings-about-ver-line')!;
      expect(getComputedStyle(aboutVersion).color).toBe('rgba(255, 255, 255, 0.8)');
      const aboutLink = document.querySelector<HTMLButtonElement>('.settings-about-link')!;
      expect(getComputedStyle(aboutLink).color).toBe('rgb(76, 162, 255)');
      aboutLink.setAttribute('data-hovered', 'true');
      expect(getComputedStyle(aboutLink).backgroundColor).toBe('rgba(0, 0, 0, 0)');
      expect(getComputedStyle(aboutLink).textDecorationLine).toBe('none');
      aboutLink.removeAttribute('data-hovered');
      const updateBtn = document.querySelector<HTMLButtonElement>('.settings-about-update-btn')!;
      expect(getComputedStyle(updateBtn).height).toBe('27px');
      expect(getComputedStyle(updateBtn).borderTopWidth).toBe('0px');
      expect(getComputedStyle(updateBtn).backgroundColor).toBe('rgb(50, 50, 54)');
      const copyrightEl = document.querySelector<HTMLElement>('.settings-about-copyright')!;
      expect(getComputedStyle(copyrightEl).marginTop).toBe('auto');

      // Cleanup option checkbox & dialog layout under real CSS when protected items exist (matches nami-ui-standards).
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'records_storage_info') {
          return Promise.resolve({
            bytes: 1300,
            limit: 500,
            breakdown: {
              text: { bytes: 1300, count: 3 },
              image: { bytes: 0, count: 0 },
              files: { bytes: 0, count: 0 },
              status: { ordinary: { bytes: 500, count: 1 }, bookmarked: { bytes: 800, count: 2 }, pinned: { bytes: 0, count: 0 } },
            },
          });
        }
        if (name === 'records_storage_cleanup_preview') {
          return Promise.resolve({ token: 'c'.repeat(64), count: 1, bytes: 500, protectedCount: 2, protectedBytes: 800 });
        }
        return baseInvoke(name, args);
      });
      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      const cleanTextBtn = await within(screen.getByRole('region', { name: 'Disk Usage' })).findByRole<HTMLButtonElement>('button', { name: 'Clean Up Text' });
      await waitFor(() => expect(cleanTextBtn.disabled).toBe(false));
      fireEvent.click(cleanTextBtn);
      const cleanupDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
      expect(getComputedStyle(cleanupDialog).padding).toBe('14px 16px');
      expect(getComputedStyle(cleanupDialog).borderTopWidth).toBe('0px');
      const heading = cleanupDialog.querySelector('h3')!;
      expect(getComputedStyle(heading).display).toBe('flex');
      expect(getComputedStyle(heading).alignItems).toBe('center');
      expect(getComputedStyle(heading).gap).toBe('7px');
      expect(cleanupDialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
      const optionRow = cleanupDialog.querySelector<HTMLElement>('.settings-cleanup-option')!;
      const optionCheck = cleanupDialog.querySelector<HTMLInputElement>('.settings-cleanup-option input')!;
      expect(optionRow).not.toBeNull();
      expect(getComputedStyle(optionRow).display).toBe('flex');
      expect(getComputedStyle(optionRow).width).toBe('fit-content');
      expect(getComputedStyle(optionRow).alignItems).toBe('center');
      expect(getComputedStyle(optionRow).columnGap || getComputedStyle(optionRow).gap).toBe('8px');
      expect(getComputedStyle(optionRow).fontSize).toBe('12px');
      expect(getComputedStyle(optionCheck).display).toBe('block');
      expect(getComputedStyle(optionCheck).width).toBe('16px');
      expect(getComputedStyle(optionCheck).height).toBe('16px');

      view.unmount();
    } finally {
      style.remove();
    }
  });

  it('shows disabled shortcuts banner with dimmed rows and one-click restore under Global Shortcuts', async () => {
    bridge.snapshot.shortcutsDisabled = true;
    await mount('settings');

    const shortcutsSection = screen.getByRole('region', { name: 'Shortcuts' });
    expect(within(shortcutsSection).getByRole('status').textContent).toContain('All shortcuts are disabled');

    const clipboardRow = shortcutsSection.querySelector('[data-setting-key="shortcuts.globalClipboard"] .settings-field')!;
    expect(clipboardRow.getAttribute('data-dimmed')).toBe('true');

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'shortcuts_disabled_set' ? Promise.reject(new Error('shortcuts_failed')) : baseInvoke(name, args)
    ));
    const enableBtn = within(shortcutsSection).getByRole('button', { name: 'Enable Shortcuts' });
    fireEvent.click(enableBtn);
    await waitFor(() => expect(screen.getAllByRole('alert').some((el) => el.textContent?.includes('Couldn’t update shortcuts state'))).toBe(true));

    bridge.invoke.mockImplementation(baseInvoke);
    fireEvent.click(enableBtn);
    await waitFor(() => expect(calls('shortcuts_disabled_set').at(-1)?.[1]).toEqual({ disabled: false }));
    await waitFor(() => expect(within(shortcutsSection).queryByRole('status')).toBeNull());
    expect(clipboardRow.getAttribute('data-dimmed')).toBeNull();
  });

  it('previews, commits, and resets Opacity slider under Appearance aligned to the Theme grid, and matches real CSS', async () => {
    const style = document.createElement('style');
    style.textContent = `${STYLES_CSS}\n${SETTINGS_CSS}`;
    document.head.appendChild(style);
    try {
      const view = await mount('settings');
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));

      const slider = screen.getByRole<HTMLInputElement>('slider', { name: 'Opacity' });
      const opacityRow = slider.closest<HTMLElement>('[data-setting-key="appearance.windowOpacity"]')!;
      const opacityField = opacityRow.querySelector<HTMLElement>('.settings-appearance-inline-row')!;
      expect(opacityRow.querySelector('.settings-help-trigger')).toBeNull();
      const control = slider.closest<HTMLElement>('.settings-slider-control')!;
      const valueLabel = control.querySelector<HTMLElement>('.settings-slider-value')!;
      const resetButton = within(opacityRow).getByRole<HTMLButtonElement>('button', { name: 'Restore Default' });
      expect(slider.value).toBe('72');
      expect(slider.getAttribute('aria-valuetext')).toBe('72%');
      expect(slider.style.getPropertyValue('--slider-ratio')).toBe('0.72');
      expect(valueLabel.textContent).toBe('72%');
      expect(resetButton.disabled).toBe(true);

      // Real CSS computed style check for 3-column inline grid alignment with Theme row above.
      expect(getComputedStyle(opacityField).display).toBe('grid');
      expect(getComputedStyle(control).display).toBe('flex');
      expect(getComputedStyle(control).alignItems).toBe('center');
      expect(getComputedStyle(control).columnGap || getComputedStyle(control).gap).toBe('10px');
      expect(getComputedStyle(control).width).toBe('180px');
      expect(getComputedStyle(control).justifySelf).toBe('center');
      expect(getComputedStyle(slider).width).toBe('136px');
      expect(getComputedStyle(slider).height).toBe('16px');
      expect(getComputedStyle(valueLabel).width).toBe('34px');
      expect(getComputedStyle(valueLabel).textAlign).toBe('right');
      expect(getComputedStyle(valueLabel).fontSize).toBe('11.5px');
      expect(getComputedStyle(valueLabel).fontWeight).toBe('500');
      expect(getComputedStyle(resetButton).justifySelf).toBe('end');
      expect(getComputedStyle(resetButton).marginInlineEnd).toBe('-8px');

      // Dragging emits lightweight preview without persisting to SQLite and enables Restore Default.
      fireEvent.input(slider, { target: { value: '45' } });
      expect(slider.value).toBe('45');
      expect(slider.getAttribute('aria-valuetext')).toBe('45%');
      expect(slider.style.getPropertyValue('--slider-ratio')).toBe('0.45');
      expect(valueLabel.textContent).toBe('45%');
      expect(resetButton.disabled).toBe(false);
      await flushFrames();
      expect(calls('window_opacity_preview').at(-1)?.[1]).toEqual({ opacity: 45 });
      expect(calls('window_opacity_set')).toHaveLength(0);

      // Releasing (native change event) commits once.
      await act(async () => {
        slider.dispatchEvent(new Event('change', { bubbles: true }));
      });
      await waitFor(() => expect(calls('window_opacity_set').at(-1)?.[1]).toEqual({ opacity: 45 }));

      // Restore Default button resets opacity back to 72% and disables itself.
      fireEvent.click(resetButton);
      await waitFor(() => expect(calls('window_opacity_set').at(-1)?.[1]).toEqual({ opacity: 72 }));
      expect(slider.value).toBe('72');
      expect(valueLabel.textContent).toBe('72%');
      expect(resetButton.disabled).toBe(true);

      // External event syncs slider value and label.
      await emit('window_opacity_changed', 88);
      expect(slider.value).toBe('88');
      expect(slider.getAttribute('aria-valuetext')).toBe('88%');
      expect(valueLabel.textContent).toBe('88%');
      expect(resetButton.disabled).toBe(false);

      // Failed commit reverts slider, sends rollback preview, and shows toast.
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => (
        name === 'window_opacity_set' ? Promise.reject(new Error('save_failed')) : baseInvoke(name, args)
      ));
      fireEvent.input(slider, { target: { value: '30' } });
      await act(async () => {
        slider.dispatchEvent(new Event('change', { bubbles: true }));
      });
      await waitFor(() => expect(screen.getAllByRole('alert').length).toBeGreaterThan(0));
      expect(slider.value).toBe('88');
      expect(valueLabel.textContent).toBe('88%');
      expect(calls('window_opacity_preview').at(-1)?.[1]).toEqual({ opacity: 88 });
      bridge.invoke.mockImplementation(baseInvoke);

      // Escape closes settings even when the range slider is focused.
      slider.focus();
      fireEvent.keyDown(slider, { key: 'Escape', code: 'Escape' });
      expect(bridge.close).toHaveBeenCalledTimes(1);
      view.unmount();

      // storageError hides the slider and shows Storage unavailable badge.
      bridge.snapshot.storageError = 'storage_unavailable';
      const errView = await mount('settings');
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
      const themeSection = screen.getByRole('region', { name: 'Theme & Appearance' });
      expect(within(themeSection).queryByRole('slider', { name: 'Opacity' })).toBeNull();
      expect(within(themeSection).queryByRole('button', { name: 'Restore Default' })).toBeNull();
      expect(within(themeSection).getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
      errView.unmount();
    } finally {
      style.remove();
    }
  });

  it('imports custom wallpaper via modal, scopes opacity per theme, and falls back to Lunar on delete', async () => {
    const style = document.createElement('style');
    style.textContent = `${STYLES_CSS}\n${SETTINGS_CSS}`;
    document.head.appendChild(style);
    try {
      bridge.snapshot.theme = 'lunar';
      bridge.snapshot.windowOpacity = 72;
      const view = await mount('settings');
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));

      // Set Lunar opacity to 80%, then switch to Nebula (stays default 72%).
      const slider = screen.getByRole<HTMLInputElement>('slider', { name: 'Opacity' });
      fireEvent.input(slider, { target: { value: '80' } });
      await act(async () => { slider.dispatchEvent(new Event('change', { bubbles: true })); });
      await waitFor(() => expect(calls('window_opacity_set').at(-1)?.[1]).toEqual({ opacity: 80 }));

      fireEvent.click(screen.getByRole('radio', { name: 'Nebula' }));
      await waitFor(() => expect(document.documentElement.dataset.theme).toBe('nebula'));
      await waitFor(() => expect(slider.value).toBe('72'));

      // Open Import Wallpaper Modal via header + button.
      fireEvent.click(screen.getByRole('button', { name: 'Add Background Image' }));
      const dialog = screen.getByRole('dialog', { name: 'Add Background Image' });
      expect(getComputedStyle(dialog).width).toBe('504px');
      expect(dialog.textContent).not.toContain('0 / 6');
      expect(dialog.textContent).not.toContain('1 at a time');
      expect(dialog.textContent).not.toContain('max 6');
      expect(dialog.textContent).toContain('Supports PNG, JPG, WebP, HEIC, and AVIF formats; maximum file size 20 MB');
      expect(dialog.querySelectorAll('kbd').length).toBe(0);

      const emptyArt = dialog.querySelector<SVGElement>('.wallpaper-empty-art')!;
      expect(emptyArt).not.toBeNull();
      expect(getComputedStyle(emptyArt).width).toBe('70px');
      expect(getComputedStyle(emptyArt).height).toBe('54px');
      const dropPrompt = dialog.querySelector<HTMLElement>('.wallpaper-dropzone-primary')!;
      expect(getComputedStyle(dropPrompt).fontWeight).toBe('500');
      expect(getComputedStyle(dropPrompt).fontSize).toBe('13px');

      const cancelBtn = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Cancel' });
      expect(cancelBtn).not.toBeNull();
      const confirmBtn = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Confirm' });
      expect(confirmBtn.disabled).toBe(true);

      // Clicking dropzone invokes native wallpaper_pick, opens cropper, and enables Confirm.
      const dropzone = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Drop an image here, or click to browse' });
      expect(getComputedStyle(dropzone).minHeight).toBe('180px');
      fireEvent.click(dropzone);
      await waitFor(() => expect(calls('wallpaper_pick').length).toBeGreaterThanOrEqual(1));
      await waitFor(() => expect(confirmBtn.disabled).toBe(false));

      // Verify cropper stage, dashed selection box, 4 corner handles, and no crop toolbar.
      expect(dialog.querySelector('.wallpaper-crop-stage')).not.toBeNull();
      expect(dialog.querySelector('.wallpaper-crop-bar')).toBeNull();
      const selection = within(dialog).getByRole<HTMLElement>('group', { name: 'Wallpaper Crop Selection' });
      expect(getComputedStyle(selection).borderTopStyle).toBe('dashed');
      expect(selection.querySelectorAll('.wallpaper-crop-handle').length).toBe(4);

      // Keyboard arrow nudge updates crop and commit carries normalized crop locked to 1120:760.
      const initialLeft = parseFloat(selection.style.left);
      selection.focus();
      fireEvent.keyDown(selection, { key: 'ArrowLeft' });
      await waitFor(() => expect(parseFloat(selection.style.left)).toBeLessThan(initialLeft));

      // Committing activates wallpaper, switches effective theme to Lunar, and sets opacity to 45%.
      fireEvent.click(confirmBtn);
      await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
      const commitArgs = calls('wallpaper_commit').at(-1)?.[1] as {
        token: string;
        crop: { x: number; y: number; width: number; height: number };
      };
      expect(commitArgs.token).toBe('wp-token-1');
      expect((commitArgs.crop.width * 1920) / (commitArgs.crop.height * 1080)).toBeCloseTo(1120 / 760, 5);
      expect(commitArgs.crop.x).toBeLessThan(initialLeft / 100);
      await waitFor(() => expect(document.documentElement.dataset.theme).toBe('lunar'));
      await waitFor(() => expect(slider.value).toBe('45'));

      const removeBtn = screen.getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Background' });
      expect(removeBtn.disabled).toBe(false);
      expect(document.querySelector('.theme-card-check')).toBeNull();

      // Adjust wallpaper opacity to 30% without affecting built-in Lunar (80%).
      fireEvent.input(slider, { target: { value: '30' } });
      await act(async () => { slider.dispatchEvent(new Event('change', { bubbles: true })); });
      await waitFor(() => expect(calls('window_opacity_set').at(-1)?.[1]).toEqual({ opacity: 30 }));

      // Deleting the final remaining custom wallpaper falls back to Lunar and restores Lunar's saved 80%.
      fireEvent.click(removeBtn);
      await waitFor(() => expect(calls('wallpaper_delete').length).toBeGreaterThanOrEqual(1));
      await waitFor(() => expect(slider.value).toBe('80'));
      expect(removeBtn.disabled).toBe(true);

      view.unmount();
    } finally {
      style.remove();
    }
  });

  it('tracks native drop session lifecycle and renders unified generic errors inside the dropzone and crop stage', async () => {
    const style = document.createElement('style');
    style.textContent = `${STYLES_CSS}\n${SETTINGS_CSS}`;
    document.head.appendChild(style);
    try {
      const view = await mount('settings');
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));

      fireEvent.click(screen.getByRole('button', { name: 'Add Background Image' }));
      const dialog = await screen.findByRole('dialog', { name: 'Add Background Image' });
      await waitFor(() => expect(calls('wallpaper_drop_active_set').at(-1)?.[1]).toEqual({ active: true }));

      // Error in empty state renders inside .wallpaper-dropzone with unified copy and no external error bar.
      await act(async () => { emit('wallpaper_drop_error', 'wallpaper_too_large'); });
      const dropzone = dialog.querySelector<HTMLElement>('.wallpaper-dropzone')!;
      expect(dropzone.dataset.error).toBe('true');
      expect(dialog.querySelector('.wallpaper-modal-error')).toBeNull();
      const emptyAlert = within(dropzone).getByRole('alert');
      expect(emptyAlert.textContent).toBe('Couldn’t import that image. Try again.');

      // Staging via native drop event transitions into cropper and clears the error.
      await act(async () => {
        emit('wallpaper_drop_staged', {
          token: 'wp-drop-1',
          name: 'photos-promise',
          width: 880,
          height: 1168,
          previewDataUrl: 'data:image/jpeg;base64,/9j/4AAQSkZJRg==',
        });
      });
      const stage = dialog.querySelector<HTMLElement>('.wallpaper-crop-stage')!;
      expect(stage).not.toBeNull();
      expect(stage.dataset.error).toBeUndefined();
      expect(dialog.querySelector('.wallpaper-modal-error')).toBeNull();

      // Subsequent invalid drop while in cropper renders unified error inside .wallpaper-crop-stage.
      await act(async () => { emit('wallpaper_drop_error', 'wallpaper_unsupported_format'); });
      expect(stage.dataset.error).toBe('true');
      const stageAlert = within(stage).getByRole('alert');
      expect(stageAlert.textContent).toBe('Couldn’t import that image. Try again.');
      expect(getComputedStyle(stageAlert).pointerEvents).toBe('none');

      // Closing dialog deactivates native drop session.
      fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
      await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
      await waitFor(() => expect(calls('wallpaper_drop_active_set').at(-1)?.[1]).toEqual({ active: false }));

      view.unmount();
    } finally {
      style.remove();
    }
  });

  it('falls back to the previous custom wallpaper when deleting an active wallpaper while others remain', async () => {
    const wp1 = {
      id: 'wp-1',
      name: 'First',
      width: 1120,
      height: 760,
      opacity: 35,
      createdAt: 1,
      thumbUrl: 'nami-media://localhost/wallpaper/wp-1/thumb',
      imageUrl: 'nami-media://localhost/wallpaper/wp-1/image',
    };
    const wp2 = {
      id: 'wp-2',
      name: 'Second',
      width: 1120,
      height: 760,
      opacity: 52,
      createdAt: 2,
      thumbUrl: 'nami-media://localhost/wallpaper/wp-2/thumb',
      imageUrl: 'nami-media://localhost/wallpaper/wp-2/image',
    };
    const wp3 = {
      id: 'wp-3',
      name: 'Third',
      width: 1120,
      height: 760,
      opacity: 68,
      createdAt: 3,
      thumbUrl: 'nami-media://localhost/wallpaper/wp-3/thumb',
      imageUrl: 'nami-media://localhost/wallpaper/wp-3/image',
    };
    bridge.snapshot.wallpapers = [wp1, wp2, wp3];
    bridge.snapshot.activeWallpaperId = wp3.id;
    bridge.snapshot.windowOpacity = wp3.opacity;

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));

    const slider = document.querySelector<HTMLInputElement>('input[type="range"].settings-slider')!;
    const removeBtn = screen.getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Background' });
    expect(document.querySelector('.theme-card-check')).toBeNull();
    expect(slider.value).toBe('68');

    // Deleting index 2 falls back to index 1 (wp2, 52%).
    fireEvent.click(removeBtn);
    await waitFor(() => expect(calls('wallpaper_delete').at(-1)?.[1]).toEqual({ id: 'wp-3' }));
    await waitFor(() => expect(screen.getByRole('radio', { name: 'Second' }).getAttribute('aria-checked')).toBe('true'));
    expect(slider.value).toBe('52');
    expect(removeBtn.disabled).toBe(false);

    // Select index 0 (wp1) and delete it: falls back to remaining wp2 (52%).
    fireEvent.click(screen.getByRole('radio', { name: 'First' }));
    await waitFor(() => expect(screen.getByRole('radio', { name: 'First' }).getAttribute('aria-checked')).toBe('true'));
    expect(slider.value).toBe('35');
    fireEvent.click(removeBtn);
    await waitFor(() => expect(calls('wallpaper_delete').at(-1)?.[1]).toEqual({ id: 'wp-1' }));
    await waitFor(() => expect(screen.getByRole('radio', { name: 'Second' }).getAttribute('aria-checked')).toBe('true'));
    expect(slider.value).toBe('52');
    expect(removeBtn.disabled).toBe(false);

    // Deleting the final custom wallpaper falls back to Lunar.
    fireEvent.click(removeBtn);
    await waitFor(() => expect(calls('wallpaper_delete').at(-1)?.[1]).toEqual({ id: 'wp-2' }));
    await waitFor(() => expect(screen.getByRole('radio', { name: 'Lunar' }).getAttribute('aria-checked')).toBe('true'));
    expect(removeBtn.disabled).toBe(true);
  });

  it('allows up to 12 custom wallpapers before disabling the add button', async () => {
    const makeWallpapers = (count: number) => Array.from({ length: count }, (_, idx) => ({
      id: `wp-${idx + 1}`,
      name: `Wallpaper ${idx + 1}`,
      width: 1120,
      height: 760,
      opacity: 45,
      createdAt: idx + 1,
      thumbUrl: `nami-media://localhost/wallpaper/wp-${idx + 1}/thumb`,
      imageUrl: `nami-media://localhost/wallpaper/wp-${idx + 1}/image`,
    }));

    bridge.snapshot.wallpapers = makeWallpapers(11);
    const view11 = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const addBtn11 = screen.getByRole<HTMLButtonElement>('button', { name: 'Add Background Image' });
    expect(addBtn11.disabled).toBe(false);
    view11.unmount();

    bridge.snapshot.wallpapers = makeWallpapers(12);
    const view12 = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const addBtn12 = screen.getByRole<HTMLButtonElement>('button', { name: 'Add Background Image' });
    expect(addBtn12.disabled).toBe(true);
    view12.unmount();
  });

  it('preserves wallpaper confirm button styles over generic settings-action cascade rules', () => {
    const style = document.createElement('style');
    style.textContent = SETTINGS_CSS;
    document.head.appendChild(style);
    const shell = document.createElement('div');
    shell.className = 'settings-shell';
    const actions = document.createElement('div');
    actions.className = 'settings-dialog-actions';
    const confirmBtn = document.createElement('button');
    confirmBtn.type = 'button';
    confirmBtn.className = 'settings-action wallpaper-confirm-action';
    actions.appendChild(confirmBtn);
    shell.appendChild(actions);
    document.body.appendChild(shell);
    const prevWindow = document.documentElement.dataset.window;
    const prevAppearance = document.documentElement.dataset.appearance;
    document.documentElement.dataset.window = 'settings';
    document.documentElement.dataset.appearance = 'dark';

    try {
      const baseStyle = getComputedStyle(confirmBtn);
      expect(baseStyle.backgroundColor).toBe('rgb(41, 136, 245)');
      expect(baseStyle.color).toBe('rgb(255, 255, 255)');

      confirmBtn.setAttribute('data-hovered', 'true');
      const hoveredStyle = getComputedStyle(confirmBtn);
      expect(hoveredStyle.backgroundColor).toBe('rgb(41, 136, 245)');
      expect(hoveredStyle.filter).toContain('brightness(1.06)');

      confirmBtn.removeAttribute('data-hovered');
      shell.setAttribute('data-window-focused', 'false');
      const unfocusedStyle = getComputedStyle(confirmBtn);
      expect(unfocusedStyle.color).toBe('rgb(255, 255, 255)');

      document.documentElement.dataset.appearance = 'light';
      expect(getComputedStyle(confirmBtn).backgroundColor).toBe('rgb(0, 122, 255)');

      confirmBtn.disabled = true;
      expect(getComputedStyle(confirmBtn).opacity).toBe('0.55');
    } finally {
      if (prevWindow === undefined) delete document.documentElement.dataset.window;
      else document.documentElement.dataset.window = prevWindow;
      if (prevAppearance === undefined) delete document.documentElement.dataset.appearance;
      else document.documentElement.dataset.appearance = prevAppearance;
      shell.remove();
      style.remove();
    }
  });

  it('shows 3-step first-run onboarding with live shortcut conflict setup, permissions, and Windows tray guidance', async () => {
    bridge.snapshot.onboardingCompleted = false;
    bridge.snapshot.accessibility = false;
    bridge.snapshot.screenRecording = false;
    bridge.snapshot.launchAtLogin = false;
    bridge.snapshot.shortcutErrors = ['Alt+KeyA'];
    const style = document.createElement('style');
    style.textContent = SETTINGS_CSS;
    document.head.appendChild(style);
    try {
      const view = await mount('settings');
      const fallback = bridge.invoke.getMockImplementation();
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'onboarding_complete') return Promise.resolve(undefined);
        return fallback ? fallback(name, args) : Promise.resolve(undefined);
      });

      // Step 1: Welcome & core feature overview + conflict dot on Shortcuts step pill.
      expect(screen.getByRole('heading', { name: 'Welcome to Nami' })).toBeTruthy();
      expect(screen.getByText('18 Smart Previews')).toBeTruthy();
      expect(screen.getByRole('button', { name: 'Skip' })).toBeTruthy();
      expect(screen.queryByRole('navigation', { name: 'Settings' })).toBeNull();
      expect(document.querySelector('.onboarding-step-dot')).not.toBeNull();
      await waitFor(() => expect(calls('settings_ready').at(-1)?.[1]).toEqual({ height: 560 }));
      expect(document.querySelector('.settings-content > .settings-page .onboarding-view')).toBeTruthy();

      // Language toggle works on Step 1.
      fireEvent.click(screen.getByRole('button', { name: 'Language' }));
      await waitFor(() => expect(calls('locale_set')).toHaveLength(1));
      await emit('locale_changed', 'en');

      // Step 2: Live editable shortcuts + per-row conflict indicator.
      fireEvent.click(screen.getByRole('button', { name: 'Next' }));
      expect(screen.getByRole('heading', { name: 'Set Up Core Shortcuts' })).toBeTruthy();
      expect(screen.getByRole('alert')).toBeTruthy();
      const screenshotRow = document.querySelector<HTMLElement>('[data-setting-key="onboarding.shortcuts.screenshotTranslation"]')!;
      expect(screenshotRow.querySelector('.settings-recorder-wrap')?.getAttribute('data-conflict')).toBe('true');
      expect(within(screenshotRow).getByText(/Registration failed/i)).toBeTruthy();

      // Re-record conflicting shortcut right inside Onboarding -> conflict clears and green ready bar appears.
      fireEvent.click(within(screenshotRow).getByRole('button', { name: /^Screenshot Translate shortcut:/i }));
      fireEvent.keyDown(window, { code: 'KeyS', key: 's', altKey: true, shiftKey: true });
      await waitFor(() => expect(calls('translation_shortcut_set')).toHaveLength(1));
      await emit('clipboard_binding_changed', {
        binding: bridge.snapshot.clipboardBinding,
        enabled: true,
        shortcutErrors: [],
      });
      await waitFor(() => expect(screen.getByText('All global shortcuts are registered and ready')).toBeTruthy());
      expect(document.querySelector('.onboarding-step-dot')).toBeNull();

      // Step 3: macOS Accessibility + Screen Recording permissions + Launch at Login.
      fireEvent.click(screen.getByRole('button', { name: 'Next' }));
      expect(screen.getByRole('heading', { name: 'System & Startup' })).toBeTruthy();
      const launchToggle = screen.getByRole<HTMLInputElement>('switch', { name: /Launch at Login/i });
      expect(launchToggle.className).toBe('settings-checkbox');
      const descEl = screen.getByText('Required for auto-paste and capturing selected text');
      expect(getComputedStyle(descEl.parentElement!).whiteSpace).toBe('normal');

      const authButtons = screen.getAllByRole('button', { name: 'Authorize' });
      expect(authButtons).toHaveLength(2);
      const accessDescId = authButtons[0].getAttribute('aria-describedby');
      const screenDescId = authButtons[1].getAttribute('aria-describedby');
      expect(document.getElementById(accessDescId!)?.textContent).toBe('Accessibility');
      expect(document.getElementById(screenDescId!)?.textContent).toBe('Screen Recording');

      fireEvent.click(authButtons[0]);
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'accessibility' }));
      fireEvent.click(authButtons[1]);
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'screenRecording' }));
      fireEvent.click(launchToggle);
      await waitFor(() => expect(calls('launch_at_login_set')).toHaveLength(1));

      // Complete onboarding via Open Settings -> reveals Settings tabbar.
      fireEvent.click(screen.getByRole('button', { name: 'Open Settings' }));
      await waitFor(() => expect(calls('onboarding_complete')).toHaveLength(1));
      await emit('onboarding_completed_changed', true);
      await waitFor(() => expect(screen.getByRole('navigation', { name: 'Settings' })).toBeTruthy());
      view.unmount();

      // Windows onboarding hides macOS permissions, shows System Tray guidance on Step 3, sizes to 480px, and renders overlay scrollbar.
      bridge.snapshot.onboardingCompleted = false;
      bridge.snapshot.shortcutErrors = [];
      bridge.snapshot.capabilities = {
        ...bridge.snapshot.capabilities,
        platform: 'windows',
        nativeChrome: false,
        nativeMaterial: false,
        accessibilityPermission: false,
        screenRecordingPermission: false,
      };
      const winView = await mount('settings');
      await waitFor(() => expect(calls('settings_ready').at(-1)?.[1]).toEqual({ height: 480 }));
      const onboardingContent = document.querySelector<HTMLElement>('.settings-content')!;
      Object.defineProperties(onboardingContent, {
        clientHeight: { configurable: true, value: 360 },
        scrollHeight: { configurable: true, value: 520 },
      });
      fireEvent.wheel(onboardingContent, { deltaY: 40 });
      expect(await screen.findByRole('scrollbar', { name: 'Scroll Welcome to Nami' })).toBeTruthy();

      fireEvent.click(screen.getByRole('button', { name: /Setup/i }));
      expect(screen.queryByText('Accessibility')).toBeNull();
      expect(screen.queryByText('Screen Recording')).toBeNull();
      expect(screen.getByText('System Tray Access')).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Get Started' }));
      await waitFor(() => expect(calls('onboarding_complete')).toHaveLength(2));
      winView.unmount();
    } finally {
      style.remove();
    }
  });

  it('handles available update banners for macOS download and Windows auto-install, plus stale tab-switch guard', async () => {
    const fallback = bridge.invoke.getMockImplementation();
    // 1. macOS available update opens GitHub Releases without Homebrew hint.
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'app_update_check') {
        return Promise.resolve({
          status: 'available',
          currentVersion: '1.0.0',
          latestVersion: '1.1.0',
          releaseNotes: 'Bug fixes',
          releaseUrl: 'https://github.com/atheboron/nami/releases/tag/v1.1.0',
          canInstall: false,
        });
      }
      return fallback ? fallback(name, args) : Promise.resolve(undefined);
    });
    const macView = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    const macAbout = screen.getByRole('region', { name: 'About Nami' });
    fireEvent.click(within(macAbout).getByRole('button', { name: 'Check for Updates' }));
    await waitFor(() => expect(within(macAbout).getByText('Version 1.1.0 available')).toBeTruthy());
    expect(within(macAbout).queryByText(/Homebrew/i)).toBeNull();
    fireEvent.click(within(macAbout).getByRole('button', { name: 'Download' }));
    await waitFor(() => expect(calls('settings_open_releases')).toHaveLength(1));
    macView.unmount();

    // 2. Windows autoUpdater available update triggers app_update_install and shows toast on failure.
    bridge.snapshot.capabilities = {
      ...bridge.snapshot.capabilities,
      platform: 'windows',
      autoUpdater: true,
    };
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'app_update_check') {
        return Promise.resolve({
          status: 'available',
          currentVersion: '1.0.0',
          latestVersion: '1.2.0',
          releaseNotes: null,
          releaseUrl: 'https://github.com/atheboron/nami/releases/latest',
          canInstall: true,
        });
      }
      if (name === 'app_update_install') {
        return Promise.reject(new Error('update_install_failed'));
      }
      return fallback ? fallback(name, args) : Promise.resolve(undefined);
    });
    const winView = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    const winAbout = screen.getByRole('region', { name: 'About Nami' });
    fireEvent.click(within(winAbout).getByRole('button', { name: 'Check for Updates' }));
    await waitFor(() => expect(within(winAbout).getByRole('button', { name: 'Update Now' })).toBeTruthy());
    fireEvent.click(within(winAbout).getByRole('button', { name: 'Update Now' }));
    await waitFor(() => expect(calls('app_update_install')).toHaveLength(1));
    await waitFor(() => expect(screen.getByText(/Automatic update failed/i)).toBeTruthy());
    // After auto-install fails, the banner button falls back to manual Download on GitHub Releases.
    const fallbackDownloadBtn = await within(winAbout).findByRole('button', { name: 'Download' });
    fireEvent.click(fallbackDownloadBtn);
    await waitFor(() => expect(calls('settings_open_releases')).toHaveLength(2));

    // Real CSS check: About update primary button retains var(--s-accent) + #fff on :active and :focus-visible.
    const settingsCss = readFileSync('src/settings/settings.css', 'utf8');
    expect(settingsCss).toMatch(/\.settings-shell \.settings-action\.settings-about-update-install:not\(:disabled, \[aria-disabled=true\]\):active\s*\{[^}]*background:\s*var\(--s-accent\)/);
    expect(settingsCss).toMatch(/:where\(:root:not\(\[data-focus-modality=pointer\]\)\)\s+\.settings-shell \.settings-action\.settings-about-update-install:not\(:disabled\):not\(\[aria-disabled=true\]\):focus-visible\s*\{[^}]*background:\s*var\(--s-accent\)/);
    const updateStyle = document.createElement('style');
    updateStyle.textContent = settingsCss;
    document.head.appendChild(updateStyle);
    try {
      const computed = window.getComputedStyle(fallbackDownloadBtn);
      expect(computed.backgroundColor).toBeTruthy();
      expect(computed.color).toBe('rgb(255, 255, 255)');
    } finally {
      updateStyle.remove();
    }

    // 3. Switching away from About while a check is in flight ignores stale failure.
    let rejectPending!: (reason?: unknown) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'app_update_check') {
        return new Promise((_resolve, reject) => { rejectPending = reject; });
      }
      return fallback ? fallback(name, args) : Promise.resolve(undefined);
    });
    winView.unmount();

    const raceView = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    fireEvent.click(screen.getByRole('button', { name: 'Check for Updates' }));
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    rejectPending(new Error('late_network_error'));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(screen.queryByText(/Couldn’t check for updates/i)).toBeNull();
    raceView.unmount();
    if (fallback) bridge.invoke.mockImplementation(fallback);
  });

  it('offers Open Data Folder, two-step Backup & Reset with Cancel, distinct error states, and clears banner on storage_error null', async () => {
    bridge.snapshot.storageError = 'storage_corrupt';
    await mount('settings');
    const fallback = bridge.invoke.getMockImplementation();
    let failOpenDir = true;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'storage_open_data_dir') {
        return failOpenDir ? Promise.reject(new Error('open_failed')) : Promise.resolve(undefined);
      }
      if (name === 'storage_backup_and_reset') {
        return Promise.resolve(undefined);
      }
      return fallback ? fallback(name, args) : Promise.resolve(undefined);
    });

    const alert = screen.getByRole('alert');
    const openBtn = within(alert).getByRole('button', { name: 'Open Data Folder' });
    fireEvent.click(openBtn);
    await waitFor(() => expect(within(alert).getByText(/Couldn’t open the data folder/i)).toBeTruthy());

    failOpenDir = false;
    fireEvent.click(openBtn);
    await waitFor(() => expect(calls('storage_open_data_dir')).toHaveLength(2));

    // Enter confirm state, cancel cleanly, then confirm reset.
    fireEvent.click(within(alert).getByRole('button', { name: 'Backup & Reset' }));
    expect(calls('storage_backup_and_reset')).toHaveLength(0);
    fireEvent.click(within(alert).getByRole('button', { name: 'Cancel' }));
    expect(within(alert).getByRole('button', { name: 'Backup & Reset' })).toBeTruthy();

    fireEvent.click(within(alert).getByRole('button', { name: 'Backup & Reset' }));
    fireEvent.click(within(alert).getByRole('button', { name: 'Confirm Reset' }));
    await waitFor(() => expect(calls('storage_backup_and_reset')).toHaveLength(1));

    // Clearing storage_error hides the alert banner and refreshes snapshot.
    bridge.snapshot.storageError = null;
    await emit('storage_error', null);
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('bypasses unfinished onboarding on initialSettingsPage deep link and live settings_page_requested with revealKey', async () => {
    // 1. Opening Settings via an explicit initialSettingsPage deep link skips onboarding directly.
    bridge.snapshot.onboardingCompleted = false;
    bridge.snapshot.initialSettingsPage = 'storage';
    const directView = await mount('settings');
    expect(screen.queryByRole('heading', { name: 'Welcome to Nami' })).toBeNull();
    expect(screen.getByRole('navigation', { name: 'Settings' })).toBeTruthy();
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
    directView.unmount();

    // 2. Receiving settings_page_requested while onboarding is open switches out and invokes revealSettingKey on mounted DOM.
    bridge.snapshot.onboardingCompleted = false;
    bridge.snapshot.initialSettingsPage = undefined;
    const scrolledKeys: string[] = [];
    const scrollSpy = vi.spyOn(HTMLElement.prototype, 'scrollIntoView').mockImplementation(function (this: HTMLElement) {
      if (this.dataset.settingKey) scrolledKeys.push(this.dataset.settingKey);
    });
    try {
      const liveView = await mount('settings');
      expect(screen.getByRole('heading', { name: 'Welcome to Nami' })).toBeTruthy();

      await emit('settings_page_requested', 'permissions');
      await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: 'General' })).toBeTruthy());
      expect(screen.queryByRole('heading', { name: 'Welcome to Nami' })).toBeNull();
      expect(scrolledKeys).toContain('system.accessibility');
      liveView.unmount();
    } finally {
      scrollSpy.mockRestore();
    }
  });
});
