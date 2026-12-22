import { describe, expect, it } from 'vitest';
import { initialSnapshot } from './contracts';
import { clipboardGlobalBindings, clipboardPanelShortcuts, quickPasteDigitSlot } from './clipboardShortcuts';
import { translator } from './i18n';
import { defaultClipboardBinding, defaultTranslationShortcuts, formatShortcutErrorList, keycapLabels, matchesBinding, shortcutError } from './shortcuts';

describe('translation shortcuts', () => {
  const shortcuts = defaultTranslationShortcuts('meta');

  it('keeps the current translation bindings as defaults', () => {
    expect(defaultClipboardBinding).toEqual({ code: 'KeyC', modifiers: ['alt'] });
    expect(shortcuts.openTranslation).toEqual({ code: 'KeyT', modifiers: ['alt'] });
    expect(defaultTranslationShortcuts('control').openTranslation).toEqual({ code: 'KeyT', modifiers: ['alt'] });
    expect(shortcuts.screenshotTranslation).toEqual({ code: 'KeyA', modifiers: ['alt'] });
    expect(defaultTranslationShortcuts('control').screenshotTranslation).toEqual({ code: 'KeyA', modifiers: ['alt'] });
    expect(shortcuts.showShortcuts).toEqual({ code: 'KeyK', modifiers: ['meta'] });
    expect(shortcuts.focusSearch).toEqual({ code: 'KeyF', modifiers: ['meta'] });
    expect(shortcuts.pin).toEqual({ code: 'KeyP', modifiers: ['alt', 'meta'] });
    expect(defaultTranslationShortcuts('control').pin).toEqual({ code: 'KeyP', modifiers: ['control', 'alt'] });
    expect(defaultTranslationShortcuts('control').focusSearch).toEqual({ code: 'KeyF', modifiers: ['control'] });
  });

  it('formats Space, Tab, and Escape consistently as word keycaps', () => {
    const t = translator('en');
    expect(keycapLabels({ code: 'Space', modifiers: [] }, true, t)).toEqual(['Space']);
    expect(keycapLabels({ code: 'Tab', modifiers: [] }, true, t)).toEqual(['Tab']);
    expect(keycapLabels({ code: 'Escape', modifiers: [] }, true, t)).toEqual(['Esc']);
    expect(keycapLabels({ code: 'Space', modifiers: ['meta'] }, true, t)).toEqual(['⌘', 'Space']);
    expect(keycapLabels({ code: 'Space', modifiers: ['control'] }, false, t)).toEqual(['Ctrl', 'Space']);
  });

  it('matches a keyboard event and rejects reserved, clipboard, and duplicate bindings', () => {
    expect(matchesBinding(shortcuts.focusSearch, { key: 'f', code: 'KeyF', metaKey: true, ctrlKey: false, altKey: false, shiftKey: false })).toBe(true);
    expect(matchesBinding(shortcuts.pin, { key: 'p', code: 'KeyP', metaKey: true, ctrlKey: false, altKey: true, shiftKey: false })).toBe(true);
    expect(shortcutError('pin', { code: 'KeyW', modifiers: ['meta'] }, shortcuts)).toBeNull();
    expect(shortcutError('pin', { code: 'KeyZ', modifiers: ['meta', 'shift'] }, shortcuts)).toBeNull();
    expect(shortcutError('focusSearch', { code: 'KeyC', modifiers: ['alt'] }, shortcuts)).toBe('shortcut_clipboard');
    expect(shortcutError('openTranslation', { code: 'KeyC', modifiers: ['meta'] }, shortcuts)).toBe('shortcut_reserved_fixed');
    expect(shortcutError('pin', { code: 'KeyF', modifiers: ['meta'] }, shortcuts)).toBe('shortcut_conflict:focusSearch');
    expect(shortcutError('pin', { code: 'KeyP', modifiers: ['shift'] }, shortcuts)).toBeNull();
    expect(shortcutError('focusSearch', null, shortcuts)).toBeNull();
  });

  it('formats global shortcut registration errors into readable keycaps', () => {
    const t = translator('en');
    expect(formatShortcutErrorList(['control+Backquote', 'super+Shift+KeyV', 'Alt+Space'], true, t)).toBe('⌃`, ⇧⌘V, ⌥Space');
    expect(formatShortcutErrorList(['control+Backquote', 'super+Shift+KeyV'], false, t)).toBe('Ctrl+`, Shift+Ctrl+V');
    expect(formatShortcutErrorList(['', 'unknown+WeirdKey'], true, t)).toBe('unknown+WeirdKey');
  });

  it('suppresses global, panel, and quick-paste shortcuts when shortcutsDisabled is true', () => {
    const disabledSnapshot = {
      ...initialSnapshot,
      clipboardShortcutEnabled: true,
      clipboardBinding: { code: 'KeyC', modifiers: ['alt'] as ['alt'] },
      shortcutsDisabled: true,
    };
    expect(clipboardGlobalBindings(disabledSnapshot)).toEqual([]);
    const panel = clipboardPanelShortcuts(disabledSnapshot);
    expect(panel.length).toBeGreaterThan(0);
    expect(panel.every((item) => !item.enabled && !item.globalConflict)).toBe(true);
    expect(quickPasteDigitSlot('Digit1', panel, disabledSnapshot)).toBeNull();
  });
});
