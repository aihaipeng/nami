// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount } from './harness';

describe('Settings', () => {
  it('hides duplicate page titles across all seven pages, leads with section headings, and renders sidebar version footer', async () => {
    await mount('settings');
    expect(document.querySelector('.settings-sidebar-footer')?.textContent).toBe('Nami 0.1.0');
    for (const page of ['General', 'Clipboard', 'Translation', 'Shortcuts', 'Privacy', 'Network', 'Storage']) {
      fireEvent.click(screen.getByRole('button', { name: page }));
      const region = screen.getByRole('region', { name: page });
      const title = within(region).getByRole('heading', { level: 1 });
      expect(title.classList.contains('sr-only')).toBe(true);
      expect(region.querySelector('.settings-page-heading')).toBeNull();
      expect(within(region).getAllByRole('heading', { level: 2 }).length).toBeGreaterThan(0);
      expect(region.querySelector('.settings-group')).not.toBeNull();
    }
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    expect(screen.queryByRole('region', { name: 'Network & Data' })).toBeNull();
  });

  it.each([
    ['Quick Translate', 'translation_shortcut_set'],
    ['Delete', 'clipboard_record_shortcut_set'],
    ['Open Clipboard History', 'clipboard_shortcut_set'],
  ])('explains why Command-W cannot replace the %s shortcut (%s)', async (label, command) => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const recorder = screen.getByRole('button', { name: `${label} shortcut` });
    const previous = recorder.textContent;
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name, args) => name === command
      ? Promise.reject('shortcut_reserved_close_window') : invoke(name, args));

    fireEvent.click(recorder);
    expect(screen.queryByRole('button', { name: 'Choose Keys' })).toBeNull();
    fireEvent.keyDown(recorder, { key: 'w', code: 'KeyW', metaKey: true });

    expect(await screen.findByText('⌘W is reserved for closing the current window.')).toBeTruthy();
    expect(calls(command)).toHaveLength(1);
    expect(calls(command)[0][1]).toMatchObject({ binding: { code: 'KeyW', modifiers: ['meta'] } });
    expect(recorder.textContent).toBe(previous);
  });

  it('dismisses a settings picker when its anchor scrolls and returns focus without closing on menu scroll', async () => {
    await mount('settings');
    const button = screen.getByRole('button', { name: /^Interface language:/i });
    fireEvent.click(button);
    const options = screen.getByRole('listbox', { name: 'Interface language' });
    fireEvent.scroll(options);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    fireEvent.scroll(screen.getByRole('region', { name: 'General' }));
    expect(screen.queryByRole('listbox', { name: 'Interface language' })).toBeNull();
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

  it('moves window position to Clipboard Display & Preview as first item, persists via window_position_mode_set, and syncs events', async () => {
    bridge.snapshot.windowPositionMode = 'mouse';
    const view = await mount('settings');
    expect(screen.queryByRole('button', { name: /^Window Position:/i })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const displayPreview = screen.getByRole('region', { name: 'Display & Preview' });
    const rows = Array.from(displayPreview.querySelectorAll<HTMLElement>('.settings-search-row'));
    expect(rows[0]?.dataset.settingKey).toBe('clipboard.windowPosition');

    const picker = within(displayPreview).getByRole('button', { name: /^Window Position:/i });
    expect(picker.textContent).toContain('Follow Mouse');
    fireEvent.click(picker);
    fireEvent.click(screen.getByRole('option', { name: 'Follow Text Cursor' }));
    expect(calls('window_position_mode_set').at(-1)?.[1]).toEqual({ mode: 'cursor' });
    await emit('window_position_mode_changed', 'center');
    expect(within(displayPreview).getByRole('button', { name: /^Window Position:/i }).textContent).toContain('Screen Center');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const unavailableSection = screen.getByRole('region', { name: 'Display & Preview' });
    expect(within(unavailableSection).queryByRole('button', { name: /^Window Position:/i })).toBeNull();
  });

  it('persists theme palette and appearance mode, syncs document attributes on events, and guards on storageError', async () => {
    bridge.snapshot.appearance = 'dark';
    bridge.snapshot.theme = 'nebula';
    const view = await mount('settings');
    const picker = screen.getByRole('button', { name: /^Appearance:/i });
    expect(picker.textContent).toContain('Night');
    expect(screen.getByText('Theme')).toBeTruthy();
    expect(document.documentElement.dataset.appearance).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('nebula');

    const swatches = screen.getByRole('radiogroup', { name: 'Color theme' });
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
    fireEvent.click(screen.getByRole('option', { name: 'Day' }));
    expect(calls('appearance_set').at(-1)?.[1]).toEqual({ mode: 'light' });
    await emit('appearance_changed', 'system');
    expect(screen.getByRole('button', { name: /^Appearance:/i }).textContent).toContain('System');
    expect(document.documentElement.dataset.appearance).toBe('system');
    view.unmount();

    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    expect(screen.queryByRole('button', { name: /^Appearance:/i })).toBeNull();
    expect(screen.queryByRole('radiogroup', { name: 'Color theme' })).toBeNull();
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
    const backupSection = screen.getByRole('region', { name: 'Backup & Migration' });

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export Backup' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.click(within(exportDialog).getByRole('button', { name: 'Export' }));
    expect(await within(backupSection).findByRole('status')).toBeTruthy();
    expect(within(backupSection).getByRole('status').textContent).toContain('Backup exported');
    expect(within(backupSection).getByRole('status').textContent).toContain('12 Clipboard');

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import Backup' }));
    const dialog = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(dialog.textContent).toContain('Nami_Backup_2026-11-24.namibak');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Merge' }));
    expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-backup-1', mode: 'merge' });
    expect(await within(backupSection).findByRole('status')).toBeTruthy();
    expect(within(backupSection).getByRole('status').textContent).toContain('Import complete');

    // Invalid backup error surfaces clearly.
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) =>
      name === 'backup_import_pick' ? Promise.reject('backup_invalid') : baseInvoke(name, args),
    );
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import Backup' }));
    expect((await within(backupSection).findByRole('alert')).textContent).toBe('Backup file is invalid or corrupted.');
    view.unmount();

    // Unsupported platform disables backup actions cleanly.
    bridge.snapshot.capabilities.localBackup = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(within(screen.getByRole('region', { name: 'Backup & Migration' })).queryByRole('button', { name: 'Export Backup' })).toBeNull();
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
    const backupSection = screen.getByRole('region', { name: 'Backup & Migration' });

    // Export with password validates confirmation mismatch before submitting.
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export Backup' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.change(within(exportDialog).getByLabelText('Backup Password'), { target: { value: 'secret-123' } });
    fireEvent.change(within(exportDialog).getByLabelText('Confirm Password'), { target: { value: 'mismatch' } });
    fireEvent.click(within(exportDialog).getByRole('button', { name: 'Export' }));
    expect((await within(exportDialog).findByRole('alert')).textContent).toBe('Passwords do not match.');
    expect(calls('backup_export')).toHaveLength(0);

    fireEvent.change(within(exportDialog).getByLabelText('Confirm Password'), { target: { value: 'secret-123' } });
    fireEvent.click(within(exportDialog).getByRole('button', { name: 'Export' }));
    expect(calls('backup_export').at(-1)?.[1]).toEqual({ password: 'secret-123' });
    expect((await within(backupSection).findByRole('status')).textContent).toContain('Encrypted');

    // Import encrypted backup prompts for password, handles wrong password retry, then applies.
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import Backup' }));
    const unlockDialog = await screen.findByRole('dialog', { name: 'Unlock Encrypted Backup' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.change(within(unlockDialog).getByLabelText('Backup Password'), { target: { value: 'wrong' } });
    fireEvent.click(within(unlockDialog).getByRole('button', { name: 'Unlock' }));
    expect((await within(unlockDialog).findByRole('alert')).textContent).toBe('Incorrect password or corrupted backup file.');

    fireEvent.change(within(unlockDialog).getByLabelText('Backup Password'), { target: { value: 'secret-123' } });
    fireEvent.click(within(unlockDialog).getByRole('button', { name: 'Unlock' }));
    const confirmDialog = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(confirmDialog.textContent).toContain('Secret_Backup.namibak');
    expect(confirmDialog.textContent).toContain('Encrypted');
    fireEvent.click(within(confirmDialog).getByRole('button', { name: 'Replace' }));
    expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-enc-1', mode: 'replace', password: 'secret-123' });
    expect((await within(backupSection).findByRole('status')).textContent).toContain('Import complete');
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

    // Clamping at lower and upper bounds works on ArrowUp/ArrowDown without a subtitle hint.
    fireEvent.change(input, { target: { value: '32' } });
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    expect(input.value).toBe('32');
    fireEvent.change(input, { target: { value: '200' } });
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    expect(input.value).toBe('200');
    expect(input.getAttribute('aria-description')).toBeNull();
    fireEvent.keyDown(input, { key: 'Escape' });
    view.unmount();

    // Unavailable storage hides the input.
    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByLabelText('Thumbnail Height')).toBeNull();
  });

  it('shows accessible range error and blur restore explanation for Thumbnail Height in English and zh-CN (UX-06)', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const input = await screen.findByLabelText('Thumbnail Height') as HTMLInputElement;

    // Invalid input links role="alert" via aria-describedby with allowed range.
    fireEvent.change(input, { target: { value: '31' } });
    expect(input.getAttribute('aria-invalid')).toBe('true');
    const errorId = input.getAttribute('aria-describedby');
    expect(errorId).toBeTruthy();
    const alert = screen.getByRole('alert');
    expect(alert.id).toBe(errorId);
    expect(alert.textContent).toBe('Enter a number from 32 to 200.');

    // Blurring invalid input restores saved value and explains restored value + range.
    fireEvent.blur(input);
    expect(input.value).toBe('50');
    expect(input.getAttribute('aria-invalid')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    const restored = screen.getByRole('status');
    expect(input.getAttribute('aria-describedby')).toBe(restored.id);
    expect(restored.textContent).toBe('Restored previous value (allowed: 32–200).');

    // Focusing clears the restored notice.
    fireEvent.focus(input);
    expect(screen.queryByRole('status')).toBeNull();
    expect(input.getAttribute('aria-describedby')).toBeNull();

    // Verify zh-CN copy for both invalid range and restored blur explanation.
    await emit('locale_changed', 'zh-CN');
    const zhInput = screen.getByLabelText('缩略图高度') as HTMLInputElement;
    fireEvent.change(zhInput, { target: { value: '201' } });
    expect(screen.getByRole('alert').textContent).toBe('请输入 32 到 200 之间的整数。');
    fireEvent.blur(zhInput);
    expect(zhInput.value).toBe('50');
    expect(screen.getByRole('status').textContent).toBe('已恢复为原值（允许范围：32–200）。');
  });

  it('keeps persistent labels and supports unified proxy server controls in Network settings (UX-08)', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Network' }));
    const toggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Use Custom Proxy' });
    expect(toggle.closest('.settings-section-heading')).toBeTruthy();
    const hostInput = screen.getByLabelText<HTMLInputElement>('Proxy Host');
    expect(hostInput.disabled).toBe(true);
    fireEvent.click(toggle);
    const portInput = screen.getByLabelText<HTMLInputElement>('Proxy Port');
    const label = document.querySelector<HTMLLabelElement>('label[for="network-proxy-host"]');
    expect(label).not.toBeNull();
    expect(label?.textContent).toBe('Server');
    expect(hostInput.disabled).toBe(false);
    expect(hostInput.id).toBe('network-proxy-host');
    expect(portInput.id).toBe('network-proxy-port');
    expect(hostInput.closest('.settings-subrow')).toBeNull();

    // Pasting a full URL populates protocol, host, and port while keeping the Server label visible.
    fireEvent.change(hostInput, { target: { value: 'socks5://127.0.0.1:1082' } });
    expect(screen.getByRole('button', { name: 'Proxy Protocol: SOCKS5' })).toBeTruthy();
    expect(hostInput.value).toBe('127.0.0.1');
    expect(portInput.value).toBe('1082');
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
        return { bytes: 4000, limit: 500, autoCleanupIntervalHours: 1 };
      }
      if (name === 'records_cleanup_preview') {
        return { count: 2, token: 'tok-cleanup', categories: [2, 0, 0], cacheBytes: 0 };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Manual Cleanup' }));
    const cleanupAlert = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    expect(cleanupAlert.getAttribute('role')).toBe('alertdialog');
    fireEvent.click(within(cleanupAlert).getByRole('button', { name: /Cancel/ }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('supports end-to-end keyboard flows across backup, cleanup, and alert SettingsDialogs', async () => {
    const user = userEvent.setup();
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return { bytes: 4000, limit: 500, autoCleanupIntervalHours: 1 };
      }
      if (name === 'records_cleanup_preview') {
        return { count: 2, token: 'tok-kb-clean', categories: [2, 0, 0], cacheBytes: 0 };
      }
      if (name === 'records_cleanup_apply') {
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

    // 1) Manual Cleanup: focuses first enabled checkbox -> Space selects -> Enter cleans up directly.
    fireEvent.click(await screen.findByRole('button', { name: 'Manual Cleanup' }));
    const manualDialog = await screen.findByRole('alertdialog', { name: 'Manual Cleanup' });
    const ordinaryBox = within(manualDialog).getByRole<HTMLInputElement>('checkbox', { name: /Ordinary records/ });
    expect(document.activeElement).toBe(ordinaryBox);
    await user.keyboard(' ');
    expect(ordinaryBox.checked).toBe(true);
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // 2) Export Backup: focuses password input, mismatch refocuses confirm input, Escape closes, direct Enter exports.
    const backupSection = screen.getByRole('region', { name: 'Backup & Migration' });
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export Backup' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    const passwordInput = within(exportDialog).getByLabelText('Backup Password');
    expect(document.activeElement).toBe(passwordInput);
    fireEvent.change(passwordInput, { target: { value: 'abc' } });
    const confirmInput = within(exportDialog).getByLabelText('Confirm Password');
    fireEvent.change(confirmInput, { target: { value: 'xyz' } });
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    expect(await within(exportDialog).findByRole('alert')).toBeTruthy();
    expect(document.activeElement).toBe(confirmInput);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Export Backup' }));
    await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));
    expect(screen.queryByRole('dialog')).toBeNull();

    // 3) Import Backup: focuses Merge, Tab wraps to Cancel (Enter cancels), reopen + Shift+Tab to Replace + Enter replaces, reopen + direct Enter merges.
    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import Backup' }));
    const importDialog1 = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(document.activeElement).toBe(within(importDialog1).getByRole('button', { name: 'Merge' }));
    await user.tab();
    expect(document.activeElement).toBe(within(importDialog1).getByRole('button', { name: 'Cancel' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(calls('backup_import_apply')).toHaveLength(0);

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import Backup' }));
    const importDialog2 = await screen.findByRole('dialog', { name: 'Import Backup' });
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(within(importDialog2).getByRole('button', { name: 'Replace' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-kb-import', mode: 'replace' }));

    fireEvent.click(within(backupSection).getByRole('button', { name: 'Import Backup' }));
    const importDialog3 = await screen.findByRole('dialog', { name: 'Import Backup' });
    expect(document.activeElement).toBe(within(importDialog3).getByRole('button', { name: 'Merge' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('backup_import_apply').at(-1)?.[1]).toEqual({ token: 'tok-kb-import', mode: 'merge' }));
  });

  it('configures independent quit cleanup and system clipboard clearing toggles under Storage Retention & Cleanup', async () => {
    const view = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention = screen.getByRole('region', { name: 'Retention & Cleanup' });

    const clearOnQuitToggle = within(retention).getByRole<HTMLInputElement>('checkbox', { name: 'Clear unpinned & unbookmarked history on quit' });
    const clearSystemToggle = within(retention).getByRole<HTMLInputElement>('checkbox', { name: 'Also clear system clipboard when clearing history' });
    expect(clearOnQuitToggle.checked).toBe(false);
    expect(clearSystemToggle.checked).toBe(false);

    // Toggle 2 works independently while Toggle 1 remains off.
    fireEvent.click(clearSystemToggle);
    await waitFor(() => expect(clearSystemToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ clearSystemClipboardOnHistoryClear: true });
    expect(clearOnQuitToggle.checked).toBe(false);

    // Toggle 1 updates independently.
    fireEvent.click(clearOnQuitToggle);
    await waitFor(() => expect(clearOnQuitToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ clearOnQuit: true });

    // Verify synchronized zh-CN copy.
    await emit('locale_changed', 'zh-CN');
    expect(within(retention).getByRole<HTMLInputElement>('checkbox', { name: '退出时清理非置顶和非书签记录' }).checked).toBe(true);
    expect(within(retention).getByRole<HTMLInputElement>('checkbox', { name: '清理历史时同时清空系统剪贴板' }).checked).toBe(true);
    await emit('locale_changed', 'en');
    view.unmount();

    // When clipboardWrite is false, Toggle 1 remains editable while Toggle 2 reports platformUnavailable.
    bridge.snapshot.capabilities.clipboardWrite = false;
    const viewNoClipboardWrite = await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionNoWrite = screen.getByRole('region', { name: 'Retention & Cleanup' });
    expect(within(retentionNoWrite).getByRole('checkbox', { name: 'Clear unpinned & unbookmarked history on quit' })).toBeTruthy();
    expect(within(retentionNoWrite).queryByRole('checkbox', { name: 'Also clear system clipboard when clearing history' })).toBeNull();
    expect(within(retentionNoWrite).getByText('Not available on this platform yet')).toBeTruthy();
    viewNoClipboardWrite.unmount();

    // When storageError is set, both toggles show Storage unavailable.
    bridge.snapshot.capabilities.clipboardWrite = true;
    bridge.snapshot.storageError = 'storage_unavailable';
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionErr = screen.getByRole('region', { name: 'Retention & Cleanup' });
    expect(within(retentionErr).queryByRole('checkbox')).toBeNull();
    expect(within(retentionErr).getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(2);
  });

  it('focuses sidebar search with Cmd/Ctrl+F, guards against IME/dialogs/ShortcutCapture, and jumps to and highlights settings across languages', async () => {
    const user = userEvent.setup();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const view = await mount('settings');
      const searchInput = screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search settings (⌘F)' });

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

      // Keyboard navigation (ArrowDown / ArrowUp / Enter) jumps across pages, focuses control, and highlights for 1800ms.
      fireEvent.change(searchInput, { target: { value: 'show whitespace' } });
      const resultsBox = screen.getByRole('listbox', { name: 'Search results' });
      const options = within(resultsBox).getAllByRole('option');
      expect(options[0].getAttribute('aria-selected')).toBe('true');
      fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });

      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();
      const highlightedRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.showInvisibleCharacters"]')!;
      expect(highlightedRow).toBeTruthy();
      expect(highlightedRow.dataset.searchHighlight).toBe('true');
      await act(async () => { await vi.advanceTimersByTimeAsync(1800); });
      expect(highlightedRow.dataset.searchHighlight).toBeUndefined();

      // Searching for a collapsed inline sub-setting (Preview Delay when Auto-open Preview is off) falls back to its parent toggle.
      const prevInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation((name: string, args?: unknown) => name === 'clipboard_options_get'
        ? Promise.resolve({
          excludedApps: [], ignoredPasteboardTypes: [], ignoredRegexps: [], ignoreSecrets: false,
          pasteAsPlainText: false, hoverPreviewEnabled: false, hoverPreviewDelayMs: 1000,
          linkPreviewEnabled: true, maxTextSizeMb: 16, maxImageSizeMb: 64,
        }) : prevInvoke(name, args));
      await user.click(screen.getByRole('button', { name: 'General' }));
      fireEvent.change(searchInput, { target: { value: 'preview delay' } });
      fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });
      expect(await screen.findByRole('heading', { level: 1, name: 'Clipboard' })).toBeTruthy();
      await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Preview Delay' })).toBeNull());
      fireEvent.change(searchInput, { target: { value: 'preview delay' } });
      fireEvent.keyDown(searchInput, { key: 'Enter', code: 'Enter' });
      const parentPreviewRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.autoPreview"]')!;
      expect(parentPreviewRow.dataset.searchHighlight).toBe('true');
      await act(async () => { await vi.advanceTimersByTimeAsync(1800); });
      expect(parentPreviewRow.dataset.searchHighlight).toBeUndefined();
      bridge.invoke.mockImplementation(prevInvoke);

      // Clicking a result in zh-CN switches page and focuses interactive control.
      await emit('locale_changed', 'zh-CN');
      fireEvent.change(searchInput, { target: { value: '自定义代理' } });
      const zhOption = within(screen.getByRole('listbox', { name: '搜索结果' })).getByRole('option', { name: /启用自定义代理/ });
      fireEvent.click(zhOption);
      expect(await screen.findByRole('heading', { level: 1, name: '网络' })).toBeTruthy();
      const proxyToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: '启用自定义代理' });
      expect(document.activeElement).toBe(proxyToggle);
      await emit('locale_changed', 'en');

      // Escape inside search input clears query.
      fireEvent.keyDown(searchInput, { key: 'Escape', code: 'Escape' });
      expect(searchInput.value).toBe('');

      // Open dialog blocks Cmd+F from stealing focus.
      await user.click(screen.getByRole('button', { name: 'Storage' }));
      fireEvent.click(screen.getByRole('button', { name: 'Export Backup' }));
      await screen.findByRole('dialog');
      const blockedByDialog = new KeyboardEvent('keydown', { key: 'f', code: 'KeyF', metaKey: true, bubbles: true, cancelable: true });
      window.dispatchEvent(blockedByDialog);
      expect(document.activeElement).not.toBe(searchInput);
      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      expect(screen.queryByRole('dialog')).toBeNull();

      // Active ShortcutCapture blocks Cmd+F from stealing focus.
      await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
      const deleteRecorder = screen.getByRole('button', { name: 'Delete shortcut' });
      fireEvent.click(deleteRecorder);
      expect(document.querySelector('[data-recording]')).toBeTruthy();
      fireEvent.keyDown(window, { key: 'f', code: 'KeyF', metaKey: true });
      expect(document.activeElement).not.toBe(searchInput);
      fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
      view.unmount();

      // Non-macOS uses Ctrl+F instead of Cmd+F.
      bridge.snapshot.capabilities.platform = 'windows';
      await mount('settings');
      const winSearch = screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search settings (Ctrl+F)' });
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

    // General sections (App, Appearance) do not expose Restore Defaults.
    expect(within(screen.getByRole('region', { name: 'App' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Appearance' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    // Translation sections do not expose Restore Defaults.
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(within(screen.getByRole('region', { name: 'Service & Languages' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Quick Translate' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Shortcuts' })).toBeNull();

    // Shortcuts exposes Restore Default Shortcuts only on customizable sections (Global and Clipboard).
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(screen.getAllByRole('button', { name: 'Restore Default Shortcuts' })).toHaveLength(2);

    // Privacy and Network never expose section-level Restore Defaults.
    fireEvent.click(screen.getByRole('button', { name: 'Privacy' }));
    expect(screen.queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Network' }));
    expect(screen.queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
  });

  it('defaults interface language to English without Follow system and toggles Show in Menu Bar under General App', async () => {
    const view = await mount('settings');
    const appSection = screen.getByRole('region', { name: 'App' });

    // Interface language defaults to English and only offers English / 简体中文.
    const languageTrigger = within(appSection).getByRole('button', { name: /Interface language/ });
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

    // Surfaces inline error when saving Show in Menu Bar fails.
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => (
      name === 'show_in_menu_bar_set' ? Promise.reject(new Error('tray_visibility_failed')) : baseInvoke(name, args)
    ));
    fireEvent.click(within(appSection).getByRole('checkbox', { name: 'Show in Menu Bar' }));
    expect(await within(appSection).findByRole('alert')).toBeTruthy();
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
    expect(within(storageErrApp).getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(2);
  });
});
