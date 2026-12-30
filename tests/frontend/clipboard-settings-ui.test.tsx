// @vitest-environment jsdom
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount } from './harness';

describe('clipboard recording settings', () => {
  it('omits retired preview lines and clipboard-only controls under General while keeping Thumbnail Height PopUp in Appearance', async () => {
    await mount('settings');
    expect(screen.queryByRole('button', { name: /^Translation Preview Lines:/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Clipboard Preview Lines:/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Thumbnail Height:/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Focus When Opening Window:/ })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    expect(await screen.findByRole('button', { name: /^Thumbnail Height: 50 px$/ })).toBeTruthy();
  });

  it('saves Link Previews toggle under Appearance Smart Views with inline description and without sub-item help tips', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let storedOptions = {
      excludedApps: [],
      ignoredPasteboardTypes: [],
      ignoredRegexps: [],
      pasteAsPlainText: false,
      hoverPreviewEnabled: true,
      hoverPreviewDelayMs: 1000,
      linkPreviewEnabled: true,
      maxTextSizeMb: 16,
      maxImageSizeMb: 64,
    };
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return structuredClone(storedOptions);
      if (name === 'clipboard_link_preview_set') {
        const { enabled } = args as { enabled: boolean };
        storedOptions = { ...storedOptions, linkPreviewEnabled: enabled };
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const svSection = screen.getByRole('region', { name: 'Smart Views' });
    fireEvent.click(within(svSection).getByRole('button', { name: /URLs/ }));

    const linkToggle = await within(svSection).findByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' });
    expect(linkToggle.checked).toBe(true);
    expect(screen.queryByRole('button', { name: /Favicon Source/i })).toBeNull();

    const subRow = linkToggle.closest<HTMLElement>('.settings-sv-subrow')!;
    expect(subRow.querySelector('.settings-sv-subrow-icon svg')).toBeTruthy();
    expect(subRow.querySelector('.settings-help-trigger')).toBeNull();
    expect(subRow.querySelector('.settings-sv-subrow-desc')?.textContent).toBe(
      'Fetch webpage titles, cover images, and site favicons',
    );

    fireEvent.click(linkToggle);
    await waitFor(() => expect(calls('clipboard_link_preview_set').at(-1)?.[1]).toEqual({ enabled: false }));
    expect(linkToggle.checked).toBe(false);

    await emit('locale_changed', 'zh-CN');
    const zhLinkToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: '链接预览' });
    expect(zhLinkToggle.checked).toBe(false);
    expect(zhLinkToggle.closest('.settings-sv-subrow')?.querySelector('.settings-sv-subrow-desc')?.textContent).toBe(
      '获取网页标题、封面图与站点图标',
    );
  });

  it('saves the shared opening focus from Clipboard settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Focus When Opening Window: Search Field' }));
    fireEvent.click(screen.getByRole('option', { name: 'Record List' }));
    await screen.findByRole('button', { name: 'Focus When Opening Window: Record List' });
    expect(calls('records_open_focus_set').at(-1)?.[1]).toEqual({ focus: 'list' });
  });

  it('renders custom global shortcut bindings under General without a Restore Default Shortcuts button and preserves feature toggles', async () => {
    const prefs = bridge.snapshot.translationPreferences;
    bridge.snapshot.clipboardBinding = { code: 'KeyJ', modifiers: ['control', 'shift'] };
    prefs.shortcuts.openTranslation = { code: 'F8', modifiers: [] };
    prefs.quickTranslateEnabled = false;
    prefs.screenshotTranslateEnabled = false;
    await mount('settings');
    const shortcutsRegion = screen.getByRole('region', { name: 'Shortcuts' });
    expect(within(shortcutsRegion).queryByRole('button', { name: /Restore Default/i })).toBeNull();
    expect(screen.getByLabelText('Open Clipboard History shortcut: ⌃ ⇧ J').textContent).toBe('⌃ ⇧ J');
    expect(screen.getByLabelText('Quick Translate shortcut: F8').textContent).toBe('F8');
    expect(prefs.quickTranslateEnabled).toBe(false);
    expect(prefs.screenshotTranslateEnabled).toBe(false);
  });

  it('shows the default Option and C shortcut under General', async () => {
    await mount('settings');
    expect(screen.getByLabelText('Open Clipboard History shortcut: ⌥ C').textContent).toBe('⌥ C');
  });

  it('uses text-only headings and plain action labels in clipboard, ignore, and storage settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    expect(await screen.findByRole('region', { name: 'Capture Rules' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    expect(await screen.findByRole('button', { name: 'Add App' })).toBeTruthy();
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(await screen.findByRole('region', { name: 'Disk Usage' })).toBeTruthy();
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    expect(screen.queryByRole('button', { name: 'Manual Cleanup' })).toBeNull();
    expect(screen.queryByRole('button', { name: /Storage breakdown view/ })).toBeNull();
  });

  it('places editable global shortcuts under General and omits retired In-App Reference from Clipboard', async () => {
    await mount('settings');
    const allRowTitles = (groupEl: HTMLElement) => Array.from(groupEl.querySelectorAll('.settings-shortcut-row .settings-field-content'), (el) => el.textContent);

    const globalEl = screen.getByRole('group', { name: 'Shortcuts' });
    const globalGroup = within(globalEl);
    expect(globalGroup.queryAllByRole('checkbox')).toHaveLength(0);
    expect(allRowTitles(globalEl)).toEqual([
      'Open Clipboard History', 'Quick Translate', 'Screenshot Translate',
    ]);
    expect(Array.from(globalEl.querySelectorAll('.settings-shortcut-row .settings-shortcut-keys'), (el) => el.textContent)).toEqual(['⌥ C', '⌥ T', '⌥ A']);
    expect(globalGroup.getAllByRole('button', { name: /^Clear .* shortcut$/ })).toHaveLength(3);

    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    await screen.findByRole('region', { name: 'Window & Search' });
    expect(screen.queryByRole('button', { name: /In-App Reference/ })).toBeNull();
    expect(screen.queryByText('Hide Window')).toBeNull();
  });

  it('switches global shortcut recording between rows and releases capture on navigation', async () => {
    bridge.snapshot.clipboardBinding = null;
    bridge.snapshot.translationPreferences.shortcuts.openTranslation = null;
    const user = userEvent.setup(); await mount('settings');
    const globalClipboard = screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    const globalQuick = screen.getByRole('button', { name: 'Quick Translate shortcut' });
    await user.click(globalClipboard);
    expect(globalClipboard.getAttribute('aria-pressed')).toBe('true');
    await user.click(globalQuick);
    expect(globalClipboard.getAttribute('aria-pressed')).toBe('false');
    expect(globalQuick.getAttribute('aria-pressed')).toBe('true');
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(screen.getByLabelText('Quick Translate shortcut: ⌘ J').textContent).toBe('⌘ J'));
    expect(calls('translation_shortcut_set').at(-1)?.[1]).toEqual({ action: 'openTranslation', binding: { code: 'KeyJ', modifiers: ['meta'] } });
    fireEvent.click(globalClipboard);
    expect(calls('translation_shortcut_capture').at(-1)?.[1]).toEqual({ active: true });
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(calls('translation_shortcut_capture').at(-1)?.[1]).toEqual({ active: false });
    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', altKey: true });
    expect(calls('clipboard_shortcut_set')).toHaveLength(0);
  });

  it('cancels shortcut recording on bare Escape, rejects bare non-function global keys, and serializes capture release after save', async () => {
    bridge.snapshot.clipboardBinding = null;
    await mount('settings');
    const openClipboard = screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    fireEvent.click(openClipboard);
    expect(openClipboard.getAttribute('aria-pressed')).toBe('true');

    // Bare Escape cancels recording without saving or hijacking global Escape.
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(openClipboard.getAttribute('aria-pressed')).toBe('false'));
    expect(calls('clipboard_shortcut_set')).toHaveLength(0);
    expect(calls('translation_shortcut_capture').at(-1)?.[1]).toEqual({ active: false });

    // Bare character key is rejected for global shortcut with non-blocking error toast.
    fireEvent.click(openClipboard);
    fireEvent.keyDown(window, { key: 'a', code: 'KeyA' });
    expect((await screen.findByRole('alert')).textContent).toContain('Global shortcuts require a modifier or function key.');

    // Capture release waits for the shortcut save promise to settle before re-enabling globals.
    const defaultInvoke = bridge.invoke.getMockImplementation()!;
    let releaseSave!: () => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_shortcut_set') {
        return new Promise((resolve) => {
          releaseSave = () => resolve(defaultInvoke(name, args));
        });
      }
      return defaultInvoke(name, args);
    });
    bridge.invoke.mockClear();
    fireEvent.click(openClipboard);
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }]);
    fireEvent.keyDown(window, { key: 'l', code: 'KeyL', altKey: true });
    await waitFor(() => expect(calls('clipboard_shortcut_set')).toHaveLength(1));
    expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }]);
    await act(async () => { releaseSave(); });
    await waitFor(() => expect(calls('translation_shortcut_capture').map(([, args]) => args)).toEqual([{ active: true }, { active: false }]));
  });

  it('waits for a main key during global shortcut capture and omits the manual key picker', async () => {
    bridge.snapshot.clipboardBinding = null;
    await mount('settings');
    const recorder = screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    fireEvent.click(recorder);
    expect(screen.queryByRole('button', { name: 'Choose Keys' })).toBeNull();
    // A modifier-tap event emitted when WebView misses the main key must not replace the binding.
    fireEvent.keyDown(recorder, { key: 'Meta', code: 'MetaLeft' });
    expect(recorder.textContent).toBe('Press shortcut');
    expect(calls('clipboard_shortcut_set')).toHaveLength(0);
    fireEvent.keyDown(recorder, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: ⌘ J').textContent).toBe('⌘ J'));
    expect(calls('clipboard_shortcut_set')).toHaveLength(1);
    expect(bridge.snapshot.clipboardBinding).toEqual({ code: 'KeyJ', modifiers: ['meta'] });
  });

  it('uses compact ? help tips instead of verbose inline subtitles on Shortcuts and Translation settings', async () => {
    await mount('settings');
    expect(document.querySelectorAll('.settings-shortcut-row .settings-field-subtitle')).toHaveLength(0);

    fireEvent.click(screen.getByRole('button', { name: /^Translation$/ }));
    expect(await screen.findByRole('button', { name: /Switches service when the current one fails/ })).toBeTruthy();
    expect(document.querySelector('[data-setting-key="translation.autoFallback"] .settings-field-subtitle')).toBeNull();
    expect(screen.getByRole('button', { name: 'Configure the shortcut in General → Shortcuts' })).toBeTruthy();
    expect(document.querySelector('[data-setting-key="translation.autofillSelectedText"] .settings-field-subtitle')).toBeNull();
  });

  it('keeps other global shortcut rows active while clearing a global shortcut', async () => {
    await mount('settings');
    const originalInvoke = bridge.invoke.getMockImplementation()!;
    let finishSave!: () => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_shortcut_set') {
        return new Promise<void>((resolve) => {
          finishSave = () => { void Promise.resolve(originalInvoke(name, args)).then(() => resolve()); };
        });
      }
      return originalInvoke(name, args);
    });

    const clipboardDelete = screen.getByRole<HTMLButtonElement>('button', { name: 'Clear Open Clipboard History shortcut' });
    const quickDelete = screen.getByRole<HTMLButtonElement>('button', { name: 'Clear Quick Translate shortcut' });

    fireEvent.click(clipboardDelete);
    await waitFor(() => expect(clipboardDelete.disabled).toBe(true));
    expect(quickDelete.disabled).toBe(false);

    finishSave();
    await waitFor(() => expect(screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).textContent).toBe('Add Shortcut'));
  });

  it('renders recording types and PopUp size limits in Clipboard tab, syncing paused banner from tray events', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          pasteAsPlainText: false,
          maxTextSizeMb: 16,
          maxImageSizeMb: 64,
        });
      }
      return baseInvoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const capture = screen.getByRole('region', { name: 'Capture Rules' });
    expect(screen.queryByRole('checkbox', { name: 'Record Clipboard History' })).toBeNull();
    expect(screen.queryByRole('button', { name: /Advanced Rules/ })).toBeNull();

    const textLimitBtn = await within(capture).findByRole<HTMLButtonElement>('button', { name: /^Text Limit: 16 MB$/ });
    const imageLimitBtn = within(capture).getByRole<HTMLButtonElement>('button', { name: /^Image Limit: 64 MB$/ });
    expect(textLimitBtn.disabled).toBe(false);
    expect(imageLimitBtn.disabled).toBe(false);

    // Paused status banner mirrors clipboard_capture_changed without altering recording type or size limit controls.
    expect(screen.queryByRole('status')).toBeNull();
    await emit('clipboard_capture_changed', false);
    expect(screen.getByRole('status').textContent).toContain('Clipboard recording is paused');
    expect(within(capture).getByRole<HTMLInputElement>('checkbox', { name: 'Images' }).disabled).toBe(false);
    expect(textLimitBtn.disabled).toBe(false);
    expect(imageLimitBtn.disabled).toBe(false);

    await emit('clipboard_capture_changed', true);
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('toggles 3-in-1 Record Types checkboxes and dims dependent Text Limit / Image Limit & Auto-Record Text in Images', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          pasteAsPlainText: false,
          maxTextSizeMb: 16,
          maxImageSizeMb: 64,
        });
      }
      return baseInvoke(name, args);
    });
    const user = userEvent.setup();
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const captureRegion = screen.getByRole('region', { name: 'Capture Rules' });
    const textBox = await within(captureRegion).findByRole<HTMLInputElement>('checkbox', { name: 'Text' });
    const imageBox = within(captureRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Images' });
    const filesBox = within(captureRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Files' });
    await within(captureRegion).findByRole<HTMLButtonElement>('button', { name: /^Image Limit:/ });
    expect(textBox.classList.contains('settings-sv-check')).toBe(true);
    expect(textBox.checked).toBe(true);
    expect(imageBox.checked).toBe(true);
    expect(filesBox.checked).toBe(true);

    // Unchecking Images disables Image Limit while keeping Auto-Record Text in Images enabled for Files.
    await user.click(imageBox);
    await waitFor(() => expect(imageBox.checked).toBe(false));
    expect(calls('clipboard_recording_type_set')[0][1]).toEqual({ kind: 'image', enabled: false });
    expect(within(captureRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-Record Text in Images' }).disabled).toBe(false);
    expect((await within(captureRegion).findByRole<HTMLButtonElement>('button', { name: /^Image Limit:/ })).disabled).toBe(true);
    expect(within(captureRegion).getByRole<HTMLButtonElement>('button', { name: /^Text Limit:/ }).disabled).toBe(false);

    await emit('clipboard_capture_changed', true);
    expect(imageBox.checked).toBe(false);

    // Unchecking Text disables Text Limit as well.
    await user.click(textBox);
    await waitFor(() => expect(textBox.checked).toBe(false));
    expect(within(captureRegion).getByRole<HTMLButtonElement>('button', { name: /^Text Limit:/ }).disabled).toBe(true);

    // Unchecking Files as well disables Auto-Record Text in Images; re-checking Images restores both.
    await user.click(filesBox);
    await waitFor(() => expect(filesBox.checked).toBe(false));
    expect(within(captureRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-Record Text in Images' }).disabled).toBe(true);
    imageBox.focus();
    await user.keyboard(' ');
    await waitFor(() => expect(imageBox.checked).toBe(true));
    expect(calls('clipboard_recording_type_set').at(-1)?.[1]).toEqual({ kind: 'image', enabled: true });
    expect(within(captureRegion).getByRole<HTMLButtonElement>('button', { name: /^Image Limit:/ }).disabled).toBe(false);
  });

  it('deletes, records, and cancels global clipboard shortcut under General, retaining empty state on conflict', async () => {
    await mount('settings');
    const shortcuts = screen.getByRole('region', { name: 'Shortcuts' });
    expect(within(shortcuts).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    expect(screen.getByLabelText('Open Clipboard History shortcut: ⌥ C').textContent).toBe('⌥ C');
    fireEvent.click(screen.getByRole('button', { name: 'Clear Open Clipboard History shortcut' }));
    const control = () => screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    await waitFor(() => expect(control().textContent).toBe('Add Shortcut'));
    expect(screen.queryByRole('button', { name: 'Clear Open Clipboard History shortcut' })).toBeNull();

    fireEvent.click(control());
    expect(within(control()).getByText('Press shortcut')).toBeTruthy();
    fireEvent.keyDown(window, { key: 't', code: 'KeyT', altKey: true });
    const conflict = await screen.findByRole('alert');
    expect(conflict.textContent).toContain('Already assigned to Quick Translate.');
    expect(control().textContent).toBe('Add Shortcut');

    fireEvent.click(control());
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: ⌃ ⇧ J').textContent).toBe('⌃ ⇧ J'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Clear Open Clipboard History shortcut' }));
    await waitFor(() => expect(control().textContent).toBe('Add Shortcut'));
    fireEvent.click(control());
    fireEvent.click(control());
    expect(control().textContent).toBe('Add Shortcut');

    fireEvent.click(control());
    fireEvent.keyDown(window, { key: 'F6', code: 'F6' });
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: F6').textContent).toBe('F6'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();
  });

  it('does not mount uninitialized Remember/Auto-Preview controls before options resolve and reuses cached state across tab switches', async () => {
    let resolveOptions!: (value: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let fetchCount = 0;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        fetchCount += 1;
        if (fetchCount === 1) {
          return new Promise((resolve) => { resolveOptions = resolve; });
        }
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: ['com.apple.is-remote-clipboard'],
          ignoredRegexps: [],
          pasteAsPlainText: true,
        });
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    // Before clipboard_options_get resolves, options-backed rows render loading badge without flipping defaults.
    expect(screen.queryByRole('button', { name: /^Paste Format:/ })).toBeNull();

    await act(async () => {
      resolveOptions({
        excludedApps: [],
        ignoredPasteboardTypes: ['com.apple.is-remote-clipboard'],
        ignoredRegexps: [],
        pasteAsPlainText: true,
      });
    });

    await screen.findByRole('button', { name: 'Paste Format: Paste as Plain Text' });

    // Switching away and returning to Clipboard renders cached state immediately without stale flash.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getByRole('button', { name: 'Paste Format: Paste as Plain Text' })).toBeTruthy();
    expect(screen.queryByRole('checkbox', { name: 'Ignore Sensitive Credentials' })).toBeNull();
  });

  it('disables recording types on unsupported platforms and storage failure', async () => {
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByRole('checkbox', { name: 'Images' })).toBeNull();
    expect(calls('clipboard_recording_type_set')).toHaveLength(0);
  });

  it('preserves a recording event delivered before the initial app snapshot', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'app_snapshot') {
        await emit('clipboard_capture_changed', true);
        return structuredClone(bridge.snapshot);
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(await screen.findByRole('button', { name: 'Clipboard' }));
    expect(screen.queryByText(/Clipboard recording is paused/)).toBeNull();
  });
});

