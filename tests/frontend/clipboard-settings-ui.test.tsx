// @vitest-environment jsdom
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, mount } from './harness';
import { ClipboardReuseSettings } from '../../src/settings/ClipboardOptions';
import { defaultClipboardSearch } from '../../src/shared/clipboardSearch';
import { translator } from '../../src/shared/i18n';

describe('clipboard recording settings', () => {
  it('omits retired preview lines and clipboard-only controls under General while keeping Thumbnail Height in Clipboard', async () => {
    await mount('settings');
    expect(screen.queryByRole('button', { name: /^Translation Preview Lines:/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Clipboard Preview Lines:/ })).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'Thumbnail Height' })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Focus When Opening Window:/ })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(await screen.findByRole('textbox', { name: 'Thumbnail Height' })).toBeTruthy();
  });

  it('saves Link Previews toggle under Smart Views without exposing third-party favicon providers', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let storedOptions = {
      excludedApps: [],
      ignoredPasteboardTypes: [],
      ignoredRegexps: [],
      ignoreSecrets: false,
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
    fireEvent.click(screen.getByRole('button', { name: 'Smart Views' }));

    const linkToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Link Previews' });
    expect(linkToggle.checked).toBe(true);
    expect(document.getElementById(linkToggle.getAttribute('aria-describedby') ?? '')?.textContent).toBe('Fetch webpage titles, cover images, and site favicons');
    expect(screen.queryByRole('button', { name: /Favicon Source/i })).toBeNull();

    // Hovering/focusing info icon reveals floating tooltip outside overflow-hidden card.
    const infoBtn = screen.getByRole('button', { name: 'Makes network requests to load link metadata and site favicons' });
    fireEvent.mouseEnter(infoBtn);
    const tip = await screen.findByRole('tooltip');
    expect(tip.textContent).toBe('Makes network requests to load link metadata and site favicons');
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(screen.queryByRole('tooltip')).toBeNull();

    fireEvent.click(linkToggle);
    await waitFor(() => expect(calls('clipboard_link_preview_set').at(-1)?.[1]).toEqual({ enabled: false }));
    expect(linkToggle.checked).toBe(false);

    await emit('locale_changed', 'zh-CN');
    const zhLinkToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: '链接预览' });
    expect(zhLinkToggle.checked).toBe(false);
    expect(document.getElementById(zhLinkToggle.getAttribute('aria-describedby') ?? '')?.textContent).toBe('获取网页标题、封面图与站点图标');
  });

  it('saves the shared opening focus from Clipboard settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Focus When Opening Window: Search Field' }));
    fireEvent.click(screen.getByRole('option', { name: 'Record List' }));
    await screen.findByRole('button', { name: 'Focus When Opening Window: Record List' });
    expect(calls('records_open_focus_set').at(-1)?.[1]).toEqual({ focus: 'list' });
  });

  it('restores only global shortcut bindings without altering feature enablement toggles', async () => {
    const prefs = bridge.snapshot.translationPreferences;
    bridge.snapshot.clipboardBinding = { code: 'KeyJ', modifiers: ['control', 'shift'] };
    prefs.shortcuts.openTranslation = { code: 'F8', modifiers: [] };
    prefs.quickTranslateEnabled = false;
    prefs.screenshotTranslateEnabled = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const restore = (name: string) => within(screen.getByRole('region', { name })).getByRole<HTMLButtonElement>('button', { name: 'Restore Default Shortcuts' });

    expect(within(screen.getByRole('region', { name: 'Global' })).getByRole('button', { name: 'Restore Default Shortcuts' })).toBeTruthy();
    expect(within(screen.getByRole('region', { name: 'In-App Reference' })).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    for (const groupName of ['Window', 'Clipboard', 'Quick Translate']) {
      fireEvent.click(screen.getByRole('button', { name: new RegExp(`^${groupName}\\d+$`) }));
      expect(within(screen.getByRole('group', { name: groupName })).queryByRole('button', { name: 'Restore Default Shortcuts' })).toBeNull();
    }

    fireEvent.click(restore('Global'));
    await waitFor(() => {
      expect(screen.getByLabelText('Open Clipboard History shortcut: ⌃ `').textContent).toBe('⌃`');
      expect(screen.getByLabelText('Quick Translate shortcut: F1').textContent).toBe('F1');
      expect(restore('Global').disabled).toBe(true);
    });
    // Feature toggles remain untouched when restoring global shortcut defaults.
    expect(prefs.quickTranslateEnabled).toBe(false);
    expect(prefs.screenshotTranslateEnabled).toBe(false);
  });

  it('shows the default Control and backquote shortcut', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect([...screen.getByLabelText('Open Clipboard History shortcut: ⌃ `').querySelectorAll('kbd')].map((key) => key.textContent)).toEqual(['⌃', '`']);
  });

  it('uses text-only headings and plain action labels in clipboard, ignore, and storage settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    expect(await screen.findByRole('button', { name: 'Add App' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.getAllByRole('heading').every((heading) => !heading.querySelector('svg'))).toBe(true);
    expect(screen.queryByRole('button', { name: 'Manual Cleanup' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Storage breakdown view: Overview' })).toBeTruthy();
  });

  it('groups global, window, clipboard, and quick translate shortcuts with only Global editable and without switches', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.getByRole('heading', { level: 1, name: 'Shortcuts' })).toBeTruthy();
    expect(screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)).toEqual(['Global', 'In-App Reference']);
    const allRowTitles = (groupEl: HTMLElement) => Array.from(groupEl.querySelectorAll('.settings-shortcut-row .settings-field-content'), (el) => el.textContent);
    const allRowKeys = (groupEl: HTMLElement) => Array.from(groupEl.querySelectorAll('.settings-shortcut-row .keycaps'), (el) => el.textContent);

    const globalEl = screen.getByRole('group', { name: 'Global' });
    const globalGroup = within(globalEl);
    expect(globalGroup.queryAllByRole('checkbox')).toHaveLength(0);
    expect(allRowTitles(globalEl)).toEqual([
      'Open Clipboard History', 'Quick Translate', 'Screenshot Translate',
    ]);
    expect(allRowKeys(globalEl)).toEqual(['⌃`', 'F1', 'F2']);
    expect(globalGroup.getAllByRole('button', { name: /^Clear .* shortcut$/ })).toHaveLength(3);

    // Reference groups under In-App Reference start collapsed and expand on demand.
    expect(screen.queryByRole('group', { name: 'Window' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Clipboard' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Quick Translate' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Window6' }));
    fireEvent.click(screen.getByRole('button', { name: 'Quick Translate4' }));
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard15' }));

    const windowEl = screen.getByRole('group', { name: 'Window' });
    expect(within(windowEl).queryAllByRole('checkbox')).toHaveLength(0);
    expect(within(windowEl).queryAllByRole('button')).toHaveLength(0);
    expect(allRowTitles(windowEl)).toEqual([
      'Hide Window', 'Focus Input', 'Switch Item', 'Pin / Unpin Window', 'Show Shortcuts', 'Open Settings',
    ]);
    expect(allRowKeys(windowEl)).toEqual(['Esc', '⌘F', '↑/↓', '⌥⌘P', '⌘K', '⌘,']);
    expect(document.querySelectorAll('.settings-shortcut-sep')).toHaveLength(2);

    const quickTranslateEl = screen.getByRole('group', { name: 'Quick Translate' });
    expect(within(quickTranslateEl).queryAllByRole('checkbox')).toHaveLength(0);
    expect(within(quickTranslateEl).queryAllByRole('button')).toHaveLength(0);
    expect(allRowTitles(quickTranslateEl)).toEqual(['Paste', 'Copy', 'Switch Translation Service', 'Switch Language']);
    expect(allRowKeys(quickTranslateEl)).toEqual(['↵', '⌘C', '⇧Tab', 'Tab']);

    const clipboardEl = screen.getByRole('group', { name: 'Clipboard' });
    expect(within(clipboardEl).queryAllByRole('checkbox')).toHaveLength(0);
    expect(within(clipboardEl).queryAllByRole('button')).toHaveLength(0);
    expect(allRowTitles(clipboardEl)).toEqual([
      'Paste as Plain Text / Path / Image Text', 'Translate', 'Pin / Unpin', 'Add / Remove Tag', 'Delete', 'Clear History',
      'Paste', 'Copy', 'Quick Paste Top 9 Items', 'Preview', 'Open Link, Email, or File',
      'Add / Edit Note', 'Open Filter Menu', 'Switch Detail View', 'Switch Type or Tag',
    ]);
    expect(allRowKeys(clipboardEl)).toEqual([
      '⌘↵', '⌘T', '⌘P', '⌘D', '⌘⌫', '⌥⌘⌫',
      '↵', '⌘C', '⌘1-9', 'Space', '⌘O', '⌘N', '⇧Tab', 'Tab', '←/→',
    ]);

    expect(screen.queryByRole('group', { name: 'Record Actions' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
    await emit('locale_changed', 'zh-CN');
    expect(screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)).toEqual(['全局', '窗口内快捷键参考']);
    expect(screen.getAllByRole('button', { name: '恢复默认快捷键' })).toHaveLength(1);
    for (const name of ['加入/移出标签', '置顶/取消置顶', '添加/编辑备注']) {
      expect(screen.getByText(name)).toBeTruthy();
      expect(screen.queryByRole('checkbox', { name })).toBeNull();
    }
    await emit('locale_changed', 'en');
    // Clipboard settings exposes the synchronized inline global shortcut row under Window & Search.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getByRole('button', { name: 'Clear Open Clipboard History shortcut' })).toBeTruthy();
  });

  it('switches global shortcut recording between rows and releases capture on navigation', async () => {
    bridge.snapshot.clipboardBinding = null;
    bridge.snapshot.translationPreferences.shortcuts.openTranslation = null;
    const user = userEvent.setup(); await mount('settings');
    await user.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const globalClipboard = screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    const globalQuick = screen.getByRole('button', { name: 'Quick Translate shortcut' });
    await user.click(globalClipboard);
    expect(globalClipboard.getAttribute('aria-pressed')).toBe('true');
    await user.click(globalQuick);
    expect(globalClipboard.getAttribute('aria-pressed')).toBe('false');
    expect(globalQuick.getAttribute('aria-pressed')).toBe('true');
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(screen.getByLabelText('Quick Translate shortcut: ⌘ J').textContent).toBe('⌘J'));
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
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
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
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const recorder = screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    fireEvent.click(recorder);
    expect(screen.queryByRole('button', { name: 'Choose Keys' })).toBeNull();
    // A modifier-tap event emitted when WebView misses the main key must not replace the binding.
    fireEvent.keyDown(recorder, { key: 'Meta', code: 'MetaLeft' });
    expect(recorder.textContent).toBe('Press shortcut');
    expect(calls('clipboard_shortcut_set')).toHaveLength(0);
    fireEvent.keyDown(recorder, { key: 'j', code: 'KeyJ', metaKey: true });
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: ⌘ J').textContent).toBe('⌘J'));
    expect(calls('clipboard_shortcut_set')).toHaveLength(1);
    expect(bridge.snapshot.clipboardBinding).toEqual({ code: 'KeyJ', modifiers: ['meta'] });
  });

  it('omits decorative shortcut subtitles across Shortcuts and Translation settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(document.querySelectorAll('.settings-shortcut-tip')).toHaveLength(0);
    expect(document.querySelectorAll('.settings-shortcut-row .settings-field-subtitle')).toHaveLength(0);
    expect(screen.queryByRole('button', { name: / info$/ })).toBeNull();

    expect(screen.queryByText('Open the Quick Translate window')).toBeNull();
    expect(screen.queryByText('Translates the selected text or image record')).toBeNull();
    expect(screen.queryByText('Pastes plain text, file paths, or image OCR/QR text; requires Accessibility')).toBeNull();

    // Translation settings explain Auto Fallback privacy behavior while keeping Selection Translate clean.
    fireEvent.click(screen.getByRole('button', { name: /^Translation$/ }));
    expect(document.querySelector('[data-setting-key="translation.autoFallback"] .settings-field-subtitle')?.textContent).toContain('Switches service when the current one fails');
    expect(document.querySelector('[data-setting-key="translation.autofillSelectedText"] .settings-field-subtitle')).toBeNull();
  });

  it('keeps other global shortcut rows and restore action active while clearing a global shortcut', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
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
    const restoreButton = screen.getByRole<HTMLButtonElement>('button', { name: 'Restore Default Shortcuts' });

    fireEvent.click(clipboardDelete);
    await waitFor(() => expect(clipboardDelete.disabled).toBe(true));
    expect(quickDelete.disabled).toBe(false);
    expect(restoreButton.disabled).toBe(true);

    finishSave();
    await waitFor(() => expect(screen.getByRole('button', { name: 'Open Clipboard History shortcut' }).textContent).toBe('Add Shortcut'));
    expect(restoreButton.disabled).toBe(false);
  });

  it('syncs the capture switch with menu bar events and preserves recording types without dimming size limits', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          ignoreSecrets: false,
          pasteAsPlainText: false,
          maxTextSizeMb: 16,
          maxImageSizeMb: 64,
        });
      }
      return baseInvoke(name, args);
    });
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const capture = screen.getByRole('region', { name: 'Capture' });
    const captureCards = capture.querySelector('.clipboard-capture-cards') as HTMLElement;
    const [, limitsCard] = Array.from(captureCards.querySelectorAll('.settings-group'));
    const master = within(capture).getByRole<HTMLInputElement>('checkbox', { name: 'Record Clipboard History' });
    expect(master.checked).toBe(true);
    expect(captureCards.getAttribute('data-dimmed')).toBeNull();
    expect(within(capture).queryByRole('status')).toBeNull();
    const maxText = await within(limitsCard as HTMLElement).findByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    const maxImage = within(limitsCard as HTMLElement).getByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });
    expect(maxText.value).toBe('16');
    expect(maxImage.value).toBe('64');
    await emit('clipboard_capture_changed', false);
    expect(master.checked).toBe(false);
    expect(captureCards.getAttribute('data-dimmed')).toBe('true');
    // Child recording type checkboxes stay editable while dimmed when Capture is off.
    expect(within(capture).getByRole<HTMLInputElement>('checkbox', { name: 'Images' }).disabled).toBe(false);
    expect(within(limitsCard as HTMLElement).getByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' }).disabled).toBe(false);
    expect(within(limitsCard as HTMLElement).getByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' }).disabled).toBe(false);
    await emit('clipboard_capture_changed', true);
    expect(master.checked).toBe(true);
    expect(captureCards.getAttribute('data-dimmed')).toBeNull();
    expect(within(capture).getByRole<HTMLInputElement>('checkbox', { name: 'Images' }).disabled).toBe(false);
    expect(within(capture).queryByRole('status')).toBeNull();
    const imagesCheckbox = within(capture).getByRole('checkbox', { name: 'Images' });
    expect(document.getElementById(imagesCheckbox.getAttribute('aria-describedby') ?? '')?.textContent).toBe('Screenshots and copied images; image files count as Files');
  });

  it('toggles content checkboxes via native label or checkbox/keyboard and preserves them when recording resumes', async () => {
    const user = userEvent.setup();
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const captureRegion = screen.getByRole('region', { name: 'Capture' });
    const image = within(captureRegion).getByRole<HTMLInputElement>('checkbox', { name: 'Images' });
    expect(image.checked).toBe(true);
    expect(image.matches(':disabled')).toBe(false);
    // Clicking the associated label toggles the checkbox cleanly.
    await user.click(within(captureRegion).getByText('Images', { exact: true }));
    await waitFor(() => expect(image.checked).toBe(false));
    expect(calls('clipboard_recording_type_set')[0][1]).toEqual({ kind: 'image', enabled: false });
    expect(screen.queryByText('Recording paused. Resume from the menu bar')).toBeNull();
    await emit('clipboard_capture_changed', true);
    expect(image.checked).toBe(false);
    await user.click(image);
    await waitFor(() => expect(image.checked).toBe(true));
    expect(calls('clipboard_recording_type_set').at(-1)?.[1]).toEqual({ kind: 'image', enabled: true });
    await user.click(within(captureRegion).getByText('Images', { exact: true }));
    await waitFor(() => { expect(image.checked).toBe(false); expect(image.hasAttribute('aria-disabled')).toBe(false); });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Text' }));
    await waitFor(() => {
      const text = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Text' });
      expect(text.checked).toBe(false);
      expect(text.hasAttribute('aria-disabled')).toBe(false);
    });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Files' }));
    await waitFor(() => expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Files' }).checked).toBe(false));
    // Unchecking all recording types does not show any inline note or toast.
    expect(screen.queryByText('No content types selected. New copies won’t be recorded')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
    image.focus();
    await user.keyboard(' ');
    expect(image.checked).toBe(true);
    expect(calls('clipboard_recording_type_set').at(-1)?.[1]).toEqual({ kind: 'image', enabled: true });
  });

  it('deletes, records, cancels, and restores global clipboard shortcut, retaining empty state on conflict', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    const shortcuts = screen.getByRole('region', { name: 'Global' });
    const restore = within(shortcuts).getByRole('button', { name: 'Restore Default Shortcuts' });
    // Bound keycaps are not clickable; trash button deletes the binding and reveals clickable Add Shortcut.
    expect(within(shortcuts).queryByRole('button', { name: 'Open Clipboard History shortcut' })).toBeNull();
    expect(screen.getByLabelText('Open Clipboard History shortcut: ⌃ `').textContent).toBe('⌃`');
    fireEvent.click(screen.getByRole('button', { name: 'Clear Open Clipboard History shortcut' }));
    const control = () => screen.getByRole('button', { name: 'Open Clipboard History shortcut' });
    await waitFor(() => expect(control().textContent).toBe('Add Shortcut'));
    expect(screen.queryByRole('button', { name: 'Clear Open Clipboard History shortcut' })).toBeNull();

    fireEvent.click(control());
    expect(within(control()).getByText('Press shortcut')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'F1', code: 'F1' });
    const conflict = await screen.findByRole('alert');
    expect(conflict.textContent).toContain('Already assigned to Quick Translate.');
    expect(control().textContent).toBe('Add Shortcut');

    fireEvent.click(control());
    fireEvent.keyDown(window, { key: 'j', code: 'KeyJ', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: ⌃ ⇧ J').textContent).toBe('⌃⇧J'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Clear Open Clipboard History shortcut' }));
    await waitFor(() => expect(control().textContent).toBe('Add Shortcut'));
    fireEvent.click(control());
    fireEvent.click(control());
    expect(control().textContent).toBe('Add Shortcut');

    fireEvent.click(control());
    fireEvent.keyDown(window, { key: 'F6', code: 'F6' });
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: F6').textContent).toBe('F6'));

    fireEvent.click(restore);
    await waitFor(() => expect(screen.getByLabelText('Open Clipboard History shortcut: ⌃ `').textContent).toBe('⌃`'));
    expect(within(shortcuts).queryByRole('status')).toBeNull();
  });

  it('does not mount uninitialized Ignore checkboxes before options resolve and reuses cached state across tab switches', async () => {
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
          ignoreSecrets: true,
          pasteAsPlainText: false,
        });
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    // Before clipboard_options_get resolves, checkboxes must not mount as checked=false (which would animate to true).
    expect(screen.queryByRole('checkbox', { name: 'Ignore Sensitive Credentials' })).toBeNull();

    await act(async () => {
      resolveOptions({
        excludedApps: [],
        ignoredPasteboardTypes: ['com.apple.is-remote-clipboard'],
        ignoredRegexps: [],
        ignoreSecrets: true,
        pasteAsPlainText: false,
      });
    });

    const secrets = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Ignore Sensitive Credentials' });
    expect(secrets.checked).toBe(true);

    // Switching away and returning to Capture Rules renders checked=true immediately from cache with no OFF->ON flip.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    expect(screen.getByRole<HTMLInputElement>('checkbox', { name: 'Ignore Sensitive Credentials' }).checked).toBe(true);
  });

  it('disables recording on unsupported platforms and storage failure', async () => {
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    expect(screen.getByRole('checkbox', { name: 'Images' }).matches(':disabled')).toBe(true);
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
    expect(screen.queryByText('Recording paused. Resume from the menu bar')).toBeNull();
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
      if (name === 'clipboard_ignore_secrets_set') return Boolean((args as { enabled: boolean }).enabled);
      if (name === 'clipboard_excluded_app_pick') return [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }, { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' }, { bundleId: 'com.example.synthetic', name: 'Synthetic App' }];
      if (name === 'clipboard_excluded_app_remove') return [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }, { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' }];
      if (name === 'records_storage_info') return { bytes: 4000, limit: 500, breakdown: defaultBreakdown };
      if (name === 'storage_location_info') {
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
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
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    await screen.findByRole('region', { name: 'Ignore Rules' });
  }
  async function openStorageSettings() {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByText('4 KB');
  }

  it('separates Clipboard interaction settings from Capture Rules and Storage pages without sub-tabs', async () => {
    await openSettings();
    expect(screen.queryByRole('tablist')).toBeNull();
    for (const name of ['Window & Search', 'Paste & Actions', 'Display & Preview']) {
      expect(screen.getByRole('region', { name })).toBeTruthy();
    }
    expect(screen.queryByRole('region', { name: 'Capture' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Ignore Rules' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Display & Behavior' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Search' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Retention Rules' })).toBeNull();

    const pasteActions = screen.getByRole('region', { name: 'Paste & Actions' });
    const pasteCards = pasteActions.querySelectorAll('.settings-card-stack > .settings-group');
    expect(pasteCards).toHaveLength(2);
    expect([...pasteCards[0].querySelectorAll('[data-setting-key]')].map((el) => (el as HTMLElement).dataset.settingKey)).toEqual([
      'clipboard.pasteFormat',
      'clipboard.promoteOnPaste',
      'clipboard.deleteConfirmPolicy',
    ]);
    expect([...pasteCards[1].querySelectorAll('[data-setting-key]')].map((el) => (el as HTMLElement).dataset.settingKey)).toEqual([
      'clipboard.leftClickAction',
      'clipboard.middleClickAction',
    ]);

    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const capture = await screen.findByRole('region', { name: 'Capture' });
    const heading = within(capture).getByRole('heading', { level: 2, name: 'Capture' });
    const headerRow = heading.parentElement!;
    expect(headerRow.dataset.settingKey).toBe('clipboard.captureEnabled');
    expect(within(headerRow).getByRole('checkbox', { name: 'Record Clipboard History' })).toBeTruthy();
    const captureCards = capture.querySelectorAll('.clipboard-capture-cards > .settings-group');
    expect(captureCards).toHaveLength(2);
    const types = within(captureCards[0] as HTMLElement).getByRole('group', { name: 'Content Types' });
    expect(within(types).getAllByRole('checkbox')).toHaveLength(3);
    expect(within(types).queryByRole('switch')).toBeNull();
    expect(within(types).queryByText('Stored as paths only; original files aren’t copied')).toBeNull();
    expect(within(captureCards[1] as HTMLElement).getByRole('textbox', { name: 'Max Text Capture Size' })).toBeTruthy();
    expect(within(captureCards[1] as HTMLElement).getByRole('textbox', { name: 'Max Image Capture Size' })).toBeTruthy();

    const ignoreRules = await screen.findByRole('region', { name: 'Ignore Rules' });
    expect(within(ignoreRules).getAllByRole('heading')).toHaveLength(1);
    expect(ignoreRules.querySelectorAll('.settings-group')).toHaveLength(1);
    expect(ignoreRules.querySelectorAll('.clipboard-ignore-block')).toHaveLength(4);
    expect(ignoreRules.querySelectorAll('.clipboard-tip-trigger')).toHaveLength(0);
    expect(within(ignoreRules).queryAllByRole('textbox')).toHaveLength(0);
    expect(within(ignoreRules).queryByRole('checkbox', { name: 'Ignore Universal Clipboard' })).toBeNull();
    expect(ignoreRules.textContent).toContain('Ignored Apps');
    expect(ignoreRules.textContent).not.toContain('Checks the active app only.');
    expect(ignoreRules.textContent).toContain('concealed and transient markers are always ignored');
    expect(ignoreRules.textContent).toContain('Skips copies whose first 256 KB matches; case-sensitive, up to 512 bytes each');
    const addApp = within(ignoreRules).getByRole('button', { name: 'Add App' });
    expect(addApp.textContent).toBe('Add');
    expect(addApp.classList.contains('clipboard-icon-button')).toBe(false);
    expect(addApp.getAttribute('aria-description')).toBeNull();
    const resetTypes = within(ignoreRules).getByRole('button', { name: 'Restore default pasteboard types' });
    expect(resetTypes.textContent).toBe('Restore Defaults');
    expect(resetTypes.classList.contains('clipboard-icon-button')).toBe(false);
    const addType = within(ignoreRules).getByRole('button', { name: 'Add Pasteboard Type' });
    expect(addType.textContent).toBe('Add');
    expect(addType.classList.contains('clipboard-icon-button')).toBe(false);
    fireEvent.click(addType);
    expect(addType.textContent).toBe('Cancel');
    const typeInput = within(ignoreRules).getByRole<HTMLInputElement>('textbox', { name: 'Pasteboard Types' });
    expect(typeInput.placeholder).toBe('org.example.SecretType');
    expect(document.activeElement).toBe(typeInput);
    fireEvent.keyDown(typeInput, { key: 'Escape' });
    expect(within(ignoreRules).queryByRole('textbox', { name: 'Pasteboard Types' })).toBeNull();
    expect(addType.textContent).toBe('Add');
    expect(document.activeElement).toBe(addType);
    const addRegex = within(ignoreRules).getByRole('button', { name: 'Add Text Regex' });
    expect(addRegex.textContent).toBe('Add');
    expect(addRegex.classList.contains('clipboard-icon-button')).toBe(false);
    fireEvent.click(addRegex);
    expect(addRegex.textContent).toBe('Cancel');
    const regexInput = within(ignoreRules).getByRole<HTMLInputElement>('textbox', { name: 'Text Regex' });
    expect(regexInput.placeholder).toBe('^sk-[A-Za-z0-9]+$');
    fireEvent.blur(regexInput);
    expect(within(ignoreRules).queryByRole('textbox', { name: 'Text Regex' })).toBeNull();
    expect(addRegex.textContent).toBe('Add');
    await emit('locale_changed', 'zh-CN');
    expect(screen.getByRole('heading', { level: 2, name: '忽略规则' })).toBeTruthy();
    expect(ignoreRules.textContent).toContain('忽略应用');
    expect(screen.getByRole('button', { name: '添加应用' }).textContent).toBe('添加');
    expect(screen.getByRole('button', { name: '恢复默认剪贴板类型' }).textContent).toBe('恢复默认');
    expect(screen.getByRole('button', { name: '添加剪贴板类型' }).textContent).toBe('添加');
    expect(screen.getByRole('button', { name: '添加文本正则' }).textContent).toBe('添加');
    await emit('locale_changed', 'en');
  });

  it('does not expose the retired automatic image indexing toggle', async () => {
    await openSettings();
    expect(screen.queryByRole('region', { name: 'Index image text automatically' })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Index image text automatically' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'About Image Text Indexing' })).toBeNull();
    expect(calls('clipboard_auto_image_index_set')).toHaveLength(0);
  });

  it('omits empty app lists and renders no extra hint tooltips when app names are unique', async () => {
    await openPrivacySettings([]);
    expect(screen.queryByRole('tooltip')).toBeNull();
    expect(screen.queryByRole('list', { name: 'Ignored Apps' })).toBeNull();
    const ignoreRules = screen.getByRole('region', { name: 'Ignore Rules' });
    expect(ignoreRules.querySelector('.clipboard-tip-trigger')).toBeNull();
  });

  it('shows the native icon next to the app name and falls back when the icon is absent or fails to load', async () => {
    const icon = 'data:image/png;base64,c3ludGhldGlj';
    await openPrivacySettings([{ ...excludedApps[0], iconDataUrl: icon }, excludedApps[1]]);
    const list = screen.getByRole('list', { name: 'Ignored Apps' });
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
    const list = await screen.findByRole('list', { name: 'Ignored Apps' });
    expect(list.textContent).toContain('Passwords');
    expect(list.textContent).toContain('Keychain Access');
    expect(list.textContent).not.toContain('com.apple.Passwords');
    expect(screen.getByText('Passwords').title).toBe('com.apple.Passwords');
    expect(screen.queryByRole('dialog', { name: 'Ignored Apps' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Add App' }));
    await screen.findByText('Synthetic App');
    fireEvent.click(screen.getByRole('button', { name: 'Remove Synthetic App' }));
    await waitFor(() => expect(screen.queryByText('Synthetic App')).toBeNull());
    expect(calls('clipboard_excluded_app_remove')[0][1]).toEqual({ bundleId: 'com.example.synthetic' });
  });

  it('discloses duplicate app identifiers inline inside chips without info buttons and removes by exact identifier', async () => {
    await openPrivacySettings([...excludedApps, { bundleId: 'com.example.passwords', name: 'Passwords' }]);
    for (const bundleId of ['com.apple.Passwords', 'com.example.passwords']) {
      expect(screen.queryByRole('button', { name: `About Passwords (${bundleId})` })).toBeNull();
      const chipBundle = screen.getByText(bundleId);
      expect(chipBundle.className).toBe('clipboard-excluded-bundle');
      expect(chipBundle.title).toBe(bundleId);
    }
    expect(screen.queryByText('com.apple.keychainaccess')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Remove Passwords (com.example.passwords)' }));
    await waitFor(() => expect(screen.getAllByText('Passwords')).toHaveLength(1));
    expect(calls('clipboard_excluded_app_remove')[0][1]).toEqual({ bundleId: 'com.example.passwords' });
    expect(screen.queryByText('com.apple.Passwords')).toBeNull();
    expect(screen.queryByText('com.apple.keychainaccess')).toBeNull();
  });

  it('defaults to 500 items and 0 days, auto-saves after 2s inactivity without Save button, and confirms a lower custom count', async () => {
    await openStorageSettings();
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    expect(limit.value).toBe('500');
    expect(age.value).toBe('0');
    expect(screen.queryByRole('textbox', { name: 'Auto Cleanup Interval' })).toBeNull();
    expect(screen.queryByText('Keep History For')).toBeNull();
    expect(limit.getAttribute('aria-description')).toContain('0 means no limit');

    vi.useFakeTimers();
    try {
      for (const value of ['-1', '5.5', '1000001']) {
        fireEvent.change(limit, { target: { value } });
        expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
        expect(limit.getAttribute('aria-invalid')).toBe('true');
      }
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('records_cleanup_preview')).toHaveLength(0);

      // Typing a valid partial draft never interrupts the user with an auto-save timer dialog after 2s.
      fireEvent.change(limit, { target: { value: '13' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('records_cleanup_preview')).toHaveLength(0);
      expect(screen.queryByRole('alertdialog')).toBeNull();

      // Completing input and submitting (Enter) opens the destructive confirmation dialog without Enter shortcut hint.
      fireEvent.change(limit, { target: { value: '137' } });
      fireEvent.submit(limit.closest('form')!);
      await act(async () => { await Promise.resolve(); });

      const dialog = screen.getByRole('alertdialog');
      expect(dialog.textContent).toContain('Permanently removes 4 ordinary items');
      expect(calls('records_cleanup_preview')[0][1]).toEqual({ policy: { limit: 137 } });
      const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
      const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
      expect(cancel).toBe(document.activeElement);
      expect(cancel.textContent).toBe('CancelEsc');
      expect(applyBtn.textContent).toBe('Apply & Remove');
      expect(applyBtn.getAttribute('aria-keyshortcuts')).toBeNull();
      fireEvent.keyDown(cancel, { key: 'Escape' });
      expect(limit.value).toBe('500');
      expect(calls('records_cleanup_apply')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('auto-saves unlimited count (0) after 2s inactivity without dialog when preview affects no items', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    let limit = 500;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      const request = args as { policy?: { limit: number } };
      if (name === 'records_storage_info') return { bytes: 1900, limit, breakdown: defaultBreakdown };
      if (name === 'records_cleanup_preview') return { count: 0, token: 'empty-preview' };
      if (name === 'records_cleanup_apply') {
        limit = request.policy!.limit;
        return { removed: 0, mediaCleanupFailed: false };
      }
      return invoke(name, args);
    });
    vi.useFakeTimers();
    try {
      expect(screen.queryByRole('textbox', { name: 'Auto Cleanup Interval' })).toBeNull();
      const limitInput = screen.getByRole('textbox', { name: 'Max History Items' });
      fireEvent.change(limitInput, { target: { value: '0' } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      // Waiting 2s does not auto-submit mid-editing; blur saves cleanly when preview affects 0 items.
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(calls('records_cleanup_apply')).toHaveLength(0);
      fireEvent.blur(limitInput, { relatedTarget: document.body });
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      expect(calls('records_cleanup_apply')[0][1]).toEqual({
        policy: { limit: 0 },
        token: 'empty-preview',
      });
      expect(screen.queryByRole('alertdialog')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('confirms changing custom retention period days without changing count limit', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    fireEvent.change(age, { target: { value: '14' } });
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    fireEvent.submit(age.closest('form')!);
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(dialog.textContent).toContain('4 ordinary items');
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Apply & Remove' }));
    await waitFor(() => expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 14 },
      token: 'preview-token',
    }));
  });

  it('runs per-row cleanup with protected-item opt-in, bookmark group selection, and refreshes storage', async () => {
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

    // 1. Per-row content-type cleanup deletes ordinary items only without extra protected checkboxes.
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    let dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    // Initial focus lands on Cancel so pressing Enter immediately closes safely without deleting.
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Cancel' }));
    fireEvent.keyDown(within(dialog).getByRole('button', { name: 'Cancel' }), { key: 'Enter' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('records_storage_cleanup_apply')).toHaveLength(0);

    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    dialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    const confirm = within(dialog).getByRole<HTMLButtonElement>('button', { name: 'Clean Up' });
    expect(within(dialog).queryByRole('checkbox')).toBeNull();
    expect(dialog.querySelector('p')?.textContent).toContain('Permanently deletes 3 items');
    expect(dialog.hasAttribute('aria-describedby')).toBe(true);
    expect(confirm.disabled).toBe(false);
    expect(confirm.textContent).toBe('Clean Up');
    expect(confirm.getAttribute('aria-keyshortcuts')).toBeNull();
    // Destructive alertdialog requires explicitly focusing Clean Up before Enter applies deletion.
    confirm.focus();
    fireEvent.keyDown(confirm, { key: 'Enter' });
    await waitFor(() => expect(document.querySelector('.storage-usage-total')?.textContent).toBe('2 KB'));
    expect(screen.queryByText('4 KB')).toBeNull();
    const usageRegion = screen.getByRole('region', { name: 'Usage & Cleanup' });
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

    // 2. Switch to By Status view and test Bookmark group picker dialog (no verbose top paragraph, optional "Also delete bookmark groups").
    fireEvent.click(screen.getByRole('button', { name: 'Storage breakdown view: Overview' }));
    fireEvent.click(screen.getByRole('option', { name: 'By Status' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Clean Up Tags' }));
    const bmDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Tagged Items?' });
    expect(bmDialog.querySelector('p')?.textContent).toContain('including pinned ones');
    const bmConfirm = within(bmDialog).getByRole<HTMLButtonElement>('button', { name: 'Clean Up' });
    expect(bmConfirm.disabled).toBe(true);
    const workBox = within(bmDialog).getByRole<HTMLInputElement>('checkbox', { name: /Work/ });
    const emptyBox = within(bmDialog).getByRole<HTMLInputElement>('checkbox', { name: /Empty/ });
    const deleteGroupsBox = within(bmDialog).getByRole<HTMLInputElement>('checkbox', { name: 'Also delete selected tags' });
    expect(deleteGroupsBox.checked).toBe(false);
    expect(emptyBox.disabled).toBe(true);
    // Checking "Also delete bookmark groups" unlocks empty custom groups for deletion too.
    fireEvent.click(deleteGroupsBox);
    expect(emptyBox.disabled).toBe(false);
    fireEvent.click(workBox);
    expect(bmConfirm.disabled).toBe(false);
    fireEvent.click(bmConfirm);
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(2));
    expect(calls('records_storage_cleanup_apply')[1][1]).toEqual({
      target: 'bookmarks',
      deleteGroups: true,
      bookmarkIds: ['bm-work'],
      token: 'a'.repeat(64),
    });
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
    expect(within(screen.getByRole('region', { name: 'Usage & Cleanup' })).queryByRole('status')).toBeNull();
    expect(screen.getByRole('status').textContent).toBe('Cleaned up 1 item, freed ~512 KB');
    expect(screen.getByRole('alert').textContent).toContain('some local image copies');
  });

  it('protects pinned and bookmarked items on content-type rows without rendering a confirm button when only protected items remain', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_preview') {
        return { token: 'b'.repeat(64), count: 0, bytes: 0, protectedCount: 2, protectedBytes: 800 };
      }
      return invoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Images' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.querySelector('p')?.textContent).toContain('No ordinary items to clean up');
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

  it('offers four mutually exclusive search rules and keeps all scopes active without extra scope checkboxes', async () => {
    await openSettings();
    expect(screen.queryByRole('group', { name: 'Search Scope' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Search Rule: Mixed Match' }));
    expect(screen.getAllByRole('option').map((option) => option.textContent)).toEqual(['Exact Match', 'Fuzzy Match', 'Regular Expression', 'Mixed Match']);
    fireEvent.click(screen.getByRole('option', { name: 'Fuzzy Match' }));
    const fuzzy = await screen.findByRole('button', { name: 'Search Rule: Fuzzy Match' });
    expect(calls('clipboard_search_set').at(-1)?.[1]).toEqual({ search: { mode: 'fuzzy', body: true, note: true, imageText: true } });
    fireEvent.click(fuzzy);
    fireEvent.click(screen.getByRole('option', { name: 'Regular Expression' }));
    await screen.findByRole('button', { name: 'Search Rule: Regular Expression' });
    expect(calls('clipboard_search_set').at(-1)?.[1]).toEqual({ search: { mode: 'regex', body: true, note: true, imageText: true } });
    fireEvent.click(screen.getByRole('button', { name: 'Search Rule: Regular Expression' }));
    fireEvent.click(screen.getByRole('option', { name: 'Exact Match' }));
    await screen.findByRole('button', { name: 'Search Rule: Exact Match' });
    expect(calls('clipboard_search_set').at(-1)?.[1]).toEqual({ search: { mode: 'exact', body: true, note: true, imageText: true } });
  });

  it('toggles clipboard recording in Settings, manages custom UTI/regex ignore rules, and configures launch at login and preview lines under General', async () => {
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
      if (name === 'clipboard_ignored_regex_update') {
        const { oldPattern, newPattern } = args as { oldPattern: string; newPattern: string };
        if (newPattern === '[invalid') throw 'clipboard_invalid_regex';
        const index = regexps.indexOf(oldPattern);
        if (index >= 0) {
          const dupIndex = regexps.findIndex((existing, i) => i !== index && existing === newPattern);
          if (dupIndex >= 0) regexps.splice(index, 1);
          else regexps[index] = newPattern;
        }
        return [...regexps];
      }
      if (name === 'clipboard_ignored_regex_remove') {
        const value = (args as { pattern: string }).pattern;
        const idx = regexps.indexOf(value);
        if (idx >= 0) regexps.splice(idx, 1);
        return [...regexps];
      }
      return invoke(name, args);
    });

    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const recordToggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Record Clipboard History' });
    expect(recordToggle.checked).toBe(true);
    fireEvent.click(recordToggle);
    await waitFor(() => expect(calls('clipboard_capture_set').at(-1)?.[1]).toEqual({ enabled: false }));
    expect(recordToggle.checked).toBe(false);

    const ignoreRules = await screen.findByRole('region', { name: 'Ignore Rules' });
    const addType = within(ignoreRules).getByRole('button', { name: 'Add Pasteboard Type' });
    fireEvent.click(addType);
    const typeInput = within(ignoreRules).getByRole('textbox', { name: 'Pasteboard Types' });
    const typeSection = within(typeInput.closest('.clipboard-ignore-block')! as HTMLElement);
    fireEvent.change(typeInput, { target: { value: 'bad type' } });
    fireEvent.click(typeSection.getByRole('button', { name: 'Add' }));
    await waitFor(() => expect(typeInput.getAttribute('aria-invalid')).toBe('true'));
    expect(typeSection.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('alert').textContent).toBe('Enter a valid pasteboard type identifier.');
    fireEvent.change(typeInput, { target: { value: 'org.example.SecretType' } });
    expect(typeInput.getAttribute('aria-invalid')).toBeNull();
    fireEvent.click(typeSection.getByRole('button', { name: 'Add' }));
    await typeSection.findByText('org.example.SecretType');
    const removeType = typeSection.getByRole('button', { name: 'Remove org.example.SecretType' });
    removeType.focus();
    fireEvent.click(removeType);
    await waitFor(() => expect(typeSection.queryByText('org.example.SecretType')).toBeNull());
    expect(document.activeElement).toBe(addType);

    const addRegex = within(ignoreRules).getByRole('button', { name: 'Add Text Regex' });
    fireEvent.click(addRegex);
    const regexInput = within(ignoreRules).getByRole('textbox', { name: 'Text Regex' });
    const regexSection = within(regexInput.closest('.clipboard-ignore-block')! as HTMLElement);
    fireEvent.change(regexInput, { target: { value: '[invalid' } });
    fireEvent.click(regexSection.getByRole('button', { name: 'Add' }));
    await waitFor(() => expect(regexInput.getAttribute('aria-invalid')).toBe('true'));
    expect(regexSection.queryByRole('alert')).toBeNull();
    expect(screen.getAllByRole('alert').at(-1)?.textContent).toBe('Enter a valid regular expression.');
    fireEvent.change(regexInput, { target: { value: '^sk-[0-9]+$' } });
    expect(regexInput.getAttribute('aria-invalid')).toBeNull();
    fireEvent.click(regexSection.getByRole('button', { name: 'Add' }));
    await regexSection.findByText('^sk-[0-9]+$');

    // Inline regex editing updates via clipboard_ignored_regex_update and surfaces validation errors via toast.
    fireEvent.click(regexSection.getByRole('button', { name: 'Edit ^sk-[0-9]+$' }));
    const editRegexInput = regexSection.getByRole<HTMLInputElement>('textbox', { name: 'Edit ^sk-[0-9]+$' });
    fireEvent.change(editRegexInput, { target: { value: '[invalid' } });
    fireEvent.submit(editRegexInput.closest('form')!);
    await waitFor(() => expect(editRegexInput.getAttribute('aria-invalid')).toBe('true'));
    expect(screen.getAllByRole('alert').at(-1)?.textContent).toBe('Enter a valid regular expression.');
    fireEvent.change(editRegexInput, { target: { value: '^tok-[a-z]+$' } });
    fireEvent.submit(editRegexInput.closest('form')!);
    await regexSection.findByText('^tok-[a-z]+$');
    expect(calls('clipboard_ignored_regex_update').at(-1)?.[1]).toEqual({
      oldPattern: '^sk-[0-9]+$',
      newPattern: '^tok-[a-z]+$',
    });

    const removeRegex = regexSection.getByRole('button', { name: 'Remove ^tok-[a-z]+$' });
    removeRegex.focus();
    fireEvent.click(removeRegex);
    await waitFor(() => expect(regexSection.queryByText('^tok-[a-z]+$')).toBeNull());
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

  it('removes retired Copy and Translation shortcut groups from HotKey settings', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('button', { name: 'Copy shortcut' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Copy Primary Translation shortcut' })).toBeNull();
    expect(screen.queryByRole('group', { name: 'Translation' })).toBeNull();
  });

  it('previews and applies custom MB clipboard storage space limits while preserving existing retention fields', async () => {
    const invoke = bridge.invoke.getMockImplementation()!;
    let storedPolicy: { limit: number; maxAgeDays?: number; maxStorageMb?: number } = { limit: 500, maxAgeDays: 7 };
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
    const storageLimit = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Storage Limit' });
    expect(storageLimit.value).toBe('0');
    expect(storageLimit.closest('.settings-history-limit')?.querySelector('.settings-input-unit')?.textContent).toBe('MB');
    expect(screen.queryByRole('button', { name: 'Storage Limit info' })).toBeNull();
    expect(storageLimit.closest('.settings-field')?.querySelector('.settings-field-subtitle')?.textContent).toContain('0 means no limit');

    for (const invalid of ['-1', '12.5', '100001']) {
      fireEvent.change(storageLimit, { target: { value: invalid } });
      expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
      expect(storageLimit.getAttribute('aria-invalid')).toBe('true');
    }

    fireEvent.change(storageLimit, { target: { value: '300' } });
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    fireEvent.submit(storageLimit.closest('form')!);
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    fireEvent.click(within(dialog).getByRole('button', { name: /Apply & Remove/i }));
    await act(async () => { await Promise.resolve(); });
    expect(storageLimit.value).toBe('300');
    expect(calls('records_cleanup_apply').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 7, maxStorageMb: 300 },
      token: 'storage-limit-token',
    });
  });

  it('edits pre-populated pasteboard types inline with 2s inactivity auto-save and resets defaults including Universal Clipboard', async () => {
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
    let ignoreSecrets = false;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return { excludedApps, ignoredPasteboardTypes: [...types], ignoredRegexps: [], ignoreSecrets, pasteAsPlainText: false };
      }
      if (name === 'clipboard_ignored_type_update') {
        const { oldPasteboardType, newPasteboardType } = args as { oldPasteboardType: string; newPasteboardType: string };
        types = types.map((entry) => entry === oldPasteboardType ? newPasteboardType : entry);
        return [...types];
      }
      if (name === 'clipboard_ignored_type_add') {
        const { pasteboardType } = args as { pasteboardType: string };
        if (!types.includes(pasteboardType)) types = [...types, pasteboardType];
        return [...types];
      }
      if (name === 'clipboard_ignored_type_remove') {
        const { pasteboardType } = args as { pasteboardType: string };
        types = types.filter((entry) => entry !== pasteboardType);
        return [...types];
      }
      if (name === 'clipboard_ignored_types_reset') {
        types = [...defaultTypes];
        return [...types];
      }
      if (name === 'clipboard_ignore_secrets_set') {
        ignoreSecrets = Boolean((args as { enabled: boolean }).enabled);
        return ignoreSecrets;
      }
      return invoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const ignoreRules = await screen.findByRole('region', { name: 'Ignore Rules' });
    await within(ignoreRules).findByText('Pasteboard generator type');
    await within(ignoreRules).findByText('com.agilebits.onepassword');
    await within(ignoreRules).findByText('com.apple.is-remote-clipboard');

    const resetBtn = within(ignoreRules).getByRole<HTMLButtonElement>('button', { name: 'Restore default pasteboard types' });
    expect(resetBtn.disabled).toBe(true);

    // Inline edit a pre-populated type without a Save button; submits on Enter/blur without interrupting mid-typing.
    fireEvent.click(within(ignoreRules).getByRole('button', { name: 'Edit com.agilebits.onepassword' }));
    const editInput = within(ignoreRules).getByRole<HTMLInputElement>('textbox', { name: 'Edit com.agilebits.onepassword' });
    expect(within(ignoreRules).queryByRole('button', { name: 'Save' })).toBeNull();
    fireEvent.change(editInput, { target: { value: 'com.custom.vault' } });
    expect(within(ignoreRules).queryByRole('button', { name: 'Save' })).toBeNull();
    fireEvent.submit(editInput.closest('form')!);
    expect(await within(ignoreRules).findByText('com.custom.vault')).toBeTruthy();
    expect(calls('clipboard_ignored_type_update').at(-1)?.[1]).toEqual({
      oldPasteboardType: 'com.agilebits.onepassword',
      newPasteboardType: 'com.custom.vault',
    });

    // Removing com.apple.is-remote-clipboard and restoring defaults brings all 6 defaults back.
    fireEvent.click(within(ignoreRules).getByRole('button', { name: 'Remove com.apple.is-remote-clipboard' }));
    await waitFor(() => expect(within(ignoreRules).queryByText('com.apple.is-remote-clipboard')).toBeNull());
    expect(calls('clipboard_ignored_type_remove').at(-1)?.[1]).toEqual({ pasteboardType: 'com.apple.is-remote-clipboard' });
    expect(resetBtn.disabled).toBe(false);

    fireEvent.click(resetBtn);
    await waitFor(() => expect(calls('clipboard_ignored_types_reset')).toHaveLength(1));
    await within(ignoreRules).findByText('com.agilebits.onepassword');
    await within(ignoreRules).findByText('com.apple.is-remote-clipboard');
    expect(within(ignoreRules).queryByText('com.custom.vault')).toBeNull();
    expect(resetBtn.disabled).toBe(true);

    // Toggle built-in sensitive credential interception.
    const secrets = within(ignoreRules).getByRole<HTMLInputElement>('checkbox', { name: 'Ignore Sensitive Credentials' });
    expect(secrets.checked).toBe(false);
    fireEvent.click(secrets);
    await waitFor(() => expect(secrets.checked).toBe(true));
    expect(calls('clipboard_ignore_secrets_set').at(-1)?.[1]).toEqual({ enabled: true });
  });

  it('keeps preview delay as an independent dimmed-but-editable row in Display & Preview order and auto-saves after 2s inactivity', async () => {
    await openSettings();
    const behavior = screen.getByRole('region', { name: 'Display & Preview' });
    const orderedKeys = Array.from(behavior.querySelectorAll<HTMLElement>('.settings-search-row')).map((row) => row.dataset.settingKey);
    expect(orderedKeys).toEqual([
      'clipboard.imageHeight',
      'clipboard.autoPreview',
      'clipboard.previewDelay',
      'clipboard.showInvisibleCharacters',
    ]);
    const windowSearchOrderedKeys = Array.from(
      screen.getByRole('region', { name: 'Window & Search' }).querySelectorAll<HTMLElement>('.settings-search-row'),
    ).map((row) => row.dataset.settingKey);
    expect(windowSearchOrderedKeys).toEqual([
      'clipboard.windowPosition',
      'clipboard.openFocus',
      'clipboard.searchRule',
      'clipboard.keepSearchOnHide',
      'clipboard.keepFilterOnHide',
    ]);
    const toggle = within(behavior).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-Preview on Hover' });
    const delay = within(behavior).getByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
    expect(within(behavior).queryByRole('button', { name: 'Preview Delay info' })).toBeNull();
    expect(toggle.checked).toBe(true);
    expect(delay.closest('.settings-subrow')).toBeNull();
    expect(delay.closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBeUndefined();
    expect(delay.value).toBe('1000');
    expect(delay.disabled).toBe(false);
    expect(delay.closest('.settings-field')?.querySelector('.settings-field-subtitle')?.textContent).toBe('0–5,000 ms');

    // Editing never renders a Save button and waits 2s of inactivity before saving.
    vi.useFakeTimers();
    try {
      const beforeEdits = calls('clipboard_behavior_set').length;
      fireEvent.change(delay, { target: { value: '0' } });
      expect(within(behavior).queryByRole('button', { name: 'Save' })).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('clipboard_behavior_set')).toHaveLength(beforeEdits);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 0 });

      fireEvent.change(delay, { target: { value: '45' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(1200); });
      fireEvent.change(delay, { target: { value: '450' } });
      await act(async () => { await vi.advanceTimersByTimeAsync(1999); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 0 });
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 450 });

      // Out-of-range values mark red border only without alerts, and blur silently restores previous saved value.
      const countBeforeInvalid = calls('clipboard_behavior_set').length;
      fireEvent.change(delay, { target: { value: '5001' } });
      expect(delay.getAttribute('aria-invalid')).toBe('true');
      expect(delay.getAttribute('aria-describedby')).toBeNull();
      expect(within(behavior).queryByRole('alert')).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('clipboard_behavior_set')).toHaveLength(countBeforeInvalid);
      fireEvent.blur(delay);
      expect(delay.value).toBe('450');
      expect(delay.getAttribute('aria-invalid')).toBeNull();
      expect(within(behavior).queryByRole('alert')).toBeNull();
      expect(within(behavior).queryByRole('status')).toBeNull();
    } finally {
      vi.useRealTimers();
    }

    // Disabling Auto-open Preview keeps Preview Delay visible and editable as a dimmed independent row.
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewEnabled: false });
    expect(delay.closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBe('true');
    expect(delay.disabled).toBe(false);
    expect(delay.value).toBe('450');
    fireEvent.change(delay, { target: { value: '600' } });
    fireEvent.blur(delay);
    await waitFor(() => expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 600 }));
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewEnabled: true });
    expect(delay.closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBeUndefined();
    expect(delay.value).toBe('600');
  });

  it('configures left click and middle click actions independently without locking hover preview', async () => {
    await openSettings();
    const pasteActions = screen.getByRole('region', { name: 'Paste & Actions' });
    const displayPreview = screen.getByRole('region', { name: 'Display & Preview' });
    const leftClickTrigger = () => within(pasteActions).getByRole<HTMLButtonElement>('button', { name: /^Left Click:/ });
    const middleClickTrigger = () => within(pasteActions).getByRole<HTMLButtonElement>('button', { name: /^Middle Click:/ });
    const autoPreview = within(displayPreview).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-Preview on Hover' });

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

  it('renders concise inline subtitles without info buttons across settings pages and links switch labels via htmlFor', async () => {
    await openSettings();
    // Clicking switch label text toggles checkboxes via native htmlFor association.
    const autoPreview = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Auto-Preview on Hover' });
    fireEvent.click(screen.getByText('Auto-Preview on Hover'));
    await waitFor(() => expect(autoPreview.checked).toBe(false));
    fireEvent.click(screen.getByText('Auto-Preview on Hover'));
    await waitFor(() => expect(autoPreview.checked).toBe(true));
    expect(screen.queryByRole('button', { name: / info$/ })).toBeNull();
    expect(screen.queryByText('Affects auto-pasted text only')).toBeNull();
    expect(screen.queryByText('Opens details automatically after hovering over a record')).toBeNull();

    // Clipboard technical rules render concise inline subtitles while Thumbnail Height omits subtitles.
    expect(screen.queryByText('Maximum thumbnail height in the clipboard list')).toBeNull();
    expect(screen.getByText('Marks leading, trailing, and extra spaces, tabs, and line breaks in text preview')).toBeTruthy();
    expect(screen.queryByText('Exact & Fuzzy ignore case; Regex is case-sensitive; Mixed tries all three')).toBeNull();

    // Capture Rules holds Capture and Ignore Rules; Storage holds Retention Rules, Usage & Cleanup, and Backup & Data Folder.
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    expect(await screen.findByText('1–16 MB; oversized text is skipped, oversized rich text falls back to plain text')).toBeTruthy();
    expect(screen.getByText('1–64 MB; oversized images are skipped, file paths are unaffected')).toBeTruthy();
    const secrets = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Ignore Sensitive Credentials' });
    fireEvent.click(screen.getByText('Ignore Sensitive Credentials'));
    await waitFor(() => expect(secrets.checked).toBe(true));
    expect(screen.queryByRole('button', { name: / info$/ })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Ignore Universal Clipboard' })).toBeNull();
    expect(screen.queryByText('Checks the active app only.')).toBeNull();
    expect(screen.getByText(/concealed and transient markers are always ignored/)).toBeTruthy();
    expect(screen.getByText('Skips copies whose first 256 KB matches; case-sensitive, up to 512 bytes each')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByText('4 KB');
    expect(screen.queryByRole('button', { name: / info$/ })).toBeNull();
    expect(screen.queryByText(/refreshes every 5 min/)).toBeNull();

    expect(screen.getByText('Ordinary items only; the system clipboard is kept')).toBeTruthy();
    expect(screen.getByText('0–3,650 days (0 means no limit)')).toBeTruthy();
    expect(screen.getByText('0–1,000,000 items (0 means no limit)')).toBeTruthy();
    expect(screen.getByText('0–100,000 MB (0 means no limit; counts total history size)')).toBeTruthy();
    expect(screen.queryByText('0–720 hr. Runs retention cleanup periodically; 0 runs on launch only')).toBeNull();

    const usageRegion = screen.getByRole('region', { name: 'Usage & Cleanup' });
    expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('15 items');
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB');
    expect(within(usageRegion).queryByRole('button', { name: 'Refresh stats' })).toBeNull();
    expect(within(usageRegion).getByRole('button', { name: 'Clean Up All Ordinary Items' })).toBeTruthy();
    expect(usageRegion.querySelectorAll('.storage-usage-row')).toHaveLength(4);
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
    expect(usageRegion.querySelector('.storage-usage-row[data-storage-kind="cache"]')).toBeTruthy();
    expect(within(usageRegion).getByText('Plain text, links, emails, colors, and rich text')).toBeTruthy();
    expect(within(usageRegion).getByText('Image copies and recognized text')).toBeTruthy();
    expect(within(usageRegion).getByText('Paths and metadata only; excludes original files')).toBeTruthy();
    expect(within(usageRegion).getByText('Cache & Temp Files')).toBeTruthy();
    expect(within(usageRegion).getByText('Thumbnails, link previews, and temp files; safe to clear, rebuilt on demand')).toBeTruthy();
    expect(within(usageRegion).getByText('12 items')).toBeTruthy();
    expect(within(usageRegion).getByText('1.5 KB')).toBeTruthy();
    expect(within(usageRegion).getByText('2 items')).toBeTruthy();
    expect(within(usageRegion).getByText('2 KB')).toBeTruthy();
    expect(within(usageRegion).getByText('1 item')).toBeTruthy();
    expect(within(usageRegion).getByText('500 B')).toBeTruthy();

    // Switching view via header dropdown updates history breakdown rows cleanly across Overview -> By Type -> By Status while keeping Cache row.
    fireEvent.click(within(usageRegion).getByRole('button', { name: 'Storage breakdown view: Overview' }));
    fireEvent.click(screen.getByRole('option', { name: 'By Type' }));
    expect(usageRegion.querySelectorAll('.storage-usage-row')).toHaveLength(7);
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(6);
    expect(within(usageRegion).getByText('Includes rich text')).toBeTruthy();
    expect(within(usageRegion).queryByText('Web links and URL records')).toBeNull();
    expect(usageRegion.querySelector('.storage-usage-row[data-storage-kind="link"] .settings-field-subtitle')).toBeNull();

    fireEvent.click(within(usageRegion).getByRole('button', { name: 'Storage breakdown view: By Type' }));
    fireEvent.click(screen.getByRole('option', { name: 'By Status' }));
    expect(usageRegion.querySelectorAll('.storage-usage-row')).toHaveLength(4);
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
    expect(within(usageRegion).getByText('Not pinned or tagged')).toBeTruthy();
    expect(within(usageRegion).getAllByText('Kept during auto-retention')).toHaveLength(2);

    fireEvent.click(within(usageRegion).getByRole('button', { name: 'Storage breakdown view: By Status' }));
    fireEvent.click(screen.getByRole('option', { name: 'Overview' }));
    expect(usageRegion.querySelectorAll('.storage-usage-row')).toHaveLength(4);

    // Live storage updates sync total count, total size, and breakdown live.
    await emit('records_storage_changed', {
      bytes: 12_400_000,
      breakdown: {
        text: { bytes: 2_400_000, count: 20 },
        image: { bytes: 9_000_000, count: 3 },
        files: { bytes: 1_000_000, count: 1 },
      },
    });
    expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('24 items');
    expect(within(usageRegion).getByText('12.4 MB')).toBeTruthy();
    expect(within(usageRegion).getByText('20 items')).toBeTruthy();
    expect(within(usageRegion).getByText('9 MB')).toBeTruthy();

    // Storage also holds Backup & Data Folder; Advanced holds Proxy and Diagnostics (Log Folder); General handles Launch at Login and Permissions.
    const backupFoldersRegion = await screen.findByRole('region', { name: 'Backup & Data Folder' });
    expect(backupFoldersRegion.textContent).toContain('avoid cloud-synced folders');
    expect(within(backupFoldersRegion).queryByRole('button', { name: 'Clear Cache' })).toBeNull();
    expect(screen.queryByText('Runtime logs; never includes clipboard or translation text')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const diagnosticsRegion = await screen.findByRole('region', { name: 'Diagnostics' });
    expect(within(diagnosticsRegion).getByText('Runtime logs; never includes clipboard or translation text')).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Backup & Data Folder' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(screen.getByText('Allow the app to paste automatically, read selected text, and locate the text cursor')).toBeTruthy();
    expect(screen.getByText('Allow the app to capture screen regions for Screenshot Translate')).toBeTruthy();
    expect(screen.getByText('Allow the app to access files and folders protected by macOS')).toBeTruthy();
    const launch = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Launch at Login' });
    fireEvent.click(screen.getByText('Launch at Login'));
    await waitFor(() => expect(launch.checked).toBe(false));

    fireEvent.click(screen.getByRole('button', { name: 'Shortcuts' }));
    expect(screen.queryByRole('checkbox')).toBeNull();
  });

  it('opens directly to Storage from initialSettingsPage storage route and navigates on settings_page_requested', async () => {
    bridge.snapshot.initialSettingsPage = 'storage';
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') return { bytes: 4000, limit: 500, breakdown: defaultBreakdown };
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

  it('manages storage data directory under Storage Backup & Data Folder and log directory under Advanced Diagnostics with clear feedback and error handling', async () => {
    await openStorageSettings();
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'storage_open_data_dir' || name === 'storage_open_log_dir') return undefined;
      if (name === 'storage_data_dir_pick') {
        return {
          dataDir: '/Users/synthetic/NamiData',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: true,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      if (name === 'storage_data_dir_reset') {
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      return invoke(name, args);
    });

    const retentionRegion = screen.getByRole('region', { name: 'Retention Rules' });
    expect(retentionRegion.querySelectorAll('.clipboard-setting-icon')).toHaveLength(0);

    const dataFolderRegion = await screen.findByRole('region', { name: 'Backup & Data Folder' });
    expect(dataFolderRegion.querySelectorAll('.clipboard-setting-icon')).toHaveLength(0);
    expect(within(dataFolderRegion).queryByRole('button', { name: 'Clear Cache' })).toBeNull();
    expect(dataFolderRegion.querySelectorAll('.storage-location-item')).toHaveLength(1);
    expect(dataFolderRegion.querySelector('.storage-location-detail .storage-location-path')?.textContent).toBe('/Users/synthetic/Library/Application Support/dev.local.nami');
    expect(dataFolderRegion.querySelectorAll('.storage-location-detail .storage-location-actions button')).toHaveLength(3);
    expect(within(dataFolderRegion).queryByRole('button', { name: 'Open Log Folder' })).toBeNull();
    const resetBtn = within(dataFolderRegion).getByRole<HTMLButtonElement>('button', { name: 'Reset to Default' });
    expect(resetBtn.disabled).toBe(true);

    // Open data folder via icon button.
    fireEvent.click(within(dataFolderRegion).getByRole('button', { name: 'Open Folder' }));
    await waitFor(() => expect(calls('storage_open_data_dir')).toHaveLength(1));

    // Change data folder -> enables Reset to Default, updates displayed path, and shows floating toast.
    fireEvent.click(within(dataFolderRegion).getByRole('button', { name: 'Change Folder' }));
    await within(dataFolderRegion).findByText('/Users/synthetic/NamiData');
    expect(within(dataFolderRegion).queryByRole('status')).toBeNull();
    expect(screen.getAllByRole('status').some((node) => node.textContent?.includes('Data folder updated and migrated'))).toBe(true);
    expect(resetBtn.disabled).toBe(false);

    // Reset back to default folder requires confirmation dialog with Cancel focused first and omits Enter shortcut hint.
    fireEvent.click(resetBtn);
    const resetDirDialog = await screen.findByRole('alertdialog', { name: 'Restore Default Data Folder?' });
    expect(document.activeElement).toBe(within(resetDirDialog).getByRole('button', { name: /Cancel/ }));
    const moveRestoreBtn = within(resetDirDialog).getByRole('button', { name: 'Move & Restore' });
    expect(moveRestoreBtn.textContent).toBe('Move & Restore');
    expect(moveRestoreBtn.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.click(moveRestoreBtn);
    await within(dataFolderRegion).findByText('/Users/synthetic/Library/Application Support/dev.local.nami');
    expect(screen.getAllByRole('status').some((node) => node.textContent?.includes('Restored default data folder'))).toBe(true);
    expect(resetBtn.disabled).toBe(true);
    expect(calls('records_storage_info').every(([, args]) => args === undefined)).toBe(true);

    // Migration error surfaces specific alert in floating toast.
    bridge.invoke.mockImplementationOnce(() => Promise.reject('storage_dir_not_empty'));
    fireEvent.click(within(dataFolderRegion).getByRole('button', { name: 'Change Folder' }));
    const migrationAlert = await screen.findByRole('alert');
    expect(migrationAlert.classList.contains('settings-toast')).toBe(true);
    expect(migrationAlert.textContent).toContain('already contains Nami data');
    expect(within(dataFolderRegion).queryByRole('alert')).toBeNull();

    // Log Folder lives under Diagnostics on Advanced.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const diagnosticsRegion = await screen.findByRole('region', { name: 'Diagnostics' });
    await within(diagnosticsRegion).findByText('/Users/synthetic/Library/Logs/dev.local.nami');
    const openLogBtn = within(diagnosticsRegion).getByRole('button', { name: 'Open Log Folder' });
    expect(openLogBtn.textContent).toBe('');
    expect(openLogBtn.querySelector('svg')).toBeTruthy();
    fireEvent.click(openLogBtn);
    await waitFor(() => expect(calls('storage_open_log_dir')).toHaveLength(1));
  });

  it('prevents Enter on Cancel from deleting in policy cleanup dialog, merges sibling retention drafts on submit, and flushes valid preview delay on blur', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    fireEvent.change(age, { target: { value: '30' } });
    fireEvent.change(limit, { target: { value: '200' } });
    fireEvent.submit(limit.closest('form')!);
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 200, maxAgeDays: 30 },
    });
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    expect(document.activeElement).toBe(cancel);
    // Pressing Enter on Cancel cancels cleanly without calling records_cleanup_apply.
    fireEvent.keyDown(cancel, { key: 'Enter', code: 'Enter' });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Switching to Clipboard settings and editing hover preview delay flushes immediately on blur.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const autoPreview = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto-Preview on Hover' });
    expect(autoPreview.checked).toBe(true);
    const delay = screen.getByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
    fireEvent.change(delay, { target: { value: '320' } });
    fireEvent.blur(delay);
    await waitFor(() => expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ hoverPreviewDelayMs: 320 }));
  });

  it('flushes retention draft on group blur, omits misleading Enter hint on policy-change confirm, handles proxy edit-then-checkbox atomically, and surfaces storageUnavailable', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });

    // Editing Age and leaving the retention group flushes immediately without waiting 2s.
    fireEvent.change(age, { target: { value: '45' } });
    fireEvent.blur(age, { relatedTarget: document.body });
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 45 },
    });
    // Destructive policy-change dialog focuses Cancel safely by default and omits Enter shortcut hint.
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
    const applyBtn = within(dialog).getByRole('button', { name: 'Apply & Remove' });
    expect(document.activeElement).toBe(cancelBtn);
    expect(applyBtn.textContent).toBe('Apply & Remove');
    expect(applyBtn.getAttribute('aria-keyshortcuts')).toBeNull();
    fireEvent.click(cancelBtn);
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Pressing Escape on one invalid field reverts it, and blurring out saves the sibling valid draft.
    fireEvent.change(age, { target: { value: '60' } });
    fireEvent.change(limit, { target: { value: 'bad' } });
    fireEvent.keyDown(limit, { key: 'Escape' });
    fireEvent.blur(limit, { relatedTarget: document.body });
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 60 },
    });
    const dialog2 = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    fireEvent.click(within(dialog2).getByRole('button', { name: 'Cancel' }));

    // Proxy (under Advanced): typing host/port and clicking Microsoft Translate saves both atomically without premature blur save.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const proxyHost = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const proxyPort = screen.getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    const microsoftScope = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' });
    expect(microsoftScope.disabled).toBe(true);
    fireEvent.change(proxyHost, { target: { value: '127.0.0.1' } });
    fireEvent.change(proxyPort, { target: { value: '7890' } });
    expect(microsoftScope.disabled).toBe(false);
    fireEvent.blur(proxyPort, { relatedTarget: microsoftScope });
    expect(calls('translation_preferences_set')).toHaveLength(0);
    fireEvent.click(microsoftScope);
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:7890',
      proxyScopes: { microsoft: true, google: false, linkPreview: false },
    }));

    // When storageError is active, Advanced, Translation, Clipboard, Capture Rules, and Storage show "Storage unavailable" instead of "Not available on this platform yet".
    await emit('storage_error', 'storage_unavailable');
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    const openLog = screen.getByRole<HTMLButtonElement>('button', { name: 'Open Log Folder' });
    expect(openLog.disabled).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: 'Translation' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(4);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    expect(screen.getAllByText('Storage unavailable').length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText('Not available on this platform yet')).toBeNull();
    // Even under storageError, Data Folder path remains readable and Change Folder is disabled.
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Change Folder' }).disabled).toBe(true);
  });

  it('handles WKWebView null-relatedTarget clicks on proxy checkbox and ignore toggle, flushes auto-save on settings_before_close, and avoids blur race on row cleanup click', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    // WKWebView null relatedTarget on clicking a row cleanup button does not trigger premature retention preview.
    const cleanTextBtn = screen.getByRole('button', { name: 'Clean Up Text' });
    fireEvent.change(age, { target: { value: '21' } });
    fireEvent.mouseDown(cleanTextBtn);
    fireEvent.blur(age, { relatedTarget: null });
    fireEvent.click(cleanTextBtn);
    const cleanDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    expect(calls('records_storage_cleanup_preview').at(-1)?.[1]).toEqual({ target: 'text' });
    expect(calls('records_cleanup_preview')).toHaveLength(0);
    fireEvent.click(within(cleanDialog).getByRole('button', { name: 'Cancel' }));

    // Pending policy change flushes on settings_before_close and blocks closing when destructive confirmation opens.
    fireEvent.change(age, { target: { value: '21' } });
    await emit('settings_before_close', undefined);
    const retentionDialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));
    // Modified Enter must not apply; Escape cancels cleanly.
    fireEvent.keyDown(retentionDialog, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('records_cleanup_apply')).toHaveLength(0);
    fireEvent.keyDown(retentionDialog, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();

    // Switching sidebar page while a destructive retention draft is pending stays on Storage and opens confirmation.
    fireEvent.change(age, { target: { value: '14' } });
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    const blockedSwitchDialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    expect(screen.getByRole('heading', { level: 1, name: 'Storage' })).toBeTruthy();
    fireEvent.click(within(blockedSwitchDialog).getByRole('button', { name: 'Cancel' }));

    // In-flight Enter -> immediate settings_before_close awaits the pending preview instead of prematurely closing.
    let resolveInFlightPreview!: (value: unknown) => void;
    const prevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_cleanup_preview') {
        return new Promise((resolve) => { resolveInFlightPreview = resolve; });
      }
      return prevInvoke(name, args);
    });
    const closeCallsBefore = calls('settings_close_complete').length;
    fireEvent.change(age, { target: { value: '7' } });
    fireEvent.submit(age.closest('form')!);
    await emit('settings_before_close', undefined);
    expect(calls('settings_close_complete')).toHaveLength(closeCallsBefore);
    await act(async () => { resolveInFlightPreview({ count: 2, token: 'inflight-tok' }); });
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));
    bridge.invoke.mockImplementation(prevInvoke);
    fireEvent.click(within(screen.getByRole('alertdialog')).getByRole('button', { name: 'Cancel' }));

    // Proxy (under Advanced): filling host/port and toggling scope via WKWebView null-relatedTarget click probes and saves atomically without premature blur save.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const proxyHost = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Host' });
    const proxyPort = screen.getByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    const microsoftScope = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' });
    fireEvent.change(proxyHost, { target: { value: '127.0.0.1' } });
    fireEvent.change(proxyPort, { target: { value: '8088' } });
    fireEvent.keyDown(proxyPort, { key: 'Enter' });
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:8088',
    }));
    // WKWebView null relatedTarget on scope checkbox click probes and saves edit + scope atomically in one call.
    fireEvent.change(proxyPort, { target: { value: '8090' } });
    const savesBeforeToggle = calls('translation_preferences_set').length;
    fireEvent.mouseDown(microsoftScope);
    fireEvent.blur(proxyPort, { relatedTarget: null });
    fireEvent.click(microsoftScope);
    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(savesBeforeToggle + 1));
    expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:8090',
      proxyScopes: { microsoft: true, google: false, linkPreview: false },
    });

    // Verify settings_before_close flushes pending proxy URL draft (and resets enabled scopes on edit) cleanly and allows closing.
    fireEvent.change(proxyPort, { target: { value: '9099' } });
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:9099',
      proxyScopes: { microsoft: false, google: false, linkPreview: false },
    }));
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: true }));

    // Encrypted backup unlock failure (on Storage) preserves focus on password input via readOnly instead of disabled.
    const backupPrevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'backup_import_pick') return Promise.resolve({ token: 'tok-enc', fileName: 'secret.namibak', encrypted: true, summary: null });
      if (name === 'backup_import_unlock') return Promise.reject('backup_wrong_password');
      return backupPrevInvoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Import…' }));
    const unlockInput = await screen.findByLabelText<HTMLInputElement>('Backup Password');
    fireEvent.change(unlockInput, { target: { value: 'wrong-pass' } });
    fireEvent.submit(unlockInput.closest('form')!);
    expect((await screen.findByRole('alert')).textContent).toContain('Incorrect password');
    expect(unlockInput.disabled).toBe(false);
    expect(document.activeElement).toBe(unlockInput);
    fireEvent.click(within(screen.getByRole('dialog', { name: 'Unlock Encrypted Backup' })).getByRole('button', { name: /Cancel/ }));
    bridge.invoke.mockImplementation(backupPrevInvoke);

    // Clipboard ignore rule inline edit: blurring into sibling Text Regex '+' saves without yanking focus or closing Text Regex;
    // clicking same-row '+' saves the modified chip instead of discarding it.
    let pasteboardTypes = ['com.agilebits.onepassword', 'com.typeit4me.clipping'];
    const clipPrevInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({ excludedApps: [], ignoredPasteboardTypes: [...pasteboardTypes], ignoredRegexps: [], ignoreSecrets: false, pasteAsPlainText: false });
      }
      if (name === 'clipboard_ignored_type_update') {
        const { oldPasteboardType, newPasteboardType } = args as { oldPasteboardType: string; newPasteboardType: string };
        pasteboardTypes = pasteboardTypes.map((entry) => entry === oldPasteboardType ? newPasteboardType : entry);
        return Promise.resolve([...pasteboardTypes]);
      }
      return clipPrevInvoke(name, args);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const typeChip = await screen.findByRole('button', { name: 'Edit com.agilebits.onepassword' });
    fireEvent.click(typeChip);
    const chipEditor = screen.getByRole<HTMLInputElement>('textbox', { name: 'Edit com.agilebits.onepassword' });
    fireEvent.change(chipEditor, { target: { value: 'com.agilebits.onepassword7' } });
    const addPatternBtn = screen.getByRole('button', { name: 'Add Text Regex' });
    fireEvent.click(addPatternBtn);
    const patternInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Text Regex' });
    fireEvent.blur(chipEditor, { relatedTarget: patternInput });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Edit com.agilebits.onepassword7' })).toBeTruthy());
    expect(screen.getByRole('textbox', { name: 'Text Regex' })).toBe(patternInput);
    expect(document.activeElement).toBe(patternInput);

    // Editing chip A and directly clicking sibling chip B saves A and opens B in one click without racing blur.
    fireEvent.click(screen.getByRole('button', { name: 'Edit com.agilebits.onepassword7' }));
    const chipEditorA = screen.getByRole<HTMLInputElement>('textbox', { name: 'Edit com.agilebits.onepassword7' });
    fireEvent.change(chipEditorA, { target: { value: 'com.agilebits.onepassword9' } });
    const siblingChipB = screen.getByRole('button', { name: 'Edit com.typeit4me.clipping' });
    const downB = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
    siblingChipB.dispatchEvent(downB);
    expect(downB.defaultPrevented).toBe(true);
    fireEvent.click(siblingChipB);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Edit com.agilebits.onepassword9' })).toBeTruthy());
    expect(await screen.findByRole('textbox', { name: 'Edit com.typeit4me.clipping' })).toBeTruthy();

    // Same-row '+' saves unsaved inline chip edit before opening Pasteboard Types composer.
    const chipEditorB = screen.getByRole<HTMLInputElement>('textbox', { name: 'Edit com.typeit4me.clipping' });
    fireEvent.change(chipEditorB, { target: { value: 'com.typeit4me.clipping2' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add Pasteboard Type' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Edit com.typeit4me.clipping2' })).toBeTruthy());
    expect(await screen.findByRole('textbox', { name: 'Pasteboard Types' })).toBeTruthy();
    bridge.invoke.mockImplementation(clipPrevInvoke);
  });

  it('configures max text and image capture sizes with bounds, keyboard stepping, auto-save, flush, and error handling', async () => {
    const savedLimits = { maxTextSizeMb: 4, maxImageSizeMb: 32 };
    let failNextSave = false;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          ignoreSecrets: false,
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
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const textInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    const imageInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });
    expect(textInput.value).toBe('4');
    expect(imageInput.value).toBe('32');

    // Out-of-range values (including 0) mark aria-invalid and revert on blur/Escape without saving.
    fireEvent.change(textInput, { target: { value: '0' } });
    expect(textInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.keyDown(textInput, { key: 'Enter' });
    expect(calls('clipboard_capture_limits_set')).toHaveLength(0);
    fireEvent.change(textInput, { target: { value: '17' } });
    expect(textInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.blur(textInput);
    expect(textInput.value).toBe('4');
    expect(calls('clipboard_capture_limits_set')).toHaveLength(0);

    fireEvent.change(imageInput, { target: { value: '0' } });
    expect(imageInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.change(imageInput, { target: { value: '65' } });
    expect(imageInput.getAttribute('aria-invalid')).toBe('true');
    fireEvent.keyDown(imageInput, { key: 'Escape' });
    expect(imageInput.value).toBe('32');
    expect(imageInput.getAttribute('aria-invalid')).toBeNull();

    // Enter saves valid text limit immediately, including lower bound 1 MB.
    fireEvent.change(textInput, { target: { value: '1' } });
    fireEvent.keyDown(textInput, { key: 'Enter' });
    await waitFor(() => expect(calls('clipboard_capture_limits_set').at(-1)?.[1]).toEqual({ maxTextSizeMb: 1 }));
    expect(textInput.value).toBe('1');

    // Arrow keys step by 1 clamped to [1, max], Shift + Arrow does not step by 10, and valid edits auto-save after 2s.
    vi.useFakeTimers();
    try {
      fireEvent.keyDown(textInput, { key: 'ArrowDown' });
      expect(textInput.value).toBe('1');
      fireEvent.keyDown(textInput, { key: 'ArrowUp', shiftKey: true });
      expect(textInput.value).toBe('1');
      fireEvent.keyDown(textInput, { key: 'ArrowUp' });
      expect(textInput.value).toBe('2');
      fireEvent.change(textInput, { target: { value: '16' } });
      fireEvent.keyDown(textInput, { key: 'ArrowUp' });
      expect(textInput.value).toBe('16');
      fireEvent.keyDown(imageInput, { key: 'ArrowDown', shiftKey: true });
      expect(imageInput.value).toBe('32');
      fireEvent.keyDown(imageInput, { key: 'ArrowDown' });
      expect(imageInput.value).toBe('31');
      fireEvent.keyDown(imageInput, { key: 'ArrowUp' });
      expect(imageInput.value).toBe('32');
      fireEvent.keyDown(imageInput, { key: 'ArrowDown' });
      expect(imageInput.value).toBe('31');
      await act(async () => { vi.advanceTimersByTime(2000); });
    } finally {
      vi.useRealTimers();
    }
    await waitFor(() => expect(savedLimits).toEqual({ maxTextSizeMb: 16, maxImageSizeMb: 31 }));

    // Switching pages flushes pending valid edits via registerSettingsFlush.
    fireEvent.change(imageInput, { target: { value: '1' } });
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    await waitFor(() => expect(savedLimits.maxImageSizeMb).toBe(1));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();

    // Switching back to Capture Rules shows the saved 1 MB value and surfaces save errors cleanly.
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const reloadedImage = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });
    expect(reloadedImage.value).toBe('1');
    failNextSave = true;
    fireEvent.change(reloadedImage, { target: { value: '12' } });
    fireEvent.blur(reloadedImage);
    // Failed save shows error toast and rolls the input back to the persisted value.
    expect((await screen.findByRole('alert')).textContent).toContain('Couldn’t save the change');
    expect(reloadedImage.value).toBe('1');
  });

  it('localizes capture size labels and inline subtitles in zh-CN and disables inputs when clipboard capture is unavailable', async () => {
    bridge.snapshot.locale = 'zh-CN';
    bridge.snapshot.capabilities.clipboardWrite = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: '记录规则' }));
    expect(screen.getByText('文本最大记录大小')).toBeTruthy();
    expect(screen.getByText('图片最大记录大小')).toBeTruthy();
    expect(screen.queryByRole('textbox', { name: '文本最大记录大小' })).toBeNull();
    expect(screen.queryByRole('textbox', { name: '图片最大记录大小' })).toBeNull();
    expect(screen.queryByRole('button', { name: / 说明$/ })).toBeNull();
    expect(screen.getByText('1–16 MB；超限文本跳过，超限富文本降级为纯文本')).toBeTruthy();
    expect(screen.getByText('1–64 MB；超限图片跳过，不影响文件路径')).toBeTruthy();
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
        limit: 250,
        maxAgeDays: 14,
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
    expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' }).value).toBe('250');
  });

  it('preserves backup busy state across tab switches and blocks closing while a heavy storage task runs (S5)', async () => {
    let resolveExport!: (value: unknown) => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'backup_export') {
        return new Promise((resolve) => { resolveExport = resolve; });
      }
      return baseInvoke(name, args);
    });

    await openStorageSettings();
    fireEvent.click(await screen.findByRole('button', { name: 'Export…' }));
    const dialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.click(within(dialog).getByRole('button', { name: /Export/ }));
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));

    // Switch away to General while backup export is still running.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();

    // Closing Settings while on General tab is still blocked until the heavy task finishes.
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: false }));

    // Returning to Storage still displays Exporting… and prevents re-entry.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const exportingBtn = await screen.findByRole('button', { name: 'Exporting…' });
    expect(exportingBtn.getAttribute('aria-disabled')).toBe('true');
    fireEvent.click(exportingBtn);
    expect(calls('backup_export')).toHaveLength(1);

    // Once export resolves, status is shown and closing is permitted again.
    await act(async () => {
      resolveExport({ exportedAt: '2026-12-01T00:00:00Z', clipboardCount: 12, imageCount: 3, fileSize: 4096 });
    });
    expect(await screen.findByRole('status')).toBeTruthy();
    await emit('settings_before_close', undefined);
    await waitFor(() => expect(calls('settings_close_complete').at(-1)?.[1]).toEqual({ allowClose: true }));
  });

  it('trims retention drafts and supports plain Arrow stepping (without Shift+Arrow step-10) on retention and preview delay inputs (S12)', async () => {
    await openStorageSettings();
    const age = screen.getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    const storageLimit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Storage Limit' });

    // Whitespace-padded retention values are accepted instead of marked invalid.
    fireEvent.change(age, { target: { value: ' 30 ' } });
    expect(age.getAttribute('aria-invalid')).toBeNull();
    fireEvent.submit(age.closest('form')!);
    await waitFor(() => expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({
      policy: { limit: 500, maxAgeDays: 30 },
    }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Change History Retention?' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));

    // Plain ArrowUp / ArrowDown step by 1 within bounds; Shift+Arrow does not step by 10.
    fireEvent.keyDown(limit, { key: 'ArrowUp', shiftKey: true });
    expect(limit.value).toBe('500');
    fireEvent.keyDown(limit, { key: 'ArrowUp' });
    expect(limit.value).toBe('501');
    fireEvent.keyDown(limit, { key: 'ArrowDown' });
    expect(limit.value).toBe('500');
    fireEvent.keyDown(limit, { key: 'Escape' });

    fireEvent.keyDown(storageLimit, { key: 'ArrowUp', shiftKey: true });
    expect(storageLimit.value).toBe('0');
    fireEvent.keyDown(storageLimit, { key: 'ArrowUp' });
    expect(storageLimit.value).toBe('1');
    fireEvent.keyDown(storageLimit, { key: 'Escape' });

    // Hover preview delay on Clipboard page also supports plain Arrow stepping without Shift+Arrow step-10.
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const autoPreview = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto-Preview on Hover' });
    if (!autoPreview.checked) fireEvent.click(autoPreview);
    const delay = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
    await waitFor(() => expect(delay.disabled).toBe(false));
    fireEvent.keyDown(delay, { key: 'ArrowUp', shiftKey: true });
    expect(delay.value).toBe('1000');
    fireEvent.keyDown(delay, { key: 'ArrowUp' });
    expect(delay.value).toBe('1001');
    fireEvent.keyDown(delay, { key: 'ArrowDown' });
    expect(delay.value).toBe('1000');
    fireEvent.keyDown(delay, { key: 'Escape' });
  });

  it('preserves newer drafts during async saves (S7) and resolves proxy draft on scope toggle (S9)', async () => {
    bridge.snapshot.translationPreferences.proxyEnabled = true;
    bridge.snapshot.translationPreferences.proxyUrl = 'http://127.0.0.1:7890';
    bridge.snapshot.translationPreferences.proxyScopes = { microsoft: true, google: false, linkPreview: false };
    let resolveHeightSave!: () => void;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_image_height_set') {
        return new Promise<void>((resolve) => { resolveHeightSave = resolve; });
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const heightInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Thumbnail Height' });
    act(() => heightInput.focus());

    // S7: Typing a new draft while an earlier save is in flight is NOT overwritten when the first save resolves.
    fireEvent.change(heightInput, { target: { value: '100' } });
    fireEvent.keyDown(heightInput, { key: 'Enter' });
    await waitFor(() => expect(calls('records_image_height_set')).toHaveLength(1));
    fireEvent.change(heightInput, { target: { value: '12' } }); // in-progress edit while 100 is saving
    await act(async () => { resolveHeightSave(); });
    expect(heightInput.value).toBe('12');
    fireEvent.keyDown(heightInput, { key: 'Escape' });

    // S9: Editing proxy port resets enabled scopes and toggling re-probes and saves atomically (no late save on page switch).
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const proxyPort = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    const proxyScopeToggle = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Microsoft Translate' });
    expect(proxyScopeToggle.checked).toBe(true);
    fireEvent.change(proxyPort, { target: { value: '8888' } });
    expect(proxyScopeToggle.checked).toBe(false);
    fireEvent.mouseDown(proxyScopeToggle);
    fireEvent.click(proxyScopeToggle);
    await waitFor(() => expect(calls('translation_preferences_set').at(-1)?.[1]).toEqual({
      proxyUrl: 'http://127.0.0.1:8888',
      proxyScopes: { microsoft: true, google: false, linkPreview: false },
    }));
    const savesBeforeSwitch = calls('translation_preferences_set').length;
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    await screen.findByRole('heading', { level: 1, name: 'Storage' });
    expect(calls('translation_preferences_set')).toHaveLength(savesBeforeSwitch);

    // S7/S9: Proxy async save completion preserves a newer in-progress draft edited while saving.
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    const savesBeforeAsyncEdit = calls('translation_preferences_set').length;
    let resolveProxySave!: () => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'translation_preferences_set') {
        return new Promise<void>((resolve) => {
          resolveProxySave = () => {
            void baseInvoke(name, args);
            resolve();
          };
        });
      }
      return baseInvoke(name, args);
    });
    const proxyPort2 = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Proxy Port' });
    fireEvent.change(proxyPort2, { target: { value: '7777' } });
    fireEvent.submit(proxyPort2.closest('form')!);
    await waitFor(() => expect(calls('translation_preferences_set')).toHaveLength(savesBeforeAsyncEdit + 1));
    fireEvent.change(proxyPort2, { target: { value: '9999' } });
    await act(async () => { resolveProxySave(); });
    expect(proxyPort2.value).toBe('9999');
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

  it('merges Cache into Usage & Cleanup and updates live on records_storage_changed', async () => {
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

    // Reload storage page by toggling tabs so the new mock response hydrates.
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));

    const usageRegion = await screen.findByRole('region', { name: 'Usage & Cleanup' });
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-row[data-storage-kind="cache"] .storage-usage-size')?.textContent).toBe('12 KB'));
    // History total reflects pure history records (4 KB / 15 items), excluding Cache (12 KB).
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB');
    expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('15 items');
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(3);
    expect(usageRegion.querySelector('.storage-usage-segment[data-kind="cache"]')).toBeNull();
    const cacheRow = usageRegion.querySelector('.storage-usage-row[data-storage-kind="cache"]')!;
    expect(cacheRow).toBeTruthy();
    expect(cacheRow.querySelector('.storage-usage-count')).toBeNull();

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

    // By Status shows true Bookmarks count even when all bookmarked items are also pinned, keeping row subtitle clean and showing pinned overlap in the cleanup dialog.
    await emit('records_storage_changed', {
      bytes: 4_000,
      cacheBytes: 0,
      breakdown: {
        text: { bytes: 4_000, count: 15 },
        image: { bytes: 0, count: 0 },
        files: { bytes: 0, count: 0 },
        status: {
          ordinary: { bytes: 3_000, count: 12 },
          bookmarked: { bytes: 1_000, count: 3 },
          pinned: { bytes: 1_000, count: 3 },
          pinnedBookmarked: { bytes: 1_000, count: 3 },
        },
      },
    });
    fireEvent.click(within(usageRegion).getByRole('button', { name: 'Storage breakdown view: Overview' }));
    fireEvent.click(screen.getByRole('option', { name: 'By Status' }));
    const bmRow = usageRegion.querySelector('.storage-usage-row[data-storage-kind="bookmarked"]')!;
    expect(bmRow.querySelector('.storage-usage-count')?.textContent).toBe('3 items');
    expect(bmRow.querySelector('.storage-usage-size')?.textContent).toBe('1 KB');
    expect(bmRow.textContent).toContain('Kept during auto-retention');
    expect(bmRow.textContent).not.toContain('includes 3 pinned');
    expect((bmRow.querySelector('.storage-usage-delete') as HTMLButtonElement).disabled).toBe(false);
    // Deduplicated bar keeps 100% total (ordinary 3 KB + pinned 1 KB; bookmarked-only segment is 0 B).
    expect(usageRegion.querySelectorAll('.storage-usage-segment')).toHaveLength(2);
    expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('15 items');
    expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB');

    // Opening Bookmarks cleanup shows true group counts/sizes directly (including pinned items) with no verbose paragraph and aligned count/size columns.
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_cleanup_preview') {
        return {
          token: 'c'.repeat(64),
          count: 3,
          bytes: 1_000,
          protectedCount: 0,
          protectedBytes: 0,
          bookmarks: [
            { id: 'bm-work', name: 'Work', color: 'blue', count: 3, bytes: 1_000 },
          ],
        };
      }
      return invoke(name, args);
    });
    fireEvent.click(bmRow.querySelector('.storage-usage-delete')!);
    const bmDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Tagged Items?' });
    expect(bmDialog.querySelector('p')?.textContent).toContain('including pinned ones');
    const groupCheckbox = within(bmDialog).getByRole<HTMLInputElement>('checkbox', { name: /Work/ });
    expect(groupCheckbox.disabled).toBe(false);
    expect(bmDialog.querySelector('.storage-cleanup-bookmark-count')?.textContent).toBe('3 items');
    expect(bmDialog.querySelector('.storage-cleanup-bookmark-size')?.textContent).toBe('1 KB');
    expect(within(bmDialog).getByRole('checkbox', { name: 'Also delete selected tags' })).toBeTruthy();
  });

  it('cleans ordinary items from Total trash in Overview/By Type and all items (+ optional bookmark groups) in By Status, while refreshing silently on view switch, focus, and 5-minute interval', async () => {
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
          const target = (args as { target?: string })?.target;
          if (target === 'all') {
            return {
              token: 'd'.repeat(64),
              count: currentCount,
              bytes: currentBytes,
              protectedCount: 0,
              protectedBytes: 0,
              bookmarks: [{ id: 'bm-work', name: 'Work', color: 'blue', count: 0, bytes: 0 }],
            };
          }
          return {
            token: 'e'.repeat(64),
            count: 10,
            bytes: 3_000,
            protectedCount: 5,
            protectedBytes: 1_000,
          };
        }
        if (name === 'records_storage_cleanup_apply') {
          return { removed: 10, reclaimedBytes: 3_000, mediaCleanupFailed: false, deletedGroups: 1 };
        }
        return baseInvoke(name, args);
      });

      const usageRegion = screen.getByRole('region', { name: 'Usage & Cleanup' });

      // 1. Overview Total trash requests target='ordinary' (protects pinned/bookmarked, no checkboxes).
      fireEvent.click(within(usageRegion).getByRole('button', { name: 'Clean Up All Ordinary Items' }));
      const overviewDialog = await screen.findByRole('alertdialog', { name: 'Clean Up All Ordinary Items?' });
      expect(overviewDialog.querySelector('p')?.textContent).toContain('Pinned and tagged items are kept');
      expect(within(overviewDialog).queryByRole('checkbox')).toBeNull();
      expect(calls('records_storage_cleanup_preview')[0][1]).toEqual({ target: 'ordinary' });
      fireEvent.click(within(overviewDialog).getByRole('button', { name: 'Cancel' }));

      // 2. Switching view immediately updates rows and triggers a silent background refresh.
      const callsBeforeSwitch = calls('records_storage_info').length;
      currentCount = 22;
      currentBytes = 7_000;
      fireEvent.click(within(usageRegion).getByRole('button', { name: 'Storage breakdown view: Overview' }));
      fireEvent.click(screen.getByRole('option', { name: 'By Status' }));
      await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(callsBeforeSwitch));
      await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('22 items'));

      // 3. Even in By Status view, Total trash requests target='ordinary' safely without deleting pinned/bookmarked records.
      fireEvent.click(within(usageRegion).getByRole('button', { name: 'Clean Up All Ordinary Items' }));
      const statusDialog = await screen.findByRole('alertdialog', { name: 'Clean Up All Ordinary Items?' });
      expect(statusDialog.querySelector('p')?.textContent).toContain('Pinned and tagged items are kept');
      expect(within(statusDialog).queryByRole('checkbox')).toBeNull();
      expect(calls('records_storage_cleanup_preview').at(-1)?.[1]).toEqual({ target: 'ordinary' });
      fireEvent.click(within(statusDialog).getByRole('button', { name: 'Clean Up' }));
      await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
      expect(calls('records_storage_cleanup_apply')[0][1]).toEqual({
        target: 'ordinary',
        token: 'e'.repeat(64),
      });

      // 4. Window focus after cooldown triggers silent refresh.
      const callsBeforeFocus = calls('records_storage_info').length;
      currentCount = 25;
      currentBytes = 8_000;
      await vi.advanceTimersByTimeAsync(1_500);
      fireEvent(window, new Event('focus'));
      await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(callsBeforeFocus));
      await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('25 items'));

      // 5. 5-minute fallback interval triggers silent refresh while mounted on Storage page.
      const callsBeforeInterval = calls('records_storage_info').length;
      currentCount = 30;
      currentBytes = 9_000;
      await vi.advanceTimersByTimeAsync(5 * 60 * 1000);
      await waitFor(() => expect(calls('records_storage_info').length).toBeGreaterThan(callsBeforeInterval));
      await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total-count')?.textContent).toBe('30 items'));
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
    // Non-destructive cache dialog retains Enter shortcut affordance.
    expect(clearCacheConfirm.textContent).toBe('Clear Cache↵');
    expect(clearCacheConfirm.getAttribute('aria-keyshortcuts')).toBe('Enter');
    fireEvent.click(clearCacheConfirm);

    await waitFor(() => expect(calls('records_cleanup_apply')).toHaveLength(1));
    expect(calls('records_cleanup_apply')[0][1]).toEqual({
      policy: null,
      clearCache: true,
      token: '',
    });
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent === 'Cleared cache, freed ~12.4 MB')).toBe(true));
    expect(within(screen.getByRole('region', { name: 'Usage & Cleanup' })).queryByRole('status')).toBeNull();
  });

  it('shows top-edge ActivityBeam on SettingsDialog during backup/cleanup without duplicating the main window beam and resumes on tab switch', async () => {
    await openSettings();
    let resolveStorageInfo!: (value: unknown) => void;
    let resolveExport!: (value: unknown) => void;
    let resolveCleanupApply!: (value: unknown) => void;
    let deferStorageInfo = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'records_storage_info' && deferStorageInfo) {
        deferStorageInfo = false;
        return new Promise((resolve) => { resolveStorageInfo = resolve; });
      }
      if (name === 'backup_export') {
        return new Promise((resolve) => { resolveExport = resolve; });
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

    // 2. Row cleanup dialog owns the top-edge ActivityBeam during apply and suppresses the background window beam.
    fireEvent.click(screen.getByRole('button', { name: 'Clean Up Text' }));
    const cleanupDialog = await screen.findByRole('alertdialog', { name: 'Clean Up Text?' });
    fireEvent.click(within(cleanupDialog).getByRole('button', { name: /Clean Up/ }));
    await waitFor(() => expect(calls('records_storage_cleanup_apply')).toHaveLength(1));
    expect(within(cleanupDialog).getByRole('progressbar')).toBeTruthy();
    expect(mainBeam()?.getAttribute('role') ?? null).toBeNull();
    await act(async () => {
      resolveCleanupApply({ removed: 3, reclaimedBytes: 1024, cacheCleared: false, mediaCleanupFailed: false });
    });
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());

    // 3. Backup export dialog (on Storage) owns the beam while open, and switching tabs hands the beam cleanly back to the main window.
    fireEvent.click(await screen.findByRole('button', { name: 'Export…' }));
    const exportDialog = await screen.findByRole('dialog', { name: 'Export Backup' });
    fireEvent.click(within(exportDialog).getByRole('button', { name: /Export/ }));
    await waitFor(() => expect(calls('backup_export')).toHaveLength(1));
    expect(within(exportDialog).getByRole('progressbar')).toBeTruthy();
    expect(mainBeam()?.getAttribute('role') ?? null).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'General' })).toBeTruthy();
    await waitFor(() => expect(mainBeam()?.getAttribute('role')).toBe('progressbar'));

    await act(async () => {
      resolveExport({ exportedAt: '2026-12-04T00:00:00Z', clipboardCount: 1, imageCount: 0, fileSize: 512 });
    });
    await waitFor(() => expect(mainBeam()?.getAttribute('role') ?? null).toBeNull());
  });

  it('marks invalid capture size limits and storage retention fields with red border only and silently restores saved values on blur (UX-06)', async () => {
    await openSettings();
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const textInput = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    const imageInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max Image Capture Size' });

    // CaptureSizeLimitRow: out-of-range text size marks aria-invalid only (no alert/status), blur silently restores saved value.
    fireEvent.change(textInput, { target: { value: '17' } });
    expect(textInput.getAttribute('aria-invalid')).toBe('true');
    expect(textInput.getAttribute('aria-describedby')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.blur(textInput);
    expect(textInput.value).toBe('16');
    expect(textInput.getAttribute('aria-invalid')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();

    // Non-numeric image size marks aria-invalid and clears on next valid edit with no inline note.
    fireEvent.change(imageInput, { target: { value: 'abc' } });
    expect(imageInput.getAttribute('aria-invalid')).toBe('true');
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.change(imageInput, { target: { value: '32' } });
    expect(imageInput.getAttribute('aria-invalid')).toBeNull();

    // Storage retention fields (on Storage): invalid range marks red border only, blur silently restores saved value.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const age = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Retention Period' });
    const limit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' });
    const storageLimit = screen.getByRole<HTMLInputElement>('textbox', { name: 'Storage Limit' });

    fireEvent.change(age, { target: { value: '3651' } });
    expect(age.getAttribute('aria-invalid')).toBe('true');
    expect(age.getAttribute('aria-describedby')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();

    fireEvent.blur(age, { relatedTarget: limit });
    fireEvent.focus(limit);
    expect(age.value).toBe('0');
    expect(age.getAttribute('aria-invalid')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();

    fireEvent.change(limit, { target: { value: '1000001' } });
    expect(limit.getAttribute('aria-invalid')).toBe('true');
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.keyDown(limit, { key: 'Escape' });
    expect(limit.getAttribute('aria-invalid')).toBeNull();

    fireEvent.change(storageLimit, { target: { value: '100001' } });
    expect(storageLimit.getAttribute('aria-invalid')).toBe('true');
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.keyDown(storageLimit, { key: 'Escape' });
    expect(storageLimit.getAttribute('aria-invalid')).toBeNull();

    await emit('locale_changed', 'zh-CN');
    const zhStorageLimit = screen.getByRole<HTMLInputElement>('textbox', { name: '存储空间上限' });
    fireEvent.change(zhStorageLimit, { target: { value: '100001' } });
    expect(zhStorageLimit.getAttribute('aria-invalid')).toBe('true');
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.blur(zhStorageLimit);
    expect(zhStorageLimit.value).toBe('0');
    expect(zhStorageLimit.getAttribute('aria-invalid')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('surfaces inline role="alert" and Retry buttons when records_storage_info or storage_location_info fails (UX-19)', async () => {
    let failStorageInfo = true;
    let failLocationInfo = true;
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
      if (name === 'storage_location_info') {
        if (failLocationInfo) throw 'storage_unavailable';
        return {
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        };
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));

    const usageRegion = screen.getByRole('region', { name: 'Usage & Cleanup' });
    const usageAlert = await within(usageRegion).findByRole('alert');
    expect(usageAlert.textContent).toContain('The operation did not complete. Please try again.');

    // Retrying usage stats recovers stats and clears the alert.
    failStorageInfo = false;
    fireEvent.click(within(usageAlert).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(usageRegion.querySelector('.storage-usage-total')?.textContent).toBe('4 KB'));
    expect(within(usageRegion).queryByRole('alert')).toBeNull();

    // Backup & Data Folder on Storage independently shows inline error and Retry when storage_location_info fails.
    const dataFolderRegion = await screen.findByRole('region', { name: 'Backup & Data Folder' });
    const locationAlert = await within(dataFolderRegion).findByRole('alert');
    expect(locationAlert.textContent).toContain('The operation did not complete. Please try again.');

    // Retrying storage location recovers paths and clears the Backup & Data Folder alert.
    failLocationInfo = false;
    fireEvent.click(within(locationAlert).getByRole('button', { name: 'Retry' }));
    await within(dataFolderRegion).findByText('/Users/synthetic/Library/Application Support/dev.local.nami');
    expect(within(dataFolderRegion).queryByRole('alert')).toBeNull();
  });

  it('configures promoteOnPaste, deleteConfirmPolicy, quick-paste slots under Paste & Actions and hide retention under Window & Search', async () => {
    await openSettings();
    const pasteActions = screen.getByRole('region', { name: 'Paste & Actions' });
    const windowSearch = screen.getByRole('region', { name: 'Window & Search' });

    // #3 Move Pasted Item to Top (defaults on).
    const promoteToggle = within(pasteActions).getByRole<HTMLInputElement>('checkbox', { name: 'Move Pasted Item to Top' });
    expect(promoteToggle.checked).toBe(true);
    fireEvent.click(promoteToggle);
    await waitFor(() => expect(promoteToggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ promoteOnPaste: false });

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

    // #8 Independent hide retention checkboxes (both default on).
    const keepSearchToggle = within(windowSearch).getByRole<HTMLInputElement>('checkbox', { name: 'Keep Search Query on Hide' });
    const keepFilterToggle = within(windowSearch).getByRole<HTMLInputElement>('checkbox', { name: 'Keep Type & Tag Filter on Hide' });
    expect(keepSearchToggle.checked).toBe(true);
    expect(keepFilterToggle.checked).toBe(true);
    fireEvent.click(keepSearchToggle);
    await waitFor(() => expect(keepSearchToggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ keepSearchOnHide: false });
    expect(keepFilterToggle.checked).toBe(true);
    fireEvent.click(keepFilterToggle);
    await waitFor(() => expect(keepFilterToggle.checked).toBe(false));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ keepFilterOnHide: false });

    // Quick-Paste Numeric Slots configuration has been removed in favor of fixed first 10 items.
    expect(within(pasteActions).queryByRole('checkbox', { name: /Quick-Paste/i })).toBeNull();
    expect(within(pasteActions).queryByRole('textbox', { name: /Quick-Paste/i })).toBeNull();

    // Verify synchronized zh-CN copy.
    await emit('locale_changed', 'zh-CN');
    expect(within(pasteActions).getByRole('checkbox', { name: '粘贴后移至列表顶部' })).toBeTruthy();
    expect(within(pasteActions).getByRole('button', { name: '删除前确认: 从不确认' })).toBeTruthy();
    expect(within(windowSearch).getByRole('checkbox', { name: '隐藏窗口时保留搜索内容' })).toBeTruthy();
    expect(within(windowSearch).getByRole('checkbox', { name: '隐藏窗口时保留类型与标签筛选' })).toBeTruthy();
  });

  it('configures showInvisibleCharacters under Display & Preview with zh-CN copy', async () => {
    await openSettings();
    const displayPreview = screen.getByRole('region', { name: 'Display & Preview' });

    const invisibleToggle = within(displayPreview).getByRole<HTMLInputElement>('checkbox', { name: 'Show Whitespace' });
    expect(invisibleToggle.checked).toBe(false);

    fireEvent.click(invisibleToggle);
    await waitFor(() => expect(invisibleToggle.checked).toBe(true));
    expect(calls('clipboard_behavior_set').at(-1)?.[1]).toEqual({ showInvisibleCharacters: true });

    await emit('locale_changed', 'zh-CN');
    expect(within(displayPreview).getByRole<HTMLInputElement>('checkbox', { name: '显示空白字符' }).checked).toBe(true);
    await emit('locale_changed', 'en');
  });

  it('scopes direct Restore Defaults without confirmation dialog to Paste & Actions, Display & Preview, and Window & Search while omitting Capture', async () => {
    bridge.snapshot.clipboardCaptureEnabled = true;
    bridge.snapshot.clipboardRecordingTypes = { text: false, image: false, files: true };
    bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
    bridge.snapshot.clipboardControls.imageHeight = 140;
    bridge.snapshot.clipboardControls.search = { mode: 'fuzzy', body: true, note: true, imageText: true };
    bridge.snapshot.clipboardControls.leftClickAction = 'doubleClickCopy';
    bridge.snapshot.clipboardControls.middleClickAction = 'toggleDetail';
    bridge.snapshot.clipboardControls.hoverPreviewEnabled = false;
    bridge.snapshot.clipboardControls.hoverPreviewDelayMs = 350;
    bridge.snapshot.clipboardControls.linkPreviewEnabled = false;
    bridge.snapshot.clipboardControls.promoteOnPaste = false;
    bridge.snapshot.clipboardControls.deleteConfirmPolicy = 'always';
    bridge.snapshot.clipboardControls.keepSearchOnHide = false;
    bridge.snapshot.clipboardControls.keepFilterOnHide = false;
    bridge.snapshot.clipboardControls.showInvisibleCharacters = true;

    let optionsState: {
      excludedApps: { bundleId: string; name: string }[];
      ignoredPasteboardTypes: string[];
      ignoredRegexps: string[];
      ignoreSecrets: boolean;
      pasteAsPlainText: boolean;
      leftClickAction: 'clickPaste' | 'doubleClickPaste' | 'clickCopy' | 'doubleClickCopy' | 'none';
      middleClickAction: 'paste' | 'copy' | 'toggleDetail' | 'none';
      hoverPreviewEnabled: boolean;
      hoverPreviewDelayMs: number;
      linkPreviewEnabled: boolean;
      promoteOnPaste: boolean;
      deleteConfirmPolicy: 'marked' | 'always' | 'never';
      keepSearchOnHide: boolean;
      keepFilterOnHide: boolean;
      showInvisibleCharacters: boolean;
      maxTextSizeMb: number;
      maxImageSizeMb: number;
    } = {
      excludedApps: [{ bundleId: 'com.apple.Passwords', name: 'Passwords' }],
      ignoredPasteboardTypes: ['com.custom.rule'],
      ignoredRegexps: ['^secret-'],
      ignoreSecrets: true,
      pasteAsPlainText: true,
      leftClickAction: 'doubleClickCopy',
      middleClickAction: 'toggleDetail',
      hoverPreviewEnabled: false,
      hoverPreviewDelayMs: 350,
      linkPreviewEnabled: false,
      promoteOnPaste: false,
      deleteConfirmPolicy: 'always',
      keepSearchOnHide: false,
      keepFilterOnHide: false,
      showInvisibleCharacters: true,
      maxTextSizeMb: 12,
      maxImageSizeMb: 48,
    };

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') return structuredClone(optionsState);
      if (name === 'settings_section_reset') {
        const { section } = args as { section: string };
        if (section === 'clipboardPasteActions') {
          optionsState = {
            ...optionsState,
            pasteAsPlainText: false,
            leftClickAction: 'clickPaste',
            middleClickAction: 'none',
            promoteOnPaste: true,
            deleteConfirmPolicy: 'marked',
          };
        } else if (section === 'clipboardDisplayPreview') {
          optionsState = {
            ...optionsState,
            hoverPreviewEnabled: true,
            hoverPreviewDelayMs: 1000,
            showInvisibleCharacters: false,
          };
        } else if (section === 'clipboardWindowSearch') {
          optionsState = {
            ...optionsState,
            keepSearchOnHide: true,
            keepFilterOnHide: true,
          };
        }
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));

    const pasteActionsSection = screen.getByRole('region', { name: 'Paste & Actions' });
    const displayPreviewSection = screen.getByRole('region', { name: 'Display & Preview' });
    const windowSearchSection = screen.getByRole('region', { name: 'Window & Search' });

    const windowPositionPicker = within(windowSearchSection).getByRole('button', { name: /^Window Position:/i });
    const imageHeightInput = within(displayPreviewSection).getByRole<HTMLInputElement>('textbox', { name: 'Thumbnail Height' });
    const initialDelayInput = await within(displayPreviewSection).findByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
    expect(initialDelayInput.disabled).toBe(false);
    expect(initialDelayInput.closest<HTMLElement>('.settings-field')?.dataset.dimmed).toBe('true');
    expect(windowPositionPicker.textContent).toContain('Follow Mouse');
    expect(imageHeightInput.value).toBe('140');

    const pasteResetBtn = within(pasteActionsSection).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    const displayResetBtn = within(displayPreviewSection).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    const windowSearchResetBtn = within(windowSearchSection).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(pasteResetBtn.disabled).toBe(false);
    expect(displayResetBtn.disabled).toBe(false);
    expect(windowSearchResetBtn.disabled).toBe(false);
    expect(pasteResetBtn.getAttribute('aria-haspopup')).toBeNull();
    expect(displayResetBtn.getAttribute('aria-haspopup')).toBeNull();
    expect(windowSearchResetBtn.getAttribute('aria-haspopup')).toBeNull();

    // Clicking Restore Defaults on Display & Preview resets immediately with no confirmation dialog and cancels pending drafts.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      fireEvent.change(imageHeightInput, { target: { value: '180' } });
      fireEvent.click(displayResetBtn);
      expect(screen.queryByRole('alertdialog')).toBeNull();
      await waitFor(() => expect(calls('settings_section_reset')).toHaveLength(1));
      expect(calls('settings_section_reset')[0][1]).toEqual({ section: 'clipboardDisplayPreview' });
      await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
      expect(calls('records_image_height_set')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }

    await waitFor(() => expect(imageHeightInput.value).toBe('50'));
    const restoredDelayInput = within(displayPreviewSection).getByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
    expect(restoredDelayInput.value).toBe('1000');
    expect(restoredDelayInput.disabled).toBe(false);
    expect(within(displayPreviewSection).getByRole<HTMLInputElement>('checkbox', { name: 'Auto-Preview on Hover' }).checked).toBe(true);
    expect(within(displayPreviewSection).getByRole<HTMLInputElement>('checkbox', { name: 'Show Whitespace' }).checked).toBe(false);
    expect(optionsState.linkPreviewEnabled).toBe(false);

    // Display & Preview reset button is now disabled; editing imageHeight re-enables it while Window Position belongs to Window & Search.
    await waitFor(() => expect(displayResetBtn.disabled).toBe(true));
    fireEvent.change(imageHeightInput, { target: { value: '96' } });
    expect(displayResetBtn.disabled).toBe(false);
    fireEvent.change(imageHeightInput, { target: { value: '50' } });
    expect(displayResetBtn.disabled).toBe(true);

    // Paste & Actions and Window & Search remained untouched by Display & Preview reset.
    expect(pasteResetBtn.disabled).toBe(false);
    expect(windowSearchResetBtn.disabled).toBe(false);
    expect(within(pasteActionsSection).getByRole<HTMLInputElement>('checkbox', { name: 'Move Pasted Item to Top' }).checked).toBe(false);
    expect(within(windowSearchSection).getByRole<HTMLInputElement>('checkbox', { name: 'Keep Search Query on Hide' }).checked).toBe(false);
    expect(within(windowSearchSection).getByRole<HTMLInputElement>('checkbox', { name: 'Keep Type & Tag Filter on Hide' }).checked).toBe(false);

    // Clicking Restore Defaults on Paste & Actions resets immediately with no confirmation dialog.
    fireEvent.click(pasteResetBtn);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(calls('settings_section_reset')).toHaveLength(2));
    expect(calls('settings_section_reset')[1][1]).toEqual({ section: 'clipboardPasteActions' });
    await waitFor(() => expect(pasteResetBtn.disabled).toBe(true));

    expect(within(pasteActionsSection).getByRole('button', { name: 'Paste Format: Keep Original Formatting' })).toBeTruthy();
    expect(within(pasteActionsSection).getByRole('button', { name: 'Left Click: Click to Paste' })).toBeTruthy();
    expect(within(pasteActionsSection).getByRole('button', { name: 'Middle Click: None' })).toBeTruthy();
    expect(within(pasteActionsSection).getByRole('button', { name: 'Delete Confirmation: Pinned & Tagged Only' })).toBeTruthy();
    expect(within(pasteActionsSection).getByRole<HTMLInputElement>('checkbox', { name: 'Move Pasted Item to Top' }).checked).toBe(true);

    // Changing Window Position in Window & Search enables its Restore Defaults button; clicking Restore Defaults resets focus, window position, search rule, and hide retention.
    fireEvent.click(windowPositionPicker);
    fireEvent.click(screen.getByRole('option', { name: 'Screen Center' }));
    await waitFor(() => expect(within(windowSearchSection).getByRole('button', { name: /^Window Position:/i }).textContent).toContain('Screen Center'));
    fireEvent.click(windowSearchResetBtn);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(calls('settings_section_reset')).toHaveLength(3));
    expect(calls('settings_section_reset')[2][1]).toEqual({ section: 'clipboardWindowSearch' });
    await waitFor(() => expect(windowSearchResetBtn.disabled).toBe(true));
    expect(within(windowSearchSection).getByRole('button', { name: 'Focus When Opening Window: Search Field' })).toBeTruthy();
    expect(within(windowSearchSection).getByRole('button', { name: 'Window Position: Follow Mouse' })).toBeTruthy();
    expect(within(windowSearchSection).getByRole('button', { name: 'Search Rule: Mixed Match' })).toBeTruthy();
    expect(within(windowSearchSection).getByRole<HTMLInputElement>('checkbox', { name: 'Keep Search Query on Hide' }).checked).toBe(true);
    expect(within(windowSearchSection).getByRole<HTMLInputElement>('checkbox', { name: 'Keep Type & Tag Filter on Hide' }).checked).toBe(true);

    // Switching to Capture Rules: Capture omits Restore Defaults, and capture/ignore lists remained completely untouched.
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const captureSection = await screen.findByRole('region', { name: 'Capture' });
    expect(within(captureSection).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    const maxTextInput = await within(captureSection).findByRole<HTMLInputElement>('textbox', { name: 'Max Text Capture Size' });
    expect(maxTextInput.value).toBe('12');
    expect(optionsState.excludedApps).toHaveLength(1);
    expect(optionsState.ignoredPasteboardTypes).toEqual(['com.custom.rule']);
    expect(optionsState.ignoredRegexps).toEqual(['^secret-']);
  });

  it('resets storageRetention including clearOnQuit without confirmation when preview=0 and confirms when count>0', async () => {
    let policy: { limit: number; maxAgeDays?: number; maxStorageMb?: number } = {
      limit: 500,
    };
    let previewCount = 0;

    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name === 'records_storage_info') {
        return {
          bytes: 4000,
          ...policy,
          breakdown: defaultBreakdown,
        };
      }
      if (name === 'records_cleanup_preview') {
        return { count: previewCount, token: 'e'.repeat(64) };
      }
      if (name === 'settings_section_reset') {
        const { section } = args as { section: string; cleanupToken?: string };
        if (section === 'storageRetention') {
          policy = { limit: 500 };
        }
        return baseInvoke(name, args);
      }
      return baseInvoke(name, args);
    });

    // Case 0: When policy and clearOnQuit are already at defaults, Restore Defaults stays disabled; setting clearOnQuit=true enables it.
    bridge.snapshot.clipboardControls.clearOnQuit = false;
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retentionSection = await screen.findByRole('region', { name: 'Retention Rules' });
    const limitInput = await within(retentionSection).findByDisplayValue<HTMLInputElement>('500');
    const resetBtn = within(retentionSection).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(resetBtn.disabled).toBe(true);
    expect(resetBtn.getAttribute('aria-haspopup')).toBeNull();

    // Typing a dirty draft re-enables Restore Defaults; reverting to default disables it again.
    fireEvent.change(limitInput, { target: { value: '800' } });
    expect(resetBtn.disabled).toBe(false);
    fireEvent.keyDown(limitInput, { key: 'Escape', code: 'Escape' });
    expect(resetBtn.disabled).toBe(true);

    // Non-eligible Storage and Advanced sections never expose Restore Defaults.
    expect(within(screen.getByRole('region', { name: 'Usage & Cleanup' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();

    // Case 1: Policy differs from defaults and preview count === 0 -> resets immediately without dialog and resets clearOnQuit to false.
    policy = { limit: 200, maxAgeDays: 14 };
    previewCount = 0;
    bridge.snapshot.clipboardControls.clearOnQuit = true;
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention2 = await screen.findByRole('region', { name: 'Retention Rules' });
    await within(retention2).findByDisplayValue('200');
    const resetBtn2 = within(retention2).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(resetBtn2.disabled).toBe(false);
    fireEvent.click(resetBtn2);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(calls('settings_section_reset')).toHaveLength(1));
    expect(calls('records_cleanup_preview').at(-1)?.[1]).toEqual({ policy: { limit: 500 } });
    expect(calls('settings_section_reset').at(-1)?.[1]).toEqual({ section: 'storageRetention' });
    expect(policy).toEqual({ limit: 500 });
    expect(bridge.snapshot.clipboardControls.clearOnQuit).toBe(false);
    expect(within(retention2).getByRole<HTMLInputElement>('textbox', { name: 'Retention Period' }).value).toBe('0');
    expect(within(retention2).getByRole<HTMLInputElement>('textbox', { name: 'Max History Items' }).value).toBe('500');
    expect(within(retention2).getByRole<HTMLInputElement>('checkbox', { name: 'Clear History on Quit' }).checked).toBe(false);
    await waitFor(() => expect(resetBtn2.disabled).toBe(true));

    // Case 2: Policy differs from defaults and preview count > 0 -> opens safe confirmation dialog (Cancel focused) before applying reset with cleanupToken and resetting clearOnQuit.
    policy = { limit: 100, maxAgeDays: 7 };
    previewCount = 3;
    bridge.snapshot.clipboardControls.clearOnQuit = true;
    fireEvent.click(screen.getByRole('button', { name: 'General' }));
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const retention3 = await screen.findByRole('region', { name: 'Retention Rules' });
    await within(retention3).findByDisplayValue('100');
    const resetBtn3 = within(retention3).getByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    expect(resetBtn3.disabled).toBe(false);
    fireEvent.click(resetBtn3);
    const resetConfirmDialog = await screen.findByRole('alertdialog', { name: 'Restore Default Retention?' });
    expect(document.activeElement).toBe(within(resetConfirmDialog).getByRole('button', { name: /Cancel/ }));
    expect(calls('settings_section_reset')).toHaveLength(1);
    fireEvent.click(within(resetConfirmDialog).getByRole('button', { name: /Apply & Remove/ }));
    await waitFor(() => expect(calls('settings_section_reset')).toHaveLength(2));
    expect(calls('settings_section_reset').at(-1)?.[1]).toEqual({
      section: 'storageRetention',
      cleanupToken: 'e'.repeat(64),
    });
    expect(policy).toEqual({ limit: 500 });
    expect(bridge.snapshot.clipboardControls.clearOnQuit).toBe(false);
    await waitFor(() => expect(resetBtn3.disabled).toBe(true));

    expect(within(await screen.findByRole('region', { name: 'Backup & Data Folder' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Advanced' }));
    expect(within(await screen.findByRole('region', { name: 'Diagnostics' })).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
  });

  it('toggles Auto-extract image text under Capture and shows platform badge when OCR is unavailable', async () => {
    let autoImageOcr = true;
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          ignoreSecrets: false,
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
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));
    const toggle = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Auto-Extract Image Text' });
    expect(toggle.checked).toBe(true);
    fireEvent.click(toggle);
    await waitFor(() => expect(calls('clipboard_auto_image_ocr_set')).toHaveLength(1));
    expect(calls('clipboard_auto_image_ocr_set')[0]?.[1]).toEqual({ enabled: false });
    expect(toggle.checked).toBe(false);

    fireEvent.click(toggle);
    await waitFor(() => expect(calls('clipboard_auto_image_ocr_set')).toHaveLength(2));
    expect(calls('clipboard_auto_image_ocr_set')[1]?.[1]).toEqual({ enabled: true });
    expect(toggle.checked).toBe(true);
  });

  it('shows capture-specific descriptions for Text, Images, and Files under Capture', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Capture Rules' }));

    const captureGroup = await screen.findByRole('group', { name: 'Content Types' });
    expect(within(captureGroup).getByText('Plain text, links, emails, colors, and rich text')).toBeTruthy();
    expect(within(captureGroup).getByText('Screenshots and copied images; image files count as Files')).toBeTruthy();
    expect(within(captureGroup).getByText('Paths only; original files aren’t copied')).toBeTruthy();
    const checkDescribedBy = (name: string, expected: string) => {
      const box = within(captureGroup).getByRole('checkbox', { name });
      expect(document.getElementById(box.getAttribute('aria-describedby') ?? '')?.textContent).toBe(expected);
    };
    checkDescribedBy('Text', 'Plain text, links, emails, colors, and rich text');
    checkDescribedBy('Images', 'Screenshots and copied images; image files count as Files');
    checkDescribedBy('Files', 'Paths only; original files aren’t copied');

    await emit('locale_changed', 'zh-CN');
    const zhCaptureGroup = await screen.findByRole('group', { name: '记录类型' });
    expect(within(zhCaptureGroup).getByText('含纯文本、网址、邮箱、色值与富文本')).toBeTruthy();
    expect(within(zhCaptureGroup).getByText('截图与复制的图片；图片文件归入「文件」')).toBeTruthy();
    expect(within(zhCaptureGroup).getByText('仅记录路径，不复制原文件')).toBeTruthy();
    await emit('locale_changed', 'en');
  });

  it('renders clipboard load error via SettingsWarningBanner, toasts section reset and Enter out-of-range submit, and enforces backup dialog aria-disabled', async () => {
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    let failOptions = true;
    let showInvisibleCharacters = false;
    let resolveApply!: (value: unknown) => void;
    bridge.invoke.mockImplementation((name: string, args?: unknown) => {
      if (name === 'clipboard_options_get') {
        if (failOptions) return Promise.reject('load_failed');
        return Promise.resolve({
          excludedApps: [],
          ignoredPasteboardTypes: [],
          ignoredRegexps: [],
          ignoreSecrets: false,
          pasteAsPlainText: false,
          hoverPreviewEnabled: true,
          hoverPreviewDelayMs: 1000,
          linkPreviewEnabled: true,
          showInvisibleCharacters,
        });
      }
      if (name === 'clipboard_behavior_set') {
        const next = args as { showInvisibleCharacters?: boolean };
        if (next.showInvisibleCharacters !== undefined) showInvisibleCharacters = next.showInvisibleCharacters;
        return baseInvoke(name, args);
      }
      if (name === 'records_storage_info') return Promise.resolve({ bytes: 4000, limit: 500, breakdown: defaultBreakdown });
      if (name === 'storage_location_info') {
        return Promise.resolve({
          dataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          defaultDataDir: '/Users/synthetic/Library/Application Support/dev.local.nami',
          isCustomDataDir: false,
          logDir: '/Users/synthetic/Library/Logs/dev.local.nami',
        });
      }
      if (name === 'settings_section_reset') return Promise.resolve(undefined);
      if (name === 'backup_import_pick') {
        return Promise.resolve({
          token: 'tok-1',
          fileName: 'backup.namibackup',
          encrypted: false,
          summary: { exportedAt: '2026-12-10T00:00:00Z', clipboardCount: 3, imageCount: 1, fileSize: 1024 },
        });
      }
      if (name === 'backup_import_apply') {
        return new Promise((resolve) => { resolveApply = resolve; });
      }
      return baseInvoke(name, args);
    });

    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Clipboard' }));
    const banner = await screen.findByRole('alert');
    expect(banner.className).toContain('settings-warning-banner');
    expect(banner.textContent).toContain('Couldn’t load clipboard settings.');
    failOptions = false;
    fireEvent.click(within(banner).getByRole('button', { name: 'Retry' }));
    await screen.findByRole('checkbox', { name: 'Auto-Preview on Hover' });

    // Explicit Enter on out-of-range numeric input shows out-of-range toast while typing/blur keeps UX-06 intact.
    const delayInput = screen.getByRole<HTMLInputElement>('textbox', { name: 'Hover Preview Delay' });
    fireEvent.change(delayInput, { target: { value: '99999' } });
    fireEvent.keyDown(delayInput, { key: 'Enter' });
    await waitFor(() => expect(screen.getAllByRole('alert').at(-1)?.textContent).toBe('Enter a whole number between 0 and 5000.'));
    fireEvent.keyDown(delayInput, { key: 'Escape' });

    // Section reset shows completion toast.
    const displaySection = screen.getByRole('region', { name: 'Display & Preview' });
    fireEvent.click(within(displaySection).getByRole('checkbox', { name: 'Show Whitespace' }));
    const resetBtn = await within(displaySection).findByRole<HTMLButtonElement>('button', { name: 'Restore Defaults' });
    await waitFor(() => expect(resetBtn.disabled).toBe(false));
    fireEvent.click(resetBtn);
    await waitFor(() => expect(screen.getAllByRole('status').some((node) => node.textContent === 'Defaults restored')).toBe(true));

    // Backup Merge button (on Storage) carries data-dialog-action="confirm" and uses aria-disabled while applying.
    fireEvent.click(screen.getByRole('button', { name: 'Storage' }));
    const importBtn = await screen.findByRole('button', { name: 'Import…' });
    fireEvent.click(importBtn);
    const importDialog = await screen.findByRole('dialog', { name: 'Import Backup' });
    const mergeBtn = within(importDialog).getByRole('button', { name: /Merge/ });
    expect(mergeBtn.getAttribute('data-dialog-action')).toBe('confirm');
    fireEvent.click(mergeBtn);
    await waitFor(() => expect(mergeBtn.getAttribute('aria-disabled')).toBe('true'));
    expect((mergeBtn as HTMLButtonElement).disabled).toBe(false);
    await act(async () => {
      resolveApply({ mode: 'merge', importedClipboard: 3, skippedClipboard: 0, restoredImages: 1 });
    });
  });

  it('renders Smart Views 4 scenario groups and 20 switches with independent group dimming while keeping child switches editable', async () => {
    await mount('settings');
    fireEvent.click(screen.getByRole('button', { name: 'Smart Views' }));

    const pageRegion = await screen.findByRole('region', { name: 'Smart Views' });
    expect(within(pageRegion).queryByRole('button', { name: 'Restore Defaults' })).toBeNull();
    expect(within(pageRegion).queryByText(/Enabled \d+\/20/)).toBeNull();

    const sectionOrder = [
      { title: 'Documents & Utilities', items: ['smartViews.markdown', 'smartViews.table', 'smartViews.filePreview', 'smartViews.dateTime'] },
      { title: 'URLs', items: ['smartViews.linkPreview', 'smartViews.urlParams'] },
      { title: 'Images & Colors', items: ['smartViews.imageFilePreview', 'smartViews.inlineImage', 'smartViews.imageQr', 'smartViews.imagePalette', 'smartViews.color'] },
      { title: 'Developer & Debugging', items: ['smartViews.json', 'smartViews.curl', 'smartViews.jwt', 'smartViews.cron', 'smartViews.numberBase', 'smartViews.identifier', 'smartViews.ipCidr'] },
    ];

    const sections = Array.from(pageRegion.querySelectorAll<HTMLElement>('section'));
    expect(sections.map((sec) => sec.querySelector('h2')?.textContent)).toEqual(sectionOrder.map((s) => s.title));
    sections.forEach((sec, idx) => {
      const keys = Array.from(sec.querySelectorAll<HTMLElement>('.settings-search-row')).map((el) => el.dataset.settingKey);
      expect(keys).toEqual(sectionOrder[idx].items);
      expect(sec.querySelectorAll('.settings-field-icon svg')).toHaveLength(sectionOrder[idx].items.length);
    });

    const allCheckboxes = within(pageRegion).getAllByRole<HTMLInputElement>('checkbox');
    expect(allCheckboxes).toHaveLength(22); // 4 category switches + 18 item switches
    expect(allCheckboxes.every((box) => box.checked)).toBe(true);

    const imagesSection = within(pageRegion).getByRole('region', { name: 'Images & Colors' });
    const imageFilePreviewSwitch = within(imagesSection).getByRole<HTMLInputElement>('checkbox', { name: 'Image File Preview' });
    expect(imagesSection.querySelector('[data-setting-key="smartViews.imageFilePreview"] svg.lucide-file-image')).toBeTruthy();
    fireEvent.click(imageFilePreviewSwitch);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { imageFilePreview: false } }));
    expect(imageFilePreviewSwitch.checked).toBe(false);

    // Turning off a category switch dims its group card while keeping child switches editable and checked.
    const urlsSection = within(pageRegion).getByRole('region', { name: 'URLs' });
    const urlsSwitch = within(urlsSection).getByRole<HTMLInputElement>('checkbox', { name: 'URLs' });
    const urlParamsSwitch = within(urlsSection).getByRole<HTMLInputElement>('checkbox', { name: 'URL Parameters' });
    const urlsCard = urlsSection.querySelector<HTMLElement>('.settings-group')!;
    expect(urlsCard.dataset.dimmed).toBeUndefined();

    fireEvent.click(urlsSwitch);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { urls: false } }));
    expect(urlsSwitch.checked).toBe(false);
    expect(urlsCard.dataset.dimmed).toBe('true');
    expect(urlParamsSwitch.disabled).toBe(false);
    expect(urlParamsSwitch.checked).toBe(true);

    // Toggling a child switch while group is off succeeds independently and does not turn the group switch back on.
    fireEvent.click(urlParamsSwitch);
    await waitFor(() => expect(calls('clipboard_smart_views_set').at(-1)?.[1]).toEqual({ patch: { urlParams: false } }));
    expect(urlParamsSwitch.checked).toBe(false);
    expect(urlsSwitch.checked).toBe(false);

    await emit('locale_changed', 'zh-CN');
    expect(await screen.findByText('转换 0x / 0b / 0o 二、八、十、十六进制数值并解析八进制权限')).toBeTruthy();
  });
});
