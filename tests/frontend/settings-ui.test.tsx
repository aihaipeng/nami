// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount } from './harness';

const STYLES_CSS = readFileSync('src/styles.css', 'utf8');
const SETTINGS_CSS = readFileSync('src/settings/settings.css', 'utf8');

describe('Settings', () => {
  it('renders the 7-tab top icon bar, macOS draggable titlebar, keyboard tab cycling, and section structure across all pages', async () => {
    await mount('settings');
    expect(document.querySelector('.settings-sidebar')).toBeNull();
    expect(document.querySelector('.settings-brand')).toBeNull();
    expect(screen.queryByRole('combobox', { name: /Search settings/i })).toBeNull();
    expect(document.querySelector('.settings-titlebar[data-tauri-drag-region]')).not.toBeNull();
    expect(document.querySelector('.settings-titlebar-label')).toBeNull();
    expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Server' }).placeholder).toBe('http://127.0.0.1:7890');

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
      'Proxy',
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
      expect(region.querySelector('.settings-group')).not.toBeNull();
    }

    // Storage tab groups Disk Usage (first), Retention Rules, and Backup & Migration.
    fireEvent.click(within(nav).getByRole('button', { name: 'Storage' }));
    const storageHeadings = Array.from(document.querySelectorAll<HTMLElement>('.settings-content section[aria-labelledby]')).map((sec) => sec.getAttribute('aria-labelledby'));
    expect(storageHeadings).toEqual([
      'clipboard-storage-usage-heading',
      'clipboard-storage-heading',
      'settings-backup',
    ]);
    expect(screen.getByRole('region', { name: 'Disk Usage' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Retention Rules' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Backup & Data Folder' })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Logs' })).toBeNull();

    // About tab renders clean hero mark + Nami (no version badge/tagline) and 3-row info card.
    fireEvent.click(within(nav).getByRole('button', { name: 'About' }));
    expect(document.querySelector('.settings-about-hero')).not.toBeNull();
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
      expect(within(rows[0]).getByRole('button', { name: 'Allow the app to paste automatically, read selected text, and locate the text cursor' })).toBeTruthy();
      const accessibilityBadge = within(rows[0]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')!;
      expect(accessibilityBadge.dataset.state).toBe('granted');
      expect(within(rows[0]).queryByRole('button', { name: 'Request Permission' })).toBeNull();

      expect(within(rows[1]).getByText('Screen Recording')).toBeTruthy();
      expect(within(rows[1]).getByRole('button', { name: 'Allow the app to capture screen regions for Screenshot Translate' })).toBeTruthy();
      expect(within(rows[1]).queryByText('Not Granted')).toBeNull();

      expect(within(rows[2]).getByText('Full Disk Access')).toBeTruthy();
      expect(within(rows[2]).getByRole('button', { name: 'Allow the app to access files and folders protected by macOS' })).toBeTruthy();

      fireEvent.click(within(rows[1]).getByRole('button', { name: 'Request Permission' }));
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'screenRecording' }));
      fireEvent.click(within(rows[2]).getByRole('button', { name: 'Open System Settings' }));
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'fullDiskAccess' }));

      // Polls silently every 2s while an ungranted permission exists, then stops polling once all are granted.
      bridge.snapshot.screenRecording = true;
      bridge.snapshot.fullDiskAccess = true;
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      await waitFor(() => {
        expect(within(rows[1]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
        expect(within(rows[1]).queryByRole('button', { name: 'Request Permission' })).toBeNull();
        expect(within(rows[2]).getByText('Granted').closest<HTMLElement>('.settings-perm-pill')?.dataset.state).toBe('granted');
        expect(within(rows[2]).queryByRole('button', { name: 'Open System Settings' })).toBeNull();
      });

      const snapshotsAfterAllGranted = calls('app_snapshot').length;
      await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
      expect(calls('app_snapshot')).toHaveLength(snapshotsAfterAllGranted);

      // Window focus still triggers an immediate silent refresh.
      fireEvent(window, new FocusEvent('focus'));
      await waitFor(() => expect(calls('app_snapshot')).toHaveLength(snapshotsAfterAllGranted + 1));

      // Legacy routes map seamlessly to the new 7-tab structure.
      await emit('settings_page_requested', 'privacy');
      expect(await screen.findByRole('heading', { level: 1, name: 'Ignore' })).toBeTruthy();
      expect(screen.getByRole('tablist', { name: 'Ignore' })).toBeTruthy();

      await emit('settings_page_requested', 'network');
      expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
      expect(screen.getByRole('region', { name: 'Proxy' })).toBeTruthy();

      await emit('settings_page_requested', 'ignore');
      expect(await screen.findByRole('heading', { level: 1, name: 'Ignore' })).toBeTruthy();

      await emit('settings_page_requested', 'capture');
      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();

      await emit('settings_page_requested', 'interaction');
      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();

      await emit('settings_page_requested', 'storage');
      expect(await screen.findByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();

      await emit('settings_page_requested', 'backup');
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
    const button = screen.getByRole('button', { name: /^Interface Language:/i });
    fireEvent.click(button);
    const options = screen.getByRole('listbox', { name: 'Interface Language' });
    fireEvent.scroll(options);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    fireEvent.scroll(screen.getByRole('region', { name: 'General' }));
    expect(screen.queryByRole('listbox', { name: 'Interface Language' })).toBeNull();
    expect(button.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(button);
  });

  it('restores persisted locale from snapshot, sends locale_set, and guards on storageError', async () => {
    bridge.snapshot.locale = 'zh-CN';
    const view = await mount('settings');
    const picker = screen.getByRole('button', { name: /^界面语言:/i });
    expect(picker.textContent).toContain('简体中文');
    fireEvent.click(picker);
    fireEvent.click(screen.getByRole('option', { name: 'English' }));
    expect(calls('locale_set').at(-1)?.[1]).toEqual({ locale: 'en' });
    await emit('locale_changed', 'en');
    expect(screen.getByRole('button', { name: /^Interface language:/i }).textContent).toContain('English');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    expect(screen.queryByRole('button', { name: /^Interface language:/i })).toBeNull();
  });

  it('places window position in Clipboard Window & Search as first item, persists via window_position_mode_set, and syncs events', async () => {
    bridge.snapshot.windowPositionMode = 'mouse';
    const view = await mount('settings');
    expect(screen.queryByRole('button', { name: /^Window Position:/i })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const windowSearch = screen.getByRole('region', { name: 'Window & Search' });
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

    const picker = screen.getByRole('button', { name: /^Appearance:/i });
    expect(picker.textContent).toContain('Dark');
    expect(document.documentElement.dataset.appearance).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('nebula');

    const swatches = screen.getByRole('radiogroup', { name: 'Theme' });
    const nebulaSwatch = within(swatches).getByRole('radio', { name: 'Nebula' });
    const lunarSwatch = within(swatches).getByRole('radio', { name: 'Lunar' });
    expect(within(swatches).getAllByRole('radio')).toHaveLength(6);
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
    expect(screen.getByRole('button', { name: /^外观:/i })).toBeTruthy();
    expect(screen.getByRole('radiogroup', { name: '主题' })).toBeTruthy();
    expect(screen.getByRole('radio', { name: '星云' })).toBeTruthy();
    expect(screen.getByRole('radio', { name: '月影' })).toBeTruthy();
    expect(screen.getByRole('region', { name: '智能视图' })).toBeTruthy();
    await emit('locale_changed', 'en');

    fireEvent.click(screen.getByRole('button', { name: /^Appearance:/i }));
    expect(screen.getByRole('listbox', { name: 'Appearance' })).toBeTruthy();
    fireEvent.click(screen.getByRole('option', { name: 'Light' }));
    expect(calls('appearance_set').at(-1)?.[1]).toEqual({ mode: 'light' });
    await emit('appearance_changed', 'system');
    expect(screen.getByRole('button', { name: /^Appearance:/i }).textContent).toContain('System');
    expect(document.documentElement.dataset.appearance).toBe('system');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    expect(screen.queryByRole('button', { name: /^Appearance:/i })).toBeNull();
    expect(screen.queryByRole('radiogroup', { name: 'Theme' })).toBeNull();
  });

  it('exports backups, previews and applies merge/replace imports, and handles errors and unsupported hosts under Data', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'backup_export') {
        return { exportedAt: '2026-11-24T10:00:00Z', clipboardCount: 12, imageCount: 2, fileSize: 4096 };
      }
      if (name === 'backup_import_pick') {
        return {
          token: 'tok-backup-1',
          fileName: 'Nami_Backup_2026-11-24.namibak',
          summary: { exportedAt: '2026-11-24T10:00:00Z', clipboardCount: 12, imageCount: 2, fileSize: 4096 },
        };
      }
      if (name === 'backup_import_apply') {
        const { mode } = args as { token: string; mode: 'merge' | 'replace' };
        return { mode, importedClipboard: 10, skippedClipboard: 2, restoredImages: 2 };
      }
      return baseInvoke(name, args);
    });

    const view = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const backupSection = screen.getByRole('region', { name: 'Backup & Data Folder' });

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.click(within(exportDialog).getByRole('button', { name: /Export/ }));
    const exportToast = await screen.findByRole('status');
    expect(exportToast.classList.contains('settings-toast')).toBe(true);
    expect(exportToast.textContent).toContain('Backup exported');
    expect(exportToast.textContent).toContain('12 items');
    expect(exportToast.textContent).toContain('2 images');
    expect(within(backupSection).queryByRole('status')).toBeNull();

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import' }));
    const dialog = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(dialog.textContent).toContain('Nami_Backup_2026-11-24.namibak');
    expect(dialog.textContent).toContain('Merge adds missing items, images, and tags');
    fireEvent.click(within(dialog).getByRole('button', { name: /Merge/ }));
    expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-backup-1', mode: 'merge' });
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent?.includes('Import complete') && node.textContent?.includes('2 duplicates skipped'))).toBe(true));

    bridge.invoke.mockImplementation(async (name: string, args?: unknown) =>
      name === 'backup_import_pick' ? Promise.reject('backup_invalid') : baseInvoke(name, args),
    );
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import' }));
    const errorToast = await screen.findByRole('alert');
    expect(errorToast.classList.contains('settings-toast')).toBe(true);
    expect(errorToast.textContent).toBe('Backup file is invalid or corrupted.');
    expect(within(backupSection).queryByRole('alert')).toBeNull();
    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('button', { name: '导出' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '导入' })).toBeTruthy();
    await emit('locale_changed', 'en');
    view.unmount();

    bridge.snapshot.capabilities.localBackup = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(within(screen.getByRole('region', { name: 'Backup & Data Folder' })).getByRole<HTMLButtonElement>('button', { name: 'Export' }).disabled).toBe(true);
  });

  it('shows specific error messages for backup_export storage failures', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    const cases: Array<[string, string]> = [
      ['storage_corrupt', 'Local clipboard data or images failed verification. Couldn’t complete backup.'],
      ['clipboard_image_missing', 'Some clipboard image files are missing. Couldn’t complete backup.'],
      ['storage_busy', 'Database is busy. Try again shortly.'],
      ['storage_unavailable', 'Couldn’t access storage. Check permissions or disk space.'],
    ];

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const backupSection = screen.getByRole('region', { name: 'Backup & Data Folder' });

    for (const [code, message] of cases) {
      bridge.invoke.mockImplementation(async (name: string, args?: unknown) =>
        name === 'backup_export' ? Promise.reject(code) : baseInvoke(name, args),
      );
      fireEvent.click(within(backupSection).getByRole('button', { name: 'Export' }));
      const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
      fireEvent.click(within(exportDialog).getByRole('button', { name: /Export/ }));
      await waitFor(() => {
        expect(screen.getAllByRole('alert').some((node) => node.textContent === message)).toBe(true);
      });
      fireEvent.click(within(exportDialog).getByRole('button', { name: 'Cancel' }));
      await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Export Backup' })).toBeNull());
    }
  });

  it('supports password-encrypted backup export and encrypted backup unlock/import with retry under Data', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'backup_export') {
        return { exportedAt: '2026-11-24T10:00:00Z', clipboardCount: 8, imageCount: 1, fileSize: 8192 };
      }
      if (name === 'backup_import_pick') {
        return {
          token: 'tok-enc-1',
          fileName: 'Secret_Backup.namibak',
          encrypted: true,
          summary: null,
        };
      }
      if (name === 'backup_import_unlock') {
        const { password } = args as { token: string; password: string };
        if (password !== 'secret-123') throw 'backup_wrong_password';
        return { exportedAt: '2026-11-24T10:00:00Z', clipboardCount: 8, imageCount: 1, fileSize: 8192 };
      }
      if (name === 'backup_import_apply') {
        const { mode } = args as { token: string; mode: 'merge' | 'replace'; password?: string };
        return { mode, importedClipboard: 8, skippedClipboard: 0, restoredImages: 1 };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const backupSection = screen.getByRole('region', { name: 'Backup & Data Folder' });

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    const passwordField = within(exportDialog).getByLabelText('Backup Password');
    fireEvent.change(passwordField, { target: { value: 'secret-123' } });
    const confirmInput = within(exportDialog).getByLabelText('Confirm Password');
    fireEvent.keyDown(passwordField, { key: 'Enter', code: 'Enter' });
    expect(calls('backup_export')).toHaveLength(0);
    fireEvent.change(confirmInput, { target: { value: 'mismatch' } });
    fireEvent.click(within(exportDialog).getByRole('button', { name: /Export/ }));
    expect(confirmInput.getAttribute('aria-invalid')).toBe('true');
    expect(within(exportDialog).queryByRole('alert')).toBeNull();
    expect((await screen.findByRole('alert')).textContent).toBe('Passwords do not match.');
    expect(calls('backup_export')).toHaveLength(0);

    fireEvent.change(confirmInput, { target: { value: 'secret-123' } });
    expect(confirmInput.getAttribute('aria-invalid')).toBeNull();
    fireEvent.click(within(exportDialog).getByRole('button', { name: /Export/ }));
    expect(calls('backup_export').at(-1)?.[1]).toEqual({ password: 'secret-123' });
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent?.includes('Encrypted'))).toBe(true));

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import' }));
    const unlockDialog = await screen.findByRole('dialog', { name: 'Unlock Encrypted Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    const unlockInput = within(unlockDialog).getByLabelText('Backup Password');
    fireEvent.change(unlockInput, { target: { value: 'wrong' } });
    fireEvent.click(within(unlockDialog).getByRole('button', { name: /Unlock/ }));
    await waitFor(() => expect(unlockInput.getAttribute('aria-invalid')).toBe('true'));
    expect(within(unlockDialog).queryByRole('alert')).toBeNull();
    await waitFor(() => expect(screen.getAllByRole('alert').some((node) => node.textContent === 'Incorrect password or corrupted backup file.')).toBe(true));

    fireEvent.change(unlockInput, { target: { value: 'secret-123' } });
    expect(unlockInput.getAttribute('aria-invalid')).toBeNull();
    fireEvent.click(within(unlockDialog).getByRole('button', { name: /Unlock/ }));
    const confirmDialog = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(confirmDialog.textContent).toContain('Secret_Backup.namibak');
    expect(confirmDialog.textContent).toContain('Encrypted');
    fireEvent.click(within(confirmDialog).getByRole('button', { name: 'Replace' }));
    const replaceAlert = await screen.findByRole('alertdialog', { name: 'Replace Existing Data?' });
    expect(calls('backup_import_apply')).toHaveLength(0);
    const replaceBtn = within(replaceAlert).getByRole('button', { name: 'Replace Data' });
    expect(replaceBtn.textContent).toBe('Replace Data');
    expect(replaceBtn.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.click(replaceBtn);
    expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-enc-1', mode: 'replace', password: 'secret-123' });
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent?.includes('Import complete'))).toBe(true));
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

  it('renders single-input centered proxy server row under General and supports atomic scope toggle via htmlFor label (UX-08)', async () => {
    const view = await mount('settings');
    const proxyRegion = screen.getByRole('region', { name: 'Proxy' });
    expect(within(proxyRegion).queryByRole('checkbox', { name: 'Use Custom Proxy' })).toBeNull();
    expect(proxyRegion.querySelectorAll('.settings-group')).toHaveLength(1);

    const addressInput = within(proxyRegion).getByRole<HTMLInputElement>('textbox', { name: 'Server' });
    const label = document.querySelector<HTMLLabelElement>('label[for="network-proxy-address"]');
    expect(label).not.toBeNull();
    expect(label?.textContent).toBe('Server');
    expect(addressInput.disabled).toBe(false);
    expect(addressInput.closest('.settings-proxy-server-row')).not.toBeNull();

    const msCheckbox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' });
    expect(msCheckbox.disabled).toBe(true);
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Google Translate' }).disabled).toBe(true);
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' }).disabled).toBe(true);

    // Entering full URL enables scopes; clicking htmlFor label saves both atomically.
    const msLabel = document.querySelector<HTMLLabelElement>(`label[for="${msCheckbox.id}"]`)!;
    expect(msLabel).not.toBeNull();
    fireEvent.change(addressInput, { target: { value: 'http://127.0.0.1:7890' } });
    expect(msCheckbox.disabled).toBe(false);
    addressInput.focus();
    fireEvent.mouseDown(msLabel);
    fireEvent.blur(addressInput, { relatedTarget: null });
    fireEvent.click(msLabel);

    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(1));
    expect(msCheckbox.checked).toBe(true);
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:7890',
      proxyScopes: { microsoft: true, google: false, linkPreview: false },
    });

    await emit('locale_changed', 'zh-CN');
    expect(screen.getByLabelText('服务器')).toBe(addressInput);
    expect(label?.textContent).toBe('服务器');
    view.unmount();
  });

  it('uses alertdialog for destructive storage cleanup confirmations while backup export/unlock remain dialog (UX-14)', async () => {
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

  it('renders backup, cleanup, and alert SettingsDialogs without keycaps, disables Enter submit, and keeps Escape dismiss under Data', async () => {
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
      if (name === 'backup_export') {
        return { exportedAt: '2026-11-24T10:00:00Z', clipboardCount: 5, imageCount: 0, fileSize: 1024 };
      }
      if (name === 'backup_import_pick') {
        return {
          token: 'tok-kb-import',
          fileName: 'KB_Backup.namibak',
          encrypted: false,
          summary: { exportedAt: '2026-11-24T10:00:00Z', clipboardCount: 5, imageCount: 0, fileSize: 1024 },
        };
      }
      if (name === 'backup_import_apply') {
        const { mode } = args as { token: string; mode: 'merge' | 'replace' };
        return { mode, importedClipboard: 5, skippedClipboard: 0, restoredImages: 0 };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));

    // 1) Cleanup alertdialog renders zero keycaps, focuses Cancel so Enter won't trigger destructive delete, closes on Escape, and submits on click.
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

    // 2) Export Backup dialog renders zero keycaps, ignores Enter, closes on Escape, and submits on click.
    const backupSection = screen.getByRole('region', { name: 'Backup & Data Folder' });
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    expect(exportDialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    const passwordInput = within(exportDialog).getByLabelText('Backup Password');
    expect(document.activeElement).toBe(passwordInput);
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    expect(calls('backup_export')).toHaveLength(0);
    fireEvent.change(passwordInput, { target: { value: 'abc' } });
    const confirmInput = within(exportDialog).getByLabelText('Confirm Password');
    fireEvent.change(confirmInput, { target: { value: 'xyz' } });
    fireEvent.click(within(exportDialog).getByRole('button', { name: 'Export' }));
    expect(confirmInput.getAttribute('aria-invalid')).toBe('true');
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(within(exportDialog).queryByRole('alert')).toBeNull();
    expect(document.activeElement).toBe(confirmInput);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export' }));
    const exportDialog2 = await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.click(within(exportDialog2).getByRole('button', { name: 'Export' }));
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));
    expect(screen.queryByRole('dialog')).toBeNull();

    // 3) Import Backup dialogs render zero keycaps, support Tab + Escape, and refresh disk usage after import.
    const storageInfoBeforeImport = calls('records_storage_info').length;
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import' }));
    const importDialog1 = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(importDialog1.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    expect(document.activeElement).toBe(within(importDialog1).getByRole('button', { name: /Merge/ }));
    fireEvent.keyDown(importDialog1, { key: 'Enter', code: 'Enter' });
    expect(calls('backup_import_apply')).toHaveLength(0);
    await user.tab();
    expect(document.activeElement).toBe(within(importDialog1).getByRole('button', { name: /Cancel/ }));
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('backup_import_apply')).toHaveLength(0);

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import' }));
    const importDialog2 = await screen.findByRole('dialog', { name: 'Import Backup' });
    fireEvent.click(within(importDialog2).getByRole('button', { name: 'Replace' }));
    const replaceConfirm = await screen.findByRole('alertdialog', { name: 'Replace Existing Data?' });
    expect(replaceConfirm.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    expect(document.activeElement).toBe(within(replaceConfirm).getByRole('button', { name: /Cancel/ }));
    fireEvent.click(within(replaceConfirm).getByRole('button', { name: /Replace Data/ }));
    await waitFor(() => expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-kb-import', mode: 'replace' }));
    await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(storageInfoBeforeImport));

    const storageInfoBeforeMerge = calls('records_storage_info').length;
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import' }));
    const importDialog3 = await screen.findByRole('dialog', { name: 'Import Backup' });
    fireEvent.click(within(importDialog3).getByRole('button', { name: /Merge/ }));
    await waitFor(() => expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-kb-import', mode: 'merge' }));
    await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(storageInfoBeforeMerge));
  });

  it('simplifies Storage Retention Rules to Count & Period presets without Clear on Quit, removes Updates, and renders About without button tooltips', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 0, limit: 0 };
      if (name === 'records_cleanup_preview') return { count: 0, token: 't'.repeat(64) };
      if (name === 'storage_location_info') {
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
        };
      }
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
    expect(within(aboutSection).getByText('0.1.0')).toBeTruthy();
    expect(within(aboutSection).queryByRole('button', { name: 'Check for Updates' })).toBeNull();
    expect(within(aboutSection).queryByRole('checkbox', { name: 'Automatic Updates' })).toBeNull();
    expect(within(aboutSection).queryByRole('button', { name: 'Open Log Folder' })).toBeNull();
    expect(within(aboutSection).getByText('https://github.com/aihaipeng/nami')).toBeTruthy();
    expect(within(aboutSection).getByText('Contact')).toBeTruthy();
    expect(within(aboutSection).getByText('aihaipeng2023@gmail.com')).toBeTruthy();

    const openGithubButton = within(aboutSection).getByRole<HTMLButtonElement>('button', { name: 'Open' });
    expect(openGithubButton.disabled).toBe(false);
    expect(openGithubButton.getAttribute('title')).toBeNull();
    fireEvent.click(openGithubButton);
    await waitFor(() => expect(calls('settings_open_github')).toHaveLength(1));

    const sendEmailButton = within(aboutSection).getByRole<HTMLButtonElement>('button', { name: 'Send Email' });
    expect(sendEmailButton.disabled).toBe(false);
    expect(sendEmailButton.getAttribute('title')).toBeNull();
    fireEvent.click(sendEmailButton);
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
    expect(within(zhAbout).getByText('联系反馈')).toBeTruthy();
    expect(within(zhAbout).getByRole<HTMLButtonElement>('button', { name: '打开' })).toBeTruthy();
    expect(within(zhAbout).getByRole<HTMLButtonElement>('button', { name: '发邮件' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '通用' }));
    const zhPerms = screen.getByRole('region', { name: '系统权限' });
    expect(within(zhPerms).getByRole('button', { name: '允许应用执行自动粘贴、读取选中文本及定位输入光标' })).toBeTruthy();
    expect(within(zhPerms).getByRole('button', { name: '允许应用捕获屏幕区域以进行截图翻译' })).toBeTruthy();
    expect(within(zhPerms).getByRole('button', { name: '允许应用读取受 macOS 保护的文件和文件夹' })).toBeTruthy();
    await emit('locale_changed', 'en');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionErr = screen.getByRole('region', { name: 'Retention Rules' });
    expect(within(retentionErr).getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
  });

  it('omits Restore Defaults buttons across all settings pages except Opacity and Ignore Pasteboard Types', async () => {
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

    // Only Ignore -> Pasteboard Types keeps icon-only Restore Default Types (without title tooltip).
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    expect(within(content()).queryByRole('button', { name: /Restore Default/i })).toBeNull();
    fireEvent.click(screen.getByRole('tab', { name: 'Pasteboard Types' }));
    const resetTypes = await screen.findByRole('button', { name: 'Restore default pasteboard types' });
    expect(resetTypes.getAttribute('title')).toBeNull();
    expect(resetTypes.classList.contains('settings-icon-only')).toBe(true);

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

    const languageTrigger = within(startupSection).getByRole('button', { name: /Interface Language/ });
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
    const menuBarToggle = within(menuBarSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show in Menu Bar' });
    const recentCopyToggle = within(menuBarSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show Recent Copy in Menu Bar' });
    expect(menuBarToggle.checked).toBe(true);
    expect(recentCopyToggle.checked).toBe(false);
    expect(recentCopyToggle.disabled).toBe(false);

    fireEvent.click(recentCopyToggle);
    await waitFor(() => expect(recentCopyToggle.checked).toBe(true));
    expect(calls('show_recent_copy_in_menu_bar_set').at(-1)?.[1]).toEqual({ enabled: true });

    fireEvent.click(menuBarToggle);
    await waitFor(() => expect(menuBarToggle.checked).toBe(false));
    expect(calls('show_in_menu_bar_set').at(-1)?.[1]).toEqual({ visible: false });
    expect(recentCopyToggle.disabled).toBe(true);
    expect(recentCopyToggle.checked).toBe(true);
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(within(menuBarSection).queryByRole('alert')).toBeNull();

    await emit('locale_changed', 'zh-CN');
    const zhMenuBarSection = screen.getByRole('region', { name: '菜单栏' });
    const zhToggle = within(zhMenuBarSection).getByRole<HTMLInputElement>('checkbox', { name: '在菜单栏显示' });
    const zhRecentToggle = within(zhMenuBarSection).getByRole<HTMLInputElement>('checkbox', { name: '在菜单栏显示最近拷贝' });
    expect(zhToggle.checked).toBe(false);
    expect(zhRecentToggle.disabled).toBe(true);
    fireEvent.click(zhToggle);
    await waitFor(() => expect(zhToggle.checked).toBe(true));
    expect(zhRecentToggle.disabled).toBe(false);
    expect(calls('show_in_menu_bar_set').at(-1)?.[1]).toEqual({ visible: true });
    await emit('locale_changed', 'en');

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'show_in_menu_bar_set' ? Promise.reject(new Error('tray_visibility_failed')) : baseInvoke(name, args)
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

    // Dirty proxy input captures Escape to revert draft without closing window.
    const addressInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Server' });
    addressInput.focus();
    fireEvent.change(addressInput, { target: { value: '127.0.0.1:7890' } });
    fireEvent.keyDown(addressInput, { key: 'Escape', code: 'Escape' });
    expect(addressInput.value).toBe('');
    expect(bridge.close).not.toHaveBeenCalled();

    // Bare Escape outside inputs/dialogs closes the settings window.
    addressInput.blur();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(bridge.close).toHaveBeenCalledTimes(1);
  });

  it('stacks multiple settings toasts downward, auto-dismisses after 3s, caps queue length, and clears on tab switch', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'launch_at_login_set') return Promise.reject(new Error('launch_failed'));
      if (name === 'show_in_menu_bar_set') return Promise.reject(new Error('menu_failed'));
      if (name === 'proxy_detect_system') return Promise.resolve(null);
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
      fireEvent.click(screen.getByRole('button', { name: 'Import from System' }));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(1);
      expect(document.querySelector<HTMLElement>('.settings-toast')?.textContent).toBe('No system proxy detected.');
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

  it('formats shortcut registration error tokens and adapts fallback hint when menu bar icon is hidden', async () => {
    bridge.snapshot.shortcutErrors = ['control+Backquote'];
    bridge.snapshot.showInMenuBar = true;
    const view = await mount('settings');
    expect(screen.getByRole('alert').textContent).toBe('Shortcut registration failed (⌃`). Open the window from the menu bar.');
    view.unmount();

    bridge.snapshot.showInMenuBar = false;
    await mount('settings');
    expect(screen.getByRole('alert').textContent).toBe('Shortcut registration failed (⌃`). Reopen Nami to access Settings.');
  });

  it('flushes pending General Proxy edits when switching tabs and omits In-App Reference from Clipboard', async () => {
    const user = userEvent.setup();
    await mount('settings');

    const proxyInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Server' });
    fireEvent.change(proxyInput, { target: { value: 'http://127.0.0.1:8899' } });
    await user.click(screen.getByRole('button', { name: 'Clipboard' }));
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({ proxyUrl: 'http://127.0.0.1:8899' }));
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
    const langBtn = screen.getByRole('button', { name: 'Interface Language: English' });
    fireEvent.click(langBtn);
    const listbox = await screen.findByRole('listbox', { name: 'Interface Language' });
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
    const proxyTipBtn = screen.getByRole('button', { name: /Supports http:\/\/, https:\/\/, and socks5:\/\//i });
    fireEvent.mouseEnter(proxyTipBtn);
    const tip = await screen.findByRole('tooltip');
    expect(tip.textContent).toMatch(/socks5:\/\//i);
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

  it('enforces real-CSS cascade and layout invariants across top tabbar, flat switches, borderless buttons, proxy 3-col grid, Smart Views checkboxes, and dialogs', async () => {
    expect(SETTINGS_CSS).not.toMatch(/:hover\b/);
    const style = document.createElement('style');
    style.textContent = `${STYLES_CSS}\n${SETTINGS_CSS}`;
    document.head.appendChild(style);
    try {
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => {
        if (name === 'clipboard_options_get') {
          return Promise.resolve({
            excludedApps: [],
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
      expect(getComputedStyle(tabbar).paddingLeft).toBe('12px');
      expect(getComputedStyle(tabbar).paddingRight).toBe('12px');
      const tabBtn = tabbar.querySelector<HTMLElement>('.settings-tab-btn')!;
      expect(getComputedStyle(tabBtn).paddingLeft).toBe('2px');
      expect(getComputedStyle(tabBtn).paddingRight).toBe('2px');
      const totalProbe = document.createElement('span');
      totalProbe.className = 'storage-usage-total';
      document.querySelector('.settings-shell')!.appendChild(totalProbe);
      expect(getComputedStyle(totalProbe).whiteSpace).toBe('nowrap');
      totalProbe.remove();

      const checkbox = document.querySelector<HTMLInputElement>('.settings-checkbox')!;
      expect(getComputedStyle(checkbox).width).toBe('34px');
      expect(getComputedStyle(checkbox).height).toBe('16px');

      const proxyRow = document.querySelector<HTMLElement>('.settings-proxy-server-row')!;
      expect(getComputedStyle(proxyRow).display).toBe('grid');

      const groupCard = document.querySelector<HTMLElement>('.settings-group')!;
      expect(getComputedStyle(groupCard).borderTopWidth).toBe('0px');
      const proxyInput = document.querySelector<HTMLInputElement>('#network-proxy-address')!;
      expect(getComputedStyle(proxyInput).borderTopWidth).toBe('0px');
      const grantedPill = document.querySelector<HTMLElement>('.settings-perm-pill[data-state="granted"]')!;
      expect(getComputedStyle(grantedPill).borderTopWidth).toBe('0px');
      const requestPill = document.querySelector<HTMLElement>('.settings-perm-pill.settings-perm-action')!;
      expect(getComputedStyle(requestPill).borderTopWidth).toBe('0px');

      // Borderless transparent-at-rest buttons highlight only via [data-hovered="true"] without background transition.
      const importBtn = document.querySelector<HTMLButtonElement>('#network-proxy-import-system')!;
      expect(getComputedStyle(importBtn).backgroundColor).toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      expect(getComputedStyle(importBtn).transitionProperty).not.toMatch(/background/);
      importBtn.dataset.hovered = 'true';
      expect(getComputedStyle(importBtn).backgroundColor || getComputedStyle(importBtn).background).toBeTruthy();
      delete importBtn.dataset.hovered;

      const langTrigger = screen.getByRole('button', { name: /^Interface Language:/ });
      expect(getComputedStyle(langTrigger).minHeight).toBe('25px');
      expect(getComputedStyle(langTrigger).marginInlineEnd).toBe('-8px');
      expect(getComputedStyle(langTrigger).backgroundColor).toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      langTrigger.dataset.hovered = 'true';
      const hoveredBg = getComputedStyle(langTrigger).backgroundColor || getComputedStyle(langTrigger).background;
      expect(hoveredBg).toBeTruthy();
      expect(hoveredBg).not.toMatch(/^(transparent|rgba\(0, 0, 0, 0\))$/);
      delete langTrigger.dataset.hovered;

      // Label/button hitboxes must not stretch across empty middle whitespace or proxy PopUp dropdowns.
      const launchFieldMain = screen.getByText('Launch at Login').closest<HTMLElement>('.settings-field-main')!;
      expect(getComputedStyle(launchFieldMain).alignItems).toBe('flex-start');
      fireEvent.click(screen.getByText('Interface Language'));
      expect(screen.queryByRole('listbox')).toBeNull();
      const launchBox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
      expect(launchBox.checked).toBe(true);
      fireEvent.click(screen.getByText('Launch at Login'));
      await waitFor(() => expect(launchBox.checked).toBe(false));

      // Smart Views sub-checkbox sizing and non-stretched group/subrow hitboxes under Appearance.
      fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
      const appearanceRow = document.querySelector<HTMLElement>('.settings-appearance-inline-row')!;
      const appearanceRowStyle = getComputedStyle(appearanceRow);
      expect(appearanceRowStyle.display).toBe('grid');
      expect(appearanceRowStyle.gridTemplateColumns).toBe('minmax(max-content, 1fr) auto minmax(max-content, 1fr)');
      expect(appearanceRow.querySelector('.appearance-theme-lead')).toBeNull();
      expect(appearanceRow.querySelector('.appearance-inline-controls')).toBeNull();
      expect(appearanceRow.querySelector('.appearance-inline-sep')).toBeNull();
      const appearanceDots = appearanceRow.querySelector<HTMLElement>('.appearance-theme-dots')!;
      expect(appearanceDots.parentElement).toBe(appearanceRow);
      expect(getComputedStyle(appearanceDots).columnGap || getComputedStyle(appearanceDots).gap).toBe('16px');
      expect(getComputedStyle(appearanceDots).justifySelf).toBe('center');
      const appearanceDropdown = document.getElementById('interface-appearance') as HTMLButtonElement;
      expect(appearanceDropdown.parentElement).toBe(appearanceRow);
      expect(getComputedStyle(appearanceDropdown).justifySelf).toBe('end');
      expect(getComputedStyle(appearanceDropdown).marginInlineEnd).toBe('-8px');
      const unselectedDot = appearanceRow.querySelector<HTMLButtonElement>('.appearance-theme-dot[aria-checked="false"]')!;
      expect(getComputedStyle(unselectedDot).boxShadow).not.toContain('3px');
      expect(getComputedStyle(document.documentElement).getPropertyValue('--s-swatch-border').trim()).toBe('rgb(255 255 255 / 18%)');
      document.documentElement.dataset.appearance = 'light';
      expect(getComputedStyle(document.documentElement).getPropertyValue('--s-swatch-border').trim()).toBe('rgb(0 0 0 / 12%)');
      document.documentElement.dataset.appearance = 'dark';

      // Light-system default segmented active button uses light shadow (not dark 0.28 override).
      document.documentElement.dataset.appearance = 'system';
      const segProbe = document.createElement('button');
      segProbe.className = 'settings-segmented-btn';
      segProbe.setAttribute('aria-selected', 'true');
      document.body.appendChild(segProbe);
      try {
        const segShadow = getComputedStyle(segProbe).boxShadow;
        expect(segShadow).toContain('rgba(0, 0, 0, 0.1)');
        expect(segShadow).not.toContain('rgba(0, 0, 0, 0.28)');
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

      // Ignore segmented control & buttons are borderless, and click-to-edit trigger stays content-sized.
      fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
      const ignoreTabs = await screen.findByRole('tablist', { name: 'Ignore' });
      expect(getComputedStyle(ignoreTabs).borderTopWidth).toBe('0px');
      fireEvent.click(within(ignoreTabs).getByRole('tab', { name: 'Pasteboard Types' }));
      const editRuleBtn = await screen.findByRole('button', { name: 'Edit com.agilebits.onepassword' });
      expect(getComputedStyle(editRuleBtn).flexGrow).toBe('0');

      // Storage Disk Usage bar height (12px), pre-line help tooltip, and 3-column location rows.
      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      const usageBar = document.querySelector<HTMLElement>('.storage-usage-bar')!;
      expect(getComputedStyle(usageBar).height).toBe('12px');
      const usageTipBtn = within(screen.getByRole('region', { name: 'Disk Usage' })).getByRole('button', { name: /Text: plain\/rich text/ });
      fireEvent.mouseEnter(usageTipBtn);
      const usageTooltip = await screen.findByRole('tooltip');
      expect(getComputedStyle(usageTooltip).whiteSpace).toBe('pre-line');
      fireEvent.keyDown(document, { key: 'Escape' });

      // About 3-column rows and blue icon button.
      fireEvent.click(screen.getByRole('button', { name: 'About' }));
      const githubIconBtn = document.querySelector<HTMLButtonElement>('.settings-about-icon-btn')!;
      expect(getComputedStyle(githubIconBtn).color).toBe('rgb(76, 162, 255)');

      // Dialog padding and heading alignment under Storage -> Export Backup (matches nami-ui-standards).
      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      fireEvent.click(screen.getByRole('button', { name: 'Export' }));
      const dialog = await screen.findByRole('dialog', { name: 'Export Backup' });
      expect(getComputedStyle(dialog).padding).toBe('14px 16px');
      expect(getComputedStyle(dialog).borderTopWidth).toBe('0px');
      const heading = dialog.querySelector('h3')!;
      expect(getComputedStyle(heading).display).toBe('flex');
      expect(getComputedStyle(heading).alignItems).toBe('center');
      expect(getComputedStyle(heading).gap).toBe('7px');
      expect(dialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
      fireEvent.keyDown(window, { key: 'Escape' });
      await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

      // Cleanup option checkbox layout under real CSS when protected items exist.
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
      fireEvent.click(screen.getByRole('button', { name: 'General' }));
      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      const cleanTextBtn = await within(screen.getByRole('region', { name: 'Disk Usage' })).findByRole<HTMLButtonElement>('button', { name: 'Clean Up Text' });
      await waitFor(() => expect(cleanTextBtn.disabled).toBe(false));
      fireEvent.click(cleanTextBtn);
      const cleanupDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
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
      expect(getComputedStyle(control).width).toBe('188px');
      expect(getComputedStyle(control).justifySelf).toBe('center');
      expect(getComputedStyle(slider).width).toBe('144px');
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
});