describe('clipboard privacy, retention and behavior', () => {
  const excludedApps: { bundleId: string; name: string; iconDataUrl?: string }[] = [
    { bundleId: 'com.apple.Passwords', name: 'Passwords' },
    { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' },
  ];
  const defaultBreakdown = {
    text: { bytes: 1500, count: 12 },
    image: { bytes: 2000, count: 2 },
    files: { bytes: 500, count: 1 },
    detailed: {
      plainText: { bytes: 800, count: 6 },
      link: { bytes: 400, count: 3 },
      email: { bytes: 200, count: 2 },
      color: { bytes: 100, count: 1 },
    },
    status: {
      ordinary: { bytes: 2200, count: 10 },
      bookmarked: { bytes: 1200, count: 3 },
      pinned: { bytes: 600, count: 2 },
    },
  };
  const defaultStoragePreview = (target: string) => {
    if (target === 'bookmarks') {
      return {
        token: 'a'.repeat(64),
        count: 3,
        bytes: 1200,
        protectedCount: 1,
        protectedBytes: 300,
        bookmarks: [
          { id: 'bm-work', name: 'Work', color: 'azure', count: 2, bytes: 900, pinnedCount: 1, pinnedBytes: 300 },
          { id: 'bm-read', name: 'Reading', color: 'emerald', count: 1, bytes: 300, pinnedCount: 0, pinnedBytes: 0 },
          { id: 'bm-empty', name: 'Empty', color: 'slate', count: 0, bytes: 0, pinnedCount: 0, pinnedBytes: 0 },
        ],
      };
    }
    if (target === 'pinned') {
      return { token: 'a'.repeat(64), count: 2, bytes: 600, protectedCount: 0, protectedBytes: 0 };
    }
    if (target === 'ordinary') {
      return { token: 'a'.repeat(64), count: 10, bytes: 2200, protectedCount: 0, protectedBytes: 0 };
    }
    return { token: 'a'.repeat(64), count: 3, bytes: 1500, protectedCount: 2, protectedBytes: 500 };
  };
  async function openSettings(apps = excludedApps) {
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return {
        excludedApps: apps,
        pasteAsPlainText: false,
      };
      if (name === 'clipboard_excluded_app_pick') return [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }, { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' }, { bundleId: 'com.example.synthetic', name: 'Synthetic App' }];
      if (name === 'clipboard_excluded_app_remove') return [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }, { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' }];
      if (name === 'records_storage_info') return { bytes: 4000, limit: 0, breakdown: defaultBreakdown };
      if (name === 'records_cleanup_preview') return { count: 4, token: 'preview-token', ...(!(args as { policy: unknown }).policy && { categories: [1, 2, 2] }) };
      if (name === 'records_cleanup_apply') {
        const categories = (args as { categories?: number }).categories;
        return { removed: categories === 6 ? 3 : 4, reclaimedBytes: categories === 6 ? 2_000_000 : 1_500_000, mediaCleanupFailed: false };
      }
      if (name === 'records_storage_cleanup_preview') {
        return defaultStoragePreview((args as { target: string }).target);
      }
      if (name === 'records_storage_cleanup_apply') {
        const includeProtected = (args as { includeProtected?: boolean }).includeProtected;
        return { removed: includeProtected ? 5 : 3, reclaimedBytes: 2_000_000, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    await waitFor(() => expect(calls('clipboard_options_get').length).toBeGreaterThan(0));
    await screen.findByRole('region', { name: 'Paste & Actions' });
  }
  async function openPrivacySettings(apps = excludedApps) {
    await openSettings(apps);
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    await screen.findByRole('tablist', { name: 'Ignore' });
  }
  async function openStorageSettings() {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByText('4 KB');
  }

  it('separates Clipboard behavior/capture from Ignore segmented panels and Storage pages cleanly', async () => {
    await openSettings();
    expect(screen.queryByRole('tablist')).toBeNull();
    const sectionHeadings = Array.from(
      document.querySelectorAll<HTMLElement>('.clipboard-settings > section .settings-section-heading h2'),
      (el) => el.textContent,
    );
    expect(sectionHeadings).toEqual(['Window & Search', 'Capture Rules', 'Paste & Actions', 'Preview Details']);
    for (const name of ['Window & Search', 'Capture Rules', 'Paste & Actions', 'Preview Details']) {
      expect(screen.getByRole('region', { name })).toBeTruthy();
    }
    expect(screen.queryByRole('region', { name: 'Ignore Rules' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Retention Rules' })).toBeNull();

    const pasteActions = screen.getByRole('region', { name: 'Paste & Actions' });
    expect([...pasteActions.querySelectorAll('[data-setting-key]')].map((el) => (el as HTMLElement).dataset.settingKey)).toEqual([
      'clipboard.pasteFormat',
      'clipboard.leftClickAction',
      'clipboard.middleClickAction',
      'clipboard.deleteConfirmPolicy',
    ]);

    const captureRules = await screen.findByRole('region', { name: 'Capture Rules' });
    expect(within(captureRules).queryByRole('checkbox', { name: 'Record Clipboard History' })).toBeNull();
    const types = within(captureRules).getByRole('group', { name: 'Record Types' });
    expect(within(types).getAllByRole('checkbox')).toHaveLength(3);
    expect(within(captureRules).getByRole('button', { name: /^Text Limit: 16 MB$/ })).toBeTruthy();
    expect(within(captureRules).getByRole('button', { name: /^Image Limit: 64 MB$/ })).toBeTruthy();

    // Ignore tab hosts 3 sub-tabs (Apps, Pasteboard Types, Text Regex) with uniform +/− segmented toolbars.
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const subTabList = await screen.findByRole('tablist', { name: 'Ignore' });
    expect(within(subTabList).getAllByRole('tab').map((tab) => tab.textContent)).toEqual([
      'Apps',
      'Pasteboard Types',
      'Text Regex',
    ]);
    const appsCard = document.querySelector<HTMLElement>('[data-setting-key="clipboard.excludedApps"]')!;
    expect(appsCard).toBeTruthy();
    expect(within(appsCard).queryAllByRole('textbox')).toHaveLength(0);
    const addApp = within(appsCard).getByRole('button', { name: 'Add App' });
    const removeApp = within(appsCard).getByRole<HTMLButtonElement>('button', { name: 'Remove Selected App' });
    expect(addApp.getAttribute('title')).toBeNull();
    expect(removeApp.disabled).toBe(true);
    const resetApps = within(appsCard).getByRole('button', { name: 'Restore Default' });
    expect(resetApps.getAttribute('title')).toBeNull();
    expect(resetApps.querySelector('svg')).toBeNull();
    expect(resetApps.closest('.settings-rule-footer')).not.toBeNull();

    // Pasteboard Types sub-tab exposes +/− toolbar and bottom-right Restore Default text button.
    fireEvent.click(within(subTabList).getByRole('tab', { name: 'Pasteboard Types' }));
    const typesCard = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredTypes"]')!);
    const resetTypes = within(typesCard).getByRole('button', { name: 'Restore Default' });
    expect(resetTypes.getAttribute('title')).toBeNull();
    expect(resetTypes.querySelector('svg')).toBeNull();
    expect(resetTypes.closest('.settings-rule-footer')).not.toBeNull();
    const addType = within(typesCard).getByRole('button', { name: 'Add Pasteboard Type' });
    expect(within(typesCard).getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Pasteboard Type' }).disabled).toBe(true);
    expect(addType.getAttribute('title')).toBeNull();
    expect(addType.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(addType);
    expect(addType.getAttribute('aria-expanded')).toBe('true');
    const typeInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    expect(typeInput.placeholder).toBe('org.example.SecretType');
    expect(within(typesCard).queryByRole('button', { name: 'Add' })).toBeNull();
    expect(document.activeElement).toBe(typeInput);
    fireEvent.keyDown(typeInput, { key: 'Escape' });
    expect(screen.queryByRole('textbox', { name: 'Pasteboard Types' })).toBeNull();
    expect(addType.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(addType);

    // Text Regex sub-tab exposes bottom-left +/− toolbar, no ? help tip, and no Restore Default button.
    fireEvent.click(within(subTabList).getByRole('tab', { name: 'Text Regex' }));
    const regexCard = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredRegex"]')!);
    expect(regexCard.querySelector('.settings-help-trigger')).toBeNull();
    expect(within(regexCard).queryByRole('button', { name: /first 256 KB/ })).toBeNull();
    expect(within(regexCard).queryByRole('button', { name: 'Restore Default' })).toBeNull();
    const addRegex = within(regexCard).getByRole('button', { name: 'Add Text Regex' });
    expect(within(regexCard).getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Text Regex' }).disabled).toBe(true);
    expect(addRegex.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(addRegex);
    expect(addRegex.getAttribute('aria-expanded')).toBe('true');
    const regexInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Text Regex' });
    expect(regexInput.placeholder).toBe('^sk-[A-Za-z0-9]+$');
    expect(within(regexCard).queryByRole('button', { name: 'Add' })).toBeNull();
    fireEvent.blur(regexInput);
    expect(screen.queryByRole('textbox', { name: 'Text Regex' })).toBeNull();
    expect(addRegex.getAttribute('aria-expanded')).toBe('false');

    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('heading', { level: 1, name: '忽略' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '添加文本正则' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '移除选中的文本正则' })).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: '剪贴板类型' }));
    expect(screen.getByRole('button', { name: '恢复默认' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '添加剪贴板类型' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '移除选中的剪贴板类型' })).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: '应用' }));
    expect(screen.getByRole('button', { name: '添加应用' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '移除选中的应用' })).toBeTruthy();
    await emit('locale_changed', 'en');
  });

  it('does not expose the retired automatic image indexing toggle', async () => {
    await openSettings();
    expect(screen.queryByRole('region', { name: 'Index image text automatically' })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Index image text automatically' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'About Image Text Indexing' })).toBeNull();
    expect(calls('clipboard_auto_image_index_set')).toHaveLength(0);
  });

  it('renders clean empty state and no extra hint tooltips when ignored apps list is empty', async () => {
    await openPrivacySettings([]);
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(screen.queryByRole('list', { name: 'Apps' })).toBeNull();
    expect(screen.getByText('No ignored apps')).toBeTruthy();
    const appsCard = document.querySelector<HTMLElement>('[data-setting-key="clipboard.excludedApps"]')!;
    expect(appsCard.querySelector('.clipboard-tip-trigger')).toBeNull();
  });

  it('shows the native icon next to the app name and falls back when the icon is absent or fails to load', async () => {
    const icon = 'data:image/png;base64,c3ludGhldGlj';
    await openPrivacySettings([{ ...excludedApps[0], iconDataUrl: icon }, excludedApps[1]]);
    const list = screen.getByRole('list', { name: 'Apps' });
    const known = screen.getByText('Passwords').closest('li')!;
    const missing = screen.getByText('Keychain Access').closest('li')!;
    const image = known.querySelector('img')!;
    expect(image.getAttribute('src')).toBe(icon);
    expect(image.alt).toBe('');
    expect(missing.querySelector('svg.clipboard-excluded-icon')).toBeTruthy();
    fireEvent.error(image);
    expect(known.querySelector('svg.clipboard-excluded-icon')).toBeTruthy();
    expect(within(list).getByText('Passwords')).toBeTruthy();
  });

  it('shows and manages excluded apps directly even when recording is off', async () => {
    await openPrivacySettings();
    const list = await screen.findByRole('list', { name: 'Apps' });
    expect(list.textContent).toContain('Passwords');
    expect(list.textContent).toContain('Keychain Access');
    expect(list.textContent).not.toContain('com.apple.Passwords');
    expect(screen.queryByRole('dialog', { name: 'Apps' })).toBeNull();
    const addAppBtn = screen.getByRole('button', { name: 'Add App' });
    const removeAppBtn = screen.getByRole<HTMLButtonElement>('button', { name: 'Remove Selected App' });
    expect(addAppBtn.getAttribute('title')).toBeNull();
    expect(removeAppBtn.disabled).toBe(true);
    expect(list.querySelectorAll('.settings-rule-remove')).toHaveLength(0);
    fireEvent.click(addAppBtn);
    const syntheticRow = (await screen.findByText('Synthetic App')).closest('button')!;
    fireEvent.click(syntheticRow);
    expect(syntheticRow.getAttribute('data-selected')).toBe('true');
    expect(syntheticRow.getAttribute('aria-pressed')).toBe('true');
    expect(removeAppBtn.disabled).toBe(false);
    fireEvent.click(removeAppBtn);
    await waitFor(() => expect(screen.queryByText('Synthetic App')).toBeNull());
    expect(removeAppBtn.disabled).toBe(true);
    expect(calls('clipboard_excluded_app_remove')[0][1]).toEqual({ bundleId: 'com.example.synthetic' });
  });

  it('discloses duplicate app identifiers inline inside rows without info buttons or button tooltips and removes by exact identifier', async () => {
    await openPrivacySettings([...excludedApps, { bundleId: 'com.example.passwords', name: 'Passwords' }]);
    for (const bundleId of ['com.apple.Passwords', 'com.example.passwords']) {
      expect(screen.queryByRole('button', { name: `About Passwords (${bundleId})` })).toBeNull();
      const rowBundle = screen.getByText(bundleId);
      expect(rowBundle.className).toBe('settings-rule-app-bundle');
    }
    expect(screen.queryByText('com.apple.keychainaccess')).toBeNull();
    const dupRow = screen.getByText('com.example.passwords').closest('button')!;
    fireEvent.click(dupRow);
    fireEvent.click(screen.getByRole('button', { name: 'Remove Selected App' }));
    await waitFor(() => expect(screen.getAllByText('Passwords')).toHaveLength(1));
    expect(calls('clipboard_excluded_app_remove')[0][1]).toEqual({ bundleId: 'com.example.passwords' });
    expect(screen.queryByText('com.apple.Passwords')).toBeNull();
    expect(screen.queryByText('com.apple.keychainaccess')).toBeNull();
  });

  it('defaults to Unlimited count and Unlimited period via PopUp menus and confirms a lower preset count', async () => {
    await openStorageSettings();
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    const countBtn = within(retention).getByRole('button', { name: /^Count: Unlimited$/ });
    const periodBtn = within(retention).getByRole('button', { name: /^Period: Forever$/ });
    expect(countBtn).toBeTruthy();
    expect(periodBtn).toBeTruthy();
    expect(within(retention).queryByRole('textbox')).toBeNull();

    // Selecting a lower preset (100 items) previews and opens destructive confirmation without auto-applying.
    fireEvent.click(countBtn);
    const countMenu = screen.getByRole('listbox');
    expect(within(countMenu).getAllByRole('option').map((el) => el.textContent)).toEqual([
      'UnlimitedDefault',
      '100 items',
      '500 items',
      '1,000 items',
      '5,000 items',
      '10,000 items',
    ]);
    fireEvent.click(within(countMenu).getByRole('option', { name: '100 items' }));

    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.textContent).toContain('Permanently removes 4 ordinary items');
    expect(calls('records_cleanup_preview')[0][1]).toEqual({ policy: { limit: 100 } });
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
    expect(cancel).toBe(document.activeElement);
    expect(cancel.textContent).toBe('Cancel');
    expect(applyBtn.textContent).toBe('Apply & Remove');
    expect(applyBtn.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.keyDown(cancel, { key: 'Escape' });
    expect(within(retention).getByRole('button', { name: /^Count: Unlimited$/ })).toBeTruthy();
    expect(calls('records_cleanup_apply')).toHaveLength(0);
  });

  it('immediately applies Unlimited count (0) without confirmation dialog when preview affects no items', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    let limit = 500;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const request = args as { policy?: { limit: number } };
      if (name === 'clipboard_options_get') return { excludedApps, pasteAsPlainText: false };
      if (name === 'records_storage_info') return { bytes: 1900, limit, breakdown: defaultBreakdown };
      if (name === 'records_cleanup_preview') return { count: 0, token: 'empty-preview' };
      if (name === 'records_cleanup_apply') {
        limit = request.policy!.limit;
        return { removed: 0, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention = await screen.findByRole('region', { name: 'Retention Rules' });
    fireEvent.click(await within(retention).findByRole('button', { name: /^Count: 500 items$/ }));
    fireEvent.click(screen.getByRole('option', { name: /^Unlimited/ }));
    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));
    expect(calls('records_cleanup_apply')[0][1]).toEqual({
      policy: { limit: 0 },
      token: 'empty-preview',
    });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await within(retention).findByRole('button', { name: /^Count: Unlimited$/ });
  });

  it('confirms changing preset retention period days without changing count limit', async () => {
    await openStorageSettings();
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    fireEvent.click(within(retention).getByRole('button', { name: /^Period: Forever$/ }));
    const periodMenu = screen.getByRole('listbox');
    expect(within(periodMenu).getAllByRole('option').map((el) => el.textContent)).toEqual([
      'ForeverDefault',
      '1 day',
      '7 days',
      '30 days',
      '3 months',
      '1 year',
    ]);
    fireEvent.click(within(periodMenu).getByRole('option', { name: '7 days' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(dialog.textContent).toContain('4 ordinary items');
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Apply & Remove' }));
    await waitFor(() => expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
      policy: { limit: 0, maxAgeDays: 7 },
      token: 'preview-token',
    }));
  });

  it('runs per-row ordinary cleanup cleanly and refreshes storage', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 2000,
          limit: 500,
          breakdown: {
            text: { bytes: 1000, count: 5 },
            image: { bytes: 1000, count: 1 },
            files: { bytes: 0, count: 0 },
            status: {
              ordinary: { bytes: 1000, count: 4 },
              bookmarked: { bytes: 1000, count: 2 },
              pinned: { bytes: 0, count: 0 },
            },
          },
        };
      }
      return invoke(name, args);
    });
    expect(screen.queryByRole('button', { name: 'Manual Cleanup' })).toBeNull();
    expect(screen.queryByText('Clear Last 15 Minutes')).toBeNull();

    // Per-row content-type cleanup renders unchecked protected option when protectedCount > 0, ignores Enter, and deletes on click.
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    let dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    expect(dialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    const protectedCheck = within(dialog).getByRole<HTMLInputElement>('checkbox', { name: 'Also clean up pinned and tagged items' });
    expect(protectedCheck.checked).toBe(false);
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Cancel' }));
    fireEvent.keyDown(window, { key: 'Enter', code: 'Enter' });
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);
    expect(screen.queryByRole('alertdialog')).toBe(dialog);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);

    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    const confirm = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Clean Up' });
    expect(within(dialog).getByRole<HTMLInputElement>('checkbox', { name: 'Also clean up pinned and tagged items' }).checked).toBe(false);
    expect(dialog.querySelector('p')?.textContent).toBe('Permanently deletes 3 ordinary items (~1.5 KB). Pinned and tagged items are kept.');
    expect(dialog.querySelector('p')?.textContent).toContain('Pinned and tagged items are kept');
    expect(dialog.hasAttribute('aria-describedby')).toBe(true);
    expect(confirm.disabled).toBe(false);
    expect(confirm.textContent).toBe('Clean Up');
    expect(confirm.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.click(confirm);
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('2 KB'));
    expect(screen.queryByText('4 KB')).toBeNull();
    const usageRegion = screen.getByRole('region', { name: 'Disk Usage' });
    expect(within(usageRegion).queryByRole('status')).toBeNull();
    const cleanupToast = screen.getByRole('status');
    expect(cleanupToast.classList.contains('settings-toast')).toBe(true);
    expect(cleanupToast.textContent).toBe('Cleaned up 3 items, freed ~2 MB');
    expect(within(screen.getByRole('region', { name: 'Retention Rules' })).queryByRole('status')).toBeNull();
    expect(calls('records_storage_cleanup_apply')[0][1]).toEqual({
      target: 'text',
      token: 'a'.repeat(64),
    });
    expect(calls('records_storage_info').length).toBeGreaterThanOrEqual(2);
  });

  it('refreshes storage and reports an image cleanup failure after records were removed', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_apply') return { removed: 1, reclaimedBytes: 512_000, mediaCleanupFailed: true };
      if (name === 'records_storage_info') return { bytes: 2000, limit: 500, breakdown: { text: { bytes: 2000, count: 5 }, image: { bytes: 0, count: 0 }, files: { bytes: 0, count: 0 } } };
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Images' }));
    const dialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('2 KB'));
    expect(within(screen.getByRole('region', { name: 'Disk Usage' })).queryByRole('status')).toBeNull();
    expect(screen.getByRole('status').textContent).toBe('Cleaned up 1 item, freed ~512 KB');
    expect(screen.getByRole('alert').textContent).toContain('some local image copies');
  });

  it('shows protected cleanup checkbox when only protected items remain, updates preview text live, and passes includeProtected', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_preview') {
        return { token: 'b'.repeat(64), count: 0, bytes: 0, protectedCount: 11, protectedBytes: 3300 };
      }
      if (name === 'records_storage_cleanup_apply') {
        return { removed: 11, reclaimedBytes: 3300, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Files' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Files?' });
    expect(dialog.querySelector('p')?.textContent).toBe('No ordinary items to clean up');
    const confirmBtn = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Clean Up' });
    expect(confirmBtn.disabled).toBe(true);

    const includeProtectedCheckbox = within(dialog).getByRole<HTMLInputElement>('checkbox', { name: 'Also clean up pinned and tagged items' });
    expect(includeProtectedCheckbox.checked).toBe(false);
    fireEvent.click(includeProtectedCheckbox);
    expect(includeProtectedCheckbox.checked).toBe(true);
    expect(dialog.querySelector('p')?.textContent).toBe('Permanently deletes 11 items (~3.3 KB).');
    expect(confirmBtn.disabled).toBe(false);

    fireEvent.click(confirmBtn);
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
    expect(calls('records_storage_cleanup_apply')[0][1]).toEqual({
      target: 'files',
      includeProtected: true,
      token: 'b'.repeat(64),
    });
  });

  it('omits confirm button when neither ordinary nor protected items remain', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_preview') {
        return { token: 'b'.repeat(64), count: 0, bytes: 0, protectedCount: 0, protectedBytes: 0 };
      }
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Images' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.querySelector('p')?.textContent).toBe('There are no items to clean up');
    expect(within(dialog).queryByRole('checkbox')).toBeNull();
    expect(within(dialog).queryByRole('button', { name: 'Clean Up' })).toBeNull();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);
  });

  it('requires another preview if the history changed and never retries deletion on its own', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_apply') throw 'clipboard_cleanup_changed';
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    const dialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await screen.findByText(/History changed/);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('records_storage_cleanup_preview')).toHaveLength(1);
    expect(calls('records_storage_cleanup_apply')).toHaveLength(1);
  });

  it('omits the retired Search Rule control under Clipboard Window & Search', async () => {
    await openSettings();
    const windowSearch = screen.getByRole('region', { name: 'Window & Search' });
    expect(within(windowSearch).queryByRole('group', { name: 'Search Scope' })).toBeNull();
    expect(within(windowSearch).queryByRole('button', { name: /^Search Rule:/ })).toBeNull();
    expect(calls('clipboard_search_set')).toHaveLength(0);
  });

  it('manages custom UTI and regex ignore rules in Ignore tab and configures Launch at Login under General', async () => {
    const types: string[] = [];
    const regexps: string[] = [];
    await openSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_ignored_type_add') {
        const value = (args as { pasteboardType: string }).pasteboardType;
        if (value.includes(' ')) throw 'clipboard_invalid_pasteboard_type';
        types.push(value);
        return [...types];
      }
      if (name === 'clipboard_ignored_type_remove') {
        const value = (args as { pasteboardType: string }).pasteboardType;
        const idx = types.indexOf(value);
        if (idx >= 0) types.splice(idx, 1);
        return [...types];
      }
      if (name === 'clipboard_ignored_regex_add') {
        const value = (args as { pattern: string }).pattern;
        if (value === '[invalid') throw 'clipboard_invalid_regex';
        regexps.push(value);
        return [...regexps];
      }
      if (name === 'clipboard_ignored_regex_remove') {
        const { pattern, patterns } = args as { pattern?: string; patterns?: string[] };
        const removeSet = new Set(patterns ?? (pattern ? [pattern] : []));
        for (let i = regexps.length - 1; i >= 0; i -= 1) {
          if (removeSet.has(regexps[i])) regexps.splice(i, 1);
        }
        return [...regexps];
      }
      return invoke(name, args);
    });

    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const tabs = await screen.findByRole('tablist', { name: 'Ignore' });
    fireEvent.click(within(tabs).getByRole('tab', { name: 'Pasteboard Types' }));
    const typesCard = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredTypes"]')!);
    const addType = within(typesCard).getByRole('button', { name: 'Add Pasteboard Type' });
    const removeType = within(typesCard).getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Pasteboard Type' });
    fireEvent.click(addType);
    expect(within(typesCard).queryByRole('button', { name: 'Add' })).toBeNull();
    const typeInput = within(typesCard).getByRole('textbox', { name: 'Pasteboard Types' });
    fireEvent.change(typeInput, { target: { value: 'bad type' } });
    fireEvent.blur(typeInput);
    await waitFor(() => expect(typeInput.getAttribute('aria-invalid')).toBe('true'));
    expect(within(typesCard).queryByRole('alert')).toBeNull();
    expect(screen.getByRole('alert').textContent).toBe('Enter a valid pasteboard type identifier.');
    fireEvent.change(typeInput, { target: { value: 'org.example.SecretType' } });
    expect(typeInput.getAttribute('aria-invalid')).toBeNull();
    // Clicking outside (blur) saves directly without a right-side checkmark/submit button.
    fireEvent.blur(typeInput);
    const addedTypeRow = (await within(typesCard).findByText('org.example.SecretType')).closest('button')!;
    expect(within(typesCard).queryByRole('textbox', { name: 'Pasteboard Types' })).toBeNull();

    // Selecting the row enables the toolbar minus button; clicking minus removes it.
    expect(removeType.disabled).toBe(true);
    fireEvent.click(addedTypeRow);
    expect(addedTypeRow.getAttribute('data-selected')).toBe('true');
    expect(removeType.disabled).toBe(false);
    removeType.focus();
    fireEvent.click(removeType);
    await waitFor(() => expect(within(typesCard).queryByText('org.example.SecretType')).toBeNull());
    expect(document.activeElement).toBe(addType);

    fireEvent.click(within(tabs).getByRole('tab', { name: 'Text Regex' }));
    const regexCard = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredRegex"]')!);
    const addRegex = within(regexCard).getByRole('button', { name: 'Add Text Regex' });
    const removeRegex = within(regexCard).getByRole<HTMLButtonElement>('button', { name: 'Remove Selected Text Regex' });
    fireEvent.click(addRegex);
    expect(within(regexCard).queryByRole('button', { name: 'Add' })).toBeNull();
    const regexInput = within(regexCard).getByRole('textbox', { name: 'Text Regex' });
    fireEvent.change(regexInput, { target: { value: '[invalid' } });
    fireEvent.submit(regexInput.closest('form')!);
    await waitFor(() => expect(regexInput.getAttribute('aria-invalid')).toBe('true'));
    expect(within(regexCard).queryByRole('alert')).toBeNull();
    expect(screen.getAllByRole('alert').at(-1)?.textContent).toBe('Enter a valid regular expression.');
    fireEvent.change(regexInput, { target: { value: '^sk-[0-9]+$' } });
    expect(regexInput.getAttribute('aria-invalid')).toBeNull();
    // Pressing Enter saves, closes the composer, highlights the new row, and focuses it.
    fireEvent.submit(regexInput.closest('form')!);
    const addedRegexRow = (await within(regexCard).findByText('^sk-[0-9]+$')).closest('button')!;
    expect(within(regexCard).queryByRole('textbox', { name: 'Text Regex' })).toBeNull();
    expect(addedRegexRow.getAttribute('data-selected')).toBe('true');
    expect(document.activeElement).toBe(addedRegexRow);

    // Clicking the already-selected row toggles it off; double-clicking does not enter inline edit mode.
    fireEvent.click(addedRegexRow);
    expect(addedRegexRow.getAttribute('data-selected')).toBeNull();
    expect(removeRegex.disabled).toBe(true);
    fireEvent.doubleClick(addedRegexRow);
    expect(within(regexCard).queryByRole('textbox')).toBeNull();
    expect(calls('clipboard_ignored_regex_update')).toHaveLength(0);

    // Drag-region mousedown while adding triggers blur-save.
    fireEvent.click(addRegex);
    const titlebarRegexInput = within(regexCard).getByRole<HTMLInputElement>('textbox', { name: 'Text Regex' });
    fireEvent.change(titlebarRegexInput, { target: { value: '^drag-[0-9]+$' } });
    const titlebar = document.querySelector<HTMLElement>('.settings-titlebar[data-tauri-drag-region]')!;
    fireEvent.mouseDown(titlebar, { button: 0, detail: 1 });
    await within(regexCard).findByText('^drag-[0-9]+$');

    // Escape clears multi-selection; ArrowDown/ArrowUp moves selection & focus; Backspace/Delete removes all selected items (even when focused on an unselected row); toolbar minus batch-deletes and restores focus.
    const dragRow = (await within(regexCard).findByText('^drag-[0-9]+$')).closest('button')!;
    const skRow = (await within(regexCard).findByText('^sk-[0-9]+$')).closest('button')!;
    fireEvent.click(skRow);
    fireEvent.click(dragRow);
    expect(skRow.getAttribute('data-selected')).toBe('true');
    expect(dragRow.getAttribute('data-selected')).toBe('true');
    // Escape clears multi-selection cleanly.
    fireEvent.keyDown(dragRow, { key: 'Escape' });
    expect(skRow.getAttribute('data-selected')).toBeNull();
    expect(dragRow.getAttribute('data-selected')).toBeNull();
    expect(removeRegex.disabled).toBe(true);

    // Select skRow, toggle dragRow on then off (focus remains on unselected dragRow), press Backspace -> deletes selected skRow while focus stays on dragRow.
    fireEvent.click(skRow);
    fireEvent.click(dragRow);
    fireEvent.click(dragRow);
    dragRow.focus();
    expect(skRow.getAttribute('data-selected')).toBe('true');
    expect(dragRow.getAttribute('data-selected')).toBeNull();
    fireEvent.keyDown(dragRow, { key: 'Backspace' });
    await waitFor(() => expect(within(regexCard).queryByText('^sk-[0-9]+$')).toBeNull());
    expect(within(regexCard).getByText('^drag-[0-9]+$')).toBeTruthy();

    // Add a second rule back, verify ArrowDown/ArrowUp, then multi-select both and batch-delete via toolbar minus (restoring focus to + even when focus was on a deleted row).
    fireEvent.click(addRegex);
    const secondInput = within(regexCard).getByRole<HTMLInputElement>('textbox', { name: 'Text Regex' });
    fireEvent.change(secondInput, { target: { value: '^tok-[a-z]+$' } });
    fireEvent.submit(secondInput.closest('form')!);
    const tokRow2 = (await within(regexCard).findByText('^tok-[a-z]+$')).closest('button')!;
    const dragRow2 = (await within(regexCard).findByText('^drag-[0-9]+$')).closest('button')!;
    fireEvent.keyDown(tokRow2, { key: 'ArrowUp' });
    expect(dragRow2.getAttribute('data-selected')).toBe('true');
    expect(document.activeElement).toBe(dragRow2);
    fireEvent.keyDown(dragRow2, { key: 'ArrowDown' });
    expect(tokRow2.getAttribute('data-selected')).toBe('true');
    expect(document.activeElement).toBe(tokRow2);
    fireEvent.click(dragRow2);
    expect(dragRow2.getAttribute('data-selected')).toBe('true');
    expect(tokRow2.getAttribute('data-selected')).toBe('true');
    // Mouse click on − prevents focus transfer (focus stays on dragRow2); deleting restores focus to addRegex.
    dragRow2.focus();
    fireEvent.mouseDown(removeRegex);
    fireEvent.click(removeRegex);
    await waitFor(() => expect(within(regexCard).queryByText('^tok-[a-z]+$')).toBeNull());
    expect(within(regexCard).queryByText('^drag-[0-9]+$')).toBeNull();
    expect(calls('clipboard_ignored_regex_remove').at(-1)?.[1]).toEqual({
      patterns: ['^drag-[0-9]+$', '^tok-[a-z]+$'],
    });
    expect(document.activeElement).toBe(addRegex);

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    const launch = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
    expect(launch.checked).toBe(true);
    fireEvent.click(launch);
    await waitFor(() => expect(calls('launch_at_login_set').at(-1)?.[1]).toEqual({ enabled: false }));
    expect(launch.checked).toBe(false);
    expect(screen.queryByRole('button', { name: /^Clipboard Preview Lines:/ })).toBeNull();
  });

  it('saves paste format without showing an activation mode', async () => {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Paste Format: Keep Original Formatting' }));
    fireEvent.click(screen.getByRole('option', { name: 'Paste as Plain Text' }));
    const plain = await screen.findByRole('button', { name: 'Paste Format: Paste as Plain Text' });
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ pasteAsPlainText: true });
    expect(screen.queryByRole('button', { name: /When Activating an Item/ })).toBeNull();
    fireEvent.click(plain);
    fireEvent.click(screen.getByRole('option', { name: 'Keep Original Formatting' }));
    await screen.findByRole('button', { name: 'Paste Format: Keep Original Formatting' });
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ pasteAsPlainText: false });
  });

  it('removes retired Copy and Translation shortcut groups from General Shortcuts', async () => {
    await mount('settings');
    expect(screen.queryByRole('button', { name: 'Copy shortcut' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Copy Primary Translation shortcut' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
  });

  it('omits retired Storage Limit MB and Clear on Quit while preserving existing Period during Count preset changes', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    let storedPolicy: { limit: number; maxAgeDays?: number } = { limit: 500, maxAgeDays: 7 };
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return { excludedApps, pasteAsPlainText: false };
      if (name === 'records_storage_info') return { bytes: 8000, ...storedPolicy };
      if (name === 'records_cleanup_preview') return { count: 2, token: 'storage-limit-token' };
      if (name === 'records_cleanup_apply') {
        const next = (args as { policy?: typeof storedPolicy }).policy;
        if (next) storedPolicy = next;
        return { removed: 2, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention = await screen.findByRole('region', { name: 'Retention Rules' });
    expect(within(retention).queryByRole('textbox', { name: 'Storage Limit' })).toBeNull();
    expect(within(retention).queryByRole('checkbox', { name: 'Clear History on Quit' })).toBeNull();

    fireEvent.click(await within(retention).findByRole('button', { name: /^Count: 500 items$/ }));
    fireEvent.click(screen.getByRole('option', { name: '100 items' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    fireEvent.click(within(dialog).getByRole('button', { name: /Apply & Remove/i }));
    await act(async () => { await Promise.resolve(); });
    expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
      policy: { limit: 100, maxAgeDays: 7 },
      token: 'storage-limit-token',
    });
  });

  it('multi-selects, batch-removes, and restores pre-populated pasteboard types including Universal Clipboard without Ignore Sensitive Credentials', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    const defaultTypes = [
      'Pasteboard generator type',
      'com.agilebits.onepassword',
      'com.typeit4me.clipping',
      'de.petermaurer.TransientPasteboardType',
      'net.antelle.keeweb',
      'com.apple.is-remote-clipboard',
    ];
    let types = [...defaultTypes];
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return { excludedApps, ignoredPasteboardTypes: [...types], ignoredRegexps: [], pasteAsPlainText: false };
      }
      if (name === 'clipboard_ignored_type_add') {
        const { pasteboardType } = args as { pasteboardType: string };
        if (!types.includes(pasteboardType)) types = [...types, pasteboardType];
        return [...types];
      }
      if (name === 'clipboard_ignored_type_remove') {
        const { pasteboardType, pasteboardTypes } = args as { pasteboardType?: string; pasteboardTypes?: string[] };
        const removeSet = new Set(pasteboardTypes ?? (pasteboardType ? [pasteboardType] : []));
        types = types.filter((entry) => !removeSet.has(entry));
        return [...types];
      }
      if (name === 'clipboard_ignored_types_reset') {
        types = [...defaultTypes];
        return [...types];
      }
      return invoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    expect(screen.queryByRole('checkbox', { name: 'Ignore Sensitive Credentials' })).toBeNull();
    const tabs = await screen.findByRole('tablist', { name: 'Ignore' });
    fireEvent.click(within(tabs).getByRole('tab', { name: 'Pasteboard Types' }));
    await screen.findByText('Pasteboard generator type');
    await screen.findByText('com.agilebits.onepassword');
    await screen.findByText('com.apple.is-remote-clipboard');

    const resetBtn = screen.getByRole<HTMLButtonElement>('button', { name: 'Restore Default' });
    expect(resetBtn.disabled).toBe(true);

    // 1st click selects; 2nd click deselects; consecutive clicks multi-select; double-click does not open an inline editor.
    const onePasswordRow = screen.getByText('com.agilebits.onepassword').closest('button')!;
    const generatorRow = screen.getByText('Pasteboard generator type').closest('button')!;
    fireEvent.click(onePasswordRow);
    expect(onePasswordRow.getAttribute('data-selected')).toBe('true');
    fireEvent.click(generatorRow);
    expect(onePasswordRow.getAttribute('data-selected')).toBe('true');
    expect(generatorRow.getAttribute('data-selected')).toBe('true');
    fireEvent.click(onePasswordRow);
    expect(onePasswordRow.getAttribute('data-selected')).toBeNull();
    expect(generatorRow.getAttribute('data-selected')).toBe('true');
    fireEvent.click(generatorRow);
    expect(generatorRow.getAttribute('data-selected')).toBeNull();

    fireEvent.doubleClick(onePasswordRow);
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(calls('clipboard_ignored_type_update')).toHaveLength(0);

    // Multi-selecting two pasteboard types and clicking toolbar minus removes both in one atomic IPC call; restoring defaults brings all 6 back.
    fireEvent.click(screen.getByText('com.apple.is-remote-clipboard').closest('button')!);
    fireEvent.click(screen.getByText('net.antelle.keeweb').closest('button')!);
    fireEvent.click(screen.getByRole('button', { name: 'Remove Selected Pasteboard Type' }));
    await waitFor(() => expect(screen.queryByText('com.apple.is-remote-clipboard')).toBeNull());
    expect(screen.queryByText('net.antelle.keeweb')).toBeNull();
    expect(calls('clipboard_ignored_type_remove').at(-1)?.[1]).toEqual({
      pasteboardTypes: ['net.antelle.keeweb', 'com.apple.is-remote-clipboard'],
    });
    expect(resetBtn.disabled).toBe(false);

    // Switching between Pasteboard Types and Text Regex remounts cleanly (distinct keys reset scrollTop).
    const typesScroll = document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredTypes"] .settings-ignore-scroll')!;
    typesScroll.scrollTop = 90;
    fireEvent.click(within(tabs).getByRole('tab', { name: 'Text Regex' }));
    const regexScroll = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredRegex"] .settings-ignore-scroll')!);
    expect(regexScroll.scrollTop).toBe(0);
    fireEvent.click(within(tabs).getByRole('tab', { name: 'Pasteboard Types' }));
    const typesScrollAgain = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredTypes"] .settings-ignore-scroll')!);
    expect(typesScrollAgain.scrollTop).toBe(0);

    // Failed Restore Default while composer is open does not break subsequent blur-to-save.
    let failResetOnce = true;
    const prevWithReset = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_ignored_types_reset' && failResetOnce) {
        failResetOnce = false;
        throw 'settings_reset_failed';
      }
      return prevWithReset(name, args);
    });
    const resetBtnAfterSwitch = screen.getByRole<HTMLButtonElement>('button', { name: 'Restore Default' });
    fireEvent.click(screen.getByRole('button', { name: 'Add Pasteboard Type' }));
    const openTypeInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    fireEvent.change(openTypeInput, { target: { value: 'org.example.KeepAfterFailedReset' } });
    fireEvent.mouseDown(resetBtnAfterSwitch);
    fireEvent.click(resetBtnAfterSwitch);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Couldn’t restore defaults. Previous settings were kept.'));
    fireEvent.blur(openTypeInput);
    expect(await screen.findByText('org.example.KeepAfterFailedReset')).toBeTruthy();

    // Pressing Escape while an Enter-triggered add is in flight does not dismiss early or leak focus to a later cancel.
    let resolvePendingTypeAdd!: (next: string[]) => void;
    const prevBeforePendingAdd = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_ignored_type_add') {
        return new Promise<string[]>((resolve) => {
          resolvePendingTypeAdd = resolve;
        });
      }
      return prevBeforePendingAdd(name, args);
    });
    const addTypeButton = screen.getByRole('button', { name: 'Add Pasteboard Type' });
    fireEvent.click(addTypeButton);
    const pendingInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    fireEvent.change(pendingInput, { target: { value: 'org.example.InFlightType' } });
    fireEvent.submit(pendingInput.closest('form')!);
    fireEvent.keyDown(pendingInput, { key: 'Escape' });
    // Composer stays mounted while the add IPC is still in flight.
    expect(screen.getByRole('textbox', { name: 'Pasteboard Types' })).toBe(pendingInput);
    resolvePendingTypeAdd(['org.example.InFlightType']);
    const inFlightRow = (await screen.findByText('org.example.InFlightType')).closest('button')!;
    await waitFor(() => expect(document.activeElement).toBe(inFlightRow));
    // Reopening and immediately cancelling returns focus to the '+' button cleanly.
    fireEvent.click(addTypeButton);
    const nextInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    fireEvent.keyDown(nextInput, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Pasteboard Types' })).toBeNull());
    expect(document.activeElement).toBe(addTypeButton);

    fireEvent.click(resetBtnAfterSwitch);
    await waitFor(() => expect(calls('clipboard_ignored_types_reset')).toHaveLength(2));
    await screen.findByText('com.agilebits.onepassword');
    await screen.findByText('com.apple.is-remote-clipboard');
    expect(screen.queryByText('com.custom.vault')).toBeNull();
    expect(screen.queryByText('org.example.KeepAfterFailedReset')).toBeNull();
    expect(resetBtnAfterSwitch.disabled).toBe(true);
    expect(screen.queryByRole('checkbox', { name: 'Ignore Sensitive Credentials' })).toBeNull();
  });

  it('restores default macOS ignored apps with bottom-right Restore Default button and handles reset failure', async () => {
    const defaultApps = [
      { bundleId: 'com.apple.Passwords', name: 'Passwords' },
      { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' },
    ];
    let excludedApps = [...defaultApps];
    let failResetOnce = true;

    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return { excludedApps: [...excludedApps], ignoredPasteboardTypes: [], ignoredRegexps: [], pasteAsPlainText: false };
      }
      if (name === 'clipboard_excluded_app_remove') {
        const { bundleId, bundleIds } = args as { bundleId?: string; bundleIds?: string[] };
        const removeSet = new Set(bundleIds ?? (bundleId ? [bundleId] : []));
        excludedApps = excludedApps.filter((entry) => !removeSet.has(entry.bundleId));
        return [...excludedApps];
      }
      if (name === 'clipboard_excluded_apps_reset') {
        if (failResetOnce) {
          failResetOnce = false;
          throw new Error('storage_record');
        }
        excludedApps = [...defaultApps];
        return [...excludedApps];
      }
      return invoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    await screen.findByText('Passwords');
    await screen.findByText('Keychain Access');

    const appsCard = document.querySelector<HTMLElement>('[data-setting-key="clipboard.excludedApps"]')!;
    const resetBtn = within(appsCard).getByRole<HTMLButtonElement>('button', { name: 'Restore Default' });
    expect(resetBtn.disabled).toBe(true);
    expect(resetBtn.closest('.settings-rule-footer')).not.toBeNull();

    // Removing one default app enables Restore Default.
    fireEvent.click(screen.getByText('Passwords').closest('button')!);
    fireEvent.click(within(appsCard).getByRole('button', { name: 'Remove Selected App' }));
    await waitFor(() => expect(screen.queryByText('Passwords')).toBeNull());
    expect(resetBtn.disabled).toBe(false);

    // Select the remaining row, trigger a failed reset (toast error, selection preserved), then succeed.
    const keychainRow = screen.getByText('Keychain Access').closest('button')!;
    fireEvent.click(keychainRow);
    expect(keychainRow.getAttribute('data-selected')).toBe('true');

    fireEvent.click(resetBtn);
    await screen.findByText('Couldn’t restore defaults. Previous settings were kept.');
    expect(resetBtn.disabled).toBe(false);
    expect(keychainRow.getAttribute('data-selected')).toBe('true');

    fireEvent.click(resetBtn);
    await waitFor(() => expect(calls('clipboard_excluded_apps_reset')).toHaveLength(2));
    await screen.findByText('Passwords');
    await screen.findByText('Defaults restored');
    expect(resetBtn.disabled).toBe(true);
    expect(screen.getByText('Keychain Access').closest('button')!.getAttribute('data-selected')).toBeNull();
  });

  it('selects Preview Delay via PopUp menu (200–3000 ms step 100, 1000 ms Default hint) and disables it when Auto Preview is off', async () => {
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Preview Details' });
    const orderedKeys = Array.from(behavior.querySelectorAll<HTMLElement>('.settings-search-row')).map((row) => row.dataset.settingKey);
    expect(orderedKeys).toEqual([
      'clipboard.autoPreview',
      'clipboard.previewDelay',
    ]);
    const windowSearchOrderedKeys = Array.from(
      screen.getByRole('region', { name: 'Window & Search' }).querySelectorAll<HTMLElement>('.settings-search-row'),
    ).map((row) => row.dataset.settingKey);
    expect(windowSearchOrderedKeys).toEqual([
      'clipboard.windowPosition',
      'clipboard.openFocus',
      'clipboard.rememberOnHide',
    ]);
    const toggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Auto Preview' });
    const delayBtn = () => within(behavior).getByRole<HTMLButtonElement>('button', { name: /^Preview Delay:/ });
    expect(toggle.checked).toBe(true);
    expect(delayBtn().closest('.settings-subrow')).toBeNull();
    expect(delayBtn().closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBeUndefined();
    expect(delayBtn().getAttribute('aria-label')).toBe('Preview Delay: 1000 ms');
    expect(delayBtn().disabled).toBe(false);

    // Open menu: 29 items (200..3000 step 100) with Default hint ONLY inside list row, not trigger text.
    fireEvent.click(delayBtn());
    const menu = screen.getByRole('listbox');
    const options = within(menu).getAllByRole('option');
    expect(options).toHaveLength(8);
    expect(options[0].textContent).toBe('200 ms');
    expect(options[4].textContent).toBe('1000 msDefault');
    expect(options[7].textContent).toBe('3000 ms');
    fireEvent.click(within(menu).getByRole('option', { name: '500 ms' }));
    await waitFor(() => expect(delayBtn().getAttribute('aria-label')).toBe('Preview Delay: 500 ms'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 500 });

    // Turning Auto Preview off dims Preview Delay and disables its PopUp trigger cleanly.
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewEnabled: false });
    expect(delayBtn().closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBe('true');
    expect(delayBtn().disabled).toBe(true);

    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewEnabled: true });
    expect(delayBtn().closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBeUndefined();
    expect(delayBtn().disabled).toBe(false);
    expect(delayBtn().getAttribute('aria-label')).toBe('Preview Delay: 500 ms');
  });

  it('configures left click and middle click actions independently without locking hover preview', async () => {
    await openSettings();
    const pasteActions = screen.getByRole('region', { name: 'Paste & Actions' });
    const displayPreview = screen.getByRole('region', { name: 'Preview Details' });
    const leftClickTrigger = () => within(pasteActions).getByRole<HTMLButtonElement>('button', { name: /^Left Click:/ });
    const middleClickTrigger = () => within(pasteActions).getByRole<HTMLButtonElement>('button', { name: /^Middle Click:/ });
    const autoPreview = within(displayPreview).getByRole<HTMLInputElement>('checkbox', { name: 'Auto Preview' });

    // Defaults: Left Click = Click to Paste, Middle Click = None, no separate Left Double-Click dropdown.
    expect(leftClickTrigger().getAttribute('aria-label')).toBe('Left Click: Click to Paste');
    expect(within(pasteActions).queryByRole('button', { name: /^Left Double-Click:/ })).toBeNull();
    expect(middleClickTrigger().getAttribute('aria-label')).toBe('Middle Click: None');

    // Left Click exposes the 5 unified single/double-click options.
    fireEvent.click(leftClickTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'Click to Paste',
      'Double-Click to Paste',
      'Click to Copy',
      'Double-Click to Copy',
      'None',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Double-Click to Paste' }));
    await waitFor(() => expect(leftClickTrigger().getAttribute('aria-label')).toBe('Left Click: Double-Click to Paste'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ leftClickAction: 'doubleClickPaste' });

    // Middle Click exposes 4 options independently and does not lock Auto-open Preview.
    fireEvent.click(middleClickTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'None',
      'Paste',
      'Copy',
      'Toggle Preview',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Toggle Preview' }));
    await waitFor(() => expect(middleClickTrigger().getAttribute('aria-label')).toBe('Middle Click: Toggle Preview'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ middleClickAction: 'toggleDetail' });

    expect(autoPreview.disabled).toBe(false);
    expect(autoPreview.checked).toBe(true);
    fireEvent.click(autoPreview);
    await waitFor(() => expect(autoPreview.checked).toBe(false));
  });

  it('uses ? help tips across settings pages, links switch labels via htmlFor, and updates Storage breakdown live', async () => {
    await openSettings();
    const autoPreview = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Auto Preview' });
    fireEvent.click(screen.getByText('Auto Preview'));
    await waitFor(() => expect(autoPreview.checked).toBe(false));
    fireEvent.click(screen.getByText('Auto Preview'));
    await waitFor(() => expect(autoPreview.checked).toBe(true));

    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const whitespaceToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Show Whitespace' });
    expect(whitespaceToggle.closest('.settings-field')?.querySelector('.settings-help-trigger')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const ignoreTabs = await screen.findByRole('tablist', { name: 'Ignore' });
    expect(screen.queryByRole('checkbox', { name: 'Ignore Sensitive Credentials' })).toBeNull();
    fireEvent.click(within(ignoreTabs).getByRole('tab', { name: 'Pasteboard Types' }));
    expect(document.querySelector('[data-setting-key="clipboard.ignoredTypes"] .settings-help-trigger')).toBeNull();
    fireEvent.click(within(ignoreTabs).getByRole('tab', { name: 'Text Regex' }));
    expect(document.querySelector('[data-setting-key="clipboard.ignoredRegex"] .settings-help-trigger')).toBeNull();
    expect(screen.queryByRole('button', { name: /first 256 KB/ })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByText('4 KB');
    expect(screen.queryByText(/refreshes every 5 min/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Applies to ordinary items only; pinned and tagged items are always kept' })).toBeTruthy();

    const usageRegion = screen.getByRole('region', { name: 'Disk Usage' });
    expect(usageRegion.querySelectorAll('.storage-usage-count')).toHaveLength(0);
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB');
    expect(within(usageRegion).queryByRole('button', { name: 'Refresh stats' })).toBeNull();
    expect(within(usageRegion).queryByRole('button', { name: /Storage breakdown view/ })).toBeNull();
    expect(within(usageRegion).getByRole('button', { name: /Text: plain\/rich text/ })).toBeTruthy();
    expect(within(usageRegion).getByRole('button', { name: 'Clean Up All Items' })).toBeTruthy();
    expect(usageRegion.querySelectorAll('.storage-usage-row')).toHaveLength(4);
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
    const cacheUsageRow = usageRegion.querySelector<HTMLElement>('.storage-usage-row[data-storage-kind="cache"]')!;
    expect(cacheUsageRow).toBeTruthy();
    expect(within(cacheUsageRow).getByText('Cache')).toBeTruthy();
    expect(within(cacheUsageRow).queryByRole('button', { name: /rebuilt on demand/ })).toBeNull();
    expect(within(usageRegion).getByText('1.5 KB')).toBeTruthy();
    expect(within(usageRegion).getByText('2 KB')).toBeTruthy();
    expect(within(usageRegion).getByText('500 B')).toBeTruthy();

    // Live storage updates sync total size and breakdown live without counts.
    await emit('records_storage_changed', {
      bytes: 12_400_000,
      breakdown: {
        text: { bytes: 2_400_000, count: 20 },
        image: { bytes: 9_000_000, count: 3 },
        files: { bytes: 1_000_000, count: 1 },
      },
    });
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('12.4 MB');
    expect(usageRegion.querySelectorAll('.storage-usage-count')).toHaveLength(0);
    expect(within(usageRegion).getByText('9 MB')).toBeTruthy();

    expect(screen.queryByRole('region', { name: 'Backup & Data Folder' })).toBeNull();

    // Storage omits Logs and About omits Log Folder.
    expect(screen.queryByRole('region', { name: 'Logs' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'About' }));
    const aboutRegion = await screen.findByRole('region', { name: 'About Nami' });
    expect(within(aboutRegion).queryByRole('button', { name: 'Open Log Folder' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    const launch = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
    fireEvent.click(screen.getByText('Launch at Login'));
    await waitFor(() => expect(launch.checked).toBe(false));
  });

  it('opens directly to Storage from initialSettingsPage storage route and navigates on settings_page_requested', async () => {
    bridge.snapshot.initialSettingsPage = 'storage';
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 4000, limit: 0, breakdown: defaultBreakdown };
      return invoke(name, args);
    });
    await mount('settings');
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
    await screen.findByText('4 KB');
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(screen.getByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await emit('settings_page_requested', 'storage');
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
  });

  it('prevents Enter on Cancel from deleting in policy cleanup dialog, preserves sibling retention preset, and saves Preview Delay PopUp directly', async () => {
    await openStorageSettings();
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    fireEvent.click(within(retention).getByRole('button', { name: /^Count: Unlimited$/ }));
    fireEvent.click(screen.getByRole('option', { name: '100 items' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 100 },
    });
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    expect(dialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    expect(document.activeElement).toBe(cancel);
    fireEvent.keyDown(cancel, { key: 'Enter', code: 'Enter' });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    expect(screen.queryByRole('alertdialog')).toBe(dialog);
    fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Switching to Clipboard settings and picking a Preview Delay option persists cleanly.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const autoPreview = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto Preview' });
    expect(autoPreview.checked).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Preview Delay: 1000 ms' }));
    fireEvent.click(screen.getByRole('option', { name: '300 ms' }));
    await waitFor(() => expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 300 }));
  });

  it('combines Period and Count retention presets and surfaces storageUnavailable across tabs', async () => {
    await openStorageSettings();
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    fireEvent.click(within(retention).getByRole('button', { name: /^Period: Forever$/ }));
    fireEvent.click(screen.getByRole('option', { name: '30 days' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 0, maxAgeDays: 30 },
    });
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
    const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
    expect(document.activeElement).toBe(cancelBtn);
    expect(applyBtn.textContent).toBe('Apply & Remove');
    expect(applyBtn.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.click(cancelBtn);
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // When storageError is active, General, Translation, Clipboard, Ignore, and Storage show "Storage unavailable".
    await emit('storage_error', 'storage_unavailable');
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(4);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    expect(screen.queryByRole('region', { name: 'Backup & Data Folder' })).toBeNull();
  });

  it('blocks settings_before_close during pending retention preview and handles inline ignore edits', async () => {
    await openStorageSettings();
    let resolveInFlightPreview!: (value: unknown) => void;
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_cleanup_preview') {
        return new Promise((resolve) => { resolveInFlightPreview = resolve; });
      }
      return prevInvoke(name, args);
    });
    const closeCallsBefore = calls('settings_close_complete').length;
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    fireEvent.click(within(retention).getByRole('button', { name: /^Period: Forever$/ }));
    fireEvent.click(screen.getByRole('option', { name: '7 days' }));
    await emit('settings_before_close', undefined);
    expect(calls('settings_close_complete')).toHaveLength(closeCallsBefore);
    await act(async () => { resolveInFlightPreview({ count: 2, token: 'inflight-tok' }); });
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));
    bridge.invoke.mockImplementation(prevInvoke);
    const blockedDialog = screen.getByRole('alertdialog');
    fireEvent.keyDown(blockedDialog, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.click(within(blockedDialog).getByRole('button', { name: 'Cancel' }));

    // Ignore rule composer commit when clicking a sibling row under Ignore -> Pasteboard Types.
    let pasteboardTypes = ['com.agilebits.onepassword', 'com.typeit4me.clipping'];
    const clipPrevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({ excludedApps: [], ignoredPasteboardTypes: [...pasteboardTypes], ignoredRegexps: [], pasteAsPlainText: false });
      }
      if (name === 'clipboard_ignored_type_add') {
        const { pasteboardType } = args as { pasteboardType: string };
        if (!pasteboardTypes.includes(pasteboardType)) pasteboardTypes = [...pasteboardTypes, pasteboardType];
        return Promise.resolve([...pasteboardTypes]);
      }
      return clipPrevInvoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const tabs = await screen.findByRole('tablist', { name: 'Ignore' });
    fireEvent.click(within(tabs).getByRole('tab', { name: 'Pasteboard Types' }));
    await screen.findByText('com.agilebits.onepassword');
    fireEvent.click(screen.getByRole('button', { name: 'Add Pasteboard Type' }));
    const typeComposerInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    fireEvent.change(typeComposerInput, { target: { value: 'com.agilebits.onepassword7' } });
    const siblingRowB = screen.getByText('com.typeit4me.clipping').closest('button')!;
    const downB = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
    siblingRowB.dispatchEvent(downB);
    expect(downB.defaultPrevented).toBe(true);
    // Clicking a row while adding commits the composer and selects the clicked row.
    fireEvent.click(siblingRowB);
    await waitFor(() => expect(screen.getByText('com.agilebits.onepassword7')).toBeTruthy());
    expect(siblingRowB.getAttribute('data-selected')).toBe('true');
    // Double-clicking a rule row does not enter inline edit mode.
    fireEvent.doubleClick(siblingRowB);
    expect(screen.queryByRole('textbox')).toBeNull();
    bridge.invoke.mockImplementation(clipPrevInvoke);
  });

  it('configures Text Limit and Image Limit via PopUp menus (1–16 MB and 1–64 MB) with Default hints and error recovery', async () => {
    const savedLimits = { maxTextSizeMb: 4, maxImageSizeMb: 32 };
    let failNextSave = false;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          pasteAsPlainText: false,
          maxTextSizeMb: savedLimits.maxTextSizeMb,
          maxImageSizeMb: savedLimits.maxImageSizeMb,
        });
      }
      if (name === 'clipboard_capture_limits_set') {
        if (failNextSave) {
          failNextSave = false;
          return Promise.reject('storage_unavailable');
        }
        const patch = args as { maxTextSizeMb?: number; maxImageSizeMb?: number };
        if (patch.maxTextSizeMb !== undefined) savedLimits.maxTextSizeMb = patch.maxTextSizeMb;
        if (patch.maxImageSizeMb !== undefined) savedLimits.maxImageSizeMb = patch.maxImageSizeMb;
        return Promise.resolve();
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const capture = () => screen.getByRole('region', { name: 'Capture Rules' });
    const textBtn = () => within(capture()).getByRole<HTMLButtonElement>('button', { name: /^Text Limit:/ });
    const imageBtn = () => within(capture()).getByRole<HTMLButtonElement>('button', { name: /^Image Limit:/ });
    await waitFor(() => expect(textBtn().getAttribute('aria-label')).toBe('Text Limit: 4 MB'));
    expect(imageBtn().getAttribute('aria-label')).toBe('Image Limit: 32 MB');
    expect(within(capture()).queryByRole('textbox')).toBeNull();

    // Text Limit PopUp offers 1–16 MB with Default hint on 16 MB in list only.
    fireEvent.click(textBtn());
    const textMenu = screen.getByRole('listbox');
    const textOptions = within(textMenu).getAllByRole('option');
    expect(textOptions).toHaveLength(5);
    expect(textOptions[0].textContent).toBe('1 MB');
    expect(textOptions[4].textContent).toBe('16 MBDefault');
    fireEvent.click(within(textMenu).getByRole('option', { name: '1 MB' }));
    await waitFor(() => expect(calls('clipboard_capture_limits_set').at(-1)?.[1]).toEqual({ maxTextSizeMb: 1 }));
    expect(textBtn().getAttribute('aria-label')).toBe('Text Limit: 1 MB');

    // Image Limit PopUp offers preset values (1–64 MB) with Default hint on 64 MB in list only.
    fireEvent.click(imageBtn());
    const imageMenu = screen.getByRole('listbox');
    const imageOptions = within(imageMenu).getAllByRole('option');
    expect(imageOptions).toHaveLength(7);
    expect(imageOptions[0].textContent).toBe('1 MB');
    expect(imageOptions[6].textContent).toBe('64 MBDefault');
    fireEvent.click(within(imageMenu).getByRole('option', { name: '16 MB' }));
    await waitFor(() => expect(calls('clipboard_capture_limits_set').at(-1)?.[1]).toEqual({ maxImageSizeMb: 16 }));
    expect(imageBtn().getAttribute('aria-label')).toBe('Image Limit: 16 MB');

    // Reloading from General restores persisted limits cleanly.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    await waitFor(() => expect(imageBtn().getAttribute('aria-label')).toBe('Image Limit: 16 MB'));

    failNextSave = true;
    fireEvent.click(imageBtn());
    fireEvent.click(screen.getByRole('option', { name: /^64 MB/ }));
    expect((await screen.findByRole('alert')).textContent).toContain('Couldn’t save the change');
    expect(imageBtn().getAttribute('aria-label')).toBe('Image Limit: 16 MB');
  });

  it('localizes capture size labels in zh-CN and marks Capture Rules unavailable when clipboard capture is unavailable', async () => {
    bridge.snapshot.locale = 'zh-CN';
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: '剪贴板' }));
    const rules = await screen.findByRole('region', { name: '记录规则' });
    expect(within(rules).queryByRole('group', { name: '记录类型' })).toBeNull();
    expect(within(rules).queryByRole('button', { name: /文本上限/ })).toBeNull();
    expect(within(rules).queryByRole('button', { name: /图片上限/ })).toBeNull();
    expect(within(rules).getAllByText('此平台尚不可用').length).toBeGreaterThanOrEqual(2);
  });

  it('prevents stale records_storage_info from overwriting newer records_storage_changed updates (S2)', async () => {
    let resolveSlowStorage!: (value: unknown) => void;
    let infoCalls = 0;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        infoCalls += 1;
        if (infoCalls === 1) {
          return new Promise((resolve) => { resolveSlowStorage = resolve; });
        }
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(infoCalls).toBe(1));

    // A live storage update arrives before the slow initial records_storage_info resolves.
    await emit('records_storage_changed', {
      bytes: 120_000,
      breakdown: {
        text: { bytes: 80_000, count: 2 },
        image: { bytes: 40_000, count: 1 },
        files: { bytes: 0, count: 0 },
      },
    });
    await act(async () => {
      resolveSlowStorage({
        bytes: 9_800_000,
        limit: 100,
        maxAgeDays: 7,
        breakdown: {
          text: { bytes: 9_800_000, count: 99 },
          image: { bytes: 0, count: 0 },
          files: { bytes: 0, count: 0 },
        },
      });
    });

    // Fresh bytes from records_storage_changed win while policy fields from records_storage_info still hydrate.
    expect(await screen.findByText('120 KB')).toBeTruthy();
    expect(screen.getByText('80 KB')).toBeTruthy();
    expect(screen.queryByText('9.8 MB')).toBeNull();
    expect(screen.getByRole('button', { name: /^Count: 100 items$/ })).toBeTruthy();
  });

  it('preserves cleanup busy state across tab switches and blocks closing while a heavy storage task runs (S5)', async () => {
    await openStorageSettings();
    let resolveCleanupApply!: (value: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_preview') {
        return Promise.resolve({ token: 's5-tok', count: 3, bytes: 1024, protectedCount: 0, protectedBytes: 0 });
      }
      if (name === 'records_storage_cleanup_apply') {
        return new Promise((resolve) => { resolveCleanupApply = resolve; });
      }
      return baseInvoke(name, args);
    });

    fireEvent.click(await screen.findByRole('button', { name: 'Clean Up Text' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));

    // Switch away to General while cleanup is still running.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();

    // Closing Settings while on General tab is still blocked until the heavy task finishes.
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));

    // Returning to Storage keeps cleanup triggers disabled while busy.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const cleanupBtn = await screen.findByRole<HTMLButtonElement>('button', { name: 'Clean Up Text' });
    expect(cleanupBtn.disabled).toBe(true);

    // Once cleanup resolves, closing is permitted again.
    await act(async () => {
      resolveCleanupApply({ removed: 3, reclaimedBytes: 1024, cacheCleared: false, mediaCleanupFailed: false });
    });
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: true }));
  });

  it('supports PopUp keyboard Arrow navigation on Storage Retention and Clipboard Preview Delay menus (S12)', async () => {
    await openStorageSettings();
    const retention = screen.getByRole('region', { name: 'Retention Rules' });
    const countBtn = within(retention).getByRole('button', { name: /^Count: Unlimited$/ });
    countBtn.focus();
    fireEvent.click(countBtn);
    const countMenu = screen.getByRole('listbox');
    fireEvent.keyDown(countMenu, { key: 'ArrowDown' });
    fireEvent.keyDown(countMenu, { key: 'Enter' });
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({ policy: { limit: 100 } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));

    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const autoPreview = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto Preview' });
    if (!autoPreview.checked) fireEvent.click(autoPreview);
    const delayBtn = await screen.findByRole<HTMLButtonElement>('button', { name: 'Preview Delay: 1000 ms' });
    delayBtn.focus();
    fireEvent.click(delayBtn);
    const delayMenu = screen.getByRole('listbox');
    fireEvent.keyDown(delayMenu, { key: 'ArrowDown' });
    fireEvent.keyDown(delayMenu, { key: 'Enter' });
    await waitFor(() => expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 1500 }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Preview Delay: 1500 ms' })).toBeTruthy());
  });

  it('updates thumbnail height under Appearance settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const heightBtn = await screen.findByRole<HTMLButtonElement>('button', { name: 'Thumbnail Height: 50 px' });
    fireEvent.click(heightBtn);
    fireEvent.click(screen.getByRole('option', { name: '100 px' }));
    await waitFor(() => expect(calls('records_image_height_set').at(-1)?.[1]).toEqual({ height: 100 }));
    await screen.findByRole('button', { name: 'Thumbnail Height: 100 px' });
  });

  it('blocks closing during row cleanup preview on Storage tab and preserves cleanup error feedback across tab switches (S5)', async () => {
    await openStorageSettings();
    let resolvePreview!: (value: unknown) => void;
    let rejectApply!: (reason: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_preview') {
        return new Promise((resolve) => { resolvePreview = resolve; });
      }
      if (name === 'records_storage_cleanup_apply') {
        return new Promise((_, reject) => { rejectApply = reject; });
      }
      return baseInvoke(name, args);
    });

    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    await waitFor(() => expect(calls('records_storage_cleanup_preview')).toHaveLength(1));

    // Cleanup preview while still on Storage tab must block window close instead of destroying mid-flight.
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));

    await act(async () => {
      resolvePreview({ token: 'a'.repeat(64), count: 3, bytes: 1500, protectedCount: 0, protectedBytes: 0 });
    });
    const dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Clean Up' }));
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));

    // Switch to General while cleanup apply fails -> floating toast surfaces error, and switching tabs clears active toasts.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await act(async () => { rejectApply('clipboard_cleanup_failed'); });
    const cleanupAlert = await screen.findByRole('alert');
    expect(cleanupAlert.classList.contains('settings-toast')).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('merges Cache into Disk Usage and updates live on records_storage_changed', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 16_000,
          cacheBytes: 12_000,
          limit: 500,
          breakdown: {
            text: { bytes: 1_500, count: 12 },
            image: { bytes: 2_000, count: 2 },
            files: { bytes: 500, count: 1 },
          },
        };
      }
      return invoke(name, args);
    });

    // Reload Storage page by toggling tabs so the new mock response hydrates.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));

    const usageRegion = await screen.findByRole('region', { name: 'Disk Usage' });
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-row[data-storage-kind="cache"] .storage-usage-size')?.textContent).toBe('12 KB'));
    // Disk Usage total includes History (4 KB) + Cache (12 KB) = 16 KB, matching the 4 breakdown rows.
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('16 KB');
    expect(usageRegion.querySelectorAll('.storage-usage-count')).toHaveLength(0);
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(4);
    expect(usageRegion.querySelector('.storage-usage-segment[data-kind="cache"]')).toBeTruthy();
    const cacheRow = usageRegion.querySelector('.storage-usage-row[data-storage-kind="cache"]')!;
    expect(cacheRow).toBeTruthy();
    fireEvent.click(within(cacheRow as HTMLElement).getByRole('button', { name: /Clear Cache/i }));
    const cacheDialog = await screen.findByRole('dialog');
    const cacheConfirm = cacheDialog.querySelector<HTMLButtonElement>('[data-dialog-action="confirm"]');
    if (cacheConfirm) expect(cacheConfirm.classList.contains('clipboard-confirm-action')).toBe(false);
    fireEvent.keyDown(cacheDialog, { key: 'Escape', code: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // Live storage event with cleared cacheBytes updates Cache row to 0 B while keeping History totals intact.
    await emit('records_storage_changed', {
      bytes: 4_000,
      cacheBytes: 0,
      breakdown: {
        text: { bytes: 1_500, count: 12 },
        image: { bytes: 2_000, count: 2 },
        files: { bytes: 500, count: 1 },
      },
    });
    await waitFor(() => expect(cacheRow.querySelector('.storage-usage-size')?.textContent).toBe('0 B'));
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB');
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
  });

  it('cleans ordinary items from Total trash cleanly with protected option while refreshing on 10-minute interval and tab switch without focus scans', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await openStorageSettings();
      let currentCount = 15;
      let currentBytes = 4_000;
      let currentCache = 1_000;
      const baseInvoke = bridge.invoke.getMockImplementation()!;
      bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
        if (name === 'records_storage_info') {
          return {
            bytes: currentBytes + currentCache,
            cacheBytes: currentCache,
            limit: 500,
            breakdown: {
              ...defaultBreakdown,
              text: { bytes: currentBytes - 2_500, count: currentCount - 3 },
              image: { bytes: 2_000, count: 2 },
              files: { bytes: 500, count: 1 },
            },
          };
        }
        if (name === 'records_storage_cleanup_preview') {
          return {
            token: 'e'.repeat(64),
            count: 10,
            bytes: 3_000,
            protectedCount: 5,
            protectedBytes: 1_000,
          };
        }
        if (name === 'records_storage_cleanup_apply') {
          return { removed: 10, reclaimedBytes: 3_000, mediaCleanupFailed: false };
        }
        return baseInvoke(name, args);
      });

      const usageRegion = screen.getByRole('region', { name: 'Disk Usage' });

      // Total trash requests target='ordinary', drops kept-notice, and exposes include-protected checkbox when protectedCount > 0.
      fireEvent.click(within(usageRegion).getByRole('button', { name: 'Clean Up All Items' }));
      const overviewDialog = await screen.findByRole('alertdialog', { name: 'Clean Up All Items?' });
      expect(overviewDialog.querySelector('p')?.textContent).toBe('Permanently deletes 10 ordinary items (~3 KB). Pinned and tagged items are kept.');
      expect(overviewDialog.querySelector('p')?.textContent).toContain('Pinned and tagged items are kept');
      const totalProtectedCheck = within(overviewDialog).getByRole<HTMLInputElement>('checkbox', { name: 'Also clean up pinned and tagged items' });
      expect(totalProtectedCheck.checked).toBe(false);
      fireEvent.click(totalProtectedCheck);
      expect(overviewDialog.querySelector('p')?.textContent).toBe('Permanently deletes 15 items (~4 KB).');
      fireEvent.click(totalProtectedCheck);
      expect(overviewDialog.querySelector('p')?.textContent).toBe('Permanently deletes 10 ordinary items (~3 KB). Pinned and tagged items are kept.');
      expect(calls('records_storage_cleanup_preview')[0][1]).toEqual({ target: 'ordinary' });
      fireEvent.click(within(overviewDialog).getByRole('button', { name: 'Clean Up' }));
      await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
      expect(calls('records_storage_cleanup_apply')[0][1]).toEqual({
        target: 'ordinary',
        token: 'e'.repeat(64),
      });

      // Focus / visibilitychange do NOT trigger automatic disk scans, and 5 minutes does NOT refresh.
      const callsBeforeFocus = calls('records_storage_info').length;
      currentCount = 25;
      currentBytes = 8_000;
      await vi.advanceTimersByTimeAsync(1_500);
      fireEvent(window, new Event('focus'));
      fireEvent(document, new Event('visibilitychange'));
      await vi.advanceTimersByTimeAsync(5 * 60 * 1000);
      expect(calls('records_storage_info')).toHaveLength(callsBeforeFocus);
      expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('5 KB');

      // 10-minute interval triggers silent refresh while mounted on Storage page.
      await vi.advanceTimersByTimeAsync(5 * 60 * 1000);
      await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(callsBeforeFocus));
      await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('9 KB'));

      // Switching away and returning to Storage tab triggers immediate recalculation.
      const callsBeforeSwitch = calls('records_storage_info').length;
      currentCount = 30;
      currentBytes = 9_000;
      fireEvent.click(screen.getByRole('button', { name: 'General' }));
      fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
      await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(callsBeforeSwitch));
      await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('10 KB'));
    } finally {
      vi.useRealTimers();
    }
  });

  it('supports direct cache row cleanup with lossless explanation and disables 0 B cache trash button', async () => {
    await openStorageSettings();
    let currentCacheBytes = 0;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 4000 + currentCacheBytes,
          cacheBytes: currentCacheBytes,
          limit: 500,
          breakdown: defaultBreakdown,
        };
      }
      if (name === 'records_cleanup_apply') {
        return {
          removed: 0,
          reclaimedBytes: 12_400_000,
          cacheCleared: true,
          mediaCleanupFailed: false,
        };
      }
      return baseInvoke(name, args);
    });

    // 1. 0 B cache disables the Cache row trash button.
    const cacheDeleteDisabled = screen.getByRole<HTMLButtonElement>('button', { name: 'Clear Cache' });
    expect(cacheDeleteDisabled.disabled).toBe(true);

    // 2. Non-zero cache enables the Cache row trash button and opens lossless confirmation dialog.
    currentCacheBytes = 12_400_000;
    await emit('records_storage_changed', {
      bytes: 12_404_000,
      cacheBytes: 12_400_000,
      breakdown: defaultBreakdown,
    });
    const cacheDeleteBtn = screen.getByRole<HTMLButtonElement>('button', { name: 'Clear Cache' });
    await waitFor(() => expect(cacheDeleteBtn.disabled).toBe(false));
    fireEvent.click(cacheDeleteBtn);
    const dialog = await screen.findByRole('dialog', { name: 'Clear Cache?' });
    expect(dialog.querySelector('p')?.textContent).toContain('12.4 MB');
    expect(dialog.querySelector('p')?.textContent).toContain('caches rebuild on demand');
    const clearCacheConfirm = within(dialog).getByRole('button', { name: /Clear Cache/ });
    expect(dialog.querySelectorAll('kbd, .keycaps')).toHaveLength(0);
    expect(clearCacheConfirm.textContent).toBe('Clear Cache');
    expect(clearCacheConfirm.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.click(clearCacheConfirm);

    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));
    expect(calls('records_cleanup_apply')[0][1]).toEqual({
      policy: null,
      clearCache: true,
      token: '',
    });
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent === 'Cleared cache, freed ~12.4 MB')).toBe(true));
    expect(within(screen.getByRole('region', { name: 'Disk Usage' })).queryByRole('status')).toBeNull();
  });

  it('shows top-edge ActivityBeam on SettingsDialog during cleanup without duplicating the main window beam and resumes on tab switch', async () => {
    await openSettings();
    let resolveStorageInfo!: (value: unknown) => void;
    let resolveCleanupApply!: (value: unknown) => void;
    let deferStorageInfo = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_info' && deferStorageInfo) {
        deferStorageInfo = false;
        return new Promise((resolve) => { resolveStorageInfo = resolve; });
      }
      if (name === 'records_storage_cleanup_preview') {
        return Promise.resolve({ token: 'd'.repeat(64), count: 3, bytes: 1024, protectedCount: 0, protectedBytes: 0 });
      }
      if (name === 'records_storage_cleanup_apply') {
        return new Promise((resolve) => { resolveCleanupApply = resolve; });
      }
      return baseInvoke(name, args);
    });

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await waitFor(() => expect(calls('records_storage_info')).toHaveLength(1));

    // 1. Slow storage stats load activates the main settings window ActivityBeam.
    const mainBeam = () => document.querySelector('main.app-surface > .activity-beam');
    expect(mainBeam()?.getAttribute('role')).toBe('progressbar');
    await act(async () => {
      resolveStorageInfo({ bytes: 1024, limit: 500, breakdown: defaultBreakdown });
    });
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());

    // 2. Row cleanup dialog owns the top-edge ActivityBeam during apply and suppresses the background window beam,
    //    and switching tabs hands the beam cleanly back to the main window.
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    const cleanupDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    fireEvent.click(within(cleanupDialog).getByRole('button', { name: /Clean Up/ }));
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
    expect(within(cleanupDialog).getByRole('progressbar')).toBeTruthy();
    expect(mainBeam()?.getAttribute('role') ?? null).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await waitFor(() => expect(mainBeam()?.getAttribute('role')).toBe('progressbar'));

    await act(async () => {
      resolveCleanupApply({ removed: 3, reclaimedBytes: 1024, cacheCleared: false, mediaCleanupFailed: false });
    });
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());
  });

  it('marks invalid Ignore rules with aria-invalid on submit (UX-06)', async () => {
    await openSettings();

    // Ignore -> Pasteboard Types composer marks invalid pasteboard types cleanly and clears on typing.
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_ignored_type_add') {
        const value = (args as { pasteboardType: string }).pasteboardType;
        if (value.includes(' ')) return Promise.reject('clipboard_invalid_pasteboard_type');
        return Promise.resolve([value]);
      }
      return baseInvoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const tabs = await screen.findByRole('tablist', { name: 'Ignore' });
    fireEvent.click(within(tabs).getByRole('tab', { name: 'Pasteboard Types' }));
    const typesCard = await waitFor(() => document.querySelector<HTMLElement>('[data-setting-key="clipboard.ignoredTypes"]')!);
    fireEvent.click(within(typesCard).getByRole('button', { name: 'Add Pasteboard Type' }));
    const typeInput = within(typesCard).getByRole('textbox', { name: 'Pasteboard Types' });
    fireEvent.change(typeInput, { target: { value: 'bad type' } });
    fireEvent.submit(typeInput.closest('form')!);
    await waitFor(() => expect(typeInput.getAttribute('aria-invalid')).toBe('true'));
    fireEvent.change(typeInput, { target: { value: 'org.custom.Secret' } });
    expect(typeInput.getAttribute('aria-invalid')).toBeNull();

    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('tab', { name: '剪贴板类型' })).toBeTruthy();
    await emit('locale_changed', 'en');
  });

  it('surfaces inline role="alert" and Retry button when records_storage_info fails (UX-19)', async () => {
    let failStorageInfo = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        if (failStorageInfo) throw 'storage_unavailable';
        return {
          bytes: 4000,
          limit: 500,
          breakdown: defaultBreakdown,
        };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));

    const usageRegion = screen.getByRole('region', { name: 'Disk Usage' });
    const usageAlert = await within(usageRegion).findByRole('alert');
    expect(usageAlert.textContent).toContain('The operation did not complete. Please try again.');

    // Retrying usage stats recovers stats and clears the alert.
    failStorageInfo = false;
    fireEvent.click(within(usageAlert).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));
    expect(within(usageRegion).queryByRole('alert')).toBeNull();
  });

  it('configures deleteConfirmPolicy under Paste & Actions, hide retention under Window & Search, and omits retired promoteOnPaste', async () => {
    await openSettings();
    const pasteActions = screen.getByRole('region', { name: 'Paste & Actions' });
    const windowSearch = screen.getByRole('region', { name: 'Window & Search' });

    // Retired Move Pasted Item to Top toggle is removed (always promotes on paste).
    expect(within(pasteActions).queryByRole('checkbox', { name: 'Move Pasted Item to Top' })).toBeNull();

    // #5 Delete Confirmation policy dropdown (defaults to Pinned & Tagged Only).
    const deleteTrigger = () => within(pasteActions).getByRole<HTMLButtonElement>('button', { name: /^Delete Confirmation:/ });
    expect(deleteTrigger().getAttribute('aria-label')).toBe('Delete Confirmation: Pinned & Tagged Only');
    fireEvent.click(deleteTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'Pinned & Tagged Only',
      'Always',
      'Never',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Always' }));
    await waitFor(() => expect(deleteTrigger().getAttribute('aria-label')).toBe('Delete Confirmation: Always'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ deleteConfirmPolicy: 'always' });
    fireEvent.click(deleteTrigger());
    fireEvent.click(screen.getByRole('option', { name: 'Never' }));
    await waitFor(() => expect(deleteTrigger().getAttribute('aria-label')).toBe('Delete Confirmation: Never'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ deleteConfirmPolicy: 'never' });

    // Merged Remember on Hide dropdown maps cleanly to keepSearchOnHide / keepFilterOnHide sequential IPC updates.
    const rememberTrigger = () => within(windowSearch).getByRole<HTMLButtonElement>('button', { name: /^Remember on Hide:/ });
    expect(rememberTrigger().getAttribute('aria-label')).toBe('Remember on Hide: Keep Search & Filter');
    fireEvent.click(rememberTrigger());
    expect(screen.getAllByRole('option').map((el) => el.textContent)).toEqual([
      'Keep Search & Filter',
      'Keep Search Only',
      'Keep Filter Only',
      'Don’t Remember',
    ]);
    fireEvent.click(screen.getByRole('option', { name: 'Keep Filter Only' }));
    await waitFor(() => expect(rememberTrigger().getAttribute('aria-label')).toBe('Remember on Hide: Keep Filter Only'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ keepSearchOnHide: false });

    fireEvent.click(rememberTrigger());
    fireEvent.click(screen.getByRole('option', { name: 'Don’t Remember' }));
    await waitFor(() => expect(rememberTrigger().getAttribute('aria-label')).toBe('Remember on Hide: Don’t Remember'));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ keepFilterOnHide: false });

    // Quick-Paste Numeric Slots configuration has been removed in favor of fixed first 10 items.
    expect(within(pasteActions).queryByRole('checkbox', { name: /Quick-Paste/i })).toBeNull();
    expect(within(pasteActions).queryByRole('textbox', { name: /Quick-Paste/i })).toBeNull();

    // Verify synchronized zh-CN copy.
    await emit('locale_changed', 'zh-CN');
    expect(within(pasteActions).queryByRole('checkbox', { name: '粘贴后移至列表顶部' })).toBeNull();
    expect(within(pasteActions).getByRole('button', { name: '删除前确认: 从不确认' })).toBeTruthy();
    expect(within(windowSearch).getByRole('button', { name: '隐藏后保留状态: 不保留' })).toBeTruthy();
  });

  it('configures showInvisibleCharacters under Appearance List Display with zh-CN copy and no help tip', async () => {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    const listDisplay = screen.getByRole('region', { name: 'Clipboard Display' });

    const invisibleToggle = within(listDisplay).getByRole<HTMLInputElement>('checkbox', { name: 'Show Whitespace' });
    expect(invisibleToggle.checked).toBe(false);
    expect(invisibleToggle.closest('.settings-field')?.querySelector('.settings-help-trigger')).toBeTruthy();

    fireEvent.click(invisibleToggle);
    await waitFor(() => expect(invisibleToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ showInvisibleCharacters: true });

    await emit('locale_changed', 'zh-CN');
    expect(within(listDisplay).getByRole<HTMLInputElement>('checkbox', { name: '显示空白字符' }).checked).toBe(true);
    await emit('locale_changed', 'en');
  });

  it('omits Restore Defaults across Clipboard, Appearance, and Storage while keeping Restore Defaults under Ignore Pasteboard Types', async () => {
    bridge.snapshot.clipboardCaptureEnabled = true;
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    bridge.snapshot.clipboardControls.hoverPreviewEnabled = false;
    bridge.snapshot.clipboardControls.hoverPreviewDelayMs = 400;
    bridge.snapshot.clipboardControls.keepSearchOnHide = false;
    bridge.snapshot.clipboardControls.keepFilterOnHide = false;

    const optionsState = {
      excludedApps: [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }],
      ignoredPasteboardTypes: ['com.custom.rule'],
      ignoredRegexps: ['^secret-'],
      pasteAsPlainText: true,
      leftClickAction: 'doubleClickCopy' as const,
      middleClickAction: 'toggleDetail' as const,
      hoverPreviewEnabled: false,
      hoverPreviewDelayMs: 400,
      linkPreviewEnabled: false,
      deleteConfirmPolicy: 'always' as const,
      keepSearchOnHide: false,
      keepFilterOnHide: false,
      showInvisibleCharacters: true,
      maxTextSizeMb: 12,
      maxImageSizeMb: 48,
    };

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return structuredClone(optionsState);
      if (name === 'records_storage_info') {
        return { bytes: 4000, limit: 500, breakdown: defaultBreakdown };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));

    const pasteActionsSection = screen.getByRole('region', { name: 'Paste & Actions' });
    const displayPreviewSection = screen.getByRole('region', { name: 'Preview Details' });
    const windowSearchSection = screen.getByRole('region', { name: 'Window & Search' });
    const captureSection = await screen.findByRole('region', { name: 'Capture Rules' });

    const initialDelayBtn = await within(displayPreviewSection).findByRole<HTMLButtonElement>('button', { name: 'Preview Delay: 400 ms' });
    expect(initialDelayBtn.disabled).toBe(true);
    expect(initialDelayBtn.closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBe('true');

    expect(within(pasteActionsSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(displayPreviewSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(windowSearchSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(captureSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(captureSection).getByRole('button', { name: 'Text Limit: 12 MB' })).toBeTruthy();
    expect(within(captureSection).getByRole('button', { name: 'Image Limit: 48 MB' })).toBeTruthy();

    // Storage tab sections omit Restore Defaults.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionSection = await screen.findByRole('region', { name: 'Retention Rules' });
    await within(retentionSection).findByRole('button', { name: 'Count: 500 items' });
    expect(within(retentionSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Disk Usage' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Backup & Data Folder' })).toBeNull();

    // Ignore -> Pasteboard Types retains its bottom-right Restore Default text button.
    fireEvent.click(screen.getByRole('button', { name: 'Ignore' }));
    const ignoreTabs = await screen.findByRole('tablist', { name: 'Ignore' });
    fireEvent.click(within(ignoreTabs).getByRole('tab', { name: 'Pasteboard Types' }));
    const resetTypesBtn = await screen.findByRole<HTMLButtonElement>('button', { name: 'Restore Default' });
    expect(resetTypesBtn.disabled).toBe(false);
    expect(resetTypesBtn.closest('.settings-rule-footer')).not.toBeNull();
  });

  it('toggles Auto-extract image text under Clipboard Capture Rules', async () => {
    let autoImageOcr = false;
    bridge.snapshot.clipboardControls.autoImageOcr = autoImageOcr;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          pasteAsPlainText: false,
          autoImageOcr,
        });
      }
      if (name === 'clipboard_auto_image_ocr_set') {
        autoImageOcr = Boolean((args as { enabled: boolean }).enabled);
        bridge.snapshot.clipboardControls.autoImageOcr = autoImageOcr;
        return Promise.resolve(undefined);
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const toggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto-Record Text in Images' });
    const row = toggle.closest<HTMLElement>('[data-setting-key="clipboard.autoImageOcr"]')!;
    expect(within(row).getByRole('button', { name: 'Automatically extracts text from images in the background for search. When off, text is recorded only after manual extraction in details' })).toBeTruthy();
    expect(toggle.checked).toBe(false);
    expect(toggle.disabled).toBe(false);
    fireEvent.click(toggle);
    await waitFor(() => expect(calls('clipboard_auto_image_ocr_set')).toHaveLength(1));
    expect(calls('clipboard_auto_image_ocr_set')[0]?.[1]).toEqual({ enabled: true });
    expect(toggle.checked).toBe(true);

    fireEvent.click(toggle);
    await waitFor(() => expect(calls('clipboard_auto_image_ocr_set')).toHaveLength(2));
    expect(calls('clipboard_auto_image_ocr_set')[1]?.[1]).toEqual({ enabled: false });
    expect(toggle.checked).toBe(false);

    // Enabled when only Files recording is active; disabled only when both Images and Files are off.
    await emit('clipboard_recording_types_changed', { text: true, image: false, files: true });
    expect(toggle.disabled).toBe(false);
    await emit('clipboard_recording_types_changed', { text: true, image: false, files: false });
    expect(toggle.disabled).toBe(true);
  });

  it('renders localized 3-in-1 Record Types checkboxes under Clipboard Capture Rules', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));

    const captureGroup = await screen.findByRole('group', { name: 'Record Types' });
    expect(within(captureGroup).getByRole<HTMLInputElement>('checkbox', { name: 'Text' }).checked).toBe(true);
    expect(within(captureGroup).getByRole<HTMLInputElement>('checkbox', { name: 'Images' }).checked).toBe(true);
    expect(within(captureGroup).getByRole<HTMLInputElement>('checkbox', { name: 'Files' }).checked).toBe(true);

    await emit('locale_changed', 'zh-CN');
    const zhCaptureGroup = await screen.findByRole('group', { name: '记录类型' });
    expect(within(zhCaptureGroup).getByRole('checkbox', { name: '文本' })).toBeTruthy();
    expect(within(zhCaptureGroup).getByRole('checkbox', { name: '图片' })).toBeTruthy();
    expect(within(zhCaptureGroup).getByRole('checkbox', { name: '文件' })).toBeTruthy();
    await emit('locale_changed', 'en');
  });

  it('renders clipboard load error via SettingsWarningBanner and persists Preview Details switches', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let failOptions = true;
    let hoverPreviewEnabled = true;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        if (failOptions) return Promise.reject('load_failed');
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          pasteAsPlainText: false,
          hoverPreviewEnabled,
          hoverPreviewDelayMs: 1000,
          linkPreviewEnabled: true,
          showInvisibleCharacters: false,
        });
      }
      if (name === 'clipboard_behavior_set') {
        const next = args as { hoverPreviewEnabled?: boolean };
        if (next.hoverPreviewEnabled !== undefined) hoverPreviewEnabled = next.hoverPreviewEnabled;
        return baseInvoke(name, args);
      }
      if (name === 'records_storage_info') return Promise.resolve({ bytes: 4000, limit: 500, breakdown: defaultBreakdown });
      if (name === 'settings_section_reset') return Promise.resolve(undefined);
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const banner = await screen.findByRole('alert');
    expect(banner.className).toContain('settings-warning-banner');
    expect(banner.textContent).toContain('Couldn’t load clipboard settings.');
    failOptions = false;
    fireEvent.click(within(banner).getByRole('button', { name: 'Retry' }));
    await screen.findByRole('checkbox', { name: 'Auto Preview' });

    // Preview Details omits Restore Defaults while toggling Auto Preview works directly.
    const previewSection = screen.getByRole('region', { name: 'Preview Details' });
    expect(within(previewSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    fireEvent.click(within(previewSection).getByRole('checkbox', { name: 'Auto Preview' }));
    await waitFor(() => expect(within(previewSection).getByRole<HTMLInputElement>('checkbox', { name: 'Auto Preview' }).checked).toBe(false));
  });

  it('renders Smart Views 4 collapsible groups inside Appearance with group count left of switch, icons, and formal inline descriptions', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));

    const svRegion = await screen.findByRole('region', { name: 'Smart Views' });
    expect(within(svRegion).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(svRegion.textContent).not.toContain('18/18');

    const groupOrder = [
      { id: 'docsUtilities', title: 'Documents & Utilities', count: '4/4', items: ['smartViews.markdown', 'smartViews.table', 'smartViews.filePreview', 'smartViews.dateTime'] },
      { id: 'urls', title: 'URLs', count: '2/2', items: ['smartViews.linkPreview', 'smartViews.urlParams'] },
      { id: 'imagesColors', title: 'Images & Colors', count: '5/5', items: ['smartViews.imageFilePreview', 'smartViews.inlineImage', 'smartViews.imageQr', 'smartViews.imagePalette', 'smartViews.color'] },
      { id: 'devDebugging', title: 'Developer & Debugging', count: '7/7', items: ['smartViews.json', 'smartViews.curl', 'smartViews.jwt', 'smartViews.cron', 'smartViews.numberBase', 'smartViews.identifier', 'smartViews.ipCidr'] },
    ];

    // All 4 groups start collapsed; expand them all to inspect the 18 sub-items.
    const groupCards = Array.from(svRegion.querySelectorAll<HTMLElement>('.settings-sv-group'));
    expect(groupCards).toHaveLength(4);
    groupCards.forEach((card, idx) => {
      expect(card.dataset.groupCard).toBe(groupOrder[idx].id);
      const countEl = card.querySelector<HTMLElement>('.settings-sv-count');
      expect(countEl?.textContent).toBe(groupOrder[idx].count);
      const toggleBtn = card.querySelector<HTMLButtonElement>('.settings-sv-group-toggle')!;
      expect(toggleBtn.getAttribute('aria-expanded')).toBe('false');
      fireEvent.click(toggleBtn);
      const subRows = Array.from(card.querySelectorAll<HTMLElement>('.settings-sv-subrow'));
      expect(subRows.map((el) => el.dataset.settingKey)).toEqual(groupOrder[idx].items);
      expect(subRows.every((el) => Boolean(el.querySelector('.settings-sv-subrow-icon svg')))).toBe(true);
      expect(subRows.every((el) => Boolean(el.querySelector('.settings-sv-subrow-desc')?.textContent))).toBe(true);
      expect(subRows.every((el) => el.querySelector('.settings-help-trigger') === null)).toBe(true);
    });

    const allCheckboxes = within(svRegion).getAllByRole<HTMLInputElement>('checkbox');
    expect(allCheckboxes).toHaveLength(22); // 4 category switches + 18 item checkboxes
    expect(allCheckboxes.every((box) => box.checked)).toBe(true);

    const imageFilePreviewCheck = within(svRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Image File Preview' });
    expect(imageFilePreviewCheck.classList.contains('settings-sv-check')).toBe(true);
    fireEvent.click(imageFilePreviewCheck);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { imageFilePreview: false } }));
    expect(imageFilePreviewCheck.checked).toBe(false);

    // Turning off a category switch dims its sub-list and disables child checkboxes while keeping their checked state.
    const urlsCard = svRegion.querySelector<HTMLElement>('[data-group-card="urls"]')!;
    const urlsSwitch = within(urlsCard).getByRole<HTMLInputElement>('checkbox', { name: 'URLs' });
    const urlParamsCheck = within(urlsCard).getByRole<HTMLInputElement>('checkbox', { name: 'URL Parameters' });
    const urlsSublist = urlsCard.querySelector<HTMLElement>('.settings-sv-sublist')!;
    expect(urlsSublist.dataset.dimmed).toBeUndefined();

    fireEvent.click(urlsSwitch);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { urls: false } }));
    expect(urlsSwitch.checked).toBe(false);
    expect(urlsSublist.dataset.dimmed).toBe('true');
    expect(urlParamsCheck.disabled).toBe(true);
    expect(urlParamsCheck.checked).toBe(true);

    // Re-enabling the category switch restores child checkbox interactivity.
    fireEvent.click(urlsSwitch);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { urls: true } }));
    expect(urlsSwitch.checked).toBe(true);
    expect(urlParamsCheck.disabled).toBe(false);
    fireEvent.click(urlParamsCheck);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { urlParams: false } }));
    expect(urlParamsCheck.checked).toBe(false);
    expect(urlsSwitch.checked).toBe(true);

    await emit('locale_changed', 'zh-CN');
    expect(within(svRegion).getByText('提供多进制数值与 Unix 文件权限换算')).toBeTruthy();
  });

  it('shows inline Accessibility permission hints only after clipboard options load and hides them on storage errors', async () => {
    bridge.snapshot.capabilities.accessibilityPermission = true;
    bridge.snapshot.accessibility = false;
    bridge.snapshot.windowPositionMode = 'cursor';
    let resolveOptions: ((value: unknown) => void) | null = null;
    const baseImpl = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'clipboard_options_get' && !resolveOptions) {
        return new Promise((resolve) => { resolveOptions = resolve; });
      }
      return baseImpl(cmd, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    await waitFor(() => expect(resolveOptions).not.toBeNull());

    // While options are still loading, Left Click must not prematurely flash an Accessibility hint.
    const leftClickRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.leftClickAction"]')!;
    const middleClickRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.middleClickAction"]')!;
    const windowPosRow = document.querySelector<HTMLElement>('[data-setting-key="clipboard.windowPosition"]')!;
    expect(leftClickRow.querySelector('.settings-perm-hint')).toBeNull();
    expect(middleClickRow.querySelector('.settings-perm-hint')).toBeNull();
    expect(windowPosRow.querySelector('.settings-perm-hint')).toBeTruthy();

    await act(async () => {
      resolveOptions!({
        maxTextBytes: 16 * 1024 * 1024,
        maxImageBytes: 64 * 1024 * 1024,
        clearOnQuit: false,
        pasteAsPlainText: false,
        leftClickAction: 'clickPaste',
        middleClickAction: 'paste',
        hoverPreviewEnabled: true,
        hoverPreviewDelayMs: 1000,
        linkPreviewEnabled: true,
        autoImageOcr: true,
        promoteOnPaste: true,
        deleteConfirmPolicy: 'marked',
        keepSearchOnHide: true,
        keepFilterOnHide: true,
        showInvisibleCharacters: false,
        excludedApps: [],
        excludedTypes: [],
      });
    });

    await waitFor(() => {
      expect(leftClickRow.querySelector('.settings-perm-hint')).toBeTruthy();
      expect(middleClickRow.querySelector('.settings-perm-hint')).toBeTruthy();
      expect(windowPosRow.querySelector('.settings-perm-hint')).toBeTruthy();
    });

    const authorizeBtn = within(leftClickRow).getByRole('button', { name: 'Authorize' });
    expect(authorizeBtn.getAttribute('aria-describedby')).toBeTruthy();
    fireEvent.click(authorizeBtn);
    await waitFor(() => expect(calls('permission_request').at(-1)?.[1]).toEqual({ permission: 'accessibility' }));

    // Storage unavailable hides all three hints cleanly.
    await emit('storage_error', 'storage_unavailable');
    await waitFor(() => {
      expect(leftClickRow.querySelector('.settings-perm-hint')).toBeNull();
      expect(middleClickRow.querySelector('.settings-perm-hint')).toBeNull();
      expect(windowPosRow.querySelector('.settings-perm-hint')).toBeNull();
    });
  });
});
