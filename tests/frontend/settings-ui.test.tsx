// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount } from './harness';

describe('Settings', () => {
  it('hides duplicate page titles across all six pages, leads with section headings, omits sidebar title text, provides top drag strips, and renders sidebar version footer', async () => {
    await mount('settings');
    expect(document.querySelector('.settings-brand')).toBeNull();
    expect(document.querySelector('.settings-sidebar-drag[data-tauri-drag-region]')).not.toBeNull();
    expect(document.querySelector('.settings-content-drag[data-tauri-drag-region]')).not.toBeNull();
    expect(document.querySelector('.settings-sidebar-footer')?.textContent).toBe('Nami 0.1.0');
    expect(screen.queryByRole('button', { name: 'Network' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Privacy' })).toBeNull();
    expect(screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)).toEqual([
      'App',
      'Appearance',
      'System Permissions',
    ]);
    expect(document.querySelectorAll('.settings-nav-divider[role="separator"]')).toHaveLength(2);
    for (const page of ['General', 'Clipboard', 'Smart Views', 'Capture Rules', 'Storage', 'Translation', 'Shortcuts', 'Advanced', 'About']) {
      fireEvent.click(screen.getByRole('button', { name: page }));
      const region = screen.getByRole('region', { name: page });
      const title = within(region).getByRole('heading', { level: 1 });
      expect(title.classList.contains('sr-only')).toBe(true);
      expect(region.querySelector('.settings-page-heading')).toBeNull();
      expect(within(region).getAllByRole('heading', { level: 2 }).length).toBeGreaterThan(0);
      expect(region.querySelector('.settings-group')).not.toBeNull();
    }
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.getByRole('region', { name: 'Retention Rules' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Usage & Cleanup' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Backup & Data Folder' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    expect(screen.getByRole('region', { name: 'Proxy' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Diagnostics' })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Backup & Data Folder' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    expect(screen.getByRole('region', { name: 'About Nami' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(document.querySelector<HTMLElement>('.settings-sidebar-footer')!);
    expect(screen.getByRole('heading', { level: 1, name: 'About' })).toBeTruthy();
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
      expect(within(rows[0]).getByText('Allow the app to paste automatically, read selected text, and locate the text cursor')).toBeTruthy();
      expect(within(rows[0]).queryByText('Recommended')).toBeNull();
      const accessibilityBadge = within(rows[0]).getByText('Granted');
      expect(accessibilityBadge.dataset.state).toBe('granted');
      expect(within(rows[0]).queryByRole('button', { name: 'Request Permission' })).toBeNull();
      expect(within(rows[1]).getByText('Screen Recording')).toBeTruthy();
      expect(within(rows[1]).queryByText('Optional')).toBeNull();
      expect(within(rows[1]).getByText('Allow the app to capture screen regions for Screenshot Translate')).toBeTruthy();
      const screenRecordingBadge = within(rows[1]).getByText('Not Granted');
      expect(screenRecordingBadge.dataset.state).toBeUndefined();
      expect(within(rows[2]).getByText('Full Disk Access')).toBeTruthy();
      expect(within(rows[2]).getByText('Allow the app to access files and folders protected by macOS')).toBeTruthy();
      const fullDiskAccessBadge = within(rows[2]).getByText('Not Granted');
      expect(fullDiskAccessBadge.dataset.state).toBeUndefined();

      fireEvent.click(within(rows[1]).getByRole('button', { name: 'Request Permission' }));
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'screenRecording' }));
      fireEvent.click(within(rows[2]).getByRole('button', { name: 'Open Settings' }));
      await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'fullDiskAccess' }));

      // Polls silently every 2s while an ungranted permission exists, then stops polling once all are granted.
      bridge.snapshot.screenRecording = true;
      bridge.snapshot.fullDiskAccess = true;
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      await waitFor(() => {
        const grantedBadge = within(rows[1]).getByText('Granted');
        expect(grantedBadge.dataset.state).toBe('granted');
        expect(within(rows[1]).queryByRole('button', { name: 'Request Permission' })).toBeNull();
        expect(within(rows[2]).getByText('Granted').dataset.state).toBe('granted');
        expect(within(rows[2]).queryByRole('button', { name: 'Open Settings' })).toBeNull();
      });

      const snapshotsAfterAllGranted = calls('app_snapshot').length;
      await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
      expect(calls('app_snapshot')).toHaveLength(snapshotsAfterAllGranted);

      // Window focus still triggers an immediate silent refresh.
      fireEvent(window, new FocusEvent('focus'));
      await waitFor(() => expect(calls('app_snapshot')).toHaveLength(snapshotsAfterAllGranted + 1));

      await emit('settings_page_requested', 'privacy');
      expect(await screen.findByRole('heading', { level: 1, name: 'Capture Rules' })).toBeTruthy();
      expect(screen.getByRole('region', { name: 'Ignore Rules' })).toBeTruthy();

      await emit('settings_page_requested', 'network');
      expect(await screen.findByRole('heading', { level: 1, name: 'Advanced' })).toBeTruthy();

      await emit('settings_page_requested', 'ignore');
      expect(await screen.findByRole('heading', { level: 1, name: 'Capture Rules' })).toBeTruthy();

      await emit('settings_page_requested', 'storage');
      expect(await screen.findByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();

      await emit('settings_page_requested', 'backup');
      expect(await screen.findByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();

      await emit('settings_page_requested', 'about');
      expect(await screen.findByRole('heading', { level: 1, name: 'About' })).toBeTruthy();

      await emit('settings_page_requested', 'permissions');
      expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    ['Quick Translate', 'translation_shortcut_set'],
    ['Open Clipboard History', 'clipboard_shortcut_set'],
  ])('explains why Command-W cannot replace the %s shortcut (%s)', async (label, command) => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    // Clear existing binding via trash button moves focus onto the Add Shortcut recorder button.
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

  it('persists theme palette and appearance mode, syncs document attributes on events, and guards on storageError', async () => {
    bridge.snapshot.appearance = 'dark';
    bridge.snapshot.theme = 'nebula';
    const view = await mount('settings');
    const picker = screen.getByRole('button', { name: /^Appearance:/i });
    expect(picker.textContent).toContain('Dark');
    expect(screen.getByText('Theme')).toBeTruthy();
    expect(document.documentElement.dataset.appearance).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('nebula');

    const swatches = screen.getByRole('radiogroup', { name: 'Color Theme' });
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

    await emit('locale_changed', 'zh-CN');
    expect(screen.getByText('主题')).toBeTruthy();
    expect(screen.getByRole('button', { name: /^外观:/i })).toBeTruthy();
    expect(screen.getByRole('radiogroup', { name: '配色方案' })).toBeTruthy();
    expect(screen.getByRole('radio', { name: '星云' })).toBeTruthy();
    expect(screen.getByRole('radio', { name: '月影' })).toBeTruthy();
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
    expect(screen.queryByRole('button', { name: /^Appearance:/i })).toBeNull();
    expect(screen.queryByRole('radiogroup', { name: 'Color Theme' })).toBeNull();
  });

  it('exports backups, previews and applies merge/replace imports, and handles errors and unsupported hosts', async () => {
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

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export…' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.click(within(exportDialog).getByRole('button', { name: /Export/ }));
    const exportToast = await screen.findByRole('status');
    expect(exportToast.classList.contains('settings-toast')).toBe(true);
    expect(exportToast.textContent).toContain('Backup exported');
    expect(exportToast.textContent).toContain('12 items');
    expect(exportToast.textContent).toContain('2 images');
    expect(within(backupSection).queryByRole('status')).toBeNull();

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import…' }));
    const dialog = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(dialog.textContent).toContain('Nami_Backup_2026-11-24.namibak');
    expect(dialog.textContent).toContain('Merge adds missing items, images, and tags');
    fireEvent.click(within(dialog).getByRole('button', { name: /Merge/ }));
    expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-backup-1', mode: 'merge' });
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent?.includes('Import complete') && node.textContent?.includes('2 duplicates skipped'))).toBe(true));

    // Invalid backup error surfaces in floating toast without inline card alerts.
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) =>
      name === 'backup_import_pick' ? Promise.reject('backup_invalid') : baseInvoke(name, args),
    );
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import…' }));
    const errorToast = await screen.findByRole('alert');
    expect(errorToast.classList.contains('settings-toast')).toBe(true);
    expect(errorToast.textContent).toBe('Backup file is invalid or corrupted.');
    expect(within(backupSection).queryByRole('alert')).toBeNull();
    view.unmount();

    // Unsupported platform disables backup actions cleanly.
    bridge.snapshot.capabilities.localBackup = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(within(screen.getByRole('region', { name: 'Backup & Data Folder' })).getByRole<HTMLButtonElement>('button', { name: 'Export…' }).disabled).toBe(true);
  });

  it('supports password-encrypted backup export and encrypted backup unlock/import with retry', async () => {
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

    // Export with password: Enter on password input advances focus to confirm input; mismatch shows red border + toast.
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export…' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    const passwordField = within(exportDialog).getByLabelText('Backup Password');
    fireEvent.change(passwordField, { target: { value: 'secret-123' } });
    const confirmInput = within(exportDialog).getByLabelText('Confirm Password');
    fireEvent.keyDown(passwordField, { key: 'Enter', code: 'Enter' });
    expect(document.activeElement).toBe(confirmInput);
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

    // Import encrypted backup prompts for password, handles wrong password with red border + floating toast, then requires confirmation before Replace.
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import…' }));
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

  it('validates, steps with arrow keys, saves, and flushes clipboard thumbnail height in Clipboard settings', async () => {
    const view = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const input = await screen.findByLabelText('Thumbnail Height') as HTMLInputElement;
    expect(input.value).toBe('50');

    // Out-of-range and non-numeric drafts mark invalid, do not save, and revert on blur.
    fireEvent.change(input, { target: { value: '31' } });
    expect(input.getAttribute('aria-invalid')).toBe('true');
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(calls('records_image_height_set')).toHaveLength(0);
    fireEvent.blur(input);
    expect(input.value).toBe('50');
    expect(input.getAttribute('aria-invalid')).toBeNull();

    fireEvent.change(input, { target: { value: '201' } });
    expect(input.getAttribute('aria-invalid')).toBe('true');
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(input.value).toBe('50');

    // Plain Arrow keys step by 1 clamped to 32..200; Shift+Arrow does not step by 10.
    fireEvent.keyDown(input, { key: 'ArrowUp', shiftKey: true });
    expect(input.value).toBe('50');
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    expect(input.value).toBe('51');
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    expect(input.value).toBe('52');
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    expect(input.value).toBe('51');
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() => expect(calls('records_image_height_set').at(-1)?.[1]).toEqual({ height: 51 }));
    expect(input.value).toBe('51');

    // Pending valid draft flushes before closing Settings window.
    fireEvent.change(input, { target: { value: '140' } });
    await emit('settings_before_close', null);
    await waitFor(() => expect(calls('records_image_height_set').at(-1)?.[1]).toEqual({ height: 140 }));
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: true }));

    // Clamping at lower and upper bounds works on ArrowUp/ArrowDown with explicit range hint.
    fireEvent.change(input, { target: { value: '32' } });
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    expect(input.value).toBe('32');
    fireEvent.change(input, { target: { value: '200' } });
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    expect(input.value).toBe('200');
    expect(input.getAttribute('aria-description')).toBe('32–200 px');
    fireEvent.keyDown(input, { key: 'Escape' });
    view.unmount();

    // Unavailable storage hides the input.
    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByLabelText('Thumbnail Height')).toBeNull();
  });

  it('marks invalid Thumbnail Height with red border only and silently restores previous saved value on blur (UX-06)', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const input = await screen.findByLabelText('Thumbnail Height') as HTMLInputElement;

    // Invalid input marks aria-invalid for red border without inserting any inline alert or status note.
    fireEvent.change(input, { target: { value: '31' } });
    expect(input.getAttribute('aria-invalid')).toBe('true');
    expect(input.getAttribute('aria-describedby')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();

    // Blurring invalid input silently restores saved value and clears red border with no notice.
    fireEvent.blur(input);
    expect(input.value).toBe('50');
    expect(input.getAttribute('aria-invalid')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();

    // Verify the same silent restore behavior in zh-CN.
    await emit('locale_changed', 'zh-CN');
    const zhInput = screen.getByLabelText('缩略图高度') as HTMLInputElement;
    fireEvent.change(zhInput, { target: { value: '201' } });
    expect(zhInput.getAttribute('aria-invalid')).toBe('true');
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.blur(zhInput);
    expect(zhInput.value).toBe('50');
    expect(zhInput.getAttribute('aria-invalid')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('keeps persistent labels and supports unified single-card proxy controls in Advanced settings (UX-08)', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const proxyRegion = screen.getByRole('region', { name: 'Proxy' });
    expect(within(proxyRegion).queryByRole('checkbox', { name: 'Use Custom Proxy' })).toBeNull();
    expect(proxyRegion.querySelectorAll('.settings-group')).toHaveLength(1);
    const hostInput = screen.getByLabelText<HTMLInputElement>('Proxy Host');
    const portInput = screen.getByLabelText<HTMLInputElement>('Proxy Port');
    const label = document.querySelector<HTMLLabelElement>('label[for="network-proxy-host"]');
    expect(label).not.toBeNull();
    expect(label?.textContent).toBe('Server');
    expect(hostInput.disabled).toBe(false);
    expect(hostInput.id).toBe('network-proxy-host');
    expect(portInput.id).toBe('network-proxy-port');
    expect(hostInput.closest('.settings-subrow')).toBeNull();
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' }).disabled).toBe(true);
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Google Translate' }).disabled).toBe(true);
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' }).disabled).toBe(true);

    // Pasting a full URL populates protocol, host, and port while keeping the Server label visible and enabling scopes.
    fireEvent.change(hostInput, { target: { value: 'socks5://127.0.0.1:1082' } });
    expect(screen.getByRole('button', { name: 'Proxy Protocol: SOCKS5' })).toBeTruthy();
    expect(hostInput.value).toBe('127.0.0.1');
    expect(portInput.value).toBe('1082');
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' }).disabled).toBe(false);
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Google Translate' }).disabled).toBe(false);
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' }).disabled).toBe(false);
    expect(label?.isConnected).toBe(true);
    expect(label?.textContent).toBe('Server');

    await emit('locale_changed', 'zh-CN');
    expect(screen.getByLabelText('代理主机')).toBe(hostInput);
    expect(screen.getByLabelText('代理端口')).toBe(portInput);
    expect(label?.textContent).toBe('服务器');
  });

  it('moves focus to the new page h1 heading on user-initiated sidebar navigation (UX-22)', async () => {
    const user = userEvent.setup();
    await mount('settings');

    // Initial render does not steal focus onto the heading.
    const initialHeading = screen.getByRole('heading', { level: 1, name: 'General' });
    expect(initialHeading.getAttribute('tabindex')).toBe('-1');
    expect(document.activeElement).not.toBe(initialHeading);

    // User click on sidebar button focuses the new section h1 heading.
    await user.click(screen.getByRole('button', { name: 'Translation' }));
    const translationHeading = screen.getByRole('heading', { level: 1, name: 'Translation' });
    expect(translationHeading.getAttribute('tabindex')).toBe('-1');
    expect(document.activeElement).toBe(translationHeading);

    // Keyboard activation (Enter) on sidebar button also focuses the new section h1 heading.
    const clipboardNav = screen.getByRole('button', { name: 'Clipboard' });
    clipboardNav.focus();
    await user.keyboard('{Enter}');
    const clipboardHeading = screen.getByRole('heading', { level: 1, name: 'Clipboard' });
    expect(clipboardHeading.getAttribute('tabindex')).toBe('-1');
    expect(document.activeElement).toBe(clipboardHeading);

    // Clicking the already-active sidebar page does not re-focus the heading.
    const languageNav = screen.getByRole('button', { name: 'Clipboard' });
    languageNav.focus();
    fireEvent.click(languageNav);
    expect(document.activeElement).toBe(languageNav);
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

  it('supports end-to-end keyboard flows across backup, cleanup, and alert SettingsDialogs', async () => {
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
        const { mode } = args as { mode: 'merge' | 'replace' };
        return { mode, importedClipboard: 5, skippedClipboard: 0, restoredImages: 0 };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));

    // 1) Tag Cleanup: switch to By Status -> open Tags dialog -> focuses first enabled checkbox -> Space selects -> bare Enter on checkbox does not trigger destructive delete -> Enter on Clean Up applies.
    fireEvent.click(screen.getByRole('button', { name: 'Storage breakdown view: Overview' }));
    fireEvent.click(screen.getByRole('option', { name: 'By Status' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Clean Up Tags' }));
    const bookmarkDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Tagged Items?' });
    const workBox = within(bookmarkDialog).getByRole<HTMLInputElement>('checkbox', { name: /Work/ });
    expect(document.activeElement).toBe(workBox);
    await user.keyboard(' ');
    expect(workBox.checked).toBe(true);
    await user.keyboard('{Enter}');
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);
    const cleanupSubmit = within(bookmarkDialog).getByRole('button', { name: /Clean Up/ });
    cleanupSubmit.focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // 2) Export Backup: focuses password input, mismatch refocuses confirm input, Escape closes, direct Enter exports.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const backupSection = screen.getByRole('region', { name: 'Backup & Data Folder' });
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export…' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    const passwordInput = within(exportDialog).getByLabelText('Backup Password');
    expect(document.activeElement).toBe(passwordInput);
    fireEvent.change(passwordInput, { target: { value: 'abc' } });
    const confirmInput = within(exportDialog).getByLabelText('Confirm Password');
    fireEvent.change(confirmInput, { target: { value: 'xyz' } });
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    expect(confirmInput.getAttribute('aria-invalid')).toBe('true');
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(within(exportDialog).queryByRole('alert')).toBeNull();
    expect(document.activeElement).toBe(confirmInput);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export…' }));
    await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));
    expect(screen.queryByRole('dialog')).toBeNull();

    // 3) Import Backup: focuses Merge, Tab wraps to Cancel (Enter cancels), reopen + Shift+Tab to Replace + Enter opens safe confirmation alertdialog, reopen + direct Enter merges.
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import…' }));
    const importDialog1 = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(document.activeElement).toBe(within(importDialog1).getByRole('button', { name: /Merge/ }));
    await user.tab();
    expect(document.activeElement).toBe(within(importDialog1).getByRole('button', { name: /Cancel/ }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('backup_import_apply')).toHaveLength(0);

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import…' }));
    const importDialog2 = await screen.findByRole('dialog', { name: 'Import Backup' });
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(within(importDialog2).getByRole('button', { name: 'Replace' }));
    await user.keyboard('{Enter}');
    const replaceConfirm = await screen.findByRole('alertdialog', { name: 'Replace Existing Data?' });
    expect(document.activeElement).toBe(within(replaceConfirm).getByRole('button', { name: /Cancel/ }));
    await user.tab();
    expect(document.activeElement).toBe(within(replaceConfirm).getByRole('button', { name: /Replace Data/ }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-kb-import', mode: 'replace' }));

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import…' }));
    const importDialog3 = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(document.activeElement).toBe(within(importDialog3).getByRole('button', { name: /Merge/ }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-kb-import', mode: 'merge' }));
  });

  it('places clear-on-quit under Storage Retention Rules, removes Updates section, and renders About with GitHub opener', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 0, limit: 500 };
      if (name === 'records_cleanup_preview') return { count: 0, token: 't'.repeat(64) };
      return baseInvoke(name, args);
    });
    const view = await mount('settings');
    const appSection = screen.getByRole('region', { name: 'App' });
    expect(within(appSection).queryByRole('checkbox', { name: 'Clear History on Quit' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Updates' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    const aboutSection = screen.getByRole('region', { name: 'About Nami' });
    expect(within(aboutSection).getByText('Nami 0.1.0')).toBeTruthy();
    expect(within(aboutSection).queryByRole('button', { name: 'Check for Updates' })).toBeNull();
    expect(within(aboutSection).queryByRole('checkbox', { name: 'Automatic Updates' })).toBeNull();
    expect(within(aboutSection).getByText('https://github.com/aihaipeng/nami')).toBeTruthy();
    const openGithubButton = within(aboutSection).getByRole<HTMLButtonElement>('button', { name: 'Open' });
    expect(openGithubButton.disabled).toBe(false);
    fireEvent.click(openGithubButton);
    await waitFor(() => expect(calls('settings_open_github')).toHaveLength(1));

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    const clearOnQuitToggle = within(retention).getByRole<HTMLInputElement>('checkbox', { name: 'Clear History on Quit' });
    expect(clearOnQuitToggle.checked).toBe(false);

    fireEvent.click(clearOnQuitToggle);
    await waitFor(() => expect(clearOnQuitToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ clearOnQuit: true });

    // Restore Defaults in Retention Rules resets clearOnQuit back to false.
    const resetRetentionBtn = within(retention).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    await waitFor(() => expect(resetRetentionBtn.disabled).toBe(false));
    fireEvent.click(resetRetentionBtn);
    await waitFor(() => expect(clearOnQuitToggle.checked).toBe(false));

    // Verify synchronized zh-CN copy.
    await emit('locale_changed', 'zh-CN');
    expect(within(screen.getByRole('region', { name: '保留规则' })).getByRole<HTMLInputElement>('checkbox', { name: '退出时清理历史' }).checked).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: '关于' }));
    const zhAbout = screen.getByRole('region', { name: '关于 Nami' });
    expect(within(zhAbout).getByText('Nami 0.1.0')).toBeTruthy();
    expect(within(zhAbout).queryByRole('button', { name: '检查更新' })).toBeNull();
    expect(within(zhAbout).queryByRole('checkbox', { name: '自动更新' })).toBeNull();
    expect(within(zhAbout).getByRole<HTMLButtonElement>('button', { name: '打开' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '通用' }));
    const zhPerms = screen.getByRole('region', { name: '系统权限' });
    expect(within(zhPerms).getByText('允许应用执行自动粘贴、读取选中文本及定位输入光标')).toBeTruthy();
    expect(within(zhPerms).getByText('允许应用捕获屏幕区域以进行截图翻译')).toBeTruthy();
    expect(within(zhPerms).getByText('允许应用读取受 macOS 保护的文件和文件夹')).toBeTruthy();
    await emit('locale_changed', 'en');
    view.unmount();

    // When storageError is set, clear-on-quit under Storage -> Retention Rules reports Storage unavailable.
    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionErr = screen.getByRole('region', { name: 'Retention Rules' });
    expect(within(retentionErr).queryByRole('checkbox', { name: 'Clear History on Quit' })).toBeNull();
    expect(within(retentionErr).getByText('Storage unavailable')).toBeTruthy();
  });

  it('focuses sidebar search with Cmd/Ctrl+F, guards against IME/dialogs/ShortcutCapture, and jumps to and highlights settings across languages', async () => {
    const user = userEvent.setup();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const view = await mount('settings');
      const searchInput = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (⌘F)' });

      // IME composing or keyCode 229 must not hijack Cmd+F.
      fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true, isComposing: true });
      expect(document.activeElement).not.toBe(searchInput);
      fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true, keyCode: 229 });
      expect(document.activeElement).not.toBe(searchInput);

      // Cmd+F focuses and selects the sidebar search input.
      fireEvent.change(searchInput, { target: { value: 'theme' } });
      searchInput.blur();
      const cmdF = new KeyboardEvent('keydown', { key: 'f', code: 'KeyF', metaKey: true, bubbles: true, cancelable: true });
      window.dispatchEvent(cmdF);
      expect(cmdF.defaultPrevented).toBe(true);
      expect(document.activeElement).toBe(searchInput);
      expect(searchInput.selectionStart).toBe(0);
      expect(searchInput.selectionEnd).toBe('theme'.length);

      // Clear button clears query and returns focus to search input.
      fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
      expect(searchInput.value).toBe('');
      expect(document.activeElement).toBe(searchInput);
      expect(screen.queryByRole('listbox', { name: 'Search results' })).toBeNull();

      // Empty match displays localized empty state.
      fireEvent.change(searchInput, { target: { value: 'zzzznonexistent' } });
      expect(screen.getByRole('status').textContent).toBe('No matching settings');

      // Keyboard navigation (ArrowDown / ArrowUp / Enter) jumps across pages, focuses control, and highlights for 2000ms.
      fireEvent.change(searchInput, { target: { value: 'show whitespace' } });
      expect(screen.queryByRole('navigation', { name: 'Settings' })).toBeNull();
      const resultsBox = screen.getByRole('listbox', { name: 'Search results' });
      const options = within(resultsBox).getAllByRole('option');
      expect(options[0].textContent).toBe('Clipboard');
      expect(options[1].getAttribute('aria-selected')).toBe('true');
      fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });

      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();
      const highlightedRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.showInvisibleCharacters"]')!;
      expect(highlightedRow).toBeTruthy();
      expect(highlightedRow.dataset.searchHighlight).toBe('true');
      await act(async () => { await vi.advanceTimersByTimeAsync(1900); });
      expect(highlightedRow.dataset.searchHighlight).toBe('true');
      await act(async () => { await vi.advanceTimersByTimeAsync(100); });
      expect(highlightedRow.dataset.searchHighlight).toBeUndefined();

      // Searching for Preview Delay directly highlights and focuses its independent row even when Auto-open Preview is off.
      const prevInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'clipboard_options_get'
        ? Promise.resolve({
          excludedApps: [], ignoredPasteboardTypes: [], ignoredRegexps: [], ignoreSecrets: false,
          pasteAsPlainText: false, hoverPreviewEnabled: false, hoverPreviewDelayMs: 1000,
          linkPreviewEnabled: true, maxTextSizeMb: 16, maxImageSizeMb: 64,
        }) : prevInvoke(name, args));
      fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
      await user.click(screen.getByRole('button', { name: 'General' }));
      fireEvent.change(searchInput, { target: { value: 'preview delay' } });
      fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });
      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();
      const delayInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
      expect(delayInput.disabled).toBe(false);
      const delayRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.previewDelay"]')!;
      expect(delayRow.dataset.searchHighlight).toBe('true');
      expect(delayRow.querySelector<HTMLElement>('.settings-field')?.dataset.dimmed).toBe('true');
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(delayRow.dataset.searchHighlight).toBeUndefined();
      bridge.invoke.mockImplementation(prevInvoke);

      // Clicking a result in zh-CN switches page and focuses interactive control.
      await emit('locale_changed', 'zh-CN');
      fireEvent.change(searchInput, { target: { value: '自定义代理' } });
      const zhOption = within(screen.getByRole('listbox', { name: '搜索结果' })).getByRole('option', { name: /服务器/ });
      fireEvent.click(zhOption);
      expect(await screen.findByRole('heading', { level: 1, name: '高级' })).toBeTruthy();
      expect(document.activeElement).toBe(screen.getByRole('button', { name: /代理协议/ }));
      await emit('locale_changed', 'en');

      // Search finds system.fullDiskAccess in both English and zh-CN.
      fireEvent.change(searchInput, { target: { value: 'full disk access' } });
      expect(within(screen.getByRole('listbox', { name: 'Search results' })).getByRole('option', { name: /Full Disk Access/ })).toBeTruthy();
      await emit('locale_changed', 'zh-CN');
      fireEvent.change(searchInput, { target: { value: '完全磁盘访问' } });
      expect(within(screen.getByRole('listbox', { name: '搜索结果' })).getByRole('option', { name: /完全磁盘访问权限/ })).toBeTruthy();
      await emit('locale_changed', 'en');
      fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));

      // Escape inside search input clears query.
      fireEvent.keyDown(searchInput, { key: 'Escape', code: 'Escape' });
      expect(searchInput.value).toBe('');

      // Open dialog blocks Cmd+F from stealing focus.
      await user.click(screen.getByRole('button', { name: 'Storage' }));
      fireEvent.click(screen.getByRole('button', { name: 'Export…' }));
      await screen.findByRole('dialog');
      const blockedByDialog = new KeyboardEvent('keydown', { key: 'f', code: 'KeyF', metaKey: true, bubbles: true, cancelable: true });
      window.dispatchEvent(blockedByDialog);
      expect(document.activeElement).not.toBe(searchInput);
      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      expect(screen.queryByRole('dialog')).toBeNull();

      // Active ShortcutCapture blocks Cmd+F from stealing focus.
      await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
      fireEvent.click(screen.getByRole('button', { name: 'Clear Quick Translate shortcut' }));
      const quickRecorder = await screen.findByRole('button', { name: 'Quick Translate shortcut' });
      fireEvent.click(quickRecorder);
      expect(document.querySelector('[data-recording]')).toBeTruthy();
      fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true });
      expect(document.activeElement).not.toBe(searchInput);
      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      view.unmount();

      // Non-macOS uses Ctrl+F instead of Cmd+F.
      bridge.snapshot.capabilities.platform = 'windows';
      await mount('settings');
      const winSearch = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (Ctrl+F)' });
      fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true });
      expect(document.activeElement).not.toBe(winSearch);
      fireEvent.keyDown(window, { key: 'f', code: 'KeyF', ctrlKey: true });
      expect(document.activeElement).toBe(winSearch);
    } finally {
      vi.useRealTimers();
    }
  });

  it('omits Restore Defaults buttons from simple and protected settings pages while keeping existing local resets', async () => {
    await mount('settings');

    // General sections (App, Appearance, System Permissions) do not expose Restore Defaults.
    expect(within(screen.getByRole('region', { name: 'App' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Appearance' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'System Permissions' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    // Advanced, Storage backup, and About sections do not expose Restore Defaults.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    expect(within(screen.getByRole('region', { name: 'Proxy' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Diagnostics' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(within(screen.getByRole('region', { name: 'Backup & Data Folder' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    expect(within(screen.getByRole('region', { name: 'About Nami' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    // Translation Service & Languages does not expose Restore Defaults.
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(within(screen.getByRole('region', { name: 'Service & Languages' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Shortcuts' })).toBeNull();

    // Shortcuts exposes Restore Default Shortcuts only on the Global section (all other sections are read-only).
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(screen.getAllByRole('button', { name: 'Restore Default Shortcuts' })).toHaveLength(1);

    // Capture Rules Ignore Rules never exposes section-level Restore Defaults.
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    expect(within(screen.getByRole('region', { name: 'Ignore Rules' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
  });

  it('defaults interface language to English without Follow system and toggles Show in Menu Bar under General App', async () => {
    const view = await mount('settings');
    const appSection = screen.getByRole('region', { name: 'App' });

    // Interface Language defaults to English and only offers English / 简体中文.
    const languageTrigger = within(appSection).getByRole('button', { name: /Interface Language/ });
    expect(languageTrigger.textContent).toContain('English');
    fireEvent.click(languageTrigger);
    const languageOptions = screen.getAllByRole('option').map((option) => option.textContent);
    expect(languageOptions).toEqual(['English', '简体中文']);
    expect(languageOptions.some((text) => /Follow system|跟随系统/.test(text ?? ''))).toBe(false);
    fireEvent.click(screen.getByRole('option', { name: '简体中文' }));
    await waitFor(() => expect(calls('locale_set').at(-1)?.[1]).toEqual({ locale: 'zh-CN' }));

    // Show in Menu Bar defaults to on, toggles immediately without confirmation modal or extra hint text.
    const menuBarToggle = within(appSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show in Menu Bar' });
    expect(menuBarToggle.checked).toBe(true);
    fireEvent.click(menuBarToggle);
    await waitFor(() => expect(menuBarToggle.checked).toBe(false));
    expect(calls('show_in_menu_bar_set').at(-1)?.[1]).toEqual({ visible: false });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(within(appSection).queryByRole('alert')).toBeNull();

    // Synchronized zh-CN copy.
    await emit('locale_changed', 'zh-CN');
    const zhToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: '在菜单栏显示' });
    expect(zhToggle.checked).toBe(false);
    fireEvent.click(zhToggle);
    await waitFor(() => expect(zhToggle.checked).toBe(true));
    expect(calls('show_in_menu_bar_set').at(-1)?.[1]).toEqual({ visible: true });
    await emit('locale_changed', 'en');

    // Surfaces floating toast when saving Show in Menu Bar fails (no inline error row).
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'show_in_menu_bar_set' ? Promise.reject(new Error('tray_visibility_failed')) : baseInvoke(name, args)
    ));
    fireEvent.click(within(appSection).getByRole('checkbox', { name: 'Show in Menu Bar' }));
    const menuBarAlert = await screen.findByRole('alert');
    expect(menuBarAlert.classList.contains('settings-toast')).toBe(true);
    expect(within(appSection).queryByRole('alert')).toBeNull();
    bridge.invoke.mockImplementation(baseInvoke);
    view.unmount();

    // Platform capability gate takes precedence when menuBarToggle is unavailable.
    bridge.snapshot.capabilities.menuBarToggle = false;
    const viewUnsupported = await mount('settings');
    const unsupportedApp = screen.getByRole('region', { name: 'App' });
    expect(within(unsupportedApp).queryByRole('checkbox', { name: 'Show in Menu Bar' })).toBeNull();
    expect(within(unsupportedApp).getByText('Not available on this platform yet')).toBeTruthy();
    viewUnsupported.unmount();

    // Storage unavailable gate when database failed to open on a supported platform.
    bridge.snapshot.capabilities.menuBarToggle = true;
    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    const storageErrApp = screen.getByRole('region', { name: 'App' });
    expect(within(storageErrApp).queryByRole('checkbox', { name: 'Show in Menu Bar' })).toBeNull();
    expect(within(storageErrApp).getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
  });

  it('isolates settings window theme scope, omits back/forward buttons, supports scroll header title, delayed search hotkeys, Escape close, unfocused state, and shortcut warning indicators', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      bridge.snapshot.shortcutErrors = ['global_register_failed'];
      await mount('settings');

      // Window isolation attribute is attached on documentElement for settings palette locking.
      expect(document.documentElement.dataset.window).toBe('settings');

      // Back/forward header buttons are removed.
      expect(document.querySelector('.settings-header-nav')).toBeNull();
      expect(screen.queryByRole('button', { name: 'Back' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Forward' })).toBeNull();

      // Sidebar displays decorative warning icon + accessible aria-describedby on Shortcuts when shortcutErrors is non-empty.
      const shortcutsNav = screen.getByRole('button', { name: 'Shortcuts' });
      const warningIcon = shortcutsNav.querySelector('.settings-nav-warning');
      expect(warningIcon).not.toBeNull();
      expect(warningIcon?.getAttribute('aria-hidden')).toBe('true');
      const descId = shortcutsNav.getAttribute('aria-describedby');
      expect(descId).toBeTruthy();
      expect(document.getElementById(descId!)?.textContent).toContain('Shortcut registration failed');

      fireEvent.click(shortcutsNav);
      expect(await screen.findByRole('heading', { level: 1, name: 'Shortcuts' })).toBeTruthy();
      expect(document.querySelector('.settings-warning-banner[role="alert"]')).not.toBeNull();

      fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
      expect(await screen.findByRole('heading', { level: 1, name: 'Translation' })).toBeTruthy();

      // Header title stays visible even on un-scrolled short pages while scroll updates data-scrolled state.
      const content = document.querySelector<HTMLElement>('.settings-content')!;
      const headerTitle = document.querySelector<HTMLElement>('.settings-header-title')!;
      expect(headerTitle.dataset.visible).toBe('true');
      expect(headerTitle.dataset.scrolled).toBe('false');
      expect(headerTitle.textContent).toBe('Translation');
      Object.defineProperty(content, 'scrollTop', { configurable: true, value: 48 });
      fireEvent.scroll(content);
      expect(headerTitle.dataset.visible).toBe('true');
      expect(headerTitle.dataset.scrolled).toBe('true');

      // Window blur/focus toggles unfocused state attribute.
      const shell = document.querySelector<HTMLElement>('.settings-shell')!;
      fireEvent(window, new FocusEvent('blur'));
      expect(shell.dataset.windowFocused).toBe('false');
      fireEvent(window, new FocusEvent('focus'));
      expect(shell.dataset.windowFocused).toBe('true');

      // Search replaces sidebar nav with tree groups (Page -> Section -> Items), omits Cmd+digit hotkeys, and navigates with Home/End/Arrow/Enter.
      const searchInput = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (⌘F)' });
      fireEvent.change(searchInput, { target: { value: 'Storage' } });
      expect(screen.queryByRole('navigation', { name: 'Settings' })).toBeNull();
      expect(document.querySelector('.settings-search-hotkey')).toBeNull();
      expect(document.querySelector('.settings-search-group')).not.toBeNull();
      expect(document.querySelector('.settings-search-section-title')).not.toBeNull();

      // Cmd+1 does not jump; Home/End/ArrowDown/ArrowUp + Enter selects the target item.
      fireEvent.keyDown(window, { key: '1', code: 'Digit1', metaKey: true });
      expect(screen.getByRole('heading', { level: 1, name: 'Translation' })).toBeTruthy();

      const searchOptions = within(screen.getByRole('listbox', { name: 'Search results' })).getAllByRole('option');
      fireEvent.keyDown(searchInput, { key: 'End', code: 'End' });
      expect(searchOptions[0].getAttribute('aria-selected')).toBe('true');
      fireEvent.keyDown(searchInput, { key: 'Home', code: 'Home' });
      expect(searchOptions[0].getAttribute('aria-selected')).toBe('true');
      fireEvent.keyDown(searchInput, { key: 'ArrowDown', code: 'ArrowDown' });
      fireEvent.keyDown(searchInput, { key: 'ArrowUp', code: 'ArrowUp' });
      fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });
      expect(await screen.findByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();

      // Escape clears search first without closing window; second Escape with empty search closes window.
      expect(bridge.close).not.toHaveBeenCalled();
      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      expect(searchInput.value).toBe('');
      expect(bridge.close).not.toHaveBeenCalled();

      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      expect(bridge.close).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('stacks multiple settings toasts downward, auto-dismisses after 3s, caps queue length, and clears on sidebar switch', async () => {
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
      const menuToggle = screen.getByRole('checkbox', { name: 'Show in Menu Bar' });

      // Trigger three toasts sequentially on the same page; they stack downward in insertion order.
      fireEvent.click(launchToggle);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      fireEvent.click(menuToggle);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      fireEvent.click(launchToggle);
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });

      const stacked = Array.from(document.querySelectorAll<HTMLElement>('.settings-toast'));
      expect(stacked).toHaveLength(3);
      expect(stacked[0].dataset.tone).toBe('error');

      // Queue stays capped at 5 when more toasts arrive rapidly.
      for (let i = 0; i < 4; i += 1) {
        fireEvent.click(launchToggle);
        await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      }
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(5);

      // Switching sidebar page clears all active toasts immediately.
      fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(0);

      // A toast stays visible for 3000ms, enters exiting state, and is removed after 160ms exit animation.
      fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
      fireEvent.click(screen.getByRole('button', { name: 'Import from System' }));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(document.querySelectorAll('.settings-toast')).toHaveLength(1);
      expect(document.querySelector<HTMLElement>('.settings-toast')?.textContent).toBe('No system proxy detected');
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

  it('jumps directly to System & Network proxy row on search Enter, moves focus to port on colon key, and surfaces toast when ignore rules are full', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({ excludedApps: [], ignoredPasteboardTypes: [], ignoredRegexps: [], ignoreSecrets: false, pasteAsPlainText: false });
      }
      if (name === 'clipboard_ignored_regex_add') return Promise.reject('clipboard_exclusions_full');
      return baseInvoke(name, args);
    });

    await mount('settings');
    const searchInput = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (⌘F)' });
    fireEvent.change(searchInput, { target: { value: 'custom proxy' } });
    fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });

    const proxyRow = document.querySelector<HTMLElement>('[data-setting-key="system.proxyServer"]')!;
    expect(proxyRow.dataset.searchHighlight).toBe('true');

    const hostInput = screen.getByLabelText<HTMLInputElement>('Proxy Host');
    const portInput = screen.getByLabelText<HTMLInputElement>('Proxy Port');
    hostInput.focus();
    fireEvent.change(hostInput, { target: { value: '127.0.0.1' } });
    fireEvent.keyDown(hostInput, { key: ':' });
    expect(document.activeElement).toBe(portInput);
    expect(hostInput.value).toBe('127.0.0.1');

    // Ignore rules full surfaces an explicit floating toast instead of silent red border only.
    fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const addRegex = await screen.findByRole<HTMLButtonElement>('button', { name: 'Add Text Regex' });
    await waitFor(() => expect(addRegex.disabled).toBe(false));
    fireEvent.click(addRegex);
    const regexInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Text Regex' });
    fireEvent.change(regexInput, { target: { value: '^secret-' } });
    fireEvent.submit(regexInput.closest('form')!);
    expect((await screen.findByRole('alert')).textContent).toBe('Ignore rule limit reached');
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
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('alert').textContent).toBe('Shortcut registration failed (⌃`). Open the window from the menu bar.');
    view.unmount();

    bridge.snapshot.showInMenuBar = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('alert').textContent).toBe('Shortcut registration failed (⌃`). Reopen Nami to access Settings.');
  });

  it('flushes pending Clipboard edits when switching sidebar pages or jumping via Search', async () => {
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByRole('tablist', { name: 'Clipboard settings sections' })).toBeNull();

    // Edit Thumbnail Height without blurring, then switch to Capture Rules -> flushes before switching.
    const heightInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Thumbnail Height' });
    fireEvent.change(heightInput, { target: { value: '88' } });
    await user.click(screen.getByRole('button', { name: 'Capture Rules' }));
    await waitFor(() => expect(calls('records_image_height_set').at(-1)?.[1]).toEqual({ height: 88 }));
    expect(screen.getByRole('region', { name: 'Capture' })).toBeTruthy();

    await user.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getByRole('region', { name: 'Display & Preview' })).toBeTruthy();

    // Jumping via Sidebar Search to Capture Rules also flushes pending edits first.
    const heightAfterReturn = screen.getByRole<HTMLInputElement>('textbox', { name: 'Thumbnail Height' });
    fireEvent.change(heightAfterReturn, { target: { value: '92' } });
    const searchInput = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (⌘F)' });
    fireEvent.change(searchInput, { target: { value: 'Ignore Sensitive Credentials' } });
    fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('records_image_height_set').at(-1)?.[1]).toEqual({ height: 92 }));
    expect(await screen.findByRole('region', { name: 'Ignore Rules' })).toBeTruthy();
  });

  it('collapses Shortcuts In-App Reference by default, toggles groups, and auto-expands matched group from search', async () => {
    const user = userEvent.setup();
    await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('group', { name: 'Clipboard' })).toBeNull();

    const clipboardToggle = screen.getByRole('button', { name: 'Clipboard15' });
    expect(clipboardToggle.getAttribute('aria-expanded')).toBe('false');
    await user.click(clipboardToggle);
    expect(clipboardToggle.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByRole('group', { name: 'Clipboard' })).toBeTruthy();

    // Jumping from search to Window shortcut auto-expands the Window disclosure group.
    const searchInput = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (⌘F)' });
    fireEvent.change(searchInput, { target: { value: 'Hide Window' } });
    fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });
    const windowGroup = await within(screen.getByRole('region', { name: 'In-App Reference' })).findByRole('group', { name: 'Window' });
    const closeRow = windowGroup.querySelector<HTMLElement>('[data-setting-key="shortcuts.closeWindow"]')!;
    expect(closeRow.dataset.searchHighlight).toBe('true');
  });

  it('filters hidden platform/permission items dynamically in Search, shows matchHint, and scopes Escape between dirty proxy input and search clear', async () => {
    bridge.snapshot.accessibility = true;
    bridge.snapshot.screenRecording = true;
    bridge.snapshot.translationPreferences.engine = 'edge';
    bridge.snapshot.capabilities.platform = 'windows';
    const view = await mount('settings');
    const searchInput = screen.getByRole<HTMLInputElement>('combobox', { name: 'Search settings (Ctrl+F)' });

    // Granted permissions hide translation.* permission warning rows while keeping system.* rows.
    fireEvent.change(searchInput, { target: { value: 'Screen Recording' } });
    const screenRecordingOpts = within(screen.getByRole('listbox', { name: 'Search results' }))
      .getAllByRole('option')
      .map((el) => el.textContent);
    expect(screenRecordingOpts).toEqual(['General', 'Screen Recording']);

    // Non-Apple engine hides Apple Offline Languages from search.
    fireEvent.change(searchInput, { target: { value: 'Offline Languages' } });
    expect(screen.getByRole('status').textContent).toBe('No matching settings');

    // Non-macOS hides macOS-only Quick Paste Top 10 shortcut from search.
    fireEvent.change(searchInput, { target: { value: 'Quick Paste Top 10' } });
    expect(screen.getByRole('status').textContent).toBe('No matching settings');

    // Non-title match surfaces subtle matchHint text.
    fireEvent.change(searchInput, { target: { value: 'socks5' } });
    const hint = document.querySelector('.settings-search-result-hint');
    expect(hint?.textContent).toBe('socks5');

    // Escape from a non-dirty focused control clears active search instead of requiring searchInput focus.
    const launchToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
    launchToggle.focus();
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(searchInput.value).toBe('');
    expect(bridge.close).not.toHaveBeenCalled();

    // Dirty Proxy input captures Escape to revert its draft without clearing an active search query.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    fireEvent.change(searchInput, { target: { value: 'proxy' } });
    const hostInput = screen.getByLabelText<HTMLInputElement>('Proxy Host');
    hostInput.focus();
    fireEvent.change(hostInput, { target: { value: '127.0.0.1' } });
    fireEvent.keyDown(hostInput, { key: 'Escape', code: 'Escape' });
    expect(hostInput.value).toBe('');
    expect(searchInput.value).toBe('proxy');
    view.unmount();
  });

  it('toggles proxy scope via its associated htmlFor label while editing server fields without blur race', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'proxy_probe') return Promise.resolve({ ok: true, latencyMs: 12 });
      return baseInvoke(name, args);
    });
    const view = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));

    const hostInput = screen.getByLabelText<HTMLInputElement>('Proxy Host');
    const portInput = screen.getByLabelText<HTMLInputElement>('Proxy Port');
    const msCheckbox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' });
    const msLabel = document.querySelector<HTMLLabelElement>(`label[for="${msCheckbox.id}"]`)!;
    expect(msLabel).not.toBeNull();

    fireEvent.change(hostInput, { target: { value: '127.0.0.1' } });
    fireEvent.change(portInput, { target: { value: '7890' } });
    portInput.focus();
    fireEvent.mouseDown(msLabel);
    fireEvent.blur(portInput, { relatedTarget: null });
    fireEvent.click(msLabel);

    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(1));
    expect(msCheckbox.checked).toBe(true);
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:7890',
      proxyScopes: { microsoft: true, google: false, linkPreview: false },
    });
    view.unmount();
  });

  it('routes Settings command errors to toast, shows theme name, supports Home/End dropdown navigation, and exposes switch aria-describedby (Batch 4)', async () => {
    bridge.snapshot.translationPreferences.shortcuts.openTranslation = { code: 'KeyT', modifiers: ['meta', 'shift'] };
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'locale_set') return Promise.reject('save_failed');
      if (name === 'translation_shortcuts_restore') return Promise.resolve(undefined);
      return baseInvoke(name, args);
    });
    const view = await mount('settings');

    // Theme swatch shows active preset label beside the swatches.
    expect(document.querySelector('.settings-theme-name')?.textContent).toBe('Lunar');
    fireEvent.click(screen.getByRole('radio', { name: 'Sakura' }));
    await waitFor(() => expect(document.querySelector('.settings-theme-name')?.textContent).toBe('Sakura'));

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

    // Auto Fallback switch links its subtitle via aria-describedby.
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    const autoFallback = await screen.findByRole('checkbox', { name: 'Auto Fallback' });
    expect(document.getElementById(autoFallback.getAttribute('aria-describedby') ?? '')?.textContent)
      .toContain('Switches service when the current one fails or doesn’t support a language');

    // Shortcuts Restore Defaults emits success toast.
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    fireEvent.click(screen.getByRole('button', { name: 'Restore Default Shortcuts' }));
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent === 'Defaults restored')).toBe(true));

    // Proxy Server field shows reset hint when valid.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    expect(screen.getByText('Changing the server turns off the scopes below')).toBeTruthy();

    view.unmount();
  });
});
